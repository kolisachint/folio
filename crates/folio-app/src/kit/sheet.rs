//! Contact sheets of the kit, for looking at it next to the prototype.
//!
//! The sheets are PNGs written by an ignored test, so a normal `cargo test`
//! writes nothing. Run them with:
//!
//! ```text
//! FOLIO_KIT_SHEETS=/path/to/dir cargo test -p folio-app --lib kit::sheet -- --ignored
//! ```
//!
//! Without `FOLIO_KIT_SHEETS` they go to the system temp directory.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use folio_hal::Rect;
use folio_layout::{Canvas, Face, Fonts, GrayImage};

use super::art::{draw_cover, draw_sleep_scene};
use super::icons::{self, Ic};
use super::widgets::{
    bubble, button, centred, icon_button, nav_button, progress, row, status, text, Align, Btn,
    BtnStyle, RowSpec, StatusSize, BTN_H, IB_H, IB_W, NB_H, NB_W, ROW_H, ROW_H_LANDSCAPE,
};
use crate::scene::{Action, Cover, Scene, Status};

/// Every icon of the prototype's `IC` table, in its order.
const ALL_ICONS: [Ic; 37] = [
    Ic::Wifi,
    Ic::TurnL,
    Ic::TurnP,
    Ic::Menu,
    Ic::Left,
    Ic::Right,
    Ic::Books,
    Ic::Moon,
    Ic::Lock,
    Ic::Fold,
    Ic::Move,
    Ic::Trash,
    Ic::Edit,
    Ic::Exit,
    Ic::Open,
    Ic::First,
    Ic::Last,
    Ic::List,
    Ic::Zo,
    Ic::Zi,
    Ic::Fit,
    Ic::Am,
    Ic::Ap,
    Ic::Close,
    Ic::Bs,
    Ic::Shift,
    Ic::Undo,
    Ic::Home,
    Ic::Ok,
    Ic::Again,
    Ic::Time,
    Ic::Phone,
    Ic::Scan,
    Ic::Ls1,
    Ic::Ls2,
    Ic::Star,
    Ic::Aa,
];

fn out_dir() -> PathBuf {
    match std::env::var_os("FOLIO_KIT_SHEETS") {
        Some(dir) => PathBuf::from(dir),
        None => std::env::temp_dir(),
    }
}

/// Writes the canvas as an 8-bit gray PNG.
fn save(c: &Canvas, path: &Path) {
    let img = image::GrayImage::from_raw(c.width, c.height, c.pixels.clone())
        .expect("canvas holds width x height pixels");
    img.save(path).expect("PNG is written");
}

/// A gradient picture, to stand in for a real cover.
fn gradient(w: u32, h: u32) -> Arc<GrayImage> {
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            pixels.push(((x * 255) / w.max(1) / 2 + (y * 255) / h.max(1) / 2) as u8);
        }
    }
    Arc::new(GrayImage { w, h, pixels })
}

/// Icons at 48 and 30 px, enabled and disabled, nine to a row.
fn icons_sheet(f: &mut Fonts) -> Canvas {
    let cell = 64u32;
    let per_row = 9u32;
    let rows = (ALL_ICONS.len() as u32).div_ceil(per_row);
    let sections = [(48, 0u8), (48, 170u8), (30, 0u8), (30, 170u8)];
    let mut c = Canvas::new(per_row * cell, sections.len() as u32 * rows * cell + 40);
    for (s, (size, ink)) in sections.iter().enumerate() {
        for (i, ic) in ALL_ICONS.iter().enumerate() {
            let x = (i as u32 % per_row) * cell + (cell - size) / 2;
            let y = s as u32 * rows * cell + (i as u32 / per_row) * cell + (cell - size) / 2;
            icons::draw(f, &mut c, *ic, x as i32, y as i32, *size, *ink);
        }
    }
    c
}

/// The four drawn covers plain and finished, two image covers, and a folder.
fn covers_sheet(f: &mut Fonts) -> Canvas {
    let mut c = Canvas::new(8 * 130, 2 * 170 + 20);
    let covers: Vec<(Cover, bool)> = vec![
        (Cover::Art(0), false),
        (Cover::Art(1), false),
        (Cover::Art(2), false),
        (Cover::Art(3), false),
        (Cover::Art(0), true),
        (Cover::Art(1), true),
        (Cover::Image(gradient(40, 60)), false),
        (Cover::Image(gradient(200, 100)), true),
        (
            Cover::Folder {
                count: 2,
                minis: vec![Cover::Art(0), Cover::Art(2)],
            },
            false,
        ),
        (
            Cover::Folder {
                count: 12,
                minis: vec![Cover::Image(gradient(30, 30)), Cover::Art(3)],
            },
            false,
        ),
    ];
    for (i, (cover, finished)) in covers.iter().enumerate() {
        let x = (i as u32 % 8) * 130 + 5;
        let y = (i as u32 / 8) * 170 + 5;
        let rect = Rect {
            x: x as i32,
            y: y as i32,
            w: 120,
            h: 160,
        };
        draw_cover(f, &mut c, cover, rect, *finished);
    }
    c
}

/// The sleep picture in both orientations.
fn sleep_sheets() -> (Canvas, Canvas) {
    let mut p = Canvas::new(600, 800);
    draw_sleep_scene(&mut p, 600, 800);
    let mut l = Canvas::new(800, 600);
    draw_sleep_scene(&mut l, 800, 600);
    (p, l)
}

/// The widgets of a portrait screen, laid out the way the prototype stacks them.
fn widgets_portrait(f: &mut Fonts) -> (Canvas, Scene) {
    let mut c = Canvas::new(600, 800);
    let mut s = Scene::default();
    let st = Status {
        clock: "7:05".into(),
        battery: Some(82),
        charging: false,
        wifi: true,
    };
    // Title bar: title on the left, status at the right, a rule underneath.
    text(f, &mut c, Face::SansBold, 28.0, 14.0, 44.0, "My Books", 0);
    status(f, &mut c, &st, 590, 28, Align::Right, StatusSize::Stt);
    super::widgets::hline(&mut c, 0, 79, 600, 2, 0);

    // Icon buttons, then navigation buttons.
    let icons_row = [Ic::Wifi, Ic::Menu, Ic::TurnL, Ic::Lock, Ic::Fold, Ic::Move];
    for (i, ic) in icons_row.iter().enumerate() {
        let rect = Rect {
            x: i as i32 * 100,
            y: 90,
            w: IB_W,
            h: IB_H,
        };
        icon_button(
            f,
            &mut c,
            &mut s,
            rect,
            *ic,
            Action::Menu,
            "Icon",
            i % 3 != 2,
        );
    }
    let nav = [Ic::First, Ic::Left, Ic::Right, Ic::Last];
    for (i, ic) in nav.iter().enumerate() {
        let rect = Rect {
            x: 10 + i as i32 * 90,
            y: 190,
            w: NB_W,
            h: NB_H,
        };
        nav_button(f, &mut c, &mut s, rect, *ic, Action::Menu, "Nav", i != 3);
    }

    // Buttons: normal, black, disabled, icon and text.
    let buttons = [
        (BtnStyle::Normal, Some("Done"), None),
        (BtnStyle::Black, Some("Save"), None),
        (BtnStyle::Disabled, Some("Retry"), None),
        (BtnStyle::Normal, Some("Wi-Fi"), Some(Ic::Wifi)),
        (BtnStyle::Black, None, Some(Ic::Ok)),
    ];
    for (i, (style, label, icon)) in buttons.iter().enumerate() {
        let rect = Rect {
            x: 10 + i as i32 * 116,
            y: 280,
            w: 110,
            h: BTN_H,
        };
        button(
            f,
            &mut c,
            &mut s,
            rect,
            &Btn {
                text: *label,
                icon: *icon,
                style: *style,
                action: Action::Menu,
                hold: Some("Name"),
            },
        );
    }
    let wide = [
        (BtnStyle::Normal, Some("Keep reading"), None),
        (BtnStyle::Black, Some("Sleep"), Some(Ic::Moon)),
    ];
    for (i, (style, label, icon)) in wide.iter().enumerate() {
        let rect = Rect {
            x: 10 + i as i32 * 290,
            y: 380,
            w: 280,
            h: BTN_H,
        };
        button(
            f,
            &mut c,
            &mut s,
            rect,
            &Btn {
                text: *label,
                icon: *icon,
                style: *style,
                action: Action::Menu,
                hold: None,
            },
        );
    }

    // Progress bars.
    progress(
        &mut c,
        Rect {
            x: 10,
            y: 480,
            w: 280,
            h: 10,
        },
        0.4,
    );
    progress(
        &mut c,
        Rect {
            x: 310,
            y: 480,
            w: 280,
            h: 10,
        },
        1.0,
    );

    // Rows: the current one, one with a right icon, one with a long label.
    let rows = [
        (Some(Ic::Books), "Moby-Dick", Some(Ic::Open), true),
        (Some(Ic::Edit), "Pride and Prejudice", None, false),
        (
            None,
            "A very long book title that needs two lines to show properly",
            Some(Ic::Open),
            false,
        ),
    ];
    for (i, (icon, label, right, current)) in rows.iter().enumerate() {
        let rect = Rect {
            x: 0,
            y: 510 + i as i32 * ROW_H as i32,
            w: 600,
            h: ROW_H,
        };
        row(
            f,
            &mut c,
            &mut s,
            rect,
            &RowSpec {
                icon: *icon,
                label,
                right: *right,
                current: *current,
                action: Action::Menu,
            },
        );
    }
    centred(
        f,
        &mut c,
        Rect {
            x: 0,
            y: 760,
            w: 600,
            h: 40,
        },
        Face::Sans,
        22.0,
        "centred in its rect",
        0,
    );
    (c, s)
}

/// The same widgets in landscape: rows at 64 px and a bubble.
fn widgets_landscape(f: &mut Fonts) -> Canvas {
    let mut c = Canvas::new(800, 600);
    let mut s = Scene::default();
    for i in 0..3 {
        let rect = Rect {
            x: 0,
            y: i * ROW_H_LANDSCAPE as i32,
            w: 400,
            h: ROW_H_LANDSCAPE,
        };
        row(
            f,
            &mut c,
            &mut s,
            rect,
            &RowSpec {
                icon: Some(Ic::Books),
                label: if i == 1 {
                    "Chapter 2: Loomings and the sea"
                } else {
                    "Chapter"
                },
                right: Some(Ic::Open),
                current: i == 1,
                action: Action::Menu,
            },
        );
    }
    super::widgets::hline(&mut c, 420, 300, 300, 2, 0);
    bubble(f, &mut c, "12 / 240", 40.0);
    let mut small = Canvas::new(800, 600);
    bubble(f, &mut small, "Aa 3 / 8", 30.0);
    for (i, pct) in [0u8, 40, 100].iter().enumerate() {
        let st = Status {
            clock: String::new(),
            battery: Some(*pct),
            charging: i == 2,
            wifi: false,
        };
        status(
            f,
            &mut c,
            &st,
            420 + i as i32 * 120,
            380,
            Align::Left,
            StatusSize::Ck,
        );
    }
    c
}

/// Renders every sheet. Ignored by default because it writes files.
#[test]
#[ignore = "writes PNG contact sheets; run with --ignored"]
fn contact_sheets() {
    let dir = out_dir();
    std::fs::create_dir_all(&dir).expect("sheet directory");
    let mut f = Fonts::new();
    save(&icons_sheet(&mut f), &dir.join("icons.png"));
    save(&covers_sheet(&mut f), &dir.join("covers.png"));
    let (p, l) = sleep_sheets();
    save(&p, &dir.join("sleep_portrait.png"));
    save(&l, &dir.join("sleep_landscape.png"));
    let (w, _) = widgets_portrait(&mut f);
    save(&w, &dir.join("widgets_portrait.png"));
    save(
        &widgets_landscape(&mut f),
        &dir.join("widgets_landscape.png"),
    );
    let mut b = Canvas::new(600, 200);
    bubble(&mut f, &mut b, "12 / 240", 40.0);
    save(&b, &dir.join("bubble40.png"));
    println!("wrote sheets to {}", dir.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sheet_builds_without_panicking() {
        let mut f = Fonts::new();
        assert_eq!(icons_sheet(&mut f).width, 576);
        assert_eq!(covers_sheet(&mut f).width, 1040);
        let (p, l) = sleep_sheets();
        assert_eq!((p.width, p.height), (600, 800));
        assert_eq!((l.width, l.height), (800, 600));
        let (w, s) = widgets_portrait(&mut f);
        assert!(s.hots.len() >= 15);
        assert_eq!(w.pixels.len(), 600 * 800);
        let _ = widgets_landscape(&mut f);
    }
}
