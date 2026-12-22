//! Monkey test: seeded pseudo-random gestures over a library of every format
//! (EPUB, PDF, TXT, Markdown) and a folder, in both orientations. Each
//! gesture goes through `on_gesture`; after each one the app must not panic,
//! must not suspend the device or let the screensaver go to 0, and must show
//! a picture on the panel. Exit is never generated, so the app never leaves.

use super::audit::{pdf_sized, write_epub_with};
use super::*;
use crate::config::Orientation;
use crate::scene::Hot;
use std::net::Ipv4Addr;

/// A small linear congruential generator: the same seed gives the same gestures.
struct Lcg(u64);

impl Lcg {
    fn next_u32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }

    /// A number in `0..n` (`n` at least 1).
    fn below(&mut self, n: usize) -> usize {
        (self.next_u32() as usize) % n.max(1)
    }

    /// A number in `lo..=hi`.
    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next_u32() % ((hi - lo + 1) as u32)) as i32
    }
}

/// The library the monkey reads: EPUB, PDF, TXT, Markdown, and a folder with a book in it.
fn monkey_app() -> (TempDir, TestApp) {
    let (dir, mut app) = setup();
    let books = app.paths.books.clone();
    write_epub_with(
        &books.join("novel.epub"),
        "Novel",
        &(0..3)
            .map(|i| {
                format!(
                    "<p>{}</p>",
                    "lorem ipsum dolor sit amet ".repeat(8 * (i + 1))
                )
            })
            .collect::<Vec<_>>(),
    );
    // A smaller long.txt than the shared fixture: each book opened lays out its
    // whole chapter, which is most of a gesture's cost in a debug build.
    fs::write(books.join("long.txt"), words(600)).unwrap();
    fs::write(
        books.join("sized.pdf"),
        pdf_sized(&[(612, 792), (792, 612), (612, 792)]),
    )
    .unwrap();
    fs::write(
        books.join("notes.md"),
        format!("# Notes\n\n{}", "Some *markdown* text. ".repeat(60)),
    )
    .unwrap();
    fs::create_dir_all(books.join("Stories")).unwrap();
    fs::write(books.join("Stories").join("tale.txt"), words(300)).unwrap();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi.address = Some(Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    (dir, app)
}

/// The panel point of logical point (x, y), as the touch reports it.
fn panel(app: &TestApp, x: i32, y: i32) -> (i32, i32) {
    match app.tap_at(x, y) {
        Gesture::Tap { x, y } => (x, y),
        _ => unreachable!(),
    }
}

/// A random gesture. Taps mostly land on the touch area of a random hot
/// area; none of them is the Exit button.
fn random_gesture(app: &TestApp, rng: &mut Lcg) -> Option<Gesture> {
    let (w, h) = app.screen_size();
    let (w, h) = (w as i32, h as i32);
    let point = |rng: &mut Lcg| (rng.range(0, w - 1), rng.range(0, h - 1));
    let roll = rng.below(100);
    let (x, y) = if roll < 40 {
        // The centre of an enabled hot area.
        let hots: Vec<&Hot> = app.scene().hots.iter().filter(|h| h.enabled).collect();
        if hots.is_empty() {
            point(rng)
        } else {
            let hot = hots[rng.below(hots.len())];
            (
                hot.rect.x + hot.rect.w as i32 / 2,
                hot.rect.y + hot.rect.h as i32 / 2,
            )
        }
    } else {
        point(rng)
    };
    // Never a touch on the Exit button: the test must not leave the app.
    if app
        .scene()
        .at(x, y)
        .is_some_and(|hot| hot.action == Action::Exit)
    {
        return None;
    }
    let (px, py) = panel(app, x, y);
    let g = match roll {
        0..=49 => Gesture::Tap { x: px, y: py },
        50..=57 => Gesture::LongPress { x: px, y: py },
        58..=61 => Gesture::LongHold { x: px, y: py },
        62..=67 => Gesture::Release,
        68..=79 => {
            let (dx, dy) = (rng.range(-400, 400), rng.range(-400, 400));
            // Turn the logical movement into the panel's.
            let (dx, dy) = match app.orientation() {
                Orientation::Landscape => (dy, -dx),
                Orientation::Portrait => (dx, dy),
            };
            Gesture::Swipe {
                x: px,
                y: py,
                dx,
                dy,
            }
        }
        80..=91 => {
            let ratio = rng.range(100, 6000) as u32;
            if rng.below(2) == 0 {
                Gesture::PinchMove {
                    ratio,
                    cx: px,
                    cy: py,
                }
            } else {
                Gesture::PinchEnd {
                    ratio,
                    cx: px,
                    cy: py,
                }
            }
        }
        92..=94 => Gesture::Power,
        _ => match app.tap_action(&Action::Turn) {
            // The Turn button, when it is on the frame (Home).
            Some(g) => g,
            None => Gesture::Release,
        },
    };
    Some(g)
}

/// The checks after every gesture.
fn check(app: &TestApp, seed: u64, step: usize) {
    let at = format!("seed {seed} gesture {step}");
    assert_eq!(
        app.power.suspend_count, 0,
        "{at}: the device must never suspend"
    );
    assert!(
        app.power.screensaver_calls.iter().all(|&on| on),
        "{at}: the screensaver is never set to 0"
    );
    let frame = app.display.last_frame();
    let (pw, ph) = app.display.size();
    assert_eq!(
        frame.len(),
        (pw * ph) as usize,
        "{at}: the frame has the panel's size"
    );
    let (w, h) = app.screen_size();
    match app.orientation() {
        Orientation::Landscape => assert!(w > h, "{at}: landscape is wide"),
        Orientation::Portrait => assert!(h > w, "{at}: portrait is tall"),
    }
    // The picture is never blank: every screen has some text or a mark on it.
    assert!(frame.iter().any(|&p| p < 250), "{at}: the panel is blank");
}

/// The invariant after a gesture: a sleeping device is woken by a tap, and then
/// one tap on a random enabled control makes the app react (it presents a
/// frame). A dead control, or a touch left open for ever, fails here.
fn check_a_tap_reacts(app: &mut TestApp, rng: &mut Lcg, seed: u64, step: usize) {
    let at = format!("seed {seed} gesture {step}");
    if app.sleeping {
        app.on_gesture(Gesture::Tap { x: 0, y: 0 });
        assert!(!app.sleeping, "{at}: a tap wakes the device");
    }
    // A control is one a tap reaches: the topmost hot at its centre is it (a
    // tile under an open sheet is not).
    let controls: Vec<(Action, i32, i32)> = app
        .scene()
        .hots
        .iter()
        .filter(|h| h.enabled && !matches!(h.action, Action::Exit | Action::Nothing))
        .filter_map(|h| {
            let x = h.rect.x + h.rect.w as i32 / 2;
            let y = h.rect.y + h.rect.h as i32 / 2;
            let top = app.scene().at(x, y)?;
            (top.enabled && top.action == h.action).then(|| (h.action.clone(), x, y))
        })
        .collect();
    if controls.is_empty() {
        return;
    }
    let (action, x, y) = controls[rng.below(controls.len())].clone();
    let g = app.tap_at(x, y);
    let before = app.presents;
    app.on_gesture(g);
    assert!(
        app.presents > before,
        "{at}: a tap on {action:?} makes the app react"
    );
}

/// Runs `gestures` pseudo-random gestures for `seed` and checks each one.
fn run(seed: u64, gestures: usize) -> usize {
    let _server = server_lock();
    let (_dir, mut app) = monkey_app();
    let mut rng = Lcg(seed);
    let mut sent = 0;
    for step in 0..gestures {
        let Some(g) = random_gesture(&app, &mut rng) else {
            continue;
        };
        let out = app.on_gesture(g);
        assert_eq!(
            out,
            Outcome::Continue,
            "seed {seed} gesture {step}: Exit is not part of the test"
        );
        check(&app, seed, step);
        check_a_tap_reacts(&mut app, &mut rng, seed, step);
        sent += 1;
    }
    sent
}

/// There is no time limit: a debug build on a loaded machine can take well
/// over 20 s for these gestures. The gesture count is the check that matters.
#[test]
fn monkey_gestures_over_every_format_and_both_orientations() {
    let mut total = 0;
    for seed in [1u64, 7, 42, 1009] {
        total += run(seed, 300);
    }
    assert!(total >= 1000, "the gestures ran: {total}");
}
