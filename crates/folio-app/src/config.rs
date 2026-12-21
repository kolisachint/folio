//! `config.toml` parsing (design §7.3).
//!
//! Missing keys take their defaults. A broken file gives all defaults plus
//! the parse error as a string, so the device still boots.

use serde::Deserialize;
use std::path::Path;

/// Parsed `config.toml`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Optional fallback Wi-Fi network, used only if the saved one fails.
    pub wifi: Option<Wifi>,
    pub reader: Reader,
    pub power: PowerConfig,
    pub display: DisplayConfig,
    pub debug: Debug,
    /// Touch key mapping. Kept as raw TOML; keys are decided in M2.
    pub touch: toml::Table,
}

/// The `[wifi]` table. Missing fields are empty strings.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Wifi {
    pub ssid: String,
    pub psk: String,
}

/// The `[reader]` table.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default)]
pub struct Reader {
    /// Font size in pixels. The reader's Aa buttons step through
    /// `app::FONT_STEPS`, and this is the saved step.
    pub size: f32,
    /// Side margins in pixels.
    pub margins: u32,
}

/// The `[power]` table (AGENTS.md: the power button is broken).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PowerConfig {
    /// Keep powerd's own screensaver and auto-suspend blocked (`preventScreenSaver 1`).
    ///
    /// Default true. The power button is broken, so a real suspend can only be
    /// undone by a fully drained battery and the charger. Leave this true. The
    /// launchers set `preventScreenSaver 1` again before they start the stock UI,
    /// whatever this value is.
    pub keep_awake: bool,
    /// Soft-sleep after this many minutes with no touch or upload activity.
    /// Default 10. 0 means never. Soft sleep is not a suspend: see AGENTS.md.
    pub sleep_after_minutes: u32,
}

/// Screen orientation. Landscape is the device turned clockwise (USB port
/// on the left): the screen is 800 wide and 600 tall.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    #[default]
    Portrait,
    Landscape,
}

impl Orientation {
    /// The value written to `config.toml`.
    pub fn as_str(self) -> &'static str {
        match self {
            Orientation::Portrait => "portrait",
            Orientation::Landscape => "landscape",
        }
    }

    /// The other orientation.
    pub fn flipped(self) -> Orientation {
        match self {
            Orientation::Portrait => Orientation::Landscape,
            Orientation::Landscape => Orientation::Portrait,
        }
    }
}

/// The `[display]` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct DisplayConfig {
    /// `"portrait"` (default) or `"landscape"`. Set by the Library's
    /// rotate button and restored at start.
    pub orientation: Orientation,
}

/// The `[debug]` table. Development only (M3–M4).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Debug {
    /// Book to open at start, relative to `books/`.
    pub open: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            wifi: None,
            reader: Reader::default(),
            power: PowerConfig::default(),
            display: DisplayConfig::default(),
            debug: Debug::default(),
            touch: toml::Table::new(),
        }
    }
}

impl Default for PowerConfig {
    fn default() -> Self {
        PowerConfig {
            keep_awake: true,
            sleep_after_minutes: 10,
        }
    }
}

impl Default for Reader {
    fn default() -> Self {
        Reader {
            size: 26.0,
            margins: 40,
        }
    }
}

impl Config {
    /// Parse config text. On error, returns defaults plus the error message.
    pub fn parse(text: &str) -> (Config, Option<String>) {
        match toml::from_str::<Config>(text) {
            Ok(config) => (config, None),
            Err(e) => (Config::default(), Some(e.to_string())),
        }
    }

    /// Save the reader font size (in pixels) to `[reader] size` in the file.
    ///
    /// Other keys are kept, but comments in the file are not, because the file
    /// is rewritten from its parsed form. A file that does not parse is left
    /// alone, and an error is returned. The write goes through a temp file.
    pub fn save_reader_size(path: &Path, px: f32) -> Result<(), String> {
        save_key(
            path,
            "reader",
            "size",
            toml::Value::Integer(px.round() as i64),
        )
    }

    /// Save the orientation to `[display] orientation` in the file, the same
    /// way as [`Config::save_reader_size`].
    pub fn save_orientation(path: &Path, orientation: Orientation) -> Result<(), String> {
        save_key(
            path,
            "display",
            "orientation",
            toml::Value::String(orientation.as_str().to_string()),
        )
    }

    /// Load the config file. A missing file gives defaults and no error.
    pub fn load(path: &Path) -> (Config, Option<String>) {
        match std::fs::read_to_string(path) {
            Ok(text) => Config::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Config::default(), None),
            Err(e) => (
                Config::default(),
                Some(format!("cannot read {}: {e}", path.display())),
            ),
        }
    }
}

/// Sets `[table] key = value` in the file and keeps the other keys. A file
/// that does not parse is left alone. The write goes through a temp file.
fn save_key(path: &Path, table_name: &str, key: &str, value: toml::Value) -> Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let mut table: toml::Table = if text.trim().is_empty() {
        toml::Table::new()
    } else {
        text.parse()
            .map_err(|e| format!("config not saved, it does not parse: {e}"))?
    };
    let entry = table
        .entry(table_name)
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    let Some(entry) = entry.as_table_mut() else {
        return Err(format!("config not saved: [{table_name}] is not a table"));
    };
    entry.insert(key.to_string(), value);
    let out = toml::to_string(&table).map_err(|e| e.to_string())?;
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);
    std::fs::write(&tmp, out).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_gives_defaults() {
        let (c, err) = Config::parse("");
        assert!(err.is_none());
        assert_eq!(c.reader.size, 26.0);
        assert_eq!(c.reader.margins, 40);
        assert!(c.wifi.is_none());
        assert!(c.debug.open.is_none());
        assert!(c.touch.is_empty());
    }

    #[test]
    fn full_example_parses() {
        let text = r#"
[wifi]
ssid = "HomeNetwork"
psk  = "changeme"

[reader]
size = 20
margins = 50

[debug]
open = "books/sample.epub"

[touch]
left = "prev"
"#;
        let (c, err) = Config::parse(text);
        assert!(err.is_none(), "{err:?}");
        let wifi = c.wifi.expect("wifi present");
        assert_eq!(wifi.ssid, "HomeNetwork");
        assert_eq!(wifi.psk, "changeme");
        assert_eq!(c.reader.size, 20.0);
        assert_eq!(c.reader.margins, 50);
        assert_eq!(c.debug.open.as_deref(), Some("books/sample.epub"));
        assert_eq!(c.touch.get("left").and_then(|v| v.as_str()), Some("prev"));
    }

    #[test]
    fn power_defaults_keep_the_device_awake() {
        let (c, err) = Config::parse("");
        assert!(err.is_none());
        assert!(c.power.keep_awake);
    }

    #[test]
    fn power_table_parses() {
        let (c, err) = Config::parse("[power]\nkeep_awake = false\nsleep_after_minutes = 0\n");
        assert!(err.is_none(), "{err:?}");
        assert!(!c.power.keep_awake);
        assert_eq!(c.power.sleep_after_minutes, 0);
    }

    #[test]
    fn sleep_after_defaults_to_ten_minutes() {
        let (c, err) = Config::parse("[power]\nkeep_awake = true\n");
        assert!(err.is_none());
        assert_eq!(c.power.sleep_after_minutes, 10);
    }

    #[test]
    fn fractional_size_parses() {
        let (c, err) = Config::parse("[reader]\nsize = 17.5\n");
        assert!(err.is_none());
        assert_eq!(c.reader.size, 17.5);
        assert_eq!(c.reader.margins, 40);
    }

    #[test]
    fn partial_tables_keep_other_defaults() {
        let (c, err) = Config::parse("[reader]\nmargins = 12\n");
        assert!(err.is_none());
        assert_eq!(c.reader.size, 26.0);
        assert_eq!(c.reader.margins, 12);
    }

    #[test]
    fn broken_toml_gives_defaults_and_error() {
        let (c, err) = Config::parse("[reader\nsize = ");
        assert!(err.is_some());
        assert_eq!(c.reader, Reader::default());
        assert!(c.wifi.is_none());
    }

    #[test]
    fn wrong_type_gives_defaults_and_error() {
        let (c, err) = Config::parse("[reader]\nmargins = \"wide\"\n");
        assert!(err.is_some());
        assert_eq!(c.reader.margins, 40);
    }

    #[test]
    fn missing_file_is_defaults_without_error() {
        let dir = tempfile::tempdir().unwrap();
        let (c, err) = Config::load(&dir.path().join("config.toml"));
        assert!(err.is_none());
        assert_eq!(c, Config::default());
    }

    #[test]
    fn load_reads_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[reader]\nsize = 22\n").unwrap();
        let (c, err) = Config::load(&path);
        assert!(err.is_none());
        assert_eq!(c.reader.size, 22.0);
    }

    #[test]
    fn load_broken_file_reports_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "this is = = not toml").unwrap();
        let (c, err) = Config::load(&path);
        assert!(err.is_some());
        assert_eq!(c, Config::default());
    }

    #[test]
    fn orientation_defaults_to_portrait_and_parses_landscape() {
        let (c, err) = Config::parse("");
        assert!(err.is_none());
        assert_eq!(c.display.orientation, Orientation::Portrait);
        let (c, err) = Config::parse("[display]\norientation = \"landscape\"\n");
        assert!(err.is_none(), "{err:?}");
        assert_eq!(c.display.orientation, Orientation::Landscape);
    }

    #[test]
    fn save_orientation_round_trips_and_keeps_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[reader]\nsize = 30\n").unwrap();
        Config::save_orientation(&path, Orientation::Landscape).unwrap();
        let (c, err) = Config::load(&path);
        assert!(err.is_none(), "{err:?}");
        assert_eq!(c.display.orientation, Orientation::Landscape);
        assert_eq!(c.reader.size, 30.0);
        Config::save_orientation(&path, Orientation::Portrait).unwrap();
        assert_eq!(
            Config::load(&path).0.display.orientation,
            Orientation::Portrait
        );
    }
}
