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
//                 pad replaces the chapter buttons. It is 270 px square at
//                 x 165..435, y 528..798 (cells of 90 px). Cells are PdfPan(dx, dy); the centre is PdfFit.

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
pub const PAD_Y0: i32 = 528;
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
//   card:      x 40..560, top 230. Title bar 234..314 (4 px border inside).
//              Message block: 40 px, 38 px per line, 40 px (one line: 314..432).
//   buttons:   a 4 px rule, then 96 px: [Cancel] x 44..300, [Delete] x 300..556
//              (one line: y 436..532). The card grows by 38 px per message line.
//   inside the card but not on a button: Nothing. Outside the card: Cancel.

/// Dialog card, left edge.
pub const DIALOG_X0: i32 = 40;
/// Dialog card, right edge.
pub const DIALOG_X1: i32 = 560;
/// Dialog card, top edge.
pub const DIALOG_Y0: i32 = 230;
/// [Cancel] left edge.
pub const DIALOG_CANCEL_X0: i32 = 44;
/// [Cancel] right edge.
pub const DIALOG_CANCEL_X1: i32 = 300;
/// [Delete] left edge.
pub const DIALOG_OK_X0: i32 = 300;
/// [Delete] right edge.
pub const DIALOG_OK_X1: i32 = 556;

/// Most message lines the delete dialog shows.
pub const DIALOG_MAX_LINES: usize = 3;

/// Where the delete dialog's parts sit for a message of `lines` lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogGeom {
    /// Card bottom edge (exclusive).
    pub y1: i32,
    /// Button top edge.
    pub btn_y0: i32,
    /// Button bottom edge (exclusive).
    pub btn_y1: i32,
}

/// Geometry of the delete dialog for `lines` message lines (1 to 3).
pub fn dialog_geom(lines: usize) -> DialogGeom {
    let lines = lines.clamp(1, DIALOG_MAX_LINES) as i32;
    // 4 px top border, 80 px title, message block, 4 px rule, 96 px buttons, 4 px bottom.
    let body = 80 + 38 * lines;
    let btn_y0 = DIALOG_Y0 + 4 + 80 + body + 4;
    DialogGeom {
        y1: btn_y0 + 96 + 4,
        btn_y0,
        btn_y1: btn_y0 + 96,
    }
}

// ---- Move-to picker (spec: Move to…) ---------------------------------------
//
//   card:      x 40..560, centred vertically (never above y 110)
//   title:     a 80 px black bar under a 4 px border
//   rows:      80 px each (76 px plus a 4 px rule), MoveRow(i)
//   pager:     only when there is more than one page: [Prev] x 44..144,
//              [Next] x 456..556, 80 px tall with a rule under it
//   [Cancel]:  100 px tall, x 44..556
//   outside the card: Cancel

/// Vertical layout of the move picker for `rows` destinations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveGeom {
    /// Card top edge.
    pub top: i32,
    /// Card bottom edge (exclusive).
    pub bottom: i32,
    /// Top of the first destination row.
    pub rows_top: i32,
    /// Top of the pager row (or of [Cancel] when there is no pager).
    pub nav_top: i32,
    /// Top of [Cancel].
    pub cancel_top: i32,
}

/// Move picker geometry. `rows` is the number of destinations on this page
/// (at least one row is drawn); `paged` says whether the pager shows.
pub fn move_geom(rows: usize, paged: bool) -> MoveGeom {
    let n = rows.max(1) as i32;
    let pager = if paged { 80 } else { 0 };
    let inner = 80 + 80 * n + pager + 100;
    let top = ((SCREEN_H - (inner + 4)) / 2).max(110);
    let rows_top = top + 4 + 80;
    let nav_top = rows_top + 80 * n;
    MoveGeom {
        top,
        bottom: top + inner + 8,
        rows_top,
        nav_top,
        cancel_top: nav_top + pager,
    }
}

/// Destination rows per page.
pub const MOVE_ROWS_PER_PAGE: usize = 5;

// ---- New folder (spec: New folder with on-screen keyboard) -----------------
//
//   card:      x 40..560, y 110..389 (title 114..194, "Folder name" 214,
//              field 249..321, hint line 335..361)
//   keyboard:  a 4 px rule at y 476, then y 480..800, 4 rows of 80 px.
//              Keys are 60 px wide, 2 px border. There is no Shift key; the
//              first character typed into an empty name is a capital.
//   Letter page:
//     1: q w e r t y u i o p                         (10 x 60)
//     2: a s d f g h j k l [Del]                     (9 x 60 from x 0, Del 540..600)
//     3: z x c v b n m [space 420..540] [Del 540..600] (7 x 60, space 120, Del 60)
//     4: [123|ABC 0..120] [Space 120..360] [Cancel 360..480] [Create 480..600]
//   The 123 page:
//     1: 1 2 3 4 5 6 7 8 9 0                         (10 x 60)
//     2: - _ . , ! ( ) @ ' [Del]                     (9 x 60, Del 540..600)
//     3: & # + = ; [ ] [space 420..540] [Del 540..600] (7 x 60, space 120, Del 60)
//     4: as the letter page.
//   The punctuation is the FAT-safe replacement for the prototype's / \ : " ?
//   Labels are lowercase; the app sets the case typed (see keyboard.rs).

/// Card top.
pub const NEWFOLDER_Y0: i32 = 110;
/// Card bottom (one hint line).
pub const NEWFOLDER_Y1: i32 = 389;
/// Top of the on-screen keyboard (its 4 px rule sits just above).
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

/// The keyboard rows for the letter page (`numeric == false`) or the symbol page.
pub fn keyboard(numeric: bool) -> [Vec<KeySpec>; 4] {
    let row = |keys: &str, x0: i32, w: i32| -> Vec<KeySpec> {
        keys.chars()
            .enumerate()
            .map(|(i, c)| KeySpec {
                key: Key::Char(c),
                x: x0 + i as i32 * w,
                w,
            })
            .collect()
    };
    // Row 4 is the same on both pages.
    let bottom = vec![
        KeySpec {
            key: Key::Toggle,
            x: 0,
            w: 120,
        },
        KeySpec {
            key: Key::Space,
            x: 120,
            w: 240,
        },
        KeySpec {
            key: Key::Cancel,
            x: 360,
            w: 120,
        },
        KeySpec {
            key: Key::Create,
            x: 480,
            w: 120,
        },
    ];
    let back = |x: i32| KeySpec {
        key: Key::Back,
        x,
        w: KB_KEY_W,
    };
    let space_120 = KeySpec {
        key: Key::Space,
        x: 420,
        w: 120,
    };
    if numeric {
        let mut r2 = row("-_.,!()@'", 0, KB_KEY_W);
        r2.push(back(540));
        let mut r3 = row("&#+=;[]", 0, KB_KEY_W);
        r3.push(space_120);
        r3.push(back(540));
        [row("1234567890", 0, KB_KEY_W), r2, r3, bottom]
    } else {
        let mut r2 = row("asdfghjkl", 0, KB_KEY_W);
        r2.push(back(540));
        let mut r3 = row("zxcvbnm", 0, KB_KEY_W);
        r3.push(space_120);
        r3.push(back(540));
        [row("qwertyuiop", 0, KB_KEY_W), r2, r3, bottom]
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
            // The demo's corner cells are empty: they do nothing.
            return match (col, row) {
                (1, 1) => Hit::PdfFit,
                (1, _) | (_, 1) => Hit::PdfPan(col - 1, row - 1),
                _ => Hit::Nothing,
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

/// [Library] on the end-of-book screen (280 x 100, centred).
pub const END_BUTTON_X0: i32 = 160;
pub const END_BUTTON_X1: i32 = 440;
pub const END_BUTTON_Y0: i32 = 477;
pub const END_BUTTON_Y1: i32 = 577;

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

/// [Retry] on the Upload screen (240 x 100, centred): left, right, top and bottom edges.
pub const UPLOAD_RETRY_X0: i32 = 180;
pub const UPLOAD_RETRY_X1: i32 = 420;
pub const UPLOAD_RETRY_Y0: i32 = 457;
pub const UPLOAD_RETRY_Y1: i32 = 557;

/// Left edge of the Upload screen's Done button.
pub const UPLOAD_DONE_X: i32 = 450;

/// Hit test for the confirm dialog (Delete). `lines` is the message's line count.
pub fn dialog_hit(x: i32, y: i32, lines: usize) -> Hit {
    if in_sleep_corner(x, y) {
        return Hit::Sleep;
    }
    let g = dialog_geom(lines);
    let in_card = (DIALOG_X0..DIALOG_X1).contains(&x) && (DIALOG_Y0..g.y1).contains(&y);
    if !in_card {
        return Hit::DialogCancel;
    }
    if (g.btn_y0..g.btn_y1).contains(&y) {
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
/// The pager shows when either page button is available.
pub fn move_hit(x: i32, y: i32, rows_on_page: usize, has_prev: bool, has_next: bool) -> Hit {
    if in_sleep_corner(x, y) {
        return Hit::Sleep;
    }
    let paged = has_prev || has_next;
    let g = move_geom(rows_on_page, paged);
    let in_card = (DIALOG_X0..DIALOG_X1).contains(&x) && (g.top..g.bottom).contains(&y);
    if !in_card {
        return Hit::DialogCancel;
    }
    if (g.rows_top..g.nav_top).contains(&y) {
        let row = ((y - g.rows_top) / 80) as usize;
        return if row < rows_on_page {
            Hit::MoveRow(row)
        } else {
            Hit::Nothing
        };
    }
    if paged && (g.nav_top..g.cancel_top).contains(&y) {
        // Prev: x 44..144. Next: x 456..556. The page label between them does nothing.
        return if x < 144 && has_prev {
            Hit::MovePrev
        } else if (456..DIALOG_X1 - 4).contains(&x) && has_next {
            Hit::MoveNext
        } else {
            Hit::Nothing
        };
    }
    if (g.cancel_top..g.cancel_top + 100).contains(&y) {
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
        assert_eq!(dialog_hit(10, 10, 1), Hit::Sleep);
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
        // Pad is x 165..435, y 528..798. Edge cells pan, the centre is Fit,
        // and the corners are empty.
        assert_eq!(reader_hit(300, 560, true, true), Hit::PdfPan(0, -1), "up");
        assert_eq!(reader_hit(200, 660, true, true), Hit::PdfPan(-1, 0), "left");
        assert_eq!(reader_hit(420, 660, true, true), Hit::PdfPan(1, 0), "right");
        assert_eq!(reader_hit(300, 770, true, true), Hit::PdfPan(0, 1), "down");
        assert_eq!(reader_hit(200, 560, true, true), Hit::Nothing, "corner");
        assert_eq!(reader_hit(300, 660, true, true), Hit::PdfFit);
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
    fn dialog_geometry_matches_the_demo_for_one_line() {
        // Demo: card 230..536, buttons 436..532.
        let g = dialog_geom(1);
        assert_eq!((g.btn_y0, g.btn_y1, g.y1), (436, 532, 536));
        // Each extra message line adds 38 px to the card.
        assert_eq!(dialog_geom(2).y1, 574);
        assert_eq!(dialog_geom(9).y1, dialog_geom(3).y1, "clamped to 3 lines");
    }

    #[test]
    fn dialog_buttons() {
        assert_eq!(dialog_hit(150, 470, 1), Hit::DialogCancel);
        assert_eq!(dialog_hit(450, 470, 1), Hit::DialogOk);
        assert_eq!(dialog_hit(44, 440, 1), Hit::DialogCancel);
        assert_eq!(dialog_hit(555, 531, 1), Hit::DialogOk);
        // Two lines: the buttons move down by 38 px.
        assert_eq!(dialog_hit(450, 470, 2), Hit::Nothing);
        assert_eq!(dialog_hit(450, 508, 2), Hit::DialogOk);
    }

    #[test]
    fn dialog_gap_and_body_are_nothing() {
        assert_eq!(
            dialog_hit(300, 470, 1),
            Hit::DialogOk,
            "the split belongs to Delete"
        );
        assert_eq!(dialog_hit(300, 300, 1), Hit::Nothing);
        assert_eq!(dialog_hit(200, 410, 1), Hit::Nothing);
    }

    #[test]
    fn dialog_outside_card_is_cancel() {
        assert_eq!(dialog_hit(200, 150, 1), Hit::DialogCancel);
        assert_eq!(dialog_hit(300, 100, 1), Hit::DialogCancel);
        assert_eq!(dialog_hit(300, 700, 1), Hit::DialogCancel);
        assert_eq!(dialog_hit(-10, -10, 1), Hit::DialogCancel);
    }

    #[test]
    fn move_picker_rows_nav_and_cancel() {
        // Five rows and a pager: card 110..778 (never above 110), rows 194..594,
        // pager 594..674, Cancel 674..774.
        let g = move_geom(5, true);
        assert_eq!(
            (g.top, g.rows_top, g.nav_top, g.cancel_top),
            (110, 194, 594, 674)
        );
        assert_eq!(move_hit(300, 194, 5, false, true), Hit::MoveRow(0));
        assert_eq!(move_hit(300, 593, 5, false, true), Hit::MoveRow(4));
        assert_eq!(
            move_hit(300, 150, 5, false, true),
            Hit::Nothing,
            "title bar"
        );
        assert_eq!(move_hit(120, 620, 5, true, true), Hit::MovePrev);
        assert_eq!(move_hit(500, 620, 5, true, true), Hit::MoveNext);
        assert_eq!(
            move_hit(300, 620, 5, true, true),
            Hit::Nothing,
            "page label"
        );
        assert_eq!(move_hit(300, 700, 5, true, true), Hit::DialogCancel);
        assert_eq!(move_hit(300, 20, 5, true, true), Hit::DialogCancel);
        // Two rows, no pager: Cancel follows the rows directly.
        assert_eq!(move_hit(300, 320, 2, false, false), Hit::MoveRow(0));
        assert_eq!(move_hit(300, 400, 2, false, false), Hit::MoveRow(1));
        assert_eq!(move_hit(300, 500, 2, false, false), Hit::DialogCancel);
        // No destinations: the "no folder" line is not a row.
        assert_eq!(move_hit(300, 320, 0, false, false), Hit::Nothing);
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
                for (x, seen) in covered.iter().enumerate() {
                    assert!(*seen, "row {r} gap at {x}");
                }
            }
        }
    }

    #[test]
    fn keyboard_keys_hit_their_own_cell() {
        // Letter page.
        assert_eq!(newfolder_hit(30, 520, false), Hit::Key(Key::Char('q')));
        assert_eq!(newfolder_hit(570, 520, false), Hit::Key(Key::Char('p')));
        assert_eq!(newfolder_hit(10, 600, false), Hit::Key(Key::Char('a')));
        assert_eq!(newfolder_hit(530, 600, false), Hit::Key(Key::Char('l')));
        assert_eq!(newfolder_hit(570, 600, false), Hit::Key(Key::Back));
        assert_eq!(newfolder_hit(30, 680, false), Hit::Key(Key::Char('z')));
        assert_eq!(newfolder_hit(390, 680, false), Hit::Key(Key::Char('m')));
        assert_eq!(newfolder_hit(450, 680, false), Hit::Key(Key::Space));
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
    fn keyboard_labels_are_lowercase() {
        for numeric in [false, true] {
            for row in keyboard(numeric) {
                for spec in &row {
                    if let Key::Char(ch) = spec.key {
                        assert!(!ch.is_ascii_uppercase(), "{ch}");
                    }
                }
            }
        }
    }

    #[test]
    fn keyboard_rows_match_the_v2_layout() {
        let letter = keyboard(false);
        let xs = |row: &[KeySpec]| -> Vec<(i32, i32)> { row.iter().map(|k| (k.x, k.w)).collect() };
        assert_eq!(xs(&letter[0]).len(), 10);
        assert!(xs(&letter[0]).iter().all(|&(x, w)| w == 60 && x % 60 == 0));
        // Row 2: nine letters from x=0, Backspace at x=540.
        assert_eq!(letter[1].len(), 10);
        assert_eq!((letter[1][0].key, letter[1][0].x), (Key::Char('a'), 0));
        assert_eq!(
            (letter[1][9].key, letter[1][9].x, letter[1][9].w),
            (Key::Back, 540, 60)
        );
        // Row 3: seven letters, 120 px space, 60 px Backspace.
        assert_eq!(letter[2].len(), 9);
        assert_eq!(letter[2][7].key, Key::Space);
        assert_eq!((letter[2][7].x, letter[2][7].w), (420, 120));
        assert_eq!((letter[2][8].key, letter[2][8].x), (Key::Back, 540));
        // Row 4: toggle, space, cancel, create.
        assert_eq!(
            xs(&letter[3]),
            vec![(0, 120), (120, 240), (360, 120), (480, 120)]
        );
        assert_eq!(
            letter[3].iter().map(|k| k.key).collect::<Vec<_>>(),
            vec![Key::Toggle, Key::Space, Key::Cancel, Key::Create]
        );

        // Symbol page: digits, 9 punctuation keys, 7 more, same bottom row.
        let sym = keyboard(true);
        let chars = |row: &[KeySpec]| -> String {
            row.iter()
                .filter_map(|k| match k.key {
                    Key::Char(c) => Some(c),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(chars(&sym[0]), "1234567890");
        assert_eq!(chars(&sym[1]), "-_.,!()@'");
        assert_eq!(chars(&sym[2]), "&#+=;[]");
        assert_eq!(sym[1].last().unwrap().key, Key::Back);
        assert_eq!(
            (sym[1].last().unwrap().x, sym[1].last().unwrap().w),
            (540, 60)
        );
        assert_eq!(sym[2][7].key, Key::Space);
        assert_eq!((sym[2][7].x, sym[2][7].w), (420, 120));
        assert_eq!(sym[2][8].key, Key::Back);
        assert_eq!(sym[3], letter[3]);
    }

    #[test]
    fn keyboard_punctuation_is_fat_safe() {
        for numeric in [false, true] {
            for row in keyboard(numeric) {
                for spec in row {
                    if let Key::Char(ch) = spec.key {
                        assert!(
                            !matches!(ch, '/' | '\\' | ':' | '"' | '?' | '*' | '<' | '>' | '|'),
                            "{ch:?} is not FAT-safe"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn upload_done_button_zone() {
        assert_eq!(upload_hit(500, 40, false), Hit::BarButton(0));
        assert_eq!(upload_hit(450, 99, false), Hit::BarButton(0));
        assert_eq!(upload_hit(300, 40, false), Hit::Nothing);
        assert_eq!(upload_hit(10, 10, false), Hit::Sleep);
        assert_eq!(upload_hit(300, 500, true), Hit::UploadRetry);
        assert_eq!(upload_hit(300, 500, false), Hit::Nothing);
        assert_eq!(upload_hit(300, 560, true), Hit::Nothing, "below Retry");
    }
}
