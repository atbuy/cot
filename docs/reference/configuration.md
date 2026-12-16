# Configuration

cot reads its settings from:

```text
~/.config/cot/config.toml
```

If `XDG_CONFIG_HOME` is set to an absolute path, the file is `$XDG_CONFIG_HOME/cot/config.toml` instead.

On Windows, the file is `%LOCALAPPDATA%\cot\config.toml`.

The file is optional, and anything left out keeps its default. It is read each time cot starts, so a change applies from the next screenshot.

## Example

```toml
theme = "ultraviolet"
after_select = "edit"
magnifier = true
save_folder = "~/Pictures/Screenshots"
video_folder = "~/Videos/Screencasts"

[colors]
selection = "#FF8800"
```

## Settings

### `theme`

The built-in color theme. See [Themes](themes.md) for the list. Default: `"hot-coral"`.

Also available in the [settings panel](../guide/annotating.md#settings), with a preview.

### `after_select`

What happens when you finish a new selection. Default: `"edit"`.

| Value       | Behavior                                                         |
| ----------- | ---------------------------------------------------------------- |
| `"edit"`    | Keeps the selection on screen with the toolbar                   |
| `"instant"` | Copies right away. Hold ++shift++ as you release to edit instead |

Also available in the [settings panel](../guide/annotating.md#settings).

### `magnifier`

Whether to show the [magnifier](../guide/selecting.md#the-magnifier) while drawing or resizing a selection. `true` or `false`. Default: `true`.

Also available in the settings panel.

### `save_folder`

Where ++ctrl+s++ and the **Save** button put screenshots. It must be an absolute path or start with `~/`. Default: `"~/Pictures/Screenshots"`.

On Windows, `~` is your user folder, so the default is `%USERPROFILE%\Pictures\Screenshots`. `~\` works as well as `~/`, and absolute paths include the drive, such as `"D:\\Screenshots"`. TOML needs backslashes doubled inside double quotes; single quotes take them as written: `'D:\Screenshots'`.

### `video_folder`

Where `cot record` puts videos. The same rules apply as for `save_folder`. Default: `"~/Videos/Screencasts"`.

### `record_audio`

Whether `cot record` also records what plays through your speakers, such as a video or a game. Also set by the speaker button on the recording toolbar. Default: `false`.

It records the default output as it was when the recording started, and needs PulseAudio or PipeWire with its PulseAudio support (`pipewire-pulse`).

### `record_microphone`

Whether `cot record` also records your default microphone. Also set by the microphone button on the recording toolbar. Default: `false`.

It needs `pactl`, from libpulse, which `wf-recorder` already depends on. Together with `record_audio`, cot mixes both through a temporary silent output named `cot`, which it removes when the recording ends.

### `replay_length`

How many seconds `cot replay save` keeps, from 5 to 1800. A longer buffer takes more memory. Default: `120`.

### `replay_audio`

Whether the replay buffer records what plays through your speakers. The microphone is never recorded. Default: `true`.

### `replay_monitor`

The monitor the replay buffer records, by name, such as `"DP-1"`. `hyprctl monitors` lists the names. By default it records the monitor that is focused when it starts.

### `colors`

A table that overrides individual colors of the theme. Each value is written as `"#RRGGBB"`.

| Key          | Used for                                 |
| ------------ | ---------------------------------------- |
| `selection`  | Selection border, handles, active button |
| `surface`    | Toolbar, labels and panel backgrounds    |
| `text`       | Toolbar icons and label text             |
| `annotation` | Everything you draw                      |

## Editing the file

The settings panel changes only its own settings in this file. Comments and everything else stay as you wrote them. The file is written in place, so it can be a symlink into a dotfiles repository.

## Mistakes in the file

A problem in the file never stops cot from opening.

- An invalid value or unknown setting keeps its default and prints a warning.
- An invalid color falls back to the theme's color.
- An unknown theme falls back to Hot Coral.
- A file that is not valid TOML means all defaults, and the settings panel refuses to overwrite it, so your text is not lost.

Warnings only appear in a terminal. Run `cot` from one if a change doesn't seem to apply.
