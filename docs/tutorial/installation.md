# Installation

cot is developed on Arch Linux with Hyprland, and has prebuilt releases for Arch, for Ubuntu 26.04 with X11, and for [Windows](#windows). See [Compatibility](../reference/compatibility.md) for what else may work.

## Install with the script

```bash title="Install latest"
curl -fsSL https://raw.githubusercontent.com/atbuy/cot/main/install.sh | sh
```

```bash title="Install a specific version"
curl -fsSL https://raw.githubusercontent.com/atbuy/cot/main/install.sh | sh -s -- --version v0.1.0
```

```bash title="Install system-wide"
curl -fsSL https://raw.githubusercontent.com/atbuy/cot/main/install.sh | sh -s -- --system
```

The script downloads the release for your distribution, verifies its checksum, and installs to `~/.local/bin/cot`, or `/usr/local/bin/cot` with `--system`. If a dependency is missing, it prints the command to install it, and does the same for the packages that screen recording needs.

To update later, run:

```bash
cot self update
```

## Build from source

### Dependencies

| Package              | Why cot needs it                                  |
| -------------------- | ------------------------------------------------- |
| `grim`               | Captures the screen                               |
| `wl-clipboard`       | Provides `wl-copy`, used to copy to the clipboard |
| `gtk4`               | Draws the overlay and toolbar                     |
| `gtk4-layer-shell`   | Places the overlay above everything else          |
| `rust`, `base-devel` | Build the program                                 |
| `git`                | Downloads the source                              |

```bash
sudo pacman -S --needed base-devel git rust grim wl-clipboard gtk4 gtk4-layer-shell
```

Window snapping also uses `hyprctl`, which comes with Hyprland.

Screen recording needs a few more packages. Screenshots work without them.

| Package               | Why cot needs it                                                |
| --------------------- | --------------------------------------------------------------- |
| `wf-recorder`         | Records the screen for `cot record`                             |
| `gpu-screen-recorder` | Keeps the replay buffer for `cot replay`                        |
| `libnotify`           | Provides `notify-send`, which shows where a recording was saved |

```bash
sudo pacman -S --needed wf-recorder gpu-screen-recorder libnotify
```

Recording sound also needs PipeWire with its PulseAudio support (`pipewire-pulse`), or PulseAudio, which most desktops already have. Recording is not available on X11 yet.

On Ubuntu 26.04 with X11, install these instead. `xclip` does the job of `wl-copy`, and the screen is captured without `grim`:

```bash
sudo apt install build-essential git pkg-config rustup libgtk-4-dev libgtk4-layer-shell-dev xclip
rustup default stable
```

### Build and install

```bash
git clone https://github.com/atbuy/cot
cd cot
make install
```

`make install` builds a release binary and copies it to `~/.local/bin/cot`.

!!! tip "Update"

    To update, run `git pull` and `make install` again. The keybind keeps launching the old build until you do.

### Install somewhere else

Set `PREFIX` to change the location. The binary goes in `$PREFIX/bin`:

```bash
make install PREFIX=/opt/cot
```

## Set up a keybind

Add one line to your window manager's config. Use the full path, because its `PATH` may not include `~/.local/bin`.

=== "hyprland.conf"

    ```ini
    bind = CONTROL, F12, exec, ~/.local/bin/cot
    ```

=== "i3 config"

    ```ini
    bindsym Control+F12 exec --no-startup-id ~/.local/bin/cot
    ```

=== "hyprland.lua"

    ```lua
    hl.bind("CONTROL + F12", hl.dsp.exec_cmd(os.getenv("HOME") .. "/.local/bin/cot"))
    ```

Any key combination works. You can add a second bind with [`--full`](../reference/command-line.md) to take all monitors without selecting.

## Windows

In PowerShell:

```powershell title="Install latest"
irm https://raw.githubusercontent.com/atbuy/cot/main/install.ps1 | iex
```

The script downloads the release, verifies its checksum, and installs it to `%LOCALAPPDATA%\Programs\cot`. It adds cot to the Start menu with the shortcut key ++ctrl+f12++, and puts it on your `PATH` for use from a terminal. The release includes everything cot needs, so there are no dependencies to install.

To pick a version, or a different key, run the script as a script block:

```powershell title="Install a specific version with another key"
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/atbuy/cot/main/install.ps1))) -Version v0.4.0 -Hotkey "CTRL+ALT+S"
```

Pass `-Hotkey ""` for no key. You can also change it later in the properties of the Start menu entry.

To update, run the install command again. To uninstall, pass `-Uninstall`. Your settings stay in `%LOCALAPPDATA%\cot` until you delete them.

To build from source, install [MSYS2](https://www.msys2.org), then in its UCRT64 shell:

```bash
pacman -S --needed git mingw-w64-ucrt-x86_64-gtk4 mingw-w64-ucrt-x86_64-pkgconf mingw-w64-ucrt-x86_64-rust
git clone https://github.com/atbuy/cot
cd cot
cargo build --release
```

This build needs the GTK libraries from MSYS2, so run it from the UCRT64 shell, or add `C:\msys64\ucrt64\bin` to your `PATH`.

## Uninstall

From the source folder:

```bash
make uninstall
```

If you installed with a custom `PREFIX`, pass the same one again. Your settings stay in `~/.config/cot/config.toml` until you delete them.
