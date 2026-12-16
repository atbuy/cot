[![CI](https://github.com/atbuy/cot/actions/workflows/ci.yml/badge.svg)](https://github.com/atbuy/cot/actions/workflows/ci.yml)
[![Docs](https://github.com/atbuy/cot/actions/workflows/docs.yml/badge.svg)](https://github.com/atbuy/cot/actions/workflows/docs.yml)

<img src="docs/assets/logo.svg" alt="cot logo" width="96" />

# cot

`cot` is a screenshot tool for Wayland, X11 and Windows. It freezes the screen the moment you press the keybind, then lets you select, annotate and redact on the frozen image, so hover states and open menus stay in the screenshot.

On Wayland compositors such as Hyprland and Sway, it can also record the screen to a video.

Documentation: [https://atbuy.github.io/cot/](https://atbuy.github.io/cot/)

## Quick start


On Linux:

```bash
curl -fsSL https://raw.githubusercontent.com/atbuy/cot/main/install.sh | sh
```

Bind `~/.local/bin/cot` to a key in your window manager config, press it, drag across an area, and press Enter to copy it.

To record the screen, bind `~/.local/bin/cot record` to another key. Press it, select an area, and press Enter to start. Press the key again to stop. [Recording](https://atbuy.github.io/cot/reference/command-line/#recording) needs `wf-recorder`, and is not available on X11 or Windows yet.

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/atbuy/cot/main/install.ps1 | iex
```

Press Ctrl+F12, drag across an area, and press Enter to copy it.
