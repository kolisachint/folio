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
    /// Font size in points.
    pub size: f32,
    /// Side margins in pixels.
    pub margins: u32,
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
            debug: Debug::default(),
            touch: toml::Table::new(),
        }
    }
}

impl Default for Reader {
    fn default() -> Self {
        Reader {
            size: 18.0,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_gives_defaults() {
        let (c, err) = Config::parse("");
        assert!(err.is_none());
        assert_eq!(c.reader.size, 18.0);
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
        assert_eq!(c.reader.size, 18.0);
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
}
