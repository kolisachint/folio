//! Reading places and settings as JSON in `state/`, written atomically
//! (temp file, fsync, rename). A corrupt file is set aside and never
//! crashes the app.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Versions before 6 kept the size as 9 to 16 points: the same eight
/// steps. The number is still written, so an older Folio can read the file.
const FONT_MIN_PT: u32 = 9;
/// Largest text size, counted from 0.
pub const SIZE_MAX: u8 = 7;

/// A setting with a few named values. In the file each is a word; a word
/// this version does not know becomes the default, so one bad value never
/// costs the owner the rest of the file.
macro_rules! choice {
    ($(#[$m:meta])* $name:ident { $($v:ident = $s:literal),+ $(,)? } default $d:ident) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(from = "String", into = "&'static str")]
        pub enum $name { $($v),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$v),+];
        }
        impl Default for $name {
            fn default() -> Self { $name::$d }
        }
        impl From<String> for $name {
            fn from(s: String) -> Self {
                match s.as_str() {
                    $($s => $name::$v,)+
                    _ => $name::$d,
                }
            }
        }
        impl From<$name> for &'static str {
            fn from(v: $name) -> &'static str {
                match v { $($name::$v => $s),+ }
            }
        }
    };
}

choice!(
    /// Letters.
    Face { Book = "book", Clear = "clear", Kids = "kids" } default Book);
choice!(
    /// Darkness.
    Weight { Normal = "normal", Dark = "dark" } default Normal);
choice!(
    /// Room between lines, "Super compact" to "Wide".
    Lines { Tight = "tight", Compact = "compact", Normal = "normal", Relaxed = "relaxed", Wide = "wide" }
    default Normal);
choice!(
    Para { Indent = "indent", Space = "space" } default Indent);
choice!(
    /// Right side of the text.
    Sides { Even = "even", Ragged = "ragged" } default Even);
choice!(
    /// Margins; `Wide` is "As printed" in a PDF.
    Margin { Thin = "thin", Normal = "normal", Wide = "wide" } default Normal);
choice!(
    /// Page turn.
    Turn { Still = "still", Sweep = "sweep" } default Still);
choice!(
    /// The print while writing on a PDF.
    Fade { Gray = "gray", Black = "black" } default Gray);
choice!(
    /// Order of All books.
    Sort { Recent = "recent", Title = "title", Author = "author" } default Recent);

/// Everything the owner can choose. What the settings of a book mean on the
/// page is in `book_page`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 0 to [`SIZE_MAX`].
    pub size: u8,
    pub face: Face,
    pub weight: Weight,
    pub lines: Lines,
    pub para: Para,
    pub sides: Sides,
    /// Margins of books.
    pub margin: Margin,
    /// Margins of PDFs.
    pub pdf_margin: Margin,
    pub turn: Turn,
    /// Show the page edge.
    pub edge: bool,
    /// Show the bottom line.
    pub foot: bool,
    pub fade: Fade,
    /// The first-book page was shown.
    pub tip_seen: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            size: 2,
            face: Face::Book,
            weight: Weight::Normal,
            lines: Lines::Normal,
            para: Para::Indent,
            sides: Sides::Even,
            margin: Margin::Normal,
            pdf_margin: Margin::Thin,
            turn: Turn::Still,
            edge: true,
            foot: true,
            fade: Fade::Gray,
            tip_seen: false,
        }
    }
}

/// "Quick set": a few settings changed together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quick {
    /// "Most on a page", in a PDF "Fill the screen".
    Most,
    Balanced,
    /// "Easy to read".
    Easy,
}

impl Margin {
    /// The margins of a PDF: "As printed" is the widest.
    pub fn of_pdf(self) -> folio_pdf::Margins {
        match self {
            Margin::Thin => folio_pdf::Margins::Thin,
            Margin::Normal => folio_pdf::Margins::Normal,
            Margin::Wide => folio_pdf::Margins::Printed,
        }
    }
}

impl Quick {
    pub const ALL: [Quick; 3] = [Quick::Most, Quick::Balanced, Quick::Easy];

    /// Sets the settings of a book.
    pub fn apply(self, s: &mut Settings) {
        let (size, lines, margin, para, weight) = match self {
            Quick::Most => (1, Lines::Tight, Margin::Thin, Para::Indent, Weight::Normal),
            Quick::Balanced => (
                2,
                Lines::Normal,
                Margin::Normal,
                Para::Indent,
                Weight::Normal,
            ),
            Quick::Easy => (4, Lines::Relaxed, Margin::Normal, Para::Space, Weight::Dark),
        };
        (s.size, s.lines, s.margin) = (size, lines, margin);
        (s.para, s.weight) = (para, weight);
    }

    /// `s` with this set.
    pub fn with(self, mut s: Settings) -> Settings {
        self.apply(&mut s);
        s
    }

    /// Sets the settings of a PDF. Returns the zoom that goes with them.
    pub fn apply_pdf(self, s: &mut Settings) -> f32 {
        let (margin, weight, zoom) = match self {
            Quick::Most => (Margin::Thin, Weight::Normal, 1.0),
            Quick::Balanced => (Margin::Normal, Weight::Normal, 1.0),
            Quick::Easy => (Margin::Thin, Weight::Dark, 1.5),
        };
        (s.pdf_margin, s.weight) = (margin, weight);
        zoom
    }

    /// The set the settings are at now, if any.
    pub fn of(s: &Settings) -> Option<Quick> {
        Quick::ALL.into_iter().find(|q| q.with(*s) == *s)
    }

    /// [`Quick::of`] for a PDF at `zoom`.
    pub fn of_pdf(s: &Settings, zoom: f32) -> Option<Quick> {
        Quick::ALL.into_iter().find(|q| {
            let mut t = *s;
            let z = q.apply_pdf(&mut t);
            t == *s && (z - zoom).abs() < 0.01
        })
    }
}

/// A kept page: the place of its first word, so it survives a change of
/// text size. In a PDF `spine` is the page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub spine: u32,
    #[serde(default)]
    pub block: u32,
    #[serde(rename = "char", default)]
    pub ch: u32,
    #[serde(default)]
    pub made_ms: u64,
    /// The first words from there, in a book: shown in the list, and used
    /// to find the place again when the file has changed. Empty in older
    /// files.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
}

impl Bookmark {
    /// Its place in the chapter.
    pub fn pos(&self) -> (u32, u32) {
        (self.block, self.ch)
    }

    /// Its place in the book, for ordering.
    pub fn at(&self) -> (u32, u32, u32) {
        (self.spine, self.block, self.ch)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub spine: u32,
    pub block: u32,
    #[serde(rename = "char")]
    pub ch: u32,
    /// Short human label for the library desk, e.g. "Chapter 2 · page 3/18".
    #[serde(default)]
    pub label: String,
    /// PDF only: zoom times 100; 0 = the whole page.
    #[serde(default)]
    pub pdf_zoom: u32,
    /// PDF only: view top-left in zoomed pixels from the box corner.
    #[serde(default)]
    pub pdf_x: u32,
    #[serde(default)]
    pub pdf_y: u32,
    /// PDF only: the point of the page's box in the middle of the screen, in
    /// ten thousandths. Takes the place of `pdf_x` and `pdf_y`, which are only
    /// read, from older files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pdf_centre: Option<(u32, u32)>,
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
    /// The same counter when the book arrived (0 = not known).
    #[serde(default)]
    pub came: u64,
    /// Read to the end ("Finished").
    #[serde(default)]
    pub finished: bool,
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
    /// Wall clock when last opened, and the time spent reading.
    #[serde(default)]
    pub opened_ms: u64,
    #[serde(default)]
    pub read_ms: u64,
}

/// The file. Fields older versions wrote and this one does not know
/// (`two_pages`, `turn_left`, `pdf_map`) are passed over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StateFile {
    v: u32,
    /// Text size as older versions keep it; used when `set` is missing.
    #[serde(default)]
    font_pt: Option<u32>,
    #[serde(default)]
    seq: u64,
    #[serde(default)]
    sort: Sort,
    #[serde(default)]
    set: Option<Settings>,
    #[serde(default)]
    books: HashMap<String, BookState>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    pub set: Settings,
    pub seq: u64,
    pub sort: Sort,
    pub books: HashMap<String, BookState>,
}

impl State {
    pub fn file_path(root: &Path) -> PathBuf {
        root.join("state").join("state.json")
    }

    /// Loads `root/state/state.json`. Missing means defaults. A file that
    /// cannot be read, does not parse or has the wrong version is renamed
    /// aside to `state.json.corrupt` and defaults are returned; this never
    /// fails.
    pub fn load(root: &Path) -> Self {
        cleanup_stale_tmp(&root.join("state"));
        let path = Self::file_path(root);
        let Some(bytes) = read_or_set_aside(&path) else {
            return Self::default();
        };
        match serde_json::from_slice::<StateFile>(&bytes) {
            Ok(f) if f.v == 1 => {
                let mut set = f.set.unwrap_or_else(|| Settings {
                    size: size_of_pt(f.font_pt),
                    // Someone who has books open knows Folio already.
                    tip_seen: f.books.values().any(|b| b.opened > 0),
                    ..Settings::default()
                });
                set.size = set.size.min(SIZE_MAX);
                State {
                    set,
                    seq: f.seq,
                    sort: f.sort,
                    books: f.books,
                }
            }
            Ok(_) | Err(_) => {
                set_aside(&path);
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
            font_pt: Some(FONT_MIN_PT + u32::from(self.set.size)),
            seq: self.seq,
            sort: self.sort,
            set: Some(self.set),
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

    /// Changes the text size by `delta` steps. False at the end.
    pub fn bump_size(&mut self, delta: i32) -> bool {
        let next = (i32::from(self.set.size) + delta).clamp(0, i32::from(SIZE_MAX)) as u8;
        let changed = next != self.set.size;
        self.set.size = next;
        changed
    }

    /// What is kept about a book, made when missing.
    pub fn book_mut(&mut self, rel: &str) -> &mut BookState {
        self.books.entry(rel.to_string()).or_default()
    }

    pub fn finished(&self, rel: &str) -> bool {
        self.books.get(rel).is_some_and(|b| b.finished)
    }

    /// The bookmarks of a book, in the order of its pages.
    pub fn bookmarks(&self, rel: &str) -> Vec<Bookmark> {
        let mut l = self
            .books
            .get(rel)
            .map_or(Vec::new(), |b| b.bookmarks.clone());
        l.sort_by_key(Bookmark::at);
        l
    }

    pub fn add_bookmark(&mut self, rel: &str, m: Bookmark) {
        let l = &mut self.book_mut(rel).bookmarks;
        if !l.iter().any(|x| x.at() == m.at()) {
            l.push(m);
        }
    }

    /// Puts a bookmark that was found at another place, or got its words,
    /// in place of the old one.
    pub fn update_bookmark(&mut self, rel: &str, old: &Bookmark, new: Bookmark) {
        self.remove_bookmark(rel, old);
        self.add_bookmark(rel, new);
    }

    pub fn remove_bookmark(&mut self, rel: &str, m: &Bookmark) {
        self.book_mut(rel).bookmarks.retain(|x| x.at() != m.at());
    }

    /// The book's file moved: everything kept about it goes along.
    pub fn rename(&mut self, from: &str, to: &str) {
        if let Some(b) = self.books.remove(from) {
            self.books.insert(to.to_string(), b);
        }
    }

    /// Records that `rel` was opened now (for the desk and the sort).
    pub fn record_opened(&mut self, rel: &str) {
        self.seq += 1;
        let seq = self.seq;
        let b = self.book_mut(rel);
        b.opened = seq;
        b.opened_ms = now_ms();
    }

    pub fn set_place(&mut self, rel: &str, place: Place) {
        self.book_mut(rel).place = place;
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

    /// The books arrived now, together. They come before the ones opened
    /// earlier.
    pub fn record_came(&mut self, rels: &[String]) {
        if !rels.is_empty() {
            self.seq += 1;
        }
        for rel in rels {
            let seq = self.seq;
            self.book_mut(rel).came = seq;
        }
    }

    /// When the book was last opened or, later than that, arrived.
    pub fn recent_seq(&self, rel: &str) -> u64 {
        self.books.get(rel).map_or(0, |b| b.opened.max(b.came))
    }

    /// The most recently opened book still known, if any.
    pub fn last_opened(&self) -> Option<String> {
        self.books
            .iter()
            .filter(|(rel, b)| b.opened > 0 && !crate::kept::is_away(rel))
            .max_by_key(|(_, b)| b.opened)
            .map(|(rel, _)| rel.clone())
    }
}

/// The bytes of a file of ours; `None` when it is not there. One that is
/// there and cannot be read is set aside, or the next save would replace it.
pub(crate) fn read_or_set_aside(path: &Path) -> Option<Vec<u8>> {
    match fs::read(path) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            eprintln!("folio-remarkable: reading {}: {e}", path.display());
            set_aside(path);
            None
        }
    }
}

/// Renames a `.json` file that is no use to `.json.corrupt`, or to
/// `.json.corrupt-2` and so on: one set aside before stays.
pub(crate) fn set_aside(path: &Path) {
    let first = path.with_extension("json.corrupt");
    let more = (2..1000).map(|n| path.with_extension(format!("json.corrupt-{n}")));
    let free = std::iter::once(first).chain(more).find(|p| !p.exists());
    eprintln!(
        "folio-remarkable: {} is unreadable; setting it aside",
        path.display()
    );
    if let Some(aside) = free {
        let _ = fs::rename(path, aside);
    }
}

/// Removes what a save that was killed mid-write left: files that end in
/// `.tmp` and a number. Their contents were never renamed into place, so
/// dropping them loses nothing.
pub fn cleanup_stale_tmp(state: &Path) {
    let dirs = ["", "highlights", "worksheets", "margins", "pages"];
    for dir in dirs.map(|d| state.join(d)) {
        let Ok(rd) = fs::read_dir(dir) else { continue };
        for entry in rd.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let number = name.rsplit_once(".tmp").map_or("", |n| n.1);
            if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// The size step for a size in points; the default when there is none.
fn size_of_pt(pt: Option<u32>) -> u8 {
    pt.map_or(Settings::default().size, |pt| {
        pt.saturating_sub(FONT_MIN_PT).min(u32::from(SIZE_MAX)) as u8
    })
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
    fn round_trip_places_and_size() {
        let d = tempdir().unwrap();
        let mut s = State::default();
        s.set.size = 5;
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
        assert_eq!(back.set.size, 5);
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
    fn a_file_that_cannot_be_read_is_kept_and_so_is_one_set_aside_before() {
        let d = tempdir().unwrap();
        let dir = d.path().join("state");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("state.json"), "first").unwrap();
        State::load(d.path());
        // Reading a folder fails, as a bad disk does.
        fs::create_dir(dir.join("state.json")).unwrap();
        fs::write(dir.join("state.json/inside"), "second").unwrap();
        State::load(d.path()).save(d.path()).unwrap();
        let read = |n: &str| fs::read_to_string(dir.join(n)).unwrap();
        assert_eq!(read("state.json.corrupt"), "first");
        assert_eq!(read("state.json.corrupt-2/inside"), "second");
        assert!(dir.join("state.json").is_file());
    }

    #[test]
    fn half_written_files_go_at_the_start() {
        let d = tempdir().unwrap();
        let state = d.path().join("state");
        for dir in ["highlights", "worksheets"] {
            fs::create_dir_all(state.join(dir)).unwrap();
        }
        let (gone, stays) = (
            ["worksheets/a.pdf.ink.tmp12", "highlights/b.epub.json.tmp3"],
            ["worksheets/a.tmp12.ink", "highlights/b.tmp.json"],
        );
        for f in gone.iter().chain(&stays) {
            fs::write(state.join(f), "x").unwrap();
        }
        State::load(d.path());
        assert!(gone.iter().all(|f| !state.join(f).exists()));
        assert!(stays.iter().all(|f| state.join(f).exists()));
    }

    #[test]
    fn wrong_version_is_set_aside() {
        let d = tempdir().unwrap();
        let dir = d.path().join("state");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("state.json"), r#"{"v":99,"font_pt":12}"#).unwrap();
        assert_eq!(State::load(d.path()), State::default());
        assert!(dir.join("state.json.corrupt").exists());
    }

    #[test]
    fn size_stops_at_its_ends() {
        let mut s = State::default();
        assert_eq!(s.set.size, 2);
        assert!(s.bump_size(1) && s.set.size == 3);
        assert!(!s.bump_size(0));
        assert!(s.bump_size(99) && s.set.size == SIZE_MAX);
        assert!(!s.bump_size(5), "already the largest");
        assert!(s.bump_size(-99) && s.set.size == 0);
        assert!(!s.bump_size(-3));
    }

    fn write(d: &Path, json: &str) {
        fs::create_dir_all(d.join("state")).unwrap();
        fs::write(d.join("state/state.json"), json).unwrap();
    }

    #[test]
    fn a_file_from_version_5_keeps_every_place() {
        let d = tempdir().unwrap();
        write(
            d.path(),
            r#"{"v":1,"font_pt":14,"seq":7,"sort":"title","turn_left":true,"books":{
              "a.epub":{"place":{"spine":3,"block":9,"char":4,"label":"Chapter 4/9 · page 2/8",
                "two_pages":true,"read":412},"opened":6},
              "b.pdf":{"place":{"spine":1,"block":0,"char":0,"pdf_zoom":200,"pdf_x":10,
                "pdf_y":20,"pdf_map":false},"opened":7}}}"#,
        );
        let s = State::load(d.path());
        assert_eq!((s.set.size, s.sort, s.seq), (5, Sort::Title, 7));
        assert!(s.set.tip_seen, "the first-book page is not for this owner");
        let p = s.place("a.epub");
        assert_eq!((p.spine, p.block, p.ch, p.read), (3, 9, 4, Some(412)));
        let p = s.place("b.pdf");
        assert_eq!((p.pdf_zoom, p.pdf_x, p.pdf_y), (200, 10, 20));
        assert_eq!(s.last_opened().as_deref(), Some("b.pdf"));
        // Saved and loaded again it is the same, and the size is still
        // there for an older Folio.
        s.save(d.path()).unwrap();
        assert_eq!(State::load(d.path()), s);
        let raw = fs::read_to_string(d.path().join("state/state.json")).unwrap();
        assert!(raw.contains("\"font_pt\": 14"), "{raw}");
    }

    #[test]
    fn a_word_this_version_does_not_know_costs_only_that_setting() {
        let d = tempdir().unwrap();
        write(
            d.path(),
            r#"{"v":1,"seq":1,"sort":"shelf","set":{"size":40,"face":"gothic","lines":"wide",
              "margin":"thin"},"books":{"a.epub":{"opened":1}}}"#,
        );
        let s = State::load(d.path());
        assert_eq!((s.set.size, s.set.face), (SIZE_MAX, Face::Book));
        assert_eq!((s.set.lines, s.set.margin), (Lines::Wide, Margin::Thin));
        assert_eq!(s.sort, Sort::Recent);
        assert_eq!(s.opened_seq("a.epub"), 1);
    }

    #[test]
    fn quick_sets_are_recognised() {
        let mut s = Settings::default();
        assert_eq!(Quick::of(&s), Some(Quick::Balanced));
        for q in Quick::ALL {
            q.apply(&mut s);
            assert_eq!(Quick::of(&s), Some(q));
            let z = q.apply_pdf(&mut s);
            assert_eq!(Quick::of_pdf(&s, z), Some(q));
        }
        Quick::Most.apply(&mut s);
        s.lines = Lines::Wide;
        assert_eq!(Quick::of(&s), None);
    }

    #[test]
    fn bookmarks_keep_page_order_and_move_with_the_book() {
        let mut s = State::default();
        let m = |spine, block| Bookmark {
            spine,
            block,
            ch: 0,
            made_ms: 5,
            ..Default::default()
        };
        for x in [m(4, 0), m(1, 7), m(1, 7), m(1, 2)] {
            s.add_bookmark("a.epub", x);
        }
        s.rename("a.epub", "Hindi/a.epub");
        assert!(s.bookmarks("a.epub").is_empty());
        assert_eq!(s.bookmarks("Hindi/a.epub"), [m(1, 2), m(1, 7), m(4, 0)]);
        s.remove_bookmark("Hindi/a.epub", &m(1, 7));
        assert_eq!(s.bookmarks("Hindi/a.epub").len(), 2);
    }

    #[test]
    fn load_cleans_up_stale_tmp_files() {
        let d = tempdir().unwrap();
        let mut s = State::default();
        s.set.size = 4;
        s.save(d.path()).unwrap();
        let dir = d.path().join("state");
        fs::write(dir.join("state.json.tmp1234"), b"partial").unwrap();
        fs::write(dir.join("state.json.tmp9999"), b"partial").unwrap();
        fs::write(dir.join("other.txt"), b"keep me").unwrap();
        let back = State::load(d.path());
        assert_eq!(back.set.size, 4, "real state survives cleanup");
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
