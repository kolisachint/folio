//! Writes every v2 screen state as a PNG with sample data.
//!
//! `cargo run -p folio-remarkable --example screens -- /tmp/rm-screens-v2`
//!
//! The folder is created if needed. Files are named `<screen>-<state>.png`.

use std::path::Path;

use folio_doc::{Block, Chapter as DocChapter, Run};
use folio_layout::{paginate_from_styled, Canvas, Fonts, GrayImage, NoImages};
use folio_remarkable::screens::books::{self, BookRow, BooksData, Sort};
use folio_remarkable::screens::contents::{self, Chapter, ContentsData, Mark};
use folio_remarkable::screens::home::{self, BookLine, HomeData, Lead};
use folio_remarkable::screens::notes::{self, NoteEntry, NotesData};
use folio_remarkable::screens::{Action, Hit};

/// A stand-in cover: a smooth diagonal gradient, so scaling shows.
fn cover(w: u32, h: u32, seed: u8) -> Option<GrayImage> {
    Some(GrayImage {
        w,
        h,
        pixels: (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let v = (x * 180 / w.max(1) + y * 120 / h.max(1)) as i32;
                ((v + seed as i32) % 211 + 30) as u8
            })
            .collect(),
    })
}

fn lead(title: &str, author: &str) -> Lead {
    Lead {
        title: title.into(),
        author: author.into(),
        place: "Chapter Seven, page 8".into(),
        progress: 0.74,
        cover: cover(500, 700, 40),
    }
}

fn also() -> Vec<BookLine> {
    vec![
        BookLine {
            index: 1,
            title: "Pride and Prejudice".into(),
            author: "Jane Austen".into(),
            progress: 0.4,
            cover: cover(400, 600, 90),
        },
        BookLine {
            index: 2,
            title: "Moby-Dick".into(),
            author: "Herman Melville".into(),
            progress: 0.38,
            cover: cover(900, 500, 140),
        },
        BookLine {
            index: 3,
            title: "खिड़की की रोशनी".into(),
            author: "फ़ोलियो की कहानी".into(),
            progress: 0.0,
            cover: None,
        },
        BookLine {
            index: 4,
            title: "पंचतंत्र".into(),
            author: "".into(),
            progress: 0.0,
            cover: cover(300, 300, 200),
        },
        BookLine {
            index: 5,
            title: "Emma".into(),
            author: "Jane Austen".into(),
            progress: 0.0,
            cover: cover(500, 750, 20),
        },
    ]
}

fn home_data(lead: Option<Lead>, morning: bool) -> HomeData {
    HomeData {
        morning,
        lead,
        also: also(),
        total_books: 24,
    }
}

fn chapters(n: usize, names: &[&str]) -> Vec<Chapter> {
    (0..n)
        .map(|i| Chapter {
            name: names
                .get(i)
                .map_or_else(|| format!("Chapter {}", i + 1), |s| s.to_string()),
            page: Some(i as u32 + 1),
            start: i as u64 * 4000,
            words: 4000,
            target: Action::GoTo {
                spine: 0,
                block: i,
                ch: i,
            },
        })
        .collect()
}

const ALICE: [&str; 12] = [
    "Down the Rabbit-Hole",
    "The Pool of Tears",
    "A Caucus-Race and a Long Tale",
    "The Rabbit Sends in a Little Bill",
    "Advice from a Caterpillar",
    "Pig and Pepper",
    "A Mad Tea-Party",
    "The Queen’s Croquet-Ground",
    "The Mock Turtle’s Story",
    "The Lobster Quadrille",
    "Who Stole the Tarts?",
    "Alice’s Evidence",
];

fn contents_data(n: usize, current: usize, names: &[&str], marks: Vec<Mark>) -> ContentsData {
    ContentsData {
        title: "Alice’s Adventures in Wonderland".into(),
        chapters: chapters(n, names),
        current,
        word: current as u64 * 4000 + 1500,
        marks,
        page: contents::page_of(current),
    }
}

fn notes_entries() -> Vec<NoteEntry> {
    let e = |ch: &str, q: &str, note: &str, page: u32| NoteEntry {
        chapter: ch.into(),
        quote: q.into(),
        note: note.into(),
        page: Some(page),
        target: Action::GoTo {
            spine: 0,
            block: 0,
            ch: page as usize,
        },
    };
    vec![
        e(
            "Down the Rabbit-Hole",
            "“and what is the use of a book,” thought Alice “without pictures or conversations?”",
            "",
            1,
        ),
        e(
            "The Pool of Tears",
            "Who in the world am I? Ah, that’s the great puzzle!”",
            "",
            3,
        ),
        e(
            "Pig and Pepper",
            "“Then it doesn’t matter which way you go,” said the Cat.",
            "Good line for the essay",
            7,
        ),
        e(
            "A Mad Tea-Party",
            "“There’s plenty of room!” said Alice indignantly,",
            "",
            8,
        ),
        e(
            "A Mad Tea-Party",
            "“Why is a raven like a writing-desk?”",
            "No answer is ever given.",
            9,
        ),
    ]
}

fn save(dir: &Path, name: &str, (c, hits): (Canvas, Vec<Hit>)) -> std::io::Result<()> {
    let img = image::GrayImage::from_raw(c.width, c.height, c.pixels).expect("canvas size");
    img.save(dir.join(format!("{name}.png")))
        .map_err(std::io::Error::other)?;
    println!("{name}: {} touch areas", hits.len());
    Ok(())
}

fn main() -> std::io::Result<()> {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "rm-screens".into());
    let dir = Path::new(&dir);
    std::fs::create_dir_all(dir)?;
    let mut f = Fonts::new();
    let alice = "Alice’s Adventures in Wonderland";

    let main_lead = lead(alice, "Lewis Carroll");
    save(
        dir,
        "home-night",
        home::draw(&mut f, &home_data(Some(main_lead.clone()), false)),
    )?;
    save(
        dir,
        "home-morning",
        home::draw(&mut f, &home_data(Some(main_lead.clone()), true)),
    )?;
    let hindi = lead("गोदान", "प्रेमचंद");
    save(
        dir,
        "home-hindi",
        home::draw(&mut f, &home_data(Some(hindi), true)),
    )?;
    let long = "Professional Cloud Architect Google Cloud Certification Guide";
    let mut long_lead = lead(long, "Konrad Clapa");
    long_lead.cover = None;
    long_lead.place = "Chapter 2, page 61".into();
    long_lead.progress = 0.12;
    save(
        dir,
        "home-long-nocover",
        home::draw(&mut f, &home_data(Some(long_lead), false)),
    )?;
    let mut wide = lead("Bheema the Sleepyhead", "");
    wide.cover = cover(1400, 950, 180);
    wide.place = "Page 3 of 14".into();
    wide.progress = 0.22;
    let mut wide_data = home_data(Some(wide), true);
    wide_data.also.truncate(4);
    save(dir, "home-wide", home::draw(&mut f, &wide_data))?;
    let mut one = lead("हिंदी की कहानियाँ", "");
    one.cover = None;
    one.place = "page 1".into();
    one.progress = 0.03;
    let mut one_data = home_data(Some(one), false);
    one_data.also.clear();
    one_data.total_books = 1;
    save(dir, "home-one-book", home::draw(&mut f, &one_data))?;
    let mut first = home_data(None, false);
    first.also.clear();
    first.total_books = 0;
    save(dir, "home-first-run", home::draw(&mut f, &first))?;

    let rows: Vec<BookRow> = [
        ("Alice’s Adventures in Wonderland", "Lewis Carroll", "71%"),
        ("Pride and Prejudice", "Jane Austen", "40%"),
        ("Moby-Dick", "Herman Melville", "38%"),
        ("खिड़की की रोशनी", "फ़ोलियो की कहानी", "New"),
        ("The Time Machine", "H. G. Wells", "New"),
        (
            "The Life and Strange Surprizing Adventures of Robinson Crusoe",
            "Daniel Defoe",
            "New",
        ),
        ("Reading a Tide Table", "PDF, 3 pages", "page 1 of 3"),
        ("गोदान", "प्रेमचंद", "New"),
        ("Emma", "Jane Austen", "New"),
        ("Walden", "Henry David Thoreau", "New"),
        ("निर्मला", "प्रेमचंद", "New"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (t, a, s))| BookRow {
        index: i,
        title: t.into(),
        author: a.into(),
        status: s.into(),
        shelf: None,
    })
    .collect();
    let page = |sort, rows: Vec<BookRow>, page, pages| BooksData {
        title: "All books".into(),
        in_shelf: false,
        sort,
        rows,
        page,
        pages,
    };
    save(
        dir,
        "books-recent",
        books::draw(&mut f, &page(Sort::Recent, rows.clone(), 0, 3)),
    )?;
    save(
        dir,
        "books-title",
        books::draw(&mut f, &page(Sort::Title, rows.clone(), 0, 3)),
    )?;
    save(
        dir,
        "books-author",
        books::draw(&mut f, &page(Sort::Author, rows.clone(), 1, 3)),
    )?;
    save(
        dir,
        "books-empty",
        books::draw(&mut f, &page(Sort::Recent, vec![], 0, 1)),
    )?;

    // Shelves first: English, Hindi and Marathi folders with the
    // shelves inside them, then the loose books; and one shelf open
    // (Home, Back, Add books in the strip).
    let shelf_row = |index, name: &str, inside: &str, count: usize| BookRow {
        index,
        title: name.into(),
        author: inside.into(),
        status: String::new(),
        shelf: Some(count),
    };
    let shelf_books = vec![
        shelf_row(0, "English", "Classics, Picture Books", 26),
        shelf_row(1, "Hindi", "Stories, Picture Books", 41),
        shelf_row(2, "मराठी", "गोष्टी, कविता", 17),
        BookRow {
            index: 3,
            title: "Emma".into(),
            author: "Jane Austen".into(),
            status: "New".into(),
            shelf: None,
        },
    ];
    save(
        dir,
        "books-shelves",
        books::draw(
            &mut f,
            &BooksData {
                title: "All books".into(),
                in_shelf: false,
                sort: Sort::Recent,
                rows: shelf_books,
                page: 0,
                pages: 1,
            },
        ),
    )?;
    let open_shelf = vec![
        shelf_row(0, "Picture Books", "", 9),
        BookRow {
            index: 1,
            title: "पंचतंत्र".into(),
            author: "प्रेमचंद".into(),
            status: "40%".into(),
            shelf: None,
        },
        BookRow {
            index: 2,
            title: "ईदगाह".into(),
            author: "प्रेमचंद".into(),
            status: "New".into(),
            shelf: None,
        },
    ];
    save(
        dir,
        "books-shelf-open",
        books::draw(
            &mut f,
            &BooksData {
                title: "Hindi, Stories".into(),
                in_shelf: true,
                sort: Sort::Recent,
                rows: open_shelf,
                page: 0,
                pages: 1,
            },
        ),
    )?;

    let mark = |c, t| Mark { chapter: c, t };
    let marks = vec![mark(1, 0.5), mark(4, 0.3), mark(6, 0.7)];
    save(
        dir,
        "contents-three-hindi",
        contents::draw(
            &mut f,
            &contents_data(
                3,
                1,
                &["गोदान का पहला अध्याय", "दूसरा अध्याय", "तीसरा"],
                marks.clone(),
            ),
        ),
    )?;
    save(
        dir,
        "contents-twelve",
        contents::draw(&mut f, &contents_data(12, 6, &ALICE, marks.clone())),
    )?;
    save(
        dir,
        "contents-sixty",
        contents::draw(&mut f, &contents_data(60, 0, &ALICE, vec![mark(0, 0.4)])),
    )?;
    save(
        dir,
        "contents-sixty-last",
        contents::draw(&mut f, &contents_data(60, 59, &ALICE, marks)),
    )?;

    save(
        dir,
        "notes-main",
        notes::draw(
            &mut f,
            &NotesData {
                title: alice.into(),
                total: 5,
                entries: notes_entries(),
                page: 0,
                pages: 1,
            },
        ),
    )?;
    save(
        dir,
        "notes-none",
        notes::draw(
            &mut f,
            &NotesData {
                title: alice.into(),
                total: 0,
                entries: vec![],
                page: 0,
                pages: 0,
            },
        ),
    )?;
    let hindi_notes = vec![NoteEntry {
        chapter: "गोदान का पहला अध्याय".into(),
        quote: "खिड़की की रोशनी में एक लड़की बैठी थी और वह पुरानी किताब पढ़ रही थी।".into(),
        note: "नोट".into(),
        page: Some(2),
        target: Action::GoTo {
            spine: 0,
            block: 0,
            ch: 0,
        },
    }];
    save(
        dir,
        "notes-hindi",
        notes::draw(
            &mut f,
            &NotesData {
                title: "गोदान".into(),
                total: 1,
                entries: hindi_notes,
                page: 0,
                pages: 1,
            },
        ),
    )?;
    // PDF: fit, zoomed with the page map, and the pinch bubble
    // over the zoomed page. Uses the shared three-page fixture.
    {
        use folio_remarkable::book::Book;
        use folio_remarkable::pdf_reader::{draw_zoom_bubble, PdfReader};
        use folio_remarkable::state::Place;
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../folio-app/tests/fixtures/three-page.pdf");
        let tmp = std::env::temp_dir().join("folio-rm-example-pdf");
        std::fs::create_dir_all(&tmp)?;
        std::fs::copy(&fixture, tmp.join("doc.pdf"))?;
        let book = Book::open_safe(&tmp, "doc.pdf").expect("fixture PDF opens");
        let place = Place::default();
        let mut r = PdfReader::open(book, &place, 1404, 1872).expect("PDF reader opens");
        let save_canvas = |name: &str, c: Canvas| {
            let img = image::GrayImage::from_raw(c.width, c.height, c.pixels).expect("canvas size");
            img.save(dir.join(format!("{name}.png")))
                .expect("save PDF screen");
            println!("{name}: 0 touch areas");
        };
        let (c, _) = r.render(&mut f, 1404, 1872);
        save_canvas("pdf-fit", c);
        r.zoom_step(1, 1404, 1872);
        r.zoom_step(1, 1404, 1872);
        r.next(1404, 1872); // a movement: the page map is up
        let (c, _) = r.render(&mut f, 1404, 1872);
        save_canvas("pdf-zoomed-minimap", c.clone());
        let mut bubbled = c;
        draw_zoom_bubble(&mut f, &mut bubbled, 1404, 1872, 2.3);
        save_canvas("pdf-pinch-bubble", bubbled);
    }
    // Reader bars, quote panel, PDF bar, spread and Add books: the
    // shared button rows of every other screen.
    use folio_remarkable::reader_view;
    use folio_remarkable::screens::add::{self, ArrivedRow, Card, What};
    {
        let mut c = Canvas::new(1404, 1872);
        reader_view::draw_tools(
            &mut f,
            &mut c,
            1404,
            1872,
            "Chapter Seven: A Mad Tea-Party",
            "Page 8 of 14",
        );
        save(dir, "reader-tools", (c, vec![]))?;
    }
    {
        let mut c = Canvas::new(1404, 1872);
        reader_view::draw_quote_panel(
            &mut f,
            &mut c,
            1404,
            1872,
            "\u{201c}Why is a raven like a writing-desk?\u{201d}",
            "page 9",
        );
        save(dir, "reader-quote", (c, vec![]))?;
    }
    {
        let mut c = Canvas::new(1404, 1872);
        reader_view::draw_pdf_tools(
            &mut f,
            &mut c,
            1404,
            1872,
            true,
            true,
            "Page 1 of 3",
            "Fit",
            false,
            true,
        );
        save(dir, "pdf-tools", (c, vec![]))?;
    }
    {
        use folio_remarkable::spread::{
            column_settings, column_style, Spread, SpreadGeometry, Turn,
        };
        let text = "There was a table set out under a tree in front of the house, and the March Hare and the Hatter were having tea at it while a Dormouse was sitting between them, fast asleep.";
        let ch = DocChapter {
            blocks: vec![
                Block::Heading {
                    level: 1,
                    text: vec![Run::plain("A Mad Tea-Party")],
                },
                Block::Paragraph(vec![Run::plain(text.repeat(2))]),
                Block::Paragraph(vec![Run::plain(text.repeat(2))]),
            ],
            byte_offsets: vec![],
            anchors: vec![],
        };
        let s = column_settings(34.0);
        let style = column_style(&s, true);
        let left = paginate_from_styled(&mut f, &s, &ch, (0, 0), &mut NoImages, style);
        let right = paginate_from_styled(&mut f, &s, &ch, left.end, &mut NoImages, style);
        let spread = Spread {
            size_px: s.size_px,
            left: &left,
            right: Some(&right),
            name: "Chapter Seven",
            initial: None,
            marks: &[],
        };
        let geo = SpreadGeometry::new(Turn::Clockwise);
        for (name, overlay) in [
            (
                "spread-tools",
                folio_remarkable::spread::Overlay::Tools {
                    left: "Chapter Seven: A Mad Tea-Party",
                    right: "Page 11 of 18",
                },
            ),
            (
                "spread-quote",
                folio_remarkable::spread::Overlay::Quote {
                    quote: "\u{201c}Why is a raven like a writing-desk?\u{201d}",
                    note: "No answer is ever given.",
                    page_label: "page 12",
                },
            ),
            ("spread-undo", folio_remarkable::spread::Overlay::Undo),
        ] {
            let (land, _) = folio_remarkable::spread::draw(&mut f, &spread, 0.5, &[0.3], overlay);
            save(dir, name, (geo.rotate_canvas(&land), vec![]))?;
        }
    }
    {
        let rows = vec![
            ArrivedRow {
                index: 0,
                title: "Pride and Prejudice".into(),
                what: What::Arrived {
                    author: "Jane Austen".into(),
                    shelf: String::new(),
                },
            },
            ArrivedRow {
                index: 1,
                title: "गोदान".into(),
                what: What::Receiving(60),
            },
        ];
        let open = add::AddData {
            card: Card::Open {
                url: "http://192.0.2.24:8080/#4821".into(),
                address: "192.0.2.24:8080".into(),
                code: "4821".into(),
            },
            rows: rows.clone(),
            page: 0,
            pages: 1,
        };
        save(dir, "add-open", add::draw(&mut f, &open))?;
        let retry = add::AddData {
            card: Card::NoWifi,
            rows,
            page: 0,
            pages: 1,
        };
        save(dir, "add-retry", add::draw(&mut f, &retry))?;
    }
    println!("wrote to {}", dir.display());
    Ok(())
}
