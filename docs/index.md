<div style="width: 100%; display: flex; justify-content: center;">
    <img src="assets/logo.svg" alt="cot logo" width="120" />
</div>

# cot

`cot` is a screenshot tool for Wayland, X11 and Windows. It freezes your screen the moment you press the keybind, then lets you select, annotate and redact on that frozen image.

Because the picture is taken before any window of its own appears, hover states, open menus and tooltips stay in the screenshot.

On Wayland compositors such as Hyprland and Sway, it can also record the screen to a video.

!!! tip "New here?"

    Start with [Getting started](tutorial/getting-started.md). It takes you from install to your first screenshot.

## What it does

- **Keeps what you were seeing.** The screen is captured first, so a hovered button is still hovered.
- **Works across monitors.** Different resolutions and rotated monitors are handled, and a selection can span them.
- **Selects quickly.** Drag a region, click a window, or Ctrl+click a whole monitor, then move or resize the result.
- **Annotates.** Arrows, rectangles, freehand, highlighter and text, with undo and redo.
- **Redacts.** Black bars, blur and pixelate, written directly into the final image.
- **Records.** Capture an area, window or monitor to a video, with sound from the speakers, the microphone or both. Wayland only for now.
- **Replays.** Keep the last minutes of the screen in memory, and save them after something happens. Linux only.
- **Stays local.** Screenshots go to your clipboard or a folder you choose, recordings go to a folder, and nothing is sent anywhere.

![The cot toolbar](assets/toolbar.png)

## Common tasks

- Install cot and bind it to a key: [Installation](tutorial/installation.md)
- Take your first screenshot: [Your first screenshot](tutorial/first-screenshot.md)
- Select windows, monitors and regions: [Selecting](guide/selecting.md)
- Draw on a screenshot: [Annotating](guide/annotating.md)
- Hide sensitive information: [Redacting](guide/redacting.md)
- Record the screen: [Recording](reference/command-line.md#recording)
- Save what just happened: [Replay buffer](reference/command-line.md#replay-buffer)
- Look up a shortcut: [Keyboard and mouse](reference/shortcuts.md)
- Change colors or the save folders: [Configuration](reference/configuration.md) and [Themes](reference/themes.md)
- Fix a problem: [Troubleshooting](reference/troubleshooting.md)
