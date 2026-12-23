//! Home (SPEC "Home"): masthead, the open lead book, the marked quotes,
//! "Also reading", and the first-run state.
//!
//! Text comes in as strings. Titles longer than 44 characters take the
//! smaller headline; the title length is counted in chars.

use folio_layout::fonts::has_devanagari;
use folio_layout::{Canvas, Face, Fonts, GrayImage};

use super::{
    block, fit_line, hit, lines, measure, new_page, text, text_centre, text_mid, text_right,
    title_lines, without_brackets, Action, Hit, INK, RULE,
};
use crate::draw;
use crate::screens::home_book;

/// Paragraph of the lead book. `marks` are byte ranges `(start, end)` into
/// `text`; out-of-range or split marks are clamped to char boundaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paragraph {
    pub text: String,
    pub marks: Vec<(usize, usize)>,
}

/// The book that continues: shown as the lead with its open page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lead {
    pub title: String,
    pub author: String,
    /// e.g. "chapter seven".
    pub chapter: String,
    /// The text at the current page, from its first word.
    pub text: Vec<Paragraph>,
    /// For a PDF: its current and next page, drawn in place of text.
    pub images: Vec<GrayImage>,
    /// Picture of the current page: top of the left side, text after it.
    pub picture: Option<GrayImage>,
    /// Paragraph that starts the right side, if that is fixed.
    pub right_at: Option<usize>,
    /// Picture of the next page, for the right side.
    pub next: Option<GrayImage>,
}

/// A marked passage. `page_label` is shown as given ("page 9").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub text: String,
    pub page_label: String,
    pub target: Action,
}

/// One of the most recent other books. `index` is its library index.
#[derive(Debug, Clone, PartialEq)]
pub struct BookLine {
    pub index: usize,
    pub title: String,
    pub author: String,
    /// Read fraction; NaN and out-of-range values are clamped to 0..=1.
    pub progress: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HomeData {
    pub date: String,
    /// `None` means no book yet: the first-run page.
    pub lead: Option<Lead>,
    /// The last quotes made, newest first; only three are shown.
    pub marked: Vec<Quote>,
    /// The lead takes no pen marks (a PDF): its column holds "All notes"
    /// when `other_notes` says another book has some, else nothing.
    pub no_marks: bool,
    pub other_notes: bool,
    pub also: Vec<BookLine>,
    /// `also` are books not opened yet: "Next to read".
    pub also_new: bool,
    pub total_books: usize,
}

/// Shown when nothing is marked yet.
pub const NO_MARKS_HELP: &str = "Draw over any line with the pen, and it will be kept here.";
/// Shown on the first run.
pub const FIRST_RUN_HELP: &str = "Send it from your phone over Wi-Fi. Or copy an EPUB or PDF file into the books folder over USB, then tap Look again.";

pub fn draw(fonts: &mut Fonts, data: &HomeData) -> (Canvas, Vec<Hit>) {
    let mut c = new_page();
    let mut hits = Vec::new();
    masthead(fonts, &mut c, &mut hits, &data.date);
    match &data.lead {
        None => first_run(fonts, &mut c, &mut hits),
        Some(lead) => {
            lead_column(fonts, &mut c, &mut hits, lead);
            draw::rect_fill(&mut c, 920.0, 300.0, 2.0, 960.0, INK);
            if !data.no_marks {
                marked_column(fonts, &mut c, &mut hits, &data.marked);
            } else if data.other_notes {
                all_notes(fonts, &mut c, &mut hits);
            }
            also_reading(fonts, &mut c, &mut hits, data);
        }
    }
    (c, hits)
}

fn masthead(fonts: &mut Fonts, c: &mut Canvas, hits: &mut Vec<Hit>, date: &str) {
    // "Folio" with letter spacing -4 px: advance each letter, minus 4.
    let mut x = 60.0;
    for ch in "Folio".chars() {
        let s = ch.to_string();
        x += text(fonts, c, Face::SerifBold, 164.0, x, 30.0, 170.0, &s, INK) - 4.0;
    }
    let close_w = measure(fonts, Face::Serif, 38.0, "Close");
    text_mid(
        fonts,
        c,
        Face::Serif,
        38.0,
        1340.0 - close_w,
        134.0,
        "Close",
        INK,
    );
    hits.push(hit(1180, 74, 160, 120, Action::Close));
    draw::rect_fill(c, 64.0, 210.0, 1276.0, 5.0, INK);
    draw::rect_fill(c, 64.0, 220.0, 1276.0, 2.0, INK);
    text(fonts, c, Face::Serif, 28.0, 64.0, 230.0, 42.0, date, INK);
}

fn lead_column(fonts: &mut Fonts, c: &mut Canvas, hits: &mut Vec<Hit>, lead: &Lead) {
    // A bracketed end goes before the headline gets smaller or is cut.
    let bare = without_brackets(&lead.title);
    let title = if lead.title.chars().count() > 44 && bare.chars().count() <= 44 {
        bare
    } else {
        &lead.title
    };
    let chars = title.chars().count();
    let hindi = has_devanagari(&lead.title);
    let (px, lh, max) = if chars > 44 {
        (50.0, 62.0, 3)
    } else if hindi {
        (74.0, 100.0, 2)
    } else {
        (74.0, 88.0, 2)
    };
    let ls = title_lines(fonts, Face::SerifBold, px, title, 816.0, max);
    for (i, l) in ls.iter().enumerate() {
        text(
            fonts,
            c,
            Face::SerifBold,
            px,
            64.0,
            296.0 + i as f32 * lh,
            lh,
            l,
            INK,
        );
    }
    // The byline sits at 408 for short titles, 492 otherwise, and never
    // over a Hindi headline that runs to two lines.
    let head_bottom = 296.0 + ls.len() as f32 * lh;
    let by: f32 = if chars <= 20 { 408.0 } else { 492.0 };
    let by = by.max(head_bottom);
    let parts: Vec<&str> = [lead.author.as_str(), lead.chapter.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    let byline = parts.join(", ");
    if !byline.is_empty() {
        let s = fit_line(fonts, Face::SerifItalic, 36.0, &byline, 816.0);
        text(fonts, c, Face::SerifItalic, 36.0, 64.0, by, 52.0, &s, INK);
    }
    home_book::draw_pages(fonts, c, 64.0, 580.0, lead);
    home_book::images(c, 64, 580, &lead.images);
    hits.push(hit(64, 296, 816, 976, Action::ContinueBook));
}

fn marked_column(fonts: &mut Fonts, c: &mut Canvas, hits: &mut Vec<Hit>, marked: &[Quote]) {
    text(
        fonts,
        c,
        Face::SerifBold,
        52.0,
        956.0,
        292.0,
        70.0,
        "Marked",
        INK,
    );
    if marked.is_empty() {
        block(
            fonts,
            c,
            Face::Serif,
            32.0,
            956.0,
            384.0,
            48.0,
            384.0,
            6,
            NO_MARKS_HELP,
            INK,
        );
        return;
    }
    let mut y = 384.0;
    for q in marked.iter().take(3) {
        let ls = lines(fonts, Face::SerifItalic, 31.0, &q.text, 384.0, 4);
        for (i, l) in ls.iter().enumerate() {
            text(
                fonts,
                c,
                Face::SerifItalic,
                31.0,
                956.0,
                y + i as f32 * 44.0,
                44.0,
                l,
                INK,
            );
        }
        let page_top = y + ls.len() as f32 * 44.0;
        text(
            fonts,
            c,
            Face::Serif,
            26.0,
            956.0,
            page_top,
            42.0,
            &q.page_label,
            INK,
        );
        // A block is never shorter than 80 px, so its touch area is too.
        let h = (ls.len() as f32 * 44.0 + 42.0).max(80.0);
        hits.push(hit(956, y as i32, 384, h as i32, q.target.clone()));
        y += h + 34.0;
    }
    all_notes(fonts, c, hits);
}

fn all_notes(fonts: &mut Fonts, c: &mut Canvas, hits: &mut Vec<Hit>) {
    hits.push(hit(956, 1172, 384, 100, Action::AllNotes));
    text(
        fonts,
        c,
        Face::Serif,
        34.0,
        956.0,
        1172.0,
        100.0,
        "All notes",
        INK,
    );
}

fn also_reading(fonts: &mut Fonts, c: &mut Canvas, hits: &mut Vec<Hit>, data: &HomeData) {
    let (also, total) = (&data.also, data.total_books);
    draw::rect_fill(c, 64.0, 1300.0, 1276.0, 3.0, INK);
    let heading = match (also.is_empty(), data.also_new) {
        (true, _) => "",
        (_, true) => "Next to read",
        _ => "Also reading",
    };
    text(
        fonts,
        c,
        Face::SerifBold,
        52.0,
        64.0,
        1318.0,
        70.0,
        heading,
        INK,
    );
    const XS: [f32; 3] = [64.0, 502.0, 940.0];
    for (i, b) in also.iter().take(3).enumerate() {
        let x = XS[i];
        let w = if i == 2 { 400.0 } else { 376.0 };
        for (k, l) in title_lines(fonts, Face::SerifBold, 35.0, &b.title, w, 2)
            .iter()
            .enumerate()
        {
            text(
                fonts,
                c,
                Face::SerifBold,
                35.0,
                x,
                1404.0 + k as f32 * 50.0,
                50.0,
                l,
                INK,
            );
        }
        if !b.author.is_empty() {
            let au = fit_line(fonts, Face::SerifItalic, 31.0, &b.author, w);
            text(fonts, c, Face::SerifItalic, 31.0, x, 1522.0, 50.0, &au, INK);
        }
        let p = if b.progress.is_finite() {
            b.progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        draw::rect_fill(c, x, 1610.0, w, 2.0, RULE);
        draw::rect_fill(c, x, 1607.0, w * p, 8.0, INK);
        hits.push(hit(
            x as i32,
            1404,
            w as i32,
            250,
            Action::OpenBook(b.index),
        ));
        if i + 1 < also.len().min(3) {
            draw::rect_fill(c, XS[i + 1] - 32.0, 1412.0, 2.0, 236.0, INK);
        }
    }
    let label = if total == 1 {
        "All 1 book".to_string()
    } else {
        format!("All {total} books")
    };
    let face = Face::SerifItalic;
    hits.push(hit(64, 1706, 560, 110, Action::AllBooks));
    text(fonts, c, face, 44.0, 64.0, 1706.0, 110.0, &label, INK);
    hits.push(hit(780, 1706, 560, 110, Action::AddBooks));
    let add = "Add books";
    text_right(fonts, c, face, 44.0, 1340.0, 1706.0, 110.0, add, INK);
}

fn first_run(fonts: &mut Fonts, c: &mut Canvas, hits: &mut Vec<Hit>) {
    text(
        fonts,
        c,
        Face::SerifBold,
        76.0,
        64.0,
        330.0,
        88.0,
        "Your first book goes here",
        INK,
    );
    let help = lines(fonts, Face::Serif, 36.0, FIRST_RUN_HELP, 816.0, 4);
    for (i, line) in help.iter().enumerate() {
        // The folder's name is bold.
        let mut x = 64.0;
        let mut rest = line.as_str();
        while !rest.is_empty() {
            let at = rest
                .find("books folder")
                .filter(|_| !rest.starts_with("books folder"));
            let (part, face) = match at {
                Some(at) => (&rest[..at], Face::Serif),
                None if rest.starts_with("books folder") => (&rest[..5], Face::SerifBold),
                None => (rest, Face::Serif),
            };
            let top = 470.0 + i as f32 * 54.0;
            x += text(fonts, c, face, 36.0, x, top, 54.0, part, INK);
            rest = &rest[part.len()..];
        }
    }
    home_book::draw(fonts, c, 294.0, 720.0, &[]);
    let w = super::add::black_button(fonts, c, 64.0, 1480.0, "Add books");
    hits.push(hit(64, 1480, w as i32, 100, Action::AddBooks));
    // 30 px like the black button beside it (see `black_button`).
    let w = (measure(fonts, Face::SansBold, 30.0, "Look again") + 80.0).ceil();
    let x = 330.0;
    draw::rect_outline(c, x + 1.5, 1481.5, w - 3.0, 97.0, 3.0, INK);
    text_centre(
        fonts,
        c,
        Face::SansBold,
        30.0,
        x + w / 2.0,
        1480.0,
        100.0,
        "Look again",
        INK,
    );
    hits.push(hit(x as i32, 1480, w as i32, 100, Action::LookAgain));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::assert_hits;

    fn lead(title: &str) -> Lead {
        Lead {
            title: title.into(),
            author: "Lewis Carroll".into(),
            chapter: "chapter seven".into(),
            text: vec![Paragraph {
                text: "There was a table set out under a tree in front of the house, and the March Hare. ".repeat(6),
                marks: vec![(10, 40)],
            }],
            images: Vec::new(),
            picture: None,
            right_at: None,
            next: None,
        }
    }

    fn quote(n: usize) -> Quote {
        Quote {
            text: format!("“Why is a raven like a writing-desk?” {n}").repeat(3),
            page_label: format!("page {n}"),
            target: Action::GoTo {
                spine: 0,
                block: 0,
                ch: n,
            },
        }
    }

    fn data(lead: Option<Lead>, marked: Vec<Quote>) -> HomeData {
        HomeData {
            date: "Wednesday, 23 December 2026".into(),
            lead,
            marked,
            no_marks: false,
            other_notes: false,
            also_new: false,
            also: vec![
                BookLine {
                    index: 1,
                    title: "Pride and Prejudice".into(),
                    author: "Jane Austen".into(),
                    progress: 0.4,
                },
                BookLine {
                    index: 2,
                    title: "Moby-Dick".into(),
                    author: "Herman Melville".into(),
                    progress: f32::NAN,
                },
                BookLine {
                    index: 3,
                    title: "खिड़की की रोशनी".into(),
                    author: "फ़ोलियो".into(),
                    progress: 2.0,
                },
            ],
            total_books: 24,
        }
    }

    #[test]
    fn main_state_hits_are_valid() {
        let (_, hits) = draw(
            &mut Fonts::new(),
            &data(
                Some(lead("Alice’s Adventures in Wonderland")),
                vec![quote(1), quote(2), quote(3)],
            ),
        );
        assert_hits(&hits);
        assert!(hits.iter().any(|h| h.action == Action::AllBooks));
        assert!(hits.iter().any(|h| h.action == Action::OpenBook(3)));
    }

    #[test]
    fn hindi_long_title_and_no_marks_states() {
        let mut f = Fonts::new();
        let hindi = "खिड़की की रोशनी और एक बहुत लंबा शीर्षक जो दो पंक्तियों से ज़्यादा होगा";
        let (_, h1) = draw(&mut f, &data(Some(lead(hindi)), vec![quote(1)]));
        assert_hits(&h1);
        let long = "The Life and Strange Surprizing Adventures of Robinson Crusoe, Mariner";
        let (_, h2) = draw(&mut f, &data(Some(lead(long)), vec![]));
        assert_hits(&h2);
        // No marks: no "All notes" touch area.
        assert!(!h2.iter().any(|h| h.action == Action::AllNotes));
    }

    #[test]
    fn a_pdf_lead_has_all_notes_only_when_there_are_some() {
        let mut f = Fonts::new();
        let mut d = data(Some(lead("Tide Table")), vec![]);
        d.no_marks = true;
        for some in [false, true] {
            d.other_notes = some;
            let (c, hits) = draw(&mut f, &d);
            assert_eq!(hits.iter().any(|h| h.action == Action::AllNotes), some);
            let help = (290..1100).any(|y| {
                let row = y * 1404;
                c.pixels[row + 930..row + 1400].iter().any(|&p| p < 255)
            });
            assert!(!help, "no heading and no pen help");
        }
    }

    #[test]
    fn first_run_has_two_buttons() {
        let (_, hits) = draw(&mut Fonts::new(), &data(None, vec![]));
        assert_hits(&hits);
        let find = |a: Action| hits.iter().find(|h| h.action == a).map(|h| h.rect);
        assert_eq!(hits.len(), 3);
        assert_eq!(find(Action::AddBooks).map(|r| r.x), Some(64));
        assert_eq!(find(Action::LookAgain).map(|r| r.x), Some(330));
    }

    #[test]
    fn empty_and_degenerate_input_does_not_panic() {
        let mut f = Fonts::new();
        let mut d = data(Some(lead("")), vec![quote(1), quote(2), quote(3), quote(4)]);
        d.also.clear();
        d.total_books = 0;
        if let Some(l) = d.lead.as_mut() {
            l.author.clear();
            l.chapter.clear();
            l.text = vec![Paragraph {
                text: String::new(),
                marks: vec![(0, usize::MAX), (9, 2)],
            }];
        }
        let (_, hits) = draw(&mut f, &d);
        assert_hits(&hits);
        let (_, _) = draw(&mut f, &data(Some(lead(&"x".repeat(3000))), vec![]));
    }
}
