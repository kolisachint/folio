//! Shaping, line breaking, pagination and rendering (DESIGN §7.2, §7.5).

pub mod canvas;
pub mod fonts;

pub use canvas::{quantize16, Canvas};
pub use fonts::{pt_to_px, Face, Fonts, LineMetrics};
pub mod layout;
pub mod linebreak;

pub use layout::{
    draw_footer, page_index_for, page_starts, paginate_from, render, GrayImage, ImageSource,
    NoImages, Page, Pos, Settings, FOOTER_PX,
};
