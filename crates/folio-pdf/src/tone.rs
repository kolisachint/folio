//! How print looks on the panel: the tone curve and bolder print.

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

/// How far bolder print goes past its edge on every side, in page units.
const BOLDER: f32 = 0.45;

/// Grows every dark shape by a part of a pixel. `scale` is pixels per page
/// unit: the change is the same share of a letter at every zoom.
pub(crate) fn bolder(pixels: &mut [u8], w: usize, scale: f32) {
    if w == 0 || !(scale.is_finite() && scale > 0.0) {
        return;
    }
    let part = ((BOLDER * scale).min(1.0) * 256.0) as u32;
    let from = pixels.to_vec();
    let rows = from.len() / w;
    for (y, line) in pixels.chunks_exact_mut(w).enumerate() {
        let row = &from[y * w..][..w];
        let above = &from[y.saturating_sub(1) * w..][..w];
        let below = &from[(y + 1).min(rows - 1) * w..][..w];
        for x in 0..w {
            let near = above[x]
                .min(below[x])
                .min(row[x.saturating_sub(1)])
                .min(row[(x + 1).min(w - 1)]);
            let v = 255 - ((u32::from(255 - near) * part) >> 8) as u8;
            line[x] = row[x].min(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn bolder_print_grows_by_a_part_of_a_pixel_and_never_gets_lighter() {
        let (w, h) = (9, 9);
        let mut px = vec![255u8; w * h];
        px[4 * w + 4] = 0;
        let before = px.clone();
        bolder(&mut px, w, 1.111_2);
        assert_eq!(px[4 * w + 4], 0);
        assert!((120..=135).contains(&px[4 * w + 3]), "{}", px[4 * w + 3]);
        assert_eq!(px[4 * w + 3], px[3 * w + 4]);
        assert_eq!(px[3 * w + 3], 255, "corners stay");
        assert!(px.iter().zip(&before).all(|(a, b)| a <= b));
        bolder(&mut [], 0, 1.0);
    }
}
