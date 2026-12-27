//! Plays a game without a screen and saves pictures of it, to look at while
//! it is being made:
//!
//! `cargo run -p folio-remarkable --example games -- ID LEVEL SEED OUT.png STEP...`
//!
//! Steps: `tap X Y`, `drag X0 Y0 X1 Y1 ...`, `act N`, `shot OUT.png`. The last
//! picture goes to OUT.png. `tab N` as the ID shows a group of the Games page.

use folio_layout::Fonts;
use folio_remarkable::games::{self, Input, Tab};
use folio_remarkable::screens::games::{page, play, Card, PlayData, TileData};

fn save(c: &folio_layout::Canvas, path: &str) {
    let (w, h) = (c.width as u32, c.height as u32);
    image::GrayImage::from_raw(w, h, c.pixels.clone())
        .expect("the canvas has its size")
        .save(path)
        .expect("the picture can be written");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut f = Fonts::new();
    let num = |i: usize| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0u64);
    if args.first().is_some_and(|s| s == "tab") {
        let tab = Tab::from_index(num(1) as u8);
        let tiles: Vec<TileData> = tab
            .ready()
            .map(|entry| TileData {
                entry,
                level: 0,
                wins: 0,
                plays: 0,
                waiting: false,
            })
            .collect();
        save(&page(&mut f, tab, &tiles).canvas, &args[2]);
        return;
    }
    let entry = games::entry(&args[0]).expect("a ready game");
    let level = num(1) as usize;
    let mut g = (entry.new)(level, num(2));
    let shot = |f: &mut Fonts, g: &dyn games::Game, card, path: &str| {
        let d = PlayData {
            entry,
            level,
            game: g,
            card,
        };
        save(&play(f, &d).canvas, path);
    };
    for step in &args[4..] {
        let w: Vec<&str> = step.split_whitespace().collect();
        let n: Vec<i32> = w[1..].iter().filter_map(|s| s.parse().ok()).collect();
        match w[0] {
            "tap" => {
                g.input(Input::Down(n[0], n[1]));
                g.input(Input::Tap(n[0], n[1]));
            }
            "drag" => {
                g.input(Input::Down(n[0], n[1]));
                for p in n.windows(4).step_by(2) {
                    for k in 1..=20 {
                        let at = |a: i32, b: i32| a + (b - a) * k / 20;
                        g.input(Input::Move(at(p[0], p[2]), at(p[1], p[3])));
                    }
                }
                g.input(Input::Up(n[n.len() - 2], n[n.len() - 1]));
            }
            "act" => {
                g.act(n[0] as u8);
            }
            "shot" => shot(&mut f, g.as_ref(), Card::None, w[1]),
            "how" => shot(&mut f, g.as_ref(), Card::HowTo { first: true }, w[1]),
            other => panic!("unknown step {other}"),
        }
        println!("{step}: {} {:?}", g.status(), g.outcome());
    }
    shot(&mut f, g.as_ref(), Card::None, &args[3]);
}
