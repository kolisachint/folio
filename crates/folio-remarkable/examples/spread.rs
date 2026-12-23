//! Writes the two-page reading mode as PNGs, in landscape and turned
//! into the portrait frame, and times the rotation.
//!
//! `cargo run -p folio-remarkable --example spread -- /tmp/rm-spread`

use std::path::Path;
use std::time::Instant;

use folio_doc::{Block, Chapter, Run};
use folio_layout::layout::PageCache;
use folio_layout::{Canvas, Fonts, NoImages, Pos};
use folio_remarkable::highlights::ChapterText;
use folio_remarkable::spread::{
    column_page, column_settings, column_starts, draw, Opening, Overlay, SpreadGeometry,
    SpreadPage, SpreadPager, Turn,
};

const ALICE: &str = "There was a table set out under a tree in front of the house, and the March Hare and the Hatter were having tea at it: a Dormouse was sitting between them, fast asleep, and the other two were using it as a cushion, resting their elbows on it, and talking over its head. “Very uncomfortable for the Dormouse,” thought Alice; “only, as it’s asleep, I suppose it doesn’t mind.”
The table was a large one, but the three were all crowded together at one corner of it: “No room! No room!” they cried out when they saw Alice coming. “There’s plenty of room!” said Alice indignantly, and she sat down in a large arm-chair at one end of the table.
“Have some wine,” the March Hare said in an encouraging tone.
Alice looked all round the table, but there was nothing on it but tea. “I don’t see any wine,” she remarked.
“There isn’t any,” said the March Hare.
“Then it wasn’t very civil of you to offer it,” said Alice angrily.
“It wasn’t very civil of you to sit down without being invited,” said the March Hare.
“I didn’t know it was your table,” said Alice; “it’s laid for a great many more than three.”
“Your hair wants cutting,” said the Hatter. He had been looking at Alice for some time with great curiosity, and this was his first speech.
“You should learn not to make personal remarks,” Alice said with some severity; “it’s very rude.”
The Hatter opened his eyes very wide on hearing this; but all he said was, “Why is a raven like a writing-desk?”
“Come, we shall have some fun now!” thought Alice. “I’m glad they’ve begun asking riddles.—I believe I can guess that,” she added aloud.
“Do you mean that you think you can find out the answer to it?” said the March Hare.
“Exactly so,” said Alice.
“Then you should say what you mean,” the March Hare went on.
“I do,” Alice hastily replied; “at least—at least I mean what I say—that’s the same thing, you know.”
“Not the same thing a bit!” said the Hatter. “You might just as well say that ‘I see what I eat’ is the same thing as ‘I eat what I see’!”";

const HINDI: &str = "खिड़की की रोशनी में एक लड़की बैठी थी और वह पुरानी किताब पढ़ रही थी। उसके पास एक छोटा सा दीया था, जिसकी लौ धीरे-धीरे हिल रही थी।
बाहर बारिश हो रही थी और हवा में मिट्टी की खुशबू थी। उसने किताब बंद की और खिड़की के बाहर देखा।";

fn chapter(title: &str, text: &str, times: usize) -> Chapter {
    let mut blocks = vec![Block::Heading {
        level: 1,
        text: vec![Run::plain(title)],
    }];
    for _ in 0..times {
        blocks.extend(text.lines().map(|l| Block::Paragraph(vec![Run::plain(l)])));
    }
    Chapter {
        blocks,
        byte_offsets: vec![],
        anchors: vec![],
    }
}

fn save(dir: &Path, name: &str, c: &Canvas) {
    image::GrayImage::from_raw(c.width, c.height, c.pixels.clone())
        .expect("canvas size")
        .save(dir.join(format!("{name}.png")))
        .expect("write png");
}

fn show(
    fonts: &mut Fonts,
    ch: &Chapter,
    name: &str,
    quotes: &[&str],
    last: bool,
    overlay: Overlay,
) -> Canvas {
    let opening = Opening::of(ch, name);
    let settings = column_settings(34.0);
    let starts = column_starts(fonts, &settings, ch, &opening, &mut NoImages);
    let pager = if last {
        SpreadPager::at_end(starts)
    } else {
        SpreadPager::new(starts, (0, 0))
    };
    let text = ChapterText::build(ch);
    let marks: Vec<(usize, (Pos, Pos))> = quotes
        .iter()
        .enumerate()
        .filter_map(|(i, q)| text.search(q, (0, 0)).map(|r| (i, r)))
        .collect();
    let mut cache = PageCache::new();
    let mut lay = |fonts: &mut Fonts, at| {
        column_page(
            fonts,
            &settings,
            ch,
            &opening,
            at,
            &mut NoImages,
            &mut cache,
        )
    };
    let (l, r) = pager.pages();
    let left = lay(fonts, l);
    let right = r.map(|r| lay(fonts, r));
    let page = |column| SpreadPage {
        column,
        opening: &opening,
        marks: &marks,
    };
    let ticks: Vec<f32> = [3, 5, 6, 7, 8, 10, 13, 14, 15, 16, 17]
        .iter()
        .map(|t| *t as f32 / 18.0)
        .collect();
    let t = Instant::now();
    let (c, _) = draw(
        fonts,
        page(&left),
        right.as_ref().map(page),
        if last { 1.0 } else { 12.0 / 18.0 },
        &ticks,
        overlay,
    );
    println!("draw {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    c
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/rm-spread".into());
    let dir = Path::new(&dir);
    std::fs::create_dir_all(dir).expect("create folder");
    let mut fonts = Fonts::new();
    let f = &mut fonts;
    let alice = chapter("A Mad Tea-Party", ALICE, 1);
    let quotes = [
        "“There’s plenty of room!” said Alice indignantly,",
        "“Why is a raven like a writing-desk?”",
    ];
    let name = "Chapter Seven";
    let main = show(f, &alice, name, &quotes, false, Overlay::None);
    save(dir, "main", &main);
    let tools = Overlay::Tools {
        left: "Chapter Seven: A Mad Tea-Party",
        right: "Page 11 of 18",
    };
    save(dir, "tools", &show(f, &alice, name, &quotes, false, tools));
    let quote = Overlay::Quote {
        quote: quotes[1],
        note: "",
        page_label: "page 12",
    };
    save(dir, "quote", &show(f, &alice, name, &quotes, false, quote));
    save(
        dir,
        "undo",
        &show(f, &alice, name, &quotes, false, Overlay::Undo),
    );
    save(
        dir,
        "last-odd",
        &show(f, &alice, name, &quotes, true, Overlay::None),
    );
    let hindi = chapter("खिड़की", HINDI, 8);
    save(
        dir,
        "hindi",
        &show(f, &hindi, "पहला अध्याय", &[], false, Overlay::None),
    );

    for (turn, name) in [
        (Turn::Clockwise, "main-frame-clockwise"),
        (Turn::CounterClockwise, "main-frame-counterclockwise"),
    ] {
        let g = SpreadGeometry::new(turn);
        save(dir, name, &g.rotate_canvas(&main));
        let t = Instant::now();
        for _ in 0..50 {
            std::hint::black_box(g.rotate_canvas(std::hint::black_box(&main)));
        }
        println!("{turn:?}: {:.2} ms", t.elapsed().as_secs_f64() * 1e3 / 50.0);
    }
}
