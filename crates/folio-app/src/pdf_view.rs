//! Raster view of one PDF page at 100% to 300% zoom (spec: PDF zoom).
//!
//! The page is scaled and cropped here, not in the layout, so zoom and pan
//! work on any rendered page. Pan is clamped to the page edges. At 100% the
//! page is fitted to the view and centred.
//!
//! The view size is a parameter everywhere, so any view (portrait or
//! landscape) works. The book renders each page for its view and zoom
//! (`Book::pdf_view_image`), so the scale here is normally 1 and `draw`
//! copies pixels; resampling is only for rasters past the memory cap.

use folio_layout::{Canvas, GrayImage};

/// Zoom steps in percent (spec).
pub const ZOOMS: [u32; 5] = [100, 125, 150, 200, 300];

/// Geometry of a page at one zoom: scale from source pixels to view pixels,
/// and the scaled size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub scale: f32,
    pub w: f32,
    pub h: f32,
}

/// Fit `(src_w, src_h)` into `(view_w, view_h)` at `zoom_pct`.
pub fn fit(src_w: u32, src_h: u32, view_w: u32, view_h: u32, zoom_pct: u32) -> Fit {
    let (sw, sh) = (src_w.max(1) as f32, src_h.max(1) as f32);
    let base = (view_w as f32 / sw).min(view_h as f32 / sh);
    let scale = base * zoom_pct as f32 / 100.0;
    Fit {
        scale,
        w: sw * scale,
        h: sh * scale,
    }
}

/// Top-left of the scaled page inside the view. `pan` is the offset of the
/// page's top-left corner, or `None` for centred. The result is clamped:
/// an axis where the page fits is always centred, otherwise the page edge
/// cannot pull inside the view.
pub fn offset(f: Fit, view_w: u32, view_h: u32, pan: Option<(i32, i32)>) -> (i32, i32) {
    let (vw, vh) = (view_w as f32, view_h as f32);
    let axis = |size: f32, view: f32, want: Option<i32>| -> i32 {
        if size <= view {
            ((view - size) / 2.0).round() as i32
        } else {
            let lo = (view - size).floor() as i32;
            want.map_or(((view - size) / 2.0).round() as i32, |p| p.clamp(lo, 0))
        }
    };
    (
        axis(f.w, vw, pan.map(|p| p.0)),
        axis(f.h, vh, pan.map(|p| p.1)),
    )
}

/// Pan after a zoom step, keeping the same part of the page in view:
/// the offset scales by `new_pct / old_pct` and is then clamped to the
/// edges at the new zoom (see [`offset`]). From Fit (`pan` is `None`, the
/// page centred) the first zoom starts at the top-left, `(0, 0)`.
pub fn zoomed_pan(
    new_fit: Fit,
    view_w: u32,
    view_h: u32,
    pan: Option<(i32, i32)>,
    old_pct: u32,
    new_pct: u32,
) -> (i32, i32) {
    let Some((x, y)) = pan else {
        return (0, 0);
    };
    let ratio = new_pct.max(1) as f32 / old_pct.max(1) as f32;
    let scaled = (
        (x as f32 * ratio).round() as i32,
        (y as f32 * ratio).round() as i32,
    );
    offset(new_fit, view_w, view_h, Some(scaled))
}

/// Move `pan` by `dx` and `dy` cells of one third of the visible area.
/// `dx` and `dy` are -1, 0 or 1. Positive `dx` moves the page left, so the
/// right side comes into view.
pub fn panned(
    f: Fit,
    view_w: u32,
    view_h: u32,
    pan: Option<(i32, i32)>,
    dx: i32,
    dy: i32,
) -> (i32, i32) {
    let (x, y) = offset(f, view_w, view_h, pan);
    offset(
        f,
        view_w,
        view_h,
        Some((x - dx * (view_w as i32 / 3), y - dy * (view_h as i32 / 3))),
    )
}

/// Draw the page into `canvas` at `(0, top)`, in a `view_w` x `view_h` box.
/// Pixels outside the page are white.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    img: &GrayImage,
    f: Fit,
    (ox, oy): (i32, i32),
    view_w: u32,
    view_h: u32,
    top: u32,
    canvas: &mut Canvas,
) {
    if (f.scale - 1.0).abs() < ONE_TO_ONE {
        copy(img, (ox, oy), view_w, view_h, top, canvas);
        return;
    }
    for vy in 0..view_h as i32 {
        let cy = top as i32 + vy;
        if cy < 0 || cy >= canvas.height as i32 {
            continue;
        }
        for vx in 0..view_w as i32 {
            let cx = vx;
            if cx >= canvas.width as i32 {
                continue;
            }
            // Sample at the view pixel's centre.
            let sx = ((vx - ox) as f32 + 0.5) / f.scale;
            let sy = ((vy - oy) as f32 + 0.5) / f.scale;
            let v = if sx < 0.0 || sy < 0.0 || sx >= img.w as f32 || sy >= img.h as f32 {
                255
            } else if f.scale < 1.0 {
                footprint(img, sx, sy, f.scale)
            } else {
                bilinear(img, sx, sy)
            };
            canvas.pixels[(cy as u32 * canvas.width + cx as u32) as usize] = v;
        }
    }
}

/// Scales this close to 1 draw the raster pixel for pixel: a page rendered
/// for the view is within a pixel or two of it, and resampling would blur.
const ONE_TO_ONE: f32 = 0.01;

/// Draw a raster rendered for the view, one pixel per view pixel.
fn copy(img: &GrayImage, (ox, oy): (i32, i32), view_w: u32, view_h: u32, top: u32, c: &mut Canvas) {
    let w = view_w.min(c.width) as i32;
    for vy in 0..view_h as i32 {
        let cy = top as i32 + vy;
        if cy < 0 || cy >= c.height as i32 {
            continue;
        }
        let row = &mut c.pixels[(cy as u32 * c.width) as usize..][..w as usize];
        row.fill(255);
        let sy = vy - oy;
        if sy < 0 || sy >= img.h as i32 {
            continue;
        }
        // View columns x0..x1 show source columns x0-ox..x1-ox.
        let x0 = ox.max(0);
        let x1 = (ox + img.w as i32).min(w);
        if x0 >= x1 {
            continue;
        }
        let src = (sy as u32 * img.w) as usize;
        let s0 = src + (x0 - ox) as usize;
        row[x0 as usize..x1 as usize].copy_from_slice(&img.pixels[s0..s0 + (x1 - x0) as usize]);
    }
}

fn at(img: &GrayImage, x: i32, y: i32) -> u32 {
    let x = x.clamp(0, img.w as i32 - 1) as u32;
    let y = y.clamp(0, img.h as i32 - 1) as u32;
    img.pixels[(y * img.w + x) as usize] as u32
}

/// Average over the source pixels one view pixel covers. This keeps text
/// readable when the page is shrunk.
fn footprint(img: &GrayImage, sx: f32, sy: f32, scale: f32) -> u8 {
    let r = 0.5 / scale;
    let (x0, x1) = ((sx - r).floor() as i32, (sx + r).ceil() as i32);
    let (y0, y1) = ((sy - r).floor() as i32, (sy + r).ceil() as i32);
    let mut sum = 0u32;
    let mut n = 0u32;
    for y in y0..y1.max(y0 + 1) {
        for x in x0..x1.max(x0 + 1) {
            sum += at(img, x, y);
            n += 1;
        }
    }
    (sum / n.max(1)) as u8
}

/// Bilinear sample, for enlarged pages.
fn bilinear(img: &GrayImage, sx: f32, sy: f32) -> u8 {
    let (fx, fy) = (sx - 0.5, sy - 0.5);
    let (x0, y0) = (fx.floor() as i32, fy.floor() as i32);
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let p00 = at(img, x0, y0) as f32;
    let p10 = at(img, x0 + 1, y0) as f32;
    let p01 = at(img, x0, y0 + 1) as f32;
    let p11 = at(img, x0 + 1, y0 + 1) as f32;
    let top = p00 + (p10 - p00) * tx;
    let bottom = p01 + (p11 - p01) * tx;
    (top + (bottom - top) * ty).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(w: u32, h: u32) -> GrayImage {
        GrayImage {
            w,
            h,
            pixels: vec![0; (w * h) as usize],
        }
    }

    #[test]
    fn fit_at_100_fills_one_axis() {
        let f = fit(1200, 1600, 600, 688, 100);
        assert!((f.h - 688.0).abs() < 0.01);
        assert!(f.w <= 600.0);
    }

    #[test]
    fn zoom_scales_the_fit() {
        let a = fit(1200, 1600, 600, 688, 100);
        let b = fit(1200, 1600, 600, 688, 300);
        assert!((b.scale - 3.0 * a.scale).abs() < 1e-4);
    }

    #[test]
    fn centred_when_the_page_fits() {
        let f = fit(1200, 1600, 600, 688, 100);
        let (x, y) = offset(f, 600, 688, None);
        assert_eq!(y, 0);
        assert_eq!(x, ((600.0 - f.w) / 2.0).round() as i32);
    }

    #[test]
    fn pan_is_clamped_to_the_page_edges() {
        let f = fit(1200, 1600, 600, 688, 300);
        // Way past the left and top edges: clamps to 0.
        assert_eq!(offset(f, 600, 688, Some((50, 50))), (0, 0));
        // Way past the right and bottom edges: the page's far edge stays in view.
        let (x, y) = offset(f, 600, 688, Some((-100_000, -100_000)));
        assert_eq!(x, (600.0 - f.w).floor() as i32);
        assert_eq!(y, (688.0 - f.h).floor() as i32);
    }

    #[test]
    fn pan_moves_a_third_of_the_view_and_clamps() {
        let f = fit(1200, 1600, 600, 688, 300);
        let (x0, _) = offset(f, 600, 688, None);
        let (x1, _) = panned(f, 600, 688, None, 1, 0);
        assert!(x1 < x0, "right moves the page left");
        let (x2, _) = panned(f, 600, 688, Some((x1, 0)), 1, 0);
        let (x3, _) = panned(f, 600, 688, Some((x2, 0)), 1, 0);
        let (x4, _) = panned(f, 600, 688, Some((x3, 0)), 1, 0);
        assert!(
            x4 >= (600.0 - f.w).floor() as i32,
            "never past the far edge"
        );
    }

    #[test]
    fn zoom_from_fit_starts_at_the_top_left() {
        let f125 = fit(1200, 1600, 600, 688, 125);
        assert_eq!(zoomed_pan(f125, 600, 688, None, 100, 125), (0, 0));
    }

    #[test]
    fn zoom_keeps_the_pan_proportional() {
        // 200% -> 300% scales the offset by 1.5, still inside the page.
        let f300 = fit(1200, 1600, 600, 688, 300);
        assert_eq!(
            zoomed_pan(f300, 600, 688, Some((-200, -200)), 200, 300),
            (-300, -300)
        );
        // 300% -> 200% scales by 2/3.
        let f200 = fit(1200, 1600, 600, 688, 200);
        assert_eq!(
            zoomed_pan(f200, 600, 688, Some((-300, -300)), 300, 200),
            (-200, -200)
        );
    }

    #[test]
    fn zoom_out_clamps_the_pan_to_the_page_edges() {
        // Panned to the far corner at 300%, scaled back to 200% it would
        // overshoot, so it lands on the new far edge instead.
        let f300 = fit(1200, 1600, 600, 688, 300);
        let far = offset(f300, 600, 688, Some((-100_000, -100_000)));
        let f200 = fit(1200, 1600, 600, 688, 200);
        assert_eq!(
            zoomed_pan(f200, 600, 688, Some(far), 300, 200),
            offset(f200, 600, 688, Some(far))
        );
        let got = zoomed_pan(f200, 600, 688, Some(far), 300, 200);
        assert_eq!(got.0, (600.0 - f200.w).floor() as i32);
        assert_eq!(got.1, (688.0 - f200.h).floor() as i32);
    }

    #[test]
    fn pixels_outside_the_page_are_white() {
        let img = grid(10, 10);
        let f = fit(10, 10, 100, 100, 100);
        let mut c = Canvas::new(100, 100);
        c.fill(0);
        draw(&img, f, (0, 0), 100, 100, 0, &mut c);
        // The page is 100x100 at scale 10, so it covers the whole view and is black.
        assert_eq!(c.pixels[5 * 100 + 5], 0);
        let f2 = fit(10, 10, 100, 100, 100);
        let mut c2 = Canvas::new(100, 100);
        c2.fill(0);
        draw(&img, f2, (50, 0), 100, 100, 0, &mut c2);
        assert_eq!(c2.pixels[5 * 100 + 10], 255, "left of the page");
    }

    #[test]
    fn shrunk_page_averages_source_pixels() {
        // A checkerboard of 0 and 200 averages to about 100 when shrunk.
        let mut img = grid(40, 40);
        for y in 0..40 {
            for x in 0..40 {
                img.pixels[(y * 40 + x) as usize] = if (x + y) % 2 == 0 { 0 } else { 200 };
            }
        }
        let f = fit(40, 40, 20, 20, 100);
        let mut c = Canvas::new(20, 20);
        draw(&img, f, (0, 0), 20, 20, 0, &mut c);
        let v = c.pixels[10 * 20 + 10] as i32;
        assert!((v - 100).abs() <= 20, "got {v}");
    }
}
