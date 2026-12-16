# Command line

```text
cot [OPTIONS]
```

With no options, cot freezes the screen and opens the overlay.

| Option                  | Description                                                                |
| ----------------------- | -------------------------------------------------------------------------- |
| `--full`                | Skips selection and takes all monitors                                     |
| `-c`, `--cursor`        | Includes the mouse cursor in the screenshot                                |
| `-o`, `--output <PATH>` | Writes the PNG to this path instead of the clipboard or screenshots folder |
| `-h`, `--help`          | Prints help                                                                |
| `-V`, `--version`       | Prints the version                                                         |

## Commands

| Command           | Description                       |
| ----------------- | --------------------------------- |
| `cot version`     | Prints version information        |
| `cot record`      | Records an area of the screen     |
| `cot replay`      | Starts or stops the replay buffer |
| `cot replay save` | Saves the last minutes it holds   |
| `cot self update` | Updates to the latest release     |

`cot self update` downloads the release for your distribution, verifies its checksum, checks that it runs on your system, and then replaces the binary. If you installed system-wide, run it with `sudo`.

A copy built from source won't update itself, so use `git pull && make install` for those. `cot self update --force` replaces it with the latest release anyway, and also reinstalls when you are already up to date.

## Recording

`cot record` opens the same overlay. Select an area, a window or a monitor and press ++enter++ or the record button, and recording starts as soon as the overlay closes. The speaker and microphone buttons beside it choose what sound to record, and cot remembers the choice for the next recording. Run `cot record` again to stop, which is easiest from a keybind of its own:

```bash
cot record                      # starts, or stops the recording in progress
cot record -o ~/Desktop/bug.mp4 # writes there instead of the videos folder
```

While it records, a frame in the theme's selection color surrounds the area. It sits just outside the area, so it isn't in the video, and clicks pass through it. Recording a whole monitor leaves no room for it, so there is no frame then.

Videos go to [`video_folder`](configuration.md#video_folder), named like `cot-2026-12-11_14-03-27.mp4`, and cot prints the path and shows a notification when the recording stops. Errors also show up as notifications, since a keybind has no terminal to print them to. Notifications need `notify-send`, from libnotify. Videos are H.264 at 60 frames per second. The extension given to `-o` picks the container, such as `.mkv` or `.webm`.

- Recording works on Wayland compositors that support wlroots screen capture, such as Hyprland and Sway, and needs [wf-recorder](https://github.com/ammen99/wf-recorder). X11 and Windows are not supported yet.
- A recording covers one monitor. If the area spans several, only the part on the monitor that holds most of it is recorded.
- Sound is off until you turn it on. The speaker button records what plays through your speakers and sets [`record_audio`](configuration.md#record_audio). The microphone button records your default microphone and sets [`record_microphone`](configuration.md#record_microphone).
- With both on, they are mixed into one track. Without headphones, the microphone also picks up what the speakers play, which can sound like an echo.
- The toolbar has no annotation tools while recording.
- A window is recorded as the area it covered when you selected it. Moving the window doesn't move the recording.

## Replay buffer

`cot replay` keeps recording one monitor in the background and holds the last 2 minutes in memory. `cot replay save` writes them to [`video_folder`](configuration.md#video_folder), so you can keep something after it happened. Start it with your session, and bind the save to a key. For Hyprland:

```ini
exec-once = ~/.local/bin/cot replay
bind = SUPER, F10, exec, ~/.local/bin/cot replay save
```

- Running `cot replay` again stops it. Notifications show when it starts and stops, and where each save went.
- It records the monitor that is focused when it starts, unless [`replay_monitor`](configuration.md#replay_monitor) names one. [`replay_length`](configuration.md#replay_length) sets how much a save keeps, and [`replay_audio`](configuration.md#replay_audio) whether it has sound, which it does by default.
- Screenshots and `cot record` keep working while it runs.
- It needs [gpu-screen-recorder](https://git.dec05eba.com/gpu-screen-recorder/about/), which captures and encodes on the graphics card, so leaving it on costs little. The buffer is held as compressed video, typically a few hundred megabytes for 2 minutes at 1080p.

## Examples

Take all monitors and copy to the clipboard:

```bash
cot --full
```

Take all monitors and write to a file:

```bash
cot --full -o ~/Desktop/everything.png
```

Select an area, with the cursor included:

```bash
cot --cursor
```

## Behavior

- `-o` replaces an existing file at that path. The ++ctrl+s++ save never overwrites one.
- `--full` never opens the overlay, so it copies to the clipboard unless `-o` is given.
- Cancelling exits with status `0` and writes nothing.
- Starting cot while it is already open exits immediately and does nothing, except that `cot record` stops a recording in progress.
- Errors are printed to the terminal, and cot exits with status `1`.
