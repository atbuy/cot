# Compatibility

cot is developed and used on Arch Linux with Hyprland, and also runs on X11 with i3 and on Windows.

| Environment                                                                  | Status                                               |
| ---------------------------------------------------------------------------- | ---------------------------------------------------- |
| Hyprland                                                                     | Supported, including window snapping                 |
| Other Wayland compositors with wlr-layer-shell and screen capture for `grim` | May work, not tested. Window snapping is unavailable |
| GNOME and other compositors without those protocols                          | Not supported                                        |
| i3 on X11, Ubuntu 26.04                                                      | Supported, including window snapping                 |
| Other X11 window managers                                                    | May work, not tested. Snapping needs EWMH support    |
| Windows 10 and 11, 64-bit                                                    | Supported, including window snapping                 |

## Recording

`cot record` works on Wayland compositors that `wf-recorder` supports, which are those with wlroots screen capture, such as Hyprland and Sway. The wait for the overlay to fade out before recording is tuned to Hyprland's animations, and other compositors don't animate it. Recording is not available on X11 or Windows yet.

## Monitors

Multiple monitors with different resolutions, positions and rotations are supported, and a selection can span them. cot has mostly been used at a display scale of 1. Other scales are handled in the code, so please report anything that looks off.

## Windows

The release bundles its own copy of GTK, so nothing else needs installing. A few things differ from Linux:

- There is no window manager config, so the keybind is the shortcut key of cot's Start menu entry. Windows may take a moment to react to these keys the first time after signing in.
- When monitors use different display scales, the selection can be off on some of them. With the same scale everywhere, any scale works.
- Started from a terminal, cot returns to the prompt straight away and prints its output after it.
- `cot self update` is not available. Run the [install command](../tutorial/installation.md#windows) again instead.

## Other distributions

Nothing in cot is specific to Arch apart from the package names. On other distributions you need the same [dependencies](../tutorial/installation.md#dependencies), with their development headers for GTK 4 and gtk4-layer-shell, and a recent Rust toolchain.
