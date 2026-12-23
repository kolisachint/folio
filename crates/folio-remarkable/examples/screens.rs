//! Writes every v2 screen state as a PNG with sample data.
//!
//! `cargo run -p folio-remarkable --example screens -- /tmp/rm-screens-v2`
//!
//! The folder is created if needed. Files are named `<screen>-<state>.png`.

use std::path::Path;

use folio_layout::{Canvas, Fonts};
use folio_remarkable::screens::books::{self, BookRow, BooksData, Sort};
use folio_remarkable::screens::contents::{self, Chapter, ContentsData, Mark};
use folio_remarkable::screens::home::{self, BookLine, HomeData, Lead, Paragraph, Quote};
use folio_remarkable::screens::notes::{self, NoteEntry, NotesData};
use folio_remarkable::screens::{Action, Hit};

const SAMPLE: &str = "There was a table set out under a tree in front of the house, and the March Hare and the Hatter were having tea at it: a Dormouse was sitting between them, fast asleep, and the other two were using it as a cushion, resting their elbows on it, and talking over its head. “Very uncomfortable for the Dormouse,” thought Alice; “only, as it’s asleep, I suppose it doesn’t mind.”\nThe table was a large one, but the three were all crowded together at one corner of it: “No room! No room!” they cried out when they saw Alice coming. “There’s plenty of room!” said Alice indignantly, and she sat down in a large arm-chair at one end of the table.\n“Have some wine,” the March Hare said in an encouraging tone. Alice looked all round the table, but there was nothing on it but tea. “I don’t see any wine,” she remarked.\n";

const HINDI: &str = "खिड़की की रोशनी में एक लड़की बैठी थी और वह पुरानी किताब पढ़ रही थी।\nउसके पास एक छोटा सा दीया था, जिसकी लौ धीरे-धीरे हिल रही थी।\nबाहर बारिश हो रही थी और हवा में मिट्टी की खुशबू थी।\n";

fn paragraphs(text: &str, marks: &[(usize, usize)]) -> Vec<Paragraph> {
    text.split('\n')
        .filter(|t| !t.is_empty())
        .enumerate()
        .map(|(i, t)| Paragraph {
            text: t.to_string(),
            marks: if i == 0 { marks.to_vec() } else { vec![] },
        })
        .collect()
}

fn lead(title: &str, author: &str, text: &str, marks: &[(usize, usize)]) -> Lead {
    Lead {
        title: title.into(),
        author: author.into(),
        chapter: "chapter seven".into(),
        text: paragraphs(text, marks),
        images: Vec::new(),
        picture: None,
        right_at: None,
        next: None,
    }
}

fn quotes() -> Vec<Quote> {
    let q = |t: &str, p: &str, ch: usize| Quote {
        text: t.into(),
        page_label: p.into(),
        target: Action::GoTo {
            spine: 0,
            block: 0,
            ch,
        },
    };
    vec![
        q("“Why is a raven like a writing-desk?”", "page 9", 1),
        q(
            "“There’s plenty of room!” said Alice indignantly,",
            "page 8",
            1,
        ),
        q(
            "“Then it doesn’t matter which way you go,” said the Cat.",
            "page 7",
            2,
        ),
    ]
}

fn also() -> Vec<BookLine> {
    vec![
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
            progress: 0.38,
        },
        BookLine {
            index: 3,
            title: "खिड़की की रोशनी".into(),
            author: "फ़ोलियो की कहानी".into(),
            progress: 0.0,
        },
    ]
}

fn home_data(lead: Option<Lead>, marked: Vec<Quote>) -> HomeData {
    HomeData {
        date: "Wednesday, 23 December 2026".into(),
        lead,
        marked,
        no_marks: false,
        other_notes: false,
        also_new: false,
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

    let main_lead = lead(alice, "Lewis Carroll", &SAMPLE.repeat(3), &[(60, 140)]);
    save(
        dir,
        "home-main",
        home::draw(&mut f, &home_data(Some(main_lead.clone()), quotes())),
    )?;
    let hindi = lead("खिड़की की रोशनी", "फ़ोलियो", &HINDI.repeat(3), &[]);
    save(
        dir,
        "home-hindi",
        home::draw(&mut f, &home_data(Some(hindi), quotes())),
    )?;
    let long = "The Life and Strange Surprizing Adventures of Robinson Crusoe, of York, Mariner";
    save(
        dir,
        "home-long-title",
        home::draw(
            &mut f,
            &home_data(
                Some(lead(long, "Daniel Defoe", &SAMPLE.repeat(3), &[])),
                quotes(),
            ),
        ),
    )?;
    save(
        dir,
        "home-no-marks",
        home::draw(&mut f, &home_data(Some(main_lead), vec![])),
    )?;
    save(
        dir,
        "home-first-run",
        home::draw(&mut f, &home_data(None, vec![])),
    )?;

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
        shelf: false,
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
    println!("wrote to {}", dir.display());
    Ok(())
}
