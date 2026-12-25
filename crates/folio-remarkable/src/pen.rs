//! Pen sizes from `state/pen.conf` in the data folder: one `key = value`
//! a line, `#` comments, the keys this file does not know ignored (the
//! shell keeps its own keys in the same file). Nothing here ever writes
//! the file.
//!
//! The nibs are `nib_1_mm`, `nib_2_mm` and `nib_3_mm` (0.1 to 3.0 mm) and
//! the highlighter is `highlighter_mm`; a missing file, a missing key or a
//! bad value leaves that size at its default ([`crate::ink::PENS`] and
//! [`crate::ink::HIGHLIGHT_WIDTH`]). Sizes are in millimetres as on an A4
//! page, kept here in page units.
//!
//! The file is re-read only when its modification time has changed, and
//! only when the caller asks: when the writing bar opens and after a
//! stroke, never while the pen is down.

use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

use crate::ink::{self, HIGHLIGHT_WIDTH};

/// The nibs and the highlighter, in page units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PenSizes {
    pub nibs: [f32; 3],
    pub highlighter: f32,
}

impl Default for PenSizes {
    fn default() -> PenSizes {
        PenSizes {
            nibs: [ink::PENS[0].1, ink::PENS[1].1, ink::PENS[2].1],
            highlighter: HIGHLIGHT_WIDTH,
        }
    }
}

/// `mm` in page units when it is a usable size between `lo` and `hi`,
/// else `fallback` (the default for that key).
fn sized(mm: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if (lo..=hi).contains(&mm) {
        mm * ink::UNITS_PER_MM
    } else {
        fallback
    }
}

/// The sizes in `text`. A bad line costs nothing but its own key.
pub fn parse(text: &str) -> PenSizes {
    let mut sizes = PenSizes::default();
    let defaults = sizes;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let Ok(mm) = value.trim().parse::<f32>() else {
            continue;
        };
        match key.trim() {
            "nib_1_mm" => sizes.nibs[0] = sized(mm, 0.1, 3.0, defaults.nibs[0]),
            "nib_2_mm" => sizes.nibs[1] = sized(mm, 0.1, 3.0, defaults.nibs[1]),
            "nib_3_mm" => sizes.nibs[2] = sized(mm, 0.1, 3.0, defaults.nibs[2]),
            // The highlighter has always been about 6 mm wide; up to the
            // shell's live limit on the glass at the usual zoom.
            "highlighter_mm" => sizes.highlighter = sized(mm, 0.5, 30.0, defaults.highlighter),
            _ => {}
        }
    }
    sizes
}

/// `pen.conf` at a known path, and what it last said. [`PenFile::refresh`]
/// stats the file and reads it again only when it changed.
pub struct PenFile {
    path: PathBuf,
    stamp: Option<SystemTime>,
    sizes: PenSizes,
}

impl PenFile {
    pub fn new(path: PathBuf) -> PenFile {
        let mut f = PenFile {
            path,
            stamp: None,
            sizes: PenSizes::default(),
        };
        f.refresh();
        f
    }

    /// The sizes as last read; reading nothing new.
    pub fn sizes(&self) -> PenSizes {
        self.sizes
    }

    /// Re-reads the file if it changed since the last look. A file that
    /// is gone, or cannot be read, leaves every size at its default.
    pub fn refresh(&mut self) {
        let stamp = fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        if stamp == self.stamp {
            return;
        }
        self.stamp = stamp;
        self.sizes = match fs::read_to_string(&self.path) {
            Ok(text) => parse(&text),
            Err(_) => PenSizes::default(),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn units(mm: f32) -> f32 {
        mm * ink::UNITS_PER_MM
    }

    #[test]
    fn no_file_or_no_keys_means_the_default_pens() {
        assert_eq!(parse(""), PenSizes::default());
        assert_eq!(parse("# nothing\n\n"), PenSizes::default());
        assert_eq!(parse("shell_key = 12\n"), PenSizes::default());
        let d = tempdir_path();
        let f = PenFile::new(d.join("pen.conf"));
        assert_eq!(f.sizes(), PenSizes::default());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_sizes_come_from_the_file_in_millimetres() {
        let s = parse(
            "nib_1_mm = 0.5 # the everyday one\nnib_2_mm=0.6\n\
             nib_3_mm = 0.8\nhighlighter_mm = 6.1\n",
        );
        assert!((s.nibs[0] - units(0.5)).abs() < 0.01, "{}", s.nibs[0]);
        assert!((s.nibs[1] - units(0.6)).abs() < 0.01, "{}", s.nibs[1]);
        assert!((s.nibs[2] - units(0.8)).abs() < 0.01, "{}", s.nibs[2]);
        assert!(
            (s.highlighter - units(6.1)).abs() < 0.05,
            "{}",
            s.highlighter
        );
        assert_eq!(s.nibs, [ink::PENS[0].1, ink::PENS[1].1, ink::PENS[2].1]);
    }

    #[test]
    fn a_bad_value_costs_only_its_own_key() {
        let s = parse(
            "nib_1_mm = 9.0\nnib_2_mm = soon\nnib_3_mm = NaN\n\
             highlighter_mm = 10.0\nnot a line at all\n",
        );
        let d = PenSizes::default();
        assert_eq!(s.nibs[0], d.nibs[0], "past 3 mm is not a nib");
        assert_eq!(s.nibs[1], d.nibs[1]);
        assert_eq!(s.nibs[2], d.nibs[2]);
        assert!(
            (s.highlighter - units(10.0)).abs() < 0.01,
            "{}",
            s.highlighter
        );
    }

    #[test]
    fn a_changed_file_is_read_again_at_the_next_look() {
        let d = tempdir_path();
        let path = d.join("pen.conf");
        std::fs::write(&path, "nib_2_mm = 0.4\n").unwrap();
        let mut f = PenFile::new(path.clone());
        assert!((f.sizes().nibs[1] - units(0.4)).abs() < 0.01);
        std::fs::write(&path, "nib_2_mm = 0.6\n").unwrap();
        let later = SystemTime::now() + Duration::from_secs(2);
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
        f.refresh();
        assert!((f.sizes().nibs[1] - units(0.6)).abs() < 0.01);
        // Unchanged since: the same sizes come back.
        f.refresh();
        assert!((f.sizes().nibs[1] - units(0.6)).abs() < 0.01);
        // Gone again: the defaults.
        std::fs::remove_file(&path).unwrap();
        f.refresh();
        assert_eq!(f.sizes(), PenSizes::default());
        let _ = std::fs::remove_dir_all(&d);
    }

    fn tempdir_path() -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("folio-pen-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}
