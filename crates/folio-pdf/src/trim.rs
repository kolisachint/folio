//! Trim-box finding and the e-ink tone curve.
//!
//! Adapted from the Kindle reader (`crates/folio-app/src/book.rs`:
//! `ink_box`, `tone_map`, `PDF_TRIM_*` / `PDF_GAMMA`), with one change:
//! the row/column counts are unioned with the extent of every
//! *supported* ink pixel (an ink pixel with at least two ink neighbours
//! in its 3x3 window), so a small but real mark — a full stop, a dot —
//! far from the body can never be cropped, while isolated specks
//! (scan dust: one or two pixels) still do not hold the margin open.
//! The box then gets a small pad, so a pixel at the very tip of a
//! stroke, which may itself look unsupported at low resolution, is
//! still inside the padded box.

/// Longer side of the low-res render that finds a page's content box.
pub(crate) const TRIM_SIDE: u32 = 400;
/// A pixel darker than this (after [`tone_map`]) is ink.
pub(crate) const TRIM_INK: u8 = 240;
/// A row or column needs this many ink pixels to count as content, so
/// isolated specks do not hold the margin open on their own.
pub(crate) const TRIM_MIN_INK: usize = 3;
/// White kept around the content box: this share of the longer side of
/// the low-res render, and at least [`TRIM_MIN_PAD`] pixels of it.
pub(crate) const TRIM_PAD: f32 = 0.015;
pub(crate) const TRIM_MIN_PAD: f32 = 4.0;
/// Tone curve for rendered PDF pages on 16-level e-ink: out = in^GAMMA.
/// Above 1 it darkens the anti-aliased midtones so thin strokes read as
/// solid black, while pure white stays white and black stays black.
pub(crate) const GAMMA: f32 = 1.6;

/// Applies [`GAMMA`] and quantises to the 16 grays the panel shows
/// (multiples of 17). No dithering: text edges stay clean, with no noise.
pub(crate) fn tone_map(pixels: &mut [u8]) {
    let mut lut = [0u8; 256];
    for (v, out) in lut.iter_mut().enumerate() {
        let toned = (v as f32 / 255.0).powf(GAMMA) * 15.0;
        *out = (toned.round() as u8) * 17;
    }
    for p in pixels {
        *p = lut[*p as usize];
    }
}

/// The padded box around the ink in a `w` x `h` gray raster, as
/// fractions `[x0, y0, x1, y1]` of the raster. `None` when the raster
/// has no content ink (blank, or only specks).
pub(crate) fn ink_box(px: &[u8], w: u32, h: u32) -> Option<[f32; 4]> {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || px.len() != w * h {
        return None;
    }
    let ink = |x: usize, y: usize| px[y * w + x] < TRIM_INK;
    let mut rows = vec![0usize; h];
    let mut cols = vec![0usize; w];
    for (y, row) in px.chunks_exact(w).enumerate() {
        for (x, &v) in row.iter().enumerate() {
            if v < TRIM_INK {
                rows[y] += 1;
                cols[x] += 1;
            }
        }
    }
    // Rows/columns holding a real amount of ink (the Kindle rule).
    let span = |counts: &[usize]| {
        let first = counts.iter().position(|&n| n >= TRIM_MIN_INK)?;
        let last = counts.iter().rposition(|&n| n >= TRIM_MIN_INK)?;
        Some((first, last + 1))
    };
    let (mut x0, mut x1) = span(&cols).unwrap_or((usize::MAX, 0));
    let (mut y0, mut y1) = span(&rows).unwrap_or((usize::MAX, 0));
    // Every supported ink pixel: ink with at least two ink neighbours
    // in its 3x3 window (counting itself, so the count is at least 3).
    // A lone speck or a two-pixel speck has none; a stroke, a glyph or
    // a 2x2 full stop does. Extending the strong span to cover all of
    // these is what keeps the box from ever cropping real ink.
    for (y, row) in px.chunks_exact(w).enumerate() {
        for (x, &v) in row.iter().enumerate() {
            if v >= TRIM_INK {
                continue;
            }
            let mut near = 0usize;
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    if nx >= 0
                        && ny >= 0
                        && (nx as usize) < w
                        && (ny as usize) < h
                        && ink(nx as usize, ny as usize)
                    {
                        near += 1;
                    }
                }
            }
            if near >= 3 {
                x0 = x0.min(x);
                x1 = x1.max(x + 1);
                y0 = y0.min(y);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x1 == 0 || y1 == 0 || x0 == usize::MAX || y0 == usize::MAX {
        return None;
    }
    let pad = (TRIM_PAD * w.max(h) as f32).max(TRIM_MIN_PAD);
    let (w, h) = (w as f32, h as f32);
    Some([
        (x0 as f32 - pad).max(0.0) / w,
        (y0 as f32 - pad).max(0.0) / h,
        (x1 as f32 + pad).min(w) / w,
        (y1 as f32 + pad).min(h) / h,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank(w: u32, h: u32) -> Vec<u8> {
        vec![255; (w * h) as usize]
    }

    #[test]
    fn tone_map_keeps_white_and_black_and_darkens_midtones() {
        let mut px: Vec<u8> = (0..=255).collect();
        tone_map(&mut px);
        assert_eq!(px[0], 0);
        assert_eq!(px[255], 255);
        assert_eq!(px[250], 255, "near-white paper stays white");
        assert!(px[128] < 128, "midtone darkened: {}", px[128]);
        assert!(px.iter().all(|&v| v % 17 == 0), "16 levels");
        assert!(px.windows(2).all(|w| w[0] <= w[1]), "monotonic");
    }

    #[test]
    fn lone_and_two_pixel_specks_are_blank_and_do_not_widen_the_box() {
        let (w, h) = (100u32, 200u32);
        let mut px = blank(w, h);
        px[(10 * w + 10) as usize] = 0;
        assert_eq!(ink_box(&px, w, h), None, "a lone speck is not content");
        // A two-pixel speck: neither pixel has two neighbours.
        px[(10 * w + 11) as usize] = 0;
        assert_eq!(ink_box(&px, w, h), None, "a two-pixel speck is not content");
        // A block of ink at x 40..60, y 80..120: padded by 1.5% of 200 = 3,
        // raised to the 4 px minimum. The specks do not widen it.
        for y in 80..120 {
            for x in 40..60 {
                px[(y * w + x) as usize] = 0;
            }
        }
        let b = ink_box(&px, w, h).unwrap();
        assert_eq!(b, [36.0 / 100.0, 76.0 / 200.0, 64.0 / 100.0, 124.0 / 200.0]);
    }

    #[test]
    fn a_small_supported_mark_far_from_the_body_is_never_cropped() {
        // The failure mode of a rows/columns-only rule: a 2x2 full stop
        // (or dot) far below the body sits in rows holding <3 ink pixels.
        let (w, h) = (100u32, 200u32);
        let mut px = blank(w, h);
        for y in 20..40 {
            for x in 40..60 {
                px[(y * w + x) as usize] = 0;
            }
        }
        for y in 180..182 {
            for x in 50..52 {
                px[(y * w + x) as usize] = 0;
            }
        }
        let b = ink_box(&px, w, h).unwrap();
        assert!(b[3] > 180.0 / 200.0, "the dot is inside the box: {b:?}");
        assert!(b[3] <= 1.0);
    }

    #[test]
    fn ink_box_rejects_degenerate_input() {
        assert_eq!(ink_box(&[], 0, 0), None);
        assert_eq!(ink_box(&[255; 8], 4, 4), None, "length mismatch");
        assert_eq!(ink_box(&blank(4, 4), 4, 4), None, "blank");
    }
}
