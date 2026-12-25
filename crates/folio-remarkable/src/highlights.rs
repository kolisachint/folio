//! Pen highlights (milestone 2): a pen stroke over text marks the
//! words it covers. Highlights are stored as text positions plus the
//! quoted text, so they survive re-layout at another font size and
//! can be found again by their quote if the text moves.
//!
//! Positions are `folio_layout::Pos` `(block, char)` counts. Word and
//! syllable boundaries are respected: a range never starts or ends
//! inside a Devanagari cluster (a consonant with its matras, virama
//! conjuncts and joiners stay together).

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use folio_doc::{runs_text, Block, Chapter};
use folio_layout::{Fonts, PageTextLine, Pos};
use serde::{Deserialize, Serialize};

use crate::kit::Rect;
use crate::proto::{PHASE_CANCEL, PHASE_DOWN, PHASE_MOVE, PHASE_UP};
use crate::state::{read_or_set_aside, set_aside};

/// Gray of the highlight band: drawn darken-only, so black text stays
/// black on top of it.
pub const HIGHLIGHT_GRAY: u8 = 204;
/// A stroke whose total movement is under this many pixels does
/// nothing (a resting or slipping worn pen tip). Below
/// [`MIN_FULL_STROKE_PX`] a stroke is kept only when it joins an
/// existing highlight.
pub const MIN_STROKE_PX: f32 = 12.0;
/// A stroke at least this long (px of travel) and at least
/// [`MIN_FULL_STROKE_MS`] long counts on its own; shorter ones are
/// kept only when they join an existing highlight, because a worn
/// tip breaks one stroke into pieces below this size.
pub const MIN_FULL_STROKE_PX: f32 = 60.0;
pub const MIN_FULL_STROKE_MS: u64 = 120;
/// Two strokes on one line this close in time may join across a gap
/// of at most two words.
pub const MERGE_WINDOW_MS: u64 = 700;

// ------------------------------------------------------------ records

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Highlight {
    pub spine: u32,
    pub start: PosSerde,
    pub end: PosSerde,
    pub quote: String,
    /// Wall-clock time the mark was made or last added to. Files from
    /// before v2 hold the tablet's time since boot: small, so oldest.
    #[serde(default)]
    pub created_ms: u64,
    /// Pen clock of the last stroke, for joining strokes. In memory
    /// only: it restarts with the tablet. 0 = not touched since loading.
    #[serde(skip)]
    pub touched_ms: u64,
    /// Range resolved against the chapter text currently loaded;
    /// not stored. `None` when the quote is not in that chapter.
    #[serde(skip)]
    pub resolved: Option<(Pos, Pos)>,
}

/// `(block, char)` as a stored position.
pub type PosSerde = (u32, u32);

impl Highlight {
    pub fn new(spine: u32, range: (Pos, Pos), quote: String, time_ms: u64) -> Self {
        Highlight {
            spine,
            start: range.0,
            end: range.1,
            quote,
            created_ms: time_ms,
            touched_ms: time_ms,
            resolved: Some(range),
        }
    }
    pub fn range(&self) -> (Pos, Pos) {
        (self.start, self.end)
    }
    /// Whether the pen touched this mark within [`MERGE_WINDOW_MS`]
    /// before `time_ms` (pen clock).
    pub fn recently_touched(&self, time_ms: u64) -> bool {
        self.touched_ms > 0
            && time_ms >= self.touched_ms
            && time_ms - self.touched_ms < MERGE_WINDOW_MS
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct HlFile {
    v: u32,
    #[serde(default)]
    highlights: Vec<Highlight>,
}

/// All highlights of one book, in memory. Persisted per book under
/// `state/highlights/<safe file name>.json`.
#[derive(Debug, Clone, Default)]
pub struct HighlightStore {
    pub highlights: Vec<Highlight>,
}

/// File-safe name for a book's relative path: separators and odd
/// characters become `_`; changed or over-long names end in a hash.
pub fn safe_file_name(rel: &str) -> String {
    let mut s: String = rel
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        s = "book".to_string();
    }
    // A changed name also gets the hash: two titles that differ only in
    // replaced characters must not share one file.
    if s != rel || s.len() > 100 {
        let mut h: u32 = 0x811c_9dc5;
        for b in rel.bytes() {
            h ^= u32::from(b);
            h = h.wrapping_mul(0x0100_0193);
        }
        let mut end = s.len().min(80);
        while !s.is_char_boundary(end) {
            end -= 1; // Devanagari letters take 3 bytes
        }
        s = format!("{}-{h:08x}", &s[..end]);
    }
    s
}

impl HighlightStore {
    pub fn file_path(root: &Path, rel: &str) -> PathBuf {
        root.join("state")
            .join("highlights")
            .join(format!("{}.json", safe_file_name(rel)))
    }

    /// Loads the book's highlights. A missing file means none; a file
    /// that cannot be read, does not parse or has the wrong version is
    /// renamed aside to `<name>.json.corrupt` and none are returned.
    pub fn load(root: &Path, rel: &str) -> Self {
        let path = Self::file_path(root, rel);
        let Some(bytes) = read_or_set_aside(&path) else {
            return Self::default();
        };
        match serde_json::from_slice::<HlFile>(&bytes) {
            Ok(f) if f.v == 1 => HighlightStore {
                highlights: f.highlights,
            },
            _ => {
                set_aside(&path);
                Self::default()
            }
        }
    }

    /// Number of stored highlights, without setting a corrupt file
    /// aside (the library scan only counts). 0 when there are none.
    pub fn count_for(root: &Path, rel: &str) -> usize {
        let path = Self::file_path(root, rel);
        match fs::read(&path) {
            Ok(b) => serde_json::from_slice::<HlFile>(&b)
                .map(|f| f.highlights.len())
                .unwrap_or(0),
            Err(_) => 0,
        }
    }

    /// Atomic write (temp file, fsync, rename), as `state.rs` does.
    pub fn save(&self, root: &Path, rel: &str) -> io::Result<()> {
        let path = Self::file_path(root, rel);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let file = HlFile {
            v: 1,
            highlights: self.highlights.clone(),
        };
        let data = serde_json::to_vec_pretty(&file)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension(format!("json.tmp{}", std::process::id()));
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(&data)?;
            f.sync_all()?;
        }
        fs::rename(&tmp, &path)
    }

    pub fn is_empty(&self) -> bool {
        self.highlights.is_empty()
    }

    pub fn push(&mut self, h: Highlight) {
        self.highlights.push(h);
    }

    pub fn remove(&mut self, idx: usize) -> Option<Highlight> {
        if idx < self.highlights.len() {
            Some(self.highlights.remove(idx))
        } else {
            None
        }
    }

    /// Adds a highlight (spine, range, time in shell ms), merging it
    /// with any it overlaps or touches, and with same-line neighbours
    /// up to two words apart struck within [`MERGE_WINDOW_MS`] of the
    /// last touch. `same_line(idx, h)` says whether the existing highlight
    /// at `idx` shares a laid-out line with the new range.
    /// Returns the merged highlight's index.
    pub fn add(
        &mut self,
        spine: u32,
        start: Pos,
        end: Pos,
        time_ms: u64,
        chapter: &ChapterText,
        same_line: &dyn Fn(usize, &Highlight) -> bool,
    ) -> usize {
        let range = (start, end);
        let mut cur = Highlight::new(
            spine,
            range,
            chapter.extract(range.0, range.1).unwrap_or_default(),
            time_ms,
        );
        loop {
            let hit = (0..self.highlights.len()).find(|&i| {
                let h = &self.highlights[i];
                if h.spine != spine {
                    return false;
                }
                let (hs, he) = h.range();
                if cur.start <= he && hs <= cur.end {
                    return true; // overlapping or touching
                }
                if !same_line(i, h) {
                    return false;
                }
                if !h.recently_touched(time_ms) {
                    return false;
                }
                let gap_words = if he <= cur.start {
                    chapter.word_count_between(he, cur.start)
                } else if cur.end <= hs {
                    chapter.word_count_between(cur.end, hs)
                } else {
                    0
                };
                gap_words <= 2
            });
            let Some(i) = hit else { break };
            let old = self.highlights.remove(i);
            cur.start = cur.start.min(old.start);
            cur.end = cur.end.max(old.end);
            cur.created_ms = cur.created_ms.min(old.created_ms);
            cur.touched_ms = time_ms;
            cur.resolved = Some((cur.start, cur.end));
        }
        if let Some(q) = chapter.extract(cur.start, cur.end) {
            cur.quote = q;
        }
        cur.resolved = Some((cur.start, cur.end));
        self.highlights.push(cur);
        self.highlights.len() - 1
    }

    /// Resolves this spine's highlights against its chapter text:
    /// the quote must match at the stored range, else the chapter is
    /// searched for the quote (nearest occurrence wins, and the
    /// stored range moves there). A record whose quote is not in the
    /// chapter is kept but left unresolved (never drawn).
    pub fn resolve_spine(&mut self, spine: u32, chapter: &Chapter) {
        let ct = ChapterText::build(chapter);
        self.resolve_spine_text(spine, &ct);
    }

    pub fn resolve_spine_text(&mut self, spine: u32, ct: &ChapterText) {
        for h in &mut self.highlights {
            if h.spine != spine {
                continue;
            }
            if !h.quote.is_empty()
                && ct.extract(h.start, h.end).as_deref() == Some(h.quote.as_str())
            {
                h.resolved = Some((h.start, h.end));
            } else if let Some(found) = ct.search(&h.quote, h.start) {
                h.start = found.0;
                h.end = found.1;
                h.resolved = Some(found);
            } else {
                h.resolved = None;
            }
        }
    }
}

// ------------------------------------------------------- chapter text

/// A chapter's counted text as one char sequence with a map back to
/// `(block, char)` positions. Blocks are joined by a `\n` separator
/// that counts as the end of its block, never part of a word.
pub struct ChapterText {
    text: String,
    chars: Vec<char>,
    /// Global char index -> position. Sorted, so positions binary-search.
    map: Vec<Pos>,
    byte_of_char: Vec<usize>,
}

pub(crate) fn block_text(block: &Block) -> String {
    match block {
        Block::Heading { text, .. } => runs_text(text),
        Block::Paragraph(r) => runs_text(r),
        Block::List { items, .. } => items.iter().flatten().map(block_text).collect(),
        Block::Quote(b) => b.iter().map(block_text).collect(),
        Block::Code(s) => s.clone(),
        Block::Table { rows } => rows
            .iter()
            .flatten()
            .flat_map(|cell| cell.iter().map(|r| r.text.clone()))
            .collect(),
        // Images and rules count one char (see `Block::text_len`); the
        // alt text is uncounted in layout, so it cannot be quoted.
        Block::Image { .. } | Block::Rule => " ".to_string(),
    }
}

impl ChapterText {
    pub fn build(chapter: &Chapter) -> Self {
        let mut chars = Vec::new();
        let mut map = Vec::new();
        for (b, block) in chapter.blocks.iter().enumerate() {
            let t = block_text(block);
            for (i, c) in t.chars().enumerate() {
                chars.push(c);
                map.push((b as u32, i as u32));
            }
            let len = t.chars().count() as u32;
            chars.push('\n');
            map.push((b as u32, len));
        }
        let text: String = chars.iter().collect();
        let mut byte_of_char = Vec::with_capacity(chars.len() + 1);
        let mut at = 0usize;
        for c in &chars {
            byte_of_char.push(at);
            at += c.len_utf8();
        }
        byte_of_char.push(at);
        ChapterText {
            text,
            chars,
            map,
            byte_of_char,
        }
    }

    /// The chapter's counted text as one string (blocks joined by `\n`).
    pub fn as_str(&self) -> &str {
        &self.text
    }

    fn global_of(&self, pos: Pos) -> Option<usize> {
        self.map.binary_search(&pos).ok()
    }

    fn pos_of(&self, global: usize) -> Pos {
        if global < self.map.len() {
            self.map[global]
        } else {
            self.map.last().copied().unwrap_or((0, 0))
        }
    }

    /// Text between two positions (exclusive end), if both are in range.
    pub fn extract(&self, start: Pos, end: Pos) -> Option<String> {
        let gs = self.global_of(start)?;
        let ge = self.global_of(end)?;
        if ge < gs {
            return None;
        }
        Some(self.chars[gs..ge.min(self.chars.len())].iter().collect())
    }

    /// Words (whitespace-separated tokens) between two positions.
    pub fn word_count_between(&self, a: Pos, b: Pos) -> usize {
        match self.extract(a, b) {
            Some(t) => t.split_whitespace().count(),
            None => usize::MAX,
        }
    }

    /// First range whose text equals `quote`, choosing the occurrence
    /// nearest `near` when the quote occurs more than once.
    pub fn search(&self, quote: &str, near: Pos) -> Option<(Pos, Pos)> {
        if quote.is_empty() {
            return None;
        }
        let near_g = self.global_of(near).unwrap_or(0);
        let qchars = quote.chars().count();
        let mut best: Option<(usize, usize)> = None; // (dist, char start)
        for (byte, _) in self.text.match_indices(quote) {
            let start = match self.byte_of_char.binary_search(&byte) {
                Ok(i) => i,
                Err(_) => continue,
            };
            let dist = start.abs_diff(near_g);
            if best.is_none_or(|(d, _)| dist < d) {
                best = Some((dist, start));
            }
        }
        best.map(|(_, s)| (self.pos_of(s), self.pos_of(s + qchars)))
    }

    /// Expands a range to whole words and cluster boundaries,
    /// trimming whitespace. `None` when nothing but whitespace remains.
    pub fn expand_words(&self, start: Pos, end: Pos) -> Option<(Pos, Pos)> {
        let (mut lo, mut hi) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let mut gs = self.global_of(lo)?;
        let mut ge = self.global_of(hi).unwrap_or(self.map.len());
        if ge < gs {
            std::mem::swap(&mut gs, &mut ge);
        }
        while gs > 0 && !self.chars[gs - 1].is_whitespace() {
            gs -= 1;
        }
        while ge < self.chars.len() && !self.chars[ge].is_whitespace() {
            ge += 1;
        }
        while gs < ge && self.chars[gs].is_whitespace() {
            gs += 1;
        }
        while ge > gs && self.chars[ge - 1].is_whitespace() {
            ge -= 1;
        }
        if gs >= ge {
            return None;
        }
        gs = snap_start(&self.chars, gs);
        ge = snap_end(&self.chars, ge);
        lo = self.pos_of(gs);
        hi = self.pos_of(ge);
        // A range ending on a block separator maps to that block's end.
        if ge == self.map.len() {
            hi = self.map.last().copied().unwrap_or((0, 0));
        }
        if lo < hi {
            Some((lo, hi))
        } else {
            None
        }
    }
}

// ------------------------------------------------------------- clusters

fn is_combining(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F          // combining diacriticals
        | 0x0900..=0x0903        // Devanagari signs (candrabindu, anusvara...)
        | 0x093A | 0x093C        // nukta etc.
        | 0x093E..=0x094F        // vowel signs, virama (094D)
        | 0x0955 | 0x0962..=0x0963
        | 0x1AB0..=0x1AFF | 0x1CD0..=0x1CFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
        || matches!(c, '\u{200c}' | '\u{200d}')
}

/// Whether char index `i` in `chars` starts a grapheme/shaping cluster:
/// never just after a virama or joiner, never at a combining mark.
pub fn is_cluster_boundary(chars: &[char], i: usize) -> bool {
    if i == 0 || i >= chars.len() {
        return true;
    }
    let prev = chars[i - 1];
    if prev == '\u{094d}' || prev == '\u{200d}' {
        return false;
    }
    !is_combining(chars[i])
}

pub fn snap_start(chars: &[char], mut i: usize) -> usize {
    while i > 0 && !is_cluster_boundary(chars, i) {
        i -= 1;
    }
    i
}

pub fn snap_end(chars: &[char], mut i: usize) -> usize {
    while i < chars.len() && !is_cluster_boundary(chars, i) {
        i += 1;
    }
    i
}

// ------------------------------------------------------------ hit-test

/// Byte offset of char `ci` in `text`.
fn byte_of_char(text: &str, ci: usize) -> usize {
    text.char_indices()
        .nth(ci)
        .map(|(b, _)| b)
        .unwrap_or(text.len())
}

/// Maps a page pixel to a text position on `lines`. A point counts as
/// on a line when it is within 0.75 line heights of the line box and
/// within about a font size horizontally of the text; the nearest
/// such line wins. The char returned is a cluster boundary nearest
/// the point (cluster advances are stored at the cluster's first
/// byte, so shaping can never split a syllable here).
pub fn hit_test(fonts: &mut Fonts, lines: &[PageTextLine], x: i32, y: i32) -> Option<(Pos, usize)> {
    let (x, y) = (x as f32, y as f32);
    let mut best: Option<(f32, usize)> = None;
    for (li, line) in lines.iter().enumerate() {
        let dy = if y < line.y_top {
            line.y_top - y
        } else if y > line.y_top + line.height {
            y - (line.y_top + line.height)
        } else {
            0.0
        };
        if dy > 0.75 * line.height {
            continue;
        }
        let lo = line.spans.first().map(|s| s.x).unwrap_or(0.0);
        let hi = line.spans.last().map(|s| s.end_x).unwrap_or(lo);
        let dx = if x < lo {
            lo - x
        } else if x > hi {
            x - hi
        } else {
            0.0
        };
        let tol = line.spans.iter().map(|s| s.size).fold(0.0f32, f32::max) * 0.75;
        if dx > tol.max(12.0) {
            continue;
        }
        let score = dy * 2.0 + dx;
        if best.is_none_or(|(s, _)| score < s) {
            best = Some((score, li));
        }
    }
    let (_, li) = best?;
    let line = &lines[li];
    // Nearest span to x.
    let span = line.spans.iter().min_by(|a, b| {
        let da = if x < a.x {
            a.x - x
        } else if x > a.end_x {
            x - a.end_x
        } else {
            0.0
        };
        let db = if x < b.x {
            b.x - x
        } else if x > b.end_x {
            x - b.end_x
        } else {
            0.0
        };
        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
    })?;
    let chars: Vec<char> = span.text.chars().collect();
    let adv = fonts.byte_advances(span.face, span.size, &span.text);
    let offset = (x - span.x).clamp(0.0, span.end_x - span.x);
    let mut cum = 0.0f32;
    let mut best_ci = 0usize;
    let mut best_d = f32::MAX;
    for ci in 0..=chars.len() {
        if ci > 0 {
            let b = byte_of_char(&span.text, ci - 1);
            cum += adv.get(b).copied().unwrap_or(0.0);
        }
        if !is_cluster_boundary(&chars, ci) {
            continue;
        }
        let d = (cum - offset).abs();
        if d < best_d {
            best_d = d;
            best_ci = ci;
        }
    }
    Some(((line.block, span.char + best_ci as u32), li))
}

/// Pixel rectangles of `ranges` (index into `ranges`, rect) on these
/// lines, one merged rect per range per line.
pub fn highlight_rects(
    fonts: &mut Fonts,
    lines: &[PageTextLine],
    ranges: &[(Pos, Pos)],
) -> Vec<(usize, Rect)> {
    let mut out: Vec<(usize, usize, Rect)> = Vec::new(); // (range, line, rect)
    for (ri, &(rs, re)) in ranges.iter().enumerate() {
        if rs >= re {
            continue;
        }
        for (li, line) in lines.iter().enumerate() {
            if line.block < rs.0 || line.block > re.0 {
                continue;
            }
            let mut pair: Option<(f32, f32)> = None;
            for span in &line.spans {
                let s0 = (line.block, span.char);
                let s1 = (line.block, span.char + span.text.chars().count() as u32);
                let lo = s0.max(rs);
                let hi = s1.min(re);
                if lo >= hi || lo.0 != line.block {
                    continue;
                }
                let adv = fonts.byte_advances(span.face, span.size, &span.text);
                let mut prefix = vec![0.0f32; span.text.len() + 1];
                for (i, a) in adv.iter().enumerate() {
                    prefix[i + 1] = prefix[i] + a;
                }
                let blo = byte_of_char(&span.text, (lo.1 - span.char) as usize);
                let bhi = byte_of_char(&span.text, (hi.1 - span.char) as usize);
                let x0 = span.x + prefix[blo];
                let x1 = if bhi >= span.text.len() {
                    span.end_x
                } else {
                    span.x + prefix[bhi]
                };
                let (a, b) = pair.unwrap_or((x0, x1));
                pair = Some((a.min(x0), b.max(x1)));
            }
            if let Some((x0, x1)) = pair {
                let x = x0.floor() as i32;
                let y = line.y_top.floor() as i32;
                let r = x1.ceil() as i32;
                let bot = (line.y_top + line.height).ceil() as i32;
                out.push((ri, li, Rect::new(x, y, (r - x).max(0), (bot - y).max(0))));
            }
        }
    }
    out.into_iter().map(|(ri, _, r)| (ri, r)).collect()
}

// ---------------------------------------------------------------- pen

/// Collects one pen stroke: down, moves, up. Cancel discards it.
#[derive(Debug, Default)]
pub struct PenTracker {
    points: Vec<(i32, i32)>,
    active: bool,
}

const MAX_POINTS: usize = 8192;

impl PenTracker {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn reset(&mut self) {
        self.points.clear();
        self.active = false;
    }
    pub fn is_active(&self) -> bool {
        self.active
    }
    /// Feed a PEN message's phase/x/y. On up, returns the stroke's
    /// points (down..up inclusive).
    pub fn feed(&mut self, phase: i32, x: i32, y: i32) -> Option<Vec<(i32, i32)>> {
        match phase {
            PHASE_DOWN => {
                self.active = true;
                self.points.clear();
                self.points.push((x, y));
                None
            }
            PHASE_MOVE => {
                if self.active && self.points.len() < MAX_POINTS {
                    self.points.push((x, y));
                }
                None
            }
            PHASE_UP => {
                if !self.active {
                    return None;
                }
                self.active = false;
                if self.points.len() < MAX_POINTS {
                    self.points.push((x, y));
                }
                Some(std::mem::take(&mut self.points))
            }
            PHASE_CANCEL => {
                self.reset();
                None
            }
            _ => None,
        }
    }
}

/// Total path length of a stroke in pixels.
pub fn stroke_length(points: &[(i32, i32)]) -> f32 {
    points
        .windows(2)
        .map(|w| {
            let dx = (w[1].0 - w[0].0) as f32;
            let dy = (w[1].1 - w[0].1) as f32;
            (dx * dx + dy * dy).sqrt()
        })
        .sum()
}

/// The text a stroke selects: from its first to its last point that
/// falls on a text line, in reading order, expanded to whole words.
/// Short strokes and strokes off text select nothing.
pub fn stroke_range(
    fonts: &mut Fonts,
    lines: &[PageTextLine],
    chapter: &ChapterText,
    points: &[(i32, i32)],
) -> Option<(Pos, Pos)> {
    if stroke_length(points) < MIN_STROKE_PX {
        return None;
    }
    let mut points = flatten(lines, points);
    let mut lines = lines;
    let y = points[0].1;
    if points.iter().all(|p| p.1 == y) {
        // Of the lines it touches, the one it lies on. Where that line is
        // short, the stroke goes on past its end, not up to the line before.
        let off = |l: &PageTextLine| {
            let y = y as f32;
            (l.y_top - y).max(y - l.y_top - l.height).max(0.0)
        };
        let touched = points
            .iter()
            .filter_map(|p| hit_test(fonts, lines, p.0, p.1));
        let mut on: Vec<usize> = touched.map(|(_, li)| li).collect();
        on.dedup();
        let li = on
            .into_iter()
            .min_by(|a, b| off(&lines[*a]).total_cmp(&off(&lines[*b])))?;
        lines = &lines[li..=li];
        let spans = &lines[0].spans;
        let (lo, hi) = (spans.first()?.x as i32, spans.last()?.end_x as i32);
        for p in &mut points {
            p.0 = p.0.clamp(lo, hi.max(lo));
        }
    }
    let mut first: Option<Pos> = None;
    let mut last: Option<Pos> = None;
    for (x, y) in points {
        if let Some((pos, _)) = hit_test(fonts, lines, x, y) {
            if first.is_none() {
                first = Some(pos);
            }
            last = Some(pos);
        }
    }
    chapter.expand_words(first?, last?)
}

/// A nearly flat stroke means ONE line, even when it drifts over the edge
/// between two (SPEC.md, Marking): every point then takes the stroke's
/// average height. Without this a 3 px drift marked two lines (seen on the
/// tablet).
fn flatten(lines: &[PageTextLine], points: &[(i32, i32)]) -> Vec<(i32, i32)> {
    // The body of the text, not its big first letter or the title.
    let middle = |mut l: Vec<f32>| -> f32 {
        l.sort_by(f32::total_cmp);
        l.get(l.len() / 2).copied().unwrap_or(0.0)
    };
    let small = |l: &PageTextLine| {
        let sizes = l.spans.iter().map(|s| s.size);
        sizes.min_by(f32::total_cmp)
    };
    let size = middle(lines.iter().filter_map(small).collect());
    let height = middle(lines.iter().map(|l| l.height).collect());
    // Lines can stand close.
    let flat = (1.3 * size).min(0.9 * height);
    let lo = points.iter().map(|p| p.1).min().unwrap_or(0);
    let hi = points.iter().map(|p| p.1).max().unwrap_or(0);
    if points.is_empty() || (hi - lo) as f32 >= flat {
        return points.to_vec();
    }
    let sum: i64 = points.iter().map(|p| p.1 as i64).sum();
    let y = (sum as f64 / points.len() as f64).round() as i32;
    points.iter().map(|p| (p.0, y)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use folio_doc::{Chapter, Run};
    use folio_layout::{paginate_from, NoImages};
    use tempfile::tempdir;

    const EN: &str = "The quick brown fox jumps over the lazy dog while the library \
                      keeps its folders in order. Folio remembers the place and turns \
                      every page cleanly. Padding words here to fill the first line out \
                      far enough that the measure is reached and wrapping happens soon. \
                      More padding follows so the page has several lines of text to \
                      stroke across without any trouble at all today.";

    fn chapter_of(blocks: Vec<Block>) -> Chapter {
        Chapter {
            blocks,
            byte_offsets: vec![],
            anchors: vec![],
        }
    }

    fn para(s: &str) -> Block {
        Block::Paragraph(vec![Run::plain(s)])
    }

    fn setup(ch: &Chapter) -> (Fonts, Vec<PageTextLine>) {
        let mut fonts = Fonts::new();
        let settings = folio_layout::Settings {
            size_px: 17.0,
            margin_px: 80,
            top_px: 60,
            bottom_px: 86,
            width: 700,
            height: 900,
            family: folio_layout::Family::Book,
            roomy: false,
            justify: true,
        };
        let page = paginate_from(&mut fonts, &settings, ch, (0, 0), &mut NoImages);
        (fonts, page.text_lines())
    }

    /// Pixel x of char edge `ci` in the line's joined spans.
    fn x_for_char(fonts: &mut Fonts, line: &PageTextLine, ci: u32) -> f32 {
        for span in &line.spans {
            let n = span.text.chars().count() as u32;
            if ci >= span.char && ci <= span.char + n {
                let adv = fonts.byte_advances(span.face, span.size, &span.text);
                let b = byte_of_char(&span.text, (ci - span.char) as usize);
                return span.x + adv[..b].iter().sum::<f32>();
            }
        }
        line.spans.last().map(|s| s.end_x).unwrap_or(0.0)
    }

    fn centre_y(line: &PageTextLine) -> i32 {
        (line.y_top + line.height / 2.0) as i32
    }

    #[test]
    fn long_hindi_names_are_cut_between_letters_and_stay_distinct() {
        // Crashed on the tablet: byte 80 fell inside a letter.
        for n in 1..60 {
            let rel = format!(
                "Hindi/Picture Books/{}{}.epub",
                "x".repeat(n % 3),
                "की".repeat(n)
            );
            let name = safe_file_name(&rel);
            assert!(name.len() <= 100 && !name.contains('/'), "{name}");
        }
        assert_ne!(safe_file_name("a b.epub"), safe_file_name("a?b.epub"));
        assert_eq!(safe_file_name("sample.md"), "sample.md");
    }

    fn line_text(l: &PageTextLine) -> String {
        let words: Vec<&str> = l.spans.iter().map(|s| s.text.as_str()).collect();
        words.join(" ")
    }

    #[test]
    fn hit_test_english_finds_the_word_at_the_pixel() {
        let ch = chapter_of(vec![para(EN)]);
        let (mut fonts, lines) = setup(&ch);
        let line = &lines[0];
        // "quick" is chars 4..9 of the block (after "The ").
        let x = ((x_for_char(&mut fonts, line, 4) + x_for_char(&mut fonts, line, 9)) / 2.0) as i32;
        let (pos, li) = hit_test(&mut fonts, &lines, x, centre_y(line)).unwrap();
        assert_eq!(li, 0);
        assert!((4..9).contains(&pos.1), "pos {pos:?} inside quick");
        let ct = ChapterText::build(&ch);
        assert_eq!(ct.expand_words(pos, pos).unwrap().0, (0, 4));
        assert_eq!(ct.extract((0, 4), (0, 9)).unwrap(), "quick");
    }

    #[test]
    fn hit_test_hindi_never_splits_a_syllable() {
        let text = "मेरी किताब बहुत अच्छी है और यह पृष्ठ साफ है। \
                    कुछ और वाक्य यहाँ लिखे हैं ताकि पंक्ति पूरी हो जाए।";
        let ch = chapter_of(vec![para(text)]);
        let (mut fonts, lines) = setup(&ch);
        let line = &lines[0];
        let chars: Vec<char> = text.chars().collect();
        // Sweep the whole line: every hit lands on a cluster boundary.
        let x0 = line.spans[0].x as i32;
        let x1 = line.spans.last().unwrap().end_x as i32;
        let mut x = x0;
        while x < x1 {
            let (pos, _) = hit_test(&mut fonts, &lines, x, centre_y(line)).unwrap();
            assert!(
                is_cluster_boundary(&chars, pos.1 as usize),
                "x {x} -> char {} splits a cluster in {text:?}",
                pos.1
            );
            x += 3;
        }
        // Inside "किताब" (chars 5..10) expands to the whole word.
        let mid =
            ((x_for_char(&mut fonts, line, 6) + x_for_char(&mut fonts, line, 9)) / 2.0) as i32;
        let (pos, _) = hit_test(&mut fonts, &lines, mid, centre_y(line)).unwrap();
        let (s, e) = {
            let ct = ChapterText::build(&ch);
            ct.expand_words(pos, pos).unwrap()
        };
        let ct = ChapterText::build(&ch);
        assert_eq!(ct.extract(s, e).unwrap(), "किताब");
    }

    #[test]
    fn stroke_expands_to_whole_words_and_handles_backwards() {
        let ch = chapter_of(vec![para(EN)]);
        let (mut fonts, lines) = setup(&ch);
        let ct = ChapterText::build(&ch);
        let line = &lines[0];
        // Middle of "quick" (4..9) to middle of "brown" (10..15).
        let xq = ((x_for_char(&mut fonts, line, 5) + x_for_char(&mut fonts, line, 8)) / 2.0) as i32;
        let xb =
            ((x_for_char(&mut fonts, line, 11) + x_for_char(&mut fonts, line, 14)) / 2.0) as i32;
        let y = centre_y(line);
        let pts = vec![(xq, y), ((xq + xb) / 2, y), (xb, y)];
        let (s, e) = stroke_range(&mut fonts, &lines, &ct, &pts).unwrap();
        assert_eq!(ct.extract(s, e).unwrap(), "quick brown");
        // Backwards stroke over the same words.
        let pts = vec![(xb, y), ((xq + xb) / 2, y), (xq, y)];
        let (s2, e2) = stroke_range(&mut fonts, &lines, &ct, &pts).unwrap();
        assert_eq!((s, e), (s2, e2));
    }

    #[test]
    fn a_flat_stroke_past_the_end_of_a_short_line_stays_on_it() {
        let end = |l: &PageTextLine| l.spans.last().unwrap().end_x as i32;
        let (ch, mut fonts, lines) = (0..20)
            .map(|n| {
                let ch = chapter_of(vec![para(&format!("{EN}{}", " word".repeat(n)))]);
                let (fonts, lines) = setup(&ch);
                (ch, fonts, lines)
            })
            .find(|(_, _, l)| end(l.last().unwrap()) + 200 < end(&l[0]))
            .expect("a short last line");
        let text = ChapterText::build(&ch);
        let line = lines.last().unwrap();
        let (x0, x1) = (line.spans[0].x as i32, end(line));
        let whole = line_text(line);
        for part in [0.1, 0.5, 0.9] {
            let y = (line.y_top + line.height * part) as i32;
            let there: Vec<_> = (0..60)
                .map(|i| (x0 + 5 + i * (x1 + 200 - x0) / 60, y))
                .collect();
            let back: Vec<_> = there.iter().rev().copied().collect();
            for points in [there, back] {
                let (s, e) = stroke_range(&mut fonts, &lines, &text, &points).unwrap();
                assert_eq!(text.extract(s, e).unwrap(), whole, "at {part}");
            }
        }
    }

    #[test]
    fn a_stroke_over_two_lines_marks_both_beside_a_big_first_letter() {
        let ch = chapter_of(vec![para(EN)]);
        let (mut fonts, mut lines) = setup(&ch);
        lines[0].spans[0].size *= 4.0;
        let text = ChapterText::build(&ch);
        let mid = |l: &PageTextLine| (l.y_top + l.height / 2.0) as i32;
        let (a, b) = (mid(&lines[1]), mid(&lines[2]));
        let points = [(300, a), (600, a), (600, b), (150, b), (250, b)];
        let (from, to) = stroke_range(&mut fonts, &lines, &text, &points).unwrap();
        assert!(from.1 < lines[2].spans[0].char && to.1 > lines[2].spans[0].char);
    }

    #[test]
    fn a_flat_stroke_over_a_line_edge_marks_one_line() {
        let ch = chapter_of(vec![para(EN)]);
        let (mut fonts, lines) = setup(&ch);
        let text = ChapterText::build(&ch);
        let (a, b) = (&lines[0], &lines[1]);
        let edge = b.y_top as i32;
        let x0 = a.spans[0].x as i32 + 40;
        for drift in [3, -3, 12] {
            let points: Vec<_> = (0..=20)
                .map(|i| (x0 + i * 15, edge - drift / 2 + drift * i / 20))
                .collect();
            let (from, to) = stroke_range(&mut fonts, &lines, &text, &points).unwrap();
            let on = |l: &PageTextLine, p: Pos| {
                let start = l.spans[0].char;
                let end = l
                    .spans
                    .last()
                    .map(|s| s.char + s.text.chars().count() as u32)
                    .unwrap();
                (start..=end).contains(&p.1)
            };
            assert!(
                (on(a, from) && on(a, to)) || (on(b, from) && on(b, to)),
                "drift {drift}: {from:?} to {to:?}"
            );
        }
    }

    #[test]
    fn multi_line_stroke_selects_everything_between() {
        let ch = chapter_of(vec![para(EN)]);
        let (mut fonts, lines) = setup(&ch);
        assert!(lines.len() >= 3);
        let ct = ChapterText::build(&ch);
        let a_span = lines[0].spans[0].clone();
        let (px, py) = (a_span.x as i32 + 20, centre_y(&lines[0]));
        let last = lines[2].spans.last().unwrap();
        let (qx, qy) = (last.end_x as i32 - 20, centre_y(&lines[2]));
        let pts = vec![(px, py), ((px + qx) / 2, (py + qy) / 2), (qx, qy)];
        let (s, e) = stroke_range(&mut fonts, &lines, &ct, &pts).unwrap();
        let q = ct.extract(s, e).unwrap();
        assert!(q.starts_with("The"), "{q}");
        assert!(q.contains("library"), "middle line included: {q}");
        assert_eq!(s, (0, 0));
        assert!(e.1 > lines[1].spans[0].char, "reaches line 3: {e:?}");
    }

    #[test]
    fn tiny_and_off_text_strokes_do_nothing() {
        let ch = chapter_of(vec![para(EN)]);
        let (mut fonts, lines) = setup(&ch);
        let ct = ChapterText::build(&ch);
        let line = &lines[0];
        let x = line.spans[0].x as i32 + 30;
        let y = centre_y(line);
        // 5 px total movement.
        assert_eq!(
            stroke_range(&mut fonts, &lines, &ct, &[(x, y), (x + 5, y)]),
            None
        );
        // A held-still pen (worn tip) likewise.
        assert_eq!(
            stroke_range(&mut fonts, &lines, &ct, &[(x, y), (x, y)]),
            None
        );
        // Above the text and out in the left margin.
        assert_eq!(
            stroke_range(&mut fonts, &lines, &ct, &[(4, 2), (60, 4), (120, 2)]),
            None
        );
        // Down in the footer band, far below the last line.
        assert_eq!(
            stroke_range(
                &mut fonts,
                &lines,
                &ct,
                &[(100, 895), (300, 890), (500, 895)]
            ),
            None
        );
        // Pure margin drag beside a line, beyond the tolerance.
        assert_eq!(
            stroke_range(&mut fonts, &lines, &ct, &[(2, y), (10, y + 8), (4, y + 16)]),
            None
        );
    }

    #[test]
    fn stroke_starting_off_text_and_ending_on_text_still_marks() {
        // Forgiving: the first on-text point anchors the selection.
        let ch = chapter_of(vec![para(EN)]);
        let (mut fonts, lines) = setup(&ch);
        let ct = ChapterText::build(&ch);
        let line = &lines[0];
        let xq = ((x_for_char(&mut fonts, line, 5) + x_for_char(&mut fonts, line, 8)) / 2.0) as i32;
        let xb =
            ((x_for_char(&mut fonts, line, 11) + x_for_char(&mut fonts, line, 14)) / 2.0) as i32;
        let y = centre_y(line);
        let pts = vec![(xq - 300, y - 200), (xq, y), (xb, y)];
        let (s, e) = stroke_range(&mut fonts, &lines, &ct, &pts).unwrap();
        assert_eq!(ct.extract(s, e).unwrap(), "quick brown");
    }

    fn store_with(ch: &Chapter) -> (HighlightStore, ChapterText) {
        (HighlightStore::default(), ChapterText::build(ch))
    }

    #[test]
    fn overlapping_and_touching_highlights_merge() {
        let ch = chapter_of(vec![para(EN)]);
        let (mut store, ct) = store_with(&ch);
        let never = |_, _: &Highlight| false;
        store.add(0, (0, 4), (0, 9), 1000, &ct, &never); // quick
        let i = store.add(0, (0, 8), (0, 15), 5000, &ct, &never); // overlaps into brown
        assert_eq!(store.highlights.len(), 1);
        assert_eq!(store.highlights[i].range(), ((0, 4), (0, 15)));
        assert_eq!(store.highlights[i].quote, "quick brown");
        // Touching at the boundary joins too.
        store.add(0, (0, 15), (0, 20), 9000, &ct, &never);
        assert_eq!(store.highlights.len(), 1);
        assert_eq!(store.highlights[0].range(), ((0, 4), (0, 20)));
    }

    #[test]
    fn quick_same_line_neighbours_one_word_apart_merge() {
        let ch = chapter_of(vec![para(EN)]);
        let (mut store, ct) = store_with(&ch);
        let never = |_, _: &Highlight| false;
        let same = |_: usize, _: &Highlight| true;
        store.add(0, (0, 4), (0, 9), 1000, &ct, &never); // quick
                                                         // "brown" struck 300 ms later joins though a space is between.
        store.add(0, (0, 10), (0, 15), 1300, &ct, &same);
        assert_eq!(store.highlights.len(), 1, "merged across the space");
        assert_eq!(store.highlights[0].range(), ((0, 4), (0, 15)));
        // 500 ms later joins too (worn-tip window is 700 ms).
        store.add(0, (0, 16), (0, 20), 1800, &ct, &same);
        assert_eq!(
            store.highlights.len(),
            1,
            "500 ms joins: {:?}",
            store.highlights
        );
        assert_eq!(store.highlights[0].range(), ((0, 4), (0, 20)));
        // 800 ms after the last touch does not join.
        store.add(0, (0, 26), (0, 30), 2600, &ct, &same); // "over"
        assert_eq!(store.highlights.len(), 2, "800 ms is too slow to join");
        // Two words apart joins when quick (broken worn-tip strokes).
        let (mut store2, ct2) = store_with(&ch);
        store2.add(0, (0, 4), (0, 9), 1000, &ct2, &never);
        store2.add(0, (0, 20), (0, 25), 1100, &ct2, &same); // "jumps", two words between
        assert_eq!(store2.highlights.len(), 1, "two words apart joins");
        assert_eq!(store2.highlights[0].range(), ((0, 4), (0, 25)));
        // Three words apart stays apart even when quick.
        let (mut store3, ct3) = store_with(&ch);
        store3.add(0, (0, 4), (0, 9), 1000, &ct3, &never);
        store3.add(0, (0, 26), (0, 30), 1100, &ct3, &same); // "over", three between
        assert_eq!(store3.highlights.len(), 2, "three words apart stays apart");
    }

    #[test]
    fn removal_deletes_one_record() {
        let ch = chapter_of(vec![para(EN)]);
        let (mut store, ct) = store_with(&ch);
        let never = |_, _: &Highlight| false;
        store.add(0, (0, 4), (0, 9), 1000, &ct, &never);
        store.add(0, (0, 20), (0, 25), 2000, &ct, &never);
        assert_eq!(store.highlights.len(), 2);
        let gone = store.remove(0).unwrap();
        assert_eq!(gone.quote, "quick");
        assert_eq!(store.highlights.len(), 1);
        assert!(store.remove(9).is_none());
    }

    #[test]
    fn persistence_round_trip_and_corrupt_set_aside() {
        let d = tempdir().unwrap();
        let ch = chapter_of(vec![para(EN)]);
        let (mut store, ct) = store_with(&ch);
        let never = |_, _: &Highlight| false;
        store.add(0, (0, 4), (0, 15), 1234, &ct, &never);
        store.save(d.path(), "Sub dir/My Book.epub").unwrap();
        let path = HighlightStore::file_path(d.path(), "Sub dir/My Book.epub");
        assert!(path.exists(), "{path:?}");
        let back = HighlightStore::load(d.path(), "Sub dir/My Book.epub");
        assert_eq!(back.highlights.len(), 1);
        assert_eq!(back.highlights[0].range(), store.highlights[0].range());
        assert_eq!(back.highlights[0].quote, store.highlights[0].quote);
        assert_eq!(back.highlights[0].created_ms, 1234);
        assert_eq!(
            HighlightStore::count_for(d.path(), "Sub dir/My Book.epub"),
            1
        );
        assert_eq!(HighlightStore::count_for(d.path(), "missing.epub"), 0);
        // Corrupt: set aside, empty store, counting stays 0.
        let dir = path.parent().unwrap().to_path_buf();
        fs::write(&path, b"{ nope").unwrap();
        assert_eq!(
            HighlightStore::load(d.path(), "Sub dir/My Book.epub")
                .highlights
                .len(),
            0
        );
        let name = safe_file_name("Sub dir/My Book.epub");
        assert!(dir.join(format!("{name}.json.corrupt")).exists());
        // Saving again after the set-aside works.
        store.save(d.path(), "Sub dir/My Book.epub").unwrap();
        assert_eq!(
            HighlightStore::load(d.path(), "Sub dir/My Book.epub")
                .highlights
                .len(),
            1
        );
    }

    #[test]
    fn moved_text_is_found_by_its_quote_and_gone_text_is_kept_undrawn() {
        let ch = chapter_of(vec![para(EN)]);
        let (mut store, ct) = store_with(&ch);
        let never = |_, _: &Highlight| false;
        store.add(0, (0, 4), (0, 15), 1000, &ct, &never);
        // The book is edited: words inserted before the highlight.
        let moved = chapter_of(vec![para(&format!("Inserted words come first. {EN}"))]);
        store.resolve_spine(0, &moved);
        let h = &store.highlights[0];
        assert_eq!(
            h.resolved,
            Some(((0, 31), (0, 42))),
            "shifted by the insert"
        );
        // And the quote still matches at the new place.
        let ct2 = ChapterText::build(&moved);
        assert_eq!(ct2.extract(h.start, h.end).unwrap(), "quick brown");
        // The quote disappears entirely: record kept, not resolved.
        let gone = chapter_of(vec![para(
            "Nothing of the old sentence remains here at all.",
        )]);
        store.resolve_spine(0, &gone);
        assert_eq!(store.highlights.len(), 1);
        assert_eq!(store.highlights[0].resolved, None);
        assert_eq!(store.highlights[0].quote, "quick brown");
    }

    #[test]
    fn safe_file_names_are_flat_and_stable() {
        assert_eq!(safe_file_name("alice.epub"), "alice.epub");
        assert!(safe_file_name("a/b c.epub").starts_with("a_b_c.epub-"));
        assert!(safe_file_name("").starts_with("book"));
        let long = format!("{}.epub", "x".repeat(200));
        let s = safe_file_name(&long);
        assert!(s.len() <= 110 && !s.contains('/'), "{s}");
        assert_eq!(s, safe_file_name(&long));
    }

    #[test]
    fn pen_tracker_collects_down_move_up_and_cancel_discards() {
        let mut t = PenTracker::new();
        assert_eq!(t.feed(PHASE_MOVE, 5, 5), None);
        t.feed(PHASE_DOWN, 10, 10);
        t.feed(PHASE_MOVE, 20, 12);
        let pts = t.feed(PHASE_UP, 30, 14).unwrap();
        assert_eq!(pts, vec![(10, 10), (20, 12), (30, 14)]);
        // Cancel throws the stroke away.
        t.feed(PHASE_DOWN, 0, 0);
        assert_eq!(t.feed(PHASE_CANCEL, 3, 3), None);
        assert_eq!(t.feed(PHASE_UP, 3, 3), None);
        // A fresh down restarts collection.
        t.feed(PHASE_DOWN, 1, 1);
        assert_eq!(t.feed(PHASE_UP, 9, 9).unwrap(), vec![(1, 1), (9, 9)]);
    }
}
