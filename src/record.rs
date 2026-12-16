//! Records an area of the screen to a video file through wf-recorder, until
//! the keybind is pressed again. Wayland only for now.

use std::cell::Cell;
use std::collections::VecDeque;
use std::error::Error;
use std::fs;
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::rc::Rc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gtk::glib;
use serde::Deserialize;

use crate::geometry::Rect;
use crate::windows;

const POLL: Duration = Duration::from_millis(100);
/// wf-recorder's default is a variable rate, grabbing a frame only when the
/// screen changes. Players built on GStreamer, such as GNOME Videos, then
/// stop on the first frame.
const FRAME_RATE: &str = "60";
/// How many of wf-recorder's last lines go into an error message.
const ERROR_LINES: usize = 6;

/// The `-g` argument of wf-recorder: `x,y WxH` in the compositor's coordinates.
fn geometry(area: &Rect) -> String {
    format!("{},{} {}x{}", area.x, area.y, area.w, area.h)
}

/// One entry of `hyprctl animations`. An entry that is not overridden takes
/// its values from its parent.
#[derive(Deserialize)]
struct Animation {
    name: String,
    overridden: bool,
    enabled: bool,
    /// In tenths of a second.
    speed: f64,
}

/// Where the animations of a layer that opens or closes take their values
/// from, nearest first.
const LAYER_CHAINS: [&[&str]; 4] = [
    &["layersOut", "layers", "global"],
    &["fadeLayersOut", "fadeLayers", "fade", "global"],
    &["layersIn", "layers", "global"],
    &["fadeLayersIn", "fadeLayers", "fade", "global"],
];

/// How long the longest of these animations runs, from the first list that
/// `hyprctl animations -j` prints.
fn layer_animation_time(animations: &[Animation]) -> Duration {
    let resolve = |chain: &[&str]| {
        let animation = chain.iter().find_map(|name| {
            animations.iter().find(|a| a.name == *name && (a.overridden || *name == "global"))
        })?;
        (animation.enabled && animation.speed.is_finite() && animation.speed > 0.0)
            .then(|| Duration::from_secs_f64(animation.speed / 10.0))
    };
    LAYER_CHAINS.iter().filter_map(|chain| resolve(chain)).max().unwrap_or_default()
}

/// How long Hyprland keeps animating the overlay out and the border in. A
/// recording started sooner would capture the overlay, and perhaps the
/// border sliding across the area. Zero elsewhere.
fn layer_settle_time() -> Duration {
    /// Newer releases answer with `bool`, older ones with `int`.
    #[derive(Deserialize)]
    struct Enabled {
        bool: Option<bool>,
        int: Option<i64>,
    }
    let off = |o: Enabled| o.bool == Some(false) || o.int == Some(0);
    if windows::query::<Enabled>("getoption animations:enabled").is_ok_and(off) {
        return Duration::ZERO;
    }
    match windows::query::<(Vec<Animation>, serde::de::IgnoredAny)>("animations") {
        Ok((animations, _)) => layer_animation_time(&animations),
        Err(_) => Duration::ZERO,
    }
}

/// Runs GTK until the screen has settled, so the border is drawn and no
/// animation is left to record.
pub fn wait_for_layers() {
    // Two frames more, for the compositor to draw the result.
    let deadline = Instant::now() + layer_settle_time() + Duration::from_millis(34);
    let context = glib::MainContext::default();
    loop {
        while context.iteration(false) {}
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// Shows a desktop notification, if a notification tool is installed.
pub fn notify(summary: &str, body: &str, failed: bool) {
    let status = Command::new("notify-send")
        .args(["--app-name=cot", "--icon=media-record"])
        .args(["--urgency", if failed { "critical" } else { "normal" }])
        .arg(summary)
        .arg(body)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if let Err(e) = status {
        if e.kind() != ErrorKind::NotFound {
            eprintln!("cot: could not show a notification: {e}");
        }
    }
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

/// What another run of cot asks of the one that is recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Stop,
    /// Keep what the replay buffer holds.
    Save,
}

impl Request {
    pub fn as_str(self) -> &'static str {
        match self {
            Request::Stop => "stop",
            Request::Save => "save",
        }
    }

    /// Anything else, an empty message included, means stop.
    fn parse(text: &str) -> Request {
        match text.trim() {
            "save" => Request::Save,
            _ => Request::Stop,
        }
    }

    fn read(mut stream: UnixStream) -> Request {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
        let mut text = String::new();
        let _ = (&mut stream).take(16).read_to_string(&mut text);
        Request::parse(&text)
    }
}

/// Keeps the last lines a recorder writes, to explain why it failed.
pub fn keep_tail(stream: impl Read + Send + 'static) -> JoinHandle<VecDeque<String>> {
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

/// Starts a recorder with the usual response to the signals that stop it.
/// cot may itself have started with SIGINT ignored, as a background job
/// does, and a child keeps that, so it could never be told to finish.
pub fn reset_signals(command: &mut Command) -> &mut Command {
    // SAFETY: the closure runs between fork and exec, and makes only
    // async-signal-safe calls.
    unsafe {
        command.pre_exec(|| {
            let mut none: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
            for signal in [libc::SIGINT, libc::SIGQUIT, libc::SIGTERM, libc::SIGHUP, libc::SIGUSR1] {
                libc::signal(signal, libc::SIG_DFL);
            }
            Ok(())
        })
    }
}

/// Asks a recorder to finish, as Ctrl+C would.
pub fn interrupt(child: &Child) {
    // SAFETY: kill has no memory-safety preconditions.
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGINT);
    }
}

/// What plays through the default output, in PulseAudio's naming, which
/// PipeWire also understands. Plain `-a` would record the microphone.
const MEDIA_AUDIO: &str = "--audio=@DEFAULT_MONITOR@";

/// Drops the requests already waiting on `lock`. Pressing the keybind again
/// while the overlay is open leaves one there, and it would stop the
/// recording as soon as it starts.
fn discard_requests(lock: &UnixListener) -> io::Result<()> {
    lock.set_nonblocking(true)?;
    loop {
        match lock.accept() {
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(()),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// Records `area` to `path` and blocks until the recording ends. It ends when
/// another process connects to `lock`, or when cot gets SIGINT, SIGTERM or
/// SIGHUP. With `audio`, what plays through the speakers is recorded too.
pub fn record(area: Rect, path: &Path, lock: &UnixListener, audio: bool) -> Result<(), Box<dyn Error>> {
    discard_requests(lock)?;
    let mut command = Command::new("wf-recorder");
    command.arg("-g").arg(geometry(&area)).args(["-r", FRAME_RATE]);
    if audio {
        command.arg(MEDIA_AUDIO);
    }
    let mut child = reset_signals(&mut command)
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

    let status = supervise(&mut child, lock, "wf-recorder", |_| true, || {});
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

/// Waits for a recorder to exit. Each request that comes in on `lock` goes to
/// `on_request`, and the recorder is interrupted once that returns true, or
/// once cot gets SIGINT, SIGTERM or SIGHUP. `on_tick` runs about ten times a
/// second. Also returns whether the recorder was asked to stop.
pub fn supervise(
    child: &mut Child,
    lock: &UnixListener,
    program: &str,
    mut on_request: impl FnMut(Request) -> bool,
    mut on_tick: impl FnMut(),
) -> Result<(ExitStatus, bool), Box<dyn Error>> {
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
        let stop = match lock.accept() {
            Ok((stream, _)) => on_request(Request::read(stream)),
            Err(e) if e.kind() == ErrorKind::WouldBlock => false,
            Err(e) => {
                eprintln!("cot: could not take a request: {e}");
                false
            }
        };
        if (stop || signalled.take()) && !stopped {
            stopped = true;
            interrupt(child);
        }
        on_tick();
        match child.try_wait() {
            Ok(Some(status)) => break Ok((status, stopped)),
            Ok(None) => thread::sleep(POLL),
            Err(e) => break Err(format!("could not wait for {program}: {e}").into()),
        }
    };
    for source in sources {
        source.remove();
    }
    result
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::SocketAddr;

    use super::*;

    #[test]
    fn only_requests_from_before_the_recording_are_discarded() {
        let address = SocketAddr::from_abstract_name(format!("cot-test-{}-discard", std::process::id())).unwrap();
        let lock = UnixListener::bind_addr(&address).unwrap();
        let send = |request: Request| {
            UnixStream::connect_addr(&address).unwrap().write_all(request.as_str().as_bytes()).unwrap();
        };
        send(Request::Stop);
        send(Request::Stop);
        discard_requests(&lock).unwrap();
        assert_eq!(lock.accept().unwrap_err().kind(), ErrorKind::WouldBlock);

        send(Request::Save);
        assert_eq!(Request::read(lock.accept().unwrap().0), Request::Save);
    }

    #[test]
    fn geometry_is_in_slurp_format() {
        let area = Rect { x: -1440, y: 120, w: 800, h: 600 };
        assert_eq!(geometry(&area), "-1440,120 800x600");
    }

    fn animation(name: &str, overridden: bool, enabled: bool, speed: f64) -> Animation {
        Animation { name: name.into(), overridden, enabled, speed }
    }

    #[test]
    fn waits_for_the_longest_layer_animation() {
        let animations = [
            animation("global", true, true, 10.0),
            animation("layersOut", true, true, 1.5),
            animation("fadeLayersOut", true, true, 1.39),
            animation("layersIn", true, true, 4.0),
            animation("fadeLayersIn", true, true, 1.79),
        ];
        assert_eq!(layer_animation_time(&animations), Duration::from_millis(400));
    }

    #[test]
    fn an_animation_not_overridden_takes_its_parents_time() {
        let animations = [
            animation("global", true, true, 8.0),
            animation("layersOut", false, true, 0.0),
            animation("layers", true, true, 2.0),
            animation("fadeLayersOut", false, true, 0.0),
            animation("fadeLayers", false, true, 0.0),
            animation("fade", false, true, 0.0),
            animation("layersIn", true, true, 1.0),
            animation("fadeLayersIn", true, true, 1.0),
        ];
        // fadeLayersOut falls through to global.
        assert_eq!(layer_animation_time(&animations), Duration::from_millis(800));
    }

    #[test]
    fn a_disabled_animation_takes_no_time() {
        let animations = [
            animation("global", true, true, 10.0),
            animation("layersOut", true, false, 1.5),
            animation("fadeLayersOut", true, false, 1.4),
            animation("layersIn", true, false, 4.0),
            animation("fadeLayersIn", true, false, 1.8),
        ];
        assert_eq!(layer_animation_time(&animations), Duration::ZERO);
        assert_eq!(layer_animation_time(&[]), Duration::ZERO);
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
    fn requests_read_back_as_sent() {
        for request in [Request::Stop, Request::Save] {
            assert_eq!(Request::parse(request.as_str()), request);
        }
        assert_eq!(Request::parse("save\n"), Request::Save);
        // Older runs of cot connect without saying anything.
        assert_eq!(Request::parse(""), Request::Stop);
    }

    #[test]
    fn keeps_only_the_last_lines() {
        let text: String = (1..=10).map(|n| format!("line {n}\n\n")).collect();
        let tail = keep_tail(std::io::Cursor::new(text.into_bytes())).join().unwrap();
        assert_eq!(Vec::from(tail), (5..=10).map(|n| format!("line {n}")).collect::<Vec<_>>());
    }
}
