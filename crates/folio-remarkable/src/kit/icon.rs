//! The icons, from the prototype's own SVG paths: a 24 unit grid, round
//! strokes 2 units wide (2.4 and 2.6 for the plain signs).

use folio_layout::Canvas;

use super::path::{fill, stroke, At, Path, Stroke};

/// Size of an icon in a button.
pub const SIZE: f32 = 44.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Home,
    Books,
    /// A die.
    Games,
    Plus,
    List,
    Pen,
    /// Letters: "Aa".
    Text,
    /// Open one book.
    Page,
    Moon,
    Close,
    Left,
    Right,
    Undo,
    Exit,
    Grid,
    Minus,
    Bin,
    Move,
    Again,
    Mark,
    /// A bookmark that is kept: filled.
    MarkOn,
    Highlight,
    Eraser,
    Check,
    Export,
    AddPage,
    Split,
    Up,
    Down,
}

impl Icon {
    pub const ALL: [Icon; 29] = [
        Icon::Home,
        Icon::Books,
        Icon::Games,
        Icon::Plus,
        Icon::List,
        Icon::Pen,
        Icon::Text,
        Icon::Page,
        Icon::Moon,
        Icon::Close,
        Icon::Left,
        Icon::Right,
        Icon::Undo,
        Icon::Exit,
        Icon::Grid,
        Icon::Minus,
        Icon::Bin,
        Icon::Move,
        Icon::Again,
        Icon::Mark,
        Icon::MarkOn,
        Icon::Highlight,
        Icon::Eraser,
        Icon::Check,
        Icon::Export,
        Icon::AddPage,
        Icon::Split,
        Icon::Up,
        Icon::Down,
    ];

    /// Path data, stroke width, and whether the shape is filled too.
    fn shape(self) -> (&'static str, f32, bool) {
        match self {
            Icon::Home => ("M4 20h16M6 20v-3h13v-4H5V9h14V5H7v4", 2.0, false),
            Icon::Books => (
                "M3 20h18M5 20V6h4v14M9 20V9h4v11M15.5 20L13.6 6.5l3.5-.5L19.5 20",
                2.0,
                false,
            ),
            Icon::Games => (
                "M4 4h16v16H4zM8.5 8.5h.01M15.5 8.5h.01M12 12h.01M8.5 15.5h.01M15.5 15.5h.01",
                2.4,
                false,
            ),
            Icon::Plus => ("M12 5v14M5 12h14", 2.4, false),
            Icon::List => (
                "M8 6h12M8 12h12M8 18h8M4 6h.01M4 12h.01M4 18h.01",
                2.0,
                false,
            ),
            Icon::Pen => (
                "M4 20l1.2-4.8L16 4.4l3.6 3.6L8.8 18.8zM13.5 7l3.5 3.5",
                2.0,
                false,
            ),
            Icon::Text => (
                "M3 18L8 6l5 12M4.7 14h6.6M15 18a3 3 0 1 0 0-.1M21 11.5V18",
                2.0,
                false,
            ),
            Icon::Page => ("M6 3h12v18H6zM9 8h6M9 12h6M9 16h3", 2.0, false),
            Icon::Moon => ("M19.5 14.5A8 8 0 0 1 9.5 4.5a8 8 0 1 0 10 10z", 2.0, false),
            Icon::Close => ("M6 6l12 12M18 6L6 18", 2.4, false),
            Icon::Left => ("M14.5 5l-7 7 7 7", 2.4, false),
            Icon::Right => ("M9.5 5l7 7-7 7", 2.4, false),
            Icon::Undo => ("M8 4L4 8l4 4M4 8h10a5.5 5.5 0 0 1 0 11H9", 2.0, false),
            Icon::Exit => ("M10 4H4v16h6M9 12h11M16 8l4 4-4 4", 2.0, false),
            Icon::Grid => (
                "M4 4h6v7H4zM14 4h6v7h-6zM4 14h6v6H4zM14 14h6v6h-6z",
                2.0,
                false,
            ),
            Icon::Minus => ("M5 12h14", 2.4, false),
            Icon::Bin => ("M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13", 2.0, false),
            Icon::Move => (
                "M3 6h6l2 2h10v11H3zM9 13.5h6M12.5 11l2.5 2.5-2.5 2.5",
                2.0,
                false,
            ),
            Icon::Again => ("M20 5v5h-5M19.5 10A8 8 0 1 0 20 14", 2.0, false),
            Icon::Mark => ("M6.5 3h11v18L12 16.5 6.5 21z", 2.0, false),
            Icon::MarkOn => ("M6.5 3h11v18L12 16.5 6.5 21z", 2.0, true),
            Icon::Highlight => (
                "M9 14.5L16.5 4l4 3-7.5 10.5H9zM9 17.5L7 20H4M3 23h18",
                2.0,
                false,
            ),
            Icon::Eraser => (
                "M8.5 20L3.5 15 14 4.5l6.5 6.5L11.5 20zM8.5 10l6.5 6.5M8.5 20H21",
                2.0,
                false,
            ),
            Icon::Check => ("M4.5 12.5l5 5L20 6.5", 2.6, false),
            Icon::Export => ("M12 15V3.5M7.5 8L12 3.5 16.5 8M5 12v8.5h14V12", 2.0, false),
            Icon::AddPage => (
                "M5 3h14v9M5 3v18h7M8.5 8h7M8.5 12h5M18 15v7M14.5 18.5h7",
                2.0,
                false,
            ),
            Icon::Split => ("M4 3h16v18H4zM4 11h16M8 7h8", 2.0, false),
            Icon::Up => ("M5 15l7-7 7 7", 2.4, false),
            Icon::Down => ("M5 9l7 7 7-7", 2.4, false),
        }
    }
}

/// Draws an icon `size` px square with its corner at `(x, y)`.
pub fn icon(c: &mut Canvas, kind: Icon, x: f32, y: f32, size: f32, ink: u8) {
    let (d, width, filled) = kind.shape();
    let k = size / 24.0;
    let path = Path::parse(d, At::new(k, x, y));
    if filled {
        fill(c, &path, ink);
    }
    stroke(c, &path, Stroke::round(width * k), ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_draws_inside_its_box_and_no_two_are_the_same() {
        let mut seen: Vec<Vec<u8>> = Vec::new();
        for kind in Icon::ALL {
            let mut c = Canvas::new(84, 84);
            icon(&mut c, kind, 20.0, 20.0, SIZE, 0);
            let dark = c.pixels.iter().filter(|&&p| p < 128).count();
            assert!(dark > 80, "{kind:?}: {dark}");
            for (i, &p) in c.pixels.iter().enumerate() {
                let (x, y) = (i % 84, i / 84);
                let inside = (17..68).contains(&x) && (17..68).contains(&y);
                assert!(inside || p == 255, "{kind:?} at {x},{y}");
            }
            assert!(!seen.contains(&c.pixels), "{kind:?} twice");
            seen.push(c.pixels);
        }
    }
}
