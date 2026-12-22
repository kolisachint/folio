//! Golden page renders (DESIGN §8). Page 0 of each fixture is compared
//! byte-for-byte with `tests/golden/<name>.pgm`.
//!
//! A missing golden is written and the test passes. `FOLIO_BLESS=1`
//! rewrites all of them. Open the .pgm files in Preview to check by eye.

use std::path::PathBuf;

use folio_doc::{Block, Chapter, Run, Style};
use folio_layout::{
    draw_footer, paginate_from, render, Canvas, Fonts, GrayImage, ImageSource, NoImages, Settings,
};

fn para(s: &str) -> Block {
    Block::Paragraph(vec![Run::plain(s)])
}

const LOREM: &str = "It was a bright cold day in April, and the clocks were striking thirteen. \
Winston Smith, his chin nuzzled into his breast in an effort to escape the vile wind, slipped \
quickly through the glass doors of Victory Mansions, though not quickly enough to prevent a \
swirl of gritty dust from entering along with him.";

struct Gradient;
impl ImageSource for Gradient {
    fn load(&mut self, _: &str) -> Option<GrayImage> {
        let (w, h) = (300u32, 200u32);
        let pixels = (0..w * h)
            .map(|i| ((i % w) * 255 / (w - 1)) as u8)
            .collect();
        Some(GrayImage { w, h, pixels })
    }
}

fn check(name: &str, ch: Chapter, images: &mut dyn ImageSource) {
    let mut fonts = Fonts::new();
    let s = Settings::default();
    let page = paginate_from(&mut fonts, &s, &ch, (0, 0), images);
    let mut canvas = Canvas::new(s.width, s.height);
    render(&mut fonts, &page, &mut canvas);
    draw_footer(&mut fonts, &mut canvas, &s, "Ch 1/1", "1 / 1", 0.0);

    let path: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "tests",
        "golden",
        &format!("{name}.pgm"),
    ]
    .iter()
    .collect();
    let bless = std::env::var("FOLIO_BLESS").is_ok_and(|v| v == "1");
    if bless || !path.exists() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, canvas.to_pgm()).unwrap();
        return;
    }
    let want = Canvas::from_pgm(&std::fs::read(&path).unwrap()).expect("valid golden");
    if want != canvas {
        let out = path.with_extension("actual.pgm");
        std::fs::write(&out, canvas.to_pgm()).unwrap();
        panic!(
            "{name}: render differs from golden; actual written to {}",
            out.display()
        );
    }
}

#[test]
fn plain_paragraphs() {
    let ch = Chapter {
        blocks: (0..4).map(|_| para(LOREM)).collect(),
        byte_offsets: vec![],
        anchors: vec![],
    };
    check("plain", ch, &mut NoImages);
}

#[test]
fn markdown_like() {
    let blocks = vec![
        Block::Heading {
            level: 1,
            text: vec![Run::plain("Chapter One")],
        },
        Block::Paragraph(vec![
            Run::plain("Some "),
            Run::styled("bold", Style::BOLD),
            Run::plain(" and "),
            Run::styled("italic", Style::ITALIC),
            Run::plain(" text."),
        ]),
        Block::List {
            ordered: false,
            start: 1,
            items: vec![
                vec![para("First item")],
                vec![
                    para("Second item"),
                    Block::List {
                        ordered: true,
                        start: 1,
                        items: vec![vec![para("Nested one")], vec![para("Nested two")]],
                    },
                ],
            ],
        },
        Block::Quote(vec![para(
            "A quoted line that is long enough to wrap onto a second line here.",
        )]),
        Block::Code("fn main() {\n    println!(\"hi\");\n}".into()),
        Block::Rule,
    ];
    check(
        "markdown",
        Chapter {
            blocks,
            byte_offsets: vec![],
            anchors: vec![],
        },
        &mut NoImages,
    );
}

#[test]
fn table() {
    let c = |s: &str| vec![Run::plain(s)];
    let rows = vec![
        vec![c("Name"), c("Year"), c("Pages")],
        vec![c("Dune"), c("1965"), c("412")],
        vec![c("Emma"), c("1815"), c("474")],
    ];
    check(
        "table",
        Chapter {
            blocks: vec![Block::Table { rows }],
            byte_offsets: vec![],
            anchors: vec![],
        },
        &mut NoImages,
    );
}

#[test]
fn image() {
    let blocks = vec![
        para("Above the image."),
        Block::Image {
            src: "g.png".into(),
            alt: "gradient".into(),
        },
        Block::Image {
            src: "missing".into(),
            alt: "Alt text for a missing image".into(),
        },
    ];
    // Second image also loads from Gradient; use a source that fails it.
    struct OnlyG;
    impl ImageSource for OnlyG {
        fn load(&mut self, src: &str) -> Option<GrayImage> {
            (src == "g.png").then(|| Gradient.load(src)).flatten()
        }
    }
    check(
        "image",
        Chapter {
            blocks,
            byte_offsets: vec![],
            anchors: vec![],
        },
        &mut OnlyG,
    );
}

#[test]
fn long_paragraph() {
    let text = [LOREM; 20].join(" ");
    check(
        "long",
        Chapter {
            blocks: vec![para(&text)],
            byte_offsets: vec![],
            anchors: vec![],
        },
        &mut NoImages,
    );
}
