//! Shaping, line breaking, pagination and rendering (DESIGN §7.2, §7.5).

pub mod canvas;
pub mod fonts;

pub use canvas::{quantize16, Canvas};
pub use fonts::{
    pt_to_px, Face, Family, Fonts, LineMetrics, OutlineStep, CONTRAST_EXPONENTS, CONTRAST_MAX,
};
pub mod layout;
pub mod linebreak;

pub use layout::{
    draw_footer, drop_initial, fit, measure_cached, opening_headings, opening_title,
    page_index_for, page_starts, page_starts_from, paginate_from, paginate_from_styled, render,
    render_clipped, repeats_title, smooth_image, title_size, wrap_lines, Fine, GrayImage,
    ImageSource, NoImages, Page, PageStyle, PageTextLine, Pos, Settings, TextSpan, FOOTER_PX,
    LABEL_PX, OPENING_NAME_EM,
};
#[cfg(test)]
mod pagination_tests;
