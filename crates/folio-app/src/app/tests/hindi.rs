//! Hindi and Marathi: an EPUB and a TXT with Devanagari titles and text,
//! built in the test. The titles must draw with the Devanagari font (no
//! missing-glyph boxes), and every cut or line break must fall between
//! clusters, never inside one.

use super::audit::write_epub_with;
use super::*;
use crate::kit::widgets::{fit_text, wrap};
use folio_layout::Face;

const HINDI_TITLE: &str = "क्षत्रिय प्यासा की पहली किताब";
const MARATHI_TITLE: &str = "शिवाजी महाराजांची गोष्ट";
const HINDI_BODY: &str = "क्षत्रिय प्यासा श्रृंखला त्र पृष्ठ ३ यह एक परीक्षण है, कि हर शब्द पूरा दिखे।";
const MARATHI_BODY: &str = "शिवाजी महाराज हे एक महान राजे होते. त्यांनी स्वराज्य स्थापन केले.";

/// Devanagari combining marks: vowel signs, the virama, nukta and the anusvara family.
fn is_mark(c: char) -> bool {
    matches!(c as u32,
        0x0900..=0x0903 | 0x093A..=0x094F | 0x0951..=0x0957 | 0x0962..=0x0963)
}

/// Checks that the lines break between clusters: no line starts with a
/// combining mark, and no line is cut right after a virama (a halant that
/// joins the next consonant).
fn assert_cluster_breaks(lines: &[String], what: &str) {
    for line in lines {
        let body = line.strip_suffix('…').unwrap_or(line);
        if let Some(first) = line.chars().next() {
            assert!(
                !is_mark(first),
                "{what}: a line starts with a mark: {line:?}"
            );
        }
        if line.ends_with('…') {
            assert!(
                !body.ends_with('\u{094D}'),
                "{what}: the cut is after a virama: {line:?}"
            );
        }
    }
}

/// A library with the Hindi EPUB and the Marathi TXT, opened from Home.
fn hindi_app() -> (TempDir, TestApp) {
    let (dir, mut app) = setup();
    let chapters: Vec<String> = (0..2)
        .map(|_| format!("<p>{}</p>", HINDI_BODY.repeat(30)))
        .collect();
    write_epub_with(&app.paths.books.join("hindi.epub"), HINDI_TITLE, &chapters);
    fs::write(
        app.paths.books.join("marathi.txt"),
        format!("{MARATHI_TITLE}\n\n{}", MARATHI_BODY.repeat(60)),
    )
    .unwrap();
    app.start().unwrap();
    (dir, app)
}

#[test]
fn the_hindi_title_has_no_missing_glyphs_in_the_devanagari_font() {
    let (_dir, mut app) = hindi_app();
    let rel = "hindi.epub";
    let title = app.book_metadata(rel).title;
    assert_eq!(title, HINDI_TITLE, "the title is read as Devanagari");
    assert_eq!(
        app.fonts.missing_glyphs(Face::SansBold, 26.0, &title),
        0,
        "no missing-glyph boxes in the Home title"
    );
    let title = app.book_metadata("marathi.txt").title;
    assert_eq!(app.fonts.missing_glyphs(Face::SansBold, 26.0, &title), 0);
}

#[test]
fn a_cut_title_never_splits_a_cluster_and_ends_with_an_ellipsis() {
    let (_dir, mut app) = hindi_app();
    for width in [40.0, 90.0, 160.0, 260.0] {
        let shown = fit_text(&mut app.fonts, Face::SansBold, 26.0, HINDI_TITLE, width);
        assert!(
            shown.ends_with('…') || shown == HINDI_TITLE,
            "{shown:?} at {width}"
        );
        let body = shown.strip_suffix('…').unwrap_or(&shown);
        // The kept text is a prefix of the title, and the next character of
        // the title is not a mark (the cut is between clusters).
        assert!(HINDI_TITLE.starts_with(body.trim_end()), "{shown:?}");
        let rest = &HINDI_TITLE[body.trim_end().len()..];
        if let Some(next) = rest.chars().next() {
            assert!(
                !is_mark(next) || rest.starts_with(' '),
                "the cut splits a cluster: {shown:?}"
            );
        }
        assert!(!body.ends_with('\u{094D}'), "cut after a virama: {shown:?}");
    }
}

#[test]
fn wrapped_titles_and_bodies_break_between_clusters() {
    let (_dir, mut app) = hindi_app();
    for max_w in [70.0f32, 130.0, 300.0] {
        for text in [HINDI_TITLE, MARATHI_TITLE, HINDI_BODY] {
            let lines = wrap(&mut app.fonts, Face::Serif, 26.0, text, max_w, 4);
            assert!(!lines.is_empty());
            assert!(lines.len() <= 4);
            assert_cluster_breaks(&lines, &format!("{text:?} at {max_w}"));
            for line in &lines {
                assert_eq!(
                    app.fonts.missing_glyphs(Face::Serif, 26.0, line),
                    0,
                    "no boxes in {line:?}"
                );
            }
        }
    }
}

#[test]
fn the_end_screen_title_shows_the_hindi_title_with_no_boxes() {
    let (_dir, mut app) = hindi_app();
    app.open_book("hindi.epub");
    // Read to the end: the last page of the last chapter, then the end screen.
    for _ in 0..2000 {
        if *app.screen() == Screen::EndOfBook {
            break;
        }
        app.on_gesture(next());
    }
    assert_eq!(*app.screen(), Screen::EndOfBook);
    assert_eq!(app.reader_title(), HINDI_TITLE);
    let lines = wrap(&mut app.fonts, Face::SansBold, 34.0, HINDI_TITLE, 500.0, 3);
    assert_cluster_breaks(&lines, "end title");
    for line in &lines {
        assert_eq!(app.fonts.missing_glyphs(Face::SansBold, 34.0, line), 0);
    }
}

#[test]
fn a_marathi_text_file_opens_and_its_text_has_no_boxes() {
    let (_dir, mut app) = hindi_app();
    tap_tile(&mut app, "marathi.txt");
    assert!(matches!(app.screen(), Screen::Reader), "the TXT opens");
    let r = app.reader.as_ref().unwrap();
    let mut text = String::new();
    for b in &r.chapter.blocks {
        if let folio_doc::Block::Paragraph(runs) = b {
            text.push_str(&folio_doc::runs_text(runs));
        }
    }
    assert!(
        text.contains("शिवाजी"),
        "the Marathi text is in the chapter"
    );
    assert_eq!(app.fonts.missing_glyphs(Face::Serif, 26.0, &text), 0);
    for _ in 0..3 {
        app.on_gesture(next());
    }
    assert!(matches!(app.screen(), Screen::Reader));
}

#[test]
fn a_hindi_epub_reads_to_the_end_in_landscape_too() {
    let (_dir, mut app) = hindi_app();
    app.toggle_orientation();
    app.open_book("hindi.epub");
    for _ in 0..3000 {
        if *app.screen() == Screen::EndOfBook {
            break;
        }
        app.on_gesture(next());
    }
    assert_eq!(*app.screen(), Screen::EndOfBook, "the Hindi book ends");
    assert!(app.display.last_frame().iter().any(|&p| p < 128));
}

#[test]
fn the_hindi_home_tile_and_menu_labels_are_drawn_without_panic() {
    let (_dir, mut app) = hindi_app();
    show_home(&mut app);
    assert!(app.display.last_frame().iter().any(|&p| p < 128));
    tap_tile(&mut app, "hindi.epub");
    open_menu(&mut app);
    assert!(app.display.last_frame().iter().any(|&p| p < 128));
}
