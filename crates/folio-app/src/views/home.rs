//! The library (`vHome` in the prototype): the bar with its title and
//! buttons, the keep-reading card, the 3 by 2 grid of tiles and the pager.
//!
//! Portrait (600 by 800) stacks them: the bar, an optional "Tap a book or
//! folder" band, the card, the grid and the pager. Landscape (800 by 600)
//! puts a 232 px side bar on the left (title, card, pager, buttons) and the
//! grid on the right, whose rows are always 300 px tall. The sizes are the
//! prototype's own formulas, so tiles and covers land on the same pixels.

use folio_hal::Rect;
use folio_layout::{Canvas, Face, Fonts};

use crate::kit::art::draw_cover;
use crate::kit::icons::{self, Ic};
use crate::kit::widgets::{
    baseline_for, button, centred, fill, fit_text, hline, icon_button, progress, status, text,
    text_w, vline, wrap, Align, Btn, BtnStyle, StatusSize, DISABLED_TEXT,
};
use crate::scene::{Action, Cover, HomeView, Scene, Tile, TILES_PER_PAGE};

/// Height of the top bar, border included (`.bar`).
const BAR_H: i32 = 80;
/// Height of the top bar above its 2 px bottom border.
const BAR_INNER_H: i32 = 78;
/// Width of one icon button in the top bar (`.ib`).
const BAR_BTN_W: i32 = 88;
/// The title block sits this far below the top of the bar (its two lines are 62 px).
const TITLE_TOP: i32 = 8;
/// The title's line box (`.hd b`): 28 px bold in 38 px.
const TITLE_PX: f32 = 28.0;
const TITLE_LINE: u32 = 38;
/// The status line's top, under the title.
const STATUS_TOP: i32 = TITLE_TOP + TITLE_LINE as i32;
/// The back chevron (`.back > svg`): 38 px, 4 px in from the left.
const CHEVRON_PX: u32 = 38;

/// A toast too long for the title line is set in a band under the bar,
/// wrapped to whole lines (so a safety message is never cut). Lines are
/// 30 px in 24 px bold, with 8 px above and below and a 2 px rule.
const TOAST_PX: f32 = 24.0;
const TOAST_LINE: i32 = 30;
const TOAST_PAD: i32 = 8;
/// Lines of a toast band in portrait (full width) and in the landscape side bar.
const TOAST_LINES_PORTRAIT: usize = 2;
const TOAST_LINES_SIDE: usize = 4;

/// The "Tap a book or folder" band (`.pick`).
const PICK_H: i32 = 56;
const PICK_TEXT: &str = "Tap a book or folder";

/// The keep-reading card in portrait (`.keep`): 148 px with a 2 px rule below.
const KEEP_H: i32 = 148;
const KEEP_COVER_H: i32 = 136;
const KEEP_TITLE_PX: f32 = 26.0;
const KEEP_TITLE_LINE: i32 = 35;

/// The pager (`.pager`) in portrait, 64 px high.
const PAGER_H: i32 = 64;
const PAGER_BTN_H: i32 = 58;

/// The landscape side bar (`.side`): 232 px with its 2 px right border.
const SIDE_W: i32 = 232;
/// The side bar's content, left of its right border.
const SIDE_INNER_W: i32 = SIDE_W - 2;
/// The landscape pick button's block: 8 px, the 76 px button, 8 px.
const SIDE_PICK_H: i32 = 92;
/// The landscape button row at the foot of the side bar (`.tb`): 80 px with a rule above.
const TB_H: i32 = 80;
/// The landscape grid's row height (half the screen).
const SIDE_ROW_H: i32 = 300;
/// The landscape side card's title and the cover's gap (`.side .keep`).
const SIDE_KEEP_TITLE_PX: f32 = 22.0;
const SIDE_KEEP_TITLE_LINE: i32 = 30;

/// Tile text: 20 px bold in 26 px lines, at most two of them.
const TILE_PX: f32 = 20.0;
const TILE_LINE: i32 = 26;
const TILE_TITLE_LINES: usize = 2;
/// The space above a tile's cover (`.tile` padding).
const TILE_TOP: i32 = 8;
/// The progress bar under a cover (`.tp`): 72 % of the tile, 10 px high.
const TILE_BAR_H: i32 = 10;

/// The empty-state text (`.empty`): 26 px in 36 px lines, 30 px of padding.
const EMPTY_PX: f32 = 26.0;
const EMPTY_LINE: u32 = 36;
const EMPTY_PAD: i32 = 30;
const EMPTY_TEXT: &str = "No books here yet.";

/// Labels shown on a long press (`TX` in the prototype).
const LABEL_WIFI: &str = "Wi-Fi";
const LABEL_MENU: &str = "Menu";
const LABEL_HOLD: &str = "Hold";
const LABEL_BACK: &str = "Back";
const LABEL_MORE: &str = "More";
const LABEL_DONE: &str = "Done";
const LABEL_TURN_UPRIGHT: &str = "Turn upright";
const LABEL_TURN_SIDEWAYS: &str = "Turn sideways";

/// Draw the library. The whole canvas is cleared to white first.
pub fn draw(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, v: &HomeView) {
    c.fill(255);
    if c.width > c.height {
        landscape(fonts, c, s, v);
    } else {
        portrait(fonts, c, s, v);
    }
}

/// Portrait: the bar, the band, the card, the grid and the pager, top to bottom.
fn portrait(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, v: &HomeView) {
    let (w, h) = (c.width as i32, c.height as i32);
    let foot = v.pick || v.pages > 1;
    let right_x = w - 4 - BAR_BTN_W * bar_buttons(v);
    let title_w = if v.root { right_x - 24 } else { right_x - 58 };
    let band = band_for(fonts, v.toast, title_w, w - 24, TOAST_LINES_PORTRAIT);
    let band_h = band.as_ref().map_or(0, |lines| band_height(lines.len()));

    // The bar: the title, or the folder's big back button, then the buttons.
    if v.root {
        bar_title(fonts, c, s, v, 14, right_x - 24, None);
    } else {
        let back = Rect {
            x: 4,
            y: 0,
            w: (right_x - 4) as u32,
            h: BAR_INNER_H as u32,
        };
        bar_title(fonts, c, s, v, 52, right_x - 58, Some((back, 8)));
    }
    bar_buttons_portrait(fonts, c, s, v, right_x);
    hline(c, 0, BAR_INNER_H, w as u32, 2, 0);

    let mut y = BAR_H;
    if let Some(lines) = &band {
        toast_band(fonts, c, y, w, lines);
        y += band_h;
    }
    if v.pick {
        fill(c, rect(0, y, w, PICK_H), 0);
        centred(
            fonts,
            c,
            rect(0, y, w, PICK_H),
            Face::SansBold,
            22.0,
            PICK_TEXT,
            255,
        );
        y += PICK_H;
    }
    let card = v.keep.is_some();
    if let Some(k) = v.keep {
        keep_portrait(fonts, c, s, y, k);
        y += KEEP_H;
    }

    // The grid rows share what is left, as the prototype's `free` does.
    let free = h
        - BAR_H
        - band_h
        - if card { KEEP_H } else { 0 }
        - if v.pick { PICK_H } else { 0 }
        - if foot { PAGER_H } else { 0 };
    let rh = (free / 2).max(0);
    let cover_h = cover_height(rh, w);
    let grid_bottom = if foot { h - PAGER_H } else { h };
    if v.tiles.is_empty() {
        empty_state(fonts, c, s, v, rect(0, y, w, grid_bottom - y));
    } else {
        grid(fonts, c, s, v, 0, y, w, rh, cover_h);
    }
    if foot {
        pager_portrait(fonts, c, s, v, h - PAGER_H);
    }
}

/// Landscape: the side bar on the left, the grid on the right.
fn landscape(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, v: &HomeView) {
    let (w, h) = (c.width as i32, c.height as i32);
    let grid_x = SIDE_W;
    let grid_w = w - SIDE_W;

    // The side bar's title, or its back button.
    let title_w = if v.root {
        SIDE_INNER_W - 20
    } else {
        SIDE_INNER_W - 62
    };
    if v.root {
        bar_title(fonts, c, s, v, 10, title_w, None);
    } else {
        let back = Rect {
            x: 0,
            y: 0,
            w: SIDE_INNER_W as u32,
            h: BAR_INNER_H as u32,
        };
        bar_title(fonts, c, s, v, 52, title_w, Some((back, 4)));
    }
    hline(c, 0, BAR_INNER_H, SIDE_INNER_W as u32, 2, 0);
    vline(c, SIDE_INNER_W, 0, h as u32, 2, 0);
    // A toast too long for the title is wrapped into the top of the side bar.
    let band = band_for(fonts, v.toast, title_w, SIDE_INNER_W - 20, TOAST_LINES_SIDE);
    let band_h = band.as_ref().map_or(0, |lines| band_height(lines.len()));
    if let Some(lines) = &band {
        toast_band(fonts, c, BAR_H, SIDE_INNER_W, lines);
    }

    // From the bottom up: the button row, the pager, the pick button.
    let tb_y = h - TB_H;
    let pager_y = (v.pages > 1).then_some(tb_y - PAGER_H);
    let pick_y = v.pick.then(|| pager_y.unwrap_or(tb_y) - SIDE_PICK_H);
    let flex_bottom = pick_y.or(pager_y).unwrap_or(tb_y);
    let flex_top = BAR_H + band_h;
    let flex_h = (flex_bottom - flex_top).max(0);

    match v.keep {
        Some(k) => keep_side(fonts, c, s, v, rect(0, flex_top, SIDE_INNER_W, flex_h), k),
        None if v.pick => {
            let lines = wrap(fonts, Face::SansBold, 22.0, PICK_TEXT, 202.0, 3);
            let total = lines.len() as i32 * 32;
            let top = flex_top + ((flex_h - total) / 2).max(0);
            for (i, line) in lines.iter().enumerate() {
                let r = rect(0, top + i as i32 * 32, SIDE_INNER_W, 32);
                centred(fonts, c, r, Face::SansBold, 22.0, line, 0);
            }
        }
        None => {}
    }
    if let Some(py) = pick_y {
        button(
            fonts,
            c,
            s,
            rect(8, py + 8, SIDE_INNER_W - 16, 76),
            &Btn {
                text: None,
                icon: Some(Ic::Ok),
                style: BtnStyle::Black,
                action: Action::PickOff,
                hold: Some(LABEL_DONE),
            },
        );
    }
    if let Some(py) = pager_y {
        pager_side(fonts, c, s, v, py);
    }
    side_buttons(fonts, c, s, v, tb_y);

    // The grid: landscape rows are always half the screen.
    let cover_h = cover_height(SIDE_ROW_H, grid_w);
    if v.tiles.is_empty() {
        empty_state(fonts, c, s, v, rect(grid_x, 0, grid_w, h));
    } else {
        grid(fonts, c, s, v, grid_x, 0, grid_w, SIDE_ROW_H, cover_h);
    }
}

/// How many icon buttons the top bar (or the side row) holds: turn, then Wi-Fi and Menu, or the lock.
fn bar_buttons(v: &HomeView) -> i32 {
    if v.kids {
        2
    } else {
        3
    }
}

/// The cover height for a grid row of `rh` pixels in a grid `grid_w` wide.
/// The prototype's formula: the row less 84 px of text and gaps, or the
/// width that fits three columns, whichever is smaller.
fn cover_height(rh: i32, grid_w: i32) -> i32 {
    let by_width = ((grid_w as f32 / 3.0 - 12.0) / 0.75).floor() as i32;
    (rh - 84).min(by_width).max(0)
}

/// A rectangle with its sizes clamped to be non-negative.
fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect {
        x,
        y,
        w: w.max(0) as u32,
        h: h.max(0) as u32,
    }
}

/// The title or toast, the status line under it, and the folder's back
/// button when there is one. `text_x` is the left edge of the title.
fn bar_title(
    fonts: &mut Fonts,
    c: &mut Canvas,
    s: &mut Scene,
    v: &HomeView,
    text_x: i32,
    max_w: i32,
    back: Option<(Rect, i32)>,
) {
    if let Some((r, chevron_x)) = back {
        icons::draw(
            fonts,
            c,
            Ic::Left,
            chevron_x,
            r.y + (r.h as i32 - CHEVRON_PX as i32) / 2,
            CHEVRON_PX,
            0,
        );
        s.push(r, Action::Up);
    }
    let base = baseline_for(fonts, TITLE_TOP, TITLE_LINE, Face::SansBold, TITLE_PX);
    let max_w = max_w.max(0) as f32;
    match toast_on_title(fonts, v.toast, max_w as i32) {
        // The app puts the tick in front of a success message. The font has no tick,
        // so it is drawn as the Ok icon, then the rest of the message.
        Some(t) if t.starts_with('✓') => {
            let icon = 22;
            let iy = TITLE_TOP + (TITLE_LINE as i32 - icon) / 2;
            icons::draw(fonts, c, Ic::Ok, text_x, iy, icon as u32, 0);
            let rest = t.trim_start_matches('✓').trim_start();
            let shown = fit_text(fonts, Face::SansBold, TITLE_PX, rest, max_w - 30.0);
            text(
                fonts,
                c,
                Face::SansBold,
                TITLE_PX,
                (text_x + 30) as f32,
                base,
                &shown,
                0,
            );
        }
        Some(t) => {
            let shown = fit_text(fonts, Face::SansBold, TITLE_PX, t, max_w);
            text(
                fonts,
                c,
                Face::SansBold,
                TITLE_PX,
                text_x as f32,
                base,
                &shown,
                0,
            );
        }
        None => {
            let shown = fit_text(fonts, Face::SansBold, TITLE_PX, v.title, max_w);
            text(
                fonts,
                c,
                Face::SansBold,
                TITLE_PX,
                text_x as f32,
                base,
                &shown,
                0,
            );
        }
    }
    status(
        fonts,
        c,
        v.status,
        text_x,
        STATUS_TOP,
        Align::Left,
        StatusSize::Stt,
    );
}

/// The toast when it fits the title line of `max_w` pixels (a tick takes 30 px
/// in front), else `None`: the title shows and the toast goes to a band.
fn toast_on_title<'a>(fonts: &mut Fonts, toast: Option<&'a str>, max_w: i32) -> Option<&'a str> {
    let t = toast?;
    let room = if t.starts_with('✓') {
        max_w - 30
    } else {
        max_w
    };
    let body = t.trim_start_matches('✓').trim_start();
    (text_w(fonts, Face::SansBold, TITLE_PX, body) as i32 <= room).then_some(t)
}

/// The lines of a toast that is too long for the title line, wrapped to `band_w`
/// pixels and at most `max_lines` lines. `None` when it fits the title.
fn band_for(
    fonts: &mut Fonts,
    toast: Option<&str>,
    title_w: i32,
    band_w: i32,
    max_lines: usize,
) -> Option<Vec<String>> {
    let t = toast?;
    if toast_on_title(fonts, Some(t), title_w).is_some() {
        return None;
    }
    let body = t.trim_start_matches('✓').trim_start();
    Some(wrap(
        fonts,
        Face::SansBold,
        TOAST_PX,
        body,
        band_w as f32,
        max_lines,
    ))
}

/// The height of a toast band of `lines` lines, rule included.
fn band_height(lines: usize) -> i32 {
    lines as i32 * TOAST_LINE + 2 * TOAST_PAD + 2
}

/// Draws a toast band: the lines at `x` 14 from `y`, with a rule under it.
fn toast_band(fonts: &mut Fonts, c: &mut Canvas, y: i32, w: i32, lines: &[String]) {
    for (i, line) in lines.iter().enumerate() {
        let top = y + TOAST_PAD + i as i32 * TOAST_LINE;
        let base = baseline_for(fonts, top, TOAST_LINE as u32, Face::SansBold, TOAST_PX);
        text(fonts, c, Face::SansBold, TOAST_PX, 14.0, base, line, 0);
    }
    hline(c, 0, y + band_height(lines.len()) - 2, w as u32, 2, 0);
}

/// The portrait top bar's icon buttons, from `right_x` to the right edge.
fn bar_buttons_portrait(
    fonts: &mut Fonts,
    c: &mut Canvas,
    s: &mut Scene,
    v: &HomeView,
    right_x: i32,
) {
    let mut x = right_x;
    let mut next = |ic: Ic, action: Action, label: &str| {
        let r = rect(x, 0, BAR_BTN_W, BAR_INNER_H);
        x += BAR_BTN_W;
        (r, ic, action, label.to_string())
    };
    let turn = next(Ic::TurnL, Action::Turn, LABEL_TURN_SIDEWAYS);
    let rest = if v.kids {
        vec![next(Ic::Lock, Action::Lock, LABEL_HOLD)]
    } else {
        vec![
            next(Ic::Wifi, Action::Wifi, LABEL_WIFI),
            next(Ic::Menu, Action::Menu, LABEL_MENU),
        ]
    };
    for (r, ic, action, label) in std::iter::once(turn).chain(rest) {
        icon_button(fonts, c, s, r, ic, action, &label, true);
    }
}

/// The landscape side bar's button row: turn, then Wi-Fi and Menu, or the lock.
fn side_buttons(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, v: &HomeView, tb_y: i32) {
    hline(c, 0, tb_y, SIDE_INNER_W as u32, 2, 0);
    let items: Vec<(Ic, Action, &str)> = if v.kids {
        vec![
            (Ic::TurnP, Action::Turn, LABEL_TURN_UPRIGHT),
            (Ic::Lock, Action::Lock, LABEL_HOLD),
        ]
    } else {
        vec![
            (Ic::TurnP, Action::Turn, LABEL_TURN_UPRIGHT),
            (Ic::Wifi, Action::Wifi, LABEL_WIFI),
            (Ic::Menu, Action::Menu, LABEL_MENU),
        ]
    };
    let n = items.len() as i32;
    let top = tb_y + 2;
    let inner_h = TB_H - 2;
    for (i, (ic, action, label)) in items.into_iter().enumerate() {
        let i = i as i32;
        let x0 = SIDE_INNER_W * i / n;
        let x1 = SIDE_INNER_W * (i + 1) / n;
        let r = rect(x0, top, x1 - x0, inner_h);
        let size = 46;
        icons::draw(
            fonts,
            c,
            ic,
            r.x + (r.w as i32 - size) / 2,
            r.y + (r.h as i32 - size) / 2,
            size as u32,
            0,
        );
        s.push_icon(r, action, label, true);
    }
}

/// The keep-reading card, portrait: the cover on the left, the title and the
/// progress bar on the right, all centred in its 148 px.
fn keep_portrait(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, y: i32, k: &Tile) {
    let w = c.width as i32;
    let inner_h = KEEP_H - 2;
    let cover_w = (KEEP_COVER_H as f32 * 0.75).round() as i32;
    draw_cover(
        fonts,
        c,
        &k.cover,
        rect(14, y + (inner_h - KEEP_COVER_H) / 2, cover_w, KEEP_COVER_H),
        k.finished,
    );
    let text_x = 14 + cover_w + 16;
    let text_w = w - 14 - text_x;
    let lines = wrap(
        fonts,
        Face::SansBold,
        KEEP_TITLE_PX,
        &k.title,
        text_w as f32,
        2,
    );
    let block = lines.len() as i32 * KEEP_TITLE_LINE + 6 + TILE_BAR_H;
    let top = y + (inner_h - block) / 2;
    for (i, line) in lines.iter().enumerate() {
        let base = baseline_for(
            fonts,
            top + i as i32 * KEEP_TITLE_LINE,
            KEEP_TITLE_LINE as u32,
            Face::SansBold,
            KEEP_TITLE_PX,
        );
        text(
            fonts,
            c,
            Face::SansBold,
            KEEP_TITLE_PX,
            text_x as f32,
            base,
            line,
            0,
        );
    }
    let bar_y = top + lines.len() as i32 * KEEP_TITLE_LINE + 6;
    progress(
        c,
        rect(text_x, bar_y, text_w, TILE_BAR_H),
        k.pct as f32 / 100.0,
    );
    // The prototype closes the card with a 2 px rule across the full width.
    fill(c, rect(0, y + KEEP_H - 2, w, 2), 0);
    s.push(rect(0, y, w, KEEP_H), Action::KeepReading);
}

/// The keep-reading card in the landscape side bar: the cover, its title and
/// the progress bar, one column centred in the space above the buttons.
fn keep_side(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, v: &HomeView, area: Rect, k: &Tile) {
    let cover_h = if v.pages > 1 { 220 } else { 270 };
    let cover_w = (cover_h as f32 * 0.75).round() as i32;
    let text_w = SIDE_INNER_W - 24;
    let lines = wrap(
        fonts,
        Face::SansBold,
        SIDE_KEEP_TITLE_PX,
        &k.title,
        text_w as f32,
        2,
    );
    let text_h = lines.len() as i32 * SIDE_KEEP_TITLE_LINE + 6 + TILE_BAR_H;
    let total = cover_h + 8 + text_h;
    let top = area.y + ((area.h as i32 - total) / 2).max(0);
    draw_cover(
        fonts,
        c,
        &k.cover,
        rect((SIDE_INNER_W - cover_w) / 2, top, cover_w, cover_h),
        k.finished,
    );
    let title_top = top + cover_h + 8;
    for (i, line) in lines.iter().enumerate() {
        let base = baseline_for(
            fonts,
            title_top + i as i32 * SIDE_KEEP_TITLE_LINE,
            SIDE_KEEP_TITLE_LINE as u32,
            Face::SansBold,
            SIDE_KEEP_TITLE_PX,
        );
        text(
            fonts,
            c,
            Face::SansBold,
            SIDE_KEEP_TITLE_PX,
            12.0,
            base,
            line,
            0,
        );
    }
    let bar_y = title_top + lines.len() as i32 * SIDE_KEEP_TITLE_LINE + 6;
    progress(c, rect(12, bar_y, text_w, TILE_BAR_H), k.pct as f32 / 100.0);
    s.push(area, Action::KeepReading);
}

/// The tiles of this page: three columns, two rows of `rh` pixels, starting
/// at (`x0`, `y0`) and `grid_w` wide. Each tile's touch area is its whole cell.
#[allow(clippy::too_many_arguments)]
fn grid(
    fonts: &mut Fonts,
    c: &mut Canvas,
    s: &mut Scene,
    v: &HomeView,
    x0: i32,
    y0: i32,
    grid_w: i32,
    rh: i32,
    cover_h: i32,
) {
    for (i, t) in v.tiles.iter().take(TILES_PER_PAGE).enumerate() {
        let (col, row) = ((i % 3) as i32, (i / 3) as i32);
        let cell_x = x0 + grid_w * col / 3;
        let cell_w = x0 + grid_w * (col + 1) / 3 - cell_x;
        let cell_y = y0 + row * rh;
        let cell = rect(cell_x, cell_y, cell_w, rh);

        let cover_w = (cover_h as f32 * 0.75).round() as i32;
        let cover_y = cell_y + TILE_TOP;
        draw_cover(
            fonts,
            c,
            &t.cover,
            rect(cell_x + (cell_w - cover_w) / 2, cover_y, cover_w, cover_h),
            t.finished,
        );

        // The progress bar is kept in its place for every tile, and drawn only on unfinished books.
        let bar_w = ((cell_w - 8) as f32 * 0.72).round() as i32;
        let bar_y = cover_y + cover_h + 4;
        let is_book = !matches!(t.cover, Cover::Folder { .. });
        if is_book && !t.finished && t.pct > 0 {
            progress(
                c,
                rect(cell_x + (cell_w - bar_w) / 2, bar_y, bar_w, TILE_BAR_H),
                t.pct as f32 / 100.0,
            );
        }

        let title_y = bar_y + TILE_BAR_H + 2;
        let lines = wrap(
            fonts,
            Face::SansBold,
            TILE_PX,
            &t.title,
            (cell_w - 8) as f32,
            TILE_TITLE_LINES,
        );
        for (j, line) in lines.iter().enumerate() {
            let line_rect = rect(
                cell_x + 4,
                title_y + j as i32 * TILE_LINE,
                cell_w - 8,
                TILE_LINE,
            );
            centred(fonts, c, line_rect, Face::SansBold, TILE_PX, line, 0);
        }
        s.push(cell, Action::Tile(v.first + i));
    }
}

/// The portrait pager: prev, "1 / 3", the black OK in pick mode, next. The
/// items share the row equally.
fn pager_portrait(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, v: &HomeView, y: i32) {
    let mut items = Vec::new();
    if v.pages > 1 {
        items.push(PagerItem::Prev);
        items.push(PagerItem::Count);
    }
    if v.pick {
        items.push(PagerItem::Pick);
    }
    if v.pages > 1 {
        items.push(PagerItem::Next);
    }
    let n = items.len() as f32;
    if n == 0.0 {
        return;
    }
    // Padding 8 px each side, 12 px gaps: the same arithmetic as the flex row.
    let total = 584.0 - 12.0 * (n - 1.0);
    let share = total / n;
    for (i, item) in items.into_iter().enumerate() {
        let x = (8.0 + i as f32 * (share + 12.0)).round() as i32;
        let r = rect(x, y + 1, share.round() as i32, PAGER_BTN_H);
        match item {
            PagerItem::Count => {
                let label = format!("{} / {}", v.page + 1, v.pages);
                centred(fonts, c, r, Face::SansBold, 22.0, &label, 0);
            }
            PagerItem::Prev => pager_button(fonts, c, s, v, r, Ic::Left, PagerAction::Prev),
            PagerItem::Next => pager_button(fonts, c, s, v, r, Ic::Right, PagerAction::Next),
            PagerItem::Pick => {
                button(
                    fonts,
                    c,
                    s,
                    r,
                    &Btn {
                        text: None,
                        icon: Some(Ic::Ok),
                        style: BtnStyle::Black,
                        action: Action::PickOff,
                        hold: Some(LABEL_DONE),
                    },
                );
            }
        }
    }
}

/// One item of the pager, in order.
enum PagerItem {
    Prev,
    Count,
    Pick,
    Next,
}

/// Which page button a pager arrow turns.
#[derive(Clone, Copy)]
enum PagerAction {
    Prev,
    Next,
}

/// A bordered arrow button of the portrait pager. The first page has no
/// previous and the last has no next; those are greyed out but still take the touch.
fn pager_button(
    fonts: &mut Fonts,
    c: &mut Canvas,
    s: &mut Scene,
    v: &HomeView,
    r: Rect,
    ic: Ic,
    which: PagerAction,
) {
    let (action, label, enabled) = match which {
        PagerAction::Prev => (Action::LibPrev, LABEL_BACK, v.page > 0),
        PagerAction::Next => (Action::LibNext, LABEL_MORE, v.page + 1 < v.pages),
    };
    button(
        fonts,
        c,
        s,
        r,
        &Btn {
            text: None,
            icon: Some(ic),
            style: if enabled {
                BtnStyle::Normal
            } else {
                BtnStyle::Disabled
            },
            action,
            hold: Some(label),
        },
    );
}

/// The landscape pager under the card: two bare arrows and the count, with a
/// grey rule above. Its arrows have no frame, as in the prototype.
fn pager_side(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, v: &HomeView, y: i32) {
    hline(c, 0, y, SIDE_INNER_W as u32, 2, 153);
    let top = y + 4;
    let cell = 70;
    let xs = [6, 80, 154];
    let arrow = |fonts: &mut Fonts,
                 c: &mut Canvas,
                 s: &mut Scene,
                 x: i32,
                 ic: Ic,
                 enabled: bool,
                 action: Action,
                 label: &str| {
        let r = rect(x, top, cell, PAGER_BTN_H);
        let ink = if enabled { 0 } else { DISABLED_TEXT };
        icons::draw(
            fonts,
            c,
            ic,
            r.x + (r.w as i32 - 42) / 2,
            r.y + (r.h as i32 - 42) / 2,
            42,
            ink,
        );
        s.push_icon(r, action, label, enabled);
    };
    arrow(
        fonts,
        c,
        s,
        xs[0],
        Ic::Left,
        v.page > 0,
        Action::LibPrev,
        LABEL_BACK,
    );
    let label = format!("{} / {}", v.page + 1, v.pages);
    centred(
        fonts,
        c,
        rect(xs[1], top, cell, PAGER_BTN_H),
        Face::SansBold,
        22.0,
        &label,
        0,
    );
    arrow(
        fonts,
        c,
        s,
        xs[2],
        Ic::Right,
        v.page + 1 < v.pages,
        Action::LibNext,
        LABEL_MORE,
    );
}

/// The empty state: "No books here yet." and, unless the lock is on, a Wi-Fi
/// button under it. The block is centred in `area`.
fn empty_state(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, v: &HomeView, area: Rect) {
    let text_w = text_width(fonts, EMPTY_TEXT);
    let wifi = !v.kids;
    let inner_w = if wifi { text_w.max(88) } else { text_w };
    let block_w = inner_w + 2 * EMPTY_PAD;
    let block_h = 2 * EMPTY_PAD + EMPTY_LINE as i32 + if wifi { 14 + 80 } else { 0 };
    let x = area.x + (area.w as i32 - block_w) / 2;
    let y = area.y + (area.h as i32 - block_h) / 2;
    let content_x = x + EMPTY_PAD;
    let base = baseline_for(fonts, y + EMPTY_PAD, EMPTY_LINE, Face::Sans, EMPTY_PX);
    let shown_x = content_x as f32 + (inner_w - text_w) as f32 / 2.0;
    text(fonts, c, Face::Sans, EMPTY_PX, shown_x, base, EMPTY_TEXT, 0);
    if wifi {
        let bx = content_x + (inner_w - 88) / 2;
        let by = y + EMPTY_PAD + EMPTY_LINE as i32 + 14;
        icon_button(
            fonts,
            c,
            s,
            rect(bx, by, 88, 80),
            Ic::Wifi,
            Action::Wifi,
            LABEL_WIFI,
            true,
        );
    }
}

/// The width in pixels of `s` in the empty-state face.
fn text_width(fonts: &mut Fonts, s: &str) -> i32 {
    crate::kit::widgets::text_w(fonts, Face::Sans, EMPTY_PX, s) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_height_follows_the_prototype_formula() {
        // Portrait with a card: rh = (800 - 80 - 148) / 2 = 286, so 286 - 84 = 202.
        assert_eq!(cover_height(286, 600), 202);
        // Landscape rows are 300 px: the width limit (236) is the smaller one.
        assert_eq!(cover_height(300, 568), 216);
        assert_eq!(cover_height(0, 600), 0);
    }

    #[test]
    fn rect_clamps_negative_sizes() {
        assert_eq!(
            rect(1, 2, -5, 7),
            Rect {
                x: 1,
                y: 2,
                w: 0,
                h: 7
            }
        );
    }
}

#[cfg(test)]
mod toast_band_tests {
    use super::*;

    const KEEP_AWAKE: &str = "Keep-awake not confirmed. Menu, then Exit to Kindle.";

    #[test]
    fn a_short_toast_stays_on_the_title_line() {
        let mut fonts = Fonts::new();
        assert!(band_for(&mut fonts, Some("✓ Moved"), 308, 576, 2).is_none());
        assert!(band_for(&mut fonts, None, 308, 576, 2).is_none());
    }

    #[test]
    fn a_long_safety_toast_is_wrapped_into_whole_lines_not_cut() {
        let mut fonts = Fonts::new();
        // Portrait: a full-width band of two lines holds the whole message.
        let lines =
            band_for(&mut fonts, Some(KEEP_AWAKE), 308, 576, 2).expect("too long for the title");
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines.iter().all(|l| !l.ends_with('…')), "{lines:?}");
        assert_eq!(lines.join(" "), KEEP_AWAKE);
        // Landscape: the side bar's band holds it too, in at most four lines.
        let side =
            band_for(&mut fonts, Some(KEEP_AWAKE), 210, 210, TOAST_LINES_SIDE).expect("too long");
        assert!(side.len() <= TOAST_LINES_SIDE);
        assert!(side.iter().all(|l| !l.ends_with('…')), "{side:?}");
        assert_eq!(side.join(" "), KEEP_AWAKE);
    }

    #[test]
    fn the_band_is_as_high_as_its_lines() {
        assert_eq!(band_height(2), 2 * TOAST_LINE + 2 * TOAST_PAD + 2);
    }
}
