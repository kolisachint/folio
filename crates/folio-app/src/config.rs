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
    /// The `[wifi]` table. Parsed, but nothing connects to it: Wi-Fi is switched
    /// on by the Wi-Fi button (the upload page) and uses the network the Kindle
    /// already has.
    pub wifi: Option<Wifi>,
    pub reader: Reader,
    pub power: PowerConfig,
    pub display: DisplayConfig,
    pub ui: Ui,
    pub debug: Debug,
    /// The `[touch]` table, kept as raw TOML. Parsed but not read: the touch
    /// areas are the screen's own, not configurable.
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
    /// Side margins in pixels. Default 12.
    pub margins: u32,
    /// Marker written with the margins once they are on the 12 px default
    /// scheme. A file without it that says `margins = 40` was written by an
    /// older Folio (whose default was 40), so it is read as 12.
    pub margins_v2: bool,
    /// Typeface of the reader text: `"book"` (default), `"clear"` or `"kids"`.
    pub font: FontFamily,
    /// Line spacing: `"close"` (default) or `"wide"`.
    pub spacing: Spacing,
    /// Body-text contrast: a whole number from 0 to 3 (default
    /// [`DEFAULT_CONTRAST`]). Higher levels blend each glyph's coverage
    /// through a curve that darkens thin strokes, so text reads crisper
    /// on the gray panel; 0 is no curve, exactly the uncurved rendering.
    /// Book body text only: menus, gray text, pictures and covers are
    /// drawn as before at every level.
    pub contrast: u8,
}

/// The reader's typeface, as written in `[reader] font`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontFamily {
    /// The book face (serif).
    #[default]
    Book,
    /// The plain sans-serif face.
    Clear,
    /// The rounded face for children.
    Kids,
}

impl FontFamily {
    /// The value written to `config.toml`.
    pub fn as_str(self) -> &'static str {
        match self {
            FontFamily::Book => "book",
            FontFamily::Clear => "clear",
            FontFamily::Kids => "kids",
        }
    }

    /// Position in the prototype's font list (book 0, clear 1, kids 2). Part
    /// of the page-count cache key.
    pub fn index(self) -> u8 {
        match self {
            FontFamily::Book => 0,
            FontFamily::Clear => 1,
            FontFamily::Kids => 2,
        }
    }
}

/// The reader's line spacing, as written in `[reader] spacing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Spacing {
    #[default]
    Close,
    Wide,
}

impl Spacing {
    /// The value written to `config.toml`.
    pub fn as_str(self) -> &'static str {
        match self {
            Spacing::Close => "close",
            Spacing::Wide => "wide",
        }
    }
}

/// The `[ui]` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Ui {
    /// True once the first-run tip has been dismissed. Default false.
    pub tip_seen: bool,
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
    /// Real suspend after 30 minutes idle (the guarded path in
    /// `folio_hal::suspend`). Default true, but real sleep also needs
    /// the charger-wake pass note (`state/charger-wake-ok`, written by
    /// the one-off device test) to validate against the running
    /// kernel: without a valid note Folio stays in soft sleep. Setting
    /// this false turns real sleep off; a malformed value also means
    /// false, never the default.
    pub real_sleep: bool,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct DisplayConfig {
    /// `"portrait"` (default) or `"landscape"`. Set by the Library's
    /// rotate button and restored at start.
    pub orientation: Orientation,
    /// A full e-ink refresh every this many page turns, from 1 to 50. The
    /// default is 6. 1 means a full refresh on every turn, which is the
    /// cleanest picture and the slowest.
    pub full_every: u32,
}

/// Default for `[display] full_every`.
pub const DEFAULT_FULL_EVERY: u32 = 6;
/// Range allowed for `[display] full_every`.
pub const FULL_EVERY_RANGE: std::ops::RangeInclusive<u32> = 1..=50;

impl Default for DisplayConfig {
    fn default() -> Self {
        DisplayConfig {
            orientation: Orientation::default(),
            full_every: DEFAULT_FULL_EVERY,
        }
    }
}

/// The `[debug]` table. For development: `open` is a book (relative to
/// `books/`) that opens at start.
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
            ui: Ui::default(),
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
            real_sleep: true,
        }
    }
}

impl Default for Reader {
    fn default() -> Self {
        Reader {
            size: 26.0,
            margins: DEFAULT_MARGINS,
            margins_v2: false,
            font: FontFamily::default(),
            spacing: Spacing::default(),
            contrast: DEFAULT_CONTRAST,
        }
    }
}

/// Default `[reader] contrast`: the middle curve, picked from renders at
/// sizes 20 to 40 in both body faces (see `CONTRAST_EXPONENTS` in
/// folio-layout). 0 turns the curve off.
pub const DEFAULT_CONTRAST: u8 = 2;
/// Range allowed for `[reader] contrast`.
pub const CONTRAST_RANGE: std::ops::RangeInclusive<u8> = 0..=3;

/// Reader side margins, in pixels. The screen is small: the text uses most of it.
pub const DEFAULT_MARGINS: u32 = 12;
/// The side margin older Folio versions used and wrote to `config.toml`.
const OLD_DEFAULT_MARGINS: u32 = 40;

impl Config {
    /// Parse config text. On error, returns defaults plus the error message.
    /// An old `margins = 40` without the `margins_v2` marker becomes 12
    /// (see [`Config::margins_migrated`]).
    ///
    /// A value outside its choices (an unknown `font`, a `full_every` of 0)
    /// is not an error: that one key takes its default and the returned
    /// message says which, so the rest of the file still applies.
    pub fn parse(text: &str) -> (Config, Option<String>) {
        let mut table: toml::Table = match text.parse() {
            Ok(table) => table,
            Err(e) => return (Config::default(), Some(e.to_string())),
        };
        // A malformed `real_sleep` means false, not the (true) default:
        // dropping the key below would otherwise hide the mistake.
        let real_sleep_bad = table
            .get("power")
            .and_then(|v| v.as_table())
            .and_then(|t| t.get("real_sleep"))
            .is_some_and(|v| !v.is_bool());
        let warnings = drop_unknown_values(&mut table);
        let checked = toml::to_string(&table)
            .map_err(|e| e.to_string())
            .and_then(|text| toml::from_str::<Config>(&text).map_err(|e| e.to_string()));
        let mut config = match checked {
            Ok(config) => config,
            Err(e) => return (Config::default(), Some(e)),
        };
        if real_sleep_bad {
            config.power.real_sleep = false;
        }
        if config.margins_migrated() {
            config.reader.margins = DEFAULT_MARGINS;
        }
        let warning = (!warnings.is_empty()).then(|| warnings.join("; "));
        (config, warning)
    }

    /// True when the file holds the old default margin (40) and no
    /// `margins_v2` marker: it was written by an older Folio, not chosen.
    /// `parse` then uses 12, and the app writes 12 and the marker back.
    pub fn margins_migrated(&self) -> bool {
        !self.reader.margins_v2 && self.reader.margins == OLD_DEFAULT_MARGINS
    }

    /// True when the margins came from the old default and must be written
    /// back (12 and the marker) so the file says what is used.
    pub fn needs_margin_write(text: &str) -> bool {
        toml::from_str::<Config>(text).is_ok_and(|c| c.margins_migrated())
    }

    /// Writes `[reader] margins = 12` and `margins_v2 = true`.
    pub fn save_migrated_margins(path: &Path) -> Result<(), String> {
        save_key(
            path,
            "reader",
            "margins",
            toml::Value::Integer(i64::from(DEFAULT_MARGINS)),
        )?;
        save_key(path, "reader", "margins_v2", toml::Value::Boolean(true))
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

    /// Save the typeface and line spacing to `[reader] font` and
    /// `[reader] spacing`, the same way as [`Config::save_reader_size`].
    pub fn save_font_and_spacing(
        path: &Path,
        font: FontFamily,
        spacing: Spacing,
    ) -> Result<(), String> {
        save_key(
            path,
            "reader",
            "font",
            toml::Value::String(font.as_str().to_string()),
        )?;
        save_key(
            path,
            "reader",
            "spacing",
            toml::Value::String(spacing.as_str().to_string()),
        )
    }

    /// Save `[ui] tip_seen`, the same way as [`Config::save_reader_size`].
    pub fn save_tip_seen(path: &Path, seen: bool) -> Result<(), String> {
        save_key(path, "ui", "tip_seen", toml::Value::Boolean(seen))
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

/// A check on one value: true when it is one of the allowed choices.
type ValueCheck = fn(&toml::Value) -> bool;

/// The keys whose value is checked on its own: table, key, the test, and the
/// choices to name in the warning.
const CHECKED: [(&str, &str, ValueCheck, &str); 6] = [
    ("reader", "font", is_font_choice, "book, clear or kids"),
    ("reader", "spacing", is_spacing_choice, "close or wide"),
    (
        "reader",
        "contrast",
        is_contrast_choice,
        "a whole number from 0 to 3",
    ),
    (
        "display",
        "full_every",
        is_full_every,
        "a whole number from 1 to 50",
    ),
    ("ui", "tip_seen", is_bool, "true or false"),
    ("power", "real_sleep", is_bool, "true or false"),
];

fn is_font_choice(v: &toml::Value) -> bool {
    v.as_str()
        .is_some_and(|s| matches!(s, "book" | "clear" | "kids"))
}

fn is_spacing_choice(v: &toml::Value) -> bool {
    v.as_str().is_some_and(|s| matches!(s, "close" | "wide"))
}

fn is_contrast_choice(v: &toml::Value) -> bool {
    v.as_integer()
        .is_some_and(|n| u8::try_from(n).is_ok_and(|n| CONTRAST_RANGE.contains(&n)))
}

fn is_full_every(v: &toml::Value) -> bool {
    v.as_integer()
        .is_some_and(|n| FULL_EVERY_RANGE.contains(&u32::try_from(n).unwrap_or(0)))
}

fn is_bool(v: &toml::Value) -> bool {
    v.is_bool()
}

/// Removes each [`CHECKED`] value that is not one of its choices, so the
/// field takes its default. Returns one message per removed key.
fn drop_unknown_values(table: &mut toml::Table) -> Vec<String> {
    let mut warnings = Vec::new();
    for (section, key, is_ok, choices) in CHECKED {
        let Some(values) = table.get_mut(section).and_then(|v| v.as_table_mut()) else {
            continue;
        };
        let Some(value) = values.get(key) else {
            continue;
        };
        if !is_ok(value) {
            values.remove(key);
            warnings.push(format!(
                "[{section}] {key} is not {choices}, so the default is used"
            ));
        }
    }
    warnings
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
        assert_eq!(c.reader.margins, 12);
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
    fn real_sleep_defaults_on_but_malformed_means_off() {
        let (c, err) = Config::parse("");
        assert!(err.is_none());
        assert!(c.power.real_sleep, "on by default; the pass note locks it");
        let (c, err) = Config::parse("[power]\nreal_sleep = false\n");
        assert!(err.is_none(), "{err:?}");
        assert!(!c.power.real_sleep, "false in the config turns it off");
        let (c, err) = Config::parse("[power]\nreal_sleep = true\n");
        assert!(err.is_none(), "{err:?}");
        assert!(c.power.real_sleep);
        // A malformed (non-boolean) value means false, not the default,
        // with a warning naming the key.
        for bad in ["\"yes\"", "3"] {
            let (c, warning) = Config::parse(&format!("[power]\nreal_sleep = {bad}\n"));
            assert!(!c.power.real_sleep, "{bad} must mean off");
            assert!(warning.unwrap_or_default().contains("real_sleep"), "{bad}");
        }
    }

    #[test]
    fn fractional_size_parses() {
        let (c, err) = Config::parse("[reader]\nsize = 17.5\n");
        assert!(err.is_none());
        assert_eq!(c.reader.size, 17.5);
        assert_eq!(c.reader.margins, 12);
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
        assert_eq!(c.reader.margins, 12);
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

    #[test]
    fn old_default_margins_migrate_to_12_unless_marked() {
        let (c, _) = Config::parse("[reader]\nmargins = 40\n");
        assert_eq!(c.reader.margins, 12, "old default from an older Folio");
        assert!(Config::needs_margin_write("[reader]\nmargins = 40\n"));
        let (c, _) = Config::parse("[reader]\nmargins = 40\nmargins_v2 = true\n");
        assert_eq!(c.reader.margins, 40, "chosen after the change");
        assert!(!Config::needs_margin_write(
            "[reader]\nmargins = 40\nmargins_v2 = true\n"
        ));
        let (c, _) = Config::parse("[reader]\nmargins = 24\n");
        assert_eq!(c.reader.margins, 24, "any other value is kept");
        assert!(!Config::needs_margin_write("[reader]\nmargins = 24\n"));
        assert!(!Config::needs_margin_write(""));
    }

    #[test]
    fn migrated_margins_are_written_back_with_the_marker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[reader]\nsize = 30\nmargins = 40\n").unwrap();
        Config::save_migrated_margins(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!Config::needs_margin_write(&text));
        let (c, _) = Config::load(&path);
        assert_eq!((c.reader.margins, c.reader.size), (12, 30.0));
        assert!(c.reader.margins_v2);
    }

    #[test]
    fn typography_defaults_and_values_parse() {
        let (c, err) = Config::parse("");
        assert!(err.is_none());
        assert_eq!(c.reader.font, FontFamily::Book);
        assert_eq!(c.reader.spacing, Spacing::Close);
        let (c, err) = Config::parse("[reader]\nfont = \"kids\"\nspacing = \"wide\"\n");
        assert!(err.is_none(), "{err:?}");
        assert_eq!(c.reader.font, FontFamily::Kids);
        assert_eq!(c.reader.spacing, Spacing::Wide);
        assert_eq!(FontFamily::Clear.index(), 1);
    }

    #[test]
    fn unknown_typography_falls_back_with_a_warning_and_keeps_the_rest() {
        let text = "[reader]\nsize = 30\nfont = \"comic\"\nspacing = \"tight\"\n";
        let (c, warning) = Config::parse(text);
        assert_eq!(c.reader.font, FontFamily::Book);
        assert_eq!(c.reader.spacing, Spacing::Close);
        assert_eq!(c.reader.size, 30.0, "other keys still apply");
        let warning = warning.expect("a warning for each bad value");
        assert!(warning.contains("[reader] font"), "{warning}");
        assert!(warning.contains("[reader] spacing"), "{warning}");
    }

    #[test]
    fn wrong_type_for_typography_falls_back_too() {
        let (c, warning) = Config::parse("[reader]\nfont = 3\n");
        assert_eq!(c.reader.font, FontFamily::Book);
        assert!(warning.is_some());
    }

    #[test]
    fn full_every_defaults_to_six_and_accepts_one_to_fifty() {
        assert_eq!(Config::default().display.full_every, 6);
        for n in [1, 6, 50] {
            let (c, err) = Config::parse(&format!("[display]\nfull_every = {n}\n"));
            assert!(err.is_none(), "{err:?}");
            assert_eq!(c.display.full_every, n);
        }
    }

    #[test]
    fn full_every_out_of_range_falls_back_with_a_warning() {
        for bad in ["0", "51", "-2", "\"often\""] {
            let (c, warning) = Config::parse(&format!("[display]\nfull_every = {bad}\n"));
            assert_eq!(c.display.full_every, 6, "{bad}");
            let warning = warning.unwrap_or_else(|| panic!("{bad} gives a warning"));
            assert!(warning.contains("full_every"), "{warning}");
        }
    }

    #[test]
    fn contrast_defaults_and_accepts_zero_to_three() {
        assert_eq!(Config::default().reader.contrast, DEFAULT_CONTRAST);
        let (c, err) = Config::parse("[reader]\nsize = 30\n");
        assert!(err.is_none(), "{err:?}");
        assert_eq!(c.reader.contrast, DEFAULT_CONTRAST, "missing key");
        for n in 0..=3u8 {
            let (c, err) = Config::parse(&format!("[reader]\ncontrast = {n}\n"));
            assert!(err.is_none(), "{err:?}");
            assert_eq!(c.reader.contrast, n);
        }
    }

    #[test]
    fn contrast_out_of_range_or_malformed_falls_back_with_a_warning() {
        for bad in ["4", "-1", "1.5", "\"high\""] {
            let (c, warning) = Config::parse(&format!("[reader]\ncontrast = {bad}\n"));
            assert_eq!(c.reader.contrast, DEFAULT_CONTRAST, "{bad}");
            let warning = warning.unwrap_or_else(|| panic!("{bad} gives a warning"));
            assert!(warning.contains("[reader] contrast"), "{warning}");
        }
    }

    #[test]
    fn tip_seen_defaults_to_false_and_parses() {
        assert!(!Config::default().ui.tip_seen);
        let (c, err) = Config::parse("[ui]\ntip_seen = true\n");
        assert!(err.is_none(), "{err:?}");
        assert!(c.ui.tip_seen);
        let (c, warning) = Config::parse("[ui]\ntip_seen = \"yes\"\n");
        assert!(!c.ui.tip_seen);
        assert!(warning.is_some());
    }

    #[test]
    fn size_range_allows_twenty_to_fifty_six() {
        for px in [20.0, 56.0] {
            let (c, err) = Config::parse(&format!("[reader]\nsize = {px}\n"));
            assert!(err.is_none(), "{err:?}");
            assert_eq!(c.reader.size, px);
        }
    }

    #[test]
    fn save_font_and_spacing_keeps_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[reader]\nsize = 30\n[display]\nfull_every = 4\n").unwrap();
        Config::save_font_and_spacing(&path, FontFamily::Clear, Spacing::Wide).unwrap();
        let (c, err) = Config::load(&path);
        assert!(err.is_none(), "{err:?}");
        assert_eq!(c.reader.font, FontFamily::Clear);
        assert_eq!(c.reader.spacing, Spacing::Wide);
        assert_eq!(c.reader.size, 30.0);
        assert_eq!(c.display.full_every, 4);
    }

    #[test]
    fn save_tip_seen_writes_the_ui_table() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        Config::save_tip_seen(&path, true).unwrap();
        let (c, err) = Config::load(&path);
        assert!(err.is_none(), "{err:?}");
        assert!(c.ui.tip_seen);
        Config::save_tip_seen(&path, false).unwrap();
        assert!(!Config::load(&path).0.ui.tip_seen);
    }
}
