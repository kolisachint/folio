//! SLEEP, ASLEEP and WAKE, and what the battery log says of them.

use super::*;
use crate::proto::{ASLEEP, SLEEP, WAKE};
use crate::worksheet::Worksheet;

/// One message through the run loop.
fn send(app: &mut Mem, m: Msg) {
    app.presenter.link.push(m);
    assert_eq!(app.step(), None);
}

fn answers(app: &Mem) -> Vec<i32> {
    let sent = app.presenter.link.sent.iter();
    sent.filter(|m| m.ty == ASLEEP).map(|m| m.f[0]).collect()
}

fn presents(app: &Mem) -> usize {
    let sent = app.presenter.link.sent.iter();
    sent.filter(|m| m.ty == PRESENT).count()
}

/// The panel says it has the last picture.
fn presented(app: &mut Mem) {
    let seq = last(app, PRESENT).f[0];
    send(app, msg(PRESENTED, &[seq]));
}

fn frame(app: &mut Mem) -> Vec<u8> {
    app.presenter.link.frame_mut().to_vec()
}

/// The live ink as last set: one INK message, or one and its further
/// rectangles.
fn inks(app: &Mem) -> Vec<Msg> {
    let sent = app.presenter.link.sent.iter();
    let all: Vec<Msg> = sent.filter(|m| m.ty == INK).copied().collect();
    let first = all.iter().rposition(|m| m.f[0] != crate::proto::INK_MORE);
    all[first.unwrap_or(0)..].to_vec()
}

/// Sleeps and wakes, with fingers and the pen on the glass in between:
/// the panel, the live ink and the app are as before.
fn there_and_back(app: &mut Mem) {
    confirm(app);
    let before = frame(app);
    let ink = inks(app);
    let up = (app.screen, app.sheet.clone());

    send(app, msg(SLEEP, &[1]));
    assert!(answers(app).is_empty(), "not before PRESENTED");
    let p = last(app, PRESENT);
    assert_eq!(
        (p.f[1], p.f[2], p.f[3], p.f[4], p.f[5]),
        (0, 0, W, H, MODE_FULL)
    );
    assert_eq!(last(app, INK).f[0], 0, "no live ink");
    presented(app);
    assert_eq!(answers(app), [1]);
    let resting = frame(app);
    assert_ne!(resting, before);

    let sent = app.presenter.link.sent.len();
    for (x, y) in [(700, 900), (1300, 40), (100, 1800)] {
        send(app, msg(TOUCH, &[PHASE_DOWN, 1, x, y, 0]));
        send(app, msg(TOUCH, &[PHASE_UP, 1, x, y, 80]));
        send(app, msg(PEN, &[PHASE_DOWN, x, y, 2000, 100]));
        send(app, msg(PEN, &[PHASE_UP, x, y, 0, 200]));
    }
    for _ in 0..5 {
        assert_eq!(app.step(), None);
    }
    assert_eq!(app.drain(), None);
    assert_eq!(app.presenter.link.sent.len(), sent, "nothing at all");
    assert_eq!(frame(app), resting);

    send(app, msg(SLEEP, &[0]));
    assert_eq!(answers(app), [1, 1]);

    send(app, msg(WAKE, &[0, 3600]));
    assert_eq!(last(app, PRESENT).f[5], MODE_FULL);
    confirm(app);
    assert!(!app.rest.asleep());
    assert_eq!((app.screen, app.sheet.clone()), up);
    assert!(frame(app) == before, "the same picture");
    assert_eq!(inks(app), ink);
    app.presenter.link.sent.retain(|m| m.ty != ASLEEP);
}

#[test]
fn a_book_page_is_there_again() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    app.turn(true).unwrap();
    let at = place(&app);
    there_and_back(&mut app);
    assert_eq!(place(&app), at);
}

#[test]
fn a_zoomed_pdf_page_is_there_again() {
    let d = tempdir().unwrap();
    let mut app = pdf_app(d.path());
    app.on_touch(PHASE_DOWN, 1, 500, 800, 0).unwrap();
    app.on_touch(PHASE_DOWN, 2, 800, 800, 10).unwrap();
    app.on_touch(PHASE_MOVE, 2, 1100, 800, 100).unwrap();
    app.on_touch(PHASE_UP, 2, 1100, 800, 200).unwrap();
    app.on_touch(PHASE_UP, 1, 500, 800, 210).unwrap();
    let zoom = app.pdf().unwrap().zoom();
    assert!(zoom > 1.0);
    for _ in 0..3 {
        confirm(&mut app);
        app.idle(true).unwrap();
    }
    there_and_back(&mut app);
    assert_eq!(app.pdf().unwrap().zoom(), zoom);
}

#[test]
fn writing_keeps_its_bar_and_its_ink() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    draw(&mut app, &[(400, 700), (700, 750), (900, 800)], 0);
    // A stroke still on the paper is kept too.
    app.on_pen(PHASE_DOWN, 400, 1000, 2000, 500).unwrap();
    app.on_pen(PHASE_MOVE, 800, 1000, 2000, 600).unwrap();
    send(&mut app, msg(SLEEP, &[1]));
    presented(&mut app);
    assert!(!app.write_pen_busy());
    let (on_disk, _) = Worksheet::load(&Worksheet::file_path(d.path(), "doc.pdf"), 3).unwrap();
    assert_eq!(on_disk.pages()[0].ink.len(), 2);
    send(&mut app, msg(WAKE, &[0, 5]));
    confirm(&mut app);
    assert!(app.write.on);
    app.presenter.link.sent.retain(|m| m.ty != ASLEEP);
    there_and_back(&mut app);
}

#[test]
fn a_game_in_play_is_there_again() {
    let d = tempdir().unwrap();
    let mut app = playing(d.path());
    finger(&mut app, BOARD.x + 90, 900, 0);
    let save = app.play.cur.as_ref().unwrap().game.save();
    there_and_back(&mut app);
    assert_eq!(app.play.cur.as_ref().unwrap().game.save(), save);
}

#[test]
fn an_open_sheet_is_there_again() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    app.open_tools().unwrap();
    there_and_back(&mut app);
    assert_eq!(app.sheet, Some(Sheet::Tools));
}

#[test]
fn home_and_the_rest_screen_are_there_again() {
    let d = tempdir().unwrap();
    put(d.path(), &[("a.txt", &long_text(3))]);
    let mut app = home(d.path());
    settle(&mut app);
    there_and_back(&mut app);
    app.go(Screen::Rest).unwrap();
    there_and_back(&mut app);
    app.on_tap(700, 900).unwrap();
    assert_eq!(app.screen, Screen::Home);
}

#[test]
fn all_is_on_the_disk_before_asleep() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    hand_clock(&mut app);
    app.turn(true).unwrap();
    confirm(&mut app);
    let at = app.open.as_ref().unwrap().place();
    assert_ne!(State::load(d.path()).place("long.txt"), at, "not yet");
    send(&mut app, msg(SLEEP, &[0]));
    assert!(answers(&app).is_empty());
    assert_eq!(State::load(d.path()).place("long.txt"), at);
}

#[test]
fn a_sleep_behind_another_present_waits_for_the_rest_picture() {
    let d = tempdir().unwrap();
    let mut app = home(d.path());
    assert!(app.presenter.has_outstanding());
    send(&mut app, msg(SLEEP, &[0]));
    presented(&mut app);
    assert!(answers(&app).is_empty(), "that was Home");
    send(&mut app, msg(SLEEP, &[0]));
    assert!(answers(&app).is_empty(), "a second one does not hurry it");
    presented(&mut app);
    assert_eq!(answers(&app), [1]);
}

#[test]
fn while_the_phone_page_is_open_it_is_busy() {
    let d = tempdir().unwrap();
    let mut app = home(d.path());
    app.receiver = Box::new(Script::default());
    app.go(Screen::Add).unwrap();
    app.idle(true).unwrap();
    confirm(&mut app);
    let (before, n) = (frame(&mut app), presents(&app));
    send(&mut app, msg(SLEEP, &[0]));
    assert_eq!(answers(&app), [0]);
    assert!(!app.rest.asleep() && app.add.session.is_some());
    assert_eq!((frame(&mut app), presents(&app)), (before, n));
    // Left, it may sleep.
    app.go(Screen::Home).unwrap();
    confirm(&mut app);
    send(&mut app, msg(SLEEP, &[0]));
    presented(&mut app);
    assert_eq!(answers(&app), [0, 1]);
}

#[test]
fn a_wake_without_a_sleep_is_ignored() {
    let d = tempdir().unwrap();
    let mut app = home(d.path());
    confirm(&mut app);
    let n = app.presenter.link.sent.len();
    send(&mut app, msg(WAKE, &[0, 9]));
    assert_eq!(app.presenter.link.sent.len(), n);
}

#[test]
fn stop_while_asleep_saves_and_quits() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    send(&mut app, msg(SLEEP, &[0]));
    app.presenter.link.push(Msg::new(STOP));
    assert_eq!(app.step(), Some(0));
    assert_eq!(last(&app, QUIT).ty, QUIT);
}

#[test]
fn a_panic_on_the_way_to_sleep_leaves_folio_awake() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    confirm(&mut app);
    panic_soon(&mut app);
    send(&mut app, msg(SLEEP, &[0]));
    assert_eq!(answers(&app), [0]);
    assert!(!app.rest.asleep());
    confirm(&mut app);
    app.turn(true).unwrap();
}

#[test]
fn the_log_has_the_sleep_and_the_wake() {
    let d = tempdir().unwrap();
    let mut app = home(d.path());
    app.battery.supplies = crate::battery::fake_supplies(d.path());
    confirm(&mut app);
    send(&mut app, msg(SLEEP, &[1]));
    presented(&mut app);
    send(&mut app, msg(TOUCH, &[PHASE_DOWN, 1, 5, 5, 0]));
    send(&mut app, msg(WAKE, &[0, 42]));
    app.presenter.link.push(Msg::new(STOP));
    assert_eq!(app.step(), Some(0));
    let log = fs::read_to_string(d.path().join("state/battery.log")).unwrap();
    let events: Vec<String> = log
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            format!("{} {}", f[1], f[5])
        })
        .collect();
    // The tick is of the SLEEP message itself.
    assert_eq!(events, ["tick -", "sleep 1", "wake 42", "stop -"]);
}
