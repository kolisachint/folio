//! Lays out the prototype's own texts with the settings of `book_page`:
//!
//! cargo run --release -p folio-remarkable --example book_page -- time|starts
//!
//! `time`: how long the pages of a long chapter take. `starts`: the first
//! word of every page, to compare the breaks with the prototype's.

use std::time::Instant;

use folio_doc::{Block, Chapter, Run, Style};
use folio_layout::layout::{paginate_cached_styled, PageCache};
use folio_layout::{Fonts, NoImages, Page, PageStyle, Pos};
use folio_remarkable::book_page::{ChapterWords, Lang};
use folio_remarkable::state::{Face as Letters, Lines, Margin, Quick, Settings, Sides};

const PROTOTYPE: &str = include_str!("../../../remarkable/prototype/folio-rm-v6.html");

struct Book {
    lang: Lang,
    chapters: Vec<Chapter>,
}

/// A paragraph with `<i>` runs; a leading ¶ marks verse, `***` a break.
fn runs(text: &str) -> Vec<Run> {
    let mut out = Vec::new();
    let mut style = Style::PLAIN;
    let mut rest = text.trim_start_matches('¶');
    while !rest.is_empty() {
        let tag = if style.italic { "</i>" } else { "<i>" };
        let (head, tail) = rest.split_once(tag).unwrap_or((rest, ""));
        if !head.is_empty() {
            out.push(Run::styled(head, style));
        }
        style.italic = !style.italic;
        rest = tail;
    }
    out
}

fn book(id: &str) -> Book {
    let from = PROTOTYPE.find("id=\"texts\">").expect("texts") + 11;
    let len = PROTOTYPE[from..].find("</script>").expect("end of texts");
    let all: serde_json::Value = serde_json::from_str(&PROTOTYPE[from..from + len]).expect("json");
    let mut b = Book {
        lang: Lang::English,
        chapters: Vec::new(),
    };
    for ch in all[id].as_array().expect("book") {
        let s = |i: usize| ch[i].as_str().unwrap_or_default().to_string();
        let head = |text| Block::Heading {
            level: 2,
            text: vec![Run::plain(text)],
        };
        let mut blocks = vec![head(s(0)), head(s(1))];
        for p in ch[2].as_array().expect("paragraphs") {
            blocks.push(Block::Paragraph(runs(p.as_str().unwrap_or_default())));
        }
        b.chapters.push(Chapter {
            blocks,
            ..Chapter::default()
        });
    }
    b.lang = Lang::of_chapter(&b.chapters[0]);
    b
}

struct Paper {
    settings: folio_layout::Settings,
    style: PageStyle,
    cache: PageCache,
}

impl Paper {
    fn new(t: &Settings, lang: Lang) -> Self {
        let (settings, style) = t.layout(lang, false);
        Paper {
            settings,
            style,
            cache: PageCache::new(),
        }
    }
    fn page(&mut self, fonts: &mut Fonts, ch: &Chapter, at: Pos) -> Page {
        let (s, c) = (&self.settings, &mut self.cache);
        paginate_cached_styled(fonts, s, ch, at, &mut NoImages, c, self.style)
    }
    fn starts(&mut self, fonts: &mut Fonts, ch: &Chapter) -> Vec<Pos> {
        self.cache.clear();
        let mut out = vec![(0, 0)];
        loop {
            let p = self.page(fonts, ch, out[out.len() - 1]);
            if p.at_chapter_end || p.end <= p.start {
                self.cache.clear();
                return out;
            }
            out.push(p.end);
        }
    }
}

/// How long the pages of one long chapter take, setting by setting.
fn time(fonts: &mut Fonts) {
    for (id, from, n) in [("alice", 0, 5), ("manu", 0, 7)] {
        let b = book(id);
        let mut ch = Chapter::default();
        for c in &b.chapters[from..from + n] {
            ch.blocks.extend(c.blocks.iter().cloned());
        }
        let t = Settings::default();
        let runs = [
            ("first, nothing remembered", t),
            ("larger", Settings { size: 3, ..t }),
            (
                "thin margins",
                Settings {
                    margin: Margin::Thin,
                    ..t
                },
            ),
            ("most on a page", Quick::Most.with(t)),
            (
                "clear letters",
                Settings {
                    face: Letters::Clear,
                    ..t
                },
            ),
        ];
        for (what, t) in runs {
            let mut paper = Paper::new(&t, b.lang);
            let at = Instant::now();
            let n = paper.starts(fonts, &ch).len();
            let ms = at.elapsed().as_secs_f64() * 1000.0;
            println!("{id}: {n} pages, {what}: {ms:.1} ms");
        }
    }
}

/// The first word of every page, counted like the prototype counts words,
/// as `set/book/chapter: n n n` lines: to compare the breaks.
fn page_words(fonts: &mut Fonts) {
    let t = Settings::default();
    let kids = Settings {
        face: Letters::Kids,
        lines: Lines::Wide,
        size: 4,
        ..t
    };
    let wide = Settings {
        margin: Margin::Wide,
        ..t
    };
    let clear = Settings {
        face: Letters::Clear,
        ..t
    };
    let sets = [
        ("balanced", t),
        ("most", Quick::Most.with(t)),
        ("easy", Quick::Easy.with(t)),
        ("kids", kids),
        ("wide", wide),
        (
            "ragged",
            Settings {
                sides: Sides::Ragged,
                ..t
            },
        ),
        ("clear", clear),
    ];
    for id in ["alice", "time", "prince", "eidgah", "manu"] {
        let b = book(id);
        for (name, t) in &sets {
            let mut paper = Paper::new(t, b.lang);
            for (i, ch) in b.chapters.iter().enumerate() {
                let words = ChapterWords::new(ch);
                let firsts: Vec<String> = paper
                    .starts(fonts, ch)
                    .into_iter()
                    .map(|p| words.before(ch, p).to_string())
                    .collect();
                println!("{name}/{id}/{i}: {}", firsts.join(" "));
            }
        }
    }
}

fn main() {
    let mut fonts = Fonts::new();
    match std::env::args().nth(1).as_deref() {
        Some("time") => time(&mut fonts),
        Some("starts") => page_words(&mut fonts),
        _ => eprintln!("say time or starts"),
    }
}
