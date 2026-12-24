//! Real covers: the EPUB's picture or a PDF's first page, made ready for
//! one size once, never scaled again while drawing.
//!
//! Steps (SPEC "Covers"): fit or crop, stretch the levels, sharpen lightly,
//! then 16 grays with error diffusion.

use folio_layout::GrayImage;

/// Part of a side that may be cropped away to fill the box. A cover of
/// another shape (a slide, a square) is shown whole instead.
const CROP_MOST: f32 = 0.14;
/// Share of pixels cut at each end of the levels.
const CUT: f32 = 0.02;
/// Sharpening: blur radius and how much of the difference is added.
const SHARP_SIGMA: f32 = 1.2;
const SHARP: f32 = 0.7;

/// Makes `img` ready for a box of `w` x `h`. The result has that size, or a
/// smaller one of the picture's own shape. None for an empty or broken
/// picture.
pub fn prepare(img: &GrayImage, w: u32, h: u32) -> Option<GrayImage> {
    let (iw, ih) = (img.w as usize, img.h as usize);
    if iw == 0 || ih == 0 || w == 0 || h == 0 || img.pixels.len() < iw * ih {
        return None;
    }
    let shape = (iw as f32 / ih as f32) / (w as f32 / h as f32);
    let keep = shape.min(1.0 / shape);
    let (w, h, crop) = if keep >= 1.0 - CROP_MOST {
        // Cut the longer side, evenly at both ends.
        let (cw, ch) = if shape > 1.0 {
            (((iw as f32 * keep).round() as usize).clamp(1, iw), ih)
        } else {
            (iw, ((ih as f32 * keep).round() as usize).clamp(1, ih))
        };
        (w, h, ((iw - cw) / 2, (ih - ch) / 2, cw, ch))
    } else {
        let k = (w as f32 / iw as f32).min(h as f32 / ih as f32);
        let side = |v: usize, most: u32| ((v as f32 * k).round() as u32).clamp(1, most);
        (side(iw, w), side(ih, h), (0, 0, iw, ih))
    };
    let mut px = scale(img, crop, w as usize, h as usize);
    levels(&mut px);
    sharpen(&mut px, w as usize, h as usize);
    Some(GrayImage {
        w,
        h,
        pixels: dither(&px, w as usize),
    })
}

/// For each output place: the first source index and the weights from there.
fn weights(out: usize, src: usize) -> Vec<(usize, Vec<f32>)> {
    let step = src as f32 / out as f32;
    let reach = step.max(1.0);
    (0..out)
        .map(|i| {
            let mid = (i as f32 + 0.5) * step - 0.5;
            let a = ((mid - reach).ceil().max(0.0) as usize).min(src - 1);
            let b = ((mid + reach).floor().max(0.0) as usize).clamp(a, src - 1);
            let mut v: Vec<f32> = (a..=b)
                .map(|k| (1.0 - (k as f32 - mid).abs() / reach).max(0.0))
                .collect();
            let sum: f32 = v.iter().sum();
            if sum > 0.0 {
                v.iter_mut().for_each(|x| *x /= sum);
            } else {
                v[0] = 1.0;
            }
            (a, v)
        })
        .collect()
}

/// Smooth scaling of the crop (x, y, w, h) to `w` x `h`. Holds one output
/// row at a time, so a big picture costs no big buffer.
fn scale(img: &GrayImage, crop: (usize, usize, usize, usize), w: usize, h: usize) -> Vec<f32> {
    let (cx, cy, cw, ch) = crop;
    let cols = weights(w, cw);
    let mut out = vec![0.0f32; w * h];
    // Each source row goes, scaled across, into the output rows it touches.
    let rows = weights(h, ch);
    let mut line = vec![0.0f32; w];
    let mut first = 0;
    for sy in 0..ch {
        while first < h && rows[first].0 + rows[first].1.len() <= sy {
            first += 1;
        }
        let used = |r: &(usize, Vec<f32>)| r.0 <= sy;
        if !rows[first..].first().is_some_and(used) {
            continue;
        }
        let src = &img.pixels[(cy + sy) * img.w as usize + cx..][..cw];
        for (o, (a, v)) in line.iter_mut().zip(&cols) {
            *o = v.iter().zip(&src[*a..]).map(|(k, p)| k * *p as f32).sum();
        }
        for (oy, (a, v)) in rows.iter().enumerate().skip(first) {
            if *a > sy {
                break;
            }
            if let Some(&k) = v.get(sy - a) {
                for (o, l) in out[oy * w..][..w].iter_mut().zip(&line) {
                    *o += k * l;
                }
            }
        }
    }
    out
}

/// Spreads the grays over black to white. A nearly plain picture is spread
/// only a little, so a white page with few letters keeps its paper white
/// and noise is not blown up.
fn levels(px: &mut [f32]) {
    let mut hist = [0u32; 256];
    for v in px.iter() {
        hist[v.clamp(0.0, 255.0) as usize] += 1;
    }
    let cut = (px.len() as f32 * CUT) as u32;
    let end = |back: bool| {
        let mut sum = 0;
        for i in 0..256 {
            let i = if back { 255 - i } else { i };
            sum += hist[i];
            if sum > cut {
                return i as f32;
            }
        }
        0.0
    };
    let lo = end(false).min(96.0);
    let hi = end(true).max(160.0);
    let k = 255.0 / (hi - lo);
    for v in px {
        *v = ((*v - lo) * k).clamp(0.0, 255.0);
    }
}

fn sharpen(px: &mut [f32], w: usize, h: usize) {
    const R: usize = 3;
    if w < 2 * R + 1 || h < 2 * R + 1 {
        return;
    }
    let mut k = [0.0f32; 2 * R + 1];
    for (i, v) in k.iter_mut().enumerate() {
        let d = i as f32 - R as f32;
        *v = (-d * d / (2.0 * SHARP_SIGMA * SHARP_SIGMA)).exp();
    }
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= sum);

    let mut blur = vec![0.0f32; w * h];
    for (src, dst) in px.chunks_exact(w).zip(blur.chunks_exact_mut(w)) {
        for (x, o) in dst.iter_mut().enumerate() {
            *o = if x >= R && x + R < w {
                k.iter().zip(&src[x - R..]).map(|(k, v)| k * v).sum()
            } else {
                (0..=2 * R)
                    .map(|i| k[i] * src[(x + i).saturating_sub(R).min(w - 1)])
                    .sum()
            };
        }
    }
    let mut line = vec![0.0f32; w];
    for y in 0..h {
        line.fill(0.0);
        for (i, k) in k.iter().enumerate() {
            let row = (y + i).saturating_sub(R).min(h - 1);
            for (o, v) in line.iter_mut().zip(&blur[row * w..][..w]) {
                *o += k * v;
            }
        }
        for (p, b) in px[y * w..][..w].iter_mut().zip(&line) {
            *p = (*p + SHARP * (*p - b)).clamp(0.0, 255.0);
        }
    }
}

/// 16 grays, the error handed on (Floyd-Steinberg).
fn dither(px: &[f32], w: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(px.len());
    // Errors for this row and the next, with one spare place at each end.
    let (mut now, mut next) = (vec![0.0f32; w + 2], vec![0.0f32; w + 2]);
    for row in px.chunks_exact(w) {
        for (x, v) in row.iter().enumerate() {
            let want = v + now[x + 1];
            let level = (want / 17.0).round().clamp(0.0, 15.0) * 17.0;
            out.push(level as u8);
            let e = want - level;
            now[x + 2] += e * 7.0 / 16.0;
            next[x] += e * 3.0 / 16.0;
            next[x + 1] += e * 5.0 / 16.0;
            next[x + 2] += e / 16.0;
        }
        std::mem::swap(&mut now, &mut next);
        next.fill(0.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(w: u32, h: u32, lo: f32, hi: f32) -> GrayImage {
        GrayImage {
            w,
            h,
            pixels: (0..w * h)
                .map(|i| (lo + (hi - lo) * (i % w) as f32 / w as f32) as u8)
                .collect(),
        }
    }

    #[test]
    fn near_shapes_fill_the_box_and_others_keep_theirs() {
        let size = |w, h| {
            let p = prepare(&ramp(w, h, 0.0, 255.0), 212, 297).unwrap();
            assert_eq!(p.pixels.len(), (p.w * p.h) as usize);
            (p.w, p.h)
        };
        assert_eq!(size(600, 900), (212, 297), "a usual book cover");
        assert_eq!(size(595, 842), (212, 297), "A4");
        assert_eq!(size(612, 792), (212, 297), "Letter");
        assert_eq!(size(1600, 900), (212, 119), "a slide");
        assert_eq!(size(500, 500), (212, 212), "a square");
        assert_eq!(size(30, 40), (212, 297), "small ones grow");
        assert_eq!(size(1, 900).0, 1);
    }

    #[test]
    fn levels_stretch_to_black_and_white_in_16_grays() {
        let p = prepare(&ramp(400, 560, 60.0, 190.0), 200, 280).unwrap();
        assert!(p.pixels.iter().all(|v| v % 17 == 0));
        let row = &p.pixels[140 * 200..][..200];
        assert_eq!(row[0], 0);
        assert_eq!(row[199], 255);
        // The mean of a dithered patch stays the gray it stands for.
        let mid: u32 = (100..180)
            .map(|y| {
                p.pixels[y * 200 + 95..][..10]
                    .iter()
                    .map(|v| *v as u32)
                    .sum::<u32>()
            })
            .sum();
        let mid = mid as f32 / 800.0;
        assert!((mid - 127.0).abs() < 8.0, "{mid}");
    }

    #[test]
    fn a_plain_page_stays_plain() {
        let flat = GrayImage {
            w: 300,
            h: 420,
            pixels: vec![250; 300 * 420],
        };
        let p = prepare(&flat, 212, 297).unwrap();
        assert!(p.pixels.iter().all(|v| *v == 255));
    }

    #[test]
    fn broken_pictures_give_none() {
        let bad = |w, h, n| GrayImage {
            w,
            h,
            pixels: vec![0; n],
        };
        assert!(prepare(&bad(0, 10, 0), 10, 10).is_none());
        assert!(prepare(&bad(10, 10, 5), 10, 10).is_none());
        assert!(prepare(&bad(10, 10, 100), 0, 10).is_none());
        assert!(prepare(&bad(1, 1, 1), 1, 1).is_some());
        assert!(prepare(&bad(3, 2, 6), 212, 297).is_some());
    }
}
