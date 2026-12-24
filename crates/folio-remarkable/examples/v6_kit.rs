//! Writes the pieces of the v6 drawing kit as PNGs, to hold next to the
//! prototype: `cargo run -p folio-remarkable --example v6_kit -- DIR`.
//! (`folio-remarkable --screens-out DIR` writes whole screens.)

use std::path::Path;

use folio_layout::{Canvas, Face, Fonts};
use folio_remarkable::kit::button::{pager, seg, stepper, Button};
use folio_remarkable::kit::icon::{icon, Icon};
use folio_remarkable::kit::{self, bars, block, qr, shapes, text, Rect, INK, W};

fn save(c: &Canvas, dir: &Path, name: &str) {
    let img = image::GrayImage::from_raw(c.width, c.height, c.pixels.clone()).expect("canvas");
    let path = dir.join(name);
    img.save(&path).expect("write");
    println!("{}", path.display());
}

fn icons(f: &mut Fonts) -> Canvas {
    let mut c = kit::page();
    for (i, kind) in Icon::ALL.into_iter().enumerate() {
        let (x, y) = (60 + (i as i32 % 4) * 330, 50 + (i as i32 / 4) * 180);
        icon(&mut c, kind, x as f32, y as f32, 44.0, INK);
        icon(&mut c, kind, x as f32 + 70.0, y as f32, 88.0, INK);
        let name = format!("{kind:?}");
        text::text(
            f,
            &mut c,
            Face::Sans,
            24.0,
            x as f32 + 170.0,
            y as f32 + 20.0,
            44.0,
            &name,
            INK,
        );
    }
    // On black, as the open place of a bar.
    block(&mut c, Rect::new(0, 1500, W, 200), INK);
    for (i, kind) in Icon::ALL.into_iter().enumerate() {
        icon(&mut c, kind, 20.0 + i as f32 * 49.0, 1570.0, 44.0, 255);
    }
    c
}

fn buttons(f: &mut Fonts) -> Canvas {
    let mut c = kit::page();
    let c = &mut c;
    Button::new("Go on")
        .icon(Icon::Page)
        .main()
        .draw(f, c, 60, 60);
    Button::new("Add books")
        .icon(Icon::Plus)
        .draw(f, c, 420, 60);
    Button::new("Next").after(Icon::Right).draw(f, c, 860, 60);
    Button::new("Previous")
        .icon(Icon::Left)
        .off(true)
        .draw(f, c, 60, 200);
    Button::new("Small").small().draw(f, c, 420, 200);
    Button::new("page 41")
        .chip()
        .icon(Icon::Mark)
        .draw(f, c, 700, 200);
    Button::sign(Icon::Close).draw(f, c, 1100, 200);
    Button::new("On").on(true).draw(f, c, 60, 340);
    Button::new("Quiet").quiet().draw(f, c, 420, 340);
    let sans = Face::Sans;
    let l = [("Recent", sans), ("Title", sans), ("Author", sans)];
    seg(f, c, 60, 500, &l, Some(1), false);
    seg(
        f,
        c,
        760,
        500,
        &[("Thin", sans), ("Normal", sans), ("Wide", sans)],
        Some(0),
        true,
    );
    pager(f, c, 60, W - 60, 960, 1, 4);
    pager(f, c, 60, W - 60, 1100, 0, 4);
    stepper(f, c, 60, 660, 2, 8, None);
    stepper(f, c, 60, 800, 0, 6, Some("Whole page"));
    bars::bottom_bar(f, c, Some(0));
    std::mem::replace(c, Canvas::new(1, 1))
}

fn pieces(f: &mut Fonts) -> Canvas {
    let mut c = kit::page();
    let c = &mut c;
    shapes::dashed(c, Rect::new(60, 60, 500, 200), 3.0, 14.0, 10.0, INK);
    shapes::outline(c, Rect::new(620, 60, 300, 200), 3, INK);
    shapes::leaves(c, 60, 320, 600, 0.4);
    shapes::chapter_leaves(c, 760, 320, 24, 9);
    let d = shapes::Scrub {
        at: 0.45,
        ticks: (0..12).map(|i| i as f32 / 12.0).collect(),
        pages: false,
        bookmarks: vec![0.1, 0.6],
        back: Some(0.25),
    };
    shapes::scrub(c, 460, &d);
    qr::draw(c, "http://192.168.1.20:8080/?c=1234", 60, 640, 462);
    shapes::page_ribbon(c, false, true);
    shapes::handle(c);
    shapes::page_edge(c, 0.4, &[0.2, 0.7], false);
    shapes::bubble(f, c, "Page bookmarked");
    let words =
        "“Take some more tea,” the March Hare said to Alice, और गिलहरी ने कहा, very earnestly.";
    let mut y = 1200.0;
    for l in text::lines(f, Face::Serif, 40.0, words, 900.0, 4) {
        text::text(f, c, Face::Serif, 40.0, 60.0, y, 58.0, &l, INK);
        y += 58.0;
    }
    let top = bars::sheet(c, 420);
    text::text(
        f,
        c,
        Face::SerifBold,
        44.0,
        60.0,
        top as f32 + 40.0,
        56.0,
        "A sheet",
        INK,
    );
    std::mem::replace(c, Canvas::new(1, 1))
}

fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let dir = Path::new(&dir);
    std::fs::create_dir_all(dir).expect("folder");
    let mut f = Fonts::new();
    save(&icons(&mut f), dir, "icons.png");
    save(&buttons(&mut f), dir, "buttons.png");
    save(&pieces(&mut f), dir, "pieces.png");
}
