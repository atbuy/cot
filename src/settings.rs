//! User preferences, kept in `~/.config/cot/config.toml`, or in
//! `%LOCALAPPDATA%\cot\config.toml` on Windows.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item, Value};

use crate::palette::{self, Overrides, Palette};

/// What happens when the mouse is released after drawing a new selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AfterSelect {
    #[default]
    Edit,
    Instant,
}

impl AfterSelect {
    fn as_str(self) -> &'static str {
        match self {
            AfterSelect::Edit => "edit",
            AfterSelect::Instant => "instant",
        }
    }
}

/// The preferences that can be changed from the toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub after_select: AfterSelect,
    /// Whether to show the magnifier while drawing or resizing a selection.
    pub magnifier: bool,
    /// `None` if the file names no valid theme, which saving then leaves alone.
    pub theme: Option<&'static str>,
    /// Whether recordings include what plays through the speakers.
    pub record_audio: bool,
    /// Whether recordings include the microphone.
    pub record_microphone: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            after_select: AfterSelect::default(),
            magnifier: true,
            theme: None,
            record_audio: false,
            record_microphone: false,
        }
    }
}

/// Everything read from the config file.
#[derive(Debug, PartialEq, Eq)]
pub struct Config {
    pub settings: Settings,
    /// The theme with `overrides` applied.
    pub palette: Palette,
    pub overrides: Overrides,
    /// `None` only if no folder is configured and the home folder is unknown.
    pub save_folder: Option<PathBuf>,
    /// Where recordings go. `None` under the same condition as `save_folder`.
    pub video_folder: Option<PathBuf>,
    pub replay: ReplaySettings,
}

/// How the replay buffer runs. Set in the config file only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaySettings {
    /// How much a save keeps, in seconds.
    pub length: u32,
    /// Whether it records what plays through the speakers.
    pub audio: bool,
    /// A monitor name, or `None` for the one focused when it starts.
    pub monitor: Option<String>,
}

impl ReplaySettings {
    pub const LENGTHS: std::ops::RangeInclusive<i64> = 5..=1800;
}

impl Default for ReplaySettings {
    fn default() -> Self {
        ReplaySettings { length: 120, audio: true, monitor: None }
    }
}

#[cfg(windows)]
fn config_path() -> Option<PathBuf> {
    Some(gtk::glib::user_config_dir().join("cot").join("config.toml"))
}

#[cfg(windows)]
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from)
}

#[cfg(not(windows))]
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

#[cfg(not(windows))]
fn config_path() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(config.join("cot").join("config.toml"))
}

fn default_save_folder(home: Option<&Path>) -> Option<PathBuf> {
    Some(home?.join("Pictures").join("Screenshots"))
}

fn default_video_folder(home: Option<&Path>) -> Option<PathBuf> {
    Some(home?.join("Videos").join("Screencasts"))
}

/// Resolves a configured folder: absolute, or starting with `~/` (or `~\\`
/// on Windows).
fn expand_folder(text: &str, home: Option<&Path>) -> Option<PathBuf> {
    let separators: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    let path = match text.strip_prefix('~') {
        Some("") => home?.to_path_buf(),
        Some(rest) => home?.join(rest.strip_prefix(separators)?),
        None => PathBuf::from(text),
    };
    path.is_absolute().then_some(path)
}

impl Config {
    /// Reads the config. Whatever is invalid keeps its default and is reported
    /// in the returned warnings, so a typo can't stop a screenshot.
    fn parse(text: &str, home: Option<&Path>) -> (Config, Vec<String>) {
        let mut config = Config {
            settings: Settings::default(),
            palette: Palette::default(),
            overrides: Overrides::default(),
            save_folder: default_save_folder(home),
            video_folder: default_video_folder(home),
            replay: ReplaySettings::default(),
        };
        let mut warnings = Vec::new();
        let doc = match text.parse::<DocumentMut>() {
            Ok(doc) => doc,
            Err(e) => {
                warnings.push(format!("the file is not valid TOML, using defaults: {e}"));
                return (config, warnings);
            }
        };

        // Read first, so [colors] overrides it wherever each appears in the file.
        if let Some(item) = doc.get("theme") {
            match item.as_str().and_then(palette::named) {
                Some((name, theme)) => {
                    config.settings.theme = Some(name);
                    config.palette = theme;
                }
                None => warnings.push(format!("theme must be one of: {}", palette::theme_names())),
            }
        }

        for (key, item) in doc.iter() {
            let mut invalid = |expected: &str| warnings.push(format!("{key} must be {expected}"));
            match key {
                "after_select" => match item.as_str() {
                    Some("edit") => config.settings.after_select = AfterSelect::Edit,
                    Some("instant") => config.settings.after_select = AfterSelect::Instant,
                    _ => invalid("\"edit\" or \"instant\""),
                },
                "magnifier" => match item.as_bool() {
                    Some(on) => config.settings.magnifier = on,
                    None => invalid("true or false"),
                },
                "save_folder" => match item.as_str().and_then(|text| expand_folder(text, home)) {
                    Some(folder) => config.save_folder = Some(folder),
                    None => invalid("an absolute path or one starting with ~/"),
                },
                "video_folder" => match item.as_str().and_then(|text| expand_folder(text, home)) {
                    Some(folder) => config.video_folder = Some(folder),
                    None => invalid("an absolute path or one starting with ~/"),
                },
                "record_audio" => match item.as_bool() {
                    Some(on) => config.settings.record_audio = on,
                    None => invalid("true or false"),
                },
                "record_microphone" => match item.as_bool() {
                    Some(on) => config.settings.record_microphone = on,
                    None => invalid("true or false"),
                },
                "replay_length" => match item.as_integer().filter(|n| ReplaySettings::LENGTHS.contains(n)) {
                    Some(seconds) => config.replay.length = seconds as u32,
                    None => invalid("a number of seconds from 5 to 1800"),
                },
                "replay_audio" => match item.as_bool() {
                    Some(on) => config.replay.audio = on,
                    None => invalid("true or false"),
                },
                "replay_monitor" => match item.as_str().filter(|name| !name.trim().is_empty()) {
                    Some(name) => config.replay.monitor = Some(name.trim().to_owned()),
                    None => invalid("a monitor name, such as \"DP-1\""),
                },
                "theme" => {}
                "colors" => read_colors(item, &mut config.overrides, &mut warnings),
                _ => warnings.push(format!("unknown setting {key}")),
            }
        }
        config.palette = config.overrides.apply(config.palette);
        (config, warnings)
    }

    pub fn load() -> Config {
        let text = config_path().and_then(|path| fs::read_to_string(path).ok()).unwrap_or_default();
        let (config, warnings) = Config::parse(&text, home_dir().as_deref());
        for warning in warnings {
            eprintln!("cot: config: {warning}");
        }
        config
    }
}

fn read_colors(item: &Item, overrides: &mut Overrides, warnings: &mut Vec<String>) {
    let Some(table) = item.as_table_like() else {
        warnings.push("colors must be a table".into());
        return;
    };
    for (key, value) in table.iter() {
        let slot = match key {
            "selection" => &mut overrides.selection,
            "surface" => &mut overrides.surface,
            "text" => &mut overrides.text,
            "annotation" => &mut overrides.annotation,
            _ => {
                warnings.push(format!("unknown color {key}"));
                continue;
            }
        };
        match value.as_str().and_then(palette::parse_hex) {
            Some(color) => *slot = Some(color),
            None => warnings.push(format!("colors.{key} must look like \"#RRGGBB\"")),
        }
    }
}

/// Changes a top-level value, leaving any comment on its line in place.
fn set_value(doc: &mut DocumentMut, key: &str, new: impl Into<Value>) {
    let mut new = new.into();
    match doc.get_mut(key).and_then(Item::as_value_mut) {
        Some(existing) => {
            *new.decor_mut() = existing.decor().clone();
            *existing = new;
        }
        None => doc[key] = Item::Value(new),
    }
}

impl Settings {
    /// Applies these settings to the text of a config file, keeping everything
    /// else in it as written.
    fn merged_into(&self, text: &str) -> Result<String, toml_edit::TomlError> {
        let mut doc = text.parse::<DocumentMut>()?;
        set_value(&mut doc, "after_select", self.after_select.as_str());
        set_value(&mut doc, "magnifier", self.magnifier);
        if let Some(theme) = self.theme {
            set_value(&mut doc, "theme", theme);
        }
        // Left out until it matters, as most people only take screenshots.
        for (key, on) in [("record_audio", self.record_audio), ("record_microphone", self.record_microphone)] {
            if on || doc.contains_key(key) {
                set_value(&mut doc, key, on);
            }
        }
        Ok(doc.to_string())
    }

    pub fn save(&self) -> io::Result<()> {
        let path = config_path().ok_or(io::ErrorKind::NotFound)?;
        let existing = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        // A broken file is left for the user to fix rather than replaced.
        let merged = self.merged_into(&existing).map_err(io::Error::other)?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        // Written in place, as the file may be a symlink into a dotfiles repo.
        fs::write(path, merged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Absolute on either system, so that `~/` resolves.
    fn home() -> Option<&'static Path> {
        Some(Path::new(if cfg!(windows) { "C:\\home\\me" } else { "/home/me" }))
    }

    fn parse(text: &str) -> (Config, Vec<String>) {
        Config::parse(text, home())
    }

    #[test]
    fn an_empty_file_means_defaults() {
        let (config, warnings) = parse("");
        assert!(warnings.is_empty());
        assert_eq!(config.settings, Settings::default());
        assert!(config.settings.magnifier);
        assert_eq!(config.settings.after_select, AfterSelect::Edit);
        assert_eq!(config.palette, Palette::default());
        assert_eq!(config.save_folder, home().map(|home| home.join("Pictures").join("Screenshots")));
    }

    #[test]
    fn reads_every_setting() {
        let (config, warnings) = parse(
            r##"
            after_select = "instant"  # copy straight away
            magnifier = false
            save_folder = "~/shots"

            [colors]
            selection = "#112233"
            surface = "#445566"
            text = "#778899"
            annotation = "#aabbcc"
            "##,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(config.settings, Settings { after_select: AfterSelect::Instant, magnifier: false, ..Settings::default() });
        assert_eq!(config.save_folder, home().map(|home| home.join("shots")));
        assert_eq!(
            config.palette,
            Palette { selection: 0x112233, surface: 0x445566, text: 0x778899, annotation: 0xAABBCC }
        );
    }

    #[test]
    fn colors_left_out_stay_at_their_defaults() {
        let (config, warnings) = parse("[colors]\nselection = \"#112233\"\n");
        assert!(warnings.is_empty());
        assert_eq!(config.palette, Palette { selection: 0x112233, ..Palette::default() });
    }

    #[test]
    fn a_theme_sets_every_color() {
        let (config, warnings) = parse("theme = \"ultraviolet\"\n");
        assert!(warnings.is_empty());
        assert_eq!(config.palette, palette::theme("ultraviolet").unwrap());
    }

    #[test]
    fn colors_override_only_their_part_of_the_theme() {
        let (config, warnings) = parse("theme = \"graphite-mono\"\n[colors]\nselection = \"#112233\"\n");
        assert!(warnings.is_empty());
        let theme = palette::theme("graphite-mono").unwrap();
        assert_eq!(config.palette, Palette { selection: 0x112233, ..theme });
    }

    #[test]
    fn colors_override_the_theme_even_when_written_first() {
        let (config, _) = parse("colors = { text = \"#112233\" }\ntheme = \"ultraviolet\"\n");
        let theme = palette::theme("ultraviolet").unwrap();
        assert_eq!(config.palette, Palette { text: 0x112233, ..theme });
    }

    #[test]
    fn a_bad_color_falls_back_to_the_theme_not_hot_coral() {
        let (config, warnings) = parse("theme = \"ultraviolet\"\n[colors]\nselection = \"red\"\n");
        assert_eq!(warnings.len(), 1);
        assert_eq!(config.palette, palette::theme("ultraviolet").unwrap());
    }

    #[test]
    fn saving_keeps_the_theme() {
        let merged = Settings::default().merged_into("theme = \"ultraviolet\"\n").unwrap();
        assert!(merged.contains("theme = \"ultraviolet\""));
    }

    #[test]
    fn a_chosen_theme_replaces_the_old_one_and_keeps_colors() {
        let settings = Settings { theme: Some("graphite-mono"), ..Settings::default() };
        let original = "theme = \"ultraviolet\" # mine\n[colors]\nselection = \"#112233\"\n";
        let merged = settings.merged_into(original).unwrap();
        assert!(merged.contains("theme = \"graphite-mono\" # mine"), "{merged}");
        let (config, warnings) = parse(&merged);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(config.palette, Palette { selection: 0x112233, ..palette::theme("graphite-mono").unwrap() });
    }

    #[test]
    fn saving_leaves_an_unknown_theme_for_the_user_to_fix() {
        let (config, _) = parse("theme = \"sparkle\"\n");
        let merged = config.settings.merged_into("theme = \"sparkle\"\n").unwrap();
        assert!(merged.contains("theme = \"sparkle\""));
    }

    #[test]
    fn a_bad_value_warns_and_keeps_the_default() {
        for text in [
            "after_select = \"sometimes\"",
            "after_select = 3",
            "magnifier = \"no\"",
            "save_folder = \"relative/path\"",
            "save_folder = \"~other/shots\"",
            "save_folder = 5",
            "theme = \"sparkle\"",
            "theme = 3",
            "colors = \"red\"",
            "[colors]\nselection = \"red\"",
            "[colors]\nsparkle = \"#112233\"",
            "typo = true",
        ] {
            let (config, warnings) = parse(text);
            assert_eq!(warnings.len(), 1, "{text}: {warnings:?}");
            assert_eq!(config.settings, Settings::default(), "{text}");
            assert_eq!(config.palette, Palette::default(), "{text}");
            assert_eq!(config.save_folder, default_save_folder(home()), "{text}");
        }
    }

    #[test]
    fn one_bad_value_does_not_affect_the_others() {
        let (config, warnings) = parse("magnifier = \"no\"\nafter_select = \"instant\"\n");
        assert_eq!(warnings.len(), 1);
        assert_eq!(config.settings.after_select, AfterSelect::Instant);
    }

    #[test]
    fn a_broken_file_warns_and_uses_defaults() {
        let (config, warnings) = parse("this is not toml");
        assert_eq!(warnings.len(), 1);
        assert_eq!(config.settings, Settings::default());
    }

    // Their paths are only absolute on Unix.
    #[cfg(unix)]
    #[test]
    fn folders_can_be_absolute_or_under_home() {
        assert_eq!(expand_folder("/mnt/shots", home()), Some(PathBuf::from("/mnt/shots")));
        assert_eq!(expand_folder("~", home()), Some(PathBuf::from("/home/me")));
        assert_eq!(expand_folder("~/a/b", home()), Some(PathBuf::from("/home/me/a/b")));
        assert_eq!(expand_folder("~/a", None), None);
        assert_eq!(expand_folder("", home()), None);
    }

    // Their paths are only absolute on Unix.
    #[cfg(unix)]
    #[test]
    fn no_home_and_no_folder_means_no_save_folder() {
        assert_eq!(Config::parse("", None).0.save_folder, None);
        let (config, _) = Config::parse("save_folder = \"/mnt/shots\"", None);
        assert_eq!(config.save_folder, Some(PathBuf::from("/mnt/shots")));
    }

    #[test]
    fn reads_record_audio() {
        assert!(!parse("").0.settings.record_audio);
        let (config, warnings) = parse("record_audio = true");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(config.settings.record_audio);
        let (config, warnings) = parse("record_audio = \"yes\"");
        assert_eq!(warnings, ["record_audio must be true or false"]);
        assert!(!config.settings.record_audio);
    }

    #[test]
    fn saves_record_audio_only_once_it_matters() {
        assert!(!Settings::default().merged_into("").unwrap().contains("record_audio"));
        let on = Settings { record_audio: true, ..Settings::default() };
        let merged = on.merged_into("").unwrap();
        assert!(parse(&merged).0.settings.record_audio, "{merged}");
        let merged = Settings::default().merged_into(&merged).unwrap();
        assert!(merged.contains("record_audio = false"), "{merged}");
    }

    #[test]
    fn the_microphone_is_off_until_turned_on() {
        assert!(!parse("").0.settings.record_microphone);
        assert!(!parse("record_audio = true").0.settings.record_microphone);
        assert!(!Settings::default().merged_into("").unwrap().contains("record_microphone"));
        let (config, warnings) = parse("record_microphone = true");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(config.settings.record_microphone);
        let (config, warnings) = parse("record_microphone = 1");
        assert_eq!(warnings, ["record_microphone must be true or false"]);
        assert!(!config.settings.record_microphone);
    }

    #[test]
    fn reads_the_replay_settings() {
        assert_eq!(parse("").0.replay, ReplaySettings::default());
        let (config, warnings) = parse("replay_length = 300\nreplay_audio = false\nreplay_monitor = \"DP-1\"");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(config.replay, ReplaySettings { length: 300, audio: false, monitor: Some("DP-1".into()) });
    }

    #[test]
    fn a_bad_replay_setting_keeps_its_default() {
        for text in ["replay_length = 0", "replay_length = 99999", "replay_length = \"2m\"", "replay_audio = 1", "replay_monitor = \" \""] {
            let (config, warnings) = parse(text);
            assert_eq!(warnings.len(), 1, "{text}");
            assert_eq!(config.replay, ReplaySettings::default(), "{text}");
        }
    }

    #[test]
    fn reads_the_video_folder() {
        let (config, warnings) = parse("video_folder = \"~/clips\"");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(config.video_folder, home().map(|home| home.join("clips")));
        assert_eq!(parse("").0.video_folder, home().map(|home| home.join("Videos").join("Screencasts")));
        let (config, warnings) = parse("video_folder = \"clips\"");
        assert_eq!(warnings.len(), 1);
        assert_eq!(config.video_folder, default_video_folder(home()));
    }

    #[cfg(windows)]
    #[test]
    fn windows_folders_can_be_absolute_or_under_home() {
        let home = Some(Path::new("C:\\Users\\me"));
        assert_eq!(expand_folder("D:\\shots", home), Some(PathBuf::from("D:\\shots")));
        assert_eq!(expand_folder("~\\a\\b", home), Some(PathBuf::from("C:\\Users\\me\\a\\b")));
        assert_eq!(expand_folder("~/a", home), Some(PathBuf::from("C:\\Users\\me\\a")));
        assert_eq!(expand_folder("\\shots", home), None);
    }

    #[test]
    fn saved_settings_round_trip() {
        for after_select in [AfterSelect::Edit, AfterSelect::Instant] {
            for magnifier in [true, false] {
                let settings = Settings { after_select, magnifier, theme: Some("ultraviolet"), record_audio: magnifier, record_microphone: !magnifier };
                let text = settings.merged_into("").unwrap();
                assert_eq!(parse(&text).0.settings, settings);
            }
        }
    }

    #[test]
    fn saving_keeps_comments_and_other_settings() {
        let original = "# my screenshots\nmagnifier = true # keep this on\nsave_folder = \"~/shots\"\n\n[colors]\n# brand red\nselection = \"#112233\"\n";
        let settings = Settings { after_select: AfterSelect::Instant, magnifier: false, ..Settings::default() };
        let merged = settings.merged_into(original).unwrap();
        assert!(merged.contains("# my screenshots"));
        assert!(merged.contains("magnifier = false # keep this on"), "{merged}");
        assert!(merged.contains("save_folder = \"~/shots\""));
        assert!(merged.contains("# brand red"));
        let (config, warnings) = parse(&merged);
        assert!(warnings.is_empty(), "{warnings:?}: {merged}");
        assert_eq!(config.settings, settings);
        assert_eq!(config.palette.selection, 0x112233);
    }

    #[test]
    fn saving_refuses_to_touch_a_broken_file() {
        assert!(Settings::default().merged_into("this is not toml").is_err());
    }
}
