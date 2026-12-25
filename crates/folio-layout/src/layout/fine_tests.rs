use super::*;

fn settings() -> Settings {
    Settings {
        size_px: 34.0,
        margin_px: 104,
        top_px: 124,
        bottom_px: 1872 - 124 - 1600,
        width: 1404,
        height: 1872,
        family: Family::Book,
        roomy: false,
        justify: true,
    }
}

fn fine_on() -> Fine {
    Fine {
        line_px: 50.0,
        deva_line_px: 55.0,
        hyphenate: true,
        para_gap_px: 0.0,
        dark: false,
    }
}

fn style(f: Fine) -> PageStyle {
    PageStyle {
        opening_title_scale: 1.0,
        fine: Some(f),
        ..PageStyle::default()
    }
}

fn para(t: &str) -> Block {
    Block::Paragraph(vec![Run::plain(t)])
}

fn head(t: &str) -> Block {
    Block::Heading {
        level: 2,
        text: vec![Run::plain(t)],
    }
}

fn chapter(blocks: Vec<Block>) -> Chapter {
    Chapter {
        blocks,
        ..Chapter::default()
    }
}

fn page_at(ch: &Chapter, at: Pos, f: Fine) -> Page {
    let s = settings();
    paginate_from_styled(&mut Fonts::new(), &s, ch, at, &mut NoImages, style(f))
}

/// Every page start of the chapter.
fn starts(ch: &Chapter, f: Fine) -> Vec<Pos> {
    let (s, mut fonts, mut cache) = (settings(), Fonts::new(), PageCache::new());
    let mut out = vec![(0, 0)];
    loop {
        let at = out[out.len() - 1];
        let p = paginate_cached_styled(&mut fonts, &s, ch, at, &mut NoImages, &mut cache, style(f));
        if p.at_chapter_end {
            return out;
        }
        assert!(p.end > p.start, "no progress at {at:?}");
        out.push(p.end);
    }
}

/// The text drawn on each line, hyphens too.
fn drawn(p: &Page) -> Vec<String> {
    p.lines
        .iter()
        .map(|(_, l)| {
            let mut words: Vec<(f32, &str)> = l
                .ops
                .iter()
                .filter_map(|o| match o {
                    Op::Text { x, text, .. } => Some((*x, text.as_str())),
                    _ => None,
                })
                .collect();
            words.sort_by(|a, b| a.0.total_cmp(&b.0));
            words.iter().map(|w| w.1).collect::<Vec<_>>().join(" ")
        })
        .collect()
}

const TEA: &str = "There was a table set out under a tree in front of the house, and the \
March Hare and the Hatter were having tea at it: a Dormouse was sitting between them, fast \
asleep, and the other two were using it as a cushion, resting their elbows on it, and talking \
over its head. “Very uncomfortable for the Dormouse,” thought Alice; “only, as it’s asleep, I \
suppose it doesn’t mind.”";

#[test]
fn chapter_opening_matches_the_prototype() {
    let ch = chapter(vec![
        head("Chapter Seven"),
        head("A Mad Tea-Party"),
        para(TEA),
    ]);
    let p = page_at(&ch, (0, 0), fine_on());
    let lines = p.text_lines();
    let base = p.text_baselines();
    // Label, title, then the six lines the prototype has, 50 px apart.
    assert_eq!(lines.len(), 8);
    assert_eq!((base[0], base[1]), (249.0, 325.0));
    let body: Vec<f32> = (0..6).map(|i| 426.0 + 50.0 * i as f32).collect();
    assert_eq!(base[2..], body);
    assert_eq!(lines[0].spans[0].size, LABEL_PX);
    assert_eq!(lines[1].spans[0].size, 61.0);
    let text = drawn(&p);
    assert!(text[2].starts_with("T here was"), "{}", text[2]);
    assert!(text[4].ends_with("were us -"), "{}", text[4]);
    assert!(text[5].starts_with("ing it as"), "{}", text[5]);
    // Three lines stand beside the initial, the fourth does not.
    let left: Vec<f32> = lines[2..].iter().map(|l| l.spans[0].x).collect();
    assert!(left[0] > 220.0 && left[0] == left[1] && left[1] == left[2]);
    assert_eq!(left[3], 104.0);
    // The counted text starts after the initial's own char.
    assert_eq!(lines[2].spans[0].char, 1);
}

#[test]
fn even_lines_end_at_the_right_edge_in_every_script_and_size() {
    let hindi = "रमजान के पूरे तीस रोजों के बाद आज ईद आयी है। कितना मनोहर, कितना सुहावना \
                 प्रभात है। वृक्षों पर कुछ अजीब हरियाली है, खेतों में कुछ अजीब रौनक है।";
    for text in [TEA, hindi] {
        for (size, family) in [(28.0, Family::Clear), (60.0, Family::Kids)] {
            let s = Settings {
                size_px: size,
                family,
                ..settings()
            };
            let ch = chapter(vec![head("x"), para("y"), para(text)]);
            let p = paginate_from_styled(
                &mut Fonts::new(),
                &s,
                &ch,
                (0, 0),
                &mut NoImages,
                style(fine_on()),
            );
            let lines: Vec<_> = p
                .text_lines()
                .into_iter()
                .filter(|l| l.block == 2)
                .collect();
            assert!(lines.len() > 1);
            for l in &lines[..lines.len() - 1] {
                let end = l.spans.last().unwrap().end_x;
                assert!((end - 1300.0).abs() < 0.5, "{size} {family:?}: {end}");
            }
        }
    }
}

#[test]
fn ragged_text_and_devanagari_get_no_hyphens() {
    let ragged = Settings {
        justify: false,
        ..settings()
    };
    let hindi = "मनोहर सुहावना प्रभात वृक्षों हरियाली रौनक आसमान लालिमा ".repeat(20);
    for (s, text) in [(ragged, TEA), (settings(), hindi.as_str())] {
        let ch = chapter(vec![para("a"), para(text)]);
        let p = paginate_from_styled(
            &mut Fonts::new(),
            &s,
            &ch,
            (0, 0),
            &mut NoImages,
            style(fine_on()),
        );
        assert!(drawn(&p).iter().all(|l| !l.ends_with('-')));
    }
}

#[test]
fn soft_hyphens_are_cuts_and_never_drawn() {
    let word = "incom\u{ad}pre\u{ad}hen\u{ad}si\u{ad}bil\u{ad}ities ";
    let ch = chapter(vec![para("a"), para(&word.repeat(12))]);
    for justify in [true, false] {
        // Three words and a half on a line.
        let s = Settings {
            size_px: 30.0,
            justify,
            ..settings()
        };
        let mut f = fine_on();
        f.hyphenate = false;
        let p = paginate_from_styled(&mut Fonts::new(), &s, &ch, (0, 0), &mut NoImages, style(f));
        let text = drawn(&p);
        assert!(text.iter().all(|l| !l.contains('\u{ad}')));
        assert!(text.iter().any(|l| l.ends_with('-')), "{text:?}");
        // Positions still count them, so nothing moves in stored places.
        let last = p.text_lines().pop().unwrap().spans.pop().unwrap();
        let end = last.char as usize + last.text.chars().count();
        assert_eq!(end, word.repeat(12).trim_end().chars().count());
    }
}

#[test]
fn words_are_cut_where_the_patterns_allow() {
    let cuts = |w: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut a = 0;
        for e in word_cuts(w, 0, w.len(), true) {
            out.push(w[a..e].to_string());
            a = e;
        }
        out.push(w[a..].to_string());
        out
    };
    assert_eq!(cuts("using"), ["us", "ing"]);
    assert_eq!(cuts("“without"), ["“with", "out"]);
    assert_eq!(cuts("asleep."), ["asleep."]);
    assert_eq!(cuts("sitting."), ["sit", "ting."]);
    assert_eq!(cuts("waistcoat-"), ["waist", "coat-"]);
    assert_eq!(cuts("very"), ["very"]);
    assert_eq!(cuts("“Longitude"), ["“Longitude"]);
    assert_eq!(cuts("मनोहर"), ["मनोहर"]);
    assert_eq!(cuts("don’t"), ["don’t"]);
}

#[test]
fn a_page_long_word_is_not_searched_for_hyphens() {
    let word = "hyphenation".repeat(WORD_MAX);
    assert_eq!(word_cuts(&word, 0, word.len(), true), []);
    assert!(!word_cuts(&word, 0, 40, true).is_empty());
}

#[test]
fn pages_do_not_part_one_line_from_its_paragraph() {
    // Paragraphs of 1 to 7 lines, so breaks fall everywhere. Only three
    // lines may be parted 2 and 1.
    let blocks: Vec<Block> = (0..120)
        .map(|i| para(&"the cat sat on the mat and looked at ".repeat(1 + 2 * (i * 5 % 7))))
        .collect();
    let ch = chapter(blocks);
    let all = starts(&ch, fine_on());
    assert!(all.len() > 8);
    for w in all.windows(2) {
        let p = page_at(&ch, w[0], fine_on());
        assert_eq!(p.end, w[1]);
        let last = p.lines.last().unwrap().1.block;
        let n = p.lines.iter().filter(|l| l.1.block == last).count();
        if w[1].1 > 0 {
            assert!(n >= 2, "one line of block {last} at the foot");
            let next = page_at(&ch, w[1], fine_on());
            let m = next.lines.iter().filter(|l| l.1.block == w[1].0).count();
            assert!(m >= 2 || n == 2, "one line of block {last} at the head");
        }
    }
}

#[test]
fn a_heading_goes_to_the_next_page_with_its_text() {
    for n in 24..34 {
        let mut blocks: Vec<Block> = (0..n).map(|_| para("One short line.")).collect();
        blocks.push(Block::Heading {
            level: 3,
            text: vec![Run::plain("A heading")],
        });
        blocks.push(para(TEA));
        blocks.push(para(TEA));
        let ch = chapter(blocks);
        let p = page_at(&ch, (0, 0), fine_on());
        assert_ne!(p.end, (n + 1, 0), "{n} lines, then a lone heading");
        assert!(p.lines.last().unwrap().1.block != n);
    }
}

#[test]
fn verse_is_italic_set_in_and_has_air() {
    let poem = "“You are old, Father William,” the young man said,\n“And your hair has become \
                very white;";
    let ch = chapter(vec![head("x"), para("Before."), para(poem), para("After.")]);
    let p = page_at(&ch, (0, 0), fine_on());
    let (lines, base) = (p.text_lines(), p.text_baselines());
    let verse: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].block == 2).collect();
    assert_eq!(verse.len(), 2);
    let v = &lines[verse[0]];
    assert_eq!(v.spans[0].face, Face::SerifItalic);
    assert!((v.spans[0].x - (104.0 + 2.4 * 34.0)).abs() < 0.1);
    assert_eq!(base[verse[0]] - base[verse[0] - 1], 63.0); // 50 and a quarter, rounded
    assert_eq!(base[verse[1] + 1] - base[verse[1]], 62.0);
}

#[test]
fn space_between_paragraphs_replaces_the_indent() {
    let ch = chapter(vec![head("x"), para("One."), para("Two."), para("Three.")]);
    let mut f = fine_on();
    let x = |p: &Page, b: u32| {
        let l = p.text_lines().into_iter().find(|l| l.block == b).unwrap();
        (l.spans[0].x, l.y_top)
    };
    let p = page_at(&ch, (0, 0), f);
    assert_eq!((x(&p, 1).0, x(&p, 2).0), (104.0, 150.0));
    assert_eq!(x(&p, 2).1 - x(&p, 1).1, 50.0);
    f.para_gap_px = 30.0;
    let p = page_at(&ch, (0, 0), f);
    assert_eq!(x(&p, 2).0, 104.0);
    assert_eq!(x(&p, 2).1 - x(&p, 1).1, 80.0);
}

#[test]
fn hindi_opens_with_a_large_first_word() {
    let ch = chapter(vec![
        head("ईदगाह"),
        head("भाग १"),
        para("रमजान के पूरे तीस रोजों के बाद"),
    ]);
    let p = page_at(&ch, (0, 0), fine_on());
    let l = p.text_lines().into_iter().find(|l| l.block == 2).unwrap();
    assert_eq!(l.height, 55.0);
    assert_eq!(l.spans[0].text, "रमजान");
    assert_eq!(l.spans[0].size, 34.0 * 1.6);
    assert_eq!(l.spans[0].face, Face::SerifBold);
    assert_eq!((l.spans[1].size, l.spans[1].char), (34.0, 6));
}

#[test]
fn one_heading_is_split_into_label_and_title() {
    let n = |s: &str| label_len(s);
    assert_eq!(n("CHAPTER I. Down the Rabbit-Hole"), 11);
    assert_eq!(n("CHAPTER I.\nDown the Rabbit-Hole"), 11);
    assert_eq!(n("Chapter 5: Rules"), 11);
    assert_eq!(n("Down the Rabbit-Hole"), 0);
    assert_eq!(n("Chapter 5"), 0);
    assert_eq!(n("Part of the Way"), 0);
    let ch = chapter(vec![
        head("CHAPTER I.\nDown the Rabbit-Hole"),
        para("Text."),
    ]);
    let p = page_at(&ch, (0, 0), fine_on());
    let l = p.text_lines();
    assert_eq!((l[0].spans[0].size, l[1].spans[0].size), (28.0, 61.0));
    assert_eq!(l[1].spans[0].char, 11);
    // One heading or two: the same page.
    let same = chapter(vec![
        head("CHAPTER I."),
        head("Down the Rabbit-Hole"),
        para("Text."),
    ]);
    let q = page_at(&same, (0, 0), fine_on());
    assert_eq!(p.text_baselines(), q.text_baselines());
}

#[test]
fn stars_and_rules_part_scenes() {
    for mid in [para("* * *"), Block::Rule] {
        let ch = chapter(vec![head("x"), para("One."), mid, para("Two.")]);
        let p = page_at(&ch, (0, 0), fine_on());
        assert_eq!(drawn(&p)[2], "* * *");
        let two = p.text_lines().pop().unwrap();
        assert_eq!(two.spans[0].x, 104.0, "no indent after a break");
    }
}

#[test]
fn darker_text_has_the_same_places_and_more_ink() {
    let ch = chapter(vec![head("x"), para(TEA)]);
    let mut dark = fine_on();
    dark.dark = true;
    let (a, b) = (page_at(&ch, (0, 0), fine_on()), page_at(&ch, (0, 0), dark));
    assert_eq!(a.text_lines(), b.text_lines());
    let ink = |p: &Page| -> u64 {
        let mut c = Canvas::new(1404, 1872);
        render(&mut Fonts::new(), p, &mut c);
        c.pixels.iter().map(|&v| 255 - u64::from(v)).sum()
    };
    let (light, bold) = (ink(&a), ink(&b));
    assert!(
        bold > light * 110 / 100 && bold < light * 160 / 100,
        "{light} {bold}"
    );
}

#[test]
fn any_text_is_laid_out_whole_and_never_stalls() {
    let long = "x".repeat(4000);
    let ch = chapter(vec![
        para(""),
        para("\n\n"),
        para(&long),
        para("\u{ad}\u{ad} \u{ad}"),
        para("   "),
        Block::Quote(vec![para("a\nb"), para("c\nd")]),
        Block::List {
            ordered: true,
            start: 1,
            items: vec![vec![para(TEA)], vec![], vec![para("two")]],
        },
        Block::Table {
            rows: vec![vec![vec![Run::plain("a")], vec![Run::plain("b")]]],
        },
        Block::Code("fn main() {\n\n}".into()),
        Block::Rule,
    ]);
    for size in [28.0, 60.0] {
        let s = Settings {
            size_px: size,
            width: 300,
            height: 260,
            margin_px: 20,
            top_px: 10,
            bottom_px: 10,
            ..settings()
        };
        let (mut fonts, mut at, mut pages) = (Fonts::new(), (0, 0), 0);
        let mut xs = 0;
        loop {
            let st = style(fine_on());
            let p = paginate_from_styled(&mut fonts, &s, &ch, at, &mut NoImages, st);
            xs += drawn(&p).join("").matches('x').count();
            pages += 1;
            if p.at_chapter_end {
                break;
            }
            assert!(p.end > p.start && pages < 2000, "stalled at {at:?}");
            at = p.end;
        }
        assert_eq!(xs, 4000);
    }
}
