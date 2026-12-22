//! Pagination on a seeded corpus of random chapters. The hash of every page
//! (its start, end, lines and their positions) is pinned, so a change in what
//! the pages hold is caught, and the same chapter must lay out the same whether
//! its pages are made one at a time or with a [`PageCache`].

use crate::layout::{
    page_starts, page_starts_from, paginate_cached, paginate_from, PageCache, Settings,
};
use crate::{Family, Fonts, NoImages};
use folio_doc::{Block, Chapter, Run, Style};

/// A small linear congruential generator: the same seed gives the same chapters.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    /// A number in `0..n` (`n` at least 1).
    fn below(&mut self, n: usize) -> usize {
        (self.next() as usize) % n.max(1)
    }
}

/// Words with punctuation, hyphens, long words and a little Devanagari.
fn text(rng: &mut Lcg, words: usize) -> String {
    const PARTS: [&str; 10] = [
        "lorem",
        "ipsum",
        "dolor-sit",
        "amet,",
        "consectetur",
        "a—b",
        "pneumonoultramicroscopic",
        "किताब",
        "ok.",
        "\u{201c}quote\u{201d}",
    ];
    let mut out = String::new();
    for i in 0..words {
        out.push_str(PARTS[rng.below(PARTS.len())]);
        out.push(if rng.below(15) == 0 { '\n' } else { ' ' });
        if i % 40 == 39 {
            out.push('\n');
        }
    }
    out
}

fn runs(rng: &mut Lcg, words: usize) -> Vec<Run> {
    (0..1 + rng.below(4))
        .map(|_| {
            let style = match rng.below(4) {
                0 => Style::BOLD,
                1 => Style::ITALIC,
                _ => Style::PLAIN,
            };
            Run {
                text: text(rng, words / 4 + 1),
                style,
                link: None,
            }
        })
        .collect()
}

fn block(rng: &mut Lcg, depth: u32) -> Block {
    match rng.below(if depth == 0 { 9 } else { 8 }) {
        0 => Block::Heading {
            level: 1 + rng.below(6) as u8,
            text: runs(rng, 6),
        },
        1 => Block::Paragraph(runs(rng, 3000)),
        2 => Block::Paragraph(runs(rng, 40)),
        3 => Block::List {
            ordered: rng.below(2) == 0,
            start: 1,
            items: (0..1 + rng.below(4))
                .map(|_| vec![block(rng, depth + 1)])
                .collect(),
        },
        4 => Block::Quote(vec![block(rng, depth + 1), block(rng, depth + 1)]),
        5 => Block::Code(text(rng, 30)),
        6 => Block::Table {
            rows: (0..1 + rng.below(3))
                .map(|_| (0..1 + rng.below(3)).map(|_| runs(rng, 4)).collect())
                .collect(),
        },
        7 => Block::Image {
            src: "missing.png".into(),
            alt: text(rng, 12),
        },
        _ => Block::Rule,
    }
}

fn chapter(rng: &mut Lcg) -> Chapter {
    let n = 1 + rng.below(12);
    Chapter {
        blocks: (0..n).map(|_| block(rng, 0)).collect(),
        byte_offsets: vec![],
        anchors: vec![],
    }
}

fn settings(rng: &mut Lcg) -> Settings {
    // The draws happen in this order; the pinned hash depends on it.
    let size_px = [20.0, 26.0, 34.0, 48.0][rng.below(4)];
    let margin_px = [8, 24, 60][rng.below(3)];
    let roomy = rng.below(3) == 0;
    let justify = rng.below(2) == 0;
    let family = [Family::Book, Family::Clear, Family::Kids][rng.below(3)];
    let wide = rng.below(2) == 0;
    let d = Settings::default();
    Settings {
        size_px,
        margin_px,
        roomy,
        justify,
        family,
        width: if wide { 800 } else { d.width },
        height: if wide { 600 } else { d.height },
        ..d
    }
}

/// FNV-1a over the bytes of every page of the corpus, in order.
fn corpus_hash(cached: bool) -> (u64, usize) {
    let mut rng = Lcg(2026);
    let mut fonts = Fonts::new();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut pages = 0;
    let feed = |hash: &mut u64, bytes: &[u8]| {
        for b in bytes {
            *hash ^= u64::from(*b);
            *hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for _ in 0..10 {
        let ch = chapter(&mut rng);
        let s = settings(&mut rng);
        let starts = page_starts(&mut fonts, &s, &ch, &mut NoImages);
        feed(&mut hash, format!("{starts:?}").as_bytes());
        let mut cache = PageCache::new();
        for &start in &starts {
            let page = if cached {
                paginate_cached(&mut fonts, &s, &ch, start, &mut NoImages, &mut cache)
            } else {
                paginate_from(&mut fonts, &s, &ch, start, &mut NoImages)
            };
            feed(&mut hash, format!("{page:?}").as_bytes());
            pages += 1;
        }
    }
    (hash, pages)
}

/// The hash the layout gave before pagination was made linear (518 pages). Pages and
/// their positions must not change; if a change is meant, update this.
const EXPECTED: u64 = 0xd0f1_9da4_0960_9f4a;

#[test]
fn pages_of_random_chapters_are_pinned() {
    let (hash, pages) = corpus_hash(false);
    assert!(pages > 100, "the corpus has pages: {pages}");
    println!("HASH {hash:#x} pages {pages}");
    assert_eq!(hash, EXPECTED);
}

#[test]
fn cached_pages_match_uncached_pages() {
    assert_eq!(corpus_hash(true), corpus_hash(false));
}

/// From any page start, `page_starts_from` gives the rest of the chapter's
/// page starts, as `page_starts` does.
#[test]
fn page_starts_from_is_the_tail_of_page_starts() {
    let mut rng = Lcg(99);
    let mut fonts = Fonts::new();
    for _ in 0..4 {
        let ch = chapter(&mut rng);
        let s = settings(&mut rng);
        let all = page_starts(&mut fonts, &s, &ch, &mut NoImages);
        for (i, &start) in all.iter().enumerate() {
            let tail = page_starts_from(&mut fonts, &s, &ch, start, &mut NoImages);
            assert_eq!(tail, all[i..], "from {start:?}");
        }
    }
}
