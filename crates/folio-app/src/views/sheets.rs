//! Sheets over the library and the reader (`vSheet`, `listSheet` and `board`
//! in the prototype).
//!
//! A sheet is a stack of blocks: headings, text, list rows, buttons and the
//! name field. The stack is measured before anything is drawn, so the top of
//! a sheet is known in advance ([`top`]). Portrait sheets rise from the
//! bottom edge. In landscape they are panels on the right: lists start at
//! the top, and other sheets are centred. The New folder sheet spans the
//! bottom with its keyboard.

use folio_hal::Rect;
use folio_layout::{Canvas, Face, Fonts};

use crate::keyboard::Key;
use crate::kit::icons::{self, Ic};
use crate::kit::vector::{fill_round, stroke_round};
use crate::kit::widgets::{
    baseline_for, button, centred, fill, hline, row, text, vline, wrap, Btn, BtnStyle, RowSpec,
    DISABLED_BORDER, DISABLED_TEXT, ROW_H, ROW_H_LANDSCAPE,
};
use crate::scene::{Action, Scene, SheetView};

/// The sheet's top border, and the left border of a landscape panel (3 px).
const BORDER: i32 = 3;
/// Padding inside a padded sheet, and the inset of text and buttons in any sheet.
const PAD: i32 = 14;
/// Space between the blocks of a sheet.
const GAP: i32 = 12;
/// Headings: 28 px bold in 36 px lines.
const HEAD_PX: f32 = 28.0;
const HEAD_LINE: i32 = 36;
/// Space above a heading inside a list (`.sheet.list h2`).
const LIST_HEAD_TOP: i32 = 12;
/// Body text: 22 px in 30 px lines.
const BODY_PX: f32 = 22.0;
const BODY_LINE: i32 = 30;
/// Padding above and below the "no folder" message in a list.
const MSG_PAD: i32 = 16;
/// A button row: 76 px high. A list's button row has 12 px under it.
const CELL_H: i32 = 76;
const LIST_BTN_BOTTOM: i32 = 12;
/// The name field: 68 px high.
const FIELD_H: i32 = 68;
/// Keys: 72 px high in portrait, 60 in landscape, with 2 px of margin all round.
const KEY_H_PORTRAIT: i32 = 72;
const KEY_H_LANDSCAPE: i32 = 60;
const KEY_MARGIN: i32 = 2;
/// The panel widths in landscape, border included.
const PANEL_W: i32 = 430;
const LETTERS_W: i32 = 264;

/// The labels shown on a long press (`TX` in the prototype).
const LABEL_BACK: &str = "Back";
const LABEL_MORE: &str = "More";
const LABEL_CLOSE: &str = "Close";
const LABEL_DONE: &str = "Done";
const LABEL_KEEP_IT: &str = "Keep it";
const LABEL_DELETE: &str = "Delete";
const LABEL_NOT_NOW: &str = "Not now";
const LABEL_LOCK: &str = "Lock";
const LABEL_CANCEL: &str = "Cancel";
const LABEL_MAKE: &str = "Make folder";
const LABEL_BOOK: &str = "Book";
const LABEL_CLEAR: &str = "Clear";
const LABEL_KIDS: &str = "Kids";
const LABEL_LINES_CLOSE: &str = "Lines close";
const LABEL_LINES_WIDE: &str = "Lines wide";

/// Rows of a paged list that fit on one page: 8 in portrait, 7 in landscape.
/// The app uses this too, so its page numbers match what is drawn.
pub fn rows_per_page(landscape: bool) -> usize {
    if landscape {
        7
    } else {
        8
    }
}

/// Number of pages for a list of `n` rows.
pub fn list_pages(n: usize, landscape: bool) -> usize {
    n.div_ceil(rows_per_page(landscape)).max(1)
}

/// Where the sheet's top edge is, so the app can keep whole lines of text above it.
/// For a landscape panel this is 0, since the panel runs the full height.
pub fn top(fonts: &mut Fonts, w: u32, h: u32, v: &SheetView) -> i32 {
    layout(fonts, w as i32, h as i32, v).area.y
}

/// Draw a sheet over what is on the canvas. A touch outside it closes it.
pub fn draw(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, v: &SheetView) {
    let (w, h) = (c.width as i32, c.height as i32);
    let geo = layout(fonts, w, h, v);
    let area = geo.area;

    // Touches outside the sheet close it. Its own parts are pushed on top.
    s.push(
        Rect {
            x: 0,
            y: 0,
            w: w.max(0) as u32,
            h: h.max(0) as u32,
        },
        Action::Close,
    );
    let below = (h - area.y).max(0) as u32;
    s.push(
        Rect {
            x: area.x,
            y: area.y,
            w: area.w,
            h: below,
        },
        Action::Nothing,
    );

    fill(c, area, 255);
    if geo.panel {
        vline(c, area.x, 0, h as u32, BORDER as u32, 0);
    } else {
        hline(c, 0, area.y, w as u32, BORDER as u32, 0);
    }
    draw_blocks(fonts, c, s, &geo.blocks, geo.cx, geo.cw, geo.stack_top);

    if let SheetView::NewFolder { numeric, upper, .. } = v {
        let kb_top = area.y + area.h as i32;
        let kb_h = if geo.land {
            keyboard_height(true)
        } else {
            keyboard_height(false)
        };
        keyboard(fonts, c, s, kb_top, kb_h, w, geo.land, *numeric, *upper);
    }
}

/// What a sheet's layout works out: its box, the stack of blocks and where it starts.
struct Layout<'a> {
    /// The sheet, border included (a panel runs the full height).
    area: Rect,
    /// `true` for a landscape panel, which has its border on the left.
    panel: bool,
    /// Landscape (wider than tall).
    land: bool,
    /// The content's left edge (rows start here) and its width.
    cx: i32,
    cw: i32,
    /// The top of the stack of blocks.
    stack_top: i32,
    blocks: Vec<Block<'a>>,
}

/// Works out where a sheet goes and how its blocks stack.
fn layout<'a>(fonts: &mut Fonts, w: i32, h: i32, v: &SheetView<'a>) -> Layout<'a> {
    let land = w > h;
    let new_folder = matches!(v, SheetView::NewFolder { .. });
    let list = is_list(v);
    let panel = land && !new_folder;
    let (cx, cw) = if panel {
        let pw = if matches!(v, SheetView::Letters { .. }) {
            LETTERS_W
        } else {
            PANEL_W
        };
        (w - pw + BORDER, pw - BORDER)
    } else {
        (0, w)
    };
    let blocks = blocks(fonts, v, land, cw - 2 * PAD);
    let stack = measure(&blocks);
    let pad = if list { 0 } else { PAD };

    if panel {
        let pw = cw + BORDER;
        let stack_top = if list { 0 } else { (h - stack) / 2 };
        Layout {
            area: Rect {
                x: cx - BORDER,
                y: 0,
                w: pw as u32,
                h: h as u32,
            },
            panel: true,
            land,
            cx,
            cw,
            stack_top,
            blocks,
        }
    } else {
        let kb = if new_folder { keyboard_height(land) } else { 0 };
        let sheet = BORDER + pad + stack + pad;
        let top = h - sheet - kb;
        Layout {
            area: Rect {
                x: 0,
                y: top,
                w: w as u32,
                h: sheet as u32,
            },
            panel: false,
            land,
            cx,
            cw,
            stack_top: top + BORDER + pad,
            blocks,
        }
    }
}

/// The keyboard's height: 2 px rule, 4 px padding, four rows, 4 px padding.
fn keyboard_height(land: bool) -> i32 {
    let key_h = if land {
        KEY_H_LANDSCAPE
    } else {
        KEY_H_PORTRAIT
    };
    2 + 4 + 4 * (key_h + 2 * KEY_MARGIN) + 4
}

/// Lists: the sheet is a list, with no padding of its own.
fn is_list(v: &SheetView) -> bool {
    matches!(
        v,
        SheetView::Menu | SheetView::Item { .. } | SheetView::Move { .. } | SheetView::Toc { .. }
    )
}

/// One block of a sheet's stack.
enum Block<'a> {
    /// A heading. A list heading has space above it.
    Head { lines: Vec<String>, list: bool },
    /// Body text. `msg` is the "no folder" message in a list, with space above and below.
    Para { lines: Vec<String>, msg: bool },
    /// List rows, each `row_h` high.
    Rows { rows: Vec<RowSpec<'a>>, row_h: i32 },
    /// A row of equal buttons. A list's row has space under it.
    Buttons { cells: Vec<Cell<'a>>, list: bool },
    /// Buttons stacked one above another, each as wide as the content.
    Column { cells: Vec<Cell<'a>> },
    /// The name field of the New folder sheet.
    Field { name: &'a str },
}

/// One button of a row.
enum Cell<'a> {
    /// An icon button: 42 px icon, or 30 px for the paging arrows.
    Icon {
        ic: Ic,
        px: u32,
        style: BtnStyle,
        action: Action,
        hold: &'a str,
    },
    /// A font sample: "Aa" in `face`, black when it is the chosen font.
    Aa {
        face: Face,
        on: bool,
        action: Action,
        hold: &'a str,
    },
}

/// Builds the blocks of a sheet. `tw` is the width of text inside the sheet.
fn blocks<'a>(fonts: &mut Fonts, v: &SheetView<'a>, land: bool, tw: i32) -> Vec<Block<'a>> {
    let row_h = if land { ROW_H_LANDSCAPE } else { ROW_H } as i32;
    let tw = tw.max(0) as f32;
    match v {
        SheetView::Menu => vec![Block::Rows {
            rows: vec![
                row_spec(Some(Ic::Fold), "New folder", Action::NewFolder),
                row_spec(Some(Ic::Edit), "Move or delete", Action::PickOn),
                row_spec(Some(Ic::Lock), "Kids lock", Action::KidsOn),
                row_spec(Some(Ic::Moon), "Sleep", Action::Sleep),
                row_spec(Some(Ic::Exit), "Exit to Kindle", Action::Exit),
                row_spec(Some(Ic::Close), "Close", Action::Close),
            ],
            row_h,
        }],
        SheetView::Item { title } => vec![
            head(fonts, title, tw, true),
            Block::Rows {
                rows: vec![
                    row_spec(Some(Ic::Open), "Open", Action::ItemOpen),
                    row_spec(Some(Ic::Move), "Move", Action::ItemMove),
                    row_spec(Some(Ic::Trash), "Delete", Action::ItemDelete),
                    row_spec(Some(Ic::Close), "Close", Action::Close),
                ],
                row_h,
            },
        ],
        SheetView::Move { targets, page } => {
            let targets: &'a [String] = targets;
            let pages = list_pages(targets.len(), land);
            let page = (*page).min(pages - 1);
            let per = rows_per_page(land);
            let start = page * per;
            let end = (start + per).min(targets.len());
            let mut out = vec![head(fonts, "Move to…", tw, true)];
            if targets.is_empty() {
                out.push(para(fonts, "There is no other folder yet.", tw, true));
            } else {
                let rows = (start..end)
                    .map(|i| RowSpec {
                        icon: Some(Ic::Move),
                        label: targets[i].as_str(),
                        right: None,
                        current: false,
                        action: Action::MoveTo(i),
                    })
                    .collect();
                out.push(Block::Rows { rows, row_h });
            }
            out.push(Block::Buttons {
                cells: paging(page, pages),
                list: true,
            });
            out
        }
        SheetView::Delete { title, inside } => {
            let heading = format!("Delete “{title}”?");
            let body = match inside {
                0 => "You cannot undo this.".to_string(),
                1 => "The book inside goes too. You cannot undo this.".to_string(),
                n => format!("The {n} books inside go too. You cannot undo this."),
            };
            vec![
                head(fonts, &heading, tw, false),
                para(fonts, &body, tw, false),
                Block::Buttons {
                    cells: vec![
                        Cell::Icon {
                            ic: Ic::Close,
                            px: 42,
                            style: BtnStyle::Normal,
                            action: Action::Close,
                            hold: LABEL_KEEP_IT,
                        },
                        Cell::Icon {
                            ic: Ic::Trash,
                            px: 42,
                            style: BtnStyle::Black,
                            action: Action::DeleteOk,
                            hold: LABEL_DELETE,
                        },
                    ],
                    list: false,
                },
            ]
        }
        SheetView::Kids => vec![
            head(fonts, "Turn on Kids lock?", tw, false),
            para(
                fonts,
                "This hides Wi-Fi, Menu, Move, Delete and Exit. Reading still works.",
                tw,
                false,
            ),
            para(
                fonts,
                "To unlock, hold the lock button for 3 seconds.",
                tw,
                false,
            ),
            Block::Buttons {
                cells: vec![
                    Cell::Icon {
                        ic: Ic::Close,
                        px: 42,
                        style: BtnStyle::Normal,
                        action: Action::Close,
                        hold: LABEL_NOT_NOW,
                    },
                    Cell::Icon {
                        ic: Ic::Lock,
                        px: 42,
                        style: BtnStyle::Black,
                        action: Action::KidsOk,
                        hold: LABEL_LOCK,
                    },
                ],
                list: false,
            },
        ],
        SheetView::Toc {
            chapters,
            current,
            page,
        } => {
            let chapters: &'a [String] = chapters;
            let pages = list_pages(chapters.len(), land);
            let page = (*page).min(pages - 1);
            let per = rows_per_page(land);
            let start = page * per;
            let end = (start + per).min(chapters.len());
            let mut out = Vec::new();
            if !chapters.is_empty() {
                let rows = (start..end)
                    .map(|i| {
                        let is_current = *current == Some(i);
                        RowSpec {
                            icon: None,
                            label: brief(&chapters[i]),
                            right: is_current.then_some(Ic::Open),
                            current: is_current,
                            action: Action::Goto(i),
                        }
                    })
                    .collect();
                out.push(Block::Rows { rows, row_h });
            }
            out.push(Block::Buttons {
                cells: paging(page, pages),
                list: true,
            });
            out
        }
        SheetView::Letters { font, roomy } => {
            let fonts_row = letter_cells(*font);
            let room_row = room_cells(*roomy);
            if land {
                let mut all = fonts_row;
                all.extend(room_row);
                vec![Block::Column { cells: all }]
            } else {
                vec![
                    Block::Buttons {
                        cells: fonts_row,
                        list: false,
                    },
                    Block::Buttons {
                        cells: room_row,
                        list: false,
                    },
                ]
            }
        }
        SheetView::NewFolder { name, error, .. } => {
            let mut heading = "Name the new folder".to_string();
            if let Some(e) = error {
                heading.push_str(" · ");
                heading.push_str(e);
            }
            let make = if name.trim().is_empty() {
                BtnStyle::Disabled
            } else {
                BtnStyle::Black
            };
            vec![
                head(fonts, &heading, tw, false),
                Block::Field { name },
                Block::Buttons {
                    cells: vec![
                        Cell::Icon {
                            ic: Ic::Close,
                            px: 42,
                            style: BtnStyle::Normal,
                            action: Action::Close,
                            hold: LABEL_CANCEL,
                        },
                        Cell::Icon {
                            ic: Ic::Ok,
                            px: 42,
                            style: make,
                            action: Action::MakeFolder,
                            hold: LABEL_MAKE,
                        },
                    ],
                    list: false,
                },
            ]
        }
    }
}

/// A list row with an icon and an action, and no end icon.
fn row_spec<'a>(icon: Option<Ic>, label: &'a str, action: Action) -> RowSpec<'a> {
    RowSpec {
        icon,
        label,
        right: None,
        current: false,
        action,
    }
}

/// A heading wrapped to two lines.
fn head<'a>(fonts: &mut Fonts, s: &str, tw: f32, list: bool) -> Block<'a> {
    Block::Head {
        lines: wrap(fonts, Face::SansBold, HEAD_PX, s, tw, 2),
        list,
    }
}

/// Body text wrapped to four lines.
fn para<'a>(fonts: &mut Fonts, s: &str, tw: f32, msg: bool) -> Block<'a> {
    Block::Para {
        lines: wrap(fonts, Face::Sans, BODY_PX, s, tw, 4),
        msg,
    }
}

/// The buttons under a paged list: Back and More round Close, or Close alone.
fn paging<'a>(page: usize, pages: usize) -> Vec<Cell<'a>> {
    let close = Cell::Icon {
        ic: Ic::Close,
        px: 42,
        style: BtnStyle::Normal,
        action: Action::Close,
        hold: LABEL_CLOSE,
    };
    if pages <= 1 {
        return vec![close];
    }
    vec![
        Cell::Icon {
            ic: Ic::Left,
            px: 30,
            style: if page == 0 {
                BtnStyle::Disabled
            } else {
                BtnStyle::Normal
            },
            action: Action::SheetPrev,
            hold: LABEL_BACK,
        },
        close,
        Cell::Icon {
            ic: Ic::Right,
            px: 30,
            style: if page + 1 >= pages {
                BtnStyle::Disabled
            } else {
                BtnStyle::Normal
            },
            action: Action::SheetNext,
            hold: LABEL_MORE,
        },
    ]
}

/// The three font samples of the Letters sheet. Kids uses Andika in the
/// prototype; the layout has no Andika face yet, so it is drawn in Sans Bold.
// TODO: draw the Kids sample in Andika once folio-layout has that face.
fn letter_cells<'a>(font: usize) -> Vec<Cell<'a>> {
    vec![
        Cell::Aa {
            face: Face::SerifBold,
            on: font == 0,
            action: Action::Font(0),
            hold: LABEL_BOOK,
        },
        Cell::Aa {
            face: Face::SansBold,
            on: font == 1,
            action: Action::Font(1),
            hold: LABEL_CLEAR,
        },
        Cell::Aa {
            face: Face::SansBold,
            on: font == 2,
            action: Action::Font(2),
            hold: LABEL_KIDS,
        },
    ]
}

/// The line spacing buttons and Done, on the Letters sheet.
fn room_cells<'a>(roomy: bool) -> Vec<Cell<'a>> {
    let style = |on: bool| {
        if on {
            BtnStyle::Black
        } else {
            BtnStyle::Normal
        }
    };
    vec![
        Cell::Icon {
            ic: Ic::Ls1,
            px: 42,
            style: style(!roomy),
            action: Action::Roomy(false),
            hold: LABEL_LINES_CLOSE,
        },
        Cell::Icon {
            ic: Ic::Ls2,
            px: 42,
            style: style(roomy),
            action: Action::Roomy(true),
            hold: LABEL_LINES_WIDE,
        },
        Cell::Icon {
            ic: Ic::Ok,
            px: 42,
            style: BtnStyle::Normal,
            action: Action::Close,
            hold: LABEL_DONE,
        },
    ]
}

/// The height of a stack of blocks, with the gaps between them.
fn measure(blocks: &[Block]) -> i32 {
    let mut total = 0;
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 {
            total += GAP;
        }
        total += match b {
            Block::Head { lines, list } => {
                let top = if *list { LIST_HEAD_TOP } else { 0 };
                top + HEAD_LINE * lines.len() as i32
            }
            Block::Para { lines, msg } => {
                let pad = if *msg { 2 * MSG_PAD } else { 0 };
                BODY_LINE * lines.len() as i32 + pad
            }
            Block::Rows { rows, row_h } => row_h * rows.len() as i32,
            Block::Buttons { list, .. } => CELL_H + if *list { LIST_BTN_BOTTOM } else { 0 },
            Block::Column { cells } => {
                let n = cells.len() as i32;
                n * CELL_H + (n - 1).max(0) * GAP
            }
            Block::Field { .. } => FIELD_H,
        };
    }
    total
}

/// Draws the stack from `top`, at x inset by [`PAD`] (rows start at `cx`).
fn draw_blocks(
    fonts: &mut Fonts,
    c: &mut Canvas,
    s: &mut Scene,
    blocks: &[Block],
    cx: i32,
    cw: i32,
    top: i32,
) {
    let inset = cx + PAD;
    let inner_w = cw - 2 * PAD;
    let mut y = top;
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 {
            y += GAP;
        }
        match b {
            Block::Head { lines, list } => {
                let mut ty = y + if *list { LIST_HEAD_TOP } else { 0 };
                for line in lines {
                    let base = baseline_for(fonts, ty, HEAD_LINE as u32, Face::SansBold, HEAD_PX);
                    text(
                        fonts,
                        c,
                        Face::SansBold,
                        HEAD_PX,
                        inset as f32,
                        base,
                        line,
                        0,
                    );
                    ty += HEAD_LINE;
                }
                y += measure(std::slice::from_ref(b));
            }
            Block::Para { lines, msg } => {
                let mut ty = y + if *msg { MSG_PAD } else { 0 };
                for line in lines {
                    let base = baseline_for(fonts, ty, BODY_LINE as u32, Face::Sans, BODY_PX);
                    text(fonts, c, Face::Sans, BODY_PX, inset as f32, base, line, 0);
                    ty += BODY_LINE;
                }
                y += measure(std::slice::from_ref(b));
            }
            Block::Rows { rows, row_h } => {
                for (j, r) in rows.iter().enumerate() {
                    let rr = rect(cx, y + j as i32 * row_h, cw, *row_h);
                    row(fonts, c, s, rr, r);
                }
                y += row_h * rows.len() as i32;
            }
            Block::Buttons { cells, list } => {
                draw_cell_row(fonts, c, s, rect(inset, y, inner_w, CELL_H), cells);
                y += CELL_H + if *list { LIST_BTN_BOTTOM } else { 0 };
            }
            Block::Column { cells } => {
                for (j, cell) in cells.iter().enumerate() {
                    let cy = y + j as i32 * (CELL_H + GAP);
                    draw_cell_row(
                        fonts,
                        c,
                        s,
                        rect(inset, cy, inner_w, CELL_H),
                        std::slice::from_ref(cell),
                    );
                }
                y += measure(std::slice::from_ref(b));
            }
            Block::Field { name } => {
                field(fonts, c, rect(inset, y, inner_w, FIELD_H), name);
                y += FIELD_H;
            }
        }
    }
}

/// Lays out one row of buttons: equal widths with 12 px gaps.
fn draw_cell_row(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, r: Rect, cells: &[Cell]) {
    let n = cells.len() as i32;
    if n == 0 {
        return;
    }
    let gap = GAP;
    let cell_w = (r.w as i32 - gap * (n - 1)) / n;
    for (i, cell) in cells.iter().enumerate() {
        let x = r.x + i as i32 * (cell_w + gap);
        let cr = rect(x, r.y, cell_w, r.h as i32);
        match cell {
            Cell::Icon {
                ic,
                px,
                style,
                action,
                hold,
            } => {
                if *px == 42 {
                    button(
                        fonts,
                        c,
                        s,
                        cr,
                        &Btn {
                            text: None,
                            icon: Some(*ic),
                            style: *style,
                            action: action.clone(),
                            hold: Some(*hold),
                        },
                    );
                } else {
                    small_icon_button(fonts, c, s, cr, *ic, *px, *style, action.clone(), hold);
                }
            }
            Cell::Aa {
                face,
                on,
                action,
                hold,
            } => {
                let (bg, fg) = if *on { (0, 255) } else { (255, 0) };
                fill_round(c, cr, 10.0, bg);
                stroke_round(c, cr, 10.0, 2.0, 0);
                centred(fonts, c, cr, *face, 32.0, "Aa", fg);
                s.push_icon(cr, action.clone(), hold, true);
            }
        }
    }
}

/// A button with a smaller icon than the usual 42 px (the list paging arrows).
#[allow(clippy::too_many_arguments)]
fn small_icon_button(
    fonts: &mut Fonts,
    c: &mut Canvas,
    s: &mut Scene,
    r: Rect,
    ic: Ic,
    px: u32,
    style: BtnStyle,
    action: Action,
    hold: &str,
) {
    let (bg, fg, border) = match style {
        BtnStyle::Normal => (255, 0, 0),
        BtnStyle::Black => (0, 255, 0),
        BtnStyle::Disabled => (255, DISABLED_TEXT, DISABLED_BORDER),
    };
    fill_round(c, r, 10.0, bg);
    stroke_round(c, r, 10.0, 2.0, border);
    let x = r.x + (r.w as i32 - px as i32) / 2;
    let y = r.y + (r.h as i32 - px as i32) / 2;
    icons::draw(fonts, c, ic, x, y, px, fg);
    s.push_icon(r, action, hold, style != BtnStyle::Disabled);
}

/// The name field: a 2 px frame, the name in 30 px bold and the cursor after
/// it. A name too long to fit shows its end, so the cursor stays in view.
fn field(fonts: &mut Fonts, c: &mut Canvas, r: Rect, name: &str) {
    fill_round(c, r, 10.0, 255);
    stroke_round(c, r, 10.0, 2.0, 0);
    let text_x = r.x + 2 + 16;
    // Room for the text: the inside less the padding, the margin and the cursor.
    let room = r.w as f32 - 2.0 * 2.0 - 2.0 * 16.0 - 2.0 - 3.0;
    let shown = tail_fit(fonts, name, room);
    let shown_w = if shown.is_empty() {
        0
    } else {
        let base = baseline_for(fonts, r.y, FIELD_H as u32, Face::SansBold, 30.0);
        text(
            fonts,
            c,
            Face::SansBold,
            30.0,
            text_x as f32,
            base,
            shown,
            0,
        )
    };
    let cursor_x = text_x + shown_w as i32 + 2;
    fill(c, rect(cursor_x, r.y + (FIELD_H - 36) / 2, 3, 36), 0);
}

/// The longest end of `s` that is at most `max_w` pixels wide. Only the last
/// 80 characters are looked at: the end is what matters, and names are short.
fn tail_fit<'s>(fonts: &mut Fonts, s: &'s str, max_w: f32) -> &'s str {
    let starts: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
    let first = starts.len().saturating_sub(80);
    for &i in &starts[first..] {
        if fonts.measure_text(Face::SansBold, 30.0, &s[i..]) <= max_w {
            return &s[i..];
        }
    }
    ""
}

/// The keyboard under the New folder sheet, drawn from `y`, `h` high and `w` wide.
#[allow(clippy::too_many_arguments)]
fn keyboard(
    fonts: &mut Fonts,
    c: &mut Canvas,
    s: &mut Scene,
    y: i32,
    h: i32,
    w: i32,
    land: bool,
    numeric: bool,
    upper: bool,
) {
    fill(c, rect(0, y, w, h), 255);
    hline(c, 0, y, w as u32, 2, 0);
    let key_h = if land {
        KEY_H_LANDSCAPE
    } else {
        KEY_H_PORTRAIT
    };
    let pitch = key_h + 2 * KEY_MARGIN;
    let rows = keyboard_rows(numeric, upper, land);
    for (r, keys) in rows.iter().enumerate() {
        let row_y = y + 2 + 4 + r as i32 * pitch;
        draw_key_row(fonts, c, s, row_y, w, key_h, keys, land);
    }
}

/// One key: what it shows, what it does and how much of the row it takes.
struct KeySpec {
    kind: KeyKind,
    weight: u32,
}

#[derive(Clone, Copy)]
enum KeyKind {
    /// A letter, pushed in lower case and drawn in capitals when `upper` is set.
    Letter { ch: char, upper: bool },
    /// A digit or sign.
    Sign(char),
    /// The shift key, black when capitals are on.
    Shift { on: bool },
    /// The backspace key.
    Back,
    /// Switches between the letters and the digits page. The label names the page it shows.
    Toggle { to_numbers: bool },
    /// The space bar.
    Space,
}

/// The four rows of the keyboard for the letters or the digits page.
/// The digits page has only the FAT-safe signs.
fn keyboard_rows(numeric: bool, upper: bool, land: bool) -> Vec<Vec<KeySpec>> {
    let letter = |ch: char| KeySpec {
        kind: KeyKind::Letter { ch, upper },
        weight: 1,
    };
    let sign = |ch: char| KeySpec {
        kind: KeyKind::Sign(ch),
        weight: 1,
    };
    // Landscape makes the wide keys twice as wide as a letter.
    let wide = if land { 2 } else { 1 };
    let shift = KeySpec {
        kind: KeyKind::Shift {
            on: upper && !numeric,
        },
        weight: wide,
    };
    let back = KeySpec {
        kind: KeyKind::Back,
        weight: wide,
    };
    let toggle = KeySpec {
        kind: KeyKind::Toggle {
            to_numbers: !numeric,
        },
        weight: wide,
    };
    let space = KeySpec {
        kind: KeyKind::Space,
        weight: 4,
    };
    if numeric {
        vec![
            "1234567890".chars().map(sign).collect(),
            "-_.,!()@".chars().map(sign).collect(),
            "'&#+=;"
                .chars()
                .map(sign)
                .chain(std::iter::once(back))
                .collect(),
            vec![toggle, space],
        ]
    } else {
        vec![
            "qwertyuiop".chars().map(letter).collect(),
            "asdfghjkl".chars().map(letter).collect(),
            std::iter::once(shift)
                .chain("zxcvbnm".chars().map(letter))
                .chain(std::iter::once(back))
                .collect(),
            vec![toggle, space],
        ]
    }
}

/// Draws one row of keys, sharing the width by weight, with a 4 px margin at each end.
#[allow(clippy::too_many_arguments)]
fn draw_key_row(
    fonts: &mut Fonts,
    c: &mut Canvas,
    s: &mut Scene,
    row_y: i32,
    w: i32,
    key_h: i32,
    keys: &[KeySpec],
    land: bool,
) {
    let total = (w - 8).max(0) as f32;
    let sum: u32 = keys.iter().map(|k| k.weight).sum();
    let mut cum = 0u32;
    for k in keys {
        let x0 = 4.0 + total * cum as f32 / sum as f32;
        cum += k.weight;
        let x1 = 4.0 + total * cum as f32 / sum as f32;
        let r = rect(
            (x0 + KEY_MARGIN as f32).round() as i32,
            row_y + KEY_MARGIN,
            ((x1 - x0) - 2.0 * KEY_MARGIN as f32).round() as i32,
            key_h,
        );
        draw_key(fonts, c, s, r, k.kind, land);
    }
}

/// One key: a white box with a 1 px border, or black for a key that is on.
fn draw_key(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, r: Rect, kind: KeyKind, land: bool) {
    let label_px = if land { 20.0 } else { 28.0 };
    let (fill_ink, fg, action, label, icon) = match kind {
        KeyKind::Letter { ch, upper } => {
            let shown = if upper { ch.to_ascii_uppercase() } else { ch };
            (
                255,
                0,
                Action::Key(Key::Char(ch)),
                Some(shown.to_string()),
                None,
            )
        }
        KeyKind::Sign(ch) => (
            255,
            0,
            Action::Key(Key::Char(ch)),
            Some(ch.to_string()),
            None,
        ),
        KeyKind::Shift { on } => {
            let (bg, fg) = if on { (0, 255) } else { (255, 0) };
            (bg, fg, Action::Key(Key::Shift), None, Some(Ic::Shift))
        }
        KeyKind::Back => (255, 0, Action::Key(Key::Back), None, Some(Ic::Bs)),
        KeyKind::Toggle { to_numbers } => {
            let shown = if to_numbers { "123" } else { "ABC" };
            (
                255,
                0,
                Action::Key(Key::Toggle),
                Some(shown.to_string()),
                None,
            )
        }
        KeyKind::Space => (
            255,
            0,
            Action::Key(Key::Space),
            Some("space".to_string()),
            None,
        ),
    };
    fill_round(c, r, 8.0, fill_ink);
    stroke_round(c, r, 8.0, 1.0, 0);
    if let Some(ic) = icon {
        let size = 32;
        icons::draw(
            fonts,
            c,
            ic,
            r.x + (r.w as i32 - size) / 2,
            r.y + (r.h as i32 - size) / 2,
            size as u32,
            fg,
        );
    } else if let Some(t) = label {
        // Space and the page switch are smaller than the letters.
        let px = match kind {
            KeyKind::Space => 20.0,
            KeyKind::Toggle { .. } => label_px,
            _ => 28.0,
        };
        centred(fonts, c, r, Face::SansBold, px, &t, fg);
    }
    s.push(r, action);
}

/// A chapter name as the list shows it: a leading "Chapter " is dropped when a
/// number or word and a title follow (`brief()` in the prototype).
fn brief(s: &str) -> &str {
    let Some(head) = s.get(..7) else {
        return s;
    };
    if !head.eq_ignore_ascii_case("chapter") {
        return s;
    }
    let rest = &s[7..];
    if !rest.starts_with(char::is_whitespace) {
        return s;
    }
    let rest = rest.trim_start();
    // The rest must have a word, a space, and then more text.
    let Some(end) = rest.find(char::is_whitespace) else {
        return s;
    };
    if rest[end..].trim_start().is_empty() {
        return s;
    }
    rest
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_drops_the_chapter_word_only_before_a_title() {
        assert_eq!(
            brief("Chapter I. Down the Rabbit-Hole"),
            "I. Down the Rabbit-Hole"
        );
        assert_eq!(brief("CHAPTER 2 A Mad Tea"), "2 A Mad Tea");
        assert_eq!(brief("Chapter 1"), "Chapter 1");
        assert_eq!(brief("Chapters of Note"), "Chapters of Note");
        assert_eq!(brief("Prologue"), "Prologue");
        assert_eq!(brief(""), "");
    }

    #[test]
    fn rows_per_page_and_pages_match_the_prototype() {
        assert_eq!(rows_per_page(false), 8);
        assert_eq!(rows_per_page(true), 7);
        assert_eq!(list_pages(0, false), 1);
        assert_eq!(list_pages(8, false), 1);
        assert_eq!(list_pages(9, false), 2);
        assert_eq!(list_pages(200, true), 29);
    }

    #[test]
    fn keyboard_has_the_fat_safe_signs_only() {
        let rows = keyboard_rows(true, false, false);
        let signs: String = rows
            .iter()
            .flatten()
            .filter_map(|k| match k.kind {
                KeyKind::Sign(ch) => Some(ch),
                _ => None,
            })
            .collect();
        assert_eq!(signs, "1234567890-_.,!()@'&#+=;");
        assert!(!signs.contains('?') && !signs.contains('"'));
    }

    #[test]
    fn keyboard_heights_are_the_prototype_ones() {
        assert_eq!(keyboard_height(false), 314);
        assert_eq!(keyboard_height(true), 266);
    }

    #[test]
    fn tail_fit_keeps_the_end_of_a_long_name() {
        let mut f = Fonts::new();
        let name = "A folder with a name that goes on and on and on";
        let shown = tail_fit(&mut f, name, 200.0);
        assert!(!shown.is_empty());
        assert!(name.ends_with(shown));
        assert!(f.measure_text(Face::SansBold, 30.0, shown) <= 200.0);
        assert_eq!(tail_fit(&mut f, "", 200.0), "");
        assert_eq!(tail_fit(&mut f, "abc", 0.0), "");
    }
}
