//! Where a finger does what on a reading page. The first-book page
//! (`screens::read::tip`) shows these places; keep the two together.

use crate::kit::{H, W};

/// The ribbon in the top right corner.
pub const RIBBON: (i32, i32) = (180, 150);
/// Height of the bands at the top and bottom that call the tools.
pub const TOOLS: i32 = 130;
/// Width of the strip at the right edge that shows pages under the finger.
pub const EDGE: i32 = 90;
/// A finger moving this far sideways turns a page.
const SIDE: i32 = 110;
/// Up or down this far leaves the page or calls the tools, if it starts
/// within [`REACH`] of the edge.
const UPDOWN: i32 = 160;
const REACH: i32 = 400;

/// The short bar at the bottom, with room around it: always the tools.
pub fn on_handle(x: i32, y: i32) -> bool {
    y >= H - TOOLS && (x - W / 2).abs() <= 130
}

/// The strip at the very bottom, where the pen too comes to call the tools
/// and hardly ever to write.
pub fn at_foot(x: i32, y: i32) -> bool {
    y >= H - 90 || on_handle(x, y)
}

/// What a tap on a page does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Tools,
    Mark,
    Back,
    Next,
}

/// `ribbon`: this page has one (a picture book has none).
pub fn zone(x: i32, y: i32, ribbon: bool) -> Zone {
    if ribbon && x >= W - RIBBON.0 && y < RIBBON.1 {
        Zone::Mark
    } else if !(TOOLS..=H - TOOLS).contains(&y) {
        Zone::Tools
    } else if x < W / 3 {
        Zone::Back
    } else {
        Zone::Next
    }
}

/// What a finger drawn over the page does, when it lifts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Next,
    Back,
    /// Down, from anywhere: shuts a sheet. `top`: it began near the top,
    /// which on a page goes Home.
    Down {
        top: bool,
    },
    /// Up. `bottom`: it began near the bottom, which calls the tools.
    Up {
        bottom: bool,
    },
}

/// `from` is where the finger went down, `by` how far it went.
pub fn move_of(from: (i32, i32), by: (i32, i32)) -> Option<Move> {
    let (dx, dy) = by;
    if dx.abs() > SIDE && f64::from(dx.abs()) > f64::from(dy.abs()) * 1.3 {
        return Some(if dx < 0 { Move::Next } else { Move::Back });
    }
    if dy > UPDOWN {
        return Some(Move::Down {
            top: from.1 < REACH,
        });
    }
    if dy < -UPDOWN {
        return Some(Move::Up {
            bottom: from.1 > H - REACH,
        });
    }
    None
}

/// A finger that went down at `from` and moved by `by` holds the page
/// edge.
pub fn on_edge(from: (i32, i32), by: (i32, i32)) -> bool {
    from.0 > W - EDGE && by.1.abs() > by.0.abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taps() {
        for (x, y, z) in [
            (700, 60, Zone::Tools),
            (700, 1800, Zone::Tools),
            (1300, 100, Zone::Mark),
            // Under the band, still the ribbon.
            (1300, 145, Zone::Mark),
            (1300, 155, Zone::Next),
            (1200, 60, Zone::Tools),
            (100, 900, Zone::Back),
            (467, 900, Zone::Back),
            (468, 900, Zone::Next),
            (1390, 900, Zone::Next),
        ] {
            assert_eq!(zone(x, y, true), z, "{x},{y}");
        }
        assert_eq!(zone(1300, 100, false), Zone::Tools);
    }

    #[test]
    fn moves() {
        let mid = (700, 900);
        assert_eq!(move_of(mid, (-120, 20)), Some(Move::Next));
        assert_eq!(move_of(mid, (120, -80)), Some(Move::Back));
        assert_eq!(move_of(mid, (100, 0)), None, "too short");
        assert_eq!(move_of(mid, (120, 110)), None, "too steep");
        assert_eq!(
            move_of((700, 300), (10, 200)),
            Some(Move::Down { top: true })
        );
        assert_eq!(move_of(mid, (10, 200)), Some(Move::Down { top: false }));
        assert_eq!(
            move_of((700, 1700), (0, -170)),
            Some(Move::Up { bottom: true })
        );
        assert_eq!(move_of(mid, (0, -170)), Some(Move::Up { bottom: false }));
        assert!(on_edge((1350, 900), (4, 30)) && !on_edge((1350, 900), (-30, 4)));
        assert!(!on_edge((1300, 900), (4, 30)));
    }
}
