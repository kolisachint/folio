use super::*;
use folio_doc::Run;
use folio_layout::layout::{paginate_cached_styled, PageCache};
use folio_layout::NoImages;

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

fn pages(fonts: &mut Fonts, ch: &Chapter, t: &TextSettings, lang: Lang) -> Vec<Page> {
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
fn every_setting() -> Vec<TextSettings> {
    let t = TextSettings::default();
    let mut out: Vec<TextSettings> = (0..8).map(|size| TextSettings { size, ..t }).collect();
    out.extend(Quick::ALL.map(|q| q.apply(t)));
    for letters in [Letters::Clear, Letters::Kids] {
        out.push(TextSettings { letters, ..t });
    }
    for lines in [Lines::Tight, Lines::Compact, Lines::Relaxed, Lines::Wide] {
        out.push(TextSettings { lines, ..t });
    }
    for margins in [Margins::Thin, Margins::Wide] {
        out.push(TextSettings { margins, ..t });
    }
    out.push(TextSettings { ragged: true, ..t });
    out.push(TextSettings {
        space_between: true,
        ..t
    });
    out.push(TextSettings {
        bottom_line: false,
        ..t
    });
    out
}

#[test]
fn geometry_is_the_prototypes() {
    // Read from the prototype's geo(): (size, line, x, y, w, h, bottom line).
    let g = |t: TextSettings, lang| {
        let g = t.geometry(lang);
        let r = g.text;
        (g.size, g.line_h, r.x, r.y, r.w, r.h, g.bottom_line_y)
    };
    let t = TextSettings::default();
    let en = Lang::English;
    assert_eq!(g(t, en), (34.0, 50.0, 104, 124, 1196, 1600, 1776));
    assert_eq!(g(t, Lang::Indic), (34.0, 55.0, 104, 124, 1196, 1595, 1776));
    let most = Quick::Most.apply(t);
    assert_eq!(g(most, en), (31.0, 37.0, 44, 84, 1316, 1702, 1808));
    let easy = Quick::Easy.apply(t);
    assert_eq!(g(easy, en), (42.0, 69.0, 104, 124, 1196, 1587, 1776));
    let bare = TextSettings {
        margins: Margins::Thin,
        bottom_line: false,
        ..t
    };
    assert_eq!(g(bare, en), (34.0, 50.0, 44, 84, 1316, 1750, 1808));
}

#[test]
fn quick_sets_are_recognised_and_leave_the_rest() {
    let t = TextSettings::default();
    assert_eq!(Quick::of(t), Some(Quick::Balanced));
    let mine = TextSettings {
        letters: Letters::Kids,
        ragged: true,
        page_edge: false,
        ..t
    };
    for q in Quick::ALL {
        let s = q.apply(mine);
        assert_eq!(Quick::of(s), Some(q));
        assert_eq!(
            (s.letters, s.ragged, s.page_edge),
            (Letters::Kids, true, false)
        );
    }
    assert_eq!(Quick::of(TextSettings { size: 7, ..t }), None);
}

#[test]
fn settings_load_from_older_and_partial_files() {
    let t: TextSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(t, TextSettings::default());
    let t: TextSettings =
        serde_json::from_str(r#"{"size":200,"letters":"kids","unknown":1}"#).unwrap();
    assert_eq!((t.letters, t.size_px()), (Letters::Kids, 60.0));
    let s = Quick::Easy.apply(TextSettings::default());
    let json = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<TextSettings>(&json).unwrap(), s);
}

#[test]
fn a_bookmark_keeps_its_first_word_through_every_setting() {
    let (mut fonts, ch) = (Fonts::new(), chapter(40));
    let t = TextSettings::default();
    let from = pages(&mut fonts, &ch, &t, Lang::English);
    let mut inside_a_word = 0;
    for p in &from {
        let m = Bookmark::new(&ch, 3, p.start, p.end);
        assert!(m.on_page(3, p.start, p.end) && !m.on_page(2, p.start, p.end));
        assert_eq!(m.find(&ch), m.at);
        inside_a_word += usize::from(m.at != p.start);
        // The kept word is the start of a word, and is what the page shows.
        let text = block_text(&ch.blocks[m.at.0 as usize]);
        let before = text.chars().take(m.at.1 as usize).last();
        assert!(before.is_none_or(char::is_whitespace));
    }
    assert!(inside_a_word > 0, "some page starts inside a cut word");
    for s in every_setting() {
        let to = pages(&mut fonts, &ch, &s, Lang::English);
        let starts: Vec<Pos> = to.iter().map(|p| p.start).collect();
        for p in &from {
            let m = Bookmark::new(&ch, 0, p.start, p.end);
            let now = &to[page_of(&starts, m.at)];
            assert!(m.on_page(0, now.start, now.end));
            // The word itself is on that page, not only its position.
            let shown = now.text_lines().iter().any(|l| {
                l.block == m.at.0
                    && l.spans.iter().any(|s| {
                        let n = s.text.chars().count() as u32;
                        // A drop initial is drawn apart from its word.
                        s.char <= m.at.1 && m.at.1 < s.char + n || s.char == m.at.1 + 1
                    })
            });
            assert!(shown, "{s:?}: {} is not on its page", m.words);
        }
        // Going there and back shows the page it started from.
        let first: Vec<Pos> = from.iter().map(|p| p.start).collect();
        for (i, p) in from.iter().enumerate() {
            let m = Bookmark::new(&ch, 0, p.start, p.end);
            assert_eq!(page_of(&first, m.at), i);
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
    assert!(m.label().ends_with('…'));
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
                text: t,
                highlights: &[(7, range)],
                ..PageInfo::default()
            };
            let (c, hits) = draw(&mut fonts, &p, &info);
            for (id, r) in &hits.highlights {
                assert_eq!(*id, 7);
                let i = (r.y as u32 + 1) * W + r.x as u32 + 1;
                assert_eq!(c.pixels[i as usize], HIGHLIGHT_GRAY);
                let (x, y) = r.centre();
                if (TOOLS_BAND..H as i32 - TOOLS_BAND).contains(&y) {
                    assert_eq!(hits.tap(x, y), Tap::Highlight(7));
                }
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
    let t = TextSettings::default();
    let p = &pages(&mut fonts, &ch, &t, Lang::English)[0];
    let info = |bottom_line, page_edge| PageInfo {
        text: TextSettings {
            bottom_line,
            page_edge,
            ..t
        },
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
    let (c, _) = draw(&mut fonts, p, &info(true, true));
    assert!(ink(&c, foot) > 500 && ink(&c, edge) > 5000);
    let (c, hits) = draw(&mut fonts, p, &info(false, false));
    assert_eq!((ink(&c, foot), ink(&c, edge)), (0, 0));
    // The ribbon and the tools stay when both are hidden.
    assert_eq!(hits.tap(1300, 40), Tap::Ribbon);
    assert_eq!(hits.tap(700, 1850), Tap::Tools);
    assert_eq!(hits.tap(200, 900), Tap::Previous);
    assert_eq!(hits.tap(900, 900), Tap::Next);
}

#[test]
fn undo_wins_over_the_tools_below_it() {
    let mut fonts = Fonts::new();
    let ch = chapter(1);
    let t = TextSettings::default();
    let p = &pages(&mut fonts, &ch, &t, Lang::English)[0];
    let info = PageInfo {
        undo: true,
        ..PageInfo::default()
    };
    let (_, hits) = draw(&mut fonts, p, &info);
    let r = hits.undo.unwrap();
    assert_eq!((r.x + r.w, r.y, r.h), (1360, 1724, 104));
    let (x, y) = r.centre();
    assert_eq!(hits.tap(x, y), Tap::Undo);
}

#[test]
fn minutes_and_shares_count_words() {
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
    assert_eq!(w.minutes_left(&ch, (2, 0)), 3);
    assert_eq!(w.minutes_left(&ch, (3, 0)), 1);
    assert_eq!(w.share(&ch, (2, 0)), 0.25);
    assert_eq!(w.share(&ch, (3, 0)), 1.0);
    assert_eq!(share_of_book(&[100, 300], 1, 0.5), 0.625);
    assert_eq!(share_of_book(&[], 0, 0.5), 0.0);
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
    let t = TextSettings::default();
    let dark = TextSettings {
        darker: true,
        page_edge: false,
        ..t
    };
    assert!(t.same_pages(&dark));
    assert!(!t.same_pages(&TextSettings {
        bottom_line: false,
        ..t
    }));
}

#[test]
fn the_quote_of_a_highlight_takes_at_most_four_lines() {
    let mut fonts = Fonts::new();
    assert_eq!(draw_quote(&mut fonts, None, 0, "One line."), 64);
    assert_eq!(draw_quote(&mut fonts, None, 0, &TEA.repeat(3)), 256);
}

#[test]
fn a_name_from_outside_the_text_looks_like_one_inside() {
    let mut fonts = Fonts::new();
    let t = TextSettings::default();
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
        (p.text_baselines(), draw(&mut fonts, &p, &info).0)
    };
    let (inside, a) = shot(&whole, "");
    let (outside, b) = shot(&short, "Chapter Seven");
    assert_eq!(inside[1..], outside[..]);
    let differ = a.pixels.iter().zip(&b.pixels).filter(|(a, b)| a != b);
    assert_eq!(differ.count(), 0);
}
