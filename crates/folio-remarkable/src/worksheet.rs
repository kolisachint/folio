//! A PDF that is written on (SPEC, version 6, "Worksheets"): its own pages
//! with ink, answer pages between them, undo, the file beside the state, and
//! the export.
//!
//! The PDF itself is never changed. Everything here is one file per PDF,
//! `state/worksheets/<name>.ink`, written to a temporary file and renamed.
//! Its parts carry checksums, so damage in one place costs that place only,
//! and a file that is not whole is kept under another name.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use folio_layout::{fit, Canvas, Face, Fonts, OutlineStep};
use folio_pdf::export::{Exported, Options, Shape, Sheet};
use folio_pdf::{Pdf, PAGE_UNITS};

use crate::highlights::safe_file_name;
use crate::ink::{self, Area, InkView, Stroke, Strokes};

/// Steps that Undo can take back.
pub const HISTORY: usize = 40;
/// Highest number of an answer page. A sound file is far below it.
const MAX_ID: u32 = 1 << 30;
/// Most answer pages in one worksheet.
pub const MAX_ANSWERS: usize = 2000;
/// Height of an answer page when the question page has an unusual shape, in
/// page units.
pub const ANSWER_HEIGHT: f32 = 1605.0;
/// Width of A4, in points.
const A4_WIDTH: f32 = 595.28;

/// What an answer page is printed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Paper {
    #[default]
    Lined,
    Squared,
    Blank,
}

impl Paper {
    pub const ALL: [Paper; 3] = [Paper::Lined, Paper::Squared, Paper::Blank];

    pub fn name(self) -> &'static str {
        match self {
            Paper::Lined => "Lined",
            Paper::Squared => "Squared",
            Paper::Blank => "Blank",
        }
    }

    /// The lines `[x0, y0, x1, y1]` of a page `h` units high, and their gray.
    fn lines(self, h: f32) -> (Vec<[f32; 4]>, u8) {
        // Rows from `first` on, `step` apart, that lie inside the page.
        let rows = |first: f32, step: f32| {
            (0..400)
                .map(move |i| first + i as f32 * step)
                .take_while(move |y| *y < h)
        };
        match self {
            Paper::Lined => {
                // The last row leaves most of a line free below it.
                let mut l: Vec<[f32; 4]> = rows(206.0, 62.0)
                    .take_while(|y| y + 62.0 <= h)
                    .map(|y| [0.0, y, PAGE_UNITS, y])
                    .collect();
                l.push([112.0, 130.0, 112.0, h]);
                l.push([120.0, 130.0, 120.0, h]);
                (l, 0x99)
            }
            Paper::Squared => {
                let mut l: Vec<[f32; 4]> = (0..27)
                    .map(|i| [46.0 * i as f32, 132.0, 46.0 * i as f32, h])
                    .collect();
                l.extend(rows(132.0, 46.0).map(|y| [0.0, y, PAGE_UNITS, y]));
                (l, 0xAA)
            }
            Paper::Blank => (Vec::new(), 0),
        }
    }
}

/// Where a page comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// Page of the PDF, from 0.
    Source(usize),
    /// An added page.
    Answer {
        paper: Paper,
        /// Stays the same while pages move; names the page's ink on disk.
        id: u32,
        /// The PDF page it answers, from 0.
        question: usize,
        /// In page units.
        height: f32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub kind: Kind,
    pub ink: Arc<Strokes>,
}

impl Page {
    fn new(kind: Kind) -> Page {
        Page {
            kind,
            ink: Arc::default(),
        }
    }

    pub fn is_answer(&self) -> bool {
        matches!(self.kind, Kind::Answer { .. })
    }
}

/// Where new answer pages go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    AfterThis,
    AtEnd,
}

/// A bookmark: its place in the page list, and when it was made (which goes
/// along with it).
pub type Mark = (usize, u64);

/// One thing Undo can take back. Steps are undone newest first, so the page
/// numbers in them are right when their turn comes.
#[derive(Debug, Clone)]
enum Step {
    Ink {
        page: usize,
        before: Arc<Strokes>,
        /// An eraser on its way: the same step goes on.
        open: bool,
        /// The step ends with a highlight a following piece may extend
        /// (see `joined_highlight`): extending it stays this step, so
        /// one Undo takes the whole sweep back.
        joined: bool,
    },
    Added {
        at: usize,
        count: usize,
        from: usize,
    },
    Removed {
        at: usize,
        page: Page,
        /// When its bookmark was made, if it had one.
        marked: Option<u64>,
    },
}

/// What a file on disk was like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loaded {
    /// There was none.
    New,
    Whole,
    /// Some or all of it could not be read. The rest is here, and the next
    /// save keeps the old file under another name.
    Damaged,
}

/// The pages of one PDF with what was written on them.
#[derive(Debug)]
pub struct Worksheet {
    pages: Vec<Page>,
    sources: usize,
    next_id: u32,
    history: Vec<Step>,
    /// Ink of pages the PDF no longer has (a shorter file came under the same
    /// name). Kept on disk, and back in place if the pages return.
    lost: Vec<(usize, Arc<Strokes>)>,
    changed: bool,
    /// The file on disk is not whole: keep it when saving.
    set_aside: bool,
}

impl Worksheet {
    /// An empty worksheet for a PDF of `sources` pages.
    pub fn new(sources: usize) -> Worksheet {
        Worksheet {
            pages: (0..sources).map(|i| Page::new(Kind::Source(i))).collect(),
            sources,
            next_id: 1,
            history: Vec::new(),
            lost: Vec::new(),
            changed: false,
            set_aside: false,
        }
    }

    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    /// Something was written or added.
    pub fn has_work(&self) -> bool {
        !self.lost.is_empty()
            || self
                .pages
                .iter()
                .any(|p| p.is_answer() || !p.ink.is_empty())
    }

    /// There is something to save.
    pub fn is_changed(&self) -> bool {
        self.changed
    }

    // ------------------------------------------------------ page names

    /// Number of the answer page at `i`, from 1. `None` for a PDF page.
    pub fn answer_number(&self, i: usize) -> Option<usize> {
        self.pages.get(i).filter(|p| p.is_answer())?;
        Some(self.pages[..=i].iter().filter(|p| p.is_answer()).count())
    }

    /// "Answer 2", "Question 1", or just "1" while there are no answer pages.
    pub fn name(&self, i: usize) -> String {
        if let Some(n) = self.answer_number(i) {
            return format!("Answer {n}");
        }
        let n = match self.pages.get(i).map(|p| p.kind) {
            Some(Kind::Source(s)) => s + 1,
            _ => i + 1,
        };
        if self.pages.iter().any(Page::is_answer) {
            format!("Question {n}")
        } else {
            n.to_string()
        }
    }

    /// The second line in the writing bar: "Question" or "Answer 2".
    pub fn bar_name(&self, i: usize) -> String {
        self.answer_number(i)
            .map_or_else(|| "Question".into(), |n| format!("Answer {n}"))
    }

    /// Question pages and answer pages.
    pub fn counts(&self) -> (usize, usize) {
        let a = self.pages.iter().filter(|p| p.is_answer()).count();
        (self.pages.len() - a, a)
    }

    /// "2 question pages and 1 answer page".
    pub fn count_text(&self) -> String {
        count_text(self.counts())
    }

    /// Place in the list of the question that the page at `i` belongs to
    /// (itself for a PDF page): what "Show question" holds above.
    pub fn question_of(&self, i: usize) -> usize {
        match self.pages.get(i).map(|p| p.kind) {
            Some(Kind::Answer { question, .. }) => self.place_of(question),
            Some(Kind::Source(_)) => i,
            None => 0,
        }
    }

    /// Place in the list of page `source` of the PDF.
    pub fn place_of(&self, source: usize) -> usize {
        self.pages
            .iter()
            .position(|p| p.kind == Kind::Source(source))
            .unwrap_or(0)
    }

    /// The text at the top of an answer page.
    pub fn heading(&self, i: usize, title: &str) -> Option<String> {
        self.answer_number(i).map(|n| heading(title, n))
    }

    /// Ink boxes of the PDF's own pages, by PDF page, for
    /// [`folio_pdf::Pdf::frame`].
    pub fn ink_boxes(&self) -> Vec<(usize, [f32; 4])> {
        self.pages
            .iter()
            .filter_map(|p| match p.kind {
                Kind::Source(s) => Some((s, ink::ink_bounds(&p.ink)?)),
                Kind::Answer { .. } => None,
            })
            .collect()
    }

    // --------------------------------------------------------- writing

    fn step(&mut self, s: Step) {
        if self.history.len() >= HISTORY {
            self.history.remove(0);
        }
        self.history.push(s);
        self.changed = true;
    }

    /// Puts a finished stroke on page `i`. `false`: no such page, or full.
    /// A highlight piece that continues the page's last stroke (the
    /// contact detector cut one sweep in two) replaces it instead of
    /// following it: one stroke on the page, and one Undo step takes
    /// the whole sweep back, as the owner saw it written. The step's
    /// `before` is the list before either piece, so Undo is exact.
    pub fn add_stroke(&mut self, i: usize, s: Stroke) -> bool {
        let Some(p) = self.pages.get(i) else {
            return false;
        };
        if p.ink.len() >= ink::MAX_STROKES {
            return false;
        }
        let before = p.ink.clone();
        let mut now = Strokes::clone(&before);
        let whole = now.last().and_then(|last| ink::joined_highlight(last, &s));
        let highlight = s.kind() == ink::Kind::Highlight;
        match whole {
            Some(whole) => {
                *now.last_mut().expect("the stroke there") = Arc::new(whole);
                self.pages[i].ink = Arc::new(now);
                // Still the step that began the sweep, if that is the
                // last thing that happened: its `before` is the list
                // before the first piece. Otherwise a new step.
                let extends = matches!(
                    self.history.last(),
                    Some(Step::Ink { page, open: false, joined: true, .. }) if *page == i
                );
                if extends {
                    self.changed = true;
                } else {
                    self.step(Step::Ink {
                        page: i,
                        before,
                        open: false,
                        joined: true,
                    });
                }
            }
            None => {
                now.push(Arc::new(s));
                self.pages[i].ink = Arc::new(now);
                self.step(Step::Ink {
                    page: i,
                    before,
                    open: false,
                    joined: highlight,
                });
            }
        }
        true
    }

    /// Moves the eraser from `a` to `b` on page `i`. Whole strokes go; the
    /// box they covered (with their width, in page units) comes back when any
    /// did. All moves until [`Worksheet::erase_done`] are one step for Undo.
    pub fn erase(&mut self, i: usize, a: (f32, f32), b: (f32, f32)) -> Option<[f32; 4]> {
        let p = self.pages.get(i)?;
        let mut gone: Option<[f32; 4]> = None;
        let mut left = Strokes::new();
        for s in p.ink.iter() {
            if !s.touched(a, b) {
                left.push(s.clone());
                continue;
            }
            let r = s.width() / 2.0;
            let q = s.bounds();
            let q = [q[0] - r, q[1] - r, q[2] + r, q[3] + r];
            gone = Some(gone.map_or(q, |g| {
                [
                    g[0].min(q[0]),
                    g[1].min(q[1]),
                    g[2].max(q[2]),
                    g[3].max(q[3]),
                ]
            }));
        }
        gone?;
        let before = std::mem::replace(&mut self.pages[i].ink, Arc::new(left));
        self.changed = true;
        match self.history.last() {
            Some(Step::Ink {
                page, open: true, ..
            }) if *page == i => {}
            _ => {
                self.erase_done();
                self.step(Step::Ink {
                    page: i,
                    before,
                    open: true,
                    joined: false,
                });
            }
        }
        gone
    }

    /// The eraser left the glass.
    pub fn erase_done(&mut self) {
        if let Some(Step::Ink { open, .. }) = self.history.last_mut() {
            *open = false;
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    /// Takes the last step back and returns the page to show. `marks` are the
    /// bookmarked places in the page list; they move with their pages.
    pub fn undo(&mut self, marks: &mut Vec<Mark>) -> Option<usize> {
        let page = match self.history.pop()? {
            Step::Ink { page, before, .. } => {
                self.pages[page].ink = before;
                page
            }
            Step::Added { at, count, from } => {
                self.pages.drain(at..at + count);
                marks_out(marks, at, count);
                from
            }
            Step::Removed { at, page, marked } => {
                self.pages.insert(at, page);
                marks_in(marks, at, 1);
                if let Some(made) = marked {
                    marks.push((at, made));
                    marks.sort_unstable();
                }
                at
            }
        };
        self.changed = true;
        Some(page.min(self.pages.len().saturating_sub(1)))
    }

    // ---------------------------------------------------- answer pages

    /// Adds `count` answer pages (1 to 4 on the sheet) for the question that
    /// is on the glass at `current`, and returns the first one's place.
    /// `height` comes from [`answer_height`].
    pub fn add_answers(
        &mut self,
        paper: Paper,
        count: usize,
        place: Place,
        current: usize,
        height: f32,
        marks: &mut [Mark],
    ) -> Option<usize> {
        let question = match self.pages.get(current)?.kind {
            Kind::Source(s) => s,
            Kind::Answer { question, .. } => question,
        };
        if count == 0 || self.counts().1 + count > MAX_ANSWERS {
            return None;
        }
        let at = match place {
            Place::AfterThis => current + 1,
            Place::AtEnd => self.pages.len(),
        };
        let height = usable_height(height);
        let first = self.next_id;
        self.next_id += count as u32;
        self.pages.splice(
            at..at,
            (0..count as u32).map(|n| {
                Page::new(Kind::Answer {
                    paper,
                    id: first + n,
                    question,
                    height,
                })
            }),
        );
        marks_in(marks, at, count);
        self.step(Step::Added {
            at,
            count,
            from: current,
        });
        Some(at)
    }

    /// Whether "next" is "New" here: the last page, and an answer page.
    pub fn offers_new(&self, i: usize) -> bool {
        i + 1 == self.pages.len() && self.pages[i].is_answer()
    }

    /// "New": one more page of the same paper at the end.
    pub fn add_same(&mut self, current: usize, marks: &mut [Mark]) -> Option<usize> {
        let Kind::Answer { paper, height, .. } = self.pages.get(current)?.kind else {
            return None;
        };
        self.add_answers(paper, 1, Place::AtEnd, current, height, marks)
    }

    /// Takes the answer page at `i` out, with its ink and its bookmark, and
    /// returns the page to show. Undo brings all of it back.
    pub fn remove_answer(&mut self, i: usize, marks: &mut Vec<Mark>) -> Option<usize> {
        self.pages.get(i).filter(|p| p.is_answer())?;
        let page = self.pages.remove(i);
        let marked = marks.iter().find(|m| m.0 == i).map(|m| m.1);
        marks_out(marks, i, 1);
        self.step(Step::Removed {
            at: i,
            page,
            marked,
        });
        Some(i.min(self.pages.len().saturating_sub(1)))
    }

    /// Clear writing: the answers and the added pages go, for another try.
    /// The bookmarks on the PDF's own pages stay. There is no way back.
    pub fn clear(&mut self, marks: &mut Vec<Mark>) {
        *marks = marks
            .iter()
            .filter_map(|m| match self.pages.get(m.0)?.kind {
                Kind::Source(s) => Some((s, m.1)),
                Kind::Answer { .. } => None,
            })
            .collect();
        marks.sort_unstable();
        let aside = self.set_aside;
        *self = Worksheet::new(self.sources);
        self.changed = true;
        self.set_aside = aside;
    }

    // --------------------------------------------------------- storage

    pub fn file_path(root: &Path, rel: &str) -> PathBuf {
        root.join("state")
            .join("worksheets")
            .join(format!("{}.ink", safe_file_name(rel)))
    }

    /// Whether anything is stored for a PDF, without reading it.
    pub fn exists(root: &Path, rel: &str) -> bool {
        Self::file_path(root, rel).exists()
    }

    /// Reads the file of a PDF that has `sources` pages. An error means that
    /// the file is there and could not be read at all (a failing disk): do
    /// not write over it.
    pub fn load(path: &Path, sources: usize) -> io::Result<(Worksheet, Loaded)> {
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok((Worksheet::new(sources), Loaded::New));
            }
            Err(e) => return Err(e),
        };
        let (mut w, whole) = Worksheet::from_bytes(&bytes, sources);
        if !whole {
            eprintln!(
                "folio-remarkable: {} is damaged; the next save keeps a copy",
                path.display()
            );
        }
        w.set_aside = !whole;
        Ok((
            w,
            if whole {
                Loaded::Whole
            } else {
                Loaded::Damaged
            },
        ))
    }

    /// What a file that is not on the disk yet holds. It is still to be saved.
    pub fn of_unsaved(f: &InkFile, sources: usize) -> Worksheet {
        let mut w = match &f.bytes {
            Some(b) => Worksheet::from_bytes(b, sources).0,
            None => Worksheet::new(sources),
        };
        w.not_saved(f);
        w
    }

    /// Writes the file if something changed.
    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        let Some(f) = self.to_save(path) else {
            return Ok(());
        };
        f.write().inspect_err(|_| self.changed = true)
    }

    /// The file as it should be now, to be written by another thread. `None`:
    /// nothing changed. If writing fails, call [`Worksheet::not_saved`].
    pub fn to_save(&mut self, path: &Path) -> Option<InkFile> {
        if !self.changed {
            return None;
        }
        self.changed = false;
        Some(InkFile {
            path: path.to_path_buf(),
            bytes: self.has_work().then(|| self.to_bytes()),
            set_aside: std::mem::take(&mut self.set_aside),
        })
    }

    pub fn not_saved(&mut self, f: &InkFile) {
        self.changed = true;
        self.set_aside |= f.set_aside;
    }

    /// The file on disk could not be read: the next save keeps it under
    /// another name.
    pub fn keep_old_file(&mut self) {
        self.set_aside = true;
    }

    fn to_bytes(&self) -> Vec<u8> {
        let mut o = MAGIC.to_vec();
        o.extend(VERSION.to_le_bytes());
        let mut b = Vec::new();
        ink::put_var(&mut b, self.sources as u64);
        ink::put_var(&mut b, u64::from(self.next_id));
        record(&mut o, b'H', &b);
        // The page list: runs of PDF pages, and answer pages.
        b.clear();
        let mut i = 0;
        while i < self.pages.len() {
            match self.pages[i].kind {
                Kind::Source(s) => {
                    let n = self.pages[i..]
                        .iter()
                        .enumerate()
                        .take_while(|(k, p)| p.kind == Kind::Source(s + k))
                        .count();
                    b.push(0);
                    ink::put_var(&mut b, s as u64);
                    ink::put_var(&mut b, n as u64);
                    i += n;
                }
                kind => {
                    put_answer(&mut b, kind);
                    i += 1;
                }
            }
        }
        record(&mut o, b'L', &b);
        let own = self.pages.iter().map(|p| (p.kind, &p.ink));
        let lost = self.lost.iter().map(|(s, ink)| (Kind::Source(*s), ink));
        for (kind, strokes) in own.chain(lost).filter(|(_, s)| !s.is_empty()) {
            b.clear();
            match kind {
                Kind::Source(s) => {
                    b.push(0);
                    ink::put_var(&mut b, s as u64);
                }
                a => put_answer(&mut b, a),
            }
            ink::encode(&mut b, strokes, ink::GRID, true);
            record(&mut o, b'I', &b);
        }
        record(&mut o, b'E', &[]);
        o
    }

    /// Reads what can be read. `false`: something was not whole.
    fn from_bytes(bytes: &[u8], sources: usize) -> (Worksheet, bool) {
        let mut w = Worksheet::new(sources);
        let head = MAGIC.len() + 2;
        // Version 1: an 8-step grid, no stroke times. Version 2 (below):
        // the 32-step grid and spans. Both read; only 2 is written.
        let version = if bytes.len() >= head && bytes[..MAGIC.len()] == MAGIC[..] {
            u16::from_le_bytes([bytes[MAGIC.len()], bytes[MAGIC.len() + 1]])
        } else {
            0
        };
        if version != 1 && version != VERSION {
            return (w, false);
        }
        let (grid, times) = if version == 1 {
            (ink::GRID_OLD, false)
        } else {
            (ink::GRID, true)
        };
        let mut rest = &bytes[head..];
        let (mut whole, mut ended) = (true, false);
        let mut list: Option<Vec<Kind>> = None;
        let mut inks: Vec<(Kind, Strokes)> = Vec::new();
        while let Some((h, tail)) = rest.split_at_checked(9) {
            let len = u32::from_le_bytes([h[1], h[2], h[3], h[4]]) as usize;
            let sum = u32::from_le_bytes([h[5], h[6], h[7], h[8]]);
            let Some((body, next)) = tail.split_at_checked(len) else {
                break;
            };
            rest = next;
            if crc32(h[0], body) != sum {
                whole = false;
                // Ink in a broken part is read as far as it makes sense.
                if h[0] != b'I' {
                    continue;
                }
            }
            let mut b = body;
            match h[0] {
                b'H' => {
                    ink::get_var(&mut b);
                    let id = ink::get_var(&mut b).unwrap_or(1);
                    w.next_id = w.next_id.max(id.min(u64::from(MAX_ID)) as u32);
                }
                b'L' => match read_list(b) {
                    Some(l) => list = Some(l),
                    None => whole = false,
                },
                b'I' => match read_key(&mut b) {
                    Some(kind) => {
                        let (s, all) = ink::decode(&mut b, grid, times);
                        whole &= all;
                        if !s.is_empty() {
                            inks.push((kind, s));
                        }
                    }
                    None => whole = false,
                },
                b'E' => {
                    ended = true;
                    break;
                }
                // Written by a later Folio: not lost, but not shown either.
                _ => whole = false,
            }
        }
        whole &= ended && list.is_some();

        // Every page of the PDF is there once, whatever the list says.
        let mut pages: Vec<Page> = Vec::new();
        let mut seen = vec![false; sources];
        let mut ids = Vec::new();
        for kind in list.unwrap_or_default() {
            match kind {
                Kind::Source(s) if s < sources && !seen[s] => seen[s] = true,
                Kind::Answer { id, .. } if !ids.contains(&id) && ids.len() < MAX_ANSWERS => {
                    ids.push(id);
                }
                _ => continue,
            }
            pages.push(Page::new(kind));
        }
        // Pages the list does not have: a longer PDF under the same name.
        // They go after the last PDF page, before answers at the end.
        let at = pages
            .iter()
            .rposition(|p| !p.is_answer())
            .map_or(0, |i| i + 1);
        let more = (0..sources).filter(|s| !seen[*s]);
        pages.splice(at..at, more.map(|s| Page::new(Kind::Source(s))));
        for (kind, strokes) in inks {
            let same = |k: Kind| match (k, kind) {
                (Kind::Source(a), Kind::Source(b)) => a == b,
                (Kind::Answer { id: a, .. }, Kind::Answer { id: b, .. }) => a == b,
                _ => false,
            };
            match (pages.iter_mut().find(|p| same(p.kind)), kind) {
                (Some(p), _) => {
                    let mut all = Strokes::clone(&p.ink);
                    all.extend(strokes);
                    p.ink = Arc::new(all);
                }
                (None, Kind::Source(s)) => w.lost.push((s, Arc::new(strokes))),
                // Its place is lost, its ink is not.
                (None, k) => pages.push(Page {
                    kind: k,
                    ink: Arc::new(strokes),
                }),
            }
        }
        let most = pages
            .iter()
            .filter_map(|p| match p.kind {
                Kind::Answer { id, .. } => Some(id),
                Kind::Source(_) => None,
            })
            .max();
        if most.is_some_and(|i| i > MAX_ID) {
            // Only a broken part has such a number: they are given out anew.
            let mut n = 0;
            for p in &mut pages {
                if let Kind::Answer { id, .. } = &mut p.kind {
                    n += 1;
                    *id = n;
                }
            }
            w.next_id = n + 1;
        } else {
            w.next_id = w.next_id.max(most.map_or(1, |i| i + 1));
        }
        w.pages = pages;
        (w, whole)
    }

    // ---------------------------------------------------------- export

    /// What an export needs, on its own, so that it can run on another
    /// thread while writing goes on. `title` is the PDF's name on the shelf.
    pub fn export_job(
        &self,
        pdf: &Pdf,
        title: &str,
        what: ExportWhat,
    ) -> Result<ExportJob, folio_pdf::Error> {
        let mut answers = 0;
        let pages: Vec<(Page, usize)> = self
            .pages
            .iter()
            .map(|p| {
                answers += usize::from(p.is_answer());
                (p.clone(), answers)
            })
            .filter(|(p, _)| p.is_answer() || !what.answers_only)
            .collect();
        Ok(ExportJob {
            pdf: pdf.reopen()?,
            title: title.to_string(),
            pages,
            gray_print: what.gray_print,
        })
    }
}

/// The bytes of one worksheet file on their way to the disk.
#[derive(Debug)]
pub struct InkFile {
    path: PathBuf,
    /// `None`: nothing is written on the PDF any more, and the file goes.
    bytes: Option<Vec<u8>>,
    /// The old file is not whole. It is renamed (`.ink.damaged-1`, ...), never
    /// written over.
    set_aside: bool,
}

impl InkFile {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The book moved before this was written.
    pub fn move_to(&mut self, path: PathBuf) {
        self.path = path;
    }

    pub fn write(&self) -> io::Result<()> {
        let path = &self.path;
        let dir = path.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(dir)?;
        let tmp = path.with_extension(format!("ink.tmp{}", std::process::id()));
        if let Some(bytes) = &self.bytes {
            let written = (|| {
                let mut f = fs::File::create(&tmp)?;
                f.write_all(bytes)?;
                f.sync_all()
            })();
            if let Err(e) = written {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        }
        keep_v1_copy(path);
        if self.set_aside && path.exists() {
            let keep = (1..10_000)
                .map(|n| path.with_extension(format!("ink.damaged-{n}")))
                .find(|p| !p.exists())
                .ok_or_else(|| io::Error::other("no name left for the damaged file"))?;
            fs::rename(path, keep)?;
        }
        match self.bytes {
            Some(_) => fs::rename(&tmp, path)?,
            None => match fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            },
        }
        if let Ok(d) = fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    }
}

/// Keeps the version 1 file beside a version 2 write over it, as
/// `<name>.ink.v1`: an older build opens a version 2 file as empty and
/// damaged, so the first write over a version 1 file leaves it a copy
/// it can still read. Never overwrites an existing copy (create-new
/// only), syncs it, and on failure logs and leaves the save to go
/// ahead. The name is never a worksheet file, a damaged set-aside
/// (`…ink.damaged-1`), or a stale temp: nothing reads or removes it.
fn keep_v1_copy(path: &Path) {
    let backup = path.with_extension("ink.v1");
    let mut head = [0u8; MAGIC.len() + 2];
    let Ok(mut f) = fs::File::open(path) else {
        return;
    };
    if f.read_exact(&mut head).is_err()
        || head[..MAGIC.len()] != MAGIC[..]
        || u16::from_le_bytes([head[MAGIC.len()], head[MAGIC.len() + 1]]) != 1
    {
        return;
    }
    let copied = (|| -> io::Result<()> {
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&backup)?;
        let mut src = fs::File::open(path)?;
        io::copy(&mut src, &mut out)?;
        out.sync_all()
    })();
    if let Err(e) = copied {
        if e.kind() != io::ErrorKind::AlreadyExists {
            eprintln!(
                "folio-remarkable: keeping a version 1 copy of {} failed: {e}",
                path.display()
            );
            let _ = fs::remove_file(&backup);
        }
    }
}

/// Question pages and answer pages in a stored worksheet, without reading the
/// ink. `None`: there is no file, or its start is damaged.
pub fn stored_counts(root: &Path, rel: &str) -> Option<(usize, usize)> {
    let mut head = Vec::new();
    fs::File::open(Worksheet::file_path(root, rel))
        .ok()?
        .take(256 * 1024)
        .read_to_end(&mut head)
        .ok()?;
    let mut rest = head.strip_prefix(&MAGIC[..])?.get(2..)?;
    let (mut sources, mut answers) = (None, 0);
    while let Some((h, tail)) = rest.split_at_checked(9) {
        let len = u32::from_le_bytes([h[1], h[2], h[3], h[4]]) as usize;
        let (mut body, next) = tail.split_at_checked(len)?;
        rest = next;
        match h[0] {
            b'H' => sources = ink::get_var(&mut body),
            b'L' => {
                let l = read_list(body)?;
                answers = l.iter().filter(|k| !matches!(k, Kind::Source(_))).count();
                break;
            }
            _ => break,
        }
    }
    Some((usize::try_from(sources?).ok()?, answers))
}

/// "2 question pages and 1 answer page".
pub fn count_text((q, a): (usize, usize)) -> String {
    let word = |n: usize| if n == 1 { "page" } else { "pages" };
    let mut s = format!("{q} question {}", word(q));
    if a > 0 {
        s.push_str(&format!(" and {a} answer {}", word(a)));
    }
    s
}

/// The two choices on the Export screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExportWhat {
    /// "Answer pages only".
    pub answers_only: bool,
    /// "Gray, so the writing stands out".
    pub gray_print: bool,
}

/// An export ready to run. It holds the file's bytes (shared with the open
/// PDF) and the ink as it was.
pub struct ExportJob {
    pdf: Pdf,
    title: String,
    /// Pages with the number of the answer pages up to and with them.
    pages: Vec<(Page, usize)>,
    gray_print: bool,
}

impl ExportJob {
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Writes `<title>, answered.pdf` into `<root>/exported`, with a number
    /// when that name is taken. `replace` is the file an earlier run of the
    /// same screen made. `progress(done, all)` returns `false` to stop.
    pub fn run(
        &self,
        root: &Path,
        replace: Option<&Path>,
        progress: &mut dyn FnMut(usize, usize) -> bool,
    ) -> Result<Exported, folio_pdf::Error> {
        let mut fonts = Fonts::new();
        let name = format!("{}, answered", short_title(&self.title));
        self.pdf.export(
            &root.join("exported"),
            &name,
            replace,
            &Options {
                gray_print: self.gray_print,
                title: name.clone(),
            },
            self.pages.len(),
            &mut |i| {
                let (page, number) = &self.pages[i];
                match page.kind {
                    Kind::Source(s) => Sheet::Source {
                        page: s,
                        shapes: ink::shapes(&page.ink).collect(),
                    },
                    Kind::Answer {
                        paper,
                        question,
                        height,
                        ..
                    } => {
                        let head = heading(&self.title, *number);
                        let mut shapes = paper_shapes(&mut fonts, paper, &head, height);
                        shapes.extend(ink::shapes(&page.ink));
                        let width = self
                            .pdf
                            .page_size(question)
                            .ok()
                            .filter(|(w, h)| h > w && (300.0..=1200.0).contains(w))
                            .map_or(A4_WIDTH, |s| s.0);
                        Sheet::Blank {
                            width,
                            height: width * height / PAGE_UNITS,
                            shapes,
                        }
                    }
                }
            },
            progress,
        )
    }
}

/// Titles can be whole sentences; the file name keeps its ending.
fn short_title(title: &str) -> &str {
    let mut end = title.len().min(120);
    while !title.is_char_boundary(end) {
        end -= 1;
    }
    title[..end].trim_end()
}

const MAGIC: &[u8; 8] = b"FOLIOINK";
/// File version written now. Version 1 (8-step grid, no stroke spans)
/// still reads; its strokes keep their look, and only the overlap and
/// joining rules that need no stored times apply to them (overlaps are
/// drawn once from the first read on).
const VERSION: u16 = 2;

fn record(o: &mut Vec<u8>, tag: u8, body: &[u8]) {
    o.push(tag);
    o.extend((body.len() as u32).to_le_bytes());
    o.extend(crc32(tag, body).to_le_bytes());
    o.extend(body);
}

fn crc32(tag: u8, body: &[u8]) -> u32 {
    let table: [u32; 16] = std::array::from_fn(|i| {
        (0..4).fold(i as u32, |c, _| {
            (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg())
        })
    });
    !std::iter::once(&tag).chain(body).fold(!0u32, |mut c, &b| {
        c ^= u32::from(b);
        c = (c >> 4) ^ table[(c & 15) as usize];
        (c >> 4) ^ table[(c & 15) as usize]
    })
}

fn put_answer(b: &mut Vec<u8>, kind: Kind) {
    if let Kind::Answer {
        paper,
        id,
        question,
        height,
    } = kind
    {
        b.push(1);
        b.push(match paper {
            Paper::Lined => 0,
            Paper::Squared => 1,
            Paper::Blank => 2,
        });
        ink::put_var(b, u64::from(id));
        ink::put_var(b, question as u64);
        ink::put_var(b, height.round() as u64);
    }
}

/// A page's name on disk: a PDF page or a whole answer page.
fn read_key(b: &mut &[u8]) -> Option<Kind> {
    let (&k, rest) = b.split_first()?;
    *b = rest;
    match k {
        0 => Some(Kind::Source(usize::try_from(ink::get_var(b)?).ok()?)),
        1 => {
            let (&p, rest) = b.split_first()?;
            *b = rest;
            Some(Kind::Answer {
                paper: *Paper::ALL.get(usize::from(p))?,
                id: u32::try_from(ink::get_var(b)?).ok()?,
                question: usize::try_from(ink::get_var(b)?).ok()?,
                height: usable_height(ink::get_var(b)? as f32),
            })
        }
        _ => None,
    }
}

fn read_list(mut b: &[u8]) -> Option<Vec<Kind>> {
    let mut out = Vec::new();
    while !b.is_empty() {
        match read_key(&mut b)? {
            Kind::Source(s) => {
                let n = usize::try_from(ink::get_var(&mut b)?).ok()?;
                if n > folio_pdf::MAX_PAGES || out.len() + n > folio_pdf::MAX_PAGES * 2 {
                    return None;
                }
                out.extend((s..s.checked_add(n)?).map(Kind::Source));
            }
            a => out.push(a),
        }
    }
    Some(out)
}

/// `count` pages come in at `at`: bookmarks from there on move with theirs.
pub fn marks_in(marks: &mut [Mark], at: usize, count: usize) {
    for m in marks.iter_mut().filter(|m| m.0 >= at) {
        m.0 += count;
    }
}

/// `count` pages go out at `at`: their bookmarks go, later ones move up.
pub fn marks_out(marks: &mut Vec<Mark>, at: usize, count: usize) {
    marks.retain(|m| m.0 < at || m.0 >= at + count);
    for m in marks.iter_mut().filter(|m| m.0 >= at) {
        m.0 -= count;
    }
}

fn usable_height(h: f32) -> f32 {
    if h.is_finite() {
        h.clamp(800.0, 2400.0).round()
    } else {
        ANSWER_HEIGHT
    }
}

/// Height in page units of a new answer page: the question page's own shape
/// when that is an upright sheet, so the two are the same size on the glass
/// and in the export.
pub fn answer_height((w, h): (f32, f32)) -> f32 {
    let r = h / w;
    if (1.15..=1.6).contains(&r) {
        (r * PAGE_UNITS).round()
    } else {
        ANSWER_HEIGHT
    }
}

// ------------------------------------------------------------ the paper

fn heading(title: &str, n: usize) -> String {
    format!("{title}, answer page {n}")
}

const HEAD_SIZE: f32 = 27.0;
const HEAD_AT: (f32, f32) = (40.0, 84.0);
const HEAD_GRAY: u8 = 0x44;

/// Shortens a long title so that the page number stays in view.
fn fit_heading(fonts: &mut Fonts, head: &str, px: f32) -> String {
    let room = (PAGE_UNITS - 2.0 * HEAD_AT.0) * px / HEAD_SIZE;
    if fonts.measure_text(Face::Sans, px, head) <= room {
        return head.to_string();
    }
    let cut = head.rfind(", answer page ").unwrap_or(head.len());
    let (title, tail) = head.split_at(cut);
    let tail_w = fonts.measure_text(Face::Sans, px, tail);
    format!("{}{tail}", fit(fonts, Face::Sans, px, title, room - tail_w))
}

/// An answer page's lines and heading as shapes, for the export.
fn paper_shapes(fonts: &mut Fonts, paper: Paper, head: &str, height: f32) -> Vec<Shape> {
    let (lines, gray) = paper.lines(height);
    let head = fit_heading(fonts, head, HEAD_SIZE);
    let outline: Vec<OutlineStep> =
        fonts.text_outline(Face::Sans, HEAD_SIZE, HEAD_AT.0, HEAD_AT.1, &head);
    let mut out = Vec::new();
    if !lines.is_empty() {
        out.push(Shape::Lines {
            lines,
            width: 2.0,
            gray,
        });
    }
    out.push(Shape::Fill {
        outline,
        gray: HEAD_GRAY,
    });
    out.push(Shape::Lines {
        lines: vec![[0.0, 130.0, PAGE_UNITS, 130.0]],
        width: 3.0,
        gray: HEAD_GRAY,
    });
    out
}

/// Draws an answer page's paper: white, its lines, and `head` with the rule
/// under it. Only `view.clip` changes.
pub fn draw_paper(
    c: &mut Canvas,
    fonts: &mut Fonts,
    paper: Paper,
    head: Option<&str>,
    height: f32,
    view: &InkView,
) {
    paper_lines(c, paper, height, view, 2.0);
    let Some(head) = head else {
        return;
    };
    let gray = f32::from(HEAD_GRAY);
    line(c, view, [0.0, 130.0, PAGE_UNITS, 130.0], 3.0, gray);
    let px = HEAD_SIZE * view.scale;
    let area = view
        .area([0.0, 40.0, PAGE_UNITS, 110.0], 0.0)
        .cut(Area::of(c));
    if !(3.0..=400.0).contains(&px) || area.is_empty() {
        return;
    }
    let head = fit_heading(fonts, head, px);
    // Text is drawn on a canvas of its own, as it cannot be clipped.
    let mut t = Canvas::new((area.x1 - area.x0) as u32, (area.y1 - area.y0) as u32);
    let x = HEAD_AT.0 * view.scale + view.x - area.x0 as f32;
    let y = HEAD_AT.1 * view.scale + view.y - area.y0 as f32;
    fonts.draw_text_ink(&mut t, Face::Sans, px, x, y, &head, HEAD_GRAY);
    for row in 0..t.height as usize {
        let from = &t.pixels[row * t.width as usize..][..t.width as usize];
        let at = (area.y0 as usize + row) * c.width as usize + area.x0 as usize;
        for (p, t) in c.pixels[at..at + from.len()].iter_mut().zip(from) {
            *p = (*p).min(*t);
        }
    }
}

/// The small picture of a paper on the "Add answer pages" sheet, 240 x 310 at
/// full size: no heading, and thicker lines so that they show.
pub fn draw_paper_sample(c: &mut Canvas, paper: Paper, area: Area) {
    let view = InkView {
        scale: (area.x1 - area.x0) as f32 / 240.0 * 0.194,
        x: area.x0 as f32,
        y: area.y0 as f32,
        clip: area,
    };
    paper_lines(c, paper, ANSWER_HEIGHT, &view, 7.0);
}

fn paper_lines(c: &mut Canvas, paper: Paper, height: f32, view: &InkView, width: f32) {
    let clip = view.clip.cut(Area::of(c));
    if clip.is_empty() || !(view.scale.is_finite() && view.scale > 0.0) {
        return;
    }
    // White where the page is; what is around it stays.
    let page = view.area([0.0, 0.0, PAGE_UNITS, height], 0.0).cut(clip);
    if !page.is_empty() {
        c.fill_rect(
            page.x0,
            page.y0,
            (page.x1 - page.x0) as u32,
            (page.y1 - page.y0) as u32,
            255,
        );
    }
    let (lines, gray) = paper.lines(height);
    for l in lines {
        line(c, view, l, width, f32::from(gray));
    }
}

/// An upright or level line with its exact share of every pixel; crossings do
/// not get darker.
fn line(c: &mut Canvas, view: &InkView, l: [f32; 4], width: f32, gray: f32) {
    let r = width / 2.0;
    let (gx, gy) = if l[1] == l[3] { (0.0, r) } else { (r, 0.0) };
    let clip = view.clip.cut(Area::of(c));
    let x0 = ((l[0] - gx).max(0.0) * view.scale + view.x).max(clip.x0 as f32);
    let x1 = ((l[2] + gx).min(PAGE_UNITS) * view.scale + view.x).min(clip.x1 as f32);
    let y0 = ((l[1] - gy) * view.scale + view.y).max(clip.y0 as f32);
    let y1 = ((l[3] + gy) * view.scale + view.y).min(clip.y1 as f32);
    if !(x1 > x0 && y1 > y0) {
        return;
    }
    let share = |a: f32, b: f32, i: i32| (b.min(i as f32 + 1.0) - a.max(i as f32)).max(0.0);
    for y in y0.floor() as i32..(y1.ceil() as i32).min(clip.y1) {
        let sy = share(y0, y1, y);
        for x in x0.floor() as i32..(x1.ceil() as i32).min(clip.x1) {
            let v = 255.0 - share(x0, x1, x) * sy * (255.0 - gray);
            let p = &mut c.pixels[(y as u32 * c.width + x as u32) as usize];
            *p = (*p).min(v.round() as u8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bookmarks(pages: &[usize]) -> Vec<Mark> {
        pages.iter().map(|p| (*p, 100 + *p as u64)).collect()
    }

    fn places(marks: &[Mark]) -> Vec<usize> {
        marks.iter().map(|m| m.0).collect()
    }
    use crate::ink::Kind as Tool;

    fn stroke(x: f32, y: f32) -> Stroke {
        Stroke::new(Tool::Pen, 8.0, vec![(x, y), (x + 50.0, y + 5.0)]).unwrap()
    }

    fn names(w: &Worksheet) -> Vec<String> {
        (0..w.len()).map(|i| w.name(i)).collect()
    }

    #[test]
    fn answer_pages_are_named_counted_and_hold_their_question() {
        let mut w = Worksheet::new(2);
        let mut marks = bookmarks(&[0, 1]);
        assert_eq!(names(&w), ["1", "2"]);
        assert_eq!(w.count_text(), "2 question pages");
        assert_eq!(w.bar_name(1), "Question");
        assert!(!w.offers_new(1));
        let at = w.add_answers(Paper::Lined, 2, Place::AfterThis, 0, 1605.0, &mut marks);
        assert_eq!(at, Some(1));
        assert_eq!(
            names(&w),
            ["Question 1", "Answer 1", "Answer 2", "Question 2"]
        );
        assert_eq!(
            places(&marks),
            [0, 3],
            "the bookmark went along with page 2"
        );
        assert_eq!(marks[1].1, 101, "and stays as old as it was");
        assert_eq!(w.count_text(), "2 question pages and 2 answer pages");
        assert_eq!(w.question_of(2), 0);
        assert_eq!(w.heading(2, "Maths").unwrap(), "Maths, answer page 2");
        // From an answer page, new pages belong to the same question.
        let at = w
            .add_answers(Paper::Squared, 1, Place::AtEnd, 1, 1605.0, &mut marks)
            .unwrap();
        assert_eq!((at, w.question_of(at)), (4, 0));
        assert!(w.offers_new(4) && !w.offers_new(2));
        let new = w.add_same(4, &mut marks).unwrap();
        assert!(matches!(
            w.pages()[new].kind,
            Kind::Answer {
                paper: Paper::Squared,
                ..
            }
        ));
        assert_eq!(w.bar_name(new), "Answer 4");
        assert_eq!(w.add_same(0, &mut marks), None);
    }

    #[test]
    fn undo_takes_back_writing_erasing_and_pages_in_turn() {
        let mut w = Worksheet::new(2);
        let mut marks = bookmarks(&[1]);
        assert!(!w.can_undo());
        w.add_stroke(0, stroke(100.0, 100.0));
        w.add_stroke(0, stroke(100.0, 300.0));
        // One wipe over both strokes, in many small moves, is one step.
        for y in 0..60 {
            let y = y as f32 * 5.0 + 50.0;
            w.erase(0, (120.0, y), (120.0, y + 5.0));
        }
        w.erase_done();
        assert!(w.pages()[0].ink.is_empty());
        w.add_answers(Paper::Blank, 1, Place::AfterThis, 0, 1605.0, &mut marks);
        w.add_stroke(1, stroke(5.0, 5.0));
        marks.push((1, 101));
        marks.sort_unstable();
        assert_eq!(places(&marks), [1, 2]);
        assert_eq!(w.remove_answer(1, &mut marks), Some(1));
        assert_eq!(places(&marks), [1]);
        assert_eq!(w.remove_answer(1, &mut marks), None, "never a PDF page");

        assert_eq!(w.undo(&mut marks), Some(1));
        assert_eq!((places(&marks), w.pages()[1].ink.len()), (vec![1, 2], 1));
        w.undo(&mut marks);
        assert!(w.pages()[1].ink.is_empty());
        assert_eq!(w.undo(&mut marks), Some(0));
        assert_eq!((places(&marks), w.len()), (vec![1], 2));
        w.undo(&mut marks);
        assert_eq!(w.pages()[0].ink.len(), 2);
        w.undo(&mut marks);
        w.undo(&mut marks);
        assert!(w.pages()[0].ink.is_empty() && !w.can_undo());
        assert_eq!(w.undo(&mut marks), None);
    }

    #[test]
    fn two_wipes_are_two_steps_and_the_history_has_an_end() {
        let mut w = Worksheet::new(1);
        for i in 0..100 {
            w.add_stroke(0, stroke(100.0, 100.0 * i as f32));
        }
        w.erase(0, (100.0, 0.0), (100.0, 0.0)).unwrap();
        w.erase_done();
        w.erase(0, (100.0, 200.0), (100.0, 200.0)).unwrap();
        w.erase_done();
        assert_eq!(w.erase(0, (900.0, 200.0), (900.0, 200.0)), None);
        w.undo(&mut Vec::new());
        assert_eq!(w.pages()[0].ink.len(), 99);
        let mut n = 1;
        while w.undo(&mut Vec::new()).is_some() {
            n += 1;
        }
        assert_eq!(n, HISTORY);
    }

    #[test]
    fn clear_empties_the_sheet_and_keeps_its_bookmarks() {
        let mut w = Worksheet::new(3);
        let mut marks = bookmarks(&[2]);
        w.add_answers(Paper::Lined, 2, Place::AfterThis, 0, 1605.0, &mut marks);
        w.add_stroke(4, stroke(1.0, 1.0));
        marks.push((1, 101));
        w.clear(&mut marks);
        assert_eq!(places(&marks), [2]);
        assert!(!w.has_work() && !w.can_undo() && w.is_changed());
        assert_eq!(names(&w), ["1", "2", "3"]);
    }

    fn sample() -> Worksheet {
        let mut w = Worksheet::new(5);
        let mut m = Vec::new();
        w.add_stroke(0, stroke(10.0, 20.0));
        w.add_stroke(4, stroke(30.0, 40.0));
        w.add_answers(Paper::Squared, 2, Place::AfterThis, 1, 1754.0, &mut m);
        w.add_answers(Paper::Lined, 1, Place::AtEnd, 1, 1605.0, &mut m);
        w.add_stroke(3, stroke(50.0, 60.0));
        w.add_stroke(3, stroke(50.0, 90.0));
        w.add_stroke(7, stroke(70.0, 80.0));
        w
    }

    fn same(a: &Worksheet, b: &Worksheet) {
        assert_eq!(a.pages, b.pages);
    }

    #[test]
    fn a_stored_sheet_is_counted_without_reading_its_ink() {
        let dir = tempfile::tempdir().unwrap();
        let (root, rel) = (dir.path(), "School/गणित 4.pdf");
        let path = Worksheet::file_path(root, rel);
        assert_eq!(stored_counts(root, rel), None);
        let mut w = sample();
        w.save(&path).unwrap();
        let answers = w.pages().iter().filter(|p| p.is_answer()).count();
        assert!(answers > 0);
        assert_eq!(stored_counts(root, rel), Some((5, answers)));
        // Cut in the ink it still counts; junk does not.
        let all = fs::read(&path).unwrap();
        fs::write(&path, &all[..all.len() - 10]).unwrap();
        assert_eq!(stored_counts(root, rel), Some((5, answers)));
        for n in 0..all.len().min(80) {
            fs::write(&path, &all[..n]).unwrap();
            stored_counts(root, rel);
        }
        fs::write(&path, "not a worksheet").unwrap();
        assert_eq!(stored_counts(root, rel), None);
        assert_eq!(count_text((1, 0)), "1 question page");
        assert_eq!(count_text((2, 1)), "2 question pages and 1 answer page");
    }

    #[test]
    fn a_broken_page_number_does_not_stop_new_pages() {
        let mut o = MAGIC.to_vec();
        o.extend(VERSION.to_le_bytes());
        let answer = |id| Kind::Answer {
            paper: Paper::Lined,
            id,
            question: 0,
            height: 1605.0,
        };
        let mut b = Vec::new();
        put_answer(&mut b, answer(u32::MAX));
        ink::encode(&mut b, &[Arc::new(stroke(1.0, 1.0))], ink::GRID, true);
        record(&mut o, b'I', &b);
        let (mut w, _) = Worksheet::from_bytes(&o, 1);
        assert_eq!((w.len(), w.pages()[1].ink.len()), (2, 1));
        let to = w.add_same(1, &mut Vec::new()).unwrap();
        w.add_stroke(to, stroke(2.0, 2.0));
        let (back, _) = Worksheet::from_bytes(&w.to_bytes(), 1);
        same(&w, &back);
    }

    #[test]
    fn a_file_gives_everything_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = Worksheet::file_path(dir.path(), "School/गणित 4.pdf");
        let (w, how) = Worksheet::load(&path, 5).unwrap();
        assert_eq!((w.has_work(), how), (false, Loaded::New));
        let mut w = sample();
        w.save(&path).unwrap();
        assert!(!w.is_changed());
        let (mut back, how) = Worksheet::load(&path, 5).unwrap();
        assert_eq!(how, Loaded::Whole);
        same(&w, &back);
        assert_eq!(back.next_id, w.next_id);
        // Nothing but the file is left behind.
        let names = |d: &Path| fs::read_dir(d.join("state/worksheets")).unwrap().count();
        assert_eq!(names(dir.path()), 1);
        back.add_stroke(1, stroke(1.0, 1.0));
        back.save(&path).unwrap();
        assert_eq!(names(dir.path()), 1);
    }

    #[test]
    fn a_damaged_file_is_kept_and_the_rest_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.ink");
        let w = sample();
        let good = w.to_bytes();
        // Break the ink of the first page: everything else is there.
        let mut bad = good.clone();
        let mut first = MAGIC.len() + 2;
        while good[first] != b'I' {
            let len: [u8; 4] = good[first + 1..first + 5].try_into().unwrap();
            first += 9 + u32::from_le_bytes(len) as usize;
        }
        bad[first + 14] ^= 0x55;
        fs::write(&path, &bad).unwrap();
        let (mut back, how) = Worksheet::load(&path, 5).unwrap();
        assert_eq!(how, Loaded::Damaged);
        assert_eq!(back.len(), w.len());
        assert_eq!(back.pages[3], w.pages[3]);
        assert_eq!(fs::read(&path).unwrap(), bad, "reading changes nothing");
        back.add_stroke(0, stroke(1.0, 1.0));
        back.save(&path).unwrap();
        assert_eq!(fs::read(path.with_extension("ink.damaged-1")).unwrap(), bad);
        assert_eq!(Worksheet::load(&path, 5).unwrap().1, Loaded::Whole);
        // Not our file at all, or one from a later version.
        let mut later = good.clone();
        later[8] = 9;
        for other in [b"hello".to_vec(), Vec::new(), later] {
            fs::write(&path, &other).unwrap();
            let (mut w, how) = Worksheet::load(&path, 5).unwrap();
            assert_eq!((how, w.len(), w.has_work()), (Loaded::Damaged, 5, false));
            w.add_stroke(0, stroke(1.0, 1.0));
            w.save(&path).unwrap();
            let kept = fs::read_dir(dir.path())
                .unwrap()
                .flatten()
                .any(|e| e.path() != path && fs::read(e.path()).unwrap() == other);
            assert!(kept);
        }
    }

    #[test]
    fn any_damage_reads_without_a_panic() {
        let good = sample().to_bytes();
        let mut seed = 3u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 8
        };
        for i in 0..good.len() {
            let (w, whole) = Worksheet::from_bytes(&good[..i], 5);
            assert!(!whole && w.len() >= 5);
        }
        for _ in 0..4000 {
            let mut b = good.clone();
            for _ in 0..1 + next() % 4 {
                let at = next() as usize % b.len();
                b[at] = next() as u8;
            }
            let sources = next() as usize % 9;
            let (mut w, _) = Worksheet::from_bytes(&b, sources);
            let own = w.pages.iter().filter(|p| !p.is_answer()).count();
            assert_eq!(own, sources);
            w.changed = true;
            let (again, whole) = Worksheet::from_bytes(&w.to_bytes(), sources);
            assert!(whole);
            assert_eq!(again.len(), w.len());
        }
    }

    #[test]
    fn a_shorter_pdf_under_the_same_name_loses_no_ink() {
        let w = sample();
        let (short, whole) = Worksheet::from_bytes(&w.to_bytes(), 2);
        assert!(whole);
        assert_eq!(short.counts(), (2, 3));
        let (back, _) = Worksheet::from_bytes(&short.to_bytes(), 5);
        assert_eq!(back.pages[back.place_of(4)].ink, w.pages[w.place_of(4)].ink);
        let (long, _) = Worksheet::from_bytes(&w.to_bytes(), 7);
        assert_eq!(long.counts(), (7, 3));
        assert_eq!(
            long.pages.last().unwrap().kind,
            w.pages.last().unwrap().kind
        );
    }

    #[test]
    fn paper_looks_like_the_prototype() {
        let mut fonts = Fonts::new();
        let mut c = Canvas::new(1240, 1605);
        c.fill(9);
        let view = InkView {
            scale: 1.0,
            x: 0.0,
            y: 0.0,
            clip: Area::new(0, 0, 1240, 1605),
        };
        draw_paper(
            &mut c,
            &mut fonts,
            Paper::Lined,
            Some("Maths, answer page 1"),
            1605.0,
            &view,
        );
        let at = |c: &Canvas, x: u32, y: u32| c.pixels[(y * 1240 + x) as usize];
        // Rows at 206 + 62 i, two units thick, 22 of them.
        let rows: Vec<u32> = (140..1605).filter(|y| at(&c, 600, *y) == 0x99).collect();
        assert_eq!(rows.len(), 44);
        assert_eq!((rows[0], rows[1], rows[43]), (205, 206, 1508));
        assert_eq!(at(&c, 112, 1600), 0x99);
        assert_eq!(at(&c, 116, 1600), 255);
        assert_eq!(at(&c, 600, 129), 0x44);
        assert!(
            (40..90).any(|y| (40..400).any(|x| at(&c, x, y) < 0x60)),
            "heading"
        );
        draw_paper(&mut c, &mut fonts, Paper::Squared, None, 1605.0, &view);
        assert_eq!(
            (60..1605).filter(|y| at(&c, 20, *y) == 0xAA).count(),
            33 * 2
        );
        assert_eq!(
            (0..1240).filter(|x| at(&c, *x, 150) == 0xAA).count(),
            26 * 2 + 1
        );
        draw_paper(&mut c, &mut fonts, Paper::Blank, None, 1605.0, &view);
        assert!(c.pixels.iter().all(|p| *p == 255));
    }

    #[test]
    fn a_long_title_keeps_the_page_number() {
        let mut f = Fonts::new();
        for t in [
            "A very long title ".repeat(20),
            "गणित का बहुत लंबा शीर्षक ".repeat(20),
        ] {
            let h = fit_heading(&mut f, &heading(&t, 12), HEAD_SIZE);
            assert!(h.ends_with(", answer page 12"), "{h}");
            assert!(f.measure_text(Face::Sans, HEAD_SIZE, &h) <= 1161.0);
        }
    }

    fn hi(pts: &[(f32, f32)], t0: i64) -> Stroke {
        let mut l = ink::LiveStroke::new(Tool::Highlight, ink::HIGHLIGHT_WIDTH, pts[0]);
        l.stamp(t0);
        for (i, p) in pts.iter().enumerate().skip(1) {
            l.add_t(*p, Some(t0 + i as i64 * 100));
        }
        l.finish()
    }

    #[test]
    fn highlight_pieces_join_on_the_page_and_undo_takes_both_back() {
        let mut w = Worksheet::new(1);
        w.add_stroke(
            0,
            hi(&[(100.0, 100.0), (200.0, 106.0), (300.0, 100.0)], 1000),
        );
        w.add_stroke(
            0,
            hi(&[(318.0, 103.0), (420.0, 98.0), (520.0, 104.0)], 1450),
        );
        assert_eq!(w.pages()[0].ink.len(), 1, "one highlight, as written");
        assert_eq!(w.pages()[0].ink[0].points().len(), 2, "straight, no step");
        assert_eq!(w.undo(&mut Vec::new()), Some(0));
        assert!(w.pages()[0].ink.is_empty(), "one Undo takes the sweep back");
        assert!(!w.can_undo());
    }

    #[test]
    fn a_version_1_file_still_opens_with_its_look() {
        // Hand-built the way version 1 wrote: 8-step grid, no spans.
        let mut o = MAGIC.to_vec();
        o.extend(1u16.to_le_bytes());
        let mut b = Vec::new();
        ink::put_var(&mut b, 1);
        ink::put_var(&mut b, 1);
        record(&mut o, b'H', &b);
        b.clear();
        b.push(0);
        ink::put_var(&mut b, 0);
        ink::put_var(&mut b, 1);
        record(&mut o, b'L', &b);
        b.clear();
        b.push(0);
        ink::put_var(&mut b, 0);
        let inked: Strokes = vec![
            Arc::new(stroke(10.0, 20.0)),
            Arc::new(
                Stroke::new(Tool::Highlight, 36.0, vec![(100.0, 100.0), (300.0, 100.0)]).unwrap(),
            ),
        ];
        ink::encode(&mut b, &inked, ink::GRID_OLD, false);
        record(&mut o, b'I', &b);
        record(&mut o, b'E', &[]);
        let (w, whole) = Worksheet::from_bytes(&o, 1);
        assert!(whole);
        assert_eq!(w.pages()[0].ink.len(), 2);
        assert_eq!(w.pages()[0].ink[0].points(), stroke(10.0, 20.0).points());
        assert_eq!(w.pages()[0].ink[1].span(), None);
    }

    #[test]
    fn the_first_version_2_write_over_a_version_1_file_keeps_it_beside_it() {
        // A hand-built version 1 file, as an older build wrote it.
        let dir = tempfile::tempdir().unwrap();
        let path = Worksheet::file_path(dir.path(), "a.pdf");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut o = MAGIC.to_vec();
        o.extend(1u16.to_le_bytes());
        let mut b = Vec::new();
        ink::put_var(&mut b, 1);
        ink::put_var(&mut b, 1);
        record(&mut o, b'H', &b);
        b.clear();
        b.push(0);
        ink::put_var(&mut b, 0);
        ink::put_var(&mut b, 1);
        record(&mut o, b'L', &b);
        b.clear();
        b.push(0);
        ink::put_var(&mut b, 0);
        let inked: Strokes = vec![
            Arc::new(stroke(10.0, 20.0)),
            Arc::new(
                Stroke::new(Tool::Highlight, 36.0, vec![(100.0, 100.0), (300.0, 100.0)]).unwrap(),
            ),
        ];
        ink::encode(&mut b, &inked, ink::GRID_OLD, false);
        record(&mut o, b'I', &b);
        record(&mut o, b'E', &[]);
        fs::write(&path, &o).unwrap();
        let backup = path.with_extension("ink.v1");

        let (mut w, how) = Worksheet::load(&path, 1).unwrap();
        assert_eq!(how, Loaded::Whole);
        let old = w.pages()[0].ink.clone();
        assert_eq!(old.len(), 2);
        w.add_stroke(0, stroke(500.0, 500.0));
        w.save(&path).unwrap();
        // The copy is byte for byte the version 1 file, and synced.
        assert_eq!(fs::read(&backup).unwrap(), o, "the version 1 copy");
        // Loading the version 2 file gives every old stroke exactly
        // as version 1 did: kind, width, points, order.
        let (back, how) = Worksheet::load(&path, 1).unwrap();
        assert_eq!(how, Loaded::Whole);
        let now = &back.pages()[0].ink;
        assert_eq!(now.len(), 3);
        for (a, b) in old.iter().zip(now.iter()) {
            assert_eq!(
                (a.kind(), a.width(), a.points()),
                (b.kind(), b.width(), b.points())
            );
        }
        // A second save does not touch the copy.
        let (mut w, _) = Worksheet::load(&path, 1).unwrap();
        w.add_stroke(0, stroke(600.0, 600.0));
        w.save(&path).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), o, "still the first copy");
        // It is not taken for a worksheet or a damaged file, and the
        // stale-temp clean-up leaves it alone.
        crate::state::cleanup_stale_tmp(&dir.path().join("state"));
        assert_eq!(fs::read(&backup).unwrap(), o);
        assert!(Worksheet::exists(dir.path(), "a.pdf"));
    }

    #[test]
    fn answer_pages_take_the_shape_of_an_upright_question() {
        assert_eq!(answer_height((595.0, 842.0)), 1755.0);
        assert_eq!(answer_height((842.0, 595.0)), ANSWER_HEIGHT);
        assert_eq!(answer_height((0.0, 0.0)), ANSWER_HEIGHT);
    }
}
