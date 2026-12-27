//! The Games page, and the page a game is played on with its cards.

use folio_layout::{Canvas, Face, Fonts};

use super::{bottom_bar, Act as All, Drawn, Hits, Rect, Screen};
use crate::games::{End, Entry, Game, Outcome, Tab, BOARD, TILES_MAX};
use crate::kit::shapes::outline;
use crate::kit::text::{self, text, text_centre, text_right};
use crate::kit::{self, block, Button, Icon, INK, PAPER, SECOND, W};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// A tile.
    Open(&'static str),
    /// A group of games.
    Tab(Tab),
    /// One of the game's own buttons.
    Button(u8),
    /// "New game": ask which.
    New,
    /// A new game at this level.
    Start(u8),
    /// "Keep playing", "Let's play": the card goes.
    Close,
    HowTo,
}

/// One game on the Games page.
#[derive(Debug, Clone, Copy)]
pub struct TileData {
    pub entry: &'static Entry,
    pub level: usize,
    pub wins: u32,
    pub plays: u32,
    /// A game waits to be finished.
    pub waiting: bool,
}

/// What lies on the page of a game. The end card shows when the game has an
/// outcome and no other card is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Card {
    #[default]
    None,
    /// How to play; `first` when it came by itself.
    HowTo {
        first: bool,
    },
    New,
}

pub struct PlayData<'a> {
    pub entry: &'static Entry,
    pub level: usize,
    pub game: &'a dyn Game,
    pub card: Card,
}

const TILE_W: i32 = 420;
const TILE_H: i32 = 292;
const TILE_GAP: i32 = 20;

pub const STATUS_FACE: Face = Face::SansBold;
pub const STATUS_PX: f32 = 38.0;
pub const STATUS_W: f32 = 1324.0;

/// The rows under the board, and the card that lies over them.
const GAME_Y: i32 = BOARD.y + BOARD.h + 24;
const SYSTEM_Y: i32 = 1752;
const LOW_CARD: Rect = Rect::new(40, 1612, 1324, 248);
const CARD_BUTTON_Y: i32 = 1744;
const GAP: i32 = 24;

/// The width of each of `n` buttons side by side.
pub fn button_width(n: usize) -> i32 {
    let n = n.max(1) as i32;
    ((1324 - GAP * (n - 1)) / n).min(650)
}

/// `n` buttons of one width in the middle of the row at `y`.
fn row<'a>(
    f: &mut Fonts,
    c: &mut Canvas,
    y: i32,
    h: i32,
    buttons: Vec<Button<'a>>,
    inset: i32,
) -> Vec<Rect> {
    let n = buttons.len() as i32;
    let w = ((1324 - 2 * inset - GAP * (n - 1)) / n.max(1)).min(650);
    let mut x = (W - n * w - GAP * (n - 1)) / 2;
    let mut out = Vec::with_capacity(buttons.len());
    for b in buttons {
        out.push(b.high(h).wide(w).draw(f, c, x, y));
        x += w + GAP;
    }
    out
}

/// The groups, right of the heading.
fn tabs(f: &mut Fonts, c: &mut Canvas, hits: &mut Hits, on: Tab) {
    const X: i32 = 316;
    const W1: i32 = 260;
    for (i, t) in Tab::ALL.into_iter().enumerate() {
        let r = Rect::new(X + i as i32 * W1, 40, W1, 112);
        if t == on {
            block(c, r, INK);
        }
        outline(c, Rect::new(r.x, r.y, r.w, r.h), 4, INK);
        let ink = if t == on { PAPER } else { INK };
        let cx = r.x as f32 + r.w as f32 / 2.0;
        let (y, h) = (r.y as f32, r.h as f32);
        text_centre(f, c, Face::SansBold, 36.0, cx, y, h, t.name(), ink);
        hits.add(r, All::Games(Act::Tab(t)));
    }
}

/// The games of one group.
pub fn page(f: &mut Fonts, on: Tab, tiles: &[TileData]) -> Drawn {
    let mut canvas = kit::page();
    let c = &mut canvas;
    let mut hits = Hits::new();
    text(f, c, Face::SerifBold, 74.0, 48.0, 48.0, 100.0, "Games", INK);
    tabs(f, c, &mut hits, on);
    // Six rows of lower tiles when five are not enough.
    let many = tiles.len() > 15;
    let (tile_h, gap, pic) = if many {
        (240, 14, 126)
    } else {
        (TILE_H, TILE_GAP, 160)
    };
    for (i, t) in tiles.iter().take(TILES_MAX).enumerate() {
        let (col, row) = ((i % 3) as i32, (i / 3) as i32);
        let r = Rect::new(
            48 + col * (TILE_W + 24),
            176 + row * (tile_h + gap),
            TILE_W,
            tile_h,
        );
        outline(c, r, 5, INK);
        let cx = r.x as f32 + r.w as f32 / 2.0;
        let top = if many { 14 } else { 24 };
        let icon = Rect::new(r.x + (r.w - pic) / 2, r.y + top, pic, pic);
        (t.entry.icon)(f, c, icon);
        let y = icon.bottom() as f32 + 6.0;
        text_centre(f, c, Face::SerifBold, 40.0, cx, y, 48.0, t.entry.name, INK);
        let mut info = Vec::new();
        if t.entry.levels.len() > 1 {
            info.extend(t.entry.levels.get(t.level).map(|s| s.to_string()));
        }
        if t.wins > 0 {
            info.push(format!("{} won", t.wins));
        }
        let info = info.join(" · ");
        text_centre(f, c, Face::Sans, 29.0, cx, y + 44.0, 38.0, &info, SECOND);
        if t.waiting {
            let p = Rect::new(r.right() - 120, r.y + 5, 115, 56);
            block(c, p, INK);
            let cx = p.x as f32 + p.w as f32 / 2.0;
            let (y, h) = (p.y as f32, p.h as f32);
            text_centre(f, c, Face::SansBold, 28.0, cx, y, h, "Go on", PAPER);
        }
        hits.add(r, All::Games(Act::Open(t.entry.id)));
    }
    bottom_bar(f, c, &mut hits, Some(Screen::Games));
    Drawn { canvas, hits }
}

pub fn play(f: &mut Fonts, d: &PlayData) -> Drawn {
    let mut canvas = kit::page();
    let c = &mut canvas;
    let mut hits = Hits::new();
    let back = Button::new("Back").icon(Icon::Left);
    hits.add(back.draw(f, c, 40, 32), All::Go(Screen::Games));
    text_centre(
        f,
        c,
        Face::SerifBold,
        60.0,
        702.0,
        32.0,
        104.0,
        d.entry.name,
        INK,
    );
    if d.entry.levels.len() > 1 {
        let s = d.entry.levels.get(d.level).copied().unwrap_or("");
        text_right(f, c, Face::Sans, 34.0, 1364.0, 32.0, 104.0, s, INK);
    }
    if let Card::HowTo { first } = d.card {
        how_to(f, c, &mut hits, d.entry, first);
        return Drawn { canvas, hits };
    }
    let status = d.game.status();
    let status = text::cut(f, STATUS_FACE, STATUS_PX, &status, STATUS_W);
    text_centre(
        f,
        c,
        STATUS_FACE,
        STATUS_PX,
        702.0,
        156.0,
        64.0,
        &status,
        INK,
    );
    d.game.draw(f, c);
    if d.card == Card::New {
        new_card(f, c, &mut hits, d);
    } else if let Some(o) = d.game.outcome() {
        end_card(f, c, &mut hits, d, &o);
    } else {
        let buttons = d.game.buttons();
        let drawn = buttons
            .iter()
            .map(|b| Button::new(b.label).on(b.on).off(!b.enabled))
            .collect();
        let places = row(f, c, GAME_Y, 104, drawn, 0);
        for (i, (r, b)) in places.into_iter().zip(&buttons).enumerate() {
            if b.enabled {
                hits.add(r, All::Games(Act::Button(i as u8)));
            }
        }
        let system = vec![
            Button::new("New game").icon(Icon::Again),
            Button::new("How to play").icon(Icon::List),
        ];
        let places = row(f, c, SYSTEM_Y, 96, system, 0);
        hits.add(places[0], All::Games(Act::New));
        hits.add(places[1], All::Games(Act::HowTo));
    }
    Drawn { canvas, hits }
}

/// The frame of a card under the board, with its heading.
fn low_card(f: &mut Fonts, c: &mut Canvas, head: &str, line: &str) {
    block(c, LOW_CARD, PAPER);
    outline(c, LOW_CARD, 6, INK);
    let y = LOW_CARD.y as f32 + 8.0;
    text_centre(f, c, Face::SerifBold, 56.0, 702.0, y, 70.0, head, INK);
    let w = LOW_CARD.w as f32 - 48.0;
    let line = text::cut(f, Face::Sans, 32.0, line, w);
    text_centre(f, c, Face::Sans, 32.0, 702.0, y + 70.0, 46.0, &line, INK);
}

/// The sentence of the end card, with the score.
pub fn end_line(o: &Outcome) -> String {
    match o.score {
        Some(n) => format!("{} Score: {n}.", o.text),
        None => o.text.clone(),
    }
}

fn end_card(f: &mut Fonts, c: &mut Canvas, hits: &mut Hits, d: &PlayData, o: &Outcome) {
    low_card(f, c, o.heading(), &end_line(o));
    let mut buttons = vec![Button::new("Play again").main()];
    let mut acts = vec![All::Games(Act::Start(d.level as u8))];
    if o.end == End::Won && o.counted && d.level + 1 < d.entry.levels.len() {
        buttons.push(Button::new("Harder"));
        acts.push(All::Games(Act::Start(d.level as u8 + 1)));
    }
    buttons.push(Button::new("All games"));
    acts.push(All::Go(Screen::Games));
    for (r, a) in row(f, c, CARD_BUTTON_Y, 100, buttons, 24)
        .into_iter()
        .zip(acts)
    {
        hits.add(r, a);
    }
}

fn new_card(f: &mut Fonts, c: &mut Canvas, hits: &mut Hits, d: &PlayData) {
    let levels = d.entry.levels;
    let line = match levels.len() {
        1 => "Start again from the beginning?",
        _ => "How hard shall it be?",
    };
    low_card(f, c, "New game", line);
    let mut buttons: Vec<Button> = match levels.len() {
        1 => vec![Button::new("Start again").main()],
        _ => levels
            .iter()
            .enumerate()
            .map(|(i, s)| Button::new(s).on(i == d.level))
            .collect(),
    };
    let mut acts: Vec<All> = (0..buttons.len())
        .map(|i| All::Games(Act::Start(if levels.len() == 1 { 0 } else { i as u8 })))
        .collect();
    buttons.push(Button::new("Keep playing"));
    acts.push(All::Games(Act::Close));
    for (r, a) in row(f, c, CARD_BUTTON_Y, 100, buttons, 24)
        .into_iter()
        .zip(acts)
    {
        hits.add(r, a);
    }
}

const TEXT_W: f32 = 1060.0;
const HOW_Y: i32 = 1452;

/// The sentences of how to play, each a paragraph. Returns where they end.
fn how_to_text(f: &mut Fonts, c: &mut Canvas, e: &Entry) -> f32 {
    let x = (W as f32 - TEXT_W) / 2.0;
    let mut y = BOARD.y as f32 + 330.0;
    let rule = text::lines(f, Face::SerifBold, 46.0, e.rule, TEXT_W, 3);
    for l in rule {
        text_centre(f, c, Face::SerifBold, 46.0, 702.0, y, 64.0, &l, INK);
        y += 64.0;
    }
    y += 36.0;
    for s in e.how_to.split_inclusive(['.', '!', '?']) {
        let s = s.trim();
        let n = text::block(f, c, Face::Serif, 42.0, x, y, 60.0, TEXT_W, 6, s, INK);
        y += n as f32 * 60.0 + 24.0;
    }
    y
}

/// The text of how to play ends above the button.
pub fn how_to_fits(f: &mut Fonts, e: &Entry) -> bool {
    how_to_text(f, &mut kit::page(), e) <= HOW_Y as f32
}

fn how_to(f: &mut Fonts, c: &mut Canvas, hits: &mut Hits, e: &Entry, first: bool) {
    outline(c, BOARD, 6, INK);
    (e.icon)(f, c, Rect::new(602, BOARD.y + 48, 200, 200));
    let s = "How to play";
    text_centre(
        f,
        c,
        Face::Sans,
        32.0,
        702.0,
        BOARD.y as f32 + 264.0,
        44.0,
        s,
        SECOND,
    );
    how_to_text(f, c, e);
    let label = if first {
        "Let’s play"
    } else {
        "Back to the game"
    };
    let b = Button::new(label).main().high(120).px(40.0).wide(640);
    hits.add(b.draw(f, c, 382, HOW_Y), All::Games(Act::Close));
}

#[cfg(test)]
mod tests {
    use super::super::assert_hits;
    use super::*;
    use crate::games::{four, Input};

    fn data(g: &dyn Game, card: Card, level: usize) -> PlayData<'_> {
        PlayData {
            entry: &four::ENTRY,
            level,
            game: g,
            card,
        }
    }

    #[test]
    fn every_card_has_big_buttons_that_do_not_overlap() {
        let mut f = Fonts::new();
        let g = (four::ENTRY.new)(0, 1);
        for card in [
            Card::None,
            Card::New,
            Card::HowTo { first: true },
            Card::HowTo { first: false },
        ] {
            let out = play(&mut f, &data(g.as_ref(), card, 0));
            assert_hits(&out.hits);
            assert!(out.hits.of(&All::Go(Screen::Games)).is_some());
        }
    }

    #[test]
    fn the_end_card_offers_harder_only_after_a_win() {
        let mut f = Fonts::new();
        let harder = All::Games(Act::Start(1));
        // Two players: it counts for nobody.
        let mut g = (four::ENTRY.new)(0, 1);
        g.act(0);
        for col in [0, 1, 0, 1, 0, 1, 0] {
            g.input(Input::Tap(170 + col * 177, 900));
        }
        let out = play(&mut f, &data(g.as_ref(), Card::None, 0));
        assert_hits(&out.hits);
        assert!(out.hits.of(&harder).is_none());
        assert!(out.hits.of(&All::Games(Act::Start(0))).is_some());
        // The same board against the tablet is a win of the child's.
        let mut v = g.save();
        v["two"] = false.into();
        let g = (four::ENTRY.load)(v).unwrap();
        let out = play(&mut f, &data(g.as_ref(), Card::None, 0));
        assert!(out.hits.of(&harder).is_some());
        let out = play(&mut f, &data(g.as_ref(), Card::None, 2));
        assert!(out.hits.of(&All::Games(Act::Start(3))).is_none());
    }
}
