//! The replay buffer: gpu-screen-recorder keeps the last minutes of one
//! monitor in memory, and writes them to a file when asked to.

use std::error::Error;
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind};
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;

use serde::Deserialize;

use crate::record::{self, Request};
use crate::windows;

const PROGRAM: &str = "gpu-screen-recorder";
/// A fixed rate, for the same reason as `cot record`'s: GNOME Videos and
/// other GStreamer players stop on the first frame of a variable one.
const FRAME_RATE: &str = "60";
/// What plays through the default output, in gpu-screen-recorder's naming.
const MEDIA_AUDIO: &str = "default_output";

pub struct Options {
    /// A monitor name such as `DP-1`, or `None` for the focused one.
    pub monitor: Option<String>,
    pub seconds: u32,
    pub audio: bool,
    pub folder: PathBuf,
}

/// The monitor Hyprland has focused, or `None` on other compositors.
fn focused_monitor() -> Option<String> {
    #[derive(Deserialize)]
    struct Monitor {
        name: String,
        focused: bool,
    }
    let monitors: Vec<Monitor> = windows::query("monitors").ok()?;
    monitors.into_iter().find(|m| m.focused).map(|m| m.name)
}

/// "2 minutes", "90 seconds" and the like, for notifications.
fn describe_length(seconds: u32) -> String {
    let unit = |n: u32, name: &str| format!("{n} {name}{}", if n == 1 { "" } else { "s" });
    if seconds.is_multiple_of(60) {
        unit(seconds / 60, "minute")
    } else {
        unit(seconds, "second")
    }
}

/// Asks gpu-screen-recorder to write out what it holds.
fn save(pid: u32) {
    // SAFETY: kill has no memory-safety preconditions.
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGUSR1);
    }
}

/// Runs the replay buffer until a stop request comes in on `lock`, or cot
/// gets SIGINT, SIGTERM or SIGHUP. Save requests write the buffer to a new
/// file in `options.folder`.
pub fn run(options: Options, lock: &UnixListener) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(&options.folder)
        .map_err(|e| format!("could not create {}: {e}", options.folder.display()))?;
    // "screen" is every monitor where gpu-screen-recorder can, or the first.
    let monitor = options.monitor.or_else(focused_monitor).unwrap_or_else(|| "screen".into());
    let mut command = Command::new(PROGRAM);
    command
        .args(["-w", &monitor, "-f", FRAME_RATE, "-fm", "cfr", "-c", "mp4"])
        .arg("-r")
        .arg(options.seconds.to_string())
        .arg("-o")
        .arg(&options.folder);
    if options.audio {
        command.args(["-a", MEDIA_AUDIO]);
    }
    let mut child = record::reset_signals(&mut command)
        // Its own process group, so Ctrl+C in a terminal reaches only cot.
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            ErrorKind::NotFound => "the replay buffer needs gpu-screen-recorder, which is not installed".to_owned(),
            _ => format!("could not run {PROGRAM}: {e}"),
        })?;
    let tail = record::keep_tail(child.stderr.take().ok_or("gpu-screen-recorder has no stderr")?);

    // It prints the path of each saved file, and nothing else, to stdout.
    let stdout = child.stdout.take().ok_or("gpu-screen-recorder has no stdout")?;
    let (saved_tx, saved) = mpsc::channel();
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let line = line.trim();
            if !line.is_empty() && saved_tx.send(line.to_owned()).is_err() {
                break;
            }
        }
    });
    let announce = |path: String| {
        println!("{path}");
        record::notify("Replay saved", &path, false);
    };

    let length = describe_length(options.seconds);
    record::notify("Replay buffer on", &format!("Saving keeps the last {length} of {monitor}"), false);
    let pid = child.id();
    let status = record::supervise(
        &mut child,
        lock,
        PROGRAM,
        |request| match request {
            Request::Save => {
                save(pid);
                false
            }
            Request::Stop => true,
        },
        || saved.try_iter().for_each(announce),
    );
    if status.is_err() {
        // Otherwise its output never closes, and the readers never finish.
        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = reader.join();
    // A save may finish while it stops.
    saved.try_iter().for_each(announce);
    let lines = tail.join().unwrap_or_default();
    let (status, stopped) = status?;
    if stopped {
        record::notify("Replay buffer off", "", false);
        return Ok(());
    }
    let reason = Vec::from(lines).join("\n  ");
    Err(format!("{PROGRAM} stopped on its own ({status}):\n  {reason}").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_lengths_in_the_largest_whole_unit() {
        assert_eq!(describe_length(120), "2 minutes");
        assert_eq!(describe_length(60), "1 minute");
        assert_eq!(describe_length(90), "90 seconds");
        assert_eq!(describe_length(1), "1 second");
    }
}
