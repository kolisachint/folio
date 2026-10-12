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

// ---- Reader (§7.7) -------------------------------------------------------
//
//   bar shown:        y 0..80 holds 3 equal buttons, each 200 px wide:
//                     [Library] x 0..200 | [Upload] x 200..400 | [Sleep] x 400..600
//                     any other tap is OutsideBar (hides the bar)
//   bar hidden:       x 0..200   ReaderPrev
//                     x 200..400 ReaderCentre (shows the bar)
//                     x 400..600 ReaderNext
//
// The bar buttons are BarButton(0), BarButton(1) and BarButton(2).

/// Left edge of the middle third in the reader.
pub const READER_THIRD_1: i32 = SCREEN_W / 3;
/// Left edge of the right third in the reader.
pub const READER_THIRD_2: i32 = 2 * SCREEN_W / 3;

// ---- Library (§7.7) ------------------------------------------------------
//
//   y   0..80    bar: [Upload] x 100..350 | [Exit to Kindle] x 350..600
//                (x 0..100 is the sleep corner, which wins)
//   y  80..580   5 rows, 100 px each. Row i is LibraryRow(i), but only when
//                i < rows_on_page. Otherwise Nothing.
//   y 580..620   message line: Nothing
//   y 620..800   nav row. Left half (x < 300) LibraryPrevPage, right half
//                (x >= 300) LibraryNextPage. Each only when available.
//                Taps below y 700 count as nav too (the spec allows that).
//
// The bar buttons are BarButton(0) for Upload and BarButton(1) for Exit.

/// Top of the library's row area.
pub const LIB_ROWS_TOP: i32 = BAR_H;
/// Height of one library row.
pub const LIB_ROW_H: i32 = 100;
/// Rows on a full library page.
pub const LIB_ROWS_PER_PAGE: usize = 5;
/// Top of the message line.
pub const LIB_MSG_TOP: i32 = LIB_ROWS_TOP + LIB_ROW_H * LIB_ROWS_PER_PAGE as i32;
/// Top of the nav row (also the bottom of the message line).
pub const LIB_NAV_TOP: i32 = 620;
/// Where the Upload / Exit split sits in the library bar.
pub const LIB_BAR_SPLIT: i32 = 350;
/// Left edge of the library bar buttons (the sleep corner is left of this).
pub const LIB_BAR_LEFT: i32 = SLEEP_CORNER;
/// Left/right split of the nav row.
pub const LIB_NAV_SPLIT: i32 = SCREEN_W / 2;

// ---- Confirm dialog (§7.7) -----------------------------------------------
//
//   box:        x 40..560, y 260..540
//   [Cancel]:   x 60..260, y 440..520  (220 x 80)
//   [Remove]:   x 340..540, y 440..520 (220 x 80)
//   between the buttons, or inside the box above them: Nothing
//   outside the box: Cancel

/// Dialog box, left edge.
pub const DIALOG_X0: i32 = 40;
/// Dialog box, right edge.
pub const DIALOG_X1: i32 = 560;
/// Dialog box, top edge.
pub const DIALOG_Y0: i32 = 260;
/// Dialog box, bottom edge.
pub const DIALOG_Y1: i32 = 540;
/// Button top edge.
pub const DIALOG_BTN_Y0: i32 = 440;
/// Button bottom edge.
pub const DIALOG_BTN_Y1: i32 = 520;
/// [Cancel] left edge.
pub const DIALOG_CANCEL_X0: i32 = 60;
/// [Cancel] right edge.
pub const DIALOG_CANCEL_X1: i32 = 260;
/// [Remove] left edge.
pub const DIALOG_REMOVE_X0: i32 = 340;
/// [Remove] right edge.
pub const DIALOG_REMOVE_X1: i32 = 540;

// Buttons must be at least 80 px tall (§7.7).
const _: () = assert!(DIALOG_BTN_Y1 - DIALOG_BTN_Y0 >= 80);

/// What a tap means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// No action: message line, gaps, or off-screen.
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
    /// Library: a book row, numbered from the top of the page.
    LibraryRow(usize),
    /// Library: previous page.
    LibraryPrevPage,
    /// Library: next page.
    LibraryNextPage,
    /// Confirm dialog: [Cancel], or a tap outside the box.
    DialogCancel,
    /// Confirm dialog: [Remove].
    DialogRemove,
}

fn on_screen(x: i32, y: i32) -> bool {
    (0..SCREEN_W).contains(&x) && (0..SCREEN_H).contains(&y)
}

fn in_sleep_corner(x: i32, y: i32) -> bool {
    (0..SLEEP_CORNER).contains(&x) && (0..SLEEP_CORNER).contains(&y)
}

/// Hit test for the reader.
pub fn reader_hit(x: i32, y: i32, bar_shown: bool) -> Hit {
    if !on_screen(x, y) {
        return Hit::Nothing;
    }
    if in_sleep_corner(x, y) {
        return Hit::Sleep;
    }
    if bar_shown {
        if y >= BAR_H {
            return Hit::OutsideBar;
        }
        return if x < READER_THIRD_1 {
            Hit::BarButton(0)
        } else if x < READER_THIRD_2 {
            Hit::BarButton(1)
        } else {
            Hit::BarButton(2)
        };
    }
    if x < READER_THIRD_1 {
        Hit::ReaderPrev
    } else if x < READER_THIRD_2 {
        Hit::ReaderCentre
    } else {
        Hit::ReaderNext
    }
}

/// Hit test for the library.
///
/// `rows_on_page` is how many book rows are filled (at most 5).
/// `has_prev` and `has_next` say whether the page buttons are available.
pub fn library_hit(x: i32, y: i32, rows_on_page: usize, has_prev: bool, has_next: bool) -> Hit {
    if !on_screen(x, y) {
        return Hit::Nothing;
    }
    if in_sleep_corner(x, y) {
        return Hit::Sleep;
    }
    if y < LIB_ROWS_TOP {
        return if x < LIB_BAR_SPLIT {
            Hit::BarButton(0)
        } else {
            Hit::BarButton(1)
        };
    }
    if y < LIB_MSG_TOP {
        let row = ((y - LIB_ROWS_TOP) / LIB_ROW_H) as usize;
        return if row < rows_on_page {
            Hit::LibraryRow(row)
        } else {
            Hit::Nothing
        };
    }
    if y < LIB_NAV_TOP {
        return Hit::Nothing;
    }
    if x < LIB_NAV_SPLIT {
        if has_prev {
            Hit::LibraryPrevPage
        } else {
            Hit::Nothing
        }
    } else if has_next {
        Hit::LibraryNextPage
    } else {
        Hit::Nothing
    }
}

/// Hit test for the confirm dialog.
pub fn dialog_hit(x: i32, y: i32) -> Hit {
    if in_sleep_corner(x, y) {
        return Hit::Sleep;
    }
    let in_box = (DIALOG_X0..DIALOG_X1).contains(&x) && (DIALOG_Y0..DIALOG_Y1).contains(&y);
    if !in_box {
        return Hit::DialogCancel;
    }
    if (DIALOG_BTN_Y0..DIALOG_BTN_Y1).contains(&y) {
        if (DIALOG_CANCEL_X0..DIALOG_CANCEL_X1).contains(&x) {
            return Hit::DialogCancel;
        }
        if (DIALOG_REMOVE_X0..DIALOG_REMOVE_X1).contains(&x) {
            return Hit::DialogRemove;
        }
    }
    Hit::Nothing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_corner_wins_on_every_screen() {
        assert_eq!(reader_hit(0, 0, false), Hit::Sleep);
        assert_eq!(reader_hit(99, 99, true), Hit::Sleep);
        assert_eq!(library_hit(50, 50, 5, true, true), Hit::Sleep);
        assert_eq!(dialog_hit(10, 10), Hit::Sleep);
    }

    #[test]
    fn corner_edges() {
        // Just outside the 100x100 box is not the sleep corner.
        assert_eq!(reader_hit(100, 0, false), Hit::ReaderPrev);
        assert_eq!(reader_hit(0, 100, false), Hit::ReaderPrev);
        assert_eq!(reader_hit(100, 0, true), Hit::BarButton(0));
        assert_eq!(library_hit(100, 0, 0, false, false), Hit::BarButton(0));
    }

    #[test]
    fn reader_without_bar_uses_thirds() {
        assert_eq!(reader_hit(150, 400, false), Hit::ReaderPrev);
        assert_eq!(reader_hit(199, 400, false), Hit::ReaderPrev);
        assert_eq!(reader_hit(200, 400, false), Hit::ReaderCentre);
        assert_eq!(reader_hit(399, 400, false), Hit::ReaderCentre);
        assert_eq!(reader_hit(400, 400, false), Hit::ReaderNext);
        assert_eq!(reader_hit(599, 799, false), Hit::ReaderNext);
    }

    #[test]
    fn reader_with_bar_has_three_buttons_and_outside() {
        assert_eq!(reader_hit(150, 40, true), Hit::BarButton(0));
        assert_eq!(reader_hit(250, 40, true), Hit::BarButton(1));
        assert_eq!(reader_hit(500, 40, true), Hit::BarButton(2));
        assert_eq!(reader_hit(500, 79, true), Hit::BarButton(2));
        assert_eq!(reader_hit(500, 80, true), Hit::OutsideBar);
        assert_eq!(reader_hit(300, 500, true), Hit::OutsideBar);
        // A tap on the left third below the bar hides the bar, not a page turn.
        assert_eq!(reader_hit(50, 500, true), Hit::OutsideBar);
    }

    #[test]
    fn reader_off_screen_is_nothing() {
        assert_eq!(reader_hit(-5, 10, false), Hit::Nothing);
        assert_eq!(reader_hit(600, 10, false), Hit::Nothing);
        assert_eq!(reader_hit(10, 800, true), Hit::Nothing);
    }

    #[test]
    fn library_bar_buttons() {
        assert_eq!(library_hit(150, 40, 5, false, false), Hit::BarButton(0));
        assert_eq!(library_hit(349, 40, 5, false, false), Hit::BarButton(0));
        assert_eq!(library_hit(350, 40, 5, false, false), Hit::BarButton(1));
        assert_eq!(library_hit(580, 79, 5, false, false), Hit::BarButton(1));
    }

    #[test]
    fn library_rows_follow_geometry() {
        assert_eq!(library_hit(300, 80, 5, false, false), Hit::LibraryRow(0));
        assert_eq!(library_hit(300, 179, 5, false, false), Hit::LibraryRow(0));
        assert_eq!(library_hit(300, 180, 5, false, false), Hit::LibraryRow(1));
        assert_eq!(library_hit(300, 579, 5, false, false), Hit::LibraryRow(4));
    }

    #[test]
    fn library_rows_stop_at_rows_on_page() {
        assert_eq!(library_hit(300, 180, 2, false, false), Hit::LibraryRow(1));
        assert_eq!(library_hit(300, 480, 2, false, false), Hit::Nothing);
        assert_eq!(library_hit(300, 80, 0, false, false), Hit::Nothing);
    }

    #[test]
    fn library_message_line_is_nothing() {
        assert_eq!(library_hit(300, 580, 5, true, true), Hit::Nothing);
        assert_eq!(library_hit(50, 619, 5, true, true), Hit::Nothing);
    }

    #[test]
    fn library_nav_row_halves() {
        assert_eq!(library_hit(100, 650, 5, true, true), Hit::LibraryPrevPage);
        assert_eq!(library_hit(299, 650, 5, true, true), Hit::LibraryPrevPage);
        assert_eq!(library_hit(300, 650, 5, true, true), Hit::LibraryNextPage);
        assert_eq!(library_hit(500, 650, 5, true, true), Hit::LibraryNextPage);
        // Below y 700, down to 800, is still the nav row.
        assert_eq!(library_hit(100, 750, 5, true, true), Hit::LibraryPrevPage);
        assert_eq!(library_hit(500, 799, 5, true, true), Hit::LibraryNextPage);
        assert_eq!(library_hit(500, 800, 5, true, true), Hit::Nothing);
    }

    #[test]
    fn library_nav_respects_availability() {
        assert_eq!(library_hit(100, 650, 5, false, true), Hit::Nothing);
        assert_eq!(library_hit(500, 650, 5, true, false), Hit::Nothing);
    }

    #[test]
    fn dialog_buttons() {
        assert_eq!(dialog_hit(150, 480), Hit::DialogCancel);
        assert_eq!(dialog_hit(450, 480), Hit::DialogRemove);
        assert_eq!(dialog_hit(60, 440), Hit::DialogCancel);
        assert_eq!(dialog_hit(539, 519), Hit::DialogRemove);
    }

    #[test]
    fn dialog_gap_and_body_are_nothing() {
        assert_eq!(dialog_hit(300, 480), Hit::Nothing);
        assert_eq!(dialog_hit(300, 300), Hit::Nothing);
    }

    #[test]
    fn dialog_outside_box_is_cancel() {
        assert_eq!(dialog_hit(200, 150), Hit::DialogCancel);
        assert_eq!(dialog_hit(300, 100), Hit::DialogCancel);
        assert_eq!(dialog_hit(300, 700), Hit::DialogCancel);
        assert_eq!(dialog_hit(-10, -10), Hit::DialogCancel);
    }
}
