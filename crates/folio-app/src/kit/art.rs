//! The covers of the library and the sleep picture, as the prototype draws them.
//!
//! A cover is drawn in the prototype's 120 x 160 box (`cover()` in
//! `folio-v6.html`), scaled to fit the rect with its 3:4 shape kept. The four
//! drawn covers are `ART.s0`..`s3` on `TONE.s0`..`s3`. Every grey is one of the
//! prototype's values, so the device's 16 greys match its look.

use std::sync::Arc;

use folio_hal::Rect;
use folio_layout::{Canvas, Face, Fonts, GrayImage};

use super::icons::STAR_PATH;
use super::vector::{ellipse_path, fill_path, rect_path, stroke_path, within, Xf};
use super::widgets::MAX_TEXT_PX;
use crate::scene::Cover;

/// The prototype's cover box, in its own units.
const BOX_W: f32 = 120.0;
const BOX_H: f32 = 160.0;

/// The prototype's grey values (`TONE`, `ART`, the sleep scene), as 0..=255.
const GREY_CCC: u8 = 0xcc;
const GREY_DDD: u8 = 0xdd;
const GREY_EEE: u8 = 0xee;
const GREY_BBB: u8 = 0xbb;
const GREY_888: u8 = 0x88;
const GREY_777: u8 = 0x77;
const GREY_444: u8 = 0x44;
const GREY_333: u8 = 0x33;
const GREY_222: u8 = 0x22;

/// The background tone of each drawn cover, `TONE.s0`..`s3`.
const TONE: [u8; 4] = [GREY_CCC, GREY_EEE, GREY_DDD, GREY_BBB];

/// Draws the cover `cover` into `rect`, scaled uniformly to fit and centred
/// (a 3:4 rect is filled exactly). `finished` adds the finished badge to a
/// book's cover; folders have none.
pub fn draw_cover(fonts: &mut Fonts, c: &mut Canvas, cover: &Cover, rect: Rect, finished: bool) {
    let Some(base) = fit_box(rect, BOX_W, BOX_H) else {
        return;
    };
    match cover {
        Cover::Folder { count, minis } => {
            draw_folder(fonts, c, rect, base, *count, minis);
        }
        Cover::Image(img) => {
            fill_path(c, &rect_path(0.0, 0.0, BOX_W, BOX_H, 0.0), base, 255);
            image_into(c, img, base.x, base.y, BOX_W * base.s, BOX_H * base.s);
            stroke_path(c, "M1.5 1.5H118.5V158.5H1.5Z", 3.0, base, 0);
            if finished {
                badge(c, base, false);
            }
        }
        Cover::Art(n) => {
            let n = art_index(*n);
            fill_path(
                c,
                &rect_path(0.0, 0.0, BOX_W, BOX_H, 0.0),
                base,
                TONE[n as usize],
            );
            draw_art(c, n, base.shift(0.0, 30.0));
            stroke_path(c, "M1.5 1.5H118.5V158.5H1.5Z", 3.0, base, 0);
            if finished {
                badge(c, base, true);
            }
        }
    }
}

/// Draws the sleep picture (`vSleep()`) over the whole `w` by `h` canvas: a
/// night sky with stars, a moon with a sleeping face, and the sea with a boat
/// (portrait) or the moon and sea only (landscape). The picture is scaled to
/// cover the canvas, as the prototype's SVG does with `slice`.
///
/// The caption ("Tap to wake") is not drawn here, because this function has no
/// fonts. The screen draws it at 765 px (portrait) or 425 px (landscape) in
/// 24 px or 18 px bold white, centred.
pub fn draw_sleep_scene(c: &mut Canvas, w: u32, h: u32) {
    if w == 0 || h == 0 {
        return;
    }
    c.fill_rect(0, 0, w, h, GREY_222);
    let landscape = w > h;
    let view_h = if landscape { 450.0 } else { 800.0 };
    let s = (w as f32 / 600.0).max(h as f32 / view_h);
    let base = Xf::new(
        (w as f32 - 600.0 * s) / 2.0,
        (h as f32 - view_h * s) / 2.0,
        s,
    );
    if landscape {
        let g = base.shift(0.0, -30.0);
        stars(c, g, 26);
        moon(c, g, 300.0, 170.0, 95.0);
        sea(c, g, 380.0, 110.0, GREY_444);
    } else {
        let g = base.shift(0.0, 90.0);
        stars(c, g, 26);
        moon(c, g, 300.0, 240.0, 130.0);
        sea(c, g, 540.0, 190.0, GREY_444);
        boat(c, g, 300.0, 560.0, 1.1);
        sea(c, g, 585.0, 190.0, GREY_333);
    }
}

/// The transform that fits a `bw` by `bh` box into `rect`: uniform scale,
/// centred. `None` for an empty rect.
fn fit_box(rect: Rect, bw: f32, bh: f32) -> Option<Xf> {
    if rect.w == 0 || rect.h == 0 {
        return None;
    }
    let (rw, rh) = (rect.w as f32, rect.h as f32);
    let s = (rw / bw).min(rh / bh);
    Some(Xf::new(
        rect.x as f32 + (rw - bw * s) / 2.0,
        rect.y as f32 + (rh - bh * s) / 2.0,
        s,
    ))
}

/// The drawn covers are 0..=3. Anything else draws the first one.
fn art_index(n: u8) -> u8 {
    if n <= 3 {
        n
    } else {
        0
    }
}

/// A folder: the body, up to two covers peeking out of it, the front pocket
/// and the number of books inside. The count is clipped to the cover's rect.
fn draw_folder(
    fonts: &mut Fonts,
    c: &mut Canvas,
    rect: Rect,
    base: Xf,
    count: usize,
    minis: &[Cover],
) {
    let body = "M4 50q0-6 6-6h34l10 12h56q6 0 6 6v80q0 6-6 6H10q-6 0-6-6z";
    fill_path(c, body, base, GREY_CCC);
    stroke_path(c, body, 3.0, base, 0);
    for (i, mini) in minis.iter().take(2).enumerate() {
        let t = base.compose(Xf::new(22.0 + i as f32 * 34.0, 22.0 + i as f32 * 6.0, 0.42));
        draw_mini(c, mini, t);
    }
    let pocket = "M4 78h112v64q0 6-6 6H10q-6 0-6-6z";
    fill_path(c, pocket, base, 255);
    stroke_path(c, pocket, 3.0, base, 0);

    let text = count.to_string();
    let px = (34.0 * base.s).min(MAX_TEXT_PX);
    let width = fonts.measure_text(Face::SansBold, px, &text);
    let x = base.x + 60.0 * base.s - width / 2.0;
    let baseline = base.y + 126.0 * base.s;
    within(c, rect, 0, |m, ox, oy| {
        fonts.draw_text_ink(
            m,
            Face::SansBold,
            px,
            x + ox as f32,
            baseline + oy as f32,
            &text,
            0,
        );
    });
}

/// A cover peeking out of a folder, in the 120 x 100 box `t` maps.
fn draw_mini(c: &mut Canvas, cover: &Cover, t: Xf) {
    let frame = rect_path(0.0, 0.0, 120.0, 100.0, 0.0);
    fill_path(c, &frame, t, 255);
    match cover {
        Cover::Image(img) => {
            image_into(c, img, t.x, t.y, 120.0 * t.s, 100.0 * t.s);
            stroke_path(c, &frame, 6.0, t, 0);
        }
        // A folder inside a folder is not shown: its first art stands in.
        Cover::Art(n) => {
            stroke_path(c, &frame, 6.0, t, 0);
            draw_art(c, art_index(*n), t);
        }
        Cover::Folder { .. } => {
            stroke_path(c, &frame, 6.0, t, 0);
            draw_art(c, 0, t);
        }
    }
}

/// One drawn cover (`ART.sN`) in its 120 x 100 box `t` maps. The box is
/// filled with the tone first; the picture is drawn on top.
fn draw_art(c: &mut Canvas, n: u8, t: Xf) {
    fill_path(
        c,
        &rect_path(0.0, 0.0, 120.0, 100.0, 0.0),
        t,
        TONE[n as usize],
    );
    match n {
        1 => {
            fill_path(
                c,
                "M0 100Q40 40 70 100M50 100Q90 30 120 90v10z",
                t,
                GREY_888,
            );
            let sun = ellipse_path(30.0, 26.0, 13.0, 13.0);
            fill_path(c, &sun, t, 255);
            stroke_path(c, &sun, 3.0, t, 0);
        }
        2 => {
            // The stem is a butt-capped rectangle, as the prototype's line is.
            fill_path(c, "M56 58h8v34h-8z", t, 0);
            fill_path(c, &ellipse_path(60.0, 40.0, 28.0, 28.0), t, GREY_777);
        }
        3 => {
            fish(c, t.compose(Xf::new(54.0, 50.0, 0.7)), 255);
        }
        _ => {
            let star = "M60 14l12 27 30 3-22 20 6 30-26-15-26 15 6-30-22-20 30-3z";
            fill_path(c, star, t, 255);
            stroke_path(c, star, 3.0, t, 0);
        }
    }
}

/// The finished badge in the cover's top right corner: a black disc with a
/// white check on an image cover, and a white star on a drawn cover.
fn badge(c: &mut Canvas, base: Xf, drawn: bool) {
    let disc = ellipse_path(101.0, 19.0, 15.0, 15.0);
    fill_path(c, &disc, base, 0);
    if drawn {
        stroke_path(c, &disc, 2.0, base, 255);
        fill_path(c, STAR_PATH, base.compose(Xf::new(90.0, 8.0, 0.92)), 255);
    } else {
        stroke_path(c, "M94 19l5 5 9-10", 3.0, base, 255);
    }
}

/// The fish of the drawn cover (`fish(0, 0, 1, '#fff')`): a white tail and
/// body with black outlines, and a fin line. `t` places its origin.
fn fish(c: &mut Canvas, t: Xf, body: u8) {
    let tail = "M40 0l34-24v48z";
    fill_path(c, tail, t, body);
    stroke_path(c, tail, 3.0, t, 0);
    let oval = ellipse_path(0.0, 0.0, 50.0, 28.0);
    fill_path(c, &oval, t, body);
    stroke_path(c, &oval, 3.0, t, 0);
    stroke_path(c, "M-32-6q6 7 12 0", 3.0, t, 0);
}

/// Stars of the sleep picture: `n` white dots at fixed places in a 590 by 330 field.
fn stars(c: &mut Canvas, g: Xf, n: usize) {
    for i in 0..n {
        let x = ((i * 137 + 40) % 590) as f32;
        let y = ((i * 89 + 30) % 330) as f32;
        let r = 2.0 + (i % 3) as f32;
        fill_path(c, &ellipse_path(x, y, r, r), g, 255);
    }
}

/// The moon with a sleeping face (`moon(x, y, r, 2)`): a white disc, two
/// closed eyes, a smile and two grey cheeks. Line widths scale with `r`.
fn moon(c: &mut Canvas, g: Xf, x: f32, y: f32, r: f32) {
    fill_path(c, &ellipse_path(x, y, r, r), g, 255);
    let face = format!(
        "M{} {}Q{} {} {} {}M{} {}Q{} {} {} {}M{} {}Q{} {} {} {}",
        x - 0.45 * r,
        y - 0.1 * r,
        x - 0.3 * r,
        y + 0.05 * r,
        x - 0.15 * r,
        y - 0.1 * r,
        x + 0.15 * r,
        y - 0.1 * r,
        x + 0.3 * r,
        y + 0.05 * r,
        x + 0.45 * r,
        y - 0.1 * r,
        x - 0.25 * r,
        y + 0.3 * r,
        x,
        y + 0.55 * r,
        x + 0.25 * r,
        y + 0.3 * r,
    );
    stroke_path(c, &face, r * 0.07, g, 0);
    for dx in [-0.6, 0.6] {
        fill_path(
            c,
            &ellipse_path(x + dx * r, y + 0.2 * r, 0.1 * r, 0.1 * r),
            g,
            GREY_CCC,
        );
    }
}

/// A wave band from `y` down `h` units, filled `ink` (`sea()` in the prototype).
fn sea(c: &mut Canvas, g: Xf, y: f32, h: f32, ink: u8) {
    let d = format!("M0 {y}{}V{}H0z", "q25 -16 50 0t50 0".repeat(6), y + h);
    fill_path(c, &d, g, ink);
}

/// A sailing boat with a white and a grey sail and a grey hull, at `x`, `y`
/// scaled by `s` (`boat()` in the prototype).
fn boat(c: &mut Canvas, g: Xf, x: f32, y: f32, s: f32) {
    let t = g.compose(Xf::new(x, y, s));
    let parts = [
        ("M0-10V-120L62-22H0z", 255),
        ("M-6-10V-100L-46-22H-6z", GREY_CCC),
        ("M-72-10H72L48 28H-48z", GREY_888),
    ];
    for (d, ink) in parts {
        fill_path(c, d, t, ink);
        stroke_path(c, d, 4.0, t, 0);
    }
}

/// Draws `img` aspect-filled (cropped to fill) into the box at (`bx`, `by`),
/// `bw` by `bh` pixels, with nearest-neighbour sampling. An empty or broken
/// image leaves the box as it is.
fn image_into(c: &mut Canvas, img: &Arc<GrayImage>, bx: f32, by: f32, bw: f32, bh: f32) {
    let (iw, ih) = (img.w as usize, img.h as usize);
    if iw == 0 || ih == 0 || img.pixels.len() < iw * ih || !(bw > 0.0 && bh > 0.0) {
        return;
    }
    let k = (bw / iw as f32).max(bh / ih as f32);
    let x0 = bx.floor().max(0.0);
    let y0 = by.floor().max(0.0);
    let x1 = (bx + bw).ceil().min(c.width as f32);
    let y1 = (by + bh).ceil().min(c.height as f32);
    if !(x1 > x0 && y1 > y0) {
        return;
    }
    let (cx, cy) = (bx + bw / 2.0, by + bh / 2.0);
    let width = c.width as usize;
    for py in y0 as usize..y1 as usize {
        let sy = (((py as f32 + 0.5) - cy) / k + ih as f32 / 2.0).floor();
        let sy = sy.clamp(0.0, (ih - 1) as f32) as usize;
        for px in x0 as usize..x1 as usize {
            let sx = (((px as f32 + 0.5) - cx) / k + iw as f32 / 2.0).floor();
            let sx = sx.clamp(0.0, (iw - 1) as f32) as usize;
            c.pixels[py * width + px] = img.pixels[sy * iw + sx];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cover_rect(w: u32, h: u32) -> Rect {
        Rect { x: 10, y: 10, w, h }
    }

    fn img(w: u32, h: u32, v: u8) -> Arc<GrayImage> {
        Arc::new(GrayImage {
            w,
            h,
            pixels: vec![v; (w * h) as usize],
        })
    }

    #[test]
    fn drawn_covers_have_their_tone_and_a_border() {
        let mut f = Fonts::new();
        for n in 0..4u8 {
            let mut c = Canvas::new(130, 180);
            draw_cover(&mut f, &mut c, &Cover::Art(n), cover_rect(120, 160), false);
            // Inside the border, the box is the tone (away from the picture).
            let tone = c.pixels[(10 + 150) * 130 + 10 + 60];
            assert_eq!(tone, TONE[n as usize], "tone of art {n}");
            // The 3 px border is black.
            assert_eq!(c.pixels[(10 + 80) * 130 + 10], 0, "left border of art {n}");
            assert_eq!(
                c.pixels[(10 + 80) * 130 + 9],
                255,
                "nothing left of the cover"
            );
        }
    }

    #[test]
    fn finished_badge_is_on_image_and_art_covers_only() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(130, 180);
        draw_cover(&mut f, &mut c, &Cover::Art(0), cover_rect(120, 160), true);
        // Right of the star's tips, inside the disc (box x 113, y 19).
        assert_eq!(c.pixels[(10 + 19) * 130 + 10 + 113], 0, "black disc");
        let mut d = Canvas::new(130, 180);
        draw_cover(&mut f, &mut d, &Cover::Art(0), cover_rect(120, 160), false);
        assert_eq!(
            d.pixels[(10 + 19) * 130 + 10 + 113],
            204,
            "no badge without finished"
        );
        let mut e = Canvas::new(130, 180);
        draw_cover(
            &mut f,
            &mut e,
            &Cover::Folder {
                count: 3,
                minis: vec![],
            },
            cover_rect(120, 160),
            true,
        );
        assert!(e.pixels.iter().any(|&p| p < 255));
    }

    #[test]
    fn image_cover_fills_the_frame_and_keeps_the_border() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(130, 180);
        draw_cover(
            &mut f,
            &mut c,
            &Cover::Image(img(10, 10, 200)),
            cover_rect(120, 160),
            false,
        );
        assert_eq!(c.pixels[(10 + 80) * 130 + 10 + 60], 200);
        assert_eq!(c.pixels[(10 + 80) * 130 + 10], 0);
    }

    #[test]
    fn image_is_aspect_filled_not_stretched() {
        // An 8 x 4 picture whose column x has grey 30x. Into a 4 x 4 box it
        // is cropped to its middle columns 2..6 (scale 1), not squeezed.
        let mut c = Canvas::new(20, 20);
        let px: Vec<u8> = (0..4)
            .flat_map(|_| (0..8).map(|x| (x * 30) as u8))
            .collect();
        let wide = GrayImage {
            w: 8,
            h: 4,
            pixels: px,
        };
        image_into(&mut c, &Arc::new(wide), 0.0, 0.0, 4.0, 4.0);
        assert_eq!(c.pixels[0], 60, "box column 0 shows picture column 2");
        assert_eq!(c.pixels[3], 150, "box column 3 shows picture column 5");
        // A 2 x 2 picture into a 4 x 8 box is scaled 4x and cropped sideways:
        // the first two box columns are picture column 0 (black), the next two column 1.
        let mut c2 = Canvas::new(20, 20);
        let tall = GrayImage {
            w: 2,
            h: 2,
            pixels: vec![0, 255, 0, 255],
        };
        image_into(&mut c2, &Arc::new(tall), 0.0, 0.0, 4.0, 8.0);
        assert_eq!(c2.pixels[0], 0);
        assert_eq!(c2.pixels[1], 0);
        assert_eq!(c2.pixels[2], 255);
    }

    #[test]
    fn folder_shows_its_count_inside_the_pocket() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(130, 180);
        let cover = Cover::Folder {
            count: 12,
            minis: vec![Cover::Art(0), Cover::Art(2)],
        };
        draw_cover(&mut f, &mut c, &cover, cover_rect(120, 160), false);
        let dark_in_pocket = (10 + 100..10 + 150)
            .flat_map(|y| (10 + 20..10 + 100).map(move |x| (x, y)))
            .filter(|&(x, y)| c.pixels[y * 130 + x] < 128)
            .count();
        assert!(
            dark_in_pocket > 40,
            "count digits are drawn: {dark_in_pocket}"
        );
    }

    #[test]
    fn covers_never_draw_outside_their_rect() {
        let mut f = Fonts::new();
        let covers = [
            Cover::Art(0),
            Cover::Art(3),
            Cover::Image(img(3, 5, 90)),
            Cover::Folder {
                count: 1234567,
                minis: vec![Cover::Image(img(2, 2, 0)), Cover::Art(1)],
            },
        ];
        for cover in &covers {
            for rect in [cover_rect(60, 80), cover_rect(300, 40), cover_rect(1, 1)] {
                let mut c = Canvas::new(400, 300);
                c.fill(255);
                draw_cover(&mut f, &mut c, cover, rect, true);
                for y in 0..300i32 {
                    for x in 0..400i32 {
                        let inside = rect.contains(x, y);
                        if !inside {
                            assert_eq!(
                                c.pixels[(y * 400 + x) as usize],
                                255,
                                "{cover:?} at {x},{y}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn zero_and_tiny_covers_do_not_panic() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(4, 4);
        let cover = Cover::Folder {
            count: 0,
            minis: vec![Cover::Image(img(0, 0, 0))],
        };
        for rect in [
            Rect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
            cover_rect(1, 1),
            Rect {
                x: -50,
                y: -50,
                w: 3,
                h: 900,
            },
        ] {
            draw_cover(&mut f, &mut c, &Cover::Art(9), rect, true);
            draw_cover(&mut f, &mut c, &cover, rect, true);
            draw_cover(&mut f, &mut c, &Cover::Image(img(0, 0, 0)), rect, true);
        }
    }

    #[test]
    fn sleep_scene_fills_both_orientations() {
        let mut p = Canvas::new(600, 800);
        draw_sleep_scene(&mut p, 600, 800);
        assert_eq!(p.pixels[5 * 600 + 5], 0x22, "sky drawn");
        assert_eq!(p.pixels[799 * 600 + 300], 0x33, "boat sea at the bottom");
        assert!(p.pixels.contains(&255), "stars or moon are white");
        let mut l = Canvas::new(800, 600);
        draw_sleep_scene(&mut l, 800, 600);
        assert_eq!(
            l.pixels[599 * 800 + 400],
            0x44,
            "landscape sea at the bottom"
        );
    }

    #[test]
    fn sleep_scene_zero_sizes_do_not_panic() {
        let mut c = Canvas::new(4, 4);
        draw_sleep_scene(&mut c, 0, 0);
        draw_sleep_scene(&mut c, 1, 1);
        draw_sleep_scene(&mut c, 1, 9000);
    }
}
