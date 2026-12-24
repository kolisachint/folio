//! Finding a PDF's margins and placing its pages on the glass
//! (SPEC, version 6, "Finding PDF margins").
//!
//! Works from a small rendering of a page: rows of ink become bands, a
//! small band alone at the top or bottom is a running title or a page
//! number when it stands at the same height on another page, and every
//! page gets one width and one scale so letters keep their size from
//! page to page. A single odd page (a wide table, a full-page picture)
//! is left out of that choice and gets its own smaller scale.
//!
//! At most [`SURVEY_PAGES`] pages are rendered, whatever the length of
//! the file. The result is a [`Survey`], which can be stored as text.
//!
//! Units: a page is [`PAGE_UNITS`] wide, y down, as in the prototype.
//! Boxes are `[x0, y0, x1, y1]`.

/// Width of every page in page units. Its height follows the page's shape.
pub const PAGE_UNITS: f32 = 1240.0;
/// Most pages looked at to find the margins of one file.
pub const SURVEY_PAGES: usize = 12;
/// Longer side of the small rendering, in pixels.
pub(crate) const SURVEY_SIDE: u32 = 480;
/// The zoom steps of the Text sheet.
pub const ZOOMS: [f32; 6] = [1.0, 1.25, 1.5, 2.0, 3.0, 4.0];

/// Rows of ink closer than this are one band.
const JOIN: f32 = 8.0;
/// A running title or page number is lower than this...
const SMALL_BAND: f32 = 60.0;
/// ...stands further than this from its neighbour...
const ALONE: f32 = 30.0;
/// ...lies in this share of the page at its top or bottom...
const EDGE_ZONE: f32 = 0.16;
/// ...and is within this of the same height on another page.
const SAME_HEIGHT: f32 = 14.0;
/// A band narrower than this is a page number: its digits may differ.
const NUMBER_WIDTH: f32 = 170.0;
/// A page this much wider (or taller) than the next one is an odd page.
const ODD: f32 = 1.1;
/// White kept around written ink that enlarges a box.
const INK_ROOM: f32 = 12.0;

/// The Margins row of the Text sheet, for PDFs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Margins {
    #[default]
    Thin,
    Normal,
    /// The page as printed, whole.
    Printed,
}

impl Margins {
    /// White kept around the found box, in screen pixels.
    pub const fn pad(self) -> f32 {
        match self {
            Margins::Thin => 14.0,
            Margins::Normal => 56.0,
            Margins::Printed => 0.0,
        }
    }
}

/// A small band at the top or bottom of a page that may be a running title.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Edge {
    b: [f32; 4],
    /// Ink per 1/32 of the page width: tells the same words from others.
    profile: [u8; 32],
}

/// What one small rendering says about a page, in page units.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct PageInk {
    /// Page size in points.
    size: (f32, f32),
    /// All ink except the two edge bands. `None`: there is none.
    body: Option<[f32; 4]>,
    top: Option<Edge>,
    bottom: Option<Edge>,
    /// The page is one picture.
    picture: bool,
    /// Drawn out to the left and right edges of the paper.
    bleeds: bool,
    /// So little text that the page may be out of a picture book.
    pub(crate) few_words: bool,
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// A connected patch of ink.
#[derive(Clone, Copy)]
struct Patch {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    area: usize,
    /// Pixels further from the paper's edge than a scan's dark edge reaches.
    deep: usize,
}

/// Reads the bands of a `w` x `h` gray rendering of a page of `size` points.
/// `scan`: the page is one picture, so paper is not quite white, there may be
/// specks, and the edges of the glass may show as dark strips.
pub(crate) fn read_page(px: &[u8], w: u32, h: u32, size: (f32, f32), scan: bool) -> PageInk {
    let blank = PageInk {
        size,
        picture: scan,
        ..PageInk::default()
    };
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || px.len() != w * h {
        return blank;
    }
    // Paper is the most common light gray.
    let mut hist = [0u32; 256];
    for &v in px {
        hist[v as usize] += 1;
    }
    let paper = (150..=255usize).max_by_key(|&v| hist[v]).unwrap_or(255);
    let limit = if scan {
        paper * 72 / 100
    } else {
        paper.saturating_sub(10)
    } as u8;
    // Beside at least two fifths of the height there is no paper to be seen.
    let side = |x: usize| (0..h).filter(|y| px[y * w + x] < limit).count() * 5 >= h * 2;
    let bleeds = w > 8 && side(2) && side(w - 3);

    // Connected patches (8 ways) by flood fill: each pixel is visited once.
    let mut label = vec![0u32; w * h];
    let mut patches: Vec<Patch> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let (zx, zy) = (w / 10, h / 10);
    for start in 0..px.len() {
        if label[start] != 0 || px[start] >= limit {
            continue;
        }
        let id = patches.len() as u32 + 1;
        let mut p = Patch {
            x0: w,
            y0: h,
            x1: 0,
            y1: 0,
            area: 0,
            deep: 0,
        };
        label[start] = id;
        stack.push(start);
        while let Some(at) = stack.pop() {
            let (x, y) = (at % w, at / w);
            p.x0 = p.x0.min(x);
            p.y0 = p.y0.min(y);
            p.x1 = p.x1.max(x + 1);
            p.y1 = p.y1.max(y + 1);
            p.area += 1;
            if x >= zx && x + zx < w && y >= zy && y + zy < h {
                p.deep += 1;
            }
            for ny in y.saturating_sub(1)..(y + 2).min(h) {
                for nx in x.saturating_sub(1)..(x + 2).min(w) {
                    let n = ny * w + nx;
                    if label[n] == 0 && px[n] < limit {
                        label[n] = id;
                        stack.push(n);
                    }
                }
            }
        }
        patches.push(p);
    }

    // Specks: tiny patches with nothing of size near them. The grid marks
    // which cells hold a patch of size.
    let tiny = |p: &Patch| {
        if scan {
            p.area <= 9 || (p.x1 - p.x0 <= 3 && p.y1 - p.y0 <= 3)
        } else {
            p.area <= 2
        }
    };
    const CELL: usize = 10;
    let (gw, gh) = (w / CELL + 1, h / CELL + 1);
    let mut near = vec![false; gw * gh];
    // A dark strip along the paper's edge, from the scanner's lid.
    let strip = |p: &Patch| {
        scan && (p.x0 <= 1 || p.y0 <= 1 || p.x1 + 1 >= w || p.y1 + 1 >= h) && p.deep * 10 <= p.area
    };
    let mut keep: Vec<bool> = patches.iter().map(|p| !strip(p)).collect();
    for (p, &k) in patches.iter().zip(&keep) {
        if !k || tiny(p) {
            continue;
        }
        for gy in (p.y0 / CELL).saturating_sub(1)..=((p.y1 / CELL) + 1).min(gh - 1) {
            for gx in (p.x0 / CELL).saturating_sub(1)..=((p.x1 / CELL) + 1).min(gw - 1) {
                near[gy * gw + gx] = true;
            }
        }
    }
    for (p, k) in patches.iter().zip(keep.iter_mut()) {
        if *k && tiny(p) {
            *k = near[(p.y0 / CELL) * gw + p.x0 / CELL];
        }
    }

    // Rows of ink, then bands.
    let unit = PAGE_UNITS / w as f32;
    let mut bands: Vec<(usize, usize, usize, usize)> = Vec::new(); // y0 y1 x0 x1
    for y in 0..h {
        let (mut a, mut z) = (w, 0);
        for (x, &l) in label[y * w..(y + 1) * w].iter().enumerate() {
            if l != 0 && keep[l as usize - 1] {
                a = a.min(x);
                z = x + 1;
            }
        }
        if z == 0 {
            continue;
        }
        match bands.last_mut() {
            Some(b) if (y - b.1) as f32 * unit < JOIN => {
                b.1 = y + 1;
                b.2 = b.2.min(a);
                b.3 = b.3.max(z);
            }
            _ => bands.push((y, y + 1, a, z)),
        }
    }
    let page_h = h as f32 * unit;
    let to_box = |b: &(usize, usize, usize, usize)| {
        [
            b.2 as f32 * unit,
            b.0 as f32 * unit,
            b.3 as f32 * unit,
            b.1 as f32 * unit,
        ]
    };
    let edge = |i: usize, gap: usize| -> Option<Edge> {
        let b = to_box(&bands[i]);
        let mid = (b[1] + b[3]) / 2.0;
        if b[3] - b[1] >= SMALL_BAND
            || gap as f32 * unit <= ALONE
            || (mid > page_h * EDGE_ZONE && mid < page_h * (1.0 - EDGE_ZONE))
        {
            return None;
        }
        let mut sums = [0u32; 32];
        for y in bands[i].0..bands[i].1 {
            for x in 0..w {
                let l = label[y * w + x];
                if l != 0 && keep[l as usize - 1] {
                    sums[x * 32 / w] += u32::from(255 - px[y * w + x]);
                }
            }
        }
        let most = sums.iter().copied().max().unwrap_or(1).max(1);
        Some(Edge {
            b,
            profile: sums.map(|v| (v * 255 / most) as u8),
        })
    };
    let n = bands.len();
    let (mut lo, mut hi) = (0, n);
    let mut out = PageInk { bleeds, ..blank };
    if n > 1 {
        out.top = edge(0, bands[1].0 - bands[0].1);
        out.bottom = edge(n - 1, bands[n - 1].0 - bands[n - 2].1);
        lo += usize::from(out.top.is_some());
        hi -= usize::from(out.bottom.is_some());
    }
    out.body = bands[lo..hi].iter().map(to_box).reduce(union);
    out
}

/// Whether two edge bands are the same running title, or page numbers in
/// the same row.
fn same_band(a: &Edge, b: &Edge) -> bool {
    if (a.b[1] - b.b[1]).abs() >= SAME_HEIGHT || (a.b[3] - b.b[3]).abs() >= SAME_HEIGHT {
        return false;
    }
    let width = |e: &Edge| e.b[2] - e.b[0];
    if width(a) < NUMBER_WIDTH && width(b) < NUMBER_WIDTH {
        return true;
    }
    // Cosine of the two ink profiles.
    let dot = |p: &Edge, q: &Edge| {
        p.profile
            .iter()
            .zip(&q.profile)
            .map(|(&x, &y)| f32::from(x) * f32::from(y))
            .sum::<f32>()
    };
    let len = (dot(a, a) * dot(b, b)).sqrt();
    len > 0.0 && dot(a, b) / len > 0.9
}

impl Class {
    /// `boxes` holds at least one page: its index, size and ink in points.
    fn new(size: (f32, f32), mut boxes: Vec<(usize, (f32, f32), [f32; 4])>) -> Class {
        let wide = |b: &[f32; 4]| b[2] - b[0];
        boxes.sort_by(|a, b| wide(&b.2).total_cmp(&wide(&a.2)));
        let widths: Vec<f32> = boxes.iter().map(|b| wide(&b.2)).collect();
        boxes.drain(..odd_ones(&widths));
        let width = wide(&boxes[0].2);
        let left = [0, 1].map(|side| {
            let mut x: Vec<f32> = boxes
                .iter()
                .filter(|b| b.0 % 2 == side && wide(&b.2) > width * 0.9)
                .map(|b| b.2[0])
                .collect();
            x.sort_by(f32::total_cmp);
            x.get(x.len() / 2).copied()
        });
        Class {
            size,
            width,
            left,
            all: boxes[1..].iter().fold(boxes[0].2, |a, b| union(a, b.2)),
        }
    }
}

/// The pages looked at in a file of `n`, in order: all of them, or pairs of
/// neighbours spread over the file (left and right pages differ in books).
pub(crate) fn sample(n: usize) -> Vec<usize> {
    if n <= SURVEY_PAGES {
        return (0..n).collect();
    }
    let pairs = SURVEY_PAGES / 2;
    (0..pairs)
        .flat_map(|i| {
            let at = i * (n - 2) / (pairs - 1);
            [at, at + 1]
        })
        .collect()
}

/// The margins of one file. Made once by [`crate::Pdf::survey`], then stored
/// with [`Survey::to_text`] so the next opening renders nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct Survey {
    pages: usize,
    bytes: u64,
    seen: Vec<(usize, PageInk)>,
    /// Heights (y0, y1) where running titles and page numbers stand.
    heads: Vec<(f32, f32)>,
    feet: Vec<(f32, f32)>,
    /// What pages of one size share. Nearly always there is one kind only;
    /// a sheet lying on its side does not set the scale of upright ones.
    kinds: Vec<Class>,
}

/// Pages of one size, in points.
#[derive(Debug, Clone, PartialEq)]
struct Class {
    size: (f32, f32),
    /// Widest ordinary page box.
    width: f32,
    /// Usual left edge of that width on even and odd pages.
    left: [Option<f32>; 2],
    /// The ordinary pages' boxes together, for a blank page.
    all: [f32; 4],
}

fn same_size(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() <= b.0 * 0.02 && (a.1 - b.1).abs() <= b.1 * 0.02
}

impl Survey {
    pub(crate) fn new(pages: usize, bytes: u64, seen: Vec<(usize, PageInk)>) -> Survey {
        let repeated = |of: fn(&PageInk) -> Option<Edge>| {
            let e: Vec<Edge> = seen.iter().filter_map(|(_, p)| of(p)).collect();
            let mut rows: Vec<(f32, f32)> = Vec::new();
            for (i, a) in e.iter().enumerate() {
                let again = e.iter().enumerate().any(|(j, b)| i != j && same_band(a, b));
                if again
                    && !rows
                        .iter()
                        .any(|r| (r.0 - a.b[1]).abs() < SAME_HEIGHT / 2.0)
                {
                    rows.push((a.b[1], a.b[3]));
                }
            }
            rows
        };
        let (heads, feet) = (repeated(|p| p.top), repeated(|p| p.bottom));
        let mut s = Survey {
            pages,
            bytes,
            seen,
            heads,
            feet,
            kinds: Vec::new(),
        };
        let mut rest: Vec<(usize, (f32, f32), [f32; 4])> = s
            .seen
            .iter()
            .filter_map(|(i, p)| {
                let k = p.size.0 / PAGE_UNITS;
                Some((*i, p.size, s.ink_box(p)?.map(|v| v * k)))
            })
            .collect();
        while let Some(size) = rest.first().map(|b| b.1) {
            let (same, others) = rest.into_iter().partition(|b| same_size(b.1, size));
            rest = others;
            s.kinds.push(Class::new(size, same));
        }
        s
    }

    /// Whether this survey was made from a file with these numbers.
    pub fn fits(&self, pages: usize, bytes: u64) -> bool {
        self.pages == pages && self.bytes == bytes
    }

    /// A picture book: every page is one picture or has next to no text, and
    /// most are drawn out to the page's edges. A scanned text has white
    /// margins and is not one.
    pub fn is_picture_book(&self) -> bool {
        let full = |p: &PageInk| {
            if !p.picture {
                return p.bleeds;
            }
            let h = p.size.1 * PAGE_UNITS / p.size.0;
            [p.body, p.top.map(|e| e.b), p.bottom.map(|e| e.b)]
                .into_iter()
                .flatten()
                .reduce(union)
                .is_some_and(|b| b[2] - b[0] > PAGE_UNITS * 0.93 && b[3] - b[1] > h * 0.93)
        };
        !self.seen.is_empty()
            && self.seen.iter().all(|s| s.1.picture || s.1.few_words)
            && self.seen.iter().filter(|s| full(&s.1)).count() * 3 > self.seen.len() * 2
    }

    /// The page's ink without its running title and page number.
    fn ink_box(&self, p: &PageInk) -> Option<[f32; 4]> {
        let known = |rows: &[(f32, f32)], e: &Edge| {
            rows.iter()
                .any(|r| (r.0 - e.b[1]).abs() < SAME_HEIGHT && (r.1 - e.b[3]).abs() < SAME_HEIGHT)
        };
        let top = p.top.filter(|e| !known(&self.heads, e)).map(|e| e.b);
        let bottom = p.bottom.filter(|e| !known(&self.feet, e)).map(|e| e.b);
        let kept = [p.body, top, bottom].into_iter().flatten().reduce(union);
        // A page with nothing but a title and a number keeps its title.
        kept.or(p.top.or(p.bottom).map(|e| e.b))
    }

    /// The box of a page in points: its own ink, given the shared width.
    fn page_box(&self, index: usize, p: &PageInk) -> [f32; 4] {
        let (pw, ph) = p.size;
        let k = pw / PAGE_UNITS;
        let kind = self.kind(p.size);
        let Some(b) = self.ink_box(p) else {
            return kind.map_or([0.0, 0.0, pw, ph], |k| k.all);
        };
        let mut b = b.map(|v| v * k);
        let Some(kind) = kind else {
            return b;
        };
        let spare = kind.width - (b[2] - b[0]);
        if spare > 0.0 {
            // Any left edge in this range still shows all the ink. The usual
            // one keeps the text from moving sideways between pages.
            let usual = kind.left[index % 2]
                .or(kind.left[1 - index % 2])
                .unwrap_or(b[0] - spare / 2.0);
            b[0] = usual.clamp(b[0] - spare, b[0]);
            b[2] = b[0] + kind.width;
        }
        b
    }

    fn kind(&self, size: (f32, f32)) -> Option<&Class> {
        self.kinds.iter().find(|k| same_size(size, k.size))
    }

    pub(crate) fn seen(&self, page: usize) -> Option<&PageInk> {
        self.seen.iter().find(|s| s.0 == page).map(|s| &s.1)
    }

    /// One line per fact, for a file beside the state.
    pub fn to_text(&self) -> String {
        let mut o = format!("folio-margins 2 {} {}\n", self.pages, self.bytes);
        for (i, p) in &self.seen {
            o.push_str(&format!("page {i} {} {}", p.size.0, p.size.1));
            if let Some(b) = p.body {
                o.push_str(&format!(" b {} {} {} {}", b[0], b[1], b[2], b[3]));
            }
            for (name, e) in [("t", p.top), ("f", p.bottom)] {
                if let Some(e) = e {
                    o.push_str(&format!(
                        " {name} {} {} {} {} ",
                        e.b[0], e.b[1], e.b[2], e.b[3]
                    ));
                    e.profile
                        .iter()
                        .for_each(|v| o.push_str(&format!("{v:02x}")));
                }
            }
            if p.picture {
                o.push_str(" p");
            }
            if p.bleeds {
                o.push_str(" e");
            }
            if p.few_words {
                o.push_str(" w");
            }
            o.push('\n');
        }
        o
    }

    /// Reads [`Survey::to_text`]. `None` when anything is off: the survey is
    /// then simply made again.
    pub fn from_text(text: &str) -> Option<Survey> {
        fn num(it: &mut std::str::SplitWhitespace) -> Option<f32> {
            let v: f32 = it.next()?.parse().ok()?;
            (v.is_finite() && v.abs() < 1.0e7).then_some(v)
        }
        fn rect(it: &mut std::str::SplitWhitespace) -> Option<[f32; 4]> {
            let b = [num(it)?, num(it)?, num(it)?, num(it)?];
            (b[2] > b[0] && b[3] > b[1]).then_some(b)
        }
        let mut lines = text.lines();
        let mut head = lines.next()?.split_whitespace();
        if (head.next()?, head.next()?) != ("folio-margins", "2") {
            return None;
        }
        let pages: usize = head.next()?.parse().ok()?;
        let bytes: u64 = head.next()?.parse().ok()?;
        let mut seen = Vec::new();
        for line in lines {
            let mut it = line.split_whitespace();
            if it.next()? != "page" || seen.len() >= SURVEY_PAGES {
                return None;
            }
            let at: usize = it.next()?.parse().ok()?;
            let mut p = PageInk {
                size: (num(&mut it)?, num(&mut it)?),
                ..PageInk::default()
            };
            if at >= pages || p.size.0 <= 0.0 || p.size.1 <= 0.0 {
                return None;
            }
            while let Some(kind) = it.next() {
                let flag = match kind {
                    "p" => Some(&mut p.picture),
                    "e" => Some(&mut p.bleeds),
                    "w" => Some(&mut p.few_words),
                    _ => None,
                };
                if let Some(flag) = flag {
                    *flag = true;
                    continue;
                }
                let b = rect(&mut it)?;
                if kind == "b" {
                    p.body = Some(b);
                    continue;
                }
                let hex = it.next().filter(|h| h.len() == 64 && h.is_ascii())?;
                let mut profile = [0u8; 32];
                for (i, v) in profile.iter_mut().enumerate() {
                    *v = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
                }
                let e = Some(Edge { b, profile });
                match kind {
                    "t" => p.top = e,
                    "f" => p.bottom = e,
                    _ => return None,
                }
            }
            seen.push((at, p));
        }
        (seen.len() == pages.min(SURVEY_PAGES)).then(|| Survey::new(pages, bytes, seen))
    }

    /// The frame of `page`. `ink` holds the written ink's box (page units) of
    /// every page that has some.
    pub(crate) fn frame(
        &self,
        page: usize,
        own: &PageInk,
        margins: Margins,
        view: (f32, f32),
        ink: &[(usize, [f32; 4])],
    ) -> Frame {
        let pad = margins.pad();
        let fit = |b: &[f32; 4]| {
            ((view.0 - 2.0 * pad) / (b[2] - b[0])).min((view.1 - 2.0 * pad) / (b[3] - b[1]))
        };
        // Written ink outside the box makes the box larger.
        let grown = |i: usize, size: (f32, f32), mut b: [f32; 4]| {
            let k = size.0 / PAGE_UNITS;
            for (_, r) in ink.iter().filter(|(p, _)| *p == i) {
                let r = [
                    r[0] - INK_ROOM,
                    r[1] - INK_ROOM,
                    r[2] + INK_ROOM,
                    r[3] + INK_ROOM,
                ];
                b = union(b, r.map(|v| v * k));
            }
            [
                b[0].max(0.0),
                b[1].max(0.0),
                b[2].min(size.0),
                b[3].min(size.1),
            ]
        };
        let kind = self.kind(own.size);
        let width = kind.map_or(0.0, |k| k.width);
        let mut scales: Vec<f32> = self
            .seen
            .iter()
            .filter(|(_, p)| same_size(p.size, own.size))
            .map(|(i, p)| (i, p, self.page_box(*i, p)))
            .filter(|(_, _, b)| b[2] - b[0] <= width * 1.001)
            .map(|(i, p, b)| fit(&grown(*i, p.size, b)))
            .collect();
        // Pages written on that were not looked at: the usual box will do.
        if let Some(k) = kind {
            scales.extend(
                ink.iter()
                    .filter(|(i, _)| self.seen(*i).is_none())
                    .map(|(i, _)| fit(&grown(*i, k.size, k.all))),
            );
        }
        scales.sort_by(f32::total_cmp);
        let tall: Vec<f32> = scales.iter().map(|k| 1.0 / k).collect();
        let shared = scales.get(odd_ones(&tall)).copied();
        let b = grown(page, own.size, self.page_box(page, own));
        let scale = shared.map_or(fit(&b), |k| k.min(fit(&b)));
        let k = PAGE_UNITS / own.size.0;
        Frame {
            shown: b.map(|v| v * k),
            page_h: own.size.1 * k,
            scale: scale / k,
            pad,
            trimmed: true,
        }
    }
}

/// How many of `sizes` (largest first) are odd ones out: a few much larger
/// than all the rest. With two pages or fewer nothing is odd.
fn odd_ones(sizes: &[f32]) -> usize {
    if sizes.len() < 3 {
        return 0;
    }
    let most = (sizes.len() / 6).max(1);
    (1..=most)
        .rev()
        .find(|&n| sizes[n - 1] > sizes[n] * ODD)
        .unwrap_or(0)
}

/// What is shown of a page at zoom 1, and at which scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// The box that is fitted, in page units.
    pub shown: [f32; 4],
    /// Height of the page in page units.
    pub page_h: f32,
    /// Screen pixels per page unit at zoom 1.
    pub scale: f32,
    /// White around the box, in screen pixels.
    pub pad: f32,
    /// The margins were taken off (false: the page as printed).
    pub trimmed: bool,
}

/// Where a page lies in a view: `screen = page * scale + (x, y)`, with the
/// view's own top left corner as origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub scale: f32,
    pub x: f32,
    pub y: f32,
    /// The point of the box in the middle of the view, kept in range. Hand it
    /// back to [`Frame::place`] for the next view.
    pub cx: f32,
    pub cy: f32,
}

impl Placement {
    /// The same place on whole pixels, as pages are drawn.
    pub fn snapped(mut self) -> Placement {
        self.x = self.x.round();
        self.y = self.y.round();
        self
    }

    /// Page units to view pixels.
    pub fn to_view(&self, (x, y): (f32, f32)) -> (f32, f32) {
        (x * self.scale + self.x, y * self.scale + self.y)
    }

    /// View pixels to page units.
    pub fn to_page(&self, (x, y): (f32, f32)) -> (f32, f32) {
        ((x - self.x) / self.scale, (y - self.y) / self.scale)
    }
}

impl Frame {
    /// A whole page of `page_h` units, as printed (and every answer page).
    pub fn whole(page_h: f32, vw: f32, vh: f32) -> Frame {
        Frame {
            shown: [0.0, 0.0, PAGE_UNITS, page_h],
            page_h,
            scale: (vw / PAGE_UNITS).min(vh / page_h),
            pad: 0.0,
            trimmed: false,
        }
    }

    /// Places the page in a `vw` x `vh` view at `zoom`. `(cx, cy)` is the
    /// point of the box, as shares of it, wanted in the middle. Where the box
    /// fits it is centred, and near the top when the margins are off;
    /// `writing` allows it to stand higher (there is no ribbon then).
    pub fn place(&self, zoom: f32, cx: f32, cy: f32, vw: f32, vh: f32, writing: bool) -> Placement {
        let k = self.scale * zoom;
        let (bw, bh) = (
            (self.shown[2] - self.shown[0]) * k,
            (self.shown[3] - self.shown[1]) * k,
        );
        let (cx, cy) = (finite(cx), finite(cy));
        let pad = self.pad;
        let axis = |c: f32, b: f32, v: f32, at: f32| {
            if b + 2.0 * pad <= v + 0.01 {
                (at, c)
            } else {
                let p = (v / 2.0 - c * b).min(pad).max(v - b - pad);
                (p, (v / 2.0 - p) / b)
            }
        };
        let top = if self.trimmed {
            let least: f32 = if writing { 20.0 } else { 66.0 };
            (vh - bh - pad).min(least.max(pad))
        } else {
            (vh - bh) / 2.0
        };
        let (x, cx) = axis(cx, bw, vw, (vw - bw) / 2.0);
        let (y, cy) = axis(cy, bh, vh, top);
        Placement {
            scale: k,
            x: x - self.shown[0] * k,
            y: y - self.shown[1] * k,
            cx,
            cy,
        }
    }

    /// The `(cx, cy)` that puts page point `(px, py)` under view point
    /// `(sx, sy)` at `zoom`, as after a pinch.
    #[allow(clippy::too_many_arguments)]
    pub fn aim(
        &self,
        zoom: f32,
        (px, py): (f32, f32),
        (sx, sy): (f32, f32),
        vw: f32,
        vh: f32,
    ) -> (f32, f32) {
        let k = self.scale * zoom;
        let bw = (self.shown[2] - self.shown[0]) * k;
        let bh = (self.shown[3] - self.shown[1]) * k;
        (
            finite((vw / 2.0 - (sx - px * k) - self.shown[0] * k) / bw),
            finite((vh / 2.0 - (sy - py * k) - self.shown[1] * k) / bh),
        )
    }
}

fn finite(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 340;
    const H: usize = 480;
    /// Page units per pixel of the test pages.
    const U: f32 = PAGE_UNITS / W as f32;
    const SIZE: (f32, f32) = (595.0, 840.0);

    struct Sheet(Vec<u8>);

    impl Sheet {
        fn new(paper: u8) -> Sheet {
            Sheet(vec![paper; W * H])
        }

        fn fill(mut self, x: usize, y: usize, w: usize, h: usize, v: u8) -> Sheet {
            for row in y..(y + h).min(H) {
                self.0[row * W + x..row * W + (x + w).min(W)].fill(v);
            }
            self
        }

        /// Lines of words, 3 px high and 7 px apart.
        fn text(mut self, x: usize, y: usize, w: usize, lines: usize) -> Sheet {
            for l in 0..lines {
                for k in 0..w / 12 {
                    self = self.fill(x + k * 12, y + l * 7, 10, 3, 60);
                }
            }
            self
        }

        fn read(&self, scan: bool) -> PageInk {
            read_page(&self.0, W as u32, H as u32, SIZE, scan)
        }
    }

    #[test]
    fn a_picture_book_bleeds_to_both_sides_and_says_little() {
        let page = |sheet: Sheet, few_words: bool| {
            let mut p = sheet.read(false);
            p.few_words = few_words;
            p
        };
        let sky = || Sheet::new(255).fill(0, 0, W, H * 3 / 4, 20);
        assert!(survey(vec![page(sky(), true); 5]).is_picture_book());
        // One page of text, or a book of text on a dark ground, is not one.
        let mut l = vec![page(sky(), true); 5];
        l[3].few_words = false;
        assert!(!survey(l.clone()).is_picture_book());
        let plain = page(Sheet::new(255).text(60, 80, W - 120, 40), true);
        assert!(!survey(vec![plain.clone(); 3]).is_picture_book());
        // A band across the top of a worksheet is no picture.
        let band = page(Sheet::new(255).fill(0, 0, W, H / 8, 20), true);
        assert!(!survey(vec![band; 3]).is_picture_book());
        // It is remembered.
        l[3] = plain;
        let s = survey(l);
        assert!(s.is_picture_book());
        assert_eq!(Survey::from_text(&s.to_text()), Some(s));
    }

    fn survey(pages: Vec<PageInk>) -> Survey {
        let n = pages.len();
        Survey::new(n, 1, pages.into_iter().enumerate().collect())
    }

    fn frame(s: &Survey, page: usize) -> Frame {
        s.frame(
            page,
            s.seen(page).unwrap(),
            Margins::Thin,
            (1404.0, 1872.0),
            &[],
        )
    }

    fn near(a: [f32; 4], px: [usize; 4]) {
        for (a, b) in a.iter().zip(px) {
            assert!((a / U - b as f32).abs() < 1.5, "{a:?} is not {b} px");
        }
    }

    /// A page with a running title at its top and a number at its foot.
    fn book_page(i: usize) -> Sheet {
        Sheet::new(255)
            .fill(if i.is_multiple_of(2) { 220 } else { 60 }, 25, 60, 4, 0)
            .text(50, 60, 240, 40)
            .fill(168, 450, 4 + i % 3, 5, 0)
    }

    #[test]
    fn running_titles_and_page_numbers_go_when_repeated() {
        let s = survey((0..4).map(|i| book_page(i).read(false)).collect());
        near(frame(&s, 0).shown, [50, 60, 288, 336]);
        // The very same bands on a single page stay: nothing repeats them.
        let one = survey(vec![book_page(0).read(false)]);
        near(frame(&one, 0).shown, [50, 25, 288, 455]);
    }

    #[test]
    fn first_lines_at_the_same_height_are_not_running_titles() {
        // Each page starts with a line of its own, well apart from the rest.
        let page = |w: usize| Sheet::new(255).fill(50, 60, w, 4, 0).text(50, 90, 240, 30);
        let s = survey(vec![page(80).read(false), page(230).read(false)]);
        near(frame(&s, 0).shown, [50, 60, 288, 297]);
    }

    #[test]
    fn all_pages_share_one_width_and_one_scale() {
        let s = survey(vec![
            Sheet::new(255).text(50, 60, 240, 40).read(false),
            Sheet::new(255).text(50, 60, 96, 3).read(false),
            Sheet::new(255).text(50, 60, 240, 30).read(false),
        ]);
        let (a, b, c) = (frame(&s, 0), frame(&s, 1), frame(&s, 2));
        assert_eq!((a.scale, b.scale), (c.scale, a.scale));
        // The short page keeps its text at the usual left edge.
        assert!((a.shown[0] - b.shown[0]).abs() < 0.01);
        assert!((a.shown[2] - b.shown[2]).abs() < 0.01);
    }

    #[test]
    fn one_wide_page_does_not_shrink_the_others() {
        let plain = || Sheet::new(255).text(60, 60, 216, 40).read(false);
        let wide = || Sheet::new(255).fill(5, 100, 330, 200, 0).read(false);
        let with = survey(vec![plain(), plain(), wide(), plain(), plain()]);
        let without = survey(vec![plain(), plain(), plain(), plain()]);
        assert_eq!(frame(&with, 0).scale, frame(&without, 0).scale);
        assert!(frame(&with, 2).scale < frame(&with, 0).scale);
        near(frame(&with, 2).shown, [5, 100, 335, 300]);
        // When most are wide, that is the shared width.
        let most = survey(vec![wide(), wide(), plain(), wide()]);
        assert_eq!(frame(&most, 2).scale, frame(&most, 0).scale);
    }

    #[test]
    fn specks_and_dark_edges_of_a_scan_are_not_ink() {
        let mut p = Sheet::new(230).text(50, 60, 240, 40);
        for i in 0..60 {
            p = p.fill(
                (i * 97) % 330,
                365 + (i * 31) % 105,
                1 + i % 2,
                1 + i % 2,
                40,
            );
        }
        for y in 0..H {
            p = p.fill(0, y, 6 + y / 40, 1, 20);
        }
        p = p.fill(0, 0, W, 5, 25).fill(W - 3, 200, 3, 280, 30);
        let s = survey(vec![p.read(true)]);
        near(frame(&s, 0).shown, [50, 60, 288, 336]);
        // On a page that is not a scan, a dark bar at the edge is print.
        let bar = Sheet::new(255).fill(0, 0, W, 30, 60).text(50, 60, 240, 40);
        near(
            frame(&survey(vec![bar.read(false)]), 0).shown,
            [0, 0, 340, 336],
        );
        // A full stop far away counts there, too.
        let dot = Sheet::new(255)
            .text(50, 60, 240, 40)
            .fill(200, 400, 2, 2, 0);
        near(
            frame(&survey(vec![dot.read(false)]), 0).shown,
            [50, 60, 288, 402],
        );
    }

    #[test]
    fn written_ink_outside_the_box_makes_it_larger() {
        let s = survey(vec![
            Sheet::new(255).text(50, 60, 240, 40).read(false),
            Sheet::new(255).text(50, 60, 240, 40).read(false),
        ]);
        let ink = [(1, [300.0, 1500.0, 1190.0, 1600.0])];
        let own = s.seen(1).unwrap();
        let f = s.frame(1, own, Margins::Thin, (1404.0, 1872.0), &ink);
        assert!((f.shown[2] - 1202.0).abs() < 0.01 && (f.shown[3] - 1612.0).abs() < 0.01);
        assert!(f.scale < frame(&s, 0).scale);
        let other = s.frame(0, s.seen(0).unwrap(), Margins::Thin, (1404.0, 1872.0), &ink);
        assert_eq!(other.scale, f.scale, "all pages follow");
        // Ink inside changes nothing.
        let ink = [(1, [300.0, 400.0, 500.0, 500.0])];
        assert_eq!(
            s.frame(1, own, Margins::Thin, (1404.0, 1872.0), &ink),
            frame(&s, 1)
        );
    }

    #[test]
    fn a_blank_page_and_a_blank_file_have_a_frame() {
        let blank = || Sheet::new(255).read(false);
        let s = survey(vec![blank()]);
        near(frame(&s, 0).shown, [0, 0, W, H]);
        let s = survey(vec![book_page(1).read(false), blank()]);
        assert_eq!(frame(&s, 1).scale, frame(&s, 0).scale);
        read_page(&[], 0, 0, SIZE, true);
        read_page(&[0; 9], 3, 3, SIZE, true);
        read_page(&[0; 8], 3, 3, SIZE, true);
    }

    #[test]
    fn a_survey_survives_its_text_and_refuses_a_broken_one() {
        let s = survey((0..5).map(|i| book_page(i).read(false)).collect());
        let t = s.to_text();
        assert_eq!(Survey::from_text(&t), Some(s));
        assert_eq!(Survey::from_text(""), None);
        for i in 0..t.len() {
            // Cut or changed anywhere: read or refused, never a panic.
            let _ = Survey::from_text(&t[..i]);
            let mut b = t.clone().into_bytes();
            b[i] = b"9 -.xb\nNaN"[i % 10];
            if let Some(s) = Survey::from_text(&String::from_utf8(b).unwrap()) {
                if let Some(own) = s.seen(0) {
                    s.frame(0, own, Margins::Normal, (1404.0, 1872.0), &[]);
                }
            }
        }
    }

    #[test]
    fn samples_are_few_and_in_pairs() {
        assert_eq!(sample(3), [0, 1, 2]);
        for n in [13, 14, 60, 100_000] {
            let s = sample(n);
            assert_eq!(s.len(), SURVEY_PAGES);
            assert!(s.windows(2).all(|w| w[0] < w[1]), "{n}: {s:?}");
            assert_eq!(*s.last().unwrap(), n - 1);
        }
    }

    #[test]
    fn placing_centres_clamps_and_aims() {
        // The prototype's worksheet: box 1000 wide on 1404, thin margins.
        let f = Frame {
            shown: [120.0, 189.0, 1120.0, 1196.0],
            page_h: 1605.0,
            scale: 1.376,
            pad: 14.0,
            trimmed: true,
        };
        let p = f.place(1.0, 0.5, 0.5, 1404.0, 1872.0, false);
        assert!(
            (p.x + 151.1).abs() < 0.1 && (p.y + 194.1).abs() < 0.1,
            "{p:?}"
        );
        let p = f.place(1.0, 0.5, 0.5, 1404.0, 1748.0, true);
        assert!((p.y + 124.0 - -116.1).abs() < 0.1, "{p:?}");
        // Enlarged: never past the box's edge by more than the pad.
        let p = f.place(2.0, 0.0, 9.0, 1404.0, 1872.0, false);
        assert!((p.to_view((120.0, 0.0)).0 - 14.0).abs() < 0.01);
        assert!((p.to_view((0.0, 1196.0)).1 - (1872.0 - 14.0)).abs() < 0.01);
        // The point under the fingers stays there.
        let (cx, cy) = f.aim(2.0, (600.0, 700.0), (650.0, 900.0), 1404.0, 1872.0);
        let p = f.place(2.0, cx, cy, 1404.0, 1872.0, false);
        let at = p.to_view((600.0, 700.0));
        assert!((at.0 - 650.0).abs() < 0.1 && (at.1 - 900.0).abs() < 0.1);
        let back = p.to_page(at);
        assert!((back.0 - 600.0).abs() < 0.01);
        f.place(f32::NAN, f32::NAN, 0.0, 0.0, 0.0, true);
    }
}
