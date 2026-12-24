//! Draws the reading page of `book_page` in the states of the prototype,
//! from the prototype's own texts, to compare the two side by side:
//!
//! cargo run --release -p folio-remarkable --example book_page -- OUTDIR [state...]
//!
//! With `time` as the only state it prints how long laying out takes, with
//! `starts` the first word of every page.

use std::time::Instant;

use folio_doc::{Block, Chapter, Run, Style};
use folio_layout::layout::{paginate_cached_styled, PageCache};
use folio_layout::{Canvas, Fonts, NoImages, Page, PageStyle, Pos, Settings};
use folio_remarkable::book_page::{
    draw, draw_quote, page_of, share_of_book, Bookmark, ChapterWords, Lang, Letters, Lines,
    Margins, PageInfo, Quick, TextSettings,
};

const PROTOTYPE: &str = include_str!("../../../remarkable/prototype/folio-rm-v6.html");

struct Book {
    lang: Lang,
    titles: Vec<String>,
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
        titles: Vec::new(),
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
        b.titles.push(s(1));
        b.chapters.push(Chapter {
            blocks,
            ..Chapter::default()
        });
    }
    b.lang = Lang::of_chapter(&b.chapters[0]);
    b
}

/// Where `quote` stands in the chapter.
fn find(ch: &Chapter, quote: &str) -> (Pos, Pos) {
    for (b, block) in ch.blocks.iter().enumerate() {
        let (Block::Paragraph(r) | Block::Heading { text: r, .. }) = block else {
            continue;
        };
        let text: String = r.iter().map(|r| r.text.as_str()).collect();
        if let Some(i) = text.find(quote) {
            let a = text[..i].chars().count() as u32;
            let n = quote.chars().count() as u32;
            return ((b as u32, a), (b as u32, a + n));
        }
    }
    panic!("not found: {quote}");
}

struct Paper {
    settings: Settings,
    style: PageStyle,
    cache: PageCache,
}

impl Paper {
    fn new(t: &TextSettings, lang: Lang) -> Self {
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

struct State {
    name: &'static str,
    book: &'static str,
    chapter: usize,
    at: Option<&'static str>,
    text: TextSettings,
}

fn states() -> Vec<State> {
    let t = TextSettings::default();
    let s = |name, book, chapter, at, text| State {
        name,
        book,
        chapter,
        at,
        text,
    };
    let table = Some("The table was a large one,");
    let thin = TextSettings {
        margins: Margins::Thin,
        ..t
    };
    vec![
        s("read", "alice", 6, table, t),
        s("read.chapter", "alice", 0, None, t),
        s(
            "read.verse",
            "alice",
            4,
            Some("“You are old, Father William,”"),
            t,
        ),
        s("read.hindi", "eidgah", 0, None, t),
        s("read.marathi", "manu", 0, None, t),
        s("text.most", "alice", 6, table, Quick::Most.apply(t)),
        s("text.easy", "alice", 6, table, Quick::Easy.apply(t)),
        s("text.thin", "alice", 6, table, thin),
        s(
            "text.bare",
            "alice",
            6,
            table,
            TextSettings {
                page_edge: false,
                bottom_line: false,
                ..thin
            },
        ),
        s(
            "text.kids",
            "alice",
            6,
            table,
            TextSettings {
                letters: Letters::Kids,
                lines: Lines::Wide,
                size: 4,
                ..t
            },
        ),
        s("text.mosthi", "eidgah", 1, None, Quick::Most.apply(t)),
        s("mark.on", "alice", 5, Some("“Then it doesn’t matter"), t),
        s("hl.undo", "alice", 6, table, t),
        // A long verse with a refrain, at the foot of a page.
        s(
            "song",
            "alice",
            5,
            Some("said the Duchess, “chop off her head!”"),
            t,
        ),
        s("hl.one", "alice", 6, table, t),
    ]
}

const MARKS: [(&str, usize, &str); 8] = [
    (
        "alice",
        0,
        "“and what is the use of a book,” thought Alice “without pictures or conversations?”",
    ),
    (
        "alice",
        1,
        "Who in the world am I? Ah, that’s the great puzzle!”",
    ),
    (
        "alice",
        5,
        "“Then it doesn’t matter which way you go,” said the Cat.",
    ),
    (
        "alice",
        6,
        "“There’s plenty of room!” said Alice indignantly,",
    ),
    ("alice", 6, "“Why is a raven like a writing-desk?”"),
    ("eidgah", 0, "मैं सबसे पहले आऊँगा।"),
    ("eidgah", 2, "“तीन पैसे दिये।”"),
    ("time", 0, "“You must follow me carefully."),
];

const KEPT: [(&str, usize, &str); 4] = [
    ("alice", 1, "Who in the world am I?"),
    ("alice", 4, "“You are old, Father William,”"),
    ("alice", 5, "“Then it doesn’t matter"),
    ("eidgah", 0, ""),
];

fn draw_state(fonts: &mut Fonts, s: &State) -> Canvas {
    let b = book(s.book);
    let mut paper = Paper::new(&s.text, b.lang);
    let ch = &b.chapters[s.chapter];
    let at = match s.at {
        Some(q) => find(ch, q).0,
        // The prototype opens Eidgah's second part at its 41st word.
        None if s.name == "text.mosthi" => (4, 0),
        None => (0, 0),
    };
    let mut before = 0;
    for c in &b.chapters[..s.chapter] {
        before += paper.starts(fonts, c).len();
    }
    let starts = paper.starts(fonts, ch);
    let p = page_of(&starts, at);
    let page = paper.page(fonts, ch, starts[p]);
    let words: Vec<ChapterWords> = b.chapters.iter().map(ChapterWords::new).collect();
    let sizes: Vec<u64> = b
        .chapters
        .iter()
        .map(|c| {
            let text = |b: &Block| match b {
                Block::Paragraph(r) => r.iter().map(|r| r.text.encode_utf16().count()).sum(),
                _ => 0,
            };
            c.blocks.iter().map(text).sum::<usize>() as u64
        })
        .collect();
    let share = |c: usize, at: Pos| share_of_book(&sizes, c, words[c].share(&b.chapters[c], at));

    let kept: Vec<(usize, Bookmark)> = KEPT
        .iter()
        .filter(|k| k.0 == s.book)
        .map(|k| {
            let at = if k.2.is_empty() {
                (0, 0)
            } else {
                find(&b.chapters[k.1], k.2).0
            };
            let end = (at.0, at.1 + 1);
            (k.1, Bookmark::new(&b.chapters[k.1], k.1 as u32, at, end))
        })
        .collect();
    let tabs: Vec<f32> = kept
        .iter()
        .map(|(c, m)| share(*c, m.find(&b.chapters[*c])))
        .collect();
    let mut marks: Vec<(usize, (Pos, Pos))> = MARKS
        .iter()
        .enumerate()
        .filter(|(_, m)| m.0 == s.book && m.1 == s.chapter)
        .map(|(i, m)| (i, find(ch, m.2)))
        .collect();
    if s.name == "hl.undo" {
        marks.push((99, find(ch, "“Have some wine,” the March Hare")));
    }
    let info = PageInfo {
        text: s.text,
        lang: b.lang,
        chapter: &b.titles[s.chapter],
        page: Some(before + p + 1),
        minutes_left: (p + 1 < starts.len()).then(|| words[s.chapter].minutes_left(ch, page.end)),
        place: share(s.chapter, page.end),
        bookmarks: &tabs,
        bookmarked: kept
            .iter()
            .any(|(_, m)| m.on_page(s.chapter as u32, page.start, page.end)),
        highlights: &marks,
        undo: s.name == "hl.undo",
        ..PageInfo::default()
    };
    let (mut c, hits) = draw(fonts, &page, &info);
    if s.name == "hl.one" {
        c.fill_rect(0, 1576, 1404, 8, 0);
        c.fill_rect(0, 1584, 1404, 288, 255);
        draw_quote(fonts, Some(&mut c), 1624, MARKS[3].2);
    }
    println!(
        "{}: page {} of {}, {} lines, {} highlight areas",
        s.name,
        p + 1,
        starts.len(),
        hits.lines.len(),
        hits.highlights.len()
    );
    c
}

fn save(c: &Canvas, path: &std::path::Path) {
    image::save_buffer(path, &c.pixels, c.width, c.height, image::ColorType::L8).expect("png");
}

/// How long the pages of one long chapter take, setting by setting.
fn time(fonts: &mut Fonts) {
    for (id, from, n) in [("alice", 0, 5), ("manu", 0, 7)] {
        let b = book(id);
        let mut ch = Chapter::default();
        for c in &b.chapters[from..from + n] {
            ch.blocks.extend(c.blocks.iter().cloned());
        }
        let t = TextSettings::default();
        let runs = [
            ("first, nothing remembered", t),
            ("larger", TextSettings { size: 3, ..t }),
            (
                "thin margins",
                TextSettings {
                    margins: Margins::Thin,
                    ..t
                },
            ),
            ("most on a page", Quick::Most.apply(t)),
            (
                "clear letters",
                TextSettings {
                    letters: Letters::Clear,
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
        // The reader before version 6, for the same chapter.
        let s = folio_remarkable::ui::reader_settings(1404, 1872, 11);
        let mut old = Paper {
            style: folio_remarkable::app::style_for(&s, false, false),
            settings: s,
            cache: PageCache::new(),
        };
        let at = Instant::now();
        let n = old.starts(fonts, &ch).len();
        let ms = at.elapsed().as_secs_f64() * 1000.0;
        println!("{id}: {n} pages, layout before version 6: {ms:.1} ms");
    }
}

/// The first word of every page, counted like the prototype counts words,
/// as `set/book/chapter: n n n` lines: to compare the breaks.
fn page_words(fonts: &mut Fonts) {
    let t = TextSettings::default();
    let kids = TextSettings {
        letters: Letters::Kids,
        lines: Lines::Wide,
        size: 4,
        ..t
    };
    let wide = TextSettings {
        margins: Margins::Wide,
        ..t
    };
    let clear = TextSettings {
        letters: Letters::Clear,
        ..t
    };
    let sets = [
        ("balanced", t),
        ("most", Quick::Most.apply(t)),
        ("easy", Quick::Easy.apply(t)),
        ("kids", kids),
        ("wide", wide),
        ("ragged", TextSettings { ragged: true, ..t }),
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
    let mut args = std::env::args().skip(1);
    let out = std::path::PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
    let want: Vec<String> = args.collect();
    let mut fonts = Fonts::new();
    if want == ["time"] {
        return time(&mut fonts);
    }
    if want == ["starts"] {
        return page_words(&mut fonts);
    }
    std::fs::create_dir_all(&out).expect("output folder");
    for s in states() {
        if want.is_empty() || want.iter().any(|w| w == s.name) {
            save(
                &draw_state(&mut fonts, &s),
                &out.join(format!("{}.png", s.name)),
            );
        }
    }
}
