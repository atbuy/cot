//! Records an area of the screen to a video file through wf-recorder, until
//! the keybind is pressed again. Wayland only for now.

use std::cell::Cell;
use std::collections::VecDeque;
use std::error::Error;
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::rc::Rc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use gtk::glib;

use crate::geometry::Rect;

const POLL: Duration = Duration::from_millis(100);
/// How many of wf-recorder's last lines go into an error message.
const ERROR_LINES: usize = 6;

/// The `-g` argument of wf-recorder: `x,y WxH` in the compositor's coordinates.
fn geometry(area: &Rect) -> String {
    format!("{},{} {}x{}", area.x, area.y, area.w, area.h)
}

/// The part of `area` on the monitor that holds most of it, and whether
/// anything was cut off. wf-recorder records a single monitor, and records
/// all of it when given an area that is not inside one.
pub fn on_one_monitor(area: Rect, monitors: &[Rect]) -> Option<(Rect, bool)> {
    let size = |r: &Rect| i64::from(r.w) * i64::from(r.h);
    let part = monitors
        .iter()
        .filter_map(|monitor| area.intersect(monitor))
        .max_by_key(size)?;
    Some((part, part != area))
}

/// Keeps the last lines wf-recorder writes, to explain why it failed.
fn keep_tail(stream: impl Read + Send + 'static) -> JoinHandle<VecDeque<String>> {
    thread::spawn(move || {
        let mut tail = VecDeque::with_capacity(ERROR_LINES);
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if tail.len() == ERROR_LINES {
                tail.pop_front();
            }
            tail.push_back(line.to_owned());
        }
        tail
    })
}

/// Asks wf-recorder to finish the file, as Ctrl+C would.
fn interrupt(child: &Child) {
    // SAFETY: kill has no memory-safety preconditions.
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGINT);
    }
}

/// Records `area` to `path` and blocks until the recording ends. It ends when
/// another process connects to `lock`, or when cot gets SIGINT, SIGTERM or
/// SIGHUP.
pub fn record(area: Rect, path: &Path, lock: &UnixListener) -> Result<(), Box<dyn Error>> {
    let mut child = Command::new("wf-recorder")
        .arg("-g")
        .arg(geometry(&area))
        .args(["-y", "-f"])
        .arg(path)
        // Its own process group, so Ctrl+C in a terminal reaches only cot,
        // which then stops it exactly once.
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            ErrorKind::NotFound => "recording needs wf-recorder, which is not installed".to_owned(),
            _ => format!("could not run wf-recorder: {e}"),
        })?;
    let tail = keep_tail(child.stderr.take().ok_or("wf-recorder has no stderr")?);

    let status = wait_for_stop(&mut child, lock);
    if status.is_err() {
        // Otherwise its stderr never closes, and reading the tail never ends.
        let _ = child.kill();
        let _ = child.wait();
    }
    let lines = tail.join().unwrap_or_default();
    let (status, stopped) = status?;
    if status.success() && stopped {
        return Ok(());
    }

    // Nothing was recorded, so the empty file is only in the way.
    if fs::metadata(path).is_ok_and(|meta| meta.len() == 0) {
        let _ = fs::remove_file(path);
    }
    let reason = Vec::from(lines).join("\n  ");
    let what = if stopped { "failed" } else { "stopped on its own" };
    Err(format!("wf-recorder {what} ({status}):\n  {reason}").into())
}

/// Waits for wf-recorder to exit, interrupting it on a stop request. Also
/// returns whether it was asked to stop.
fn wait_for_stop(child: &mut Child, lock: &UnixListener) -> Result<(ExitStatus, bool), Box<dyn Error>> {
    lock.set_nonblocking(true)?;
    let context = glib::MainContext::default();
    let _owner = context.acquire()?;
    let signalled = Rc::new(Cell::new(false));
    let sources: Vec<_> = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP]
        .into_iter()
        .map(|signal| {
            let signalled = signalled.clone();
            glib::unix_signal_add_local(signal, move || {
                signalled.set(true);
                glib::ControlFlow::Continue
            })
        })
        .collect();

    let mut stopped = false;
    let result = loop {
        while context.iteration(false) {}
        let requested = match lock.accept() {
            Ok(_) => true,
            Err(e) if e.kind() == ErrorKind::WouldBlock => false,
            Err(e) => {
                eprintln!("cot: could not take a stop request: {e}");
                false
            }
        };
        if (requested || signalled.take()) && !stopped {
            stopped = true;
            interrupt(child);
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok((status, stopped)),
            Ok(None) => thread::sleep(POLL),
            Err(e) => break Err(format!("could not wait for wf-recorder: {e}").into()),
        }
    };
    for source in sources {
        source.remove();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_is_in_slurp_format() {
        let area = Rect { x: -1440, y: 120, w: 800, h: 600 };
        assert_eq!(geometry(&area), "-1440,120 800x600");
    }

    #[test]
    fn keeps_an_area_on_one_monitor_as_it_is() {
        let monitors = [Rect { x: -1440, y: 0, w: 1440, h: 2560 }, Rect { x: 0, y: 0, w: 3440, h: 1440 }];
        let area = Rect { x: 100, y: 200, w: 300, h: 400 };
        assert_eq!(on_one_monitor(area, &monitors), Some((area, false)));
    }

    #[test]
    fn cuts_an_area_down_to_the_monitor_with_most_of_it() {
        let monitors = [Rect { x: -1440, y: 0, w: 1440, h: 2560 }, Rect { x: 0, y: 0, w: 3440, h: 1440 }];
        // 100x1200 of it on the left monitor, 200x440 on the right.
        let area = Rect { x: -100, y: 1000, w: 300, h: 1200 };
        assert_eq!(on_one_monitor(area, &monitors), Some((Rect { x: -100, y: 1000, w: 100, h: 1200 }, true)));
        let area = Rect { x: -100, y: 1000, w: 300, h: 100 };
        assert_eq!(on_one_monitor(area, &monitors), Some((Rect { x: 0, y: 1000, w: 200, h: 100 }, true)));
    }

    #[test]
    fn an_area_off_every_monitor_has_nothing_to_record() {
        let monitors = [Rect { x: 0, y: 0, w: 1920, h: 1080 }];
        assert_eq!(on_one_monitor(Rect { x: 5000, y: 5000, w: 10, h: 10 }, &monitors), None);
    }

    #[test]
    fn keeps_only_the_last_lines() {
        let text: String = (1..=10).map(|n| format!("line {n}\n\n")).collect();
        let tail = keep_tail(std::io::Cursor::new(text.into_bytes())).join().unwrap();
        assert_eq!(Vec::from(tail), (5..=10).map(|n| format!("line {n}")).collect::<Vec<_>>());
    }
}
