//! Touch zones for each screen (design §7.7). Pure geometry, no device code.
//!
//! Screen is 600 x 800 px, origin top-left, y grows down. Taps are checked in
//! this order: off-screen, then the sleep corner (which wins everywhere),
//! then the bar or dialog, then the screen's own zones.

/// Screen width in pixels.
pub const SCREEN_W: i32 = 600;
/// Screen height in pixels.
pub const SCREEN_H: i32 = 800;

/// Sleep corner: top-left box, `SLEEP_CORNER` x `SLEEP_CORNER` px.
/// It wins over every other zone on every screen.
pub const SLEEP_CORNER: i32 = 100;

/// Height of the top bar (library and reader).
pub const BAR_H: i32 = 80;

// ---- Reader (spec: Reader) ------------------------------------------------
//
//   menu hidden:  x 0..200    ReaderPrev   (below the sleep corner)
//                 x 200..400  ReaderCentre (shows the menu)
//                 x 400..600  ReaderNext
//   menu shown:
//     y 0..100    top bar: sleep corner 0..100 (wins), then
//                 BarButton(0) Library 100..300, BarButton(1) Wi-Fi 300..400,
//                 BarButton(2) Aa- / Zoom- 400..500, BarButton(3) Aa+ / Zoom+ 500..600
//     y 100..150  title strip: nothing
//     y 150..620  OutsideBar (hides the menu); zoomed PDF: y 150..480
//     y 620..800  bottom panel: BarButton(4) prev chapter (or page) 0..300,
//                 BarButton(5) next chapter (or page) 300..600, both in y 692..788;
//                 the progress text above them is nothing.
//     PDF zoomed: the panel starts at y 480 (progress at its top), and the 3x3 pan
//                 pad replaces the chapter buttons. It is 270 px square, centred at
//                 x 165..435, y 524..794 (cells of 90 px). Cells are PdfPan(dx, dy); the centre is PdfFit.

/// Left edge of the middle third in the reader.
pub const READER_THIRD_1: i32 = SCREEN_W / 3;
/// Left edge of the right third in the reader.
pub const READER_THIRD_2: i32 = 2 * SCREEN_W / 3;
/// Height of the reader's menu top bar.
pub const READER_BAR_H: i32 = 100;
/// Top of the reader's bottom panel.
pub const READER_PANEL_TOP: i32 = 620;
/// Top of the bottom panel when the PDF pan pad is shown.
pub const READER_PAD_PANEL_TOP: i32 = 480;
/// Left edge of the 3x3 pan pad.
pub const PAD_X0: i32 = 165;
/// Top edge of the 3x3 pan pad.
pub const PAD_Y0: i32 = 524;
/// Side of one pan pad cell.
pub const PAD_CELL: i32 = 90;
/// Top of the chapter/page buttons in the bottom panel.
pub const READER_BTN_TOP: i32 = 692;
/// Bottom of the chapter/page buttons in the bottom panel.
pub const READER_BTN_BOTTOM: i32 = 788;

// ---- Library (spec: Library / file manager) ------------------------------
//
//   y   0..100   top bar: sleep corner 0..100 (wins), title 100..400 (no zone),
//                BarButton(0) Wi-Fi Upload 400..500, BarButton(1) Exit 500..600
//   y 100..104   4 px rule
//   y 104..184   action row, 150 px cells: LibAction(0) Back 0..150,
//                LibAction(1) + Folder 150..300, LibAction(2) Move 300..450,
//                LibAction(3) Delete 450..600. Disabled cells are still hit;
//                the app ignores them.
//   y 184..188   4 px rule
//   y 188..688   5 rows, 100 px each. x 0..100 LibSelect(i), x 100..600
//                LibRowBody(i). Only rows i < rows_on_page count.
//   y 688..692   4 px rule
//   y 692..800   nav row: x 0..200 LibraryPrevPage, x 200..400 nothing
//                (page label or toast), x 400..600 LibraryNextPage.
//                Each only when available.

/// Height of the library top bar.
pub const LIB_TOP_H: i32 = 100;
/// Top of the action row.
pub const LIB_ACTION_TOP: i32 = 104;
/// Bottom of the action row.
pub const LIB_ACTION_BOTTOM: i32 = 184;
/// Width of one action button.
pub const LIB_ACTION_W: i32 = 150;
/// Top of the list.
pub const LIB_LIST_TOP: i32 = 188;
/// Bottom of the list (5 rows).
pub const LIB_LIST_BOTTOM: i32 = 688;
/// Height of one library row.
pub const LIB_ROW_H: i32 = 100;
/// Rows on a full library page.
pub const LIB_ROWS_PER_PAGE: usize = 5;
/// Width of the select-box zone at the left of a row.
pub const LIB_SELECT_W: i32 = 100;
/// Top of the bottom nav row.
pub const LIB_NAV_TOP: i32 = 692;
/// Left of the top bar's Wi-Fi button.
pub const LIB_WIFI_X: i32 = 400;
/// Left of the top bar's Exit button.
pub const LIB_EXIT_X: i32 = 500;

// ---- Confirm dialog (spec: Delete) ----------------------------------------
//
//   card:      x 40..560, y 220..540
//   [Cancel]:  x 44..300, y 420..520
//   [Delete]:  x 300..556, y 420..520
//   inside the card but not on a button: Nothing. Outside the card: Cancel.

/// Dialog card, left edge.
pub const DIALOG_X0: i32 = 40;
/// Dialog card, right edge.
pub const DIALOG_X1: i32 = 560;
/// Dialog card, top edge.
pub const DIALOG_Y0: i32 = 220;
/// Dialog card, bottom edge.
pub const DIALOG_Y1: i32 = 540;
/// Button top edge.
pub const DIALOG_BTN_Y0: i32 = 420;
/// Button bottom edge.
pub const DIALOG_BTN_Y1: i32 = 520;
/// [Cancel] left edge.
pub const DIALOG_CANCEL_X0: i32 = 44;
/// [Cancel] right edge.
pub const DIALOG_CANCEL_X1: i32 = 300;
/// [Delete] left edge.
pub const DIALOG_OK_X0: i32 = 300;
/// [Delete] right edge.
pub const DIALOG_OK_X1: i32 = 556;

// Buttons must be at least 80 px tall (spec).
const _: () = assert!(DIALOG_BTN_Y1 - DIALOG_BTN_Y0 >= 80);

// ---- Move-to picker (spec: Move to…) ---------------------------------------
//
//   card:      x 40..560, y 60..740
//   title:     y 60..140 (black bar)
//   rows:      y 140..540, 5 rows of 80 px. MoveRow(i)
//   nav row:   y 540..620, only when paged: [Prev] x 44..300, [Next] x 300..556
//   [Cancel]:  y 620..732, x 44..556
//   outside the card: Cancel

/// Move picker card top.
pub const MOVE_Y0: i32 = 60;
/// Move picker card bottom.
pub const MOVE_Y1: i32 = 740;
/// Top of the destination rows.
pub const MOVE_ROWS_TOP: i32 = 140;
/// Height of one destination row.
pub const MOVE_ROW_H: i32 = 80;
/// Destination rows per page.
pub const MOVE_ROWS_PER_PAGE: usize = 5;
/// Top of the nav row (paged only).
pub const MOVE_NAV_TOP: i32 = 540;
/// Top of [Cancel].
pub const MOVE_CANCEL_TOP: i32 = 620;
/// Bottom of [Cancel].
pub const MOVE_CANCEL_BOTTOM: i32 = 732;

// ---- New folder (spec: New folder with on-screen keyboard) -----------------
//
//   card:      x 40..560, y 40..460 (title 40..120, field 140..220,
//              message line 240..300)
//   keyboard:  y 480..800, 4 rows of 80 px. Letter keys are 60 px wide. Rows:
//     1: Q W E R T Y U I O P                         (10 x 60)
//     2:   A S D F G H J K L                         (9 x 60, centred at x 30)
//     3: [Shift 0..90] Z X C V B N M [Del 510..600]  (7 x 60 from x 90)
//     4: [123|ABC 0..100] [Space 100..300] [Cancel 300..450] [Create 450..600]
//   The 123 page: digits 1-0; - _ ( ) . and Back 300 wide; Space full width (row 3).
//   Letter keys are upper-case here; the app sets the case typed (see keyboard.rs).

/// Card top.
pub const NEWFOLDER_Y0: i32 = 40;
/// Card bottom.
pub const NEWFOLDER_Y1: i32 = 460;
/// Top of the on-screen keyboard.
pub const KB_TOP: i32 = 480;
/// Height of one keyboard row.
pub const KB_ROW_H: i32 = 80;
/// Width of a letter key.
pub const KB_KEY_W: i32 = 60;

/// A key on the on-screen keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Back,
    Space,
    /// One-shot capital for the next letter. Drawn inverted while on.
    Shift,
    /// Switch between the letter page and the 123 page.
    Toggle,
    Cancel,
    Create,
}

/// One key placed on the keyboard: its action, left edge and width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeySpec {
    pub key: Key,
    pub x: i32,
    pub w: i32,
}

/// The keyboard rows for the letter page (`numeric == false`) or the 123 page.
pub fn keyboard(numeric: bool) -> [Vec<KeySpec>; 4] {
    let row = |keys: &str, y_w: i32| -> Vec<KeySpec> {
        keys.chars()
            .enumerate()
            .map(|(i, c)| KeySpec {
                key: Key::Char(c),
                x: i as i32 * y_w,
                w: y_w,
            })
            .collect()
    };
    if numeric {
        let bottom = vec![
            KeySpec {
                key: Key::Toggle,
                x: 0,
                w: 120,
            },
            KeySpec {
                key: Key::Cancel,
                x: 120,
                w: 240,
            },
            KeySpec {
                key: Key::Create,
                x: 360,
                w: 240,
            },
        ];
        let mut r2 = row("-_().", KB_KEY_W);
        r2.push(KeySpec {
            key: Key::Back,
            x: 300,
            w: 300,
        });
        [
            row("1234567890", KB_KEY_W),
            r2,
            vec![KeySpec {
                key: Key::Space,
                x: 0,
                w: 600,
            }],
            bottom,
        ]
    } else {
        // Row 2 is nine keys, centred.
        let r2: Vec<KeySpec> = row("ASDFGHJKL", KB_KEY_W)
            .into_iter()
            .map(|k| KeySpec { x: k.x + 30, ..k })
            .collect();
        let mut r3 = vec![KeySpec {
            key: Key::Shift,
            x: 0,
            w: 90,
        }];
        r3.extend(
            row("ZXCVBNM", KB_KEY_W)
                .into_iter()
                .map(|k| KeySpec { x: k.x + 90, ..k }),
        );
        r3.push(KeySpec {
            key: Key::Back,
            x: 510,
            w: 90,
        });
        let bottom = vec![
            KeySpec {
                key: Key::Toggle,
                x: 0,
                w: 100,
            },
            KeySpec {
                key: Key::Space,
                x: 100,
                w: 200,
            },
            KeySpec {
                key: Key::Cancel,
                x: 300,
                w: 150,
            },
            KeySpec {
                key: Key::Create,
                x: 450,
                w: 150,
            },
        ];
        [row("QWERTYUIOP", KB_KEY_W), r2, r3, bottom]
    }
}

/// What a tap means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// No action: title, gaps, message or nav middle, or off-screen.
    Nothing,
    /// Sleep corner (top-left 100x100). Works on every screen.
    Sleep,
    /// A button in the top bar, numbered from the left (or the first item).
    BarButton(usize),
    /// A tap outside the bar while it is shown. Hides the bar.
    OutsideBar,
    /// Reader: previous page (left third).
    ReaderPrev,
    /// Reader: show the bar (middle third).
    ReaderCentre,
    /// Reader: next page (right third).
    ReaderNext,
    /// Upload screen: [Retry] after no Wi-Fi or an error.
    UploadRetry,
    /// PDF pan pad: a cell other than the centre. `(dx, dy)` is -1, 0 or 1.
    PdfPan(i32, i32),
    /// PDF pan pad: the centre cell, which resets zoom to Fit.
    PdfFit,
    /// Library: the select box of row `i` on this page.
    LibSelect(usize),
    /// Library: the body of row `i` on this page.
    LibRowBody(usize),
    /// Library: action button `i` (0 Back, 1 + Folder, 2 Move, 3 Delete).
    LibAction(usize),
    /// Library: previous page.
    LibraryPrevPage,
    /// Library: next page.
    LibraryNextPage,
    /// Dialog or picker: cancel (or a tap outside the card).
    DialogCancel,
    /// Confirm dialog: [Delete].
    DialogOk,
    /// Move picker: destination row `i` on this page.
    MoveRow(usize),
    /// Move picker: previous page.
    MovePrev,
    /// Move picker: next page.
    MoveNext,
    /// New folder keyboard key.
    Key(Key),
}

fn on_screen(x: i32, y: i32) -> bool {
    (0..SCREEN_W).contains(&x) && (0..SCREEN_H).contains(&y)
}

fn in_sleep_corner(x: i32, y: i32) -> bool {
    (0..SLEEP_CORNER).contains(&x) && (0..SLEEP_CORNER).contains(&y)
}

/// Hit test for the reader.
///
/// `menu` is true while the menu is shown. `pdf_zoomed` is true for a PDF
/// zoomed past 100%, which shows the pan pad in the bottom panel.
pub fn reader_hit(x: i32, y: i32, menu: bool, pdf_zoomed: bool) -> Hit {
    if !on_screen(x, y) {
        return Hit::Nothing;
    }
    if in_sleep_corner(x, y) {
        return Hit::Sleep;
    }
    if !menu {
        return if x < READER_THIRD_1 {
            Hit::ReaderPrev
        } else if x < READER_THIRD_2 {
            Hit::ReaderCentre
        } else {
            Hit::ReaderNext
        };
    }
    if y < READER_BAR_H {
        return if x < 300 {
            Hit::BarButton(0)
        } else if x < 400 {
            Hit::BarButton(1)
        } else if x < 500 {
            Hit::BarButton(2)
        } else {
            Hit::BarButton(3)
        };
    }
    let panel_top = if pdf_zoomed {
        READER_PAD_PANEL_TOP
    } else {
        READER_PANEL_TOP
    };
    if y < panel_top {
        return if (100..150).contains(&y) {
            Hit::Nothing
        } else {
            Hit::OutsideBar
        };
    }
    if pdf_zoomed && y >= READER_PAD_PANEL_TOP {
        if (PAD_X0..PAD_X0 + 3 * PAD_CELL).contains(&x)
            && (PAD_Y0..PAD_Y0 + 3 * PAD_CELL).contains(&y)
        {
            let col = (x - PAD_X0) / PAD_CELL;
            let row = (y - PAD_Y0) / PAD_CELL;
            return if col == 1 && row == 1 {
                Hit::PdfFit
            } else {
                Hit::PdfPan(col - 1, row - 1)
            };
        }
        return Hit::Nothing;
    }
    if (READER_BTN_TOP..READER_BTN_BOTTOM).contains(&y) {
        return Hit::BarButton(if x < 300 { 4 } else { 5 });
    }
    Hit::Nothing
}

/// Hit test for the library.
///
/// `rows_on_page` is how many rows are filled (at most 5).
/// `has_prev` and `has_next` say whether the page buttons apply.
pub fn library_hit(x: i32, y: i32, rows_on_page: usize, has_prev: bool, has_next: bool) -> Hit {
    if !on_screen(x, y) {
        return Hit::Nothing;
    }
    if in_sleep_corner(x, y) {
        return Hit::Sleep;
    }
    if y < LIB_TOP_H {
        return if x < LIB_WIFI_X {
            Hit::Nothing
        } else if x < LIB_EXIT_X {
            Hit::BarButton(0)
        } else {
            Hit::BarButton(1)
        };
    }
    if (LIB_ACTION_TOP..LIB_ACTION_BOTTOM).contains(&y) {
        return Hit::LibAction((x / LIB_ACTION_W) as usize);
    }
    if (LIB_LIST_TOP..LIB_LIST_BOTTOM).contains(&y) {
        let row = ((y - LIB_LIST_TOP) / LIB_ROW_H) as usize;
        if row >= rows_on_page {
            return Hit::Nothing;
        }
        return if x < LIB_SELECT_W {
            Hit::LibSelect(row)
        } else {
            Hit::LibRowBody(row)
        };
    }
    if y < LIB_NAV_TOP {
        return Hit::Nothing;
    }
    if x < 200 {
        if has_prev {
            Hit::LibraryPrevPage
        } else {
            Hit::Nothing
        }
    } else if x >= 400 {
        if has_next {
            Hit::LibraryNextPage
        } else {
            Hit::Nothing
        }
    } else {
        Hit::Nothing
    }
}

/// Hit test for the end-of-book screen: the [Library] button, or the reader's thirds.
pub fn end_hit(x: i32, y: i32) -> Hit {
    if !on_screen(x, y) {
        return Hit::Nothing;
    }
    if in_sleep_corner(x, y) {
        return Hit::Sleep;
    }
    if (END_BUTTON_X0..END_BUTTON_X1).contains(&x) && (END_BUTTON_Y0..END_BUTTON_Y1).contains(&y) {
        return Hit::BarButton(0);
    }
    Hit::Nothing
}

/// [Library] on the end-of-book screen.
pub const END_BUTTON_X0: i32 = 150;
pub const END_BUTTON_X1: i32 = 450;
pub const END_BUTTON_Y0: i32 = 520;
pub const END_BUTTON_Y1: i32 = 600;

/// Hit test for the Upload screen (spec: Wi-Fi Upload).
///
///   y 0..100: sleep corner 0..100 (wins); the title 100..450 has no zone;
///   Done 450..600 is BarButton(0).
///   [Retry] 150..450 x 520..600 is UploadRetry, when `retry_shown`.
///   below the bar: Nothing.
pub fn upload_hit(x: i32, y: i32, retry_shown: bool) -> Hit {
    if !on_screen(x, y) {
        return Hit::Nothing;
    }
    if in_sleep_corner(x, y) {
        return Hit::Sleep;
    }
    if y < LIB_TOP_H && x >= UPLOAD_DONE_X {
        return Hit::BarButton(0);
    }
    if retry_shown
        && (UPLOAD_RETRY_X0..UPLOAD_RETRY_X1).contains(&x)
        && (UPLOAD_RETRY_Y0..UPLOAD_RETRY_Y1).contains(&y)
    {
        return Hit::UploadRetry;
    }
    Hit::Nothing
}

/// [Retry] on the Upload screen: left, right, top and bottom edges.
pub const UPLOAD_RETRY_X0: i32 = 150;
pub const UPLOAD_RETRY_X1: i32 = 450;
pub const UPLOAD_RETRY_Y0: i32 = 520;
pub const UPLOAD_RETRY_Y1: i32 = 600;

/// Left edge of the Upload screen's Done button.
pub const UPLOAD_DONE_X: i32 = 450;

/// Hit test for the confirm dialog (Delete).
pub fn dialog_hit(x: i32, y: i32) -> Hit {
    if in_sleep_corner(x, y) {
        return Hit::Sleep;
    }
    let in_card = (DIALOG_X0..DIALOG_X1).contains(&x) && (DIALOG_Y0..DIALOG_Y1).contains(&y);
    if !in_card {
        return Hit::DialogCancel;
    }
    if (DIALOG_BTN_Y0..DIALOG_BTN_Y1).contains(&y) {
        if (DIALOG_CANCEL_X0..DIALOG_CANCEL_X1).contains(&x) {
            return Hit::DialogCancel;
        }
        if (DIALOG_OK_X0..DIALOG_OK_X1).contains(&x) {
            return Hit::DialogOk;
        }
    }
    Hit::Nothing
}

/// Hit test for the Move-to picker. `rows_on_page` is how many rows are filled.
pub fn move_hit(x: i32, y: i32, rows_on_page: usize, has_prev: bool, has_next: bool) -> Hit {
    if in_sleep_corner(x, y) {
        return Hit::Sleep;
    }
    let in_card = (DIALOG_X0..DIALOG_X1).contains(&x) && (MOVE_Y0..MOVE_Y1).contains(&y);
    if !in_card {
        return Hit::DialogCancel;
    }
    if (MOVE_ROWS_TOP..MOVE_NAV_TOP).contains(&y) {
        let row = ((y - MOVE_ROWS_TOP) / MOVE_ROW_H) as usize;
        return if row < rows_on_page {
            Hit::MoveRow(row)
        } else {
            Hit::Nothing
        };
    }
    if (MOVE_NAV_TOP..MOVE_CANCEL_TOP).contains(&y) {
        return if x < DIALOG_OK_X0 && has_prev {
            Hit::MovePrev
        } else if x >= DIALOG_OK_X0 && has_next {
            Hit::MoveNext
        } else {
            Hit::Nothing
        };
    }
    if (MOVE_CANCEL_TOP..MOVE_CANCEL_BOTTOM).contains(&y) {
        return Hit::DialogCancel;
    }
    Hit::Nothing
}

/// Hit test for the New folder screen: the keyboard keys.
pub fn newfolder_hit(x: i32, y: i32, numeric: bool) -> Hit {
    if in_sleep_corner(x, y) {
        return Hit::Sleep;
    }
    if !(KB_TOP..SCREEN_H).contains(&y) || !(0..SCREEN_W).contains(&x) {
        return Hit::Nothing;
    }
    let row = ((y - KB_TOP) / KB_ROW_H) as usize;
    for spec in &keyboard(numeric)[row] {
        if (spec.x..spec.x + spec.w).contains(&x) {
            return Hit::Key(spec.key);
        }
    }
    Hit::Nothing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_corner_wins_on_every_screen() {
        assert_eq!(reader_hit(0, 0, false, false), Hit::Sleep);
        assert_eq!(reader_hit(99, 99, true, false), Hit::Sleep);
        assert_eq!(library_hit(50, 50, 5, true, true), Hit::Sleep);
        assert_eq!(dialog_hit(10, 10), Hit::Sleep);
        assert_eq!(move_hit(10, 10, 5, true, true), Hit::Sleep);
    }

    #[test]
    fn corner_edges() {
        // Just outside the 100x100 box is not the sleep corner.
        assert_eq!(reader_hit(100, 0, false, false), Hit::ReaderPrev);
        assert_eq!(reader_hit(0, 100, false, false), Hit::ReaderPrev);
        assert_eq!(reader_hit(100, 0, true, false), Hit::BarButton(0));
        assert_eq!(library_hit(100, 0, 0, false, false), Hit::Nothing);
    }

    #[test]
    fn reader_without_menu_uses_thirds() {
        assert_eq!(reader_hit(150, 400, false, false), Hit::ReaderPrev);
        assert_eq!(reader_hit(199, 400, false, false), Hit::ReaderPrev);
        assert_eq!(reader_hit(200, 400, false, false), Hit::ReaderCentre);
        assert_eq!(reader_hit(399, 400, false, false), Hit::ReaderCentre);
        assert_eq!(reader_hit(400, 400, false, false), Hit::ReaderNext);
        assert_eq!(reader_hit(599, 799, false, false), Hit::ReaderNext);
    }

    #[test]
    fn reader_menu_top_bar_buttons() {
        assert_eq!(
            reader_hit(150, 40, true, false),
            Hit::BarButton(0),
            "Library"
        );
        assert_eq!(reader_hit(350, 40, true, false), Hit::BarButton(1), "Wi-Fi");
        assert_eq!(reader_hit(450, 40, true, false), Hit::BarButton(2), "Aa-");
        assert_eq!(reader_hit(550, 40, true, false), Hit::BarButton(3), "Aa+");
        assert_eq!(reader_hit(550, 99, true, false), Hit::BarButton(3));
    }

    #[test]
    fn reader_menu_outside_hides_and_title_is_nothing() {
        assert_eq!(
            reader_hit(300, 125, true, false),
            Hit::Nothing,
            "title strip"
        );
        assert_eq!(reader_hit(300, 300, true, false), Hit::OutsideBar);
        assert_eq!(reader_hit(50, 500, true, false), Hit::OutsideBar);
    }

    #[test]
    fn reader_menu_bottom_panel_buttons() {
        assert_eq!(
            reader_hit(100, 740, true, false),
            Hit::BarButton(4),
            "prev chapter"
        );
        assert_eq!(
            reader_hit(500, 740, true, false),
            Hit::BarButton(5),
            "next chapter"
        );
        assert_eq!(
            reader_hit(300, 650, true, false),
            Hit::Nothing,
            "progress text"
        );
    }

    #[test]
    fn pdf_pan_pad_cells() {
        // Pad is x 165..435, y 524..794. Top-left cell is up and left; centre is Fit.
        assert_eq!(reader_hit(200, 560, true, true), Hit::PdfPan(-1, -1));
        assert_eq!(reader_hit(300, 660, true, true), Hit::PdfFit);
        assert_eq!(reader_hit(420, 770, true, true), Hit::PdfPan(1, 1));
        assert_eq!(reader_hit(450, 300, true, true), Hit::OutsideBar);
        assert_eq!(
            reader_hit(300, 500, true, true),
            Hit::Nothing,
            "panel text, above the pad"
        );
        // Chapter buttons are not there when the pad is shown.
        assert_eq!(reader_hit(100, 740, true, true), Hit::Nothing);
    }

    #[test]
    fn library_top_bar_zones() {
        assert_eq!(library_hit(50, 50, 5, false, false), Hit::Sleep);
        assert_eq!(library_hit(250, 50, 5, false, false), Hit::Nothing, "title");
        assert_eq!(
            library_hit(450, 50, 5, false, false),
            Hit::BarButton(0),
            "Wi-Fi"
        );
        assert_eq!(
            library_hit(550, 50, 5, false, false),
            Hit::BarButton(1),
            "Exit"
        );
    }

    #[test]
    fn library_action_row_cells() {
        assert_eq!(library_hit(10, 140, 5, false, false), Hit::LibAction(0));
        assert_eq!(library_hit(160, 140, 5, false, false), Hit::LibAction(1));
        assert_eq!(library_hit(310, 140, 5, false, false), Hit::LibAction(2));
        assert_eq!(library_hit(590, 140, 5, false, false), Hit::LibAction(3));
    }

    #[test]
    fn library_rows_have_select_box_and_body() {
        assert_eq!(library_hit(50, 188, 5, false, false), Hit::LibSelect(0));
        assert_eq!(library_hit(99, 287, 5, false, false), Hit::LibSelect(0));
        assert_eq!(library_hit(100, 287, 5, false, false), Hit::LibRowBody(0));
        assert_eq!(library_hit(300, 388, 5, false, false), Hit::LibRowBody(2));
        assert_eq!(library_hit(300, 687, 5, false, false), Hit::LibRowBody(4));
    }

    #[test]
    fn library_rows_stop_at_rows_on_page() {
        assert_eq!(library_hit(300, 288, 2, false, false), Hit::LibRowBody(1));
        assert_eq!(library_hit(300, 488, 2, false, false), Hit::Nothing);
        assert_eq!(library_hit(300, 188, 0, false, false), Hit::Nothing);
    }

    #[test]
    fn library_rules_and_gaps_are_nothing() {
        assert_eq!(library_hit(300, 102, 5, true, true), Hit::Nothing);
        assert_eq!(library_hit(300, 186, 5, true, true), Hit::Nothing);
        assert_eq!(library_hit(300, 690, 5, true, true), Hit::Nothing);
    }

    #[test]
    fn library_nav_row_halves() {
        assert_eq!(library_hit(100, 750, 5, true, true), Hit::LibraryPrevPage);
        assert_eq!(
            library_hit(300, 750, 5, true, true),
            Hit::Nothing,
            "page label"
        );
        assert_eq!(library_hit(500, 750, 5, true, true), Hit::LibraryNextPage);
        assert_eq!(library_hit(500, 799, 5, true, true), Hit::LibraryNextPage);
    }

    #[test]
    fn library_nav_respects_availability() {
        assert_eq!(library_hit(100, 750, 5, false, true), Hit::Nothing);
        assert_eq!(library_hit(500, 750, 5, true, false), Hit::Nothing);
    }

    #[test]
    fn dialog_buttons() {
        assert_eq!(dialog_hit(150, 470), Hit::DialogCancel);
        assert_eq!(dialog_hit(450, 470), Hit::DialogOk);
        assert_eq!(dialog_hit(44, 420), Hit::DialogCancel);
        assert_eq!(dialog_hit(555, 519), Hit::DialogOk);
    }

    #[test]
    fn dialog_gap_and_body_are_nothing() {
        assert_eq!(
            dialog_hit(300, 470),
            Hit::DialogOk,
            "the split belongs to Delete"
        );
        assert_eq!(dialog_hit(300, 300), Hit::Nothing);
        assert_eq!(dialog_hit(200, 410), Hit::Nothing);
    }

    #[test]
    fn dialog_outside_card_is_cancel() {
        assert_eq!(dialog_hit(200, 150), Hit::DialogCancel);
        assert_eq!(dialog_hit(300, 100), Hit::DialogCancel);
        assert_eq!(dialog_hit(300, 700), Hit::DialogCancel);
        assert_eq!(dialog_hit(-10, -10), Hit::DialogCancel);
    }

    #[test]
    fn move_picker_rows_nav_and_cancel() {
        assert_eq!(move_hit(300, 150, 5, false, false), Hit::MoveRow(0));
        assert_eq!(move_hit(300, 539, 5, false, false), Hit::MoveRow(4));
        assert_eq!(move_hit(300, 230, 2, false, false), Hit::MoveRow(1));
        assert_eq!(move_hit(300, 230, 0, false, false), Hit::Nothing);
        assert_eq!(move_hit(150, 580, 5, true, true), Hit::MovePrev);
        assert_eq!(move_hit(450, 580, 5, true, true), Hit::MoveNext);
        assert_eq!(move_hit(300, 660, 5, true, true), Hit::DialogCancel);
        assert_eq!(move_hit(300, 20, 5, true, true), Hit::DialogCancel);
    }

    #[test]
    fn keyboard_rows_fit_and_keys_do_not_overlap() {
        for numeric in [false, true] {
            for (r, row) in keyboard(numeric).iter().enumerate() {
                let mut covered = vec![false; 600];
                for spec in row {
                    assert!(
                        spec.x >= 0 && spec.x + spec.w <= 600,
                        "row {r} key {:?}",
                        spec.key
                    );
                    for x in spec.x..spec.x + spec.w {
                        assert!(!covered[x as usize], "row {r} overlap at {x}");
                        covered[x as usize] = true;
                    }
                }
            }
        }
    }

    #[test]
    fn keyboard_keys_hit_their_own_cell() {
        assert_eq!(newfolder_hit(30, 520, false), Hit::Key(Key::Char('Q')));
        assert_eq!(newfolder_hit(570, 520, false), Hit::Key(Key::Char('P')));
        assert_eq!(newfolder_hit(40, 600, false), Hit::Key(Key::Char('A')));
        assert_eq!(newfolder_hit(30, 680, false), Hit::Key(Key::Shift));
        assert_eq!(newfolder_hit(120, 680, false), Hit::Key(Key::Char('Z')));
        assert_eq!(newfolder_hit(570, 680, false), Hit::Key(Key::Back));
        assert_eq!(newfolder_hit(50, 760, false), Hit::Key(Key::Toggle));
        assert_eq!(newfolder_hit(200, 760, false), Hit::Key(Key::Space));
        assert_eq!(newfolder_hit(370, 760, false), Hit::Key(Key::Cancel));
        assert_eq!(newfolder_hit(500, 760, false), Hit::Key(Key::Create));
        assert_eq!(
            newfolder_hit(300, 400, false),
            Hit::Nothing,
            "above the keyboard"
        );
    }

    #[test]
    fn upload_done_button_zone() {
        assert_eq!(upload_hit(500, 40, false), Hit::BarButton(0));
        assert_eq!(upload_hit(450, 99, false), Hit::BarButton(0));
        assert_eq!(upload_hit(300, 40, false), Hit::Nothing);
        assert_eq!(upload_hit(10, 10, false), Hit::Sleep);
        assert_eq!(upload_hit(300, 560, true), Hit::UploadRetry);
        assert_eq!(upload_hit(300, 560, false), Hit::Nothing);
    }
}
