//! Reading places and settings as JSON in `state/`, written atomically
//! (temp file, fsync, rename). A corrupt file is set aside and never
//! crashes the app.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const FONT_MIN_PT: u32 = 9;
pub const FONT_MAX_PT: u32 = 16;
pub const FONT_DEFAULT_PT: u32 = 11;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub spine: u32,
    pub block: u32,
    #[serde(rename = "char")]
    pub ch: u32,
    /// Short human label for the library desk, e.g. "Chapter 2 · page 3/18".
    #[serde(default)]
    pub label: String,
    /// PDF only: zoom times 100 (100, 150, 200, 300); 0 = fit.
    #[serde(default)]
    pub pdf_zoom: u32,
    /// PDF only: view top-left in zoomed pixels from the box corner.
    #[serde(default)]
    pub pdf_x: u32,
    #[serde(default)]
    pub pdf_y: u32,
    /// PDF only: page map enabled (strip toggle); None = default shown.
    #[serde(default)]
    pub pdf_map: Option<bool>,
    /// Read with two pages side by side.
    #[serde(default)]
    pub two_pages: bool,
    /// Thousandths of the book read; `None` in older files.
    #[serde(default)]
    pub read: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookState {
    #[serde(default)]
    pub place: Place,
    /// Open counter value when last opened (0 = never / unknown).
    #[serde(default)]
    pub opened: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StateFile {
    v: u32,
    #[serde(default = "default_font")]
    font_pt: u32,
    #[serde(default)]
    seq: u64,
    /// Chosen order of All books: "recent", "title" or "author".
    #[serde(default)]
    sort: String,
    /// Two pages: the tablet is turned counterclockwise.
    #[serde(default)]
    turn_left: bool,
    #[serde(default)]
    books: HashMap<String, BookState>,
}

fn default_font() -> u32 {
    FONT_DEFAULT_PT
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub font_pt: u32,
    pub seq: u64,
    pub sort: String,
    pub turn_left: bool,
    pub books: HashMap<String, BookState>,
}

impl Default for State {
    fn default() -> Self {
        State {
            font_pt: FONT_DEFAULT_PT,
            seq: 0,
            sort: String::new(),
            turn_left: false,
            books: HashMap::new(),
        }
    }
}

impl State {
    pub fn file_path(root: &Path) -> PathBuf {
        root.join("state").join("state.json")
    }

    /// Loads `root/state/state.json`. Missing means defaults. A file that
    /// does not parse (or has the wrong version) is renamed aside to
    /// `state.json.corrupt` and defaults are returned; this never fails.
    pub fn load(root: &Path) -> Self {
        cleanup_stale_tmp(&root.join("state"));
        let path = Self::file_path(root);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(_) => return Self::default(),
        };
        match serde_json::from_slice::<StateFile>(&bytes) {
            Ok(f) if f.v == 1 => State {
                font_pt: clamp_font(f.font_pt),
                seq: f.seq,
                sort: f.sort,
                turn_left: f.turn_left,
                books: f.books,
            },
            Ok(_) | Err(_) => {
                eprintln!(
                    "folio-remarkable: {} is unreadable; setting it aside",
                    path.display()
                );
                let aside = path.with_extension("json.corrupt");
                let _ = fs::rename(&path, &aside);
                Self::default()
            }
        }
    }

    /// Writes to a temp file in the same folder, fsyncs, then renames.
    pub fn save(&self, root: &Path) -> io::Result<()> {
        let dir = root.join("state");
        fs::create_dir_all(&dir)?;
        let file = StateFile {
            v: 1,
            font_pt: clamp_font(self.font_pt),
            seq: self.seq,
            sort: self.sort.clone(),
            turn_left: self.turn_left,
            books: self.books.clone(),
        };
        let data = serde_json::to_vec_pretty(&file)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let tmp = dir.join(format!("state.json.tmp{}", std::process::id()));
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(&data)?;
            f.sync_all()?;
        }
        fs::rename(&tmp, Self::file_path(root))
    }

    pub fn set_font_pt(&mut self, pt: u32) -> bool {
        let pt = clamp_font(pt);
        let changed = pt != self.font_pt;
        self.font_pt = pt;
        changed
    }

    pub fn bump_font(&mut self, delta: i32) -> bool {
        let next = (self.font_pt as i32).saturating_add(delta);
        let next = next.clamp(FONT_MIN_PT as i32, FONT_MAX_PT as i32) as u32;
        let changed = next != self.font_pt;
        self.font_pt = next;
        changed
    }

    /// Records that `rel` was opened now (for the desk and the sort).
    pub fn record_opened(&mut self, rel: &str) {
        self.seq += 1;
        let seq = self.seq;
        self.books.entry(rel.to_string()).or_default().opened = seq;
    }

    pub fn set_place(&mut self, rel: &str, place: Place) {
        self.books.entry(rel.to_string()).or_default().place = place;
    }

    pub fn place(&self, rel: &str) -> Place {
        self.books
            .get(rel)
            .map(|b| b.place.clone())
            .unwrap_or_default()
    }

    /// Share of the book read, 0..=1. Older files have no number; then
    /// it comes from a label such as "Chapter 2/3" or "Page 2 of 3".
    pub fn read_fraction(&self, rel: &str) -> f32 {
        let Some(b) = self.books.get(rel) else {
            return 0.0;
        };
        if let Some(n) = b.place.read {
            return (n as f32 / 1000.0).clamp(0.0, 1.0);
        }
        let nums: Vec<f32> = b
            .place
            .label
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|t| t.parse().ok())
            .collect();
        match nums[..] {
            [a, n, ..] if n > 0.0 && b.place.label.starts_with("Chapter") => (a - 1.0) / n,
            [a, n, ..] if n > 0.0 => a / n,
            _ => 0.0,
        }
        .clamp(0.0, 1.0)
    }

    pub fn opened_seq(&self, rel: &str) -> u64 {
        self.books.get(rel).map(|b| b.opened).unwrap_or(0)
    }

    /// The most recently opened book still known, if any.
    pub fn last_opened(&self) -> Option<String> {
        self.books
            .iter()
            .filter(|(_, b)| b.opened > 0)
            .max_by_key(|(_, b)| b.opened)
            .map(|(rel, _)| rel.clone())
    }
}

/// Removes leftover `state.json.tmp*` files from a save that was
/// killed mid-write. Their contents were never renamed into place,
/// so dropping them loses nothing.
pub fn cleanup_stale_tmp(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.filter_map(|e| e.ok()) {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with("state.json.tmp") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub fn clamp_font(pt: u32) -> u32 {
    pt.clamp(FONT_MIN_PT, FONT_MAX_PT)
}

/// Wall-clock milliseconds, used to order marks by when they were made.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn round_trip_places_and_font() {
        let d = tempdir().unwrap();
        let mut s = State::default();
        s.set_font_pt(14);
        s.record_opened("a.epub");
        s.set_place(
            "a.epub",
            Place {
                spine: 2,
                block: 5,
                ch: 9,
                label: "Chapter 3".into(),
                ..Default::default()
            },
        );
        s.record_opened("b.txt");
        s.save(d.path()).unwrap();
        let back = State::load(d.path());
        assert_eq!(back.font_pt, 14);
        assert_eq!(back.place("a.epub").spine, 2);
        assert_eq!(back.place("a.epub").ch, 9);
        assert_eq!(back.place("a.epub").label, "Chapter 3");
        assert_eq!(back.last_opened().as_deref(), Some("b.txt"));
        assert!(back.opened_seq("a.epub") < back.opened_seq("b.txt"));
        assert_eq!(back.place("missing.epub"), Place::default());
    }

    #[test]
    fn missing_file_is_defaults() {
        let d = tempdir().unwrap();
        assert_eq!(State::load(d.path()), State::default());
    }

    #[test]
    fn corrupt_file_is_set_aside_and_never_crashes() {
        let d = tempdir().unwrap();
        let dir = d.path().join("state");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("state.json"), b"{ not json !!").unwrap();
        let s = State::load(d.path());
        assert_eq!(s, State::default());
        assert!(!dir.join("state.json").exists(), "corrupt file moved aside");
        assert_eq!(
            fs::read(dir.join("state.json.corrupt")).unwrap(),
            b"{ not json !!"
        );
        // And saving again works, producing a loadable file.
        s.save(d.path()).unwrap();
        assert_eq!(State::load(d.path()), State::default());
    }

    #[test]
    fn wrong_version_is_set_aside() {
        let d = tempdir().unwrap();
        let dir = d.path().join("state");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("state.json"), r#"{"v":99,"font_pt":12}"#).unwrap();
        assert_eq!(State::load(d.path()).font_pt, FONT_DEFAULT_PT);
        assert!(dir.join("state.json.corrupt").exists());
    }

    #[test]
    fn font_clamps_and_bumps() {
        let mut s = State::default();
        assert_eq!(s.font_pt, 11);
        assert!(s.bump_font(1));
        assert_eq!(s.font_pt, 12);
        assert!(!s.bump_font(0));
        s.set_font_pt(99);
        assert_eq!(s.font_pt, FONT_MAX_PT);
        assert!(!s.bump_font(5), "already at max");
        s.set_font_pt(1);
        assert_eq!(s.font_pt, FONT_MIN_PT);
        assert!(!s.bump_font(-3));
        assert!(s.bump_font(2));
        assert_eq!(s.font_pt, 11);
    }

    #[test]
    fn load_cleans_up_stale_tmp_files() {
        let d = tempdir().unwrap();
        let mut s = State::default();
        s.set_font_pt(13);
        s.save(d.path()).unwrap();
        let dir = d.path().join("state");
        fs::write(dir.join("state.json.tmp1234"), b"partial").unwrap();
        fs::write(dir.join("state.json.tmp9999"), b"partial").unwrap();
        fs::write(dir.join("other.txt"), b"keep me").unwrap();
        let back = State::load(d.path());
        assert_eq!(back.font_pt, 13, "real state survives cleanup");
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect();
        assert!(!names.iter().any(|n| n.contains(".tmp")), "{names:?}");
        assert!(names.iter().any(|n| n == "other.txt"), "{names:?}");
    }

    #[test]
    fn save_leaves_no_temp_file() {
        let d = tempdir().unwrap();
        State::default().save(d.path()).unwrap();
        let names: Vec<String> = fs::read_dir(d.path().join("state"))
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect();
        assert_eq!(names, vec!["state.json".to_string()]);
    }
}
