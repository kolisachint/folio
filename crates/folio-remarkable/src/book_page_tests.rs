use super::*;
use folio_doc::Run;
use folio_layout::layout::{paginate_cached_styled, PageCache};
use folio_layout::NoImages;

use crate::state::Quick;

const TEA: &str = "There was a table set out under a tree in front of the house, and the March \
Hare and the Hatter were having tea at it: a Dormouse was sitting between them, fast asleep, \
and the other two were using it as a cushion, resting their elbows on it, and talking over its \
head. “Very uncomfortable for the Dormouse,” thought Alice; “only, as it’s asleep, I suppose \
it doesn’t mind.”";

fn para(t: &str) -> Block {
    Block::Paragraph(vec![Run::plain(t)])
}

/// A chapter of `n` paragraphs, each numbered so that words are unique.
fn chapter(n: usize) -> Chapter {
    let head = |t: &str| Block::Heading {
        level: 2,
        text: vec![Run::plain(t)],
    };
    let mut blocks = vec![head("Chapter Seven"), head("A Mad Tea-Party"), para(TEA)];
    blocks.extend((0..n).map(|i| para(&format!("Part{i} {TEA}"))));
    Chapter {
        blocks,
        ..Chapter::default()
    }
}

fn pages(fonts: &mut Fonts, ch: &Chapter, t: &Settings, lang: Lang) -> Vec<Page> {
    let (s, style) = t.layout(lang, false);
    let mut cache = PageCache::new();
    let mut out: Vec<Page> = Vec::new();
    loop {
        let at = out.last().map_or((0, 0), |p| p.end);
        let p = paginate_cached_styled(fonts, &s, ch, at, &mut NoImages, &mut cache, style);
        let end = p.at_chapter_end;
        out.push(p);
        if end {
            return out;
        }
    }
}

/// One of every choice on the Text sheet, away from the defaults.
fn every_setting() -> Vec<Settings> {
    let t = Settings::default();
    let mut out: Vec<Settings> = (0..8).map(|size| Settings { size, ..t }).collect();
    out.extend(Quick::ALL.map(|q| q.with(t)));
    for face in [Letters::Clear, Letters::Kids] {
        out.push(Settings { face, ..t });
    }
    for lines in [Lines::Tight, Lines::Compact, Lines::Relaxed, Lines::Wide] {
        out.push(Settings { lines, ..t });
    }
    for margin in [Margin::Thin, Margin::Wide] {
        out.push(Settings { margin, ..t });
    }
    out.push(Settings {
        sides: Sides::Ragged,
        ..t
    });
    out.push(Settings {
        para: Para::Space,
        ..t
    });
    out.push(Settings { foot: false, ..t });
    out
}

#[test]
fn geometry_is_the_prototypes() {
    // Read from the prototype's geo(): (size, line, x, y, w, h, bottom line).
    let g = |t: Settings, lang| {
        let g = t.geometry(lang);
        let r = g.text;
        (g.size, g.line_h, r.x, r.y, r.w, r.h, g.bottom_line_y)
    };
    let t = Settings::default();
    let en = Lang::English;
    assert_eq!(g(t, en), (34.0, 50.0, 104, 124, 1196, 1600, 1776));
    assert_eq!(g(t, Lang::Indic), (34.0, 55.0, 104, 124, 1196, 1595, 1776));
    let most = Quick::Most.with(t);
    assert_eq!(g(most, en), (31.0, 37.0, 44, 84, 1316, 1702, 1808));
    let easy = Quick::Easy.with(t);
    assert_eq!(g(easy, en), (42.0, 69.0, 104, 124, 1196, 1587, 1776));
    let bare = Settings {
        margin: Margin::Thin,
        foot: false,
        ..t
    };
    assert_eq!(g(bare, en), (34.0, 50.0, 44, 84, 1316, 1750, 1808));
}

#[test]
fn a_bookmark_keeps_its_first_word_through_every_setting() {
    let (mut fonts, ch) = (Fonts::new(), chapter(40));
    let t = Settings::default();
    let from = pages(&mut fonts, &ch, &t, Lang::English);
    let mut inside_a_word = 0;
    for p in &from {
        let m = Bookmark::new(&ch, 3, p.start, p.end);
        assert!(m.on_page(3, p.start, p.end) && !m.on_page(2, p.start, p.end));
        assert_eq!(m.find(&ch), m.pos());
        inside_a_word += usize::from(m.pos() != p.start);
        // The kept word is the start of a word, and is what the page shows.
        let text = block_text(&ch.blocks[m.block as usize]);
        let before = text.chars().take(m.ch as usize).last();
        assert!(before.is_none_or(char::is_whitespace));
    }
    assert!(inside_a_word > 0, "some page starts inside a cut word");
    for s in every_setting() {
        let to = pages(&mut fonts, &ch, &s, Lang::English);
        let starts: Vec<Pos> = to.iter().map(|p| p.start).collect();
        for p in &from {
            let m = Bookmark::new(&ch, 0, p.start, p.end);
            let now = &to[page_of(&starts, m.pos())];
            assert!(m.on_page(0, now.start, now.end));
            // The word itself is on that page, not only its position.
            let shown = now.text_lines().iter().any(|l| {
                l.block == m.block
                    && l.spans.iter().any(|s| {
                        let n = s.text.chars().count() as u32;
                        // A drop initial is drawn apart from its word.
                        s.char <= m.ch && m.ch < s.char + n || s.char == m.ch + 1
                    })
            });
            assert!(shown, "{s:?}: {} is not on its page", m.words);
        }
        // Going there and back shows the page it started from.
        let first: Vec<Pos> = from.iter().map(|p| p.start).collect();
        for (i, p) in from.iter().enumerate() {
            let m = Bookmark::new(&ch, 0, p.start, p.end);
            assert_eq!(page_of(&first, m.pos()), i);
        }
    }
}

#[test]
fn a_bookmark_is_found_again_by_its_words() {
    let ch = chapter(10);
    let at = first_word(&ch, (5, 0), (6, 0));
    let m = Bookmark::new(&ch, 0, at, (6, 0));
    assert!(m.words.starts_with("Part2 There was a table"));
    assert_eq!(m.words.split(' ').count(), 14);
    let mut moved = ch.clone();
    moved.blocks.insert(1, para("A new foreword."));
    moved.blocks.insert(1, para("And another."));
    assert_eq!(m.find(&moved), (7, 0));
    // The words are gone: the old position, or the start when there is none.
    let other = Chapter {
        blocks: vec![para("Nothing here.")],
        ..Chapter::default()
    };
    assert_eq!(m.find(&other), (0, 0));
}

#[test]
fn highlights_stay_on_their_words_at_every_setting() {
    let (mut fonts, ch) = (Fonts::new(), chapter(12));
    let text = block_text(&ch.blocks[9]);
    let from = text.find("“Very").unwrap();
    let a = text[..from].chars().count() as u32;
    let quote = "“Very uncomfortable for the Dormouse,”";
    let range = ((9, a), (9, a + quote.chars().count() as u32));
    for t in every_setting() {
        let mut got = String::new();
        for p in pages(&mut fonts, &ch, &t, Lang::English) {
            let info = PageInfo {
                set: t,
                highlights: &[(7, range)],
                ..PageInfo::default()
            };
            let hits = draw(&mut fonts, &p, &info);
            let c = &hits.canvas;
            for (id, r) in &hits.highlights {
                assert_eq!(*id, 7);
                let i = (r.y as u32 + 1) * W + r.x as u32 + 1;
                assert_eq!(c.pixels[i as usize], HIGHLIGHT_GRAY);
                let (_, y) = r.centre();
                for l in &hits.lines {
                    let inside = |s: &&folio_layout::TextSpan| {
                        s.x >= r.x as f32 && s.end_x <= (r.x + r.w) as f32
                    };
                    if y as f32 > l.y_top && (y as f32) < l.y_top + l.height {
                        got.extend(l.spans.iter().filter(inside).map(|s| s.text.as_str()));
                    }
                }
            }
        }
        assert_eq!(got, quote.replace(' ', ""), "{t:?}");
    }
}

#[test]
fn page_numbers_and_the_bottom_line() {
    assert_eq!(Lang::Indic.digits(1024), "१०२४");
    assert_eq!(Lang::English.digits(41), "41");
    let mut fonts = Fonts::new();
    let ch = chapter(3);
    let t = Settings::default();
    let p = &pages(&mut fonts, &ch, &t, Lang::English)[0];
    let info = |foot, edge| PageInfo {
        set: Settings { foot, edge, ..t },
        chapter: "A Mad Tea-Party",
        page: Some(41),
        minutes_left: Some(10),
        place: 0.5,
        bookmarks: &[0.1],
        ..PageInfo::default()
    };
    let ink = |c: &Canvas, r: Rect| {
        (r.y..r.y + r.h)
            .flat_map(|y| (r.x..r.x + r.w).map(move |x| (y as u32 * W + x as u32) as usize))
            .filter(|&i| c.pixels[i] < 128)
            .count()
    };
    let (foot, edge) = (
        Rect::new(104, 1776, 1196, 36),
        Rect::new(1310, 150, 94, 1690),
    );
    let c = draw(&mut fonts, p, &info(true, true)).canvas;
    assert!(ink(&c, foot) > 500 && ink(&c, edge) > 5000);
    let c = draw(&mut fonts, p, &info(false, false)).canvas;
    assert_eq!((ink(&c, foot), ink(&c, edge)), (0, 0));
    // The ribbon and the handle of the tools stay when both are hidden.
    assert!(ink(&c, Rect::new(1290, 0, 60, 90)) > 50);
    assert!(ink(&c, Rect::new(600, 1840, 200, 25)) > 500);
}

#[test]
fn minutes_count_words() {
    let ch = Chapter {
        blocks: vec![
            Block::Heading {
                level: 1,
                text: vec![Run::plain("Not counted at all")],
            },
            para(&"word ".repeat(210)),
            para(&"word ".repeat(630)),
        ],
        ..Chapter::default()
    };
    let w = ChapterWords::new(&ch);
    assert_eq!(w.total(), 840);
    assert_eq!(w.before(&ch, (2, 0)), 210);
    assert_eq!(w.before(&ch, (2, 50)), 220);
    assert_eq!(w.minutes(&ch, (2, 0), (3, 0)), 3);
    assert_eq!(w.minutes(&ch, (3, 0), (3, 0)), 1);
}

#[test]
fn languages_are_told_apart() {
    assert_eq!(Lang::guess(TEA), Lang::English);
    assert_eq!(
        Lang::guess("रमजान के पूरे तीस रोजों के बाद आज ईद आयी है।"),
        Lang::Indic
    );
    let french = "Longtemps, je me suis couché de bonne heure. Parfois, à peine ma bougie \
                  éteinte, mes yeux se fermaient si vite que je n’avais pas le temps de me dire: \
                  Je m’endors. Et, une demi-heure après, la pensée qu’il était temps de chercher \
                  le sommeil m’éveillait; je voulais poser le volume que je croyais avoir encore.";
    assert_eq!(Lang::guess(french), Lang::Other);
    assert_eq!(Lang::guess(""), Lang::English);
}

#[test]
fn settings_that_move_no_word_keep_the_pages() {
    let t = Settings::default();
    let dark = Settings {
        weight: Weight::Dark,
        edge: false,
        ..t
    };
    assert!(t.same_pages(&dark));
    assert!(!t.same_pages(&Settings { foot: false, ..t }));
}

#[test]
fn a_name_from_outside_the_text_looks_like_one_inside() {
    let mut fonts = Fonts::new();
    let t = Settings::default();
    let whole = chapter(1);
    let mut short = whole.clone();
    short.blocks.remove(0);
    let mut shot = |ch: &Chapter, name: &str| {
        let (s, style) = t.layout(Lang::English, !name.is_empty());
        let mut cache = PageCache::new();
        let at = (0, 0);
        let p = paginate_cached_styled(&mut fonts, &s, ch, at, &mut NoImages, &mut cache, style);
        let info = PageInfo {
            name,
            ..PageInfo::default()
        };
        (p.text_baselines(), draw(&mut fonts, &p, &info).canvas)
    };
    let (inside, a) = shot(&whole, "");
    let (outside, b) = shot(&short, "Chapter Seven");
    assert_eq!(inside[1..], outside[..]);
    let differ = a.pixels.iter().zip(&b.pixels).filter(|(a, b)| a != b);
    assert_eq!(differ.count(), 0);
}

#[test]
fn a_bookmark_at_a_chapter_opening_keeps_words_of_the_text() {
    let head = Block::Heading {
        level: 1,
        text: vec![Run::plain("Chapter Seven\nA Mad Tea-Party")],
    };
    let ch = Chapter {
        blocks: vec![
            head,
            Block::Paragraph(vec![Run::plain("There was a table set out.")]),
        ],
        ..Default::default()
    };
    let m = Bookmark::new(&ch, 6, (0, 0), (1, 5));
    assert_eq!(m.words, "There was a table set out.");
    assert_eq!((m.pos(), m.find(&ch)), ((0, 0), (0, 0)));
}
