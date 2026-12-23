//! Shaping, line breaking, pagination and rendering (DESIGN §7.2, §7.5).

pub mod canvas;
pub mod fonts;

pub use canvas::{quantize16, Canvas};
pub use fonts::{pt_to_px, Face, Family, Fonts, LineMetrics};
pub mod layout;
pub mod linebreak;

pub use layout::{
    draw_footer, drop_initial, fit, page_index_for, page_starts, page_starts_from, paginate_from,
    paginate_from_styled, render, render_clipped, wrap_lines, GrayImage, ImageSource, NoImages,
    Page, PageStyle, PageTextLine, Pos, Settings, TextSpan, FOOTER_PX,
};
#[cfg(test)]
mod pagination_tests;
