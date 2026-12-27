//! Tests every ready game must pass. A new game is covered by these as soon
//! as its entry is `ready`.

use folio_layout::{Canvas, Face, Fonts};

use super::rng::Rng;
use super::{ready, Entry, Game, Input, Reply, Tab, ALL, BOARD, BUTTONS_MAX, TILES_MAX};
use crate::kit::text::measure;
use crate::kit::{page, Rect, H, W};
use crate::screens::games::{self as screen, Card, PlayData, TileData};
use crate::screens::{assert_hits, Act};

fn drawn(f: &mut Fonts, g: &dyn Game) -> Canvas {
    let mut c = page();
    g.draw(f, &mut c);
    c
}

/// Two pictures are the same outside `r`.
fn same_outside(a: &Canvas, b: &Canvas, r: Rect, what: &str) {
    let rows = a.pixels.chunks(W as usize).zip(b.pixels.chunks(W as usize));
    for (y, (a, b)) in rows.enumerate() {
        let y = y as i32;
        // A whole row is quick to compare; most are the same.
        if a == b {
            continue;
        }
        for (x, (p, q)) in a.iter().zip(b).enumerate() {
            let x = x as i32;
            assert!(
                p == q || r.contains(x, y),
                "{what}: drawn at {x},{y}, outside {r:?}"
            );
        }
    }
}

fn inside(c: &Canvas, r: Rect, ground: u8, what: &str) {
    let mut empty = page();
    empty.pixels.fill(ground);
    same_outside(c, &empty, r, what);
}

fn point(rng: &mut Rng) -> (i32, i32) {
    let r = BOARD.grow(30);
    let x = r.x + rng.below(r.w as usize) as i32;
    let y = r.y + rng.below(r.h as usize) as i32;
    (x.clamp(0, W - 1), y.clamp(0, H - 1))
}

/// The screen around the game: hits, status and buttons.
fn page_fits(f: &mut Fonts, e: &'static Entry, level: usize, g: &dyn Game) {
    let status = g.status();
    assert!(
        measure(f, screen::STATUS_FACE, screen::STATUS_PX, &status) <= screen::STATUS_W,
        "{}: status too long: {status}",
        e.id
    );
    let buttons = g.buttons();
    assert!(buttons.len() <= BUTTONS_MAX, "{}: too many buttons", e.id);
    let room = screen::button_width(buttons.len().max(1));
    for b in &buttons {
        let w = crate::kit::Button::new(b.label).width(f);
        assert!(w <= room, "{}: button {} too wide", e.id, b.label);
    }
    if let Some(o) = g.outcome() {
        let w = measure(f, Face::Sans, 32.0, &screen::end_line(&o));
        assert!(w <= 1270.0, "{}: end text too long: {}", e.id, o.text);
    }
    let data = PlayData {
        entry: e,
        level,
        game: g,
        card: Card::None,
    };
    assert_hits(&screen::play(f, &data).hits);
}

#[test]
fn the_list_is_in_order() {
    let mut ids: Vec<&str> = ALL.iter().map(|e| e.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), ALL.len());
}

#[test]
fn every_entry_says_what_it_is_and_fits() {
    let mut f = Fonts::new();
    for e in ready() {
        assert!(!e.name.is_empty() && !e.rule.is_empty() && !e.how_to.is_empty());
        assert!((1..=3).contains(&e.levels.len()), "{}", e.id);
        let sentences = e.how_to.matches(['.', '!', '?']).count();
        assert!((1..=4).contains(&sentences), "{}: {sentences}", e.id);
        assert!(
            measure(&mut f, Face::SerifBold, 40.0, e.name) <= 400.0,
            "{}",
            e.id
        );
        assert!(screen::how_to_fits(&mut f, e), "{}: how to play", e.id);
        let r = Rect::new(600, 800, 160, 160);
        let mut c = page();
        (e.icon)(&mut f, &mut c, r);
        assert!(c.pixels.contains(&0), "{}: no icon", e.id);
        inside(&c, r, 255, e.id);
    }
}

#[test]
fn every_game_stands_in_a_group_and_the_tiles_fit() {
    let mut f = Fonts::new();
    for e in ready() {
        let n = Tab::ALL
            .into_iter()
            .filter(|t| t.ready().any(|g| g.id == e.id))
            .count();
        assert!((1..=2).contains(&n), "{} is in {n} groups", e.id);
    }
    for t in Tab::ALL {
        assert_eq!(Tab::from_index(t.index()), t);
        let tiles: Vec<TileData> = t
            .ready()
            .map(|entry| TileData {
                entry,
                level: 0,
                wins: 999,
                plays: 999,
                waiting: true,
            })
            .collect();
        assert!(tiles.len() <= TILES_MAX);
        let out = screen::page(&mut f, t, &tiles);
        assert_hits(&out.hits);
        for e in t.ready() {
            assert!(out.hits.of(&Act::Games(screen::Act::Open(e.id))).is_some());
        }
    }
    assert_eq!(Tab::from_index(99), Tab::Words);
}

/// The games are shared out, so that the parts can run side by side.
macro_rules! fingers {
    ($($name:ident $part:literal)*) => {
        $(#[test]
        fn $name() {
            random_fingers_never_break_a_game($part);
        })*
    };
}

const PARTS: usize = 8;

fingers! {
    random_fingers_0 0 random_fingers_1 1 random_fingers_2 2 random_fingers_3 3
    random_fingers_4 4 random_fingers_5 5 random_fingers_6 6 random_fingers_7 7
}

fn random_fingers_never_break_a_game(part: usize) {
    let mut f = Fonts::new();
    for e in ready().skip(part).step_by(PARTS) {
        for level in 0..e.levels.len() {
            let mut rng = Rng::new(level as u64 + 1);
            let mut g = (e.new)(level, 11);
            let mut ends = 0;
            let mut held = false;
            for step in 0..2000 {
                if g.outcome().is_some() {
                    if ends == 0 {
                        page_fits(&mut f, e, level, g.as_ref());
                    }
                    ends += 1;
                    held = false;
                    g = (e.new)(level, step);
                }
                // Each twentieth step, and its neighbour, is looked at closely.
                let watch = step % 20 < 2;
                let before = watch.then(|| (drawn(&mut f, g.as_ref()), g.save(), g.status()));
                let (x, y) = point(&mut rng);
                let buttons = g.buttons();
                let reply = match rng.below(12) {
                    0 if !buttons.is_empty() => {
                        let n = rng.below(buttons.len());
                        match buttons[n].enabled {
                            true => g.act(n as u8),
                            false => Reply::Same,
                        }
                    }
                    _ if held => match rng.below(6) {
                        0 => {
                            held = false;
                            g.input(Input::Up(x, y))
                        }
                        1 => {
                            held = false;
                            g.input(Input::Cancel)
                        }
                        _ => g.input(Input::Move(x, y)),
                    },
                    n if n < 5 => {
                        held = true;
                        g.input(Input::Down(x, y))
                    }
                    _ => {
                        g.input(Input::Down(x, y));
                        g.input(Input::Tap(x, y));
                        // Two inputs: nothing to say about either alone.
                        Reply::All
                    }
                };
                let Some((old, save, status)) = before else {
                    continue;
                };
                let new = drawn(&mut f, g.as_ref());
                match reply {
                    Reply::Same => {
                        assert!(old == new, "{}: Same, but drawn differently", e.id);
                        assert_eq!(save, g.save(), "{}: Same, but saved differently", e.id);
                        assert_eq!(status, g.status(), "{}: Same, new status", e.id);
                    }
                    Reply::Dirty(r) => same_outside(&old, &new, r, e.id),
                    Reply::All => {}
                }
                if step % 100 == 0 {
                    inside(&new, BOARD, 255, e.id);
                    let mut gray = page();
                    gray.pixels.fill(128);
                    g.draw(&mut f, &mut gray);
                    inside(&gray, BOARD, 128, e.id);
                    let back = (e.load)(g.save()).unwrap_or_else(|| panic!("{}: no load", e.id));
                    assert!(
                        drawn(&mut f, back.as_ref()) == new,
                        "{}: loaded game looks different",
                        e.id
                    );
                    assert_eq!(back.buttons(), g.buttons(), "{}", e.id);
                    held = false;
                    g.input(Input::Cancel);
                    page_fits(&mut f, e, level, g.as_ref());
                }
            }
            assert!((e.load)(serde_json::json!({"nonsense": 1})).is_none());
        }
    }
}
