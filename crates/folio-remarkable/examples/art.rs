//! Writes the pictures of version 6 (covers, spines, sky, cat, stamp) as
//! PNG, laid out as on the prototype's screens, without texts and buttons.
//!
//! `cargo run --release -p folio-remarkable --example art -- OUTDIR`
//!
//! Prints how long each picture takes, first with empty glyph caches.

use std::path::{Path, PathBuf};
use std::time::Instant;

use folio_layout::{Canvas, Fonts, GrayImage};
use folio_remarkable::art::cover::{draw_made, look, Drawing};
use folio_remarkable::art::{self, moves, photo, Arrival, ArtBook, DayPart, Rect};

const fn book(title: &'static str, author: &'static str, thick: f32) -> ArtBook<'static> {
    ArtBook {
        title,
        author,
        thick,
        note: None,
        photo: None,
    }
}

const ALICE: ArtBook = book("Alice’s Adventures in Wonderland", "Lewis Carroll", 3.3643);
const SHEET: ArtBook = book("Maths Worksheet 4", "PDF, 2 pages", 2.0);
const EIDGAH: ArtBook = book("ईदगाह", "प्रेमचंद", 1.398);
const TIME: ArtBook = book("The Time Machine", "H. G. Wells", 3.971);
const MANU: ArtBook = book("मनू बाबा", "साने गुरुजी", 2.5585);
const PRINCE: ArtBook = book("The Happy Prince and Other Tales", "Oscar Wilde", 2.4104);
const BOAT: ArtBook = book("चांदोबाची होडी", "फोलिओ चित्रकथा", 3.0);
const TIDES: ArtBook = book("Reading a Tide Table", "PDF, 3 pages", 3.0);

/// Shelf rows of the prototype: title and thickness, most recent first.
const SHELVES: [&str; 5] = [
    "Moby-Dick; or, The Whale=3|Pride and Prejudice=1|Jane Eyre=1|Great Expectations=1|Emma=1|\
     Walden=1|Dracula=1|Frankenstein=1|Middlemarch=1|The Adventures of Sherlock Holmes=1|\
     The Odyssey=3|Little Women=1|The Moonstone=1|North and South=3|Persuasion=1|Meditations=3|\
     The Woman in White=1|Grimms’ Fairy Tales=2|Aesop’s Fables=2|The Railway Children=3|\
     Five Children and It=3",
    "Harbour Charts 1987=1|Radio Handbook=2",
    "Maths Worksheet 4=2",
    "इसापनीती=2|हितोपदेश=3|विक्रम आणि वेताळ=3|अकबर आणि बिरबल=3|ससा आणि कासव=3|चिमणी आणि कावळा=3|म्हातारी आणि भोपळा=2",
    "गोदान=3|निर्मला=2|गबन=1|चंद्रकांता=3|देवदास=3|पंच परमेश्वर=3|बड़े घर की बेटी=1|नमक का दारोग़ा=3|\
     पूस की रात=2|दो बैलों की कथा=2|बूढ़ी काकी=3|उसने कहा था=1",
];

struct Out {
    dir: PathBuf,
    fonts: Fonts,
}

impl Out {
    /// Draws a page, prints the first and the best time and writes it.
    fn page(&mut self, name: &str, mut draw: impl FnMut(&mut Canvas, &mut Fonts)) {
        self.fonts = Fonts::new();
        let mut times = [0.0f32; 8];
        let mut c = Canvas::new(1404, 1872);
        for t in &mut times {
            c.fill(255);
            let start = Instant::now();
            draw(&mut c, &mut self.fonts);
            *t = start.elapsed().as_secs_f32() * 1000.0;
        }
        let best = times.iter().copied().fold(f32::MAX, f32::min);
        println!("{name:<16} first {:5.1} ms, best {best:5.1} ms", times[0]);
        save(&self.dir.join(format!("{name}.png")), &c);
    }
}

fn save(path: &Path, c: &Canvas) {
    let img = image::GrayImage::from_raw(c.width, c.height, c.pixels.clone()).unwrap();
    img.save(path).unwrap();
}

fn home(o: &mut Out, name: &str, lead: ArtBook, others: &[ArtBook], part: DayPart, step: f32) {
    o.page(name, |c, f| {
        let geo = art::home_geo(others);
        art::home_scene(c, f, &geo, &lead, others, part, step);
    });
}

fn arrivals(o: &mut Out, name: &str, list: &[Arrival]) {
    o.page(name, |c, f| {
        art::card_frame(c, Rect::new(112, 234, 1180, 620));
        art::stamp(c, 1016, 278);
        for (a, r) in list.iter().zip(art::lay_arrivals(list)) {
            art::draw_arrival(c, f, a, r);
        }
    });
}

/// A stand-in for a scanned cover: soft shapes, noise, few grays.
fn picture(w: u32, h: u32) -> GrayImage {
    let mut n = 7u32;
    let pixels = (0..w * h).map(|i| {
        let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
        n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let sun = (1.0 - (x - 0.6).hypot((y - 0.35) * 1.4) * 2.2).max(0.0) * 120.0;
        let hill = if y > 0.7 + (x * 9.0).sin() * 0.05 {
            -50.0
        } else {
            0.0
        };
        (70.0 + y * 50.0 + sun + hill + (n >> 28) as f32) as u8
    });
    GrayImage {
        w,
        h,
        pixels: pixels.collect(),
    }
}

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).unwrap_or("art-out".into()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut o = Out {
        dir: dir.clone(),
        fonts: Fonts::new(),
    };
    let night = DayPart::Night;

    home(
        &mut o,
        "home",
        ALICE,
        &[SHEET, EIDGAH, TIME, MANU, PRINCE],
        night,
        1.0,
    );
    let hindi = [ALICE, SHEET, TIME, MANU, PRINCE];
    home(&mut o, "home.hindi", EIDGAH, &hindi, night, 1.0);
    let sheet = [ALICE, EIDGAH, TIME, MANU, PRINCE];
    home(&mut o, "home.sheet", SHEET, &sheet, night, 1.0);
    home(&mut o, "home.one", ALICE, &[], night, 1.0);
    let others = [SHEET, EIDGAH, TIME, MANU, PRINCE];
    home(
        &mut o,
        "home.morning",
        TIDES,
        &others,
        DayPart::Morning,
        1.0,
    );
    home(&mut o, "home.evening", BOAT, &others, DayPart::Evening, 1.0);
    o.page("home.first", |c, _| art::first_book_card(c, night, 1.0));
    let all = [ALICE, SHEET, EIDGAH, TIME, MANU, PRINCE];
    o.page("rest", |c, f| art::rest_scene(c, f, &all));
    o.page("read.end", |c, f| art::end_scene(c, f, &ALICE));

    let rows: Vec<Vec<ArtBook>> = SHELVES
        .iter()
        .map(|s| {
            s.split('|')
                .map(|b| {
                    let (t, n) = b.rsplit_once('=').unwrap();
                    book(t.trim(), "", n.parse().unwrap())
                })
                .collect()
        })
        .collect();
    let grid = |c: &mut Canvas, f: &mut Fonts, list: &[ArtBook], top: i32| {
        for (i, b) in list.iter().enumerate() {
            let (col, row) = (i as i32 % 5, i as i32 / 5);
            let r = Rect::new(80 + col * 258, top + row * 452, 212, 297);
            art::draw_cover(c, f, b, r);
        }
    };
    o.page("books", |c, f| {
        for (i, row) in rows.iter().enumerate() {
            let bottom = 172 + 132 * (i as i32 + 1) - 9;
            art::draw_shelf_row(c, row, Rect::new(530, bottom - 100, 640, 100));
            c.fill_rect(80, bottom, 1244, 9, 0);
        }
        grid(c, f, &[ALICE, EIDGAH, TIME, MANU, PRINCE], 862);
    });
    o.page("books.shelf", |c, _| {
        let stories = ["Sherlock", "Grimm", "Aesop", "Railway", "Five"];
        let story = |b: &ArtBook| stories.iter().any(|s| b.title.contains(s));
        let (b, a): (Vec<_>, Vec<_>) = rows[0].iter().copied().partition(story);
        for (i, row) in [a, b].iter().enumerate() {
            let bottom = 172 + 132 * (i as i32 + 1) - 9;
            art::draw_shelf_row(c, row, Rect::new(530, bottom - 100, 640, 100));
            c.fill_rect(80, bottom, 1244, 9, 0);
        }
    });
    let more = [
        BOAT,
        TIDES,
        book("Treasure Island", "", 1.0),
        book("A Tale of Two Cities", "", 3.0),
        book("The Wind in the Willows", "", 2.0),
        book("Just So Stories", "", 3.0),
        book("The Jungle Book", "", 2.0),
        book("Kabuliwala and Other Stories", "", 1.0),
    ];
    o.page("books.2", |c, f| grid(c, f, &more, 180));
    o.page("menu.home", |c, f| {
        for (i, b) in [SHEET, EIDGAH, TIME, MANU].iter().enumerate() {
            art::draw_cover(c, f, b, Rect::new(64 + i as i32 * 330, 1278, 285, 399));
        }
    });

    let read = |b: ArtBook<'static>| {
        Arrival::Here(ArtBook {
            note: Some("Tap to read"),
            ..b
        })
    };
    let heidi = book("Heidi", "", 1.0);
    arrivals(
        &mut o,
        "add.arrived",
        &[
            read(heidi),
            read(book("श्यामची आई", "", 1.0)),
            read(book("The Secret Garden", "", 1.0)),
        ],
    );
    let coming = Arrival::Coming {
        name: "Heidi",
        percent: 60,
    };
    arrivals(&mut o, "add.receiving", &[coming, read(EIDGAH)]);
    let refused = Arrival::Refused {
        name: "damaged.epub",
        why: "This file is damaged or locked",
    };
    arrivals(&mut o, "add.refused", &[refused, read(heidi)]);

    // Not on a prototype screen: every drawing, long titles, real pictures.
    o.page("all-drawings", |c, f| {
        for (i, d) in Drawing::ALL.into_iter().enumerate() {
            let t = format!("{d:?}");
            // A title whose own tone suits a drawing that has none.
            let tone = look(["Emma", "Walden", "Dracula", "Treasure Island"][i % 4]).1;
            let (_, own) = look(match d {
                Drawing::Clock => "clock",
                Drawing::Weave => "cloth",
                Drawing::Boat => "boat",
                Drawing::Tides | Drawing::Spiral => "tide",
                Drawing::Rabbit => "alice",
                Drawing::Whale => "whale",
                Drawing::Prince => "prince",
                Drawing::Mosque => "eid",
                Drawing::Sums => "maths",
                _ => "",
            });
            let tone = if i < 7 { tone } else { own };
            let (col, row) = (i as i32 % 4, i as i32 / 4);
            let r = Rect::new(20 + col * 345, 10 + row * 372, 260, 364);
            draw_made(c, f, &t, "", d, tone, r);
        }
    });
    let long = [
        "The Life and Strange Surprizing Adventures of Robinson Crusoe, of York, Mariner",
        "chapter_07_photosynthesis_and_respiration_notes_final",
        "विद्यार्थ्यांच्या जीवनातील अत्यंत महत्त्वाचे प्रसंग आणि त्यांचे परिणाम यांचा विस्तृत अभ्यास",
        "Class 5 गणित Workbook",
        "Supercalifragilisticexpialidocious",
        "It",
        "Frankenstein; or, The Modern Prometheus",
        "बड़े घर की बेटी",
    ];
    o.page("long-titles", |c, f| {
        for (i, t) in long.into_iter().enumerate() {
            let (col, row) = (i as i32 % 4, i as i32 / 4);
            let r = Rect::new(20 + col * 345, 10 + row * 460, 320, 448);
            let b = book(t, "Somebody with quite a long name, and another", 2.0);
            art::draw_cover(c, f, &b, r);
            let r = Rect::new(150, 960 + i as i32 * 112, 1100, 104);
            art::draw_spine(c, f, &b, r);
        }
    });
    let source = [picture(1600, 2400), picture(1200, 1600), picture(1600, 900)];
    let start = Instant::now();
    let ready: Vec<GrayImage> = source
        .iter()
        .map(|p| photo::prepare(p, 480, 672).unwrap())
        .collect();
    let ms = start.elapsed().as_secs_f32() * 1000.0 / 3.0;
    println!("{:<16} {ms:5.1} ms for each 480 x 672", "prepare a photo");
    o.page("photos", |c, f| {
        for (i, p) in ready.iter().enumerate() {
            let b = ArtBook {
                photo: Some(p),
                ..ALICE
            };
            art::draw_cover(c, f, &b, Rect::new(20 + i as i32 * 460, 40, 440, 616));
            art::draw_cover(c, f, &b, Rect::new(20 + i as i32 * 460, 700, 480, 672));
        }
    });

    for (i, step) in moves::SKY_STEPS.into_iter().enumerate() {
        home(&mut o, &format!("move.sky{i}"), ALICE, &others, night, step);
    }
    let from = art::home_geo(&others).cover;
    let steps = moves::cover_opens(from, Rect::new(0, 0, 1404, 1872));
    for (i, s) in steps.into_iter().enumerate() {
        o.page(&format!("move.open{i}"), |c, f| {
            art::draw_cover(c, f, &ALICE, s.place);
        });
    }
}
