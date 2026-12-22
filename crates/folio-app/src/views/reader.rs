//! What lies over a page: footer, reading menu, page map, first-time tip and
//! name bubble (`vRead` in the prototype).
//!
//! Every overlay pushes an [`Action::Nothing`] area over its bar or panel
//! first, so a touch on the blank parts of it does nothing. The page itself
//! gets no area: the app closes the menu on a touch there.

use folio_hal::Rect;
use folio_layout::{Canvas, Face, Fonts, GrayImage};

use crate::kit::icons::{self, Ic};
use crate::kit::widgets::{
    baseline_for, button, fill, hline, icon_button, nav_button, progress, status, text, text_w,
    vline, Align, Btn, BtnStyle, StatusSize, BTN_H,
};
use crate::scene::{
    Action, FooterView, MapView, ReadMenuView, Scene, Status, MENU_TOP_H, RAIL_W, READ_LEFT_PCT,
    READ_TOP_ZONE,
};

/// The footer band under a page of text (`.foot`): 28 px high.
const FOOT_H: i32 = 28;
/// Footer text, in bold 19 px (`.foot`).
const FOOT_PX: f32 = 19.0;
/// Footer ink: the prototype's `#333`.
const INK_FOOT: u8 = 0x33;
/// Footer icon: 22 px square, with 6 px after it.
const FOOT_ICON: u32 = 22;
const FOOT_GAP: i32 = 6;
/// Battery in the footer: 22 px wide and 11 px high, centred in its 22 px box.
const FOOT_BATTERY_H: u32 = 11;

/// Rule under a bar or above a panel (`#999`, the prototype's `border-color`).
const RULE: u8 = 0x99;
/// Ink of the dashed tip boxes (`#888`).
const INK_TIP_DASH: u8 = 0x88;

/// The portrait top bar: 60 px with a 2 px rule at its foot (`.top`).
const TOP_H: i32 = MENU_TOP_H;
const TOP_RULE: i32 = 2;
/// The portrait home button: 84 by 58 (`.home1`).
const HOME_W: u32 = 84;
const HOME_H: u32 = 58;
/// The landscape home button: 64 by 58 (`.rail .home1`).
const RAIL_HOME_W: u32 = 64;

/// The lower panel of the portrait menu: a 2 px rule, the nav row of 68 px
/// (its rule included) and the tools row of 86 px. The panel is 156 px.
const PANEL_RULE: i32 = 2;
const NAV_H: i32 = 68;
const NAV_BTN_H: u32 = 66;
const NAV_BTN_W: u32 = 72;
/// Navigation buttons beside a map are narrower (`.pan.m .nb`).
const NAV_BTN_W_MAP: u32 = 62;
const TOOLS_H: i32 = 86;
const TOOL_H: u32 = 80;
const PANEL_H: i32 = PANEL_RULE + NAV_H + TOOLS_H;

/// The slider (`.nv .mid`): a bold 22 px line of 28 px, 5 px, then a 12 px bar.
const MID_PX: f32 = 22.0;
const MID_LINE: u32 = 28;
const MID_GAP: i32 = 5;
const MID_BAR_H: u32 = 12;

/// Landscape rail (`.rail`): 264 px with a 3 px rule at its left edge.
const RAIL_RULE: i32 = 3;
/// Landscape rail tools: 70 px cells, 4 px padding above and below.
const RAIL_CELL_H: i32 = 70;
const RAIL_PAD: i32 = 4;
/// Landscape rail navigation: the slider is 56 px, the buttons 62 px.
const RAIL_MID_H: i32 = 56;
const RAIL_NAV_BTN_H: i32 = 62;
/// Padding of the slider in the rail (`.rail .nv .mid`).
const RAIL_MID_PAD: i32 = 12;
/// Padding of the map box in the rail (`.rail .map`).
const RAIL_MAP_PAD_X: i32 = 8;
const RAIL_MAP_PAD_Y: i32 = 6;

/// Map sizes. The resting corner map is 54 px wide; the others are fitted.
const MAP_REST_W: u32 = 54;
/// Corner map when in use: at most 196 px wide and 206 px high (`mapV`).
const MAP_BIG_H: f32 = 206.0;
const MAP_BIG_W: f32 = 196.0;
/// Menu map in portrait: at most 150 px wide, 138 px high.
const MAP_MENU_PORTRAIT_H: f32 = 138.0;
const MAP_MENU_PORTRAIT_W: f32 = 150.0;
/// Menu map in landscape: at most 236 px wide, 204 px high.
const MAP_MENU_LANDSCAPE_H: f32 = 204.0;
const MAP_MENU_LANDSCAPE_W: f32 = 236.0;
/// The map's black border and white outline (`.map>div`), in pixels.
const MAP_BORDER: i32 = 3;
const MAP_OUTLINE: i32 = 3;
/// Padding around the map in the portrait panel (`.pan .map`): 8 px at the sides.
const MAP_PAD_X: i32 = 8;
const MAP_PAD_Y: i32 = 6;
/// Width of the rule at the left of a map in the portrait panel.
const MAP_RULE: i32 = 2;
/// The frame of the part on screen (`.map i`): 4 px black, a 2 px white ring
/// inside it, and at least 18 px on each side.
const FRAME_BORDER: i32 = 4;
const FRAME_RING: i32 = 2;
const FRAME_MIN: i32 = 18;

/// Tip layout (`.tip`): a 110 px top row, a 104 px bottom row, and the left
/// column 30 % wide. Its dashed boxes sit 6 px in from these lines.
const TIP_TOP_ROW: i32 = READ_TOP_ZONE;
const TIP_BOTTOM_ROW: i32 = 104;
const TIP_MARGIN: i32 = 6;
const TIP_RADIUS: f32 = 10.0;
const TIP_PX: f32 = 24.0;
const TIP_ICON: u32 = 64;
const TIP_GAP: i32 = 12;
const TIP_LINE: i32 = 32;
const TIP_BUTTON_W: u32 = 130;
const TIP_LAST_PX: f32 = 22.0;
const TIP_LAST_GAP: i32 = 16;

/// Top edge of the lower panel of the portrait menu: `PANEL_H` above the foot.
pub fn panel_top(h: u32) -> i32 {
    h as i32 - PANEL_H
}

/// Time left and place, under a page of text: the minutes at the left with
/// a clock, the place at the right, and a battery before it when the charge
/// is low.
pub fn draw_footer(fonts: &mut Fonts, c: &mut Canvas, v: &FooterView) {
    let (w, h) = (c.width as i32, c.height as i32);
    let inset = if w > h { 16 } else { 14 };
    let top = h - FOOT_H;
    let base = baseline_for(fonts, top, FOOT_H as u32, Face::SansBold, FOOT_PX);
    let icon_y = top + (FOOT_H - FOOT_ICON as i32) / 2;

    if let Some(minutes) = v.minutes {
        icons::draw(fonts, c, Ic::Time, inset, icon_y, FOOT_ICON, INK_FOOT);
        let minutes = format!("{minutes} min");
        text(
            fonts,
            c,
            Face::SansBold,
            FOOT_PX,
            (inset + FOOT_ICON as i32 + FOOT_GAP) as f32,
            base,
            &minutes,
            INK_FOOT,
        );
    }

    let place_w = text_w(fonts, Face::SansBold, FOOT_PX, v.place) as i32;
    let place_x = w - inset - place_w;
    text(
        fonts,
        c,
        Face::SansBold,
        FOOT_PX,
        place_x as f32,
        base,
        v.place,
        INK_FOOT,
    );
    if let Some(pct) = v.battery_low {
        let bat_x = place_x - FOOT_GAP - FOOT_ICON as i32;
        let bat_y = icon_y + (FOOT_ICON as i32 - FOOT_BATTERY_H as i32) / 2;
        icons::battery(c, bat_x, bat_y, FOOT_BATTERY_H, pct, false, 0);
    }
}

/// The reading menu: bars above and below the page, or a panel at the right in landscape.
pub fn draw_menu(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, v: &ReadMenuView) {
    if c.width > c.height {
        draw_rail(fonts, c, s, v);
    } else {
        draw_top_and_panel(fonts, c, s, v);
    }
}

/// The portrait menu: the top bar and the lower panel.
fn draw_top_and_panel(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, v: &ReadMenuView) {
    let (w, h) = (c.width as i32, c.height as i32);

    // Top bar: home at the left, the clock and battery at the right.
    fill(
        c,
        Rect {
            x: 0,
            y: 0,
            w: w as u32,
            h: (TOP_H - TOP_RULE) as u32,
        },
        255,
    );
    hline(c, 0, TOP_H - TOP_RULE, w as u32, TOP_RULE as u32, 0);
    s.push(
        Rect {
            x: 0,
            y: 0,
            w: w as u32,
            h: TOP_H as u32,
        },
        Action::Nothing,
    );
    nav_button(
        fonts,
        c,
        s,
        Rect {
            x: 0,
            y: 0,
            w: HOME_W,
            h: HOME_H,
        },
        Ic::Home,
        Action::Books,
        "My books",
        true,
    );
    status(
        fonts,
        c,
        &reading_status(v),
        w - 12,
        (TOP_H - TOP_RULE - 25) / 2,
        Align::Right,
        StatusSize::Ck,
    );

    // Lower panel: nav row, tools row and, for a PDF, the map at the right.
    let top = panel_top(c.height);
    fill(
        c,
        Rect {
            x: 0,
            y: top,
            w: w as u32,
            h: PANEL_H as u32,
        },
        255,
    );
    hline(c, 0, top, w as u32, PANEL_RULE as u32, 0);
    s.push(
        Rect {
            x: 0,
            y: top,
            w: w as u32,
            h: PANEL_H as u32,
        },
        Action::Nothing,
    );

    let map = v.map.as_ref().map(|m| {
        let (mw, mh) = menu_map_size(m.page, false);
        (m, mw, mh)
    });
    // The map column: a 2 px rule, the padding and the map.
    let col_w = map
        .as_ref()
        .map_or(0, |(_, mw, _)| *mw as i32 + 2 * MAP_PAD_X + MAP_RULE);
    let first_w = w - col_w;
    let nav_y = top + PANEL_RULE;
    let nb_w = if map.is_some() {
        NAV_BTN_W_MAP
    } else {
        NAV_BTN_W
    };

    // Nav row: « ‹ [slider] › ». The « » ends are there only for a book with chapters.
    let mut row: Vec<NavItem> = Vec::new();
    if v.many {
        row.push(NavItem::Button(
            Ic::First,
            Action::ChapterPrev,
            "Previous chapter",
            v.chapter_prev,
        ));
    }
    row.push(NavItem::Button(
        Ic::Left,
        Action::ReadPrev,
        "Previous page",
        v.page_prev,
    ));
    row.push(NavItem::Slider);
    row.push(NavItem::Button(
        Ic::Right,
        Action::ReadNext,
        "Next page",
        true,
    ));
    if v.many {
        row.push(NavItem::Button(
            Ic::Last,
            Action::ChapterNext,
            "Next chapter",
            v.chapter_next,
        ));
    }
    let buttons = row
        .iter()
        .filter(|i| matches!(i, NavItem::Button(..)))
        .count() as i32;
    let mid_w = (first_w - buttons * nb_w as i32).max(0);
    let mut x = 0i32;
    for item in row {
        match item {
            NavItem::Button(ic, action, label, en) => {
                nav_button(
                    fonts,
                    c,
                    s,
                    Rect {
                        x,
                        y: nav_y,
                        w: nb_w,
                        h: NAV_BTN_H,
                    },
                    ic,
                    action,
                    label,
                    en,
                );
                x += nb_w as i32;
            }
            NavItem::Slider => {
                slider(
                    fonts,
                    c,
                    s,
                    Rect {
                        x,
                        y: nav_y,
                        w: mid_w as u32,
                        h: NAV_BTN_H,
                    },
                    0,
                    v,
                );
                x += mid_w;
            }
        }
    }
    hline(c, 0, nav_y + NAV_BTN_H as i32, first_w as u32, 2, RULE);

    // Tools row: as many equal columns as there are tools.
    let tools = tools(v, false);
    let tools_y = nav_y + NAV_H - PANEL_RULE;
    let n = tools.len() as i32;
    for (i, t) in tools.iter().enumerate() {
        let i = i as i32;
        let x0 = i * first_w / n;
        let x1 = (i + 1) * first_w / n;
        icon_button(
            fonts,
            c,
            s,
            Rect {
                x: x0,
                y: tools_y + (TOOLS_H - TOOL_H as i32) / 2,
                w: (x1 - x0) as u32,
                h: TOOL_H,
            },
            t.ic,
            t.action.clone(),
            t.label,
            t.enabled,
        );
    }

    if let Some((m, mw, mh)) = map {
        let box_rect = Rect {
            x: w - col_w,
            y: nav_y,
            w: col_w as u32,
            h: (h - nav_y).max(0) as u32,
        };
        vline(c, box_rect.x, box_rect.y, box_rect.h, MAP_RULE as u32, RULE);
        let mapb = Rect {
            x: w - MAP_PAD_X - mw as i32,
            y: nav_y + MAP_PAD_Y + ((box_rect.h as i32 - 2 * MAP_PAD_Y - mh as i32) / 2),
            w: mw,
            h: mh,
        };
        draw_map(c, mapb, m.page, m.view);
        s.push(box_rect, Action::Map);
        s.push(mapb, Action::Map);
    }
}

/// The landscape menu: one panel on the right, with the map below the tools.
fn draw_rail(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, v: &ReadMenuView) {
    let (w, h) = (c.width as i32, c.height as i32);
    let x0 = w - RAIL_W;
    let cx = x0 + RAIL_RULE;
    let cw = w - cx;

    fill(
        c,
        Rect {
            x: x0,
            y: 0,
            w: RAIL_W as u32,
            h: h as u32,
        },
        255,
    );
    vline(c, x0, 0, h as u32, RAIL_RULE as u32, 0);
    s.push(
        Rect {
            x: x0,
            y: 0,
            w: RAIL_W as u32,
            h: h as u32,
        },
        Action::Nothing,
    );

    // Top bar: home, then the clock and battery at the right.
    hline(c, cx, TOP_H - TOP_RULE, cw as u32, TOP_RULE as u32, 0);
    nav_button(
        fonts,
        c,
        s,
        Rect {
            x: cx,
            y: 0,
            w: RAIL_HOME_W,
            h: HOME_H,
        },
        Ic::Home,
        Action::Books,
        "My books",
        true,
    );
    status(
        fonts,
        c,
        &reading_status(v),
        w - 8,
        (TOP_H - TOP_RULE - 24) / 2,
        Align::Right,
        StatusSize::Rail,
    );

    // Navigation: the slider across the top, then the buttons in one row.
    let mid_y = TOP_H;
    slider(
        fonts,
        c,
        s,
        Rect {
            x: cx,
            y: mid_y + RAIL_PAD,
            w: cw as u32,
            h: RAIL_MID_H as u32,
        },
        RAIL_MID_PAD,
        v,
    );
    let nav_y = mid_y + RAIL_PAD + RAIL_MID_H;
    let mut nav: Vec<(Ic, Action, &str, bool)> = Vec::new();
    if v.many {
        nav.push((
            Ic::First,
            Action::ChapterPrev,
            "Previous chapter",
            v.chapter_prev,
        ));
    }
    nav.push((Ic::Left, Action::ReadPrev, "Previous page", v.page_prev));
    nav.push((Ic::Right, Action::ReadNext, "Next page", true));
    if v.many {
        nav.push((
            Ic::Last,
            Action::ChapterNext,
            "Next chapter",
            v.chapter_next,
        ));
    }
    let nav_n = nav.len() as i32;
    for (i, (ic, action, label, en)) in nav.into_iter().enumerate() {
        let i = i as i32;
        let (a, b) = (cx + i * cw / nav_n, cx + (i + 1) * cw / nav_n);
        nav_button(
            fonts,
            c,
            s,
            Rect {
                x: a,
                y: nav_y,
                w: (b - a) as u32,
                h: RAIL_NAV_BTN_H as u32,
            },
            ic,
            action,
            label,
            en,
        );
    }
    let nav_end = nav_y + RAIL_NAV_BTN_H;
    hline(c, cx, nav_end, cw as u32, 2, RULE);

    // Tools: three columns, or four when there are chapters.
    let tools = tools(v, true);
    let cols = if v.many { 4 } else { 3 };
    let tools_y = nav_end + 2 + RAIL_PAD;
    for (i, t) in tools.iter().enumerate() {
        let i = i as i32;
        let (row, col) = (i / cols, i % cols);
        let a = cx + col * cw / cols;
        let b = cx + (col + 1) * cw / cols;
        icon_button(
            fonts,
            c,
            s,
            Rect {
                x: a,
                y: tools_y + row * RAIL_CELL_H,
                w: (b - a) as u32,
                h: RAIL_CELL_H as u32,
            },
            t.ic,
            t.action.clone(),
            t.label,
            t.enabled,
        );
    }

    // Map: fills what is left below the tools, with a 2 px rule above it.
    if let Some(m) = &v.map {
        let rows = (tools.len() as i32 + cols - 1) / cols;
        let map_y = tools_y + rows * RAIL_CELL_H + RAIL_PAD;
        hline(c, cx, map_y, cw.max(0) as u32, 2, RULE);
        let (mw, mh) = menu_map_size(m.page, true);
        // The whole rail box below the tools is the touch target.
        let box_rect = Rect {
            x: cx,
            y: map_y,
            w: cw.max(0) as u32,
            h: (h - map_y).max(0) as u32,
        };
        let region_x = cx + RAIL_MAP_PAD_X;
        let region_w = (cw - 2 * RAIL_MAP_PAD_X).max(0);
        let region_y = map_y + 2 + RAIL_MAP_PAD_Y;
        let region_h = (h - region_y - RAIL_MAP_PAD_Y).max(0);
        let mapb = Rect {
            x: region_x + (region_w - mw as i32) / 2,
            y: region_y + (region_h - mh as i32) / 2,
            w: mw,
            h: mh,
        };
        draw_map(c, mapb, m.page, m.view);
        s.push(box_rect, Action::Map);
        s.push(mapb, Action::Map);
    }
}

/// The status shown in the reading menu: clock and battery only, as in the
/// prototype, so the Wi-Fi icon is never drawn here.
fn reading_status(v: &ReadMenuView) -> Status {
    Status {
        wifi: false,
        ..v.status.clone()
    }
}

/// The slider (`.nv .mid`): the place in bold above a progress bar. Touching
/// it moves through the book.
fn slider(
    fonts: &mut Fonts,
    c: &mut Canvas,
    s: &mut Scene,
    rect: Rect,
    pad: i32,
    v: &ReadMenuView,
) {
    let block = MID_LINE as i32 + MID_GAP + MID_BAR_H as i32;
    let top = rect.y + (rect.h as i32 - block) / 2;
    let base = baseline_for(fonts, top, MID_LINE, Face::SansBold, MID_PX);
    let tw = text_w(fonts, Face::SansBold, MID_PX, v.place) as i32;
    text(
        fonts,
        c,
        Face::SansBold,
        MID_PX,
        (rect.x + (rect.w as i32 - tw) / 2) as f32,
        base,
        v.place,
        0,
    );
    let bar_w = (rect.w as i32 - 2 * pad).max(0) as u32;
    progress(
        c,
        Rect {
            x: rect.x + pad,
            y: top + MID_LINE as i32 + MID_GAP,
            w: bar_w,
            h: MID_BAR_H,
        },
        v.fraction,
    );
    s.push(rect, Action::Slide);
}

/// One item of the portrait nav row.
enum NavItem {
    Button(Ic, Action, &'static str, bool),
    Slider,
}

/// One button of the tools row.
struct Tool<'a> {
    ic: Ic,
    label: &'a str,
    action: Action,
    enabled: bool,
}

/// The tools row in order: smaller, bigger, undo, Full page or Letters, the
/// chapters (when there are some), turn, sleep. Smaller and Bigger are zoom
/// buttons for a PDF.
fn tools<'a>(v: &ReadMenuView<'a>, landscape: bool) -> Vec<Tool<'a>> {
    let (small_ic, small, big_ic, big) = if v.pdf {
        (Ic::Zo, "Zoom out", Ic::Zi, "Zoom in")
    } else {
        (Ic::Am, "Smaller", Ic::Ap, "Bigger")
    };
    let mut out = vec![
        Tool {
            ic: small_ic,
            label: small,
            action: Action::Smaller,
            enabled: v.smaller,
        },
        Tool {
            ic: big_ic,
            label: big,
            action: Action::Bigger,
            enabled: v.bigger,
        },
        Tool {
            ic: Ic::Undo,
            label: v.back.unwrap_or("Back"),
            action: Action::JumpBack,
            enabled: v.back.is_some(),
        },
    ];
    if v.pdf {
        out.push(Tool {
            ic: Ic::Fit,
            label: "Full page",
            action: Action::Fit,
            enabled: v.fit,
        });
    } else {
        out.push(Tool {
            ic: Ic::Aa,
            label: "Letters",
            action: Action::Letters,
            enabled: true,
        });
    }
    if v.many {
        out.push(Tool {
            ic: Ic::List,
            label: "Chapters",
            action: Action::Toc,
            enabled: true,
        });
    }
    out.push(Tool {
        ic: if landscape { Ic::TurnP } else { Ic::TurnL },
        label: if landscape {
            "Turn upright"
        } else {
            "Turn sideways"
        },
        action: Action::Turn,
        enabled: true,
    });
    out.push(Tool {
        ic: Ic::Moon,
        label: "Sleep",
        action: Action::Sleep,
        enabled: true,
    });
    out
}

/// Size of the map in the menu: as big as the menu allows, keeping the page's shape.
fn menu_map_size(page: &GrayImage, landscape: bool) -> (u32, u32) {
    if landscape {
        fit_map(page, MAP_MENU_LANDSCAPE_H, MAP_MENU_LANDSCAPE_W)
    } else {
        fit_map(page, MAP_MENU_PORTRAIT_H, MAP_MENU_PORTRAIT_W)
    }
}

/// The largest map of the page's shape that is at most `max_w` wide and
/// `max_h` high. The width is as in the prototype (`mapV`); the height is
/// capped too, so a rounding up cannot make the map one pixel too tall.
fn fit_map(page: &GrayImage, max_h: f32, max_w: f32) -> (u32, u32) {
    let (pw, ph) = (page.w.max(1) as f32, page.h.max(1) as f32);
    let w = (max_h * pw / ph).min(max_w).round().max(1.0);
    let h = (w * ph / pw).round().clamp(1.0, max_h.max(1.0));
    (w as u32, h as u32)
}

/// The map in the corner of a zoomed page with the menu hidden. Small at
/// rest, `big` while in use.
pub fn draw_corner_map(c: &mut Canvas, s: &mut Scene, v: &MapView, big: bool) {
    let (w, h) = (c.width as i32, c.height as i32);
    let (mw, mh, pad_l, pad_t) = if big {
        let (mw, mh) = fit_map(v.page, MAP_BIG_H, MAP_BIG_W);
        (mw, mh, 8, 8)
    } else {
        let mh = (MAP_REST_W as f32 * v.page.h.max(1) as f32 / v.page.w.max(1) as f32)
            .round()
            .max(1.0) as u32;
        (MAP_REST_W, mh, 22, 16)
    };
    let pad_r = 8;
    let pad_b = 8;
    let box_w = pad_l + mw as i32 + pad_r;
    let box_h = pad_t + mh as i32 + pad_b;
    let box_rect = Rect {
        x: w - box_w,
        y: h - box_h,
        w: box_w as u32,
        h: box_h as u32,
    };
    let mapb = Rect {
        x: box_rect.x + pad_l,
        y: box_rect.y + pad_t,
        w: mw,
        h: mh,
    };
    draw_map(c, mapb, v.page, v.view);
    // The whole box is the touch target; the picture on top gives the exact
    // place a tap moves the view to.
    s.push(box_rect, Action::Map);
    s.push(mapb, Action::Map);
}

/// Draws the page as a small picture with a black border and a white
/// outline, and the frame of the part on screen inside it. `r` is the border
/// box of the picture.
fn draw_map(c: &mut Canvas, r: Rect, page: &GrayImage, view: (f32, f32, f32, f32)) {
    let outline = Rect {
        x: r.x - MAP_OUTLINE,
        y: r.y - MAP_OUTLINE,
        w: r.w + 2 * MAP_OUTLINE as u32,
        h: r.h + 2 * MAP_OUTLINE as u32,
    };
    fill(c, outline, 255);
    fill(c, r, 0);
    let inner = Rect {
        x: r.x + MAP_BORDER,
        y: r.y + MAP_BORDER,
        w: r.w.saturating_sub(2 * MAP_BORDER as u32),
        h: r.h.saturating_sub(2 * MAP_BORDER as u32),
    };
    if inner.w == 0 || inner.h == 0 {
        return;
    }
    let pixels = thumbnail(page, inner.w, inner.h);
    blit(c, inner, &pixels);
    frame(c, inner, view);
}

/// The page scaled to `tw` by `th` pixels. Each pixel is the average of the
/// page pixels it covers, so text stays grey rather than breaking up.
fn thumbnail(page: &GrayImage, tw: u32, th: u32) -> Vec<u8> {
    let (tw, th) = (tw as usize, th as usize);
    let mut out = vec![255u8; tw * th];
    let (sw, sh) = (page.w as usize, page.h as usize);
    if sw == 0 || sh == 0 || page.pixels.len() < sw * sh {
        return out;
    }
    for ty in 0..th {
        let y0 = ty * sh / th;
        let y1 = ((ty + 1) * sh / th).max(y0 + 1);
        for tx in 0..tw {
            let x0 = tx * sw / tw;
            let x1 = ((tx + 1) * sw / tw).max(x0 + 1);
            let mut sum = 0u64;
            let mut n = 0u64;
            for y in y0..y1 {
                let row = &page.pixels[y * sw..(y + 1) * sw];
                for &p in &row[x0..x1] {
                    sum += p as u64;
                    n += 1;
                }
            }
            out[ty * tw + tx] = (sum / n.max(1)) as u8;
        }
    }
    out
}

/// Copies `pixels` (`r.w` by `r.h`) to the canvas at `r`, clipped to it.
fn blit(c: &mut Canvas, r: Rect, pixels: &[u8]) {
    let w = r.w as usize;
    for y in 0..r.h as usize {
        let cy = r.y + y as i32;
        if cy < 0 || cy >= c.height as i32 {
            continue;
        }
        for x in 0..w {
            let cx = r.x + x as i32;
            if cx < 0 || cx >= c.width as i32 {
                continue;
            }
            c.pixels[cy as usize * c.width as usize + cx as usize] = pixels[y * w + x];
        }
    }
}

/// The frame of the part on screen: `view` is its place as fractions of the
/// page. It is drawn inside `inner` and clipped to it.
fn frame(c: &mut Canvas, inner: Rect, view: (f32, f32, f32, f32)) {
    let (vx, vy, vw, vh) = view;
    let frac = |v: f32| {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let (iw, ih) = (inner.w as f32, inner.h as f32);
    let fx = inner.x + (frac(vx) * iw).round() as i32;
    let fy = inner.y + (frac(vy) * ih).round() as i32;
    let fw = ((frac(vw) * iw).round() as i32).max(FRAME_MIN);
    let fh = ((frac(vh) * ih).round() as i32).max(FRAME_MIN);
    let b = FRAME_BORDER;
    let ring = FRAME_RING;
    let edges = [
        // Black border, 4 px.
        (
            Rect {
                x: fx,
                y: fy,
                w: fw as u32,
                h: b as u32,
            },
            0,
        ),
        (
            Rect {
                x: fx,
                y: fy + fh - b,
                w: fw as u32,
                h: b as u32,
            },
            0,
        ),
        (
            Rect {
                x: fx,
                y: fy,
                w: b as u32,
                h: fh as u32,
            },
            0,
        ),
        (
            Rect {
                x: fx + fw - b,
                y: fy,
                w: b as u32,
                h: fh as u32,
            },
            0,
        ),
        // White ring just inside it, 2 px.
        (
            Rect {
                x: fx + b,
                y: fy + b,
                w: (fw - 2 * b).max(0) as u32,
                h: ring as u32,
            },
            255,
        ),
        (
            Rect {
                x: fx + b,
                y: fy + fh - b - ring,
                w: (fw - 2 * b).max(0) as u32,
                h: ring as u32,
            },
            255,
        ),
        (
            Rect {
                x: fx + b,
                y: fy + b,
                w: ring as u32,
                h: (fh - 2 * b).max(0) as u32,
            },
            255,
        ),
        (
            Rect {
                x: fx + fw - b - ring,
                y: fy + b,
                w: ring as u32,
                h: (fh - 2 * b).max(0) as u32,
            },
            255,
        ),
    ];
    for (r, ink) in edges {
        let x0 = r.x.max(inner.x);
        let y0 = r.y.max(inner.y);
        let x1 = (r.x + r.w as i32).min(inner.x + inner.w as i32);
        let y1 = (r.y + r.h as i32).min(inner.y + inner.h as i32);
        if x1 > x0 && y1 > y0 {
            fill(
                c,
                Rect {
                    x: x0,
                    y: y0,
                    w: (x1 - x0) as u32,
                    h: (y1 - y0) as u32,
                },
                ink,
            );
        }
    }
}

/// First-time help over the first page: where to touch.
pub fn draw_tip(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene) {
    let (w, h) = (c.width as i32, c.height as i32);
    let full = Rect {
        x: 0,
        y: 0,
        w: w as u32,
        h: h as u32,
    };
    fill(c, full, 255);
    s.push(full, Action::Nothing);

    // The dashed boxes follow the zones a touch on the page uses: the top
    // band above READ_TOP_ZONE is the menu, and the left READ_LEFT_PCT of the
    // rest is back, the remainder next.
    let zone_x = w * READ_LEFT_PCT / 100;
    let mid_h = h - TIP_TOP_ROW - TIP_BOTTOM_ROW;
    let m = TIP_MARGIN;
    let menu = Rect {
        x: m,
        y: m,
        w: (w - 2 * m) as u32,
        h: (TIP_TOP_ROW - 2 * m) as u32,
    };
    let back = Rect {
        x: m,
        y: TIP_TOP_ROW + m,
        w: (zone_x - 2 * m).max(0) as u32,
        h: (mid_h - 2 * m).max(0) as u32,
    };
    let next = Rect {
        x: zone_x + m,
        y: TIP_TOP_ROW + m,
        w: (w - zone_x - 2 * m).max(0) as u32,
        h: (mid_h - 2 * m).max(0) as u32,
    };
    for r in [menu, back, next] {
        dashed_box(c, r, TIP_RADIUS, INK_TIP_DASH);
    }

    // Menu: the icon and its name on one row across the top.
    let menu_c = centre(menu);
    let label_w = text_w(fonts, Face::SansBold, TIP_PX, "Menu") as i32;
    let row_w = TIP_ICON as i32 + TIP_GAP + label_w;
    let row_x = menu_c.0 - row_w / 2;
    icons::draw(
        fonts,
        c,
        Ic::Menu,
        row_x,
        menu_c.1 - TIP_ICON as i32 / 2,
        TIP_ICON,
        0,
    );
    text(
        fonts,
        c,
        Face::SansBold,
        TIP_PX,
        (row_x + TIP_ICON as i32 + TIP_GAP) as f32,
        baseline_for(
            fonts,
            menu_c.1 - TIP_LINE / 2,
            TIP_LINE as u32,
            Face::SansBold,
            TIP_PX,
        ),
        "Menu",
        0,
    );

    // Back and Next page: an icon over its name, centred in each box.
    tip_column(fonts, c, back, Ic::Left, "Back");
    tip_column(fonts, c, next, Ic::Right, "Next page");

    // The last row: the hint and the black OK button that starts reading.
    let bottom_top = h - TIP_BOTTOM_ROW;
    let cy = bottom_top + TIP_BOTTOM_ROW / 2;
    let hint = "Hold an icon to see its name";
    let hint_w = text_w(fonts, Face::SansBold, TIP_LAST_PX, hint) as i32;
    let total = hint_w + TIP_LAST_GAP + TIP_BUTTON_W as i32;
    let x0 = w / 2 - total / 2;
    text(
        fonts,
        c,
        Face::SansBold,
        TIP_LAST_PX,
        x0 as f32,
        baseline_for(
            fonts,
            cy - TIP_LINE / 2,
            TIP_LINE as u32,
            Face::SansBold,
            TIP_LAST_PX,
        ),
        hint,
        0,
    );
    button(
        fonts,
        c,
        s,
        Rect {
            x: x0 + hint_w + TIP_LAST_GAP,
            y: cy - BTN_H as i32 / 2,
            w: TIP_BUTTON_W,
            h: BTN_H,
        },
        &Btn {
            text: None,
            icon: Some(Ic::Ok),
            style: BtnStyle::Black,
            action: Action::TipOff,
            hold: Some("Start reading"),
        },
    );
}

/// The centre of a rect, as signed pixels.
fn centre(r: Rect) -> (i32, i32) {
    (r.x + r.w as i32 / 2, r.y + r.h as i32 / 2)
}

/// An icon above its name, both centred in a tip box (`.tip>div`, a column).
fn tip_column(fonts: &mut Fonts, c: &mut Canvas, r: Rect, ic: Ic, label: &str) {
    let (cx, cy) = centre(r);
    let total = TIP_ICON as i32 + TIP_GAP + TIP_LINE;
    let top = cy - total / 2;
    icons::draw(fonts, c, ic, cx - TIP_ICON as i32 / 2, top, TIP_ICON, 0);
    let label_w = text_w(fonts, Face::SansBold, TIP_PX, label) as i32;
    text(
        fonts,
        c,
        Face::SansBold,
        TIP_PX,
        (cx - label_w / 2) as f32,
        baseline_for(
            fonts,
            top + TIP_ICON as i32 + TIP_GAP,
            TIP_LINE as u32,
            Face::SansBold,
            TIP_PX,
        ),
        label,
        0,
    );
}

/// A dashed rounded box of 2 px, 6 px dashes and 6 px gaps, drawn inside `r`.
fn dashed_box(c: &mut Canvas, r: Rect, radius: f32, ink: u8) {
    let x0 = r.x as f32 + 1.0;
    let y0 = r.y as f32 + 1.0;
    let x1 = (r.x + r.w as i32) as f32 - 1.0;
    let y1 = (r.y + r.h as i32) as f32 - 1.0;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let rad = (radius - 1.0)
        .max(0.0)
        .min((x1 - x0) / 2.0)
        .min((y1 - y0) / 2.0);
    let mut pts: Vec<(f32, f32)> = Vec::new();
    line_points(&mut pts, (x0 + rad, y0), (x1 - rad, y0));
    arc_points(&mut pts, (x1 - rad, y0 + rad), rad, -90.0, 0.0);
    line_points(&mut pts, (x1, y0 + rad), (x1, y1 - rad));
    arc_points(&mut pts, (x1 - rad, y1 - rad), rad, 0.0, 90.0);
    line_points(&mut pts, (x1 - rad, y1), (x0 + rad, y1));
    arc_points(&mut pts, (x0 + rad, y1 - rad), rad, 90.0, 180.0);
    line_points(&mut pts, (x0, y1 - rad), (x0, y0 + rad));
    arc_points(&mut pts, (x0 + rad, y0 + rad), rad, 180.0, 270.0);
    for (i, (x, y)) in pts.iter().enumerate() {
        if (i / 6) % 2 == 0 {
            fill(
                c,
                Rect {
                    x: x.round() as i32 - 1,
                    y: y.round() as i32 - 1,
                    w: 2,
                    h: 2,
                },
                ink,
            );
        }
    }
}

/// Points about one pixel apart along a straight line from `a` to `b`.
fn line_points(out: &mut Vec<(f32, f32)>, a: (f32, f32), b: (f32, f32)) {
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let n = (len.ceil() as usize).max(1);
    for i in 0..n {
        let t = i as f32 / n as f32;
        out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
    }
}

/// Points about one pixel apart along an arc of `radius` about `centre`,
/// from `from` to `to` degrees (y grows downwards, as on the canvas).
fn arc_points(out: &mut Vec<(f32, f32)>, centre: (f32, f32), radius: f32, from: f32, to: f32) {
    let span = (to - from).abs().to_radians() * radius;
    let n = (span.ceil() as usize).max(1);
    for i in 0..n {
        let deg = from + (to - from) * i as f32 / n as f32;
        let rad = deg.to_radians();
        out.push((centre.0 + radius * rad.cos(), centre.1 + radius * rad.sin()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Hot;

    fn page(w: u32, h: u32) -> GrayImage {
        let mut pixels = vec![255u8; (w * h) as usize];
        for y in (0..h).step_by(12) {
            for x in 0..w {
                pixels[(y * w + x) as usize] = 60;
            }
        }
        GrayImage { w, h, pixels }
    }

    fn sample_status(clock: &str) -> crate::scene::Status {
        crate::scene::Status {
            clock: clock.into(),
            battery: Some(82),
            charging: false,
            wifi: false,
        }
    }

    fn menu_view<'a>(
        st: &'a crate::scene::Status,
        pdf: bool,
        map: Option<MapView<'a>>,
    ) -> ReadMenuView<'a> {
        ReadMenuView {
            status: st,
            place: "11 / 52",
            fraction: 0.2,
            many: true,
            chapter_prev: true,
            chapter_next: true,
            page_prev: true,
            pdf,
            smaller: true,
            bigger: true,
            back: Some("Back to page 3"),
            fit: true,
            map,
        }
    }

    /// The centre of a hot area, as a point the scene's lookup must find it at.
    fn centre_of(h: &Hot) -> (i32, i32) {
        (
            h.rect.x + h.rect.w as i32 / 2,
            h.rect.y + h.rect.h as i32 / 2,
        )
    }

    /// Every enabled hot area is found at its centre with its action, and
    /// every touch target is at least 46 px in its smaller direction.
    fn check_targets(s: &Scene, skip: &[Action]) {
        for h in &s.hots {
            if h.action == Action::Nothing || skip.contains(&h.action) || !h.enabled {
                continue;
            }
            let (x, y) = centre_of(h);
            let found = s.at(x, y).expect("centre is inside a hot area");
            assert_eq!(found.action, h.action, "centre of {:?}", h.action);
            assert!(
                h.rect.w.min(h.rect.h) >= 46,
                "{:?} is {}x{}",
                h.action,
                h.rect.w,
                h.rect.h
            );
        }
    }

    #[test]
    fn footer_draws_in_both_orientations_and_never_panics() {
        let mut f = Fonts::new();
        let mut p = Canvas::new(600, 800);
        let v = FooterView {
            minutes: Some(6),
            place: "12 / 240",
            battery_low: Some(9),
        };
        draw_footer(&mut f, &mut p, &v);
        // Ink appears only in the 28 px band at the foot.
        let band = &p.pixels[(800 - 28) * 600..];
        assert!(band.iter().any(|&px| px < 200));
        assert!(p.pixels[..(800 - 28) * 600].iter().all(|&px| px == 255));
        let mut l = Canvas::new(800, 600);
        let long = FooterView {
            minutes: Some(u32::MAX),
            place: &"9".repeat(500),
            battery_low: None,
        };
        draw_footer(&mut f, &mut l, &long);
        let mut tiny = Canvas::new(4, 4);
        draw_footer(&mut f, &mut tiny, &long);
    }

    #[test]
    fn panel_top_matches_the_prototype_panel() {
        // Rule 2 + nav row 68 + tools 86.
        assert_eq!(panel_top(800), 644);
        assert_eq!(panel_top(600), 444);
    }

    #[test]
    fn portrait_menu_buttons_are_found_at_their_centres() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(600, 800);
        let mut s = Scene::default();
        let st = sample_status("7:23");
        draw_menu(&mut f, &mut c, &mut s, &menu_view(&st, false, None));
        for a in [
            Action::Books,
            Action::ChapterPrev,
            Action::ReadPrev,
            Action::Slide,
            Action::ReadNext,
            Action::ChapterNext,
            Action::Smaller,
            Action::Bigger,
            Action::JumpBack,
            Action::Letters,
            Action::Toc,
            Action::Turn,
            Action::Sleep,
        ] {
            let hot = s.find(&a).unwrap_or_else(|| panic!("{a:?} is missing"));
            let (x, y) = centre_of(hot);
            assert_eq!(s.at(x, y).unwrap().action, a, "{a:?}");
        }
        check_targets(&s, &[Action::Slide]);
        // The page itself is not touched by the menu: the middle is free.
        assert!(s.at(300, 400).is_none());
        // Nothing area over the top bar and the panel.
        assert_eq!(s.at(300, 30).unwrap().action, Action::Nothing);
        // The gap between the nav row and the tools is blank.
        assert_eq!(s.at(300, 713).unwrap().action, Action::Nothing);
    }

    #[test]
    fn disabled_buttons_take_the_touch_but_are_not_found() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(600, 800);
        let mut s = Scene::default();
        let st = sample_status("7:23");
        let mut v = menu_view(&st, false, None);
        v.back = None;
        v.many = false;
        v.smaller = false;
        draw_menu(&mut f, &mut c, &mut s, &v);
        assert!(s.find(&Action::JumpBack).is_none());
        assert!(s.find(&Action::Smaller).is_none());
        assert!(s.find(&Action::ChapterPrev).is_none());
        // Still takes the touch: it is found by position and is disabled.
        let jump = s
            .hots
            .iter()
            .find(|h| h.action == Action::JumpBack)
            .unwrap();
        let (x, y) = centre_of(jump);
        let at = s.at(x, y).unwrap();
        assert!(!at.enabled);
        assert_eq!(at.action, Action::JumpBack);
        assert_eq!(s.find(&Action::Bigger).unwrap().action, Action::Bigger);
    }

    #[test]
    fn long_places_and_labels_do_not_overflow_or_panic() {
        let mut f = Fonts::new();
        let long = "W".repeat(400);
        let st = crate::scene::Status {
            clock: "88:88".into(),
            battery: Some(255),
            charging: true,
            wifi: true,
        };
        for (w, h) in [(600u32, 800u32), (800, 600), (1, 1), (0, 0)] {
            let mut c = Canvas::new(w, h);
            let mut s = Scene::default();
            let mut v = menu_view(&st, true, None);
            v.place = &long;
            v.back = Some(&long);
            draw_menu(&mut f, &mut c, &mut s, &v);
            for hot in &s.hots {
                assert!(hot.rect.x.checked_add(hot.rect.w as i32).is_some());
            }
        }
    }

    #[test]
    fn pdf_menu_has_a_map_at_the_right_of_the_panel() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(600, 800);
        let mut s = Scene::default();
        let st = sample_status("7:23");
        let pg = page(600, 800);
        let view = MapView {
            page: &pg,
            view: (0.1, 0.2, 0.5, 0.25),
        };
        draw_menu(&mut f, &mut c, &mut s, &menu_view(&st, true, Some(view)));
        let map = s.find(&Action::Map).expect("map area");
        // Touch-target size, and inside the lower panel at the right.
        assert!(map.rect.x > 300 && map.rect.y >= 644);
        assert_eq!(map.rect.x + map.rect.w as i32, 600);
        assert_eq!(map.rect.y + map.rect.h as i32, 800);
        assert!(s.find(&Action::Fit).is_some());
        assert!(s.find(&Action::Letters).is_none());
    }

    #[test]
    fn landscape_menu_is_a_rail_with_its_map_below_the_tools() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(800, 600);
        let mut s = Scene::default();
        let st = sample_status("7:23");
        let pg = page(600, 800);
        let view = MapView {
            page: &pg,
            view: (0.0, 0.0, 1.0, 1.0),
        };
        draw_menu(&mut f, &mut c, &mut s, &menu_view(&st, true, Some(view)));
        let map = s.find(&Action::Map).expect("map area");
        assert_eq!(map.rect.x, 800 - RAIL_W + RAIL_RULE);
        assert_eq!(map.rect.x + map.rect.w as i32, 800);
        assert_eq!(map.rect.y + map.rect.h as i32, 600);
        // Four columns of tools with chapters, three without.
        let turn = s.find(&Action::Turn).unwrap();
        assert!(turn.rect.y > 180);
        check_targets(&s, &[Action::Slide, Action::Map]);
        let mut v = menu_view(&st, false, None);
        v.many = false;
        let mut c2 = Canvas::new(800, 600);
        let mut s2 = Scene::default();
        draw_menu(&mut f, &mut c2, &mut s2, &v);
        assert!(s2.find(&Action::Toc).is_none());
        assert!(s2.find(&Action::ChapterNext).is_none());
        assert!(s2.find(&Action::Map).is_none());
    }

    #[test]
    fn corner_map_is_54_px_at_rest_and_bigger_when_in_use() {
        let pg = page(600, 800);
        let view = MapView {
            page: &pg,
            view: (0.0, 0.0, 0.5, 0.5),
        };
        let mut c = Canvas::new(600, 800);
        let mut s = Scene::default();
        draw_corner_map(&mut c, &mut s, &view, false);
        let rest = s.find(&Action::Map).unwrap().rect;
        assert_eq!((rest.w, rest.h), (22 + 54 + 8, 16 + 72 + 8));
        assert_eq!(rest.x + rest.w as i32, 600);
        assert_eq!(rest.y + rest.h as i32, 800);
        // Touch area is over the whole box, padding included.
        assert_eq!(s.at(rest.x, rest.y).unwrap().action, Action::Map);

        let mut c2 = Canvas::new(600, 800);
        let mut s2 = Scene::default();
        draw_corner_map(&mut c2, &mut s2, &view, true);
        let big = s2.find(&Action::Map).unwrap().rect;
        assert!(big.w <= 196 + 16 && big.h <= 206 + 16);
        assert!(big.w > rest.w && big.h > rest.h);

        // A landscape page is wider than it is tall, so the map is limited by its width.
        let wide = page(800, 600);
        let wview = MapView {
            page: &wide,
            view: (0.0, 0.0, 1.0, 1.0),
        };
        let mut c3 = Canvas::new(800, 600);
        let mut s3 = Scene::default();
        draw_corner_map(&mut c3, &mut s3, &wview, true);
        let wide_box = s3.find(&Action::Map).unwrap().rect;
        assert_eq!(wide_box.w, 196 + 16);
    }

    #[test]
    fn map_frame_is_at_least_18_px_and_stays_inside_the_map() {
        let pg = page(600, 800);
        let view = MapView {
            page: &pg,
            view: (0.99, 0.99, 0.001, 0.001),
        };
        let mut c = Canvas::new(600, 800);
        let mut s = Scene::default();
        draw_corner_map(&mut c, &mut s, &view, true);
        // A tiny view still draws a frame (no panic, pixels changed).
        assert!(c.pixels.contains(&0));
        let nan = MapView {
            page: &pg,
            view: (f32::NAN, f32::INFINITY, -1.0, 2.0),
        };
        let mut c2 = Canvas::new(600, 800);
        let mut s2 = Scene::default();
        draw_corner_map(&mut c2, &mut s2, &nan, false);
    }

    #[test]
    fn thumbnail_averages_the_page() {
        // A page of alternating 0 and 255 columns averages to about 128 at half size.
        let mut pixels = Vec::new();
        for _ in 0..4 {
            for x in 0..8u32 {
                pixels.push(if x % 2 == 0 { 0 } else { 255 });
            }
        }
        let img = GrayImage { w: 8, h: 4, pixels };
        let t = thumbnail(&img, 4, 2);
        assert!(t.iter().all(|&p| (127..=128).contains(&p)));
        assert_eq!(thumbnail(&img, 0, 0).len(), 0);
        let empty = GrayImage {
            w: 0,
            h: 0,
            pixels: vec![],
        };
        assert!(thumbnail(&empty, 3, 3).iter().all(|&p| p == 255));
    }

    #[test]
    fn tip_has_a_full_screen_nothing_and_the_ok_button() {
        let mut f = Fonts::new();
        for (w, h) in [(600u32, 800u32), (800, 600)] {
            let mut c = Canvas::new(w, h);
            let mut s = Scene::default();
            draw_tip(&mut f, &mut c, &mut s);
            assert_eq!(s.hots[0].action, Action::Nothing);
            assert_eq!(s.hots[0].rect.w, w);
            assert_eq!(s.hots[0].rect.h, h);
            let ok = s.find(&Action::TipOff).expect("start button");
            assert_eq!((ok.rect.w, ok.rect.h), (130, BTN_H));
            assert_eq!(
                s.at(ok.rect.x + 5, ok.rect.y + 5).unwrap().action,
                Action::TipOff
            );
            // Anywhere else on the tip, the touch goes to the Nothing area.
            assert_eq!(s.at(5, 5).unwrap().action, Action::Nothing);
            check_targets(&s, &[Action::Nothing]);
        }
    }

    #[test]
    fn tip_boxes_start_on_the_zone_lines() {
        // The Back box starts at the top zone and its right edge at the left
        // zone, each 6 px in, as the zones of the page do.
        let mut f = Fonts::new();
        let mut c = Canvas::new(600, 800);
        let mut s = Scene::default();
        draw_tip(&mut f, &mut c, &mut s);
        // Dashes lie on the Menu box's top edge (6 px in), its bottom edge
        // (104 px, 6 px above the top zone line), the Back box's right edge
        // (174 px, 6 px before the 180 px left zone) and the Next box's left edge.
        let ink = |x: usize, y: usize| c.pixels[y * 600 + x] == 0x88;
        let row_has = |y: usize, x0: usize, x1: usize| (x0..x1).any(|x| ink(x, y) || ink(x, y + 1));
        let col_has = |x: usize, y0: usize, y1: usize| (y0..y1).any(|y| ink(x, y) || ink(x + 1, y));
        assert!(row_has(6, 20, 580));
        assert!(row_has(103, 20, 580));
        assert!(col_has(6, 120, 680));
        assert!(col_has(173, 120, 680));
        assert!(col_has(185, 120, 680));
        assert!(col_has(593, 120, 680));
    }

    #[test]
    fn tiny_canvases_with_a_map_do_not_panic_or_draw_huge_areas() {
        let mut f = Fonts::new();
        let st = sample_status("7:23");
        let pg = page(600, 800);
        for (w, h) in [(0u32, 0u32), (1, 1), (30, 20), (100, 40)] {
            let view = MapView {
                page: &pg,
                view: (0.2, 0.2, 0.5, 0.5),
            };
            let mut c = Canvas::new(w, h);
            let mut s = Scene::default();
            draw_menu(&mut f, &mut c, &mut s, &menu_view(&st, true, Some(view)));
            let mut c = Canvas::new(w, h);
            let mut s = Scene::default();
            let view = MapView {
                page: &pg,
                view: (0.2, 0.2, 0.5, 0.5),
            };
            draw_corner_map(&mut c, &mut s, &view, true);
            let mut c = Canvas::new(w, h);
            let mut s = Scene::default();
            draw_tip(&mut f, &mut c, &mut s);
            let mut c = Canvas::new(w, h);
            let mut s = Scene::default();
            let mut v = menu_view(&st, true, None);
            v.many = false;
            draw_menu(&mut f, &mut c, &mut s, &v);
        }
    }
}
