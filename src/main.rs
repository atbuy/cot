// A console program would flash a terminal window on every keypress.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod backend;
#[cfg(target_os = "linux")]
mod border;
mod editor;
mod geometry;
mod image;
mod magnifier;
mod overlay;
mod palette;
#[cfg(target_os = "linux")]
mod record;
mod render;
mod selection;
mod settings;
mod toolbar;
mod update;
mod version;
#[cfg(windows)]
mod win32;
mod windows;
mod workspace;
#[cfg(target_os = "linux")]
mod x11;

use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
#[cfg(target_os = "linux")]
use std::os::linux::net::SocketAddrExt;
#[cfg(target_os = "linux")]
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};
use std::process::ExitCode;
use std::rc::Rc;

use clap::{Parser, Subcommand};
use gtk::glib;

use crate::backend::Backend;
use crate::image::Image;
use crate::settings::Config;
use crate::workspace::Action;

/// Freezes the screen, then lets you pick what to keep.
///
/// Drag to select a region, click a window to select it, or Ctrl+click for a
/// whole monitor. Adjust and annotate it from the toolbar, then press Enter or
/// Ctrl+C to copy it to the clipboard, or Ctrl+S to save it to
/// ~/Pictures/Screenshots. With nothing selected, these take all monitors.
/// Esc or right-click cancels. Colors and the save folder can be set in
/// ~/.config/cot/config.toml.
#[derive(Parser)]
#[command(version = version::VERSION, args_conflicts_with_subcommands = true)]
struct Args {
    #[command(subcommand)]
    command: Option<Commands>,

    /// Skip selection and take all monitors
    #[arg(long)]
    full: bool,

    /// Include the mouse cursor
    #[arg(short, long)]
    cursor: bool,

    /// Write the PNG to this path instead of the clipboard or screenshots folder
    #[arg(short, long, value_name = "PATH")]
    output: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Commands {
    /// Print version information
    Version,

    /// Record an area of the screen to a video. Run it again to stop.
    ///
    /// Select the area as for a screenshot and press Enter. Recording starts
    /// right away and goes to ~/Videos/Screencasts, until `cot record` runs
    /// again. Wayland only for now, and it needs wf-recorder.
    Record {
        /// Write the video to this path instead of the videos folder
        #[arg(short, long, value_name = "PATH")]
        output: Option<PathBuf>,

        /// Record what plays through the speakers, whatever record_audio says
        #[arg(long, conflicts_with = "no_audio")]
        audio: bool,

        /// Record no sound, whatever record_audio says
        #[arg(long)]
        no_audio: bool,
    },

    /// Manage this installation of cot
    #[command(name = "self", subcommand)]
    Manage(SelfCommand),
}

#[derive(Subcommand)]
enum SelfCommand {
    /// Update to the latest release
    Update {
        /// Install the latest release even if it isn't newer, or over a build from source
        #[arg(long)]
        force: bool,
    },
}

/// Holds an abstract socket for the life of the process, so that a second
/// press of the keybind doesn't capture the first run's overlay.
#[cfg(target_os = "linux")]
fn acquire_instance_lock() -> io::Result<Option<UnixListener>> {
    match UnixListener::bind_addr(&instance_address()?) {
        Ok(listener) => Ok(Some(listener)),
        Err(e) if e.kind() == ErrorKind::AddrInUse => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(target_os = "linux")]
fn instance_address() -> io::Result<SocketAddr> {
    let scope = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    SocketAddr::from_abstract_name(format!("cot:{scope}"))
}

#[cfg(windows)]
use crate::win32::acquire_instance_lock;

#[cfg(windows)]
fn copy_to_clipboard(png: &[u8], image: &Image, _backend: Backend) -> Result<(), Box<dyn Error>> {
    win32::copy_to_clipboard(png, image)
}

#[cfg(target_os = "linux")]
fn copy_to_clipboard(png: &[u8], _image: &Image, backend: Backend) -> Result<(), Box<dyn Error>> {
    // The tool stays behind to serve the clipboard, so it must not inherit our
    // stdout: whoever is reading that pipe would never see it close.
    let (program, args) = backend.clipboard_command();
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not run {program}: {e}"))?;
    child.stdin.take().ok_or("the clipboard tool has no stdin")?.write_all(png)?;
    let status = child.wait()?;
    if !status.success() {
        return Err(format!("{program} failed: {status}").into());
    }
    Ok(())
}

/// Creates a new, empty file named after `stem`, adding a number if that
/// name is taken.
fn create_new_file(dir: &Path, stem: &str, extension: &str) -> io::Result<(File, PathBuf)> {
    fs::create_dir_all(dir)?;
    let mut attempt = 0;
    loop {
        let name = match attempt {
            0 => format!("{stem}.{extension}"),
            n => format!("{stem}-{n}.{extension}"),
        };
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((file, path)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => attempt += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Writes a new PNG named after `stem`, adding a number if that name is taken.
fn write_new_file(dir: &Path, stem: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let (mut file, path) = create_new_file(dir, stem, "png")?;
    file.write_all(bytes)?;
    Ok(path)
}

/// The base of a new file's name, such as `cot-2026-12-11_14-03-27`.
fn file_stem() -> Result<String, glib::BoolError> {
    let stamp = glib::DateTime::now_local()?.format("%Y-%m-%d_%H-%M-%S")?;
    Ok(format!("cot-{stamp}"))
}

fn save_screenshot(png: &[u8], folder: Option<&Path>) -> Result<(), Box<dyn Error>> {
    let folder = folder.ok_or("your home folder is unknown, so set save_folder in the config file")?;
    write_new_file(folder, &file_stem()?, png).map_err(|e| format!("could not save to {}: {e}", folder.display()))?;
    Ok(())
}

#[cfg(windows)]
fn record_screen(_output: Option<PathBuf>, _audio: Option<bool>) -> Result<(), Box<dyn Error>> {
    Err("recording works only on Wayland so far".into())
}

/// Selects an area and records it, or stops the recording already running.
/// `audio` overrides the config's record_audio when given.
#[cfg(target_os = "linux")]
fn record_screen(output: Option<PathBuf>, audio: Option<bool>) -> Result<(), Box<dyn Error>> {
    let Some(lock) = acquire_instance_lock()? else {
        // An open screenshot overlay never answers, so this leaves it alone.
        UnixStream::connect_addr(&instance_address()?).map_err(|e| format!("could not stop the recording: {e}"))?;
        return Ok(());
    };
    let backend = Backend::detect()?;
    if backend != Backend::Wayland {
        return Err("recording works only on Wayland so far".into());
    }
    let frame = Rc::new(Image::capture(backend, false)?);
    let config = Config::load();
    palette::set(config.palette);
    let Some((capture, _)) = overlay::select_region(frame, config.settings, config.overrides, backend)? else {
        return Ok(());
    };
    if !capture.shapes.is_empty() {
        eprintln!("cot: annotations are not recorded yet, so they were left out");
    }

    let (area, cut) = record::on_one_monitor(capture.selection, &capture.monitors).ok_or("the selected area is on no monitor")?;
    if cut {
        eprintln!("cot: a recording covers one monitor, so only the part on that monitor is recorded");
    }

    let path = match output {
        Some(path) => path,
        None => {
            let folder = config
                .video_folder
                .ok_or("your home folder is unknown, so set video_folder in the config file")?;
            let (_, path) = create_new_file(&folder, &file_stem()?, "mp4")
                .map_err(|e| format!("could not save to {}: {e}", folder.display()))?;
            path
        }
    };
    let border = border::Border::show(area).inspect_err(|e| eprintln!("cot: could not show the recording border: {e}"));
    record::wait_for_layers();
    let recorded = record::record(area, &path, &lock, audio.unwrap_or(config.record_audio));
    drop(border);
    recorded?;
    println!("{}", path.display());
    record::notify("Recording saved", &path.display().to_string(), false);
    Ok(())
}

fn run(args: Args) -> Result<(), Box<dyn Error>> {
    match args.command {
        Some(Commands::Version) => {
            println!("{}", version::describe());
            return Ok(());
        }
        Some(Commands::Manage(SelfCommand::Update { force })) => return update::self_update(force),
        Some(Commands::Record { output, audio, no_audio }) => {
            let audio = (audio || no_audio).then_some(audio);
            // Started from a keybind, there is no terminal to show this.
            #[cfg(target_os = "linux")]
            let recorded = record_screen(output, audio).inspect_err(|e| record::notify("Recording failed", &e.to_string(), true));
            #[cfg(windows)]
            let recorded = record_screen(output, audio);
            return recorded;
        }
        None => {}
    }

    let Some(_lock) = acquire_instance_lock()? else {
        return Ok(());
    };

    let backend = Backend::detect()?;
    #[cfg(windows)]
    win32::use_physical_pixels();
    let frame = Rc::new(Image::capture(backend, args.cursor)?);
    let config = Config::load();
    palette::set(config.palette);
    let mut action = Action::Copy;
    let result = if args.full {
        frame
    } else {
        let Some((capture, chosen)) = overlay::select_region(frame.clone(), config.settings, config.overrides, backend)? else {
            return Ok(());
        };
        action = chosen;
        let mut cropped = frame.crop(&capture.region).ok_or("the selected region is empty")?;
        render::flatten(&mut cropped, &capture, &frame)?;
        Rc::new(cropped)
    };

    let png = result.to_png()?;
    match (args.output, action) {
        (Some(path), _) => {
            fs::write(&path, png).map_err(|e| format!("could not write {}: {e}", path.display()))?
        }
        (None, Action::Copy) => copy_to_clipboard(&png, &result, backend)?,
        (None, Action::Save) => save_screenshot(&png, config.save_folder.as_deref())?,
    }
    Ok(())
}

fn main() -> ExitCode {
    #[cfg(windows)]
    let has_console = win32::attach_console();
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cot: {e}");
            // Started from a keybind, there is no terminal to show this.
            #[cfg(windows)]
            if !has_console {
                win32::show_error(&e.to_string());
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder for one test, removed when the test ends.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            TempDir(std::env::temp_dir().join(format!("cot-test-{}-{name}", std::process::id())))
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn creates_missing_folders() {
        let temp = TempDir::new("create");
        let dir = temp.0.join("Pictures").join("Screenshots");
        let path = write_new_file(&dir, "shot", b"one").unwrap();
        assert_eq!(path, dir.join("shot.png"));
        assert_eq!(fs::read(path).unwrap(), b"one");
    }

    #[test]
    fn never_overwrites_an_existing_file() {
        let temp = TempDir::new("collide");
        let first = write_new_file(&temp.0, "shot", b"one").unwrap();
        let second = write_new_file(&temp.0, "shot", b"two").unwrap();
        let third = write_new_file(&temp.0, "shot", b"three").unwrap();
        assert_eq!(second, temp.0.join("shot-1.png"));
        assert_eq!(third, temp.0.join("shot-2.png"));
        assert_eq!(fs::read(first).unwrap(), b"one");
    }
}
