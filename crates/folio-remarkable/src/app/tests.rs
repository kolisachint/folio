//! The app through its messages: what a finger or the pen does, what is
//! presented, and what is on disk afterwards.

use std::cell::Cell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use tempfile::tempdir;

use super::*;
use crate::highlights::{Highlight, HighlightStore};
use crate::libmeta::LibMetaCache;
use crate::link::{MemoryLink, Recv};
use crate::pdf_reader::full_pdf;
use crate::proto::{
    INK, INK_STYLE_HIGHLIGHTER, INK_STYLE_PEN, MODE_ANIMATION, PEN, PHASE_CANCEL, PHASE_DOWN,
    PHASE_MOVE, PHASE_UP, PRESENT, PRESENTED, QUIT, READY, STOP, TOUCH, TOUCHAREAS,
};
use crate::receiver::{Event, Script};
use crate::screens::add::Card;
use crate::screens::{books as books_screen, submenu as menus, write as write_screen};
use crate::state::{Bookmark, Sort};
use crate::wifi::{fake::Fake, Wifi};
use std::sync::Arc;

type Mem = App<MemoryLink>;

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../folio-app/tests/fixtures")
        .join(rel)
}

fn long_text(paras: usize) -> String {
    let mut s = String::new();
    for i in 0..paras {
        s.push_str(&format!(
            "Paragraph {i}. The quick brown fox jumps over the lazy dog while the \
             library keeps its folders in order and every page turn is clean. \
             Folio remembers the place. "
        ));
        s.push_str(&"Some repeated words to fill the page out to the edges. ".repeat(6));
        s.push_str("\n\n");
    }
    s
}

/// Puts files into the books folder: a fixture by its name, or a text.
fn put(d: &Path, files: &[(&str, &str)]) {
    for (rel, from) in files {
        let to = d.join("books").join(rel);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        match from.strip_prefix("fixture:") {
            Some(f) => {
                fs::copy(fixture(f), to).unwrap();
            }
            None => fs::write(to, from).unwrap(),
        }
    }
}

/// A state in which the first-book page was seen.
fn seen() -> State {
    let mut s = State::default();
    s.set.tip_seen = true;
    s
}

fn app_of(d: &Path, state: State, w: u32, h: u32) -> Mem {
    fs::create_dir_all(d.join("books")).unwrap();
    App::new(MemoryLink::new(w as usize, h as usize), d, w, h, state)
}

/// An app that shows Home, at the size of the panel.
fn home(d: &Path) -> Mem {
    let mut app = app_of(d, seen(), 1404, 1872);
    app.go(Screen::Home).unwrap();
    app
}

/// An app that reads one book.
fn reading(d: &Path, rel: &str, from: &str) -> Mem {
    put(d, &[(rel, from)]);
    let mut app = home(d);
    app.act(Act::Open(rel.into())).unwrap();
    assert_eq!(app.screen, Screen::Read);
    app
}

fn long_book(d: &Path) -> Mem {
    reading(d, "long.txt", &long_text(60))
}

fn pdf_app(d: &Path) -> Mem {
    reading(d, "doc.pdf", "fixture:three-page.pdf")
}

/// Taps what does `want`, where it is on the screen.
fn press(app: &mut Mem, want: impl Fn(&Act) -> bool) {
    let hits = match app.sheet {
        Some(_) => &app.sheet_hits,
        None => &app.base_hits,
    };
    let hit = hits.iter().find(|h| want(&h.act));
    let (x, y) = hit
        .unwrap_or_else(|| panic!("no such button: {hits:?}"))
        .rect
        .centre();
    app.on_tap(x, y).unwrap();
}

fn has(app: &Mem, act: &Act) -> bool {
    app.sheet_hits.of(act).or(app.base_hits.of(act)).is_some()
}

fn last(app: &Mem, ty: u32) -> Msg {
    let mut sent = app.presenter.link.sent.iter().rev();
    *sent.find(|m| m.ty == ty).expect("such a message")
}

/// Answers every PRESENT, as a shell with a fast panel.
fn confirm(app: &mut Mem) {
    while app.presenter.has_outstanding() {
        let seq = last(app, PRESENT).f[0];
        app.on_presented(seq).unwrap();
    }
}

fn marks(app: &Mem) -> usize {
    app.text().map_or(0, |r| r.highlights.highlights.len())
}

fn place(app: &Mem) -> (usize, folio_layout::Pos) {
    let r = app.text().expect("a book");
    (r.spine(), r.current_pos())
}

/// From inside one word to inside another on the first long line.
fn over_words(app: &mut Mem) -> (i32, i32, i32) {
    let lines = app.read.lines.clone();
    let wide = |l: &&folio_layout::PageTextLine| {
        l.spans
            .last()
            .is_some_and(|s| s.end_x - l.spans[0].x > 700.0)
    };
    let l = lines.iter().find(wide).expect("a line");
    let x = l.spans[0].x as i32;
    (x + 120, x + 420, (l.y_top + l.height / 2.0) as i32)
}

fn stroke(app: &mut Mem, x1: i32, x2: i32, y: i32, t: i32) {
    app.on_pen(PHASE_DOWN, x1, y, 2000, t).unwrap();
    app.on_pen(PHASE_MOVE, (x1 + x2) / 2, y, 2000, t + 100)
        .unwrap();
    app.on_pen(PHASE_UP, x2, y, 0, t + 200).unwrap();
}

/// A tap that comes as messages.
fn finger(app: &mut Mem, x: i32, y: i32, t: i64) {
    app.on_touch(PHASE_DOWN, 1, x, y, t).unwrap();
    app.on_touch(PHASE_UP, 1, x, y, t + 80).unwrap();
}

/// A finger drawn slowly over the screen.
fn draw_finger(app: &mut Mem, from: (i32, i32), to: (i32, i32), t: i64) {
    app.on_touch(PHASE_DOWN, 1, from.0, from.1, t).unwrap();
    for i in 1..=4 {
        let x = from.0 + (to.0 - from.0) * i / 4;
        let y = from.1 + (to.1 - from.1) * i / 4;
        app.on_touch(PHASE_MOVE, 1, x, y, t + i64::from(i) * 300)
            .unwrap();
    }
    app.on_touch(PHASE_UP, 1, to.0, to.1, t + 1500).unwrap();
}

/// A clock moved by hand, in milliseconds.
fn hand_clock(app: &mut Mem) -> Rc<Cell<u64>> {
    let ms = Rc::new(Cell::new(0));
    let (t0, at) = (Instant::now(), ms.clone());
    app.clock = Box::new(move || t0 + Duration::from_millis(at.get()));
    let now = app.now();
    app.last_save = now;
    ms
}

// ------------------------------------------------------------- the run loop

fn msg(ty: u32, f: &[i32]) -> Msg {
    let mut m = Msg::new(ty);
    m.f[..f.len()].copy_from_slice(f);
    m
}

/// Where the lead book on Home is touched, on a panel of 700 x 900.
fn lead_at(d: &Path) -> (i32, i32) {
    let app = home(d);
    let hit = app.base_hits.iter().find(|h| matches!(h.act, Act::Open(_)));
    let (x, y) = hit.expect("a book").rect.centre();
    (x * 700 / W, y * 900 / H)
}

fn taps(link: &mut MemoryLink, x: i32, y: i32, id: i32, t: i32) {
    link.push(msg(TOUCH, &[PHASE_DOWN, id, x, y, t]));
    link.push(msg(TOUCH, &[PHASE_UP, id, x, y, t + 100]));
}

/// A shell with a small panel that tells its size, then says what `rest`
/// pushes.
fn small_shell(d: &Path, rest: impl FnOnce(&mut MemoryLink, (i32, i32))) -> MemoryLink {
    seen().save(d).unwrap();
    let lead = lead_at(d);
    seen().save(d).unwrap();
    let mut link = MemoryLink::new(700, 900);
    link.push(msg(READY, &[1, 700, 900, 226]));
    link.push(msg(PRESENTED, &[1]));
    rest(&mut link, lead);
    link.push(Msg::new(STOP));
    link
}

/// A clock that stands still: no handler is ever slow.
fn frozen() -> Clock {
    let t0 = Instant::now();
    Box::new(move || t0)
}

#[test]
fn the_run_loop_opens_a_book_and_quits() {
    let d = tempdir().unwrap();
    put(d.path(), &[("long.txt", &long_text(30))]);
    let link = small_shell(d.path(), |l, (x, y)| taps(l, x, y, 1, 100));
    assert_eq!(run_with_link(link, d.path()), 0);
    let state = State::load(d.path());
    assert_eq!(state.last_opened().as_deref(), Some("long.txt"));
    let p = state.place("long.txt");
    assert_eq!((p.spine, p.block, p.ch), (0, 0, 0));
    assert!(p.label.is_empty() || p.label.starts_with("page 1 / "));
}

#[test]
fn a_presented_that_waited_is_read_before_the_timeout() {
    // The shell answered while the slow open was running: that must not
    // lose to the 5 s limit. (`timed_out_after` itself is tested in link.)
    let d = tempdir().unwrap();
    put(d.path(), &[("long.txt", &long_text(20))]);
    let link = small_shell(d.path(), |l, (x, y)| {
        taps(l, x, y, 1, 100);
        l.push(msg(PRESENTED, &[2]));
    });
    assert_eq!(run_with_link(link, d.path()), 0);
}

/// Where a page of a book of one chapter starts.
fn nth_page(root: &Path, rel: &str, n: usize) -> (u32, u32) {
    let mut app = app_of(root, State::default(), 1404, 1872);
    app.open_book(rel, true).unwrap();
    app.read.tip = false;
    for _ in 0..n {
        app.turn(true).unwrap();
    }
    place(&app).1
}

#[test]
fn quick_taps_still_turn_pages() {
    // The app is not busy between these taps (its clock stands still,
    // however slow the machine is), so every one counts.
    let d = tempdir().unwrap();
    put(d.path(), &[("small.txt", &long_text(60))]);
    let link = small_shell(d.path(), |l, (x, y)| {
        taps(l, x, y, 1, 1000);
        l.push(msg(PRESENTED, &[2]));
        for (id, t) in [(2, 2000), (3, 3000)] {
            taps(l, 600, 450, id, t);
            l.push(msg(PRESENTED, &[id + 1]));
        }
    });
    assert_eq!(run_with_clock(link, d.path(), frozen()), 0);
    let p = State::load(d.path()).place("small.txt");
    assert_eq!(
        (p.block, p.ch),
        nth_page(d.path(), "small.txt", 2),
        "two taps, two turns"
    );
}

#[test]
fn taps_made_while_a_page_is_drawn_turn_two_more_pages() {
    let d = tempdir().unwrap();
    let mut app = reading(d.path(), "long.txt", &long_text(60));
    let turns = |app: &Mem| app.text().unwrap().turns();
    let presents = |app: &Mem| {
        let sent = app.presenter.link.sent.iter();
        sent.filter(|m| m.ty == PRESENT).count()
    };
    let run = |app: &mut Mem| {
        while app.presenter.link.poll_ready() {
            assert_eq!(app.step(), None);
            confirm(app);
        }
    };
    confirm(&mut app);
    app.presenter.on_presented(0).unwrap();
    // A turn looks at the clock often, and so is slow.
    let ms = Rc::new(Cell::new(0));
    let (t0, at) = (Instant::now(), ms.clone());
    app.clock = Box::new(move || {
        at.set(at.get() + 90);
        t0 + Duration::from_millis(at.get())
    });
    let (before, drawn) = (turns(&app), presents(&app));
    for id in 0..6 {
        taps(&mut app.presenter.link, 900, 1300, id, 1000 + id * 200);
    }
    run(&mut app);
    // The first was not drawn, as others waited; the next made two.
    assert_eq!(turns(&app), before + 2, "no more than two behind");
    assert_eq!(presents(&app), drawn + 1, "only the last page is drawn");
    let lines = app.read.lines.clone();
    app.show(MODE_CONTENT).unwrap();
    assert_eq!(lines[0].block, app.read.lines[0].block, "the page it is at");
    // One tap while a page is drawn is never lost.
    let before = turns(&app);
    app.on_tap(900, 1300).unwrap();
    taps(&mut app.presenter.link, 900, 1300, 7, 9000);
    run(&mut app);
    assert_eq!(turns(&app), before + 2);
    // Another touch sees the page drawn first.
    taps(&mut app.presenter.link, 900, 1300, 8, 9200);
    taps(&mut app.presenter.link, 1340, 70, 9, 9400);
    run(&mut app);
    assert_eq!(turns(&app), before + 3);
    assert!(app.bookmark_here().is_some());
    assert!(!app.turns.behind());
}

#[test]
fn a_sweep_is_small_steps_and_a_clean_page() {
    let d = tempdir().unwrap();
    let mut app = reading(d.path(), "long.txt", &long_text(60));
    confirm(&mut app);
    let ms = hand_clock(&mut app);
    app.state.set.turn = crate::state::Turn::Sweep;
    let presents = |app: &Mem, from: usize| -> Vec<Msg> {
        app.presenter.link.sent[from..]
            .iter()
            .filter(|m| m.ty == PRESENT)
            .copied()
            .collect()
    };
    ms.set(5000);
    let from = app.presenter.link.sent.len();
    app.turn(true).unwrap();
    assert!(app.turns.sweeping());
    assert_eq!(presents(&app, from).len(), 1, "the first strip at once");
    // PRESENTED alone does not bring the next strip: the clock does,
    // and the run loop is woken when it is due (`next_due`), not a
    // whole slice later.
    confirm(&mut app);
    assert_eq!(
        app.next_due(),
        Some(app.now() + Duration::from_millis(160)),
        "the next strip is due in one step"
    );
    app.sweep_on().unwrap();
    assert_eq!(presents(&app, from).len(), 1, "not before its time");
    ms.set(5000 + 160);
    app.sweep_on().unwrap();
    assert_eq!(presents(&app, from).len(), 2, "the second strip when due");
    confirm(&mut app);
    assert_eq!(
        app.next_due(),
        Some(app.now() + Duration::from_millis(160)),
        "the clean page is due in one more step"
    );
    ms.set(5000 + 320);
    app.sweep_on().unwrap();
    let l = presents(&app, from);
    assert_eq!(l.len(), 3, "two strips and the clean page: {l:?}");
    let (end, steps) = l.split_last().unwrap();
    for m in steps {
        assert_eq!(m.f[5], MODE_ANIMATION);
        assert!(m.f[3] < W / 2, "a strip: {m:?}");
    }
    assert_eq!((end.f[5], end.f[3], end.f[4]), (MODE_CONTENT, W, H));
    assert!(!app.turns.sweeping());
    let shown = app.shown.clone().unwrap();
    app.show(MODE_CONTENT).unwrap();
    confirm(&mut app);
    assert!(shown == app.shown.clone().unwrap());
    // Turning quickly there is no show.
    ms.set(5400);
    let from = app.presenter.link.sent.len();
    app.turn(true).unwrap();
    confirm(&mut app);
    assert_eq!(presents(&app, from).len(), 1);
    assert_eq!(app.next_due(), None, "nothing moving, nothing due");
    // A new finger in the middle of one ends it with the clean page;
    // the rest of a gesture under way does not cut a strip short.
    ms.set(9000);
    app.turn(true).unwrap();
    assert!(app.turns.sweeping());
    confirm(&mut app);
    app.on_touch(PHASE_MOVE, 1, 700, 300, 0).unwrap();
    assert!(app.turns.sweeping(), "a move does not end it");
    app.on_touch(PHASE_UP, 1, 700, 300, 10).unwrap();
    assert!(app.turns.sweeping(), "a lift does not end it");
    app.on_touch(PHASE_CANCEL, 1, 700, 300, 20).unwrap();
    assert!(app.turns.sweeping(), "a cancel does not end it");
    app.on_touch(PHASE_DOWN, 1, 700, 300, 30).unwrap();
    assert!(!app.turns.sweeping());
    assert_eq!(last(&app, PRESENT).f[5], MODE_CONTENT);
    confirm(&mut app);
    app.on_touch(PHASE_CANCEL, 1, 700, 300, 10).unwrap();
    // Anything drawn ends it too.
    ms.set(20000);
    app.turn(true).unwrap();
    assert!(app.turns.sweeping());
    app.open_tools().unwrap();
    assert!(!app.turns.sweeping());
}

/// A shell slow to take the PRESENT that opens a book: the app's clock
/// moves on by more than [`run::SLOW_HANDLER`] in that handler.
struct SlowPresentLink {
    inner: MemoryLink,
    presents: usize,
    ms: Rc<Cell<u64>>,
}

impl Link for SlowPresentLink {
    fn send_msg(&mut self, m: &Msg) -> io::Result<()> {
        if m.ty == PRESENT {
            self.presents += 1;
            if self.presents == 2 {
                let slow = run::SLOW_HANDLER.as_millis() as u64;
                self.ms.set(self.ms.get() + slow + 1);
            }
        }
        self.inner.send_msg(m)
    }
    fn recv_msg_timeout(&mut self, t: Duration) -> io::Result<Recv> {
        self.inner.recv_msg_timeout(t)
    }
    fn poll_ready(&mut self) -> bool {
        self.inner.poll_ready()
    }
    fn init_frame(&mut self, w: usize, h: usize) -> io::Result<()> {
        self.inner.init_frame(w, h)
    }
    fn frame_mut(&mut self) -> &mut [u8] {
        self.inner.frame_mut()
    }
    fn frame_len(&self) -> usize {
        self.inner.frame_len()
    }
}

#[test]
fn taps_queued_during_a_slow_open_do_not_turn_the_page() {
    let d = tempdir().unwrap();
    put(d.path(), &[("book.txt", &long_text(60))]);
    let inner = small_shell(d.path(), |l, (x, y)| {
        taps(l, x, y, 1, 1000);
        for id in 2..5 {
            taps(l, 600, 450, id, 1500 + id * 200);
        }
    });
    let ms = Rc::new(Cell::new(0));
    let (t0, at) = (Instant::now(), ms.clone());
    let clock = Box::new(move || t0 + Duration::from_millis(at.get()));
    let link = SlowPresentLink {
        inner,
        presents: 0,
        ms,
    };
    assert_eq!(run_with_clock(link, d.path(), clock), 0);
    let p = State::load(d.path()).place("book.txt");
    assert_eq!((p.spine, p.block, p.ch), (0, 0, 0), "{p:?}");
}

#[test]
fn a_drain_drops_touches_but_does_the_rest() {
    let d = tempdir().unwrap();
    put(d.path(), &[("a.txt", &long_text(3))]);
    let mut app = home(d.path());
    assert!(app.presenter.has_outstanding());
    // Half a tap from the old screen, then a whole one and the answer.
    app.on_touch(PHASE_DOWN, 1, 10, 10, 0).unwrap();
    let l = &mut app.presenter.link;
    taps(l, 700, 700, 2, 100);
    l.push(msg(PRESENTED, &[1]));
    assert_eq!(app.drain(), None);
    assert!(!app.presenter.has_outstanding());
    assert_eq!(app.screen, Screen::Home);
    // The up of the half tap means nothing any more.
    app.on_touch(PHASE_UP, 1, 700, 700, 200).unwrap();
    assert_eq!(app.screen, Screen::Home);
    // STOP behind a tap still ends the run.
    let l = &mut app.presenter.link;
    taps(l, 700, 700, 3, 300);
    l.push(Msg::new(STOP));
    assert_eq!(app.drain(), Some(0));
}

#[test]
fn a_drain_drops_a_stroke_whole() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    let (x1, x2, y) = over_words(&mut app);
    app.on_pen(PHASE_DOWN, x1, y, 2000, 10_000).unwrap();
    assert!(app.pen.is_active());
    let l = &mut app.presenter.link;
    l.push(msg(PEN, &[PHASE_MOVE, (x1 + x2) / 2, y, 0, 10_100]));
    l.push(msg(PEN, &[PHASE_UP, x2, y, 0, 10_200]));
    assert_eq!(app.drain(), None);
    assert!(!app.pen.is_active());
    app.on_pen(PHASE_UP, x2, y, 0, 10_300).unwrap();
    assert_eq!(marks(&app), 0, "no half stroke became a highlight");
    assert_eq!(last(&app, INK).f[0], 1, "ink still on while reading");
}

#[test]
fn a_pdf_through_the_shell_turns_and_saves() {
    let d = tempdir().unwrap();
    put(d.path(), &[("doc.pdf", "fixture:three-page.pdf")]);
    let link = small_shell(d.path(), |l, (x, y)| {
        taps(l, x, y, 1, 100);
        l.push(msg(PRESENTED, &[2]));
        // STOP comes right after: the tap that waits for a second one
        // still counts.
        taps(l, 600, 500, 1, 1000);
    });
    assert_eq!(run_with_clock(link, d.path(), frozen()), 0);
    let state = State::load(d.path());
    assert_eq!(state.last_opened().as_deref(), Some("doc.pdf"));
    let p = state.place("doc.pdf");
    assert_eq!((p.label.as_str(), p.spine), ("page 2 / 3", 1));
}

#[test]
fn close_folio_shows_its_page_then_quits() {
    let d = tempdir().unwrap();
    let mut app = home(d.path());
    app.presenter.on_presented(1).unwrap();
    app.act(Act::Rest).unwrap();
    app.presenter.on_presented(2).unwrap();
    app.on_tap(700, 900).unwrap();
    assert_eq!(app.screen, Screen::Home, "a tap ends the rest");
    app.presenter.on_presented(3).unwrap();
    press(&mut app, |a| *a == Act::CloseFolio);
    assert_eq!(app.screen, Screen::Closed);
    assert_eq!(app.step(), None, "not before the panel shows it");
    app.presenter.link.push(msg(PRESENTED, &[4]));
    assert_eq!(app.step(), None);
    assert_eq!(app.step(), Some(0));
    assert_eq!(last(&app, QUIT).ty, QUIT);
}

#[test]
fn close_folio_does_not_wait_for_a_dead_panel() {
    let d = tempdir().unwrap();
    let mut app = home(d.path());
    let ms = hand_clock(&mut app);
    app.act(Act::CloseFolio).unwrap();
    assert_eq!(app.step(), None);
    ms.set(2000);
    assert_eq!(app.step(), Some(0));
}

// ----------------------------------------------------------- start, library

/// The next look at the clock panics, as a hostile book may.
fn panic_soon(app: &mut Mem) {
    let armed = Cell::new(true);
    app.clock = Box::new(move || {
        assert!(!armed.replace(false), "a test of a panic");
        Instant::now()
    });
}

#[test]
fn a_book_that_panics_at_the_start_or_between_touches_ends_on_home() {
    let d = tempdir().unwrap();
    drop(pdf_app(d.path()));
    let mut app = app_of(d.path(), State::load(d.path()), 1404, 1872);
    assert_eq!(app.state.last_opened().as_deref(), Some("doc.pdf"));
    panic_soon(&mut app);
    app.start_guarded().unwrap();
    assert!(app.screen == Screen::Home && matches!(app.sheet, Some(Sheet::Trouble { .. })));
    confirm(&mut app);
    app.act(Act::Open("doc.pdf".into())).unwrap();
    confirm(&mut app);
    panic_soon(&mut app);
    assert_eq!(app.step(), None);
    assert!(app.open.is_none() && app.screen == Screen::Home);
}

#[test]
fn folio_starts_at_home_and_continue_opens_the_last_book() {
    let d = tempdir().unwrap();
    put(
        d.path(),
        &[("long.txt", &long_text(10)), ("zebra.epub", "junk")],
    );
    for (rel, opens) in [
        (Some("long.txt"), true),
        (Some("zebra.epub"), false),
        (Some("gone.txt"), true),
        (None, true),
    ] {
        let mut state = seen();
        if let Some(rel) = rel {
            state.record_opened(rel);
        }
        let mut app = app_of(d.path(), state, 1404, 1872);
        app.start().unwrap();
        assert_eq!((&app.screen, app.open.is_some()), (&Screen::Home, false));
        assert_eq!(last(&app, PRESENT).f[5], MODE_FULL);
        press(&mut app, |a| matches!(a, Act::Open(_)));
        let lead = app.rel();
        match opens {
            true => assert_eq!(app.screen, Screen::Read, "{rel:?}"),
            false => assert!(matches!(app.sheet, Some(Sheet::Trouble { .. }))),
        }
        if rel == Some("long.txt") {
            assert_eq!(lead.as_deref(), rel);
        }
    }
}

#[test]
fn notes_of_a_book_that_came_back_are_there_however_it_is_opened() {
    for from_home in [true, false] {
        let d = tempdir().unwrap();
        let text = long_text(20);
        let mut app = reading(d.path(), "Shelf/long.txt", &text);
        let (x1, x2, y) = over_words(&mut app);
        stroke(&mut app, x1, x2, y, 10_000);
        app.act(Act::Mark).unwrap();
        app.go(Screen::Home).unwrap();
        app.act(Act::Books(books_screen::Act::Remove(
            "Shelf/long.txt".into(),
        )))
        .unwrap();
        assert!(app.lib.entries.is_empty());
        // Copied over USB, under another name, while Folio is open.
        put(d.path(), &[("again.txt", &text)]);
        if from_home {
            app.go(Screen::Home).unwrap();
        }
        app.act(Act::Open("again.txt".into())).unwrap();
        assert_eq!((app.screen, marks(&app)), (Screen::Read, 1));
        assert_eq!(app.state.bookmarks("again.txt").len(), 1);
    }
}

#[test]
fn a_bad_file_says_why_and_leaves_the_screen() {
    let d = tempdir().unwrap();
    put(
        d.path(),
        &[
            ("junk.pdf", "%PDF-1.4 junk"),
            ("empty.pdf", ""),
            ("huge.pdf", ""),
            ("broken.epub", "this is not a zip"),
        ],
    );
    let huge = fs::File::create(d.path().join("books/huge.pdf")).unwrap();
    huge.set_len(folio_pdf::MAX_PDF_BYTES + 1).unwrap();
    let mut app = home(d.path());
    // A kill during the slow open must lose nothing.
    app.state.set.size = 6;
    app.dirty = true;
    for rel in ["junk.pdf", "empty.pdf", "huge.pdf", "broken.epub"] {
        app.act(Act::Open(rel.into())).unwrap();
        assert!(matches!(app.sheet, Some(Sheet::Trouble { .. })), "{rel}");
        assert_eq!(State::load(d.path()).set.size, 6, "saved before the open");
        assert_eq!(last(&app, INK).f[0], 0);
        press(&mut app, |a| *a == Act::Shut);
        assert_eq!((app.screen, &app.sheet), (Screen::Home, &None));
    }
}

#[test]
fn titles_land_without_moving_the_list() {
    let d = tempdir().unwrap();
    // The names of the files are in the other order than the titles.
    put(
        d.path(),
        &[
            ("aaa.md", "# Zebra Tales\n\nbody\n"),
            ("zzz.md", "# Apple Stories\n\nbody\n"),
        ],
    );
    let mut app = home(d.path());
    app.act(Act::Go(Screen::Books)).unwrap();
    app.act(Act::Books(books_screen::Act::Sort(Sort::Title)))
        .unwrap();
    let rels =
        |app: &Mem| -> Vec<String> { app.lib.entries.iter().map(|e| e.rel.clone()).collect() };
    assert_eq!(rels(&app), ["aaa.md", "zzz.md"]);
    assert!(app.lib.busy());
    let list = app.books.on_page().to_vec();
    settle(&mut app);
    assert_eq!(app.books.on_page(), list, "no jump while the list is up");
    assert_eq!(app.lib.entries[0].title, "Zebra Tales");
    assert!(!LibMetaCache::load(d.path()).is_empty(), "saved");
    app.act(Act::Go(Screen::Home)).unwrap();
    assert_eq!(
        rels(&app),
        ["zzz.md", "aaa.md"],
        "known titles sort at once"
    );
}

/// Until the librarian has nothing more.
fn settle(app: &mut Mem) {
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while app.lib.busy() {
        assert!(std::time::Instant::now() < end, "still busy");
        app.idle(true).unwrap();
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_pressed_button_shows_at_once_and_goes_back_when_nothing_comes_of_it() {
    let d = tempdir().unwrap();
    put(d.path(), &[("a.txt", "one"), ("b.txt", "two")]);
    let mut app = home(d.path());
    settle(&mut app);
    app.motion.on = true;
    let ms = hand_clock(&mut app);
    let mut p = Panel::of(&app);
    copy_presents(&mut app, &mut p.pixels, &mut p.seen);
    let plain = app.shown.clone().unwrap();
    let r = app.base_hits.of(&Act::CloseFolio).unwrap();
    let (x, y) = r.centre();
    app.on_touch(PHASE_DOWN, 1, x, y, 0).unwrap();
    copy_presents(&mut app, &mut p.pixels, &mut p.seen);
    let m = last(&app, PRESENT);
    assert_eq!(m.f[1..6], [r.x, r.y, r.w, r.h, MODE_UI]);
    assert_ne!(app.shown.as_ref().unwrap().pixels, plain.pixels);
    // Drawn away from it: as before.
    app.on_touch(PHASE_MOVE, 1, x, y + 400, 100).unwrap();
    assert_eq!(app.shown.as_ref().unwrap().pixels, plain.pixels);
    app.on_touch(PHASE_UP, 1, x, y + 400, 900).unwrap();
    p.check(&mut app, "a finger that moved on");
    assert_eq!(app.screen, Screen::Home);

    // A cover is outlined only under a finger that rests.
    let sent = |app: &Mem| {
        app.presenter
            .link
            .sent
            .iter()
            .filter(|m| m.ty == PRESENT)
            .count()
    };
    let (x, y) = app
        .base_hits
        .of(&Act::Open("b.txt".into()))
        .unwrap()
        .centre();
    let before = sent(&app);
    app.on_touch(PHASE_DOWN, 1, x, y, 1000).unwrap();
    app.idle(true).unwrap();
    assert_eq!(sent(&app), before);
    ms.set(ms.get() + 130);
    app.idle(true).unwrap();
    assert_ne!(app.shown.as_ref().unwrap().pixels, plain.pixels);
    app.on_touch(PHASE_CANCEL, 1, x, y, 1300).unwrap();
    p.check(&mut app, "a finger that was taken back");
    assert_eq!(app.shown.as_ref().unwrap().pixels, plain.pixels);
}

#[test]
fn a_movement_ends_clean_and_at_once_under_a_finger() {
    let d = tempdir().unwrap();
    fs::create_dir_all(d.path().join("books")).unwrap();
    // Each part of the day has its own sky.
    for (hour, touched) in [9, 18, 23]
        .into_iter()
        .flat_map(|h| [(h, false), (h, true)])
    {
        super::home::TEST_HOUR.set(Some(hour));
        let mut app = app_of(d.path(), State::default(), 1404, 1872);
        let mut p = Panel::of(&app);
        app.motion.on = true;
        let ms = hand_clock(&mut app);
        app.start().unwrap();
        copy_presents(&mut app, &mut p.pixels, &mut p.seen);
        assert!(app.is_moving(), "the sky rises");
        if touched {
            app.on_touch(PHASE_DOWN, 1, 700, 300, 0).unwrap();
            app.on_touch(PHASE_CANCEL, 1, 700, 300, 10).unwrap();
        } else {
            // One step of the sky each time it is due, none before.
            for _ in 0..6 {
                if !app.is_moving() {
                    break;
                }
                ms.set(ms.get() + 160);
                app.idle(true).unwrap();
                copy_presents(&mut app, &mut p.pixels, &mut p.seen);
            }
        }
        assert!(!app.is_moving());
        assert_eq!(last(&app, PRESENT).f[5], MODE_CONTENT);
        p.check(&mut app, &format!("the sky at {hour}"));
    }
}

#[test]
fn a_cover_arriving_while_the_sky_rises_stays_on_the_panel() {
    // The sky's last step redraws Home whole and records it in
    // `shown`; it must present everything that changed, not only the
    // disc, or a title/cover that arrived meanwhile is in `shown`
    // but never on the panel (and no later update finds a difference).
    let d = tempdir().unwrap();
    fs::create_dir_all(d.path().join("books")).unwrap();
    let mut app = app_of(d.path(), State::default(), 1404, 1872);
    app.motion.on = true;
    let ms = hand_clock(&mut app);
    let mut p = Panel::of(&app);
    app.start().unwrap();
    copy_presents(&mut app, &mut p.pixels, &mut p.seen);
    assert!(app.is_moving(), "the sky rises");
    // A book arrives while it rises; the clock stands still, so no
    // sky step is due, and the stale fresh Home is held behind it.
    put(d.path(), &[("new.txt", "# Arrived Title\n\nSome text.\n")]);
    app.rescan();
    settle(&mut app);
    copy_presents(&mut app, &mut p.pixels, &mut p.seen);
    assert!(app.is_moving(), "still rising");
    for _ in 0..6 {
        if !app.is_moving() {
            break;
        }
        ms.set(ms.get() + 160);
        app.idle(true).unwrap();
        copy_presents(&mut app, &mut p.pixels, &mut p.seen);
    }
    assert!(!app.is_moving());
    p.check(&mut app, "the sky with a late cover");
}

#[test]
fn a_sent_book_lands_and_a_cover_comes_nearer() {
    let d = tempdir().unwrap();
    let (mut app, script, ms) = add_app(d.path());
    app.motion.on = true;
    let mut p = Panel::of(&app);
    copy_presents(&mut app, &mut p.pixels, &mut p.seen);
    p.pixels.clone_from(&app.shown.as_ref().unwrap().pixels);
    arrive(d.path(), &script, 7, "n.md");
    for _ in 0..2000 {
        app.idle(true).unwrap();
        copy_presents(&mut app, &mut p.pixels, &mut p.seen);
        ms.set(ms.get() + 1);
        std::thread::sleep(Duration::from_micros(200));
        if app.is_moving() {
            break;
        }
    }
    assert!(app.is_moving(), "it falls");
    for _ in 0..12 {
        ms.set(ms.get() + 160);
        app.idle(true).unwrap();
        copy_presents(&mut app, &mut p.pixels, &mut p.seen);
    }
    assert!(!app.is_moving());
    p.check(&mut app, "the landing");

    app.go(Screen::Home).unwrap();
    p.check(&mut app, "home");
    let seen = app.presenter.link.sent.len();
    // A tap that comes while the book is opened is not lost on the way.
    app.presenter.link.push(Msg::new(STOP));
    press(&mut app, |a| *a == Act::Open("n.md".into()));
    copy_presents(&mut app, &mut p.pixels, &mut p.seen);
    let modes: Vec<i32> = app.presenter.link.sent[seen..]
        .iter()
        .filter(|m| m.ty == PRESENT)
        .map(|m| m.f[5])
        .collect();
    assert_eq!(modes, [MODE_ANIMATION, MODE_FULL]);
    assert_eq!(app.screen, Screen::Read);
    p.check(&mut app, "the page");
    assert_eq!(app.step(), Some(0), "STOP was kept");
}

#[test]
fn covers_are_read_between_messages_and_kept() {
    let d = tempdir().unwrap();
    put(
        d.path(),
        &[
            ("doc.pdf", "fixture:three-page.pdf"),
            ("notes.txt", &long_text(5)),
        ],
    );
    let mut app = home(d.path());
    let size = |app: &Mem| app.lib.home_size(&app.state);
    let cover = |app: &Mem| {
        let i = app.lib.index("doc.pdf").unwrap();
        app.lib.face(i, Some(size(app))).image
    };
    assert!(cover(&app).is_none(), "none is read to draw Home");
    app.pen.feed(PHASE_DOWN, 100, 100);
    for _ in 0..50 {
        app.library_idle();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(cover(&app).is_none(), "nothing while the pen writes");
    app.pen.feed(PHASE_UP, 100, 100);
    settle(&mut app);
    let (c, size) = (cover(&app).expect("the cover"), size(&app));
    assert!(c.w > 0 && c.w <= size.0 && c.h > 0 && c.h <= size.1);
    // Its tile, for All books, and "no cover" of the other are kept too.
    let end = std::time::Instant::now() + Duration::from_secs(20);
    let files = || fs::read_dir(d.path().join("state/covers")).unwrap().count();
    while files() < 3 {
        assert!(std::time::Instant::now() < end, "{} files", files());
        std::thread::sleep(Duration::from_millis(5));
    }
    // The next start has them at the first drawing.
    let again = home(d.path());
    assert!(cover(&again).is_some() && !again.lib.busy());
}

#[test]
fn shelves_open_and_go_up() {
    let d = tempdir().unwrap();
    let text = long_text(3);
    put(
        d.path(),
        &[
            ("Hindi/Stories/a.txt", &text),
            ("Hindi/b.txt", &text),
            ("English/c.txt", &text),
            ("d.txt", &text),
        ],
    );
    fs::create_dir_all(d.path().join("books/Empty")).unwrap();
    let mut app = home(d.path());
    let shelf = |s: &str| Act::Books(books_screen::Act::Shelf(s.into()));
    press(&mut app, |a| *a == Act::Go(Screen::Books));
    assert!(has(&app, &shelf("English")) && has(&app, &shelf("Empty")));
    assert!(has(&app, &Act::Open("d.txt".into())));
    press(&mut app, |a| *a == shelf("Hindi"));
    press(&mut app, |a| *a == shelf("Hindi/Stories"));
    press(&mut app, |a| {
        *a == Act::Books(books_screen::Act::Sort(Sort::Title))
    });
    assert_eq!(app.books.shelf, "Hindi/Stories", "sorting stays inside");
    assert_eq!(State::load(d.path()).sort, Sort::Title);
    press(&mut app, |a| *a == shelf("Hindi"));
    press(&mut app, |a| *a == shelf(""));
    press(&mut app, |a| *a == Act::Open("d.txt".into()));
    assert_eq!(app.rel().as_deref(), Some("d.txt"));
    // A shelf that is gone falls back to the top.
    app.go(Screen::Books).unwrap();
    app.act(shelf("Gone")).unwrap();
    assert_eq!(app.books.shelf, "");
}

#[test]
fn a_held_book_moves_and_goes_with_all_that_is_kept_about_it() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    fs::create_dir_all(d.path().join("books/Shelf")).unwrap();
    let (x1, x2, y) = over_words(&mut app);
    stroke(&mut app, x1, x2, y, 10_000);
    app.toggle_mark().unwrap();
    app.act(Act::Go(Screen::Books)).unwrap();
    let ms = hand_clock(&mut app);
    let at = app
        .base_hits
        .of(&Act::Open("long.txt".into()))
        .unwrap()
        .centre();
    app.on_touch(PHASE_DOWN, 1, at.0, at.1, 0).unwrap();
    ms.set(500);
    app.idle(true).unwrap();
    assert!(app.sheet.is_none());
    ms.set(600);
    app.idle(true).unwrap();
    assert_eq!(app.sheet, Some(Sheet::Book("long.txt".into())));
    app.on_touch(PHASE_UP, 1, at.0, at.1, 700).unwrap();
    assert!(app.sheet.is_some(), "the finger that held does not tap");
    press(&mut app, |a| {
        matches!(a, Act::Books(books_screen::Act::AskMove(_)))
    });
    press(
        &mut app,
        |a| matches!(a, Act::Books(books_screen::Act::MoveTo { shelf, .. }) if shelf == "Shelf"),
    );
    let to = "Shelf/long.txt";
    assert!(d.path().join("books").join(to).exists());
    assert_eq!(app.bubble.as_ref().unwrap().text, "Now on Shelf");
    let state = State::load(d.path());
    assert_eq!(state.bookmarks(to).len(), 1);
    assert!(state.bookmarks("long.txt").is_empty());
    assert_eq!(HighlightStore::count_for(d.path(), to), 1);
    assert_eq!(HighlightStore::count_for(d.path(), "long.txt"), 0);
    // Removed: the file goes, what was kept waits for its return.
    let bytes = fs::read(d.path().join("books").join(to)).unwrap();
    app.act(Act::Books(books_screen::Act::Remove(to.into())))
        .unwrap();
    assert!(!d.path().join("books").join(to).exists());
    assert!(app.lib.index(to).is_none());
    assert_eq!(app.bubble.as_ref().unwrap().text, "Removed");
    let back = "Hindi/again.txt";
    put(d.path(), &[(back, std::str::from_utf8(&bytes).unwrap())]);
    app.act(Act::Go(Screen::Home)).unwrap();
    app.save_now();
    assert_eq!(State::load(d.path()).bookmarks(back).len(), 1);
    assert_eq!(HighlightStore::count_for(d.path(), back), 1);
    assert!(State::load(d.path()).bookmarks(to).is_empty());
    app.say("Here", 1600).unwrap();
    // The bubble goes after its time.
    ms.set(ms.get() + 1600);
    app.idle(true).unwrap();
    assert!(app.bubble.is_none());
}

// ------------------------------------------------------------------ reading

#[test]
fn the_first_book_shows_where_to_tap_once() {
    let d = tempdir().unwrap();
    put(d.path(), &[("long.txt", &long_text(30))]);
    let mut app = app_of(d.path(), State::default(), 1404, 1872);
    app.go(Screen::Home).unwrap();
    app.act(Act::Open("long.txt".into())).unwrap();
    assert!(app.read.tip);
    assert_eq!(last(&app, INK).f[0], 0);
    app.on_tap(900, 900).unwrap();
    let start = place(&app);
    if app.read.tip {
        press(&mut app, |a| matches!(a, Act::Read(_)));
    }
    assert!(!app.read.tip);
    assert_eq!(place(&app), start, "that tap turns nothing");
    assert_eq!(last(&app, INK).f[0], 1);
    app.go(Screen::Home).unwrap();
    app.act(Act::Open("long.txt".into())).unwrap();
    assert!(!app.read.tip);
}

#[test]
fn taps_and_moves_over_a_page() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    let first = place(&app);
    finger(&mut app, 900, 900, 0);
    let second = place(&app);
    assert!(second > first);
    finger(&mut app, 200, 900, 1000);
    assert_eq!(place(&app), first);
    finger(&mut app, 200, 900, 2000);
    assert_eq!(app.bubble.as_ref().unwrap().text, "This is the first page");
    draw_finger(&mut app, (900, 900), (600, 920), 3000);
    assert_eq!(place(&app), second);
    draw_finger(&mut app, (600, 900), (900, 920), 6000);
    assert_eq!(place(&app), first);
    // Top, bottom, and the moves for the tools and Home.
    finger(&mut app, 700, 60, 9000);
    assert_eq!(app.sheet, Some(Sheet::Tools));
    assert_eq!(last(&app, INK).f[0], 0, "no ink under the tools");
    finger(&mut app, 700, 900, 10_000);
    assert_eq!(
        (&app.sheet, place(&app)),
        (&None, first),
        "a tap beside them"
    );
    assert_eq!(last(&app, INK).f[0], 1);
    draw_finger(&mut app, (700, 1700), (700, 1400), 11_000);
    assert_eq!(app.sheet, Some(Sheet::Tools));
    draw_finger(&mut app, (700, 1500), (700, 1800), 14_000);
    assert_eq!(app.sheet, None);
    draw_finger(&mut app, (700, 200), (700, 500), 17_000);
    assert_eq!(app.screen, Screen::Home);
}

#[test]
fn every_sixth_turn_cleans_the_panel() {
    let d = tempdir().unwrap();
    let mut app = reading(d.path(), "long.txt", &long_text(200));
    for turn in 1..=7 {
        confirm(&mut app);
        app.turn(true).unwrap();
        let want = if turn == 6 { MODE_FULL } else { MODE_CONTENT };
        assert_eq!(last(&app, PRESENT).f[5], want, "turn {turn}");
    }
}

#[test]
fn the_last_page_leads_to_the_end_and_back() {
    let d = tempdir().unwrap();
    let mut app = reading(d.path(), "short.txt", &long_text(12));
    for _ in 0..30 {
        if app.screen == Screen::End {
            break;
        }
        app.turn(true).unwrap();
    }
    assert_eq!(app.screen, Screen::End);
    assert!(State::load(d.path()).finished("short.txt"));
    let at = place(&app);
    press(&mut app, |a| *a == Act::Go(Screen::Read));
    assert_eq!((app.screen, place(&app)), (Screen::Read, at));
    app.go(Screen::End).unwrap();
    press(&mut app, |a| matches!(a, Act::Restart(_)));
    assert_eq!(place(&app), (0, (0, 0)));
    assert!(!app.state.finished("short.txt"));
}

#[test]
fn a_highlight_survives_a_new_size_and_a_new_start() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    let ink = last(&app, INK);
    assert_eq!((ink.f[0], ink.f[5]), (1, INK_STYLE_HIGHLIGHTER));
    let b = app.state.set.geometry(app.text().unwrap().lang).text;
    assert!(ink.f[1] <= b.x && ink.f[2] <= b.y && ink.f[3] >= b.w && ink.f[4] >= b.h);
    let (x1, x2, y) = over_words(&mut app);
    stroke(&mut app, x1, x2, y, 10_000);
    assert_eq!(marks(&app), 1);
    assert_eq!(HighlightStore::count_for(d.path(), "long.txt"), 1);
    let band = |app: &Mem| !app.read.bands.is_empty();
    let kept = app.shown.as_ref().unwrap();
    assert!(band(&app) && kept.pixels.contains(&204) && kept.pixels.contains(&0));
    app.act(Act::Menu(Tab::Text)).unwrap();
    press(&mut app, |a| {
        *a == Act::Menus(menus::Act::Set(menus::Set::Size(1)))
    });
    assert_eq!(app.sheet, Some(Sheet::Menu(Tab::Text)), "Text stays open");
    assert_eq!(app.state.set.size, 3);
    assert!(band(&app), "after another size");
    let mut again = app_of(d.path(), State::load(d.path()), 1404, 1872);
    again.start().unwrap();
    press(&mut again, |a| matches!(a, Act::Open(_)));
    assert_eq!(marks(&again), 1);
    assert!(band(&again), "after a new start");
}

#[test]
fn a_slip_of_the_pen_marks_nothing_unless_it_joins() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    confirm(&mut app);
    let (x1, x2, y) = over_words(&mut app);
    app.on_pen(PHASE_DOWN, x1, y, 2000, 10_000).unwrap();
    app.on_pen(PHASE_MOVE, x1 + 10, y, 2000, 10_025).unwrap();
    app.on_pen(PHASE_UP, x1 + 20, y, 0, 10_050).unwrap();
    assert_eq!(marks(&app), 0);
    // Its ink is taken off again, and little else is redrawn.
    let p = last(&app, PRESENT);
    assert!(p.f[1] <= x1 && p.f[1] + p.f[3] >= x1 + 20, "{p:?}");
    assert!(p.f[2] <= y && p.f[2] + p.f[4] >= y && p.f[4] < 100, "{p:?}");
    stroke(&mut app, x1, x2, y, 20_000);
    assert_eq!(marks(&app), 1);
    let end = |app: &Mem| app.text().unwrap().highlights.highlights[0].range().1;
    let before = end(&app);
    app.on_pen(PHASE_DOWN, x2 - 5, y, 2000, 20_300).unwrap();
    app.on_pen(PHASE_UP, x2 + 200, y, 0, 20_350).unwrap();
    assert_eq!(marks(&app), 1, "it joins");
    assert!(end(&app) > before);
}

#[test]
fn a_dot_of_the_pen_is_a_tap_and_ink_stays_on_the_text() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    let first = place(&app);
    stroke(&mut app, 900, 903, 900, 0);
    let second = place(&app);
    assert!(second > first, "a dot turns as a finger does");
    stroke(&mut app, 700, 702, 60, 1000);
    assert_eq!(app.sheet, Some(Sheet::Tools));
    app.shut().unwrap();
    // From the edge of the page into the words.
    let (_, x2, y) = over_words(&mut app);
    stroke(&mut app, 20, x2, y, 3000);
    assert_eq!((marks(&app), place(&app)), (0, second));
}

#[test]
fn the_tools_show_the_four_nearest_bookmarks_without_this_page() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    while app.counting() {
        app.count_idle();
    }
    let n = |app: &Mem| app.text().unwrap().page_numbers().unwrap().0;
    let mut t = 0;
    while n(&app) < 9 {
        if [1, 2, 4, 6, 7].contains(&n(&app)) {
            app.toggle_mark().unwrap();
        }
        app.turn(true).unwrap();
        t += 1;
        assert!(t < 20);
    }
    let near = |app: &mut Mem| -> Vec<String> {
        let l = app.tools_data().near;
        l.into_iter().map(|(_, n)| n).collect()
    };
    assert_eq!(near(&mut app), ["2", "4", "6", "7"]);
    app.turn(false).unwrap();
    app.turn(false).unwrap();
    assert_eq!(n(&app), 7);
    assert_eq!(near(&mut app), ["1", "2", "4", "6"], "7 is this page");
}

#[test]
fn a_worksheet_names_its_pages_and_lists_its_highlights() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    let r = app.pdf().unwrap();
    assert_eq!((app.paper_name(1), r.highlights().len()), ("2".into(), 0));
    draw(&mut app, &[(300, 900), (500, 900)], 0);
    app.act(write(write_screen::Act::AddNow)).unwrap();
    confirm(&mut app);
    app.act(write(write_screen::Act::Tool(
        write_screen::Tool::Highlight,
    )))
    .unwrap();
    draw(&mut app, &[(300, 900), (500, 900)], 100);
    app.act(write(write_screen::Act::Done)).unwrap();
    app.act(write(write_screen::Act::Close)).unwrap();
    assert_eq!(app.tools_data().where_, "Folio PDF fixture, answer 1");
    // Nothing of this is on the disk yet.
    app.open_menu(crate::screens::Tab::Contents).unwrap();
    let names: Vec<_> = app.pages_data().rows.into_iter().map(|t| t.name).collect();
    let all = ["Question 1", "Question 2", "Question 3", "Answer 1"];
    assert_eq!(names, all);
    press(&mut app, |a| {
        *a == Act::Pdf(crate::screens::pdf::Act::Page(0))
    });
    assert_eq!(page_of(&app), 0);
    app.open_menu(crate::screens::Tab::Highlights).unwrap();
    assert_eq!(app.strip_rows().len(), 1);
    press(&mut app, |a| {
        *a == Act::Pdf(crate::screens::pdf::Act::Page(3))
    });
    assert_eq!(page_of(&app), 3, "to the answer page");
}

#[test]
fn undo_takes_a_highlight_back_until_the_next_turn() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    let undo = Act::Read(crate::screens::read::Act::Undo);
    let (x1, x2, y) = over_words(&mut app);
    stroke(&mut app, x1, x2, y, 10_000);
    press(&mut app, |a| *a == undo);
    assert_eq!(marks(&app), 0);
    assert_eq!(HighlightStore::count_for(d.path(), "long.txt"), 0);
    assert!(!has(&app, &undo));
    stroke(&mut app, x1, x2, y, 20_000);
    assert!(has(&app, &undo));
    let at = place(&app);
    app.on_tap(900, 1300).unwrap();
    assert_ne!(place(&app), at, "a tap beside it turns the page");
    assert!(!has(&app, &undo));
    app.turn(false).unwrap();
    // A tap on the words opens the highlight.
    let r = app.read.bands[0].1.centre();
    app.on_tap(r.0, r.1).unwrap();
    assert_eq!(app.sheet, Some(Sheet::Highlight(0)));
    press(&mut app, |a| {
        *a == Act::Menus(menus::Act::RemoveHighlight(0))
    });
    assert_eq!((marks(&app), &app.sheet), (0, &None));
    press(&mut app, |a| *a == undo);
    assert_eq!(marks(&app), 1);
}

#[test]
fn a_highlight_made_while_pages_are_counted_stays() {
    let d = tempdir().unwrap();
    let mut app = reading(d.path(), "big.txt", &long_text(2800));
    assert!(!app.text().unwrap().counting_done());
    let (x1, x2, y) = over_words(&mut app);
    stroke(&mut app, x1, x2, y, 10_000);
    assert_eq!(marks(&app), 1);
    let (r, fonts, set) = app.text_parts().unwrap();
    r.count_all(fonts, &set);
    app.update().unwrap();
    assert_eq!(marks(&app), 1);
    assert!(!app.read.bands.is_empty());
    assert!(app.shown.as_ref().unwrap().pixels.contains(&204));
}

#[test]
fn highlights_are_saved_before_slow_work_with_the_time_of_day() {
    let d = tempdir().unwrap();
    // A mark from before v2: ms since the tablet started.
    let mut old = HighlightStore::default();
    let mark = Highlight::new(0, ((3, 0), (3, 9)), "Paragraph".into(), 99_999_999);
    old.push(mark.clone());
    old.save(d.path(), "long.txt").unwrap();
    let mut app = long_book(d.path());
    let (x1, x2, y) = over_words(&mut app);
    stroke(&mut app, x1, x2, y, 10_000);
    assert_eq!(marks(&app), 2, "old marks are kept");
    let r = app.text().unwrap();
    let made = r.highlights.highlights.iter().map(|h| h.created_ms).max();
    assert!(made.unwrap() > 1_600_000_000_000, "wall clock: {made:?}");
    if let Some(OpenBook::Text(r)) = &mut app.open {
        r.highlights.highlights.push(mark);
    }
    app.save_before_slow();
    assert_eq!(
        HighlightStore::load(d.path(), "long.txt").highlights.len(),
        3
    );
}

#[test]
fn the_ribbon_keeps_a_page_through_a_new_size() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    app.turn(true).unwrap();
    app.turn(true).unwrap();
    finger(&mut app, 1340, 70, 0);
    assert_eq!(app.bubble.as_ref().unwrap().text, "Page bookmarked");
    let mark: Bookmark = app.bookmark_here().unwrap();
    assert_eq!(
        State::load(d.path()).bookmarks("long.txt"),
        std::slice::from_ref(&mark)
    );
    assert!(mark.words.split(' ').count() == 14, "{}", mark.words);
    for size in [7, 0, 2] {
        let now = app.state.set.size;
        app.menu_act(menus::Act::Set(menus::Set::Size(size - i32::from(now))))
            .unwrap();
        assert_eq!(app.bookmark_here().as_ref(), Some(&mark), "size {size}");
    }
    app.turn(false).unwrap();
    assert_eq!(app.bookmark_here(), None);
    // From the list and back.
    let away = place(&app);
    app.open_menu(Tab::Bookmarks).unwrap();
    let to = Act::Menus(menus::Act::ToBookmark(mark.clone()));
    press(&mut app, |a| *a == to);
    assert_eq!((app.bookmark_here(), &app.sheet), (Some(mark), &None));
    app.open_tools().unwrap();
    press(&mut app, |a| *a == Act::Menus(menus::Act::Back));
    assert_eq!(place(&app), away);
    app.turn(true).unwrap();
    app.act(Act::Mark).unwrap();
    assert_eq!(app.bubble.as_ref().unwrap().text, "Bookmark taken out");
    assert!(app.state.bookmarks("long.txt").is_empty());
}

#[test]
fn contents_the_scrub_line_and_the_edge_go_to_places() {
    let d = tempdir().unwrap();
    let mut app = reading(d.path(), "alice.epub", "fixture:alice-epub2.epub");
    while !app.text().unwrap().all_known() {
        app.idle(true).unwrap();
    }
    let start = place(&app);
    app.open_menu(Tab::Contents).unwrap();
    press(&mut app, |a| {
        matches!(a, Act::Menus(menus::Act::GoTo { spine: 1, .. }))
    });
    assert_eq!((app.screen, place(&app).0), (Screen::Read, 1));
    app.jump(start.0, start.1, false).unwrap();
    // A finger along the line: a small page, then the place.
    app.open_tools().unwrap();
    let line = app.sheet_hits.of(&Act::Menus(menus::Act::Scrub)).unwrap();
    let y = line.centre().1;
    app.on_touch(PHASE_DOWN, 1, 200, y, 0).unwrap();
    app.on_touch(PHASE_MOVE, 1, 700, y, 300).unwrap();
    app.on_touch(PHASE_MOVE, 1, 1250, y, 600).unwrap();
    // Moving presents only the knob; the small page is drawn when the
    // finger rests, between messages.
    assert!(app.float.is_none());
    assert_eq!(place(&app), start, "not yet");
    confirm(&mut app);
    std::thread::sleep(Duration::from_millis(150));
    app.idle(true).unwrap();
    assert!(app.float.is_some());
    app.on_touch(PHASE_UP, 1, 1250, y, 1500).unwrap();
    assert!(app.float.is_none() && place(&app) > start);
    assert_eq!(app.sheet, Some(Sheet::Tools), "the tools stay");
    let far = place(&app);
    app.shut().unwrap();
    draw_finger(&mut app, (1380, 1500), (1380, 200), 5000);
    assert!(app.float.is_none() && place(&app) < far);
    assert_eq!(app.sheet, None);
}

#[test]
fn scrub_moves_present_only_the_knob_and_the_lift_one_picture() {
    let d = tempdir().unwrap();
    let mut app = reading(d.path(), "long.txt", &long_text(60));
    confirm(&mut app);
    let ms = hand_clock(&mut app);
    ms.set(10_000);
    let mut p = Panel::of(&app);
    app.open_tools().unwrap();
    confirm(&mut app);
    p.check(&mut app, "the tools");
    let start = place(&app);
    let line = app.sheet_hits.of(&Act::Menus(menus::Act::Scrub)).unwrap();
    let y = line.centre().1;
    let presents = |app: &Mem, from: usize| -> Vec<Msg> {
        app.presenter.link.sent[from..]
            .iter()
            .filter(|m| m.ty == PRESENT)
            .copied()
            .collect()
    };
    app.on_touch(PHASE_DOWN, 1, 200, y, 0).unwrap();
    let from = app.presenter.link.sent.len();
    app.on_touch(PHASE_MOVE, 1, 700, y, 300).unwrap();
    let l = presents(&app, from);
    assert_eq!(l.len(), 1, "one knob step: {l:?}");
    assert_eq!(l[0].f[5], MODE_ANIMATION);
    assert_eq!(l[0].f[3], W, "the strip is the line's width: {l:?}");
    assert!(l[0].f[4] <= 360, "a strip, not the page: {l:?}");
    assert!(app.float.is_none(), "no small page for a moving finger");
    assert_eq!(place(&app), start, "not there yet");
    // Moves while that step is outstanding are noted, not presented;
    // the newest is the one that counts.
    app.on_touch(PHASE_MOVE, 1, 900, y, 600).unwrap();
    app.on_touch(PHASE_MOVE, 1, 1250, y, 900).unwrap();
    assert_eq!(presents(&app, from).len(), 1, "skipped, not queued");
    assert_eq!(
        app.read.at,
        Some(crate::kit::shapes::scrub_share(1250)),
        "the newest move"
    );
    // When that step is answered the knob is presented for the newest
    // share at once — the finger has not rested, and no idle work ran.
    confirm(&mut app);
    let l = presents(&app, from);
    assert_eq!(l.len(), 2, "the noted move, caught up: {l:?}");
    assert_eq!(l[1].f[5], MODE_ANIMATION);
    assert_eq!(
        app.read.knob_at,
        Some(crate::kit::shapes::scrub_share(1250))
    );
    assert!(app.float.is_none(), "still no small page");
    // The finger rests: now the small page is drawn for that share.
    ms.set(10_130);
    app.idle(true).unwrap();
    assert!(app.float.is_some(), "a small page at rest");
    assert_eq!(place(&app), start, "still not there");
    confirm(&mut app);
    // Moving again takes the small page away cleanly, in its own
    // rectangle, before the knob follows to the new share.
    app.on_touch(PHASE_MOVE, 1, 1000, y, 1200).unwrap();
    assert!(app.float.is_none(), "the stale small page is gone");
    let r = crate::screens::read::preview_rect();
    let m = last(&app, PRESENT);
    assert_eq!(
        (m.f[1], m.f[2], m.f[3], m.f[4], m.f[5]),
        (r.x, r.y, r.w, r.h, MODE_UI),
        "its rectangle, clean: {m:?}"
    );
    confirm(&mut app);
    assert_eq!(
        app.read.knob_at,
        Some(crate::kit::shapes::scrub_share(1000)),
        "the knob followed"
    );
    // The lift: exactly one picture, the page and the tools together,
    // clean over the animation steps, with no full clean flash.
    let from = app.presenter.link.sent.len();
    app.on_touch(PHASE_UP, 1, 1250, y, 1500).unwrap();
    let l = presents(&app, from);
    assert_eq!(l.len(), 1, "one picture on the lift: {l:?}");
    assert_eq!(l[0].f[5], MODE_CONTENT, "no full clean for a scrub jump");
    assert_eq!((l[0].f[3], l[0].f[4]), (W, H));
    assert!(app.float.is_none() && place(&app) > start);
    assert_eq!(app.sheet, Some(Sheet::Tools), "the tools stay open");
    // As `open_tools` left them: the sheet's top and hits, ink off.
    assert_eq!(app.sheet_top, 1353, "the tools' top");
    assert!(has(&app, &Act::Menus(menus::Act::Scrub)), "its hits");
    assert_eq!(last(&app, INK).f[0], 0, "no ink under the tools");
    p.check(&mut app, "after the lift");
}

#[test]
fn the_small_page_never_meets_the_knob_strips() {
    // The geometry behind leaving the small page alone while the knob
    // moves (and taking it away cleanly when it would be stale): its
    // rectangle ends above the tools' strip and short of the edge ring.
    let d = tempdir().unwrap();
    let app = long_book(d.path());
    let r = crate::screens::read::preview_rect();
    let strip = app.tools_strip();
    assert!(
        r.bottom() <= strip.y || r.y >= strip.bottom(),
        "small page {r:?} meets the tools strip {strip:?}"
    );
    assert!(
        r.right() <= W - 26,
        "small page {r:?} meets the edge ring's strip"
    );
    // And what `preview` draws is that rectangle.
    let mut c = kit::page();
    assert_eq!(
        crate::screens::read::preview(&mut Fonts::new(), &mut c, &kit::page(), "t", "1"),
        r
    );
}

#[test]
fn a_past_due_step_never_waits_zero() {
    // The run loop's wait (`due_wait`) must never be 0: a due step that
    // idle work has not advanced yet would spin the core at full CPU.
    // Nothing due, and a step outstanding, both wait a whole slice;
    // an already-due resting scrub waits the 1 ms floor, and the idle
    // work it wakes then draws its small page and clears the due.
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    confirm(&mut app);
    let ms = hand_clock(&mut app);
    assert_eq!(app.due_wait(), run::RECV_SLICE, "nothing due");
    app.open_tools().unwrap();
    confirm(&mut app);
    let line = app.sheet_hits.of(&Act::Menus(menus::Act::Scrub)).unwrap();
    let y = line.centre().1;
    app.on_touch(PHASE_DOWN, 1, 200, y, 0).unwrap();
    app.on_touch(PHASE_MOVE, 1, 700, y, 300).unwrap();
    assert!(app.presenter.has_outstanding());
    assert_eq!(app.due_wait(), run::RECV_SLICE, "outstanding");
    confirm(&mut app);
    ms.set(60_000);
    assert_eq!(
        app.due_wait(),
        Duration::from_millis(1),
        "past due: the floor, never zero"
    );
    app.idle(true).unwrap();
    assert!(app.float.is_some(), "the idle work it woke drew the page");
    confirm(&mut app);
    app.on_touch(PHASE_UP, 1, 700, y, 400).unwrap();
    assert_eq!(app.due_wait(), run::RECV_SLICE, "nothing due again");
}

#[test]
fn edge_scrub_preview_moves_and_cancel_leave_one_ring() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    // The page numbers land in the footer when counting finishes;
    // settle them before the panel comparisons.
    while app.counting() {
        app.idle(true).unwrap();
    }
    confirm(&mut app);
    let ms = hand_clock(&mut app);
    ms.set(10_000);
    let mut p = Panel::of(&app);
    p.check(&mut app, "the page");
    let start = place(&app);
    app.on_touch(PHASE_DOWN, 1, 1380, 900, 0).unwrap();
    app.on_touch(PHASE_MOVE, 1, 1380, 500, 300).unwrap();
    confirm(&mut app);
    assert!(app.float.is_none());
    // The finger rests: a small page, and the ring back at the
    // finger's share once the step is answered (not left at the
    // page's place, and not doubled at the next move).
    ms.set(10_130);
    app.idle(true).unwrap();
    assert!(app.float.is_some(), "a small page at rest");
    confirm(&mut app);
    assert_eq!(
        app.read.knob_at,
        Some(crate::kit::shapes::edge_share(500)),
        "the ring at the finger"
    );
    app.on_touch(PHASE_MOVE, 1, 1380, 1200, 600).unwrap();
    assert!(
        app.float.is_none(),
        "moved on: the small page is taken away"
    );
    confirm(&mut app);
    assert_eq!(
        app.read.knob_at,
        Some(crate::kit::shapes::edge_share(1200)),
        "one ring, at the finger"
    );
    app.on_touch(PHASE_CANCEL, 1, 1380, 1200, 900).unwrap();
    assert_eq!(place(&app), start, "a cancel goes nowhere");
    p.check(&mut app, "edge scrub cancelled after a preview");
}

#[test]
fn edge_scrub_cancel_before_preview_restores_the_ring() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    confirm(&mut app);
    let mut p = Panel::of(&app);
    p.check(&mut app, "the page");
    let start = place(&app);
    app.on_touch(PHASE_DOWN, 1, 1380, 900, 0).unwrap();
    app.on_touch(PHASE_MOVE, 1, 1380, 400, 300).unwrap();
    confirm(&mut app);
    assert!(app.float.is_none(), "no preview yet");
    app.on_touch(PHASE_CANCEL, 1, 1380, 400, 600).unwrap();
    assert_eq!(place(&app), start);
    // The ring the first step rubbed out is back on the panel, not
    // only in what the app believes is shown.
    p.check(&mut app, "edge scrub cancelled before a preview");
}

#[test]
fn edge_scrub_from_mid_book_preview_move_and_cancel_leave_one_ring() {
    // From the middle of a book: the page's ring stands between the
    // preview's share and the next move's, so a stale ring there is
    // outside any one step's rectangle and only a full-diff leave
    // (and cancel) keeps the panel to one ring at the finger.
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    while app.counting() {
        app.idle(true).unwrap();
    }
    for _ in 0..30 {
        if app.text().unwrap().fraction_read() >= 0.4 {
            break;
        }
        app.turn(true).unwrap();
    }
    confirm(&mut app);
    let ms = hand_clock(&mut app);
    ms.set(20_000);
    let fraction = app.text().unwrap().fraction_read();
    let home_y = crate::kit::shapes::edge_y(fraction) as usize;
    assert!((800..1000).contains(&home_y), "mid-book ring at {home_y}");
    let mut p = Panel::of(&app);
    p.check(&mut app, "a mid-book page");
    let start = place(&app);
    app.on_touch(PHASE_DOWN, 1, 1380, 900, 0).unwrap();
    app.on_touch(PHASE_MOVE, 1, 1380, 500, 300).unwrap();
    confirm(&mut app);
    ms.set(20_130);
    app.idle(true).unwrap();
    assert!(app.float.is_some(), "a small page at rest");
    confirm(&mut app);
    app.on_touch(PHASE_MOVE, 1, 1380, 1200, 600).unwrap();
    confirm(&mut app);
    copy_presents(&mut app, &mut p.pixels, &mut p.seen);
    let at = |x: usize, y: usize| p.pixels[y * W as usize + x];
    // Black ring-band rows in a window round a place (the leaves at
    // the edge are gray, not black).
    let ring_rows = |cy: usize| (cy - 10..cy + 10).filter(|&y| at(1386, y) == 0).count();
    assert_eq!(ring_rows(home_y), 0, "the page's ring is not standing");
    assert!(ring_rows(1200) > 0, "the finger's ring is standing");
    assert_eq!(ring_rows(500), 0, "the preview's ring is gone");
    app.on_touch(PHASE_CANCEL, 1, 1380, 1200, 900).unwrap();
    assert_eq!(place(&app), start, "a cancel goes nowhere");
    p.check(&mut app, "mid-book edge scrub cancelled");
}

#[test]
fn two_fingers_change_the_text_size_once() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    app.turn(true).unwrap();
    let at = place(&app);
    app.on_touch(PHASE_DOWN, 1, 500, 900, 0).unwrap();
    app.on_touch(PHASE_DOWN, 2, 700, 900, 10).unwrap();
    app.on_touch(PHASE_MOVE, 2, 800, 900, 200).unwrap();
    app.on_touch(PHASE_MOVE, 2, 900, 900, 400).unwrap();
    assert_eq!(app.bubble.as_ref().unwrap().text, "Text size 7 of 8");
    assert_eq!(app.state.set.size, 2, "not before they lift");
    app.on_touch(PHASE_UP, 2, 900, 900, 600).unwrap();
    app.on_touch(PHASE_UP, 1, 500, 900, 650).unwrap();
    assert_eq!(app.state.set.size, 6);
    assert!(app.bubble.is_none());
    let r = app.text().unwrap();
    assert!(r.page_range().0 <= at.1 && r.page_range().1 > at.1);
}

#[test]
fn a_cancelled_text_pinch_keeps_the_size_and_drops_its_bubble() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    app.turn(true).unwrap();
    app.on_touch(PHASE_DOWN, 1, 500, 900, 0).unwrap();
    app.on_touch(PHASE_DOWN, 2, 700, 900, 10).unwrap();
    app.on_touch(PHASE_MOVE, 2, 900, 900, 400).unwrap();
    assert_eq!(app.bubble.as_ref().unwrap().text, "Text size 7 of 8");
    let sent = app.presenter.link.sent.len();
    // The pen took the palm: the size never lands, the bubble goes in
    // the cancel's one redraw.
    app.on_touch(PHASE_CANCEL, 2, 900, 900, 500).unwrap();
    assert_eq!(app.state.set.size, 2);
    assert!(app.read.pinch.is_none());
    assert!(app.bubble.is_none());
    assert!(
        app.presenter.link.sent.len() - sent <= 1,
        "at most one redraw"
    );
}

/// The touch areas as the shell last heard them (TOUCHAREAS messages).
fn touch_areas(app: &Mem) -> Vec<(i32, i32, i32, i32)> {
    let mut out = Vec::new();
    for m in app
        .presenter
        .link
        .sent
        .iter()
        .filter(|m| m.ty == TOUCHAREAS)
    {
        match m.f[0] {
            0 => out.clear(),
            1 => {
                out.clear();
                out.push((m.f[1], m.f[2], m.f[3], m.f[4]));
            }
            2 => out.push((m.f[1], m.f[2], m.f[3], m.f[4])),
            _ => {}
        }
    }
    out
}

fn rect_of(r: &crate::kit::Rect) -> (i32, i32, i32, i32) {
    (r.x, r.y, r.w, r.h)
}

#[test]
fn buttons_inside_the_ink_area_are_touch_areas() {
    let d = tempdir().unwrap();
    let mut app = pdf_app(d.path());
    // Nothing wrote yet: no floating buttons, nothing sent but silence.
    assert!(touch_areas(&app).is_empty());
    // A stroke outside Write mode brings Undo and Writing tools up,
    // inside the full-page ink area: both are named, in hit order.
    stroke(&mut app, 200, 900, 800, 1000);
    let tools = app
        .base_hits
        .of(&Act::Read(screens::read::Act::Write))
        .unwrap();
    let undo = app
        .base_hits
        .of(&Act::Read(screens::read::Act::Undo))
        .unwrap();
    assert_eq!(touch_areas(&app), vec![rect_of(&tools), rect_of(&undo)]);
    // Undo straight after the stroke is the point of the exercise:
    // the named rectangles are the buttons' own.
    assert_eq!(undo, crate::kit::Rect::new(776, 1724, 221, 104));
    // A sheet over the page: ink off, touch areas cleared.
    app.open_tools().unwrap();
    assert!(touch_areas(&app).is_empty(), "no ink under a sheet");
    app.shut().unwrap();
    assert_eq!(touch_areas(&app), vec![rect_of(&tools), rect_of(&undo)]);
    // Zoomed, the small map is a touch area too.
    app.pdf_set(Some(2.0));
    app.update().unwrap();
    confirm(&mut app);
    let map = app.pdf().unwrap().map_area().expect("the map");
    assert!(
        touch_areas(&app).contains(&rect_of(&map)),
        "map {map:?} in {:?}",
        touch_areas(&app)
    );
}

#[test]
fn show_question_is_a_touch_area_in_write_mode() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    assert!(
        touch_areas(&app).is_empty(),
        "the bar alone floats over nothing"
    );
    press(&mut app, |a| *a == write(write_screen::Act::AddPage));
    press(&mut app, |a| *a == write(write_screen::Act::Many(2)));
    press(&mut app, |a| *a == write(write_screen::Act::AtEnd(false)));
    press(&mut app, |a| *a == write(write_screen::Act::AddNow));
    // On the answer page, inside the writing area below the bar.
    let shown = app
        .base_hits
        .of(&Act::Write(write_screen::Act::Split(true)))
        .expect("Show question");
    assert_eq!(shown, crate::kit::Rect::new(1010, 142, 370, 104));
    assert_eq!(touch_areas(&app), vec![rect_of(&shown)]);
}

#[test]
fn a_cancelled_pinch_presents_only_the_zoom_label() {
    let d = tempdir().unwrap();
    let mut app = pdf_app(d.path());
    app.on_touch(PHASE_DOWN, 1, 500, 800, 0).unwrap();
    app.on_touch(PHASE_DOWN, 2, 800, 800, 10).unwrap();
    app.on_touch(PHASE_MOVE, 2, 1100, 800, 100).unwrap();
    assert_eq!(app.bubble.as_ref().unwrap().text, "2\u{d7}");
    confirm(&mut app);
    let from = app.presenter.link.sent.len();
    // The pen took the palm: one PRESENT, the label's own rectangle.
    app.on_touch(PHASE_CANCEL, 2, 1100, 800, 200).unwrap();
    let presents: Vec<&Msg> = app.presenter.link.sent[from..]
        .iter()
        .filter(|m| m.ty == PRESENT)
        .collect();
    assert_eq!(presents.len(), 1, "one redraw: {presents:?}");
    let p = presents[0];
    assert_eq!(
        (p.f[2], p.f[4]),
        (90, 112),
        "the label's y and height: {p:?}"
    );
    assert!(
        p.f[3] > 0 && p.f[3] <= 400 && p.f[1] >= 400,
        "only the label: {p:?}"
    );
    assert_eq!(p.f[5], MODE_CONTENT);
    assert!(app.bubble.is_none());
    assert_eq!(app.pdf().unwrap().zoom(), 1.0, "the zoom never landed");
}

#[test]
fn the_time_with_a_book_counts_but_not_the_pauses() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    let ms = hand_clock(&mut app);
    app.read.since = app.now();
    app.state.book_mut("long.txt").read_ms = 0;
    for at in [20_000, 60_000, 60_000 + 3_600_000] {
        ms.set(at);
        app.turn(true).unwrap();
    }
    assert_eq!(app.state.book_mut("long.txt").read_ms, 60_000 + 180_000);
}

// ---------------------------------------------------------------- all screens

/// A shell that copies each PRESENT out of the frame, as the real one does.
fn copy_presents(app: &mut Mem, panel: &mut [u8], seen: &mut usize) {
    while *seen < app.presenter.link.sent.len() {
        let m = app.presenter.link.sent[*seen];
        *seen += 1;
        if m.ty != PRESENT {
            continue;
        }
        let (x, y, w, h) = (m.f[1], m.f[2], m.f[3], m.f[4]);
        let stride = app.panel.0 as i32;
        let frame = app.presenter.link.frame_mut();
        for row in y..y + h {
            let a = (row * stride + x) as usize;
            panel[a..a + w as usize].copy_from_slice(&frame[a..a + w as usize]);
        }
        app.on_presented(m.f[0]).unwrap();
        app.sweep_on().unwrap();
    }
}

/// A panel beside the app that must always show what the app would draw
/// now from nothing.
struct Panel {
    pixels: Vec<u8>,
    seen: usize,
    checks: usize,
}

impl Panel {
    fn of(app: &Mem) -> Panel {
        let (w, h) = app.panel;
        Panel {
            pixels: vec![255; (w * h) as usize],
            seen: 0,
            checks: 0,
        }
    }
    fn check(&mut self, app: &mut Mem, what: &str) {
        // A sweep is a transient picture: its strips are not the
        // settled page this compares the panel with, and pacing by
        // the clock means copying its steps no longer finishes it.
        // Finish it first (its clean page is copied by the loop below).
        app.finish_sweep().unwrap();
        copy_presents(app, &mut self.pixels, &mut self.seen);
        assert!(!app.presenter.has_outstanding());
        app.draw_base();
        let want = app.compose();
        let (w, h) = app.panel;
        let want = if (w as i32, h as i32) == (W, H) {
            want
        } else {
            fit(&want, w, h)
        };
        let mut have = Canvas::new(w, h);
        have.pixels.copy_from_slice(&self.pixels);
        let bad = diff_rect(&have, &want);
        let mut first = None;
        if let Some((x, y, w, h)) = bad {
            'outer: for yy in y..y + h {
                for xx in x..x + w {
                    let i = (yy * W + xx) as usize;
                    if have.pixels[i] != want.pixels[i] {
                        first = Some((xx, yy, have.pixels[i], want.pixels[i]));
                        break 'outer;
                    }
                }
            }
        }
        assert_eq!(
            bad,
            None,
            "after {what}, {:?}, {:?}, first={first:?} sweeping={} moving={}",
            app.rel(),
            app.sheet,
            app.turns.sweeping(),
            app.is_moving()
        );
        self.checks += 1;
    }
}

/// Presses every button of the screen that `safe` allows, one at a time.
fn acts(app: &Mem) -> Vec<Act> {
    let hits = match app.sheet {
        Some(_) => &app.sheet_hits,
        None => &app.base_hits,
    };
    hits.iter().map(|h| h.act.clone()).collect()
}

#[test]
fn the_panel_always_shows_what_the_app_last_drew() {
    for (w, h) in [(1404, 1872), (700, 900)] {
        let d = tempdir().unwrap();
        put(
            d.path(),
            &[
                ("alice.epub", "fixture:alice-epub2.epub"),
                ("Hindi/hindi.epub", "fixture:hindi-epub3.epub"),
                ("doc.pdf", "fixture:three-page.pdf"),
            ],
        );
        let mut app = app_of(d.path(), seen(), w, h);
        let mut p = Panel::of(&app);
        app.start().unwrap();
        p.check(&mut app, "start");
        for rel in ["alice.epub", "Hindi/hindi.epub", "doc.pdf"] {
            app.go(Screen::Home).unwrap();
            p.check(&mut app, "home");
            app.act(Act::Open(rel.into())).unwrap();
            p.check(&mut app, "open");
            let mut t = 10_000;
            for round in 0..2 {
                if let Some(l) = app.read.lines.get(3).filter(|_| rel != "doc.pdf") {
                    let (x, y) = (l.spans[0].x as i32 + 40, (l.y_top + l.height / 2.0) as i32);
                    stroke(&mut app, x, x + 260, y, t);
                    p.check(&mut app, "stroke");
                    t += 5000;
                    if round == 0 && app.read.undo.is_some() {
                        app.act(Act::Read(crate::screens::read::Act::Undo)).unwrap();
                        p.check(&mut app, "undo");
                    }
                }
                app.idle(true).unwrap();
                p.check(&mut app, "idle");
                app.open_tools().unwrap();
                p.check(&mut app, "tools");
                app.act(Act::Mark).unwrap();
                p.check(&mut app, "ribbon");
                for tab in [
                    Tab::Home,
                    Tab::Contents,
                    Tab::Bookmarks,
                    Tab::Highlights,
                    Tab::Text,
                ] {
                    app.act(Act::Menu(tab)).unwrap();
                    p.check(&mut app, "menu");
                    for _ in 0..12 {
                        app.idle(true).unwrap();
                        // Small pages are shown when all of them are drawn,
                        // and covers at most once a second.
                        if !app.thumbs_wanted() && !app.lib.busy() {
                            p.check(&mut app, "menu, idle");
                        }
                    }
                }
                let sets: Vec<Act> = acts(&app)
                    .into_iter()
                    .filter(|a| {
                        matches!(a, Act::Menus(menus::Act::Set(_) | menus::Act::TextTab(_)))
                    })
                    .collect();
                assert!(sets.len() > 4);
                for a in sets {
                    app.act(a.clone()).unwrap();
                    p.check(&mut app, &format!("{a:?}"));
                }
                app.act(Act::Shut).unwrap();
                p.check(&mut app, "sheet away");
                app.turn(true).unwrap();
                p.check(&mut app, "turn");
            }
        }
        app.act(Act::Read(crate::screens::read::Act::Write))
            .unwrap();
        p.check(&mut app, "write");
        for a in acts(&app) {
            if matches!(
                a,
                Act::Write(write_screen::Act::Tool(_) | write_screen::Act::Pen(_))
            ) {
                app.act(a).unwrap();
                p.check(&mut app, "pen");
            }
        }
        for screen in [Screen::Export, Screen::Books, Screen::Rest, Screen::Home] {
            app.go(screen).unwrap();
            p.check(&mut app, "screen");
            for _ in 0..4 {
                app.idle(true).unwrap();
                p.check(&mut app, "screen, idle");
            }
        }
        assert!(p.checks > 100, "a long session: {}", p.checks);
    }
}

/// Before a page is laid out nobody knows where it ends: a bookmark further
/// on in the chapter is not on it.
#[test]
fn a_bookmark_later_in_the_chapter_puts_no_ribbon_on_this_page() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    for _ in 0..3 {
        app.turn(true).unwrap();
    }
    app.toggle_mark().unwrap();
    let mut p = Panel::of(&app);
    app.jump(0, (0, 0), true).unwrap();
    p.check(&mut app, "a jump back");
    assert!(app.bookmark_here().is_none());
}

/// Every button that is on the screen answers, wherever chance leads, and
/// the panel never shows anything but the current picture.
#[test]
fn any_button_anywhere_answers_and_leaves_no_trace() {
    for seed in 1..=2u64 {
        let d = tempdir().unwrap();
        put(
            d.path(),
            &[
                ("alice.epub", "fixture:alice-epub2.epub"),
                ("Hindi/hindi.epub", "fixture:hindi-epub3.epub"),
                ("School/doc.pdf", "fixture:three-page.pdf"),
                ("long.txt", &long_text(40)),
                ("broken.epub", "junk"),
            ],
        );
        let mut app = app_of(d.path(), seen(), 1404, 1872);
        let ms = hand_clock(&mut app);
        let mut p = Panel::of(&app);
        app.start().unwrap();
        p.check(&mut app, "start");
        let mut n = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut chance = |below: usize| {
            n ^= n << 13;
            n ^= n >> 7;
            n ^= n << 17;
            (n >> 20) as usize % below
        };
        let mut path: Vec<String> = Vec::new();
        for step in 0..250 {
            let hits = match app.sheet {
                Some(_) => app.sheet_hits.clone(),
                None => app.base_hits.clone(),
            };
            let presents = |app: &Mem| {
                let sent = app.presenter.link.sent.iter();
                sent.filter(|m| m.ty == PRESENT).count()
            };
            let before = presents(&app);
            let hits: Vec<_> = hits.iter().filter(|h| h.act != Act::CloseFolio).collect();
            let what = match chance(10) {
                0 if app.screen == Screen::Read => {
                    let (x, y) = (200 + chance(600) as i32, 300 + chance(1200) as i32);
                    stroke(&mut app, x, x + 300, y, 10_000 + 5_000 * step);
                    "a stroke".to_string()
                }
                1 => {
                    app.idle(true).unwrap();
                    "idle".to_string()
                }
                2 if app.screen == Screen::Read && app.sheet.is_none() => {
                    app.on_tap(1250, 900).unwrap();
                    "next page".to_string()
                }
                _ if hits.is_empty() => {
                    app.on_tap(700, 1840).unwrap();
                    "the bottom".to_string()
                }
                _ => {
                    let h = hits[chance(hits.len())];
                    let (x, y) = h.rect.centre();
                    app.on_tap(x, y).unwrap();
                    let what = format!("{:?}", h.act);
                    path.push(what.clone());
                    // Only what is chosen already, or cannot go further, may
                    // stay as it is.
                    let choice = match &h.act {
                        Act::Menus(menus::Act::Set(_) | menus::Act::TextTab(_)) => true,
                        Act::Games(GameAct::Tab(_)) => true,
                        Act::Books(books_screen::Act::Sort(_)) | Act::Export(_) => true,
                        Act::Write(a) => !matches!(
                            a,
                            write_screen::Act::Undo
                                | write_screen::Act::Close
                                | write_screen::Act::AddPage
                                | write_screen::Act::AddNow
                                | write_screen::Act::Split(_)
                        ),
                        _ => false,
                    };
                    assert!(
                        choice || presents(&app) > before,
                        "nothing happened: {:?} {:?} {path:#?}",
                        app.screen,
                        app.sheet
                    );
                    what
                }
            };
            path.push(what);
            let end = path[path.len().saturating_sub(8)..].join(", then ");
            // What comes from the library's thread is shown when all of it is
            // there, at most once a second.
            for _ in 0..2000 {
                copy_presents(&mut app, &mut p.pixels, &mut p.seen);
                let books = app.screen != Screen::Read || app.menu_shows_books();
                if !(books && app.lib.busy() || app.stale || app.thumbs_wanted()) {
                    p.check(&mut app, &end);
                    break;
                }
                ms.set(ms.get() + 100);
                app.idle(true).unwrap();
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert!(p.checks > 200, "{}", p.checks);
        // All of it is there after a new start.
        app.save_now();
        assert_eq!(State::load(d.path()), app.state);
    }
}

// --------------------------------------------------------------------- PDFs

fn strokes(app: &Mem, page: usize) -> usize {
    let r = app.pdf().expect("a PDF");
    r.worksheet().pages()[page].ink.len()
}

fn page_of(app: &Mem) -> usize {
    app.pdf().expect("a PDF").page()
}

#[test]
fn a_pdf_opens_whole_and_the_pen_writes_on_it() {
    let d = tempdir().unwrap();
    let mut app = pdf_app(d.path());
    let r = app.pdf().unwrap();
    assert_eq!((r.page(), r.place_label().as_str()), (0, "page 1 / 3"));
    assert_eq!(r.title, "Folio PDF fixture");
    assert_eq!(
        (last(&app, INK).f[0], last(&app, INK).f[5]),
        (1, INK_STYLE_PEN)
    );
    assert_eq!(last(&app, PRESENT).f[5], MODE_FULL);
    let tools = Act::Read(crate::screens::read::Act::Write);
    assert!(!has(&app, &tools));
    stroke(&mut app, 200, 900, 800, 1000);
    assert_eq!((page_of(&app), strokes(&app, 0)), (0, 1));
    assert!(has(&app, &tools), "Writing tools comes up");
    press(&mut app, |a| {
        *a == Act::Read(crate::screens::read::Act::Undo)
    });
    assert_eq!((strokes(&app, 0), has(&app, &tools)), (0, false));
    app.open_tools().unwrap();
    press(&mut app, |a| {
        *a == Act::Read(crate::screens::read::Act::Write)
    });
    let ink = last(&app, INK);
    assert_eq!((ink.f[0], ink.f[5]), (1, INK_STYLE_PEN));
    assert!(ink.f[2] >= write_screen::BAR, "not over the bar");
    app.act(Act::Write(write_screen::Act::Close)).unwrap();
    let ink = last(&app, INK);
    assert_eq!((ink.f[2], app.screen), (0, Screen::Read), "the whole glass");
}

#[test]
fn a_pdf_turns_zooms_and_comes_back_as_it_was() {
    let d = tempdir().unwrap();
    fs::create_dir_all(d.path().join("books")).unwrap();
    fs::write(d.path().join("books/doc.pdf"), full_pdf(3)).unwrap();
    let mut app = home(d.path());
    app.act(Act::Open("doc.pdf".into())).unwrap();
    app.on_tap(1200, 900).unwrap();
    assert_eq!(page_of(&app), 1);
    app.open_menu(Tab::Text).unwrap();
    let bigger = Act::Menus(menus::Act::Set(menus::Set::Size(1)));
    for _ in 0..3 {
        press(&mut app, |a| *a == bigger);
    }
    app.shut().unwrap();
    assert_eq!(app.pdf().unwrap().zoom(), 2.0);
    let before = app.pdf().unwrap().centre();
    app.on_tap(1200, 900).unwrap();
    assert_ne!(
        app.pdf().unwrap().centre(),
        before,
        "it steps over the page"
    );
    app.save_now();
    let p = State::load(d.path()).place("doc.pdf");
    assert_eq!((p.pdf_zoom, p.spine), (200, 1));
    app.go(Screen::Home).unwrap();
    app.act(Act::Open("doc.pdf".into())).unwrap();
    assert_eq!((app.pdf().unwrap().zoom(), page_of(&app)), (2.0, 1));
}

#[test]
fn a_pinch_in_a_pdf_is_not_disturbed_by_the_pen() {
    let d = tempdir().unwrap();
    let mut app = pdf_app(d.path());
    app.on_touch(PHASE_DOWN, 1, 500, 800, 0).unwrap();
    stroke(&mut app, 600, 1000, 840, 10);
    app.on_touch(PHASE_DOWN, 2, 800, 800, 40).unwrap();
    app.on_pen(PHASE_DOWN, 700, 600, 2000, 50).unwrap();
    app.on_pen(PHASE_UP, 700, 600, 0, 60).unwrap();
    app.on_touch(PHASE_MOVE, 2, 1100, 800, 100).unwrap();
    app.on_touch(PHASE_UP, 2, 1100, 800, 200).unwrap();
    app.on_touch(PHASE_UP, 1, 500, 800, 210).unwrap();
    let r = app.pdf().unwrap();
    assert!(
        (r.zoom() - 2.0).abs() < 0.01 && r.page() == 0,
        "{}",
        r.zoom()
    );
    assert_eq!(app.bubble.as_ref().unwrap().text, "2×");
}

#[test]
fn each_nib_writes_as_wide_as_the_live_line() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    let scale = app.pdf_parts().unwrap().0.panes()[0].at.scale;
    let nibs = crate::pen::PenSizes::default().nibs;
    let mut before = 0;
    for i in 0..3 {
        app.act(write(write_screen::Act::Pen(i))).unwrap();
        draw(&mut app, &[(300, 900), (600, 900)], 100 * i as i32);
        let ink = &app.pdf().unwrap().worksheet().pages()[0].ink;
        let width = ink.last().unwrap().width();
        // The width kept, at this zoom, is the whole-pixel width the
        // shell drew live: the line does not jump as the pen lifts.
        let px = (width * scale).round() as i32;
        assert_eq!(px, crate::ink::pen_glass(nibs, scale)[i], "nib {i}");
        assert!(px > before, "nib {i} is wider than the one before");
        before = px;
    }
}

#[test]
fn a_stroke_lands_on_the_picture_that_was_seen() {
    let d = tempdir().unwrap();
    let mut app = pdf_app(d.path());
    app.start_writing().unwrap();
    confirm(&mut app);
    let whole = app.pdf_parts().unwrap().0.panes()[0];
    // The new zoom is drawn, but the panel does not have it yet.
    app.pdf_set(Some(3.0));
    app.show(MODE_CONTENT).unwrap();
    let near = app.pdf_parts().unwrap().0.panes()[0];
    assert!(near.at.scale > 2.0 * whole.at.scale);
    stroke(&mut app, 300, 600, 800, 1000);
    let bounds = |app: &Mem| {
        let all = &app.pdf().unwrap().worksheet().pages()[0].ink;
        all.last().unwrap().bounds()
    };
    let on = |p: &crate::pdf_reader::Pane, x: f32| (x - p.at.x) / p.at.scale;
    let b = bounds(&app);
    assert!((b[0] - on(&whole, 300.0)).abs() < 3.0, "{b:?}");
    assert!((b[2] - on(&whole, 600.0)).abs() < 3.0, "{b:?}");
    app.draw_base();
    assert_eq!(
        app.compose().pixels,
        app.shown.as_ref().unwrap().pixels,
        "the panel shows it where it is"
    );
    // Once it is seen, the pen writes by it.
    confirm(&mut app);
    stroke(&mut app, 300, 600, 900, 3000);
    let b = bounds(&app);
    assert!((b[0] - on(&near, 300.0)).abs() < 3.0, "{b:?}");
}

#[test]
fn a_dragged_zoomed_pdf_is_shown_once_the_helper_has_drawn_it() {
    let d = tempdir().unwrap();
    put(d.path(), &[("doc.pdf", "fixture:three-page.pdf")]);
    let mut app = home(d.path());
    app.draw_ahead = true;
    app.act(Act::Open("doc.pdf".into())).unwrap();
    app.pdf_set(Some(3.0));
    app.show(MODE_CONTENT).unwrap();
    confirm(&mut app);
    // However slow this machine is.
    let (r, _) = app.pdf_parts().unwrap();
    r.set_move_wait(Duration::from_secs(600));
    let drawn = app.pdf().unwrap().pdf().inline_renders();
    let moving = |app: &Mem| {
        let sent = app.presenter.link.sent.iter();
        sent.filter(|m| m.ty == PRESENT && m.f[5] == MODE_ANIMATION)
            .count()
    };
    let before = moving(&app);
    app.on_touch(PHASE_DOWN, 1, 900, 900, 0).unwrap();
    app.on_touch(PHASE_MOVE, 1, 600, 700, 200).unwrap();
    assert_eq!(moving(&app), before, "not drawn yet, nothing is shown");
    // The finger rests: an idle slice shows the place when it is there.
    let end = Instant::now() + Duration::from_secs(60);
    while moving(&app) == before {
        assert!(Instant::now() < end, "it did not come");
        app.idle(true).unwrap();
        std::thread::sleep(Duration::from_millis(1));
    }
    confirm(&mut app);
    app.idle(true).unwrap();
    assert_eq!(moving(&app), before + 1, "shown once");
    assert_eq!(app.pdf().unwrap().pdf().inline_renders(), drawn);
    app.on_touch(PHASE_UP, 1, 600, 700, 400).unwrap();
}

#[test]
fn the_loop_wakes_sooner_only_while_pages_are_drawn_ahead() {
    let d = tempdir().unwrap();
    put(d.path(), &[("doc.pdf", "fixture:three-page.pdf")]);
    let mut app = home(d.path());
    app.draw_ahead = true;
    app.act(Act::Open("doc.pdf".into())).unwrap();
    confirm(&mut app);
    assert_eq!(app.due_wait(), run::RECV_SLICE, "nothing asked for");
    let pending = |app: &Mem| app.pdf().unwrap().helper_pending();
    app.idle(true).unwrap();
    assert!(pending(&app));
    assert_eq!(app.due_wait(), run::HELPER_SLICE);
    let rest = |app: &mut Mem| {
        let end = Instant::now() + Duration::from_secs(60);
        while pending(app) {
            assert!(Instant::now() < end, "still at work");
            app.idle(true).unwrap();
            confirm(app);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(app.due_wait(), run::RECV_SLICE, "nothing to do");
    };
    rest(&mut app);
    // Away from the page, what is under way is still taken in.
    app.pdf_set(Some(2.0));
    app.show(MODE_CONTENT).unwrap();
    confirm(&mut app);
    app.idle(true).unwrap();
    app.go(Screen::Home).unwrap();
    confirm(&mut app);
    rest(&mut app);
}

#[test]
fn a_message_is_followed_by_the_next_page_being_asked_for() {
    let d = tempdir().unwrap();
    put(d.path(), &[("doc.pdf", "fixture:three-page.pdf")]);
    let mut app = home(d.path());
    app.draw_ahead = true;
    app.act(Act::Open("doc.pdf".into())).unwrap();
    // The panel still has not shown the page.
    assert!(app.presenter.has_outstanding());
    assert!(!app.pdf().unwrap().helper_pending());
    app.presenter.link.push(msg(999, &[]));
    assert_eq!(app.step(), None);
    assert!(app.pdf().unwrap().helper_pending());
}

#[test]
fn the_next_pdf_page_is_drawn_ahead() {
    let d = tempdir().unwrap();
    let mut app = pdf_app(d.path());
    let before = app.pdf().unwrap().cache_len();
    assert!(before >= 1);
    app.presenter.on_presented(1).unwrap();
    app.presenter.on_presented(2).unwrap();
    app.idle(false).unwrap();
    assert_eq!(
        app.pdf().unwrap().cache_len(),
        before,
        "not while a message waits"
    );
    app.idle(true).unwrap();
    assert!(app.pdf().unwrap().cache_len() > before);
}

#[test]
fn pages_of_a_pdf_are_drawn_small_between_messages() {
    let d = tempdir().unwrap();
    let mut app = pdf_app(d.path());
    app.open_menu(Tab::Contents).unwrap();
    let have = |app: &mut Mem| {
        app.pages_data()
            .rows
            .iter()
            .filter(|r| r.image.is_some())
            .count()
    };
    assert_eq!(have(&mut app), 0);
    for _ in 0..3 {
        app.idle(true).unwrap();
    }
    assert_eq!(have(&mut app), 3);
    press(&mut app, |a| {
        *a == Act::Pdf(crate::screens::pdf::Act::Page(2))
    });
    assert_eq!((page_of(&app), &app.sheet), (2, &None));
    app.on_tap(1200, 900).unwrap();
    assert_eq!(app.bubble.as_ref().unwrap().text, "This is the last page");
    app.open_tools().unwrap();
    press(&mut app, |a| *a == Act::Menus(menus::Act::Back));
    assert_eq!(page_of(&app), 0);
}

// ----------------------------------------------------------------- writing

fn write(a: write_screen::Act) -> Act {
    Act::Write(a)
}

/// An app with the writing bar up, on a clock moved by hand.
fn writing(d: &Path) -> (Mem, Rc<Cell<u64>>) {
    let mut app = pdf_app(d);
    let ms = hand_clock(&mut app);
    app.act(Act::Read(crate::screens::read::Act::Write))
        .unwrap();
    assert!(app.write.on);
    confirm(&mut app);
    (app, ms)
}

fn draw(app: &mut Mem, l: &[(i32, i32)], t: i32) {
    let (a, b) = (l[0], l[l.len() - 1]);
    app.on_pen(PHASE_DOWN, a.0, a.1, 2000, t).unwrap();
    for p in &l[1..] {
        app.on_pen(PHASE_MOVE, p.0, p.1, 2000, t + 10).unwrap();
    }
    app.on_pen(PHASE_UP, b.0, b.1, 0, t + 20).unwrap();
    confirm(app);
}

/// What was presented is what a drawing from nothing gives.
fn as_drawn_new(app: &mut Mem) {
    confirm(app);
    let shown = app.shown.clone().unwrap();
    app.draw_base();
    let c = app.compose();
    assert_eq!(super::diff_rect(&shown, &c), None);
}

#[test]
fn a_pen_conf_change_under_a_stroke_updates_the_live_width_at_pen_up() {
    // The stroke is written with the sizes it started with; at pen up
    // the new sizes are read, and the shell's live width (INK) and
    // the bar follow them at once, not at some later present.
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    let before = last(&app, INK).f[6];
    app.on_pen(PHASE_DOWN, 300, 900, 2000, 0).unwrap();
    app.on_pen(PHASE_MOVE, 450, 900, 2000, 10).unwrap();
    let state = d.path().join("state");
    fs::create_dir_all(&state).unwrap();
    fs::write(state.join("pen.conf"), "nib_1_mm = 2.0\n").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(state.join("pen.conf"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() + Duration::from_secs(2))
        .unwrap();
    app.on_pen(PHASE_UP, 600, 900, 0, 20).unwrap();
    assert_eq!(strokes(&app, 0), 1, "the stroke was kept");
    let after = last(&app, INK);
    assert_eq!(after.f[0], 1, "ink on: {after:?}");
    assert!(
        after.f[6] > before,
        "live width followed: {} -> {}",
        before,
        after.f[6]
    );
    // And the bar stands redrawn with the new widths.
    as_drawn_new(&mut app);
}

#[test]
fn sub_pixel_pen_places_are_kept_through_to_the_stroke() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    // The same stroke twice: whole pixels, then the same with a place
    // 0.4 px further right sent in the sub-pixel fields.
    let draw = |app: &mut Mem, off: i32, t: i32| {
        app.on_pen_sub(PHASE_DOWN, 300, 900, 2000, t, 300 * 256 + off, 900 * 256)
            .unwrap();
        app.on_pen_sub(
            PHASE_MOVE,
            400,
            900,
            2000,
            t + 50,
            400 * 256 + off,
            900 * 256,
        )
        .unwrap();
        app.on_pen_sub(PHASE_UP, 500, 900, 0, t + 100, 500 * 256 + off, 900 * 256)
            .unwrap();
        confirm(app);
    };
    draw(&mut app, 0, 0);
    draw(&mut app, 102, 1000); // 102/256 = 0.4 px
    let r = app.pdf().unwrap();
    let w = r.worksheet();
    let ink = &w.pages()[r.page()].ink;
    assert_eq!(ink.len(), 2);
    let drift = ink[1].points()[0].0 - ink[0].points()[0].0;
    assert!(
        (0.2..0.6).contains(&drift),
        "sub-pixel place kept: {drift} units"
    );
    assert_eq!(ink[0].span(), Some((0, 100)));
    assert_eq!(ink[1].span(), Some((1000, 1100)));
}

#[test]
fn a_joined_highlighter_piece_redraws_the_whole_line() {
    // The second piece joins the first and levels the whole sweep
    // again; the redraw must cover the first piece too, or it stays
    // at its old height on the screen (shown != a fresh picture).
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    press(&mut app, |a| {
        *a == write(write_screen::Act::Tool(write_screen::Tool::Highlight))
    });
    draw(&mut app, &[(300, 900), (450, 908), (600, 900)], 0);
    draw(&mut app, &[(618, 914), (750, 920), (880, 914)], 100);
    assert_eq!(strokes(&app, 0), 1, "one joined sweep");
    as_drawn_new(&mut app);
}

#[test]
fn strokes_are_drawn_kept_rubbed_out_and_taken_back() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    assert!(!has(&app, &write(write_screen::Act::Undo)));
    draw(&mut app, &[(300, 900), (400, 950), (500, 900)], 0);
    assert!(has(&app, &write(write_screen::Act::Undo)));
    draw(&mut app, &[(300, 1100), (400, 1150), (500, 1100)], 100);
    let p = last(&app, PRESENT);
    assert!(p.f[3] < 400 && p.f[4] < 200, "only the stroke: {p:?}");
    as_drawn_new(&mut app);
    press(&mut app, |a| {
        *a == write(write_screen::Act::Tool(write_screen::Tool::Highlight))
    });
    draw(&mut app, &[(250, 920), (600, 924)], 200);
    as_drawn_new(&mut app);
    assert_eq!(strokes(&app, 0), 3);
    press(&mut app, |a| {
        *a == write(write_screen::Act::Tool(write_screen::Tool::Eraser))
    });
    assert_eq!(last(&app, INK).f[5], crate::proto::INK_STYLE_ERASER);
    draw(&mut app, &[(400, 1050), (400, 1200)], 300);
    assert_eq!(strokes(&app, 0), 2);
    as_drawn_new(&mut app);
    for left in [3, 2, 1, 0] {
        press(&mut app, |a| *a == write(write_screen::Act::Undo));
        assert_eq!(strokes(&app, 0), left);
        as_drawn_new(&mut app);
    }
    assert!(!has(&app, &write(write_screen::Act::Undo)));
}

#[test]
fn the_kept_line_lies_where_the_live_one_was() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    for pen in 0..3 {
        app.act(write(write_screen::Act::Pen(pen))).unwrap();
        let w = last(&app, INK).f[6];
        let y = 900 + pen as i32 * 100;
        draw(&mut app, &[(300, y), (600, y)], 0);
        let c = app.shown.clone().unwrap();
        let dark: Vec<i32> = (y - 40..y + 40)
            .filter(|&y| c.pixels[(y * 1404 + 450) as usize] < 128)
            .collect();
        // The shell's line: `w` high, from y - w / 2 on.
        let live: Vec<i32> = (y - w / 2..y - w / 2 + w).collect();
        assert_eq!(dark, live, "pen {pen}");
    }
}

#[test]
fn writing_is_on_the_disk_a_second_later_and_there_again() {
    let d = tempdir().unwrap();
    let (mut app, ms) = writing(d.path());
    draw(&mut app, &[(300, 900), (500, 900)], 0);
    draw(&mut app, &[(300, 1000), (500, 1000)], 100);
    ms.set(1100);
    app.idle(true).unwrap();
    // As after a kill: nothing is closed.
    app.saved_for_test();
    let mut again = app_of(d.path(), State::load(d.path()), 1404, 1872);
    again.act(Act::Open("doc.pdf".into())).unwrap();
    assert_eq!(strokes(&again, 0), 2);
    assert!(again.has_writing("doc.pdf"));
}

#[test]
fn answer_pages_come_go_and_take_the_bookmarks_along() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    app.state.add_bookmark(
        "doc.pdf",
        Bookmark {
            spine: 2,
            block: 0,
            ch: 0,
            made_ms: 5,
            words: String::new(),
        },
    );
    press(&mut app, |a| *a == write(write_screen::Act::AddPage));
    press(&mut app, |a| *a == write(write_screen::Act::Many(2)));
    press(&mut app, |a| *a == write(write_screen::Act::AtEnd(false)));
    press(&mut app, |a| *a == write(write_screen::Act::AddNow));
    assert_eq!(app.bubble.as_ref().unwrap().text, "Answer 1 is ready");
    let r = app.pdf().unwrap();
    assert_eq!((r.page(), r.page_count(), app.write.on), (1, 5, true));
    let mark = |app: &Mem| app.state.bookmarks("doc.pdf").remove(0);
    assert_eq!((mark(&app).spine, mark(&app).made_ms), (4, 5));
    // Both halves of the split take ink, each its own page.
    press(&mut app, |a| *a == write(write_screen::Act::Split(true)));
    let sent = &app.presenter.link.sent;
    let inks: Vec<&Msg> = sent.iter().filter(|m| m.ty == INK).collect();
    let two = &inks[inks.len() - 2..];
    assert_eq!((two[0].f[0], two[1].f[0]), (1, 2), "two rectangles");
    draw(&mut app, &[(300, 400), (500, 420)], 0);
    draw(&mut app, &[(300, 1300), (500, 1320)], 100);
    assert_eq!((strokes(&app, 0), strokes(&app, 1)), (1, 1));
    as_drawn_new(&mut app);
    // The page goes and comes back with what was on it.
    press(&mut app, |a| *a == write(write_screen::Act::AddPage));
    press(&mut app, |a| *a == write(write_screen::Act::RemovePage));
    assert_eq!(app.pdf().unwrap().page_count(), 4);
    assert_eq!(mark(&app).spine, 3);
    press(&mut app, |a| *a == write(write_screen::Act::Undo));
    assert_eq!(
        (page_of(&app), strokes(&app, 1), mark(&app).spine),
        (1, 1, 4)
    );
    // Clear writing leaves the file as it came.
    assert_eq!(
        app.writing_counts("doc.pdf").unwrap(),
        "3 question pages and 2 answer pages"
    );
    app.clear_writing("doc.pdf");
    assert_eq!((app.pdf().unwrap().page_count(), mark(&app).spine), (3, 2));
    assert!(!crate::worksheet::Worksheet::exists(d.path(), "doc.pdf"));
}

#[test]
fn writing_goes_with_the_file_and_can_be_cleared_without_opening_it() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    fs::create_dir_all(d.path().join("books/School")).unwrap();
    draw(&mut app, &[(300, 900), (500, 900)], 0);
    app.go(Screen::Home).unwrap();
    app.act(Act::Books(books_screen::Act::MoveTo {
        rel: "doc.pdf".into(),
        shelf: "School".into(),
    }))
    .unwrap();
    assert!(app.open.is_none() && !app.has_writing("doc.pdf"));
    let there = "School/doc.pdf";
    assert_eq!(app.writing_counts(there).unwrap(), "3 question pages");
    assert_eq!(app.where_is(there), "page 1 / 3", "no answer pages");
    app.act(Act::Books(books_screen::Act::Clear(there.into())))
        .unwrap();
    assert!(!app.has_writing(there));
    app.act(Act::Open(there.into())).unwrap();
    assert_eq!(strokes(&app, 0), 0);
}

#[test]
fn writing_waits_for_a_removed_file_and_comes_back_with_it() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    let file = d.path().join("books/doc.pdf");
    let bytes = fs::read(&file).unwrap();
    draw(&mut app, &[(300, 900), (500, 900)], 0);
    app.act(write(write_screen::Act::AddNow)).unwrap();
    confirm(&mut app);
    draw(&mut app, &[(300, 900), (500, 900)], 100);
    assert_eq!(
        app.where_is("doc.pdf"),
        "3 question pages and 1 answer page"
    );
    // Straight from the page: nothing was saved before.
    app.act(Act::Books(books_screen::Act::Remove("doc.pdf".into())))
        .unwrap();
    assert!(!file.exists() && !app.has_writing("doc.pdf"));
    // Another file under the name has none of it.
    fs::write(&file, full_pdf(2)).unwrap();
    app.go(Screen::Home).unwrap();
    app.rescan();
    assert!(!app.has_writing("doc.pdf"));
    // The same file on a shelf gets all of it.
    fs::create_dir_all(d.path().join("books/School")).unwrap();
    fs::write(d.path().join("books/School/again.pdf"), bytes).unwrap();
    app.rescan();
    app.act(Act::Open("School/again.pdf".into())).unwrap();
    assert_eq!(app.pdf().unwrap().page_count(), 4);
    assert_eq!((strokes(&app, 0), strokes(&app, 3)), (1, 1));
}

#[test]
fn writing_that_could_not_be_saved_follows_a_moved_file() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    let dir = d.path().join("state/worksheets");
    let _ = fs::remove_dir_all(&dir);
    fs::write(&dir, "in the way").unwrap();
    draw(&mut app, &[(300, 900), (500, 900)], 0);
    fs::create_dir_all(d.path().join("books/School")).unwrap();
    app.act(Act::Books(books_screen::Act::MoveTo {
        rel: "doc.pdf".into(),
        shelf: "School".into(),
    }))
    .unwrap();
    assert!(!app.has_writing("School/doc.pdf"));
    fs::remove_file(&dir).unwrap();
    app.flush_ink();
    app.act(Act::Open("School/doc.pdf".into())).unwrap();
    assert_eq!(strokes(&app, 0), 1);
}

/// The folder of the worksheets cannot be written; undone by `disk_heals`.
fn disk_fails(d: &Path) -> PathBuf {
    let dir = d.join("state/worksheets");
    let _ = fs::remove_dir_all(&dir);
    fs::write(&dir, "in the way").unwrap();
    dir
}

#[test]
fn writing_that_could_not_be_saved_outlives_other_books() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    put(d.path(), &[("a.txt", "Some words")]);
    let dir = disk_fails(d.path());
    draw(&mut app, &[(300, 900), (500, 900)], 0);
    app.act(Act::Open("a.txt".into())).unwrap();
    // Opened again while the disk still fails: it is on the page.
    app.act(Act::Open("doc.pdf".into())).unwrap();
    assert_eq!(strokes(&app, 0), 1);
    draw(&mut app, &[(300, 600), (500, 600)], 100);
    app.act(Act::Open("a.txt".into())).unwrap();
    fs::remove_file(&dir).unwrap();
    app.act(Act::Open("doc.pdf".into())).unwrap();
    assert_eq!(strokes(&app, 0), 2);
    // A panic takes the book away, not what was written on it.
    let dir = disk_fails(d.path());
    draw(&mut app, &[(300, 300), (500, 300)], 200);
    app.after_panic().unwrap();
    fs::remove_file(&dir).unwrap();
    app.flush_ink();
    let mut again = app_of(d.path(), State::load(d.path()), 1404, 1872);
    again.act(Act::Open("doc.pdf".into())).unwrap();
    assert_eq!(strokes(&again, 0), 3);
}

#[test]
fn highlights_that_could_not_be_saved_outlive_other_books() {
    let d = tempdir().unwrap();
    let mut app = long_book(d.path());
    put(d.path(), &[("a.txt", "Some words")]);
    let dir = d.path().join("state/highlights");
    let _ = fs::remove_dir_all(&dir);
    fs::write(&dir, "in the way").unwrap();
    let (x1, x2, y) = over_words(&mut app);
    stroke(&mut app, x1, x2, y, 0);
    assert_eq!(marks(&app), 1);
    app.act(Act::Open("a.txt".into())).unwrap();
    app.act(Act::Open("long.txt".into())).unwrap();
    assert_eq!(marks(&app), 1);
    app.act(Act::Open("a.txt".into())).unwrap();
    fs::remove_file(&dir).unwrap();
    app.save_marks();
    assert_eq!(
        HighlightStore::load(d.path(), "long.txt").highlights.len(),
        1
    );
}

#[test]
fn unsaved_writing_waits_for_a_removed_file_too() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    let file = d.path().join("books/doc.pdf");
    let bytes = fs::read(&file).unwrap();
    let dir = disk_fails(d.path());
    draw(&mut app, &[(300, 900), (500, 900)], 0);
    app.act(Act::Books(books_screen::Act::Remove("doc.pdf".into())))
        .unwrap();
    fs::write(d.path().join("books/again.pdf"), bytes).unwrap();
    app.rescan();
    fs::remove_file(&dir).unwrap();
    app.flush_ink();
    app.act(Act::Open("again.pdf".into())).unwrap();
    assert_eq!(strokes(&app, 0), 1);
}

#[test]
fn cleared_writing_does_not_come_back_from_a_save_that_failed() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    put(d.path(), &[("a.txt", "Some words")]);
    let dir = disk_fails(d.path());
    draw(&mut app, &[(300, 900), (500, 900)], 0);
    app.act(Act::Open("a.txt".into())).unwrap();
    app.clear_writing("doc.pdf");
    fs::remove_file(&dir).unwrap();
    app.flush_ink();
    assert!(!app.has_writing("doc.pdf"));
}

#[test]
fn a_pdf_page_sweeps_in_but_not_while_writing() {
    let d = tempdir().unwrap();
    let mut app = pdf_app(d.path());
    app.state.set.turn = crate::state::Turn::Sweep;
    let ms = hand_clock(&mut app);
    ms.set(5000);
    confirm(&mut app);
    app.pdf_turn(true).unwrap();
    assert!(app.turns.sweeping());
    for _ in 0..6 {
        if !app.turns.sweeping() {
            break;
        }
        confirm(&mut app);
        ms.set(ms.get() + 160);
        app.sweep_on().unwrap();
    }
    assert!(!app.turns.sweeping(), "the sweep ended");
    assert_eq!(page_of(&app), 1);
    as_drawn_new(&mut app);
    // A page of the book is up when the pen comes.
    app.act(Act::Read(crate::screens::read::Act::Write))
        .unwrap();
    app.act(write(write_screen::Act::Turn(1))).unwrap();
    assert_eq!((page_of(&app), app.turns.sweeping()), (2, false));
}

#[test]
fn a_pdf_scrub_lift_saves_the_place_it_lands_on() {
    // The quiet go to a scrubbed page notes the place; the lift's
    // show must save it sometime after, as `pdf_go` does, or a crash
    // brings back the page before the scrub.
    let d = tempdir().unwrap();
    let mut app = pdf_app(d.path());
    confirm(&mut app);
    let ms = hand_clock(&mut app);
    app.open_tools().unwrap();
    confirm(&mut app);
    let line = app.sheet_hits.of(&Act::Menus(menus::Act::Scrub)).unwrap();
    let y = line.centre().1;
    app.on_touch(PHASE_DOWN, 1, 200, y, 0).unwrap();
    app.on_touch(PHASE_MOVE, 1, 1250, y, 300).unwrap();
    ms.set(10_000);
    app.on_touch(PHASE_UP, 1, 1250, y, 1500).unwrap();
    confirm(&mut app);
    assert_eq!(page_of(&app), 2, "the scrub landed on the last page");
    let p = State::load(d.path()).place("doc.pdf");
    assert_eq!(p.spine, 2, "saved: {p:?}");
}

#[test]
fn the_pen_taps_on_a_page_that_is_read_and_dots_after_a_stroke() {
    let d = tempdir().unwrap();
    let mut app = pdf_app(d.path());
    let ms = hand_clock(&mut app);
    draw(&mut app, &[(1200, 900), (1202, 901)], 0);
    assert_eq!((page_of(&app), strokes(&app, 0)), (1, 0), "a tap turns");
    draw(&mut app, &[(600, 900), (700, 960)], 100);
    ms.set(2000);
    draw(&mut app, &[(1200, 900), (1202, 901)], 200);
    assert_eq!((page_of(&app), strokes(&app, 1)), (1, 2), "a dot");
    ms.set(9000);
    draw(&mut app, &[(1200, 900), (1202, 901)], 300);
    assert_eq!(page_of(&app), 2);
    let tools = Act::Read(crate::screens::read::Act::Write);
    assert!(!has(&app, &tools), "gone with the page");
}

#[test]
fn the_pen_calls_the_tools_at_the_foot_even_with_a_slip_and_after_a_stroke() {
    // Pen taps as they came from the tablet: down and up, 20 to 55 px apart.
    for l in [
        [(531, 1830), (512, 1811)],
        [(618, 1833), (605, 1792)],
        [(647, 1851), (633, 1824)],
        [(603, 1846), (601, 1796)],
    ] {
        let d = tempdir().unwrap();
        let mut app = pdf_app(d.path());
        hand_clock(&mut app);
        // A stroke a moment ago does not make it a dot.
        draw(&mut app, &[(600, 900), (700, 960)], 0);
        assert_eq!(strokes(&app, 0), 1);
        draw(&mut app, &l, 100);
        assert_eq!(
            (app.sheet.clone(), strokes(&app, 0)),
            (Some(Sheet::Tools), 1),
            "{l:?}"
        );
    }
    // A line drawn there is still a line.
    let d = tempdir().unwrap();
    let mut app = pdf_app(d.path());
    draw(&mut app, &[(300, 1800), (600, 1800)], 0);
    assert_eq!((app.sheet.clone(), strokes(&app, 0)), (None, 1));
}

// ------------------------------------------------------------------ Export

/// Idle work until the PDF is made and given out.
fn exported(app: &mut Mem) {
    let until = Instant::now() + Duration::from_secs(20);
    while app.export_busy() || matches!(app.export.data().card, Card::Starting | Card::Waking) {
        confirm(app);
        app.idle(true).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        assert!(Instant::now() < until, "{:?}", app.export.data().card);
    }
}

#[test]
fn export_makes_one_pdf_and_gives_only_that_to_the_phone() {
    let d = tempdir().unwrap();
    let (mut app, ms) = writing(d.path());
    let script = Script::default();
    app.receiver = Box::new(script.clone());
    draw(&mut app, &[(300, 900), (500, 900)], 0);
    app.act(write(write_screen::Act::AddNow)).unwrap();
    press(&mut app, |a| *a == write(write_screen::Act::Done));
    press(&mut app, |a| *a == Act::Go(Screen::Export));
    assert_eq!(app.export.data().pages.len(), 4);
    exported(&mut app);
    assert_eq!(last(&app, crate::proto::ACTIVE).f, [0; 7]);
    let out = script.started()[0].out.clone().expect("a file");
    assert_eq!(out.title, "Folio PDF fixture, answered");
    assert_eq!((out.pages, script.running()), (4, 1));
    assert_eq!(out.path.parent(), Some(&*d.path().join("exported")));
    assert_eq!(folio_pdf::Pdf::open(&out.path).unwrap().page_count(), 4);
    // Other pages: a new file in the place of the first.
    use crate::screens::export::Act as Ex;
    press(&mut app, |a| *a == Act::Export(Ex::AnswersOnly(true)));
    assert_eq!(script.running(), 0, "the old file is not given out");
    exported(&mut app);
    assert_eq!(app.export.file(), Some(&out.path));
    assert_eq!(folio_pdf::Pdf::open(&out.path).unwrap().page_count(), 1);
    assert_eq!(fs::read_dir(d.path().join("exported")).unwrap().count(), 1);
    script.send(Event::Sent);
    app.idle(true).unwrap();
    assert!(app.export.data().sent);
    // Nobody comes for ten minutes.
    ms.set(ms.get() + 600_000);
    app.idle(true).unwrap();
    assert_eq!(script.running(), 0);
    press(&mut app, |a| *a == Act::Export(Ex::Retry));
    exported(&mut app);
    assert_eq!(script.running(), 1);
    press(&mut app, |a| *a == Act::Export(Ex::Back));
    assert_eq!(
        (script.running(), app.screen, app.write.on),
        (0, Screen::Read, true)
    );
}

#[test]
fn export_without_answer_pages_or_wifi_says_so() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    let script = Script::default();
    script.set_wifi(false);
    app.receiver = Box::new(script.clone());
    app.go(Screen::Export).unwrap();
    exported(&mut app);
    assert_eq!(app.export.data().card, crate::screens::add::Card::NoWifi);
    assert!(app.export.file().unwrap().exists(), "for the cable");
    use crate::screens::export::Act as Ex;
    app.act(Act::Export(Ex::AnswersOnly(true))).unwrap();
    assert!(app.export.data().pages.is_empty() && !app.export_busy());
}

// ---------------------------------------------------------------- Add books

/// An app on Add books with a scripted server and a clock moved by hand.
fn add_app(d: &Path) -> (Mem, Script, Rc<Cell<u64>>) {
    fs::create_dir_all(d.join("books/Hindi/Stories")).unwrap();
    put(d, &[("old.txt", &long_text(3))]);
    let mut app = home(d);
    let script = Script::default();
    app.receiver = Box::new(script.clone());
    let ms = hand_clock(&mut app);
    press(&mut app, |a| *a == Act::Go(Screen::Add));
    assert_eq!(script.running(), 0, "Getting ready is shown first");
    app.idle(true).unwrap();
    assert_eq!(script.running(), 1);
    (app, script, ms)
}

fn arrive(d: &Path, script: &Script, id: u64, rel: &str) {
    put(d, &[(rel, "# The Real Title\n\nSome text.\n")]);
    script.send(Event::Arrived {
        id,
        rel: rel.into(),
        shelf: rel.rsplit_once('/').map(|(s, _)| s.to_string()),
    });
}

fn progress(id: u64, percent: u8) -> Event {
    Event::Progress {
        id,
        name: "Heidi".into(),
        percent,
    }
}

#[test]
fn the_server_stops_on_every_way_out() {
    for way in 0..6 {
        let d = tempdir().unwrap();
        let (mut app, script, _) = add_app(d.path());
        assert_eq!(script.started()[0].root, d.path());
        assert_eq!(last(&app, INK).f[0], 0, "no ink here");
        arrive(d.path(), &script, 1, "Hindi/Stories/n.md");
        app.idle(true).unwrap();
        settle(&mut app);
        app.idle(true).unwrap();
        match way {
            0 => press(&mut app, |a| *a == Act::Go(Screen::Home)),
            1 => press(&mut app, |a| *a == Act::Go(Screen::Books)),
            2 => {
                press(&mut app, |a| *a == Act::Open("Hindi/Stories/n.md".into()));
                assert_eq!(app.rel().as_deref(), Some("Hindi/Stories/n.md"));
            }
            3 => app.after_panic().unwrap(),
            4 => {
                app.presenter.link.push(Msg::new(STOP));
                assert_eq!(app.step(), Some(0));
            }
            _ => drop(app),
        }
        assert_eq!(script.running(), 0, "way {way}");
    }
}

#[test]
fn an_arrival_has_its_shelf_at_once_and_soon_its_title() {
    let d = tempdir().unwrap();
    let (mut app, script, _) = add_app(d.path());
    arrive(d.path(), &script, 7, "Hindi/Stories/n.md");
    app.idle(true).unwrap();
    let i = app.lib.index("Hindi/Stories/n.md").expect("listed");
    settle(&mut app);
    assert_eq!(app.lib.face(i, None).title, "The Real Title");
    assert!(!LibMetaCache::load(d.path()).is_empty(), "saved");
    app.go(Screen::Books).unwrap();
    app.act(Act::Books(books_screen::Act::Shelf("Hindi/Stories".into())))
        .unwrap();
    assert_eq!(app.books.on_page(), ["Hindi/Stories/n.md"]);
}

#[test]
fn progress_is_drawn_in_steps_and_once_a_second() {
    let d = tempdir().unwrap();
    let (mut app, script, ms) = add_app(d.path());
    let mut p = Panel::of(&app);
    script.send(progress(1, 0));
    app.idle(true).unwrap();
    p.check(&mut app, "the first row");
    let count = |app: &Mem| {
        app.presenter
            .link
            .sent
            .iter()
            .filter(|m| m.ty == PRESENT)
            .count()
    };
    let before = count(&app);
    for i in 1..=50 {
        script.send(progress(1, i));
        app.idle(true).unwrap();
    }
    assert_eq!(count(&app), before, "all in one moment");
    for (sec, at, drawn) in [(1, 51, 1), (2, 55, 1), (3, 61, 2), (3, 85, 2), (4, 86, 3)] {
        ms.set(sec * 1000);
        script.send(progress(1, at));
        app.idle(true).unwrap();
        assert_eq!(count(&app) - before, drawn, "{at}% at {sec} s");
        p.check(&mut app, "progress");
    }
    let m = last(&app, PRESENT);
    assert_eq!(m.f[5], MODE_UI);
    assert!(m.f[4] < 160, "only its row: {m:?}");
}

#[test]
fn the_shell_hears_of_an_open_server_and_of_nothing_else() {
    let d = tempdir().unwrap();
    let (mut app, script, ms) = add_app(d.path());
    let told = |app: &Mem| {
        let sent = app.presenter.link.sent.iter();
        sent.filter(|m| m.ty == crate::proto::ACTIVE).count()
    };
    assert_eq!(told(&app), 1, "at once");
    for (at, n) in [(29, 1), (30, 2), (31, 2), (60, 3), (599, 4)] {
        ms.set(at * 1000);
        app.idle(true).unwrap();
        assert_eq!(told(&app), n, "at {at} s");
    }
    // Ten quiet minutes close the server; from then the shell may quit.
    for at in [600, 700, 2000] {
        ms.set(at * 1000);
        app.idle(true).unwrap();
        assert_eq!((script.running(), told(&app)), (0, 4), "at {at} s");
    }
    press(&mut app, |a| *a == Act::Go(Screen::Home));
    ms.set(4_000_000);
    app.idle(true).unwrap();
    assert_eq!(told(&app), 4);
}

#[test]
fn ten_quiet_minutes_close_it_and_try_again_starts_it() {
    let d = tempdir().unwrap();
    let (mut app, script, ms) = add_app(d.path());
    let retry = |app: &mut Mem| {
        app.act(Act::Add(crate::screens::add::Act::Retry)).unwrap();
        app.idle(true).unwrap();
    };
    for (at, e) in [(590, Event::Active), (1180, progress(1, 5))] {
        ms.set(at * 1000);
        script.send(e);
        app.idle(true).unwrap();
    }
    ms.set(1_779_000);
    app.idle(true).unwrap();
    assert_eq!(script.running(), 1, "both count as activity");
    ms.set(1_780_000);
    app.idle(true).unwrap();
    assert_eq!((script.running(), app.add.card()), (0, &Card::Closed));
    assert_eq!(app.add.rows(), 0, "the cut file goes");
    press(&mut app, |a| {
        *a == Act::Add(crate::screens::add::Act::Retry)
    });
    app.idle(true).unwrap();
    assert_eq!(script.running(), 1);
    // The server's own reasons.
    for (reason, want) in [
        ("No space left", Card::NoSpace),
        ("Nothing came for 10 minutes", Card::Closed),
        ("It broke.", Card::Failed("It broke.".into())),
    ] {
        script.send(Event::Closed {
            reason: reason.into(),
        });
        app.idle(true).unwrap();
        assert_eq!((script.running(), app.add.card()), (0, &want));
        retry(&mut app);
    }
    script.set_busy(Some("The port is in use."));
    retry(&mut app);
    assert_eq!(app.add.card(), &Card::Failed("The port is in use.".into()));
    script.set_wifi(false);
    retry(&mut app);
    assert_eq!((script.running(), app.add.card()), (0, &Card::NoWifi));
}

/// The same with a fake radio in the given state.
fn wifi_app(d: &Path, on: bool) -> (Mem, Script, Rc<Cell<u64>>, Fake) {
    let mut app = home(d);
    let script = Script::default();
    app.receiver = Box::new(script.clone());
    let radio = Fake::new(Some(on));
    app.wifi = Wifi::new(Arc::new(radio.clone()), d);
    app.wifi.settle();
    let ms = hand_clock(&mut app);
    press(&mut app, |a| *a == Act::Go(Screen::Add));
    app.idle(true).unwrap();
    (app, script, ms, radio)
}

/// The radio answers, then a second passes and the app looks again.
fn second(app: &mut Mem, ms: &Cell<u64>) {
    app.wifi.settle();
    ms.set(ms.get() + 1000);
    app.idle(true).unwrap();
    app.wifi.settle();
}

#[test]
fn add_books_turns_wifi_on_and_off_again() {
    let d = tempdir().unwrap();
    let marker = d.path().join("state/wifi-was-on");
    let (mut app, script, ms, radio) = wifi_app(d.path(), true);
    assert_eq!((app.add.card(), script.running()), (&Card::Waking, 0));
    second(&mut app, &ms);
    assert_eq!((radio.on(), script.running()), (Some(true), 1));
    // Ten quiet minutes.
    ms.set(ms.get() + 600_000);
    app.idle(true).unwrap();
    app.wifi.settle();
    assert_eq!((app.add.card(), radio.on()), (&Card::Closed, Some(false)));
    app.act(Act::Add(crate::screens::add::Act::Retry)).unwrap();
    app.idle(true).unwrap();
    second(&mut app, &ms);
    assert_eq!((radio.on(), script.running()), (Some(true), 1));
    app.go(Screen::Home).unwrap();
    app.wifi.settle();
    assert_eq!((radio.on(), script.running()), (Some(false), 0));
    assert!(marker.exists());
    app.presenter.link.push(Msg::new(STOP));
    assert_eq!(app.step(), Some(0));
    assert_eq!((radio.on(), marker.exists()), (Some(true), false));
}

#[test]
fn add_books_asks_before_it_turns_on_what_the_owner_had_off() {
    let d = tempdir().unwrap();
    let (mut app, script, ms, radio) = wifi_app(d.path(), false);
    assert_eq!(app.add.card(), &Card::WifiOff);
    second(&mut app, &ms);
    assert!(radio.sets().is_empty());
    press(&mut app, |a| {
        *a == Act::Add(crate::screens::add::Act::TurnOnWifi)
    });
    app.idle(true).unwrap();
    second(&mut app, &ms);
    assert_eq!((radio.on(), script.running()), (Some(true), 1));
    app.go(Screen::Home).unwrap();
    app.wifi.settle();
    assert_eq!(radio.on(), Some(false));
}

#[test]
fn no_network_in_half_a_minute_turns_wifi_off() {
    let d = tempdir().unwrap();
    let (mut app, script, ms, radio) = wifi_app(d.path(), true);
    script.set_wifi(false);
    for _ in 0..29 {
        second(&mut app, &ms);
    }
    assert_eq!((app.add.card(), radio.on()), (&Card::Waking, Some(true)));
    second(&mut app, &ms);
    assert_eq!((app.add.card(), radio.on()), (&Card::NoWifi, Some(false)));
    script.set_wifi(true);
    app.act(Act::Add(crate::screens::add::Act::Retry)).unwrap();
    app.idle(true).unwrap();
    second(&mut app, &ms);
    assert_eq!(script.running(), 1);
}

#[test]
fn export_has_wifi_only_while_the_phone_can_fetch() {
    let d = tempdir().unwrap();
    let (mut app, _) = writing(d.path());
    let script = Script::default();
    app.receiver = Box::new(script.clone());
    let radio = Fake::new(Some(true));
    app.wifi = Wifi::new(Arc::new(radio.clone()), d.path());
    app.wifi.settle();
    app.go(Screen::Export).unwrap();
    exported(&mut app);
    assert_eq!((radio.on(), script.running()), (Some(true), 1));
    app.act(Act::Export(crate::screens::export::Act::Back))
        .unwrap();
    app.wifi.settle();
    assert_eq!((radio.on(), script.running()), (Some(false), 0));
}

#[test]
fn the_panel_shows_every_change_of_add_books() {
    let d = tempdir().unwrap();
    let (mut app, script, ms) = add_app(d.path());
    let mut p = Panel::of(&app);
    p.check(&mut app, "start");
    for id in 0..8u64 {
        for percent in [0, 30, 70] {
            ms.set(ms.get() + 2000);
            script.send(progress(id, percent));
            app.idle(true).unwrap();
            p.check(&mut app, "progress");
        }
        if id % 3 == 2 {
            script.send(Event::Refused {
                id,
                name: "x.epub".into(),
                reason: "This file is damaged or locked".into(),
            });
        } else {
            arrive(d.path(), &script, id, &format!("Hindi/Stories/{id}.md"));
        }
        app.idle(true).unwrap();
        p.check(&mut app, "end of a file");
    }
    ms.set(ms.get() + 700_000);
    app.idle(true).unwrap();
    p.check(&mut app, "closed");
}

#[test]
fn a_changed_picture_gives_the_smallest_box() {
    let a = Canvas::new(20, 10);
    let mut b = a.clone();
    assert_eq!(diff_rect(&a, &b), None);
    b.pixels[3 * 20 + 4] = 0;
    b.pixels[7 * 20 + 11] = 0;
    assert_eq!(diff_rect(&a, &b), Some((4, 3, 8, 5)));
    // Every place in a row counts, the ones after the last whole word too.
    for x in 0..20 {
        let mut b = a.clone();
        b.pixels[5 * 20 + x] = 254;
        assert_eq!(diff_rect(&a, &b), Some((x as i32, 5, 1, 1)));
    }
}

#[test]
fn pages_are_not_counted_under_a_finger_or_right_after() {
    let d = tempdir().unwrap();
    let mut app = reading(d.path(), "big.txt", &long_text(2800));
    confirm(&mut app);
    let ms = hand_clock(&mut app);
    ms.set(10_000);
    assert!(app.counting() && app.may_count());
    app.on_touch(PHASE_DOWN, 1, 700, 900, 0).unwrap();
    ms.set(20_000);
    assert!(app.counting() && !app.may_count(), "a finger is down");
    app.on_touch(PHASE_CANCEL, 1, 700, 900, 100).unwrap();
    confirm(&mut app);
    ms.set(20_999);
    assert!(!app.may_count(), "a moment ago");
    assert!(app.due_wait() > Duration::from_millis(1));
    for _ in 0..3 {
        assert_eq!(app.step(), None);
    }
    assert!(app.text().unwrap().book_pages().is_none());
    ms.set(21_000);
    assert!(app.may_count());
    while app.counting() {
        app.idle(true).unwrap();
    }
}

#[test]
fn a_book_left_half_counted_keeps_its_chapters() {
    let d = tempdir().unwrap();
    let mut app = reading(d.path(), "alice.epub", "fixture:alice-epub2.epub");
    let (r, fonts, set) = app.text_parts().unwrap();
    r.count_all(fonts, &set);
    while r.to_keep(&set).is_none() {
        r.count_book_slice(fonts, &set, Duration::from_millis(1));
    }
    assert!(!r.all_counted(), "only part of it");
    app.put_book(None);
    let k = crate::counts::load(d.path(), &app.books_dir(), "alice.epub").expect("kept");
    let kept = k.layouts.last().unwrap().1.clone();
    assert!(kept.iter().any(Option::is_some) && kept.iter().any(Option::is_none));
    app.act(Act::Open("alice.epub".into())).unwrap();
    let r = app.text().unwrap();
    let (_, now) = r.to_keep_all(&app.state.set);
    for (old, new) in kept.iter().zip(&now) {
        assert!(old.is_none() || old == new, "not counted again");
    }
    assert!(app.counting(), "the rest is still to do");
    while app.counting() {
        app.count_idle();
    }
    assert!(app.text().unwrap().page_numbers().is_some());
}

// ------------------------------------------------------------------- games

use crate::games::{self, Game, GameButton, Input, Reply, BOARD};
use crate::screens::games::{Act as GameAct, Card as GameCard};

/// Four in a row, in the group "Together" of the Games page.
fn open_four(app: &mut Mem) {
    let tab = GameAct::Tab(games::Tab::Together);
    press(app, |a| *a == Act::Games(tab));
    press(app, |a| *a == Act::Games(GameAct::Open("four")));
}
use std::cell::RefCell;

/// A game that notes what it is told, and draws a mark at the last place.
struct Trace {
    log: Rc<RefCell<Vec<Input>>>,
    at: (i32, i32),
    panics: bool,
}

impl Game for Trace {
    fn draw(&self, _: &mut Fonts, c: &mut Canvas) {
        c.fill_rect(self.at.0, self.at.1, 40, 40, 0);
    }
    fn input(&mut self, i: Input) -> Reply {
        assert!(!self.panics, "a game that breaks");
        self.log.borrow_mut().push(i);
        match i {
            Input::Tap(x, y) | Input::Down(x, y) | Input::Move(x, y) | Input::Up(x, y) => {
                self.at = (x, y);
                Reply::All
            }
            Input::Cancel => Reply::Same,
        }
    }
    fn buttons(&self) -> Vec<GameButton> {
        Vec::new()
    }
    fn status(&self) -> String {
        "Trace".into()
    }
    fn save(&self) -> serde_json::Value {
        serde_json::json!({"at": [self.at.0, self.at.1]})
    }
}

/// An app on the board of four, how to play closed.
fn playing(d: &Path) -> Mem {
    let mut app = home(d);
    press(&mut app, |a| *a == Act::Go(Screen::Games));
    open_four(&mut app);
    assert_eq!(app.screen, Screen::Play);
    assert_eq!(app.play.card, GameCard::HowTo { first: true });
    press(&mut app, |a| *a == Act::Games(GameAct::Close));
    confirm(&mut app);
    app
}

/// The same with a [`Trace`] in place of the game.
fn traced(d: &Path, panics: bool) -> (Mem, Rc<RefCell<Vec<Input>>>) {
    let mut app = playing(d);
    let log = Rc::new(RefCell::new(Vec::new()));
    app.play.cur.as_mut().unwrap().game = Box::new(Trace {
        log: log.clone(),
        at: (100, 300),
        panics,
    });
    app.show(MODE_CONTENT).unwrap();
    confirm(&mut app);
    (app, log)
}

#[test]
fn the_bar_leads_to_the_games_and_back() {
    let d = tempdir().unwrap();
    let mut app = home(d.path());
    let places: Vec<Screen> = app
        .base_hits
        .iter()
        .filter_map(|h| match h.act {
            Act::Go(s) if h.rect.y > 1700 => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(
        places,
        [Screen::Home, Screen::Books, Screen::Games, Screen::Add]
    );
    press(&mut app, |a| *a == Act::Go(Screen::Games));
    assert_eq!(app.screen, Screen::Games);
    assert_eq!(last(&app, INK).f[0], 0, "no live ink");
    open_four(&mut app);
    assert_eq!(last(&app, INK).f[0], 0);
    press(&mut app, |a| *a == Act::Go(Screen::Games));
    assert_eq!(app.screen, Screen::Games);
    // Not closed, so it comes again.
    open_four(&mut app);
    assert_eq!(app.play.card, GameCard::HowTo { first: true });
}

#[test]
fn a_game_waits_until_it_is_taken_up_again() {
    let d = tempdir().unwrap();
    let mut app = playing(d.path());
    let file = d.path().join("state/games.json");
    finger(&mut app, BOARD.x + 90, 900, 0);
    confirm(&mut app);
    let board = app.base.clone();
    let save = app.play.cur.as_ref().unwrap().game.save();
    // Not written at every tap.
    assert!(!file.exists() || !fs::read_to_string(&file).unwrap().contains("cells"));
    app.go(Screen::Games).unwrap();
    assert!(fs::read_to_string(&file).unwrap().contains("cells"));
    // As after the idle exit: STOP saves, the next start reads.
    drop(app);
    let mut app = home(d.path());
    app.go(Screen::Games).unwrap();
    open_four(&mut app);
    assert_eq!(app.play.card, GameCard::None, "seen before");
    assert_eq!(app.play.cur.as_ref().unwrap().game.save(), save);
    assert!(app.base == board);
}

#[test]
fn a_finished_game_is_counted_once_and_does_not_wait() {
    let d = tempdir().unwrap();
    let mut app = playing(d.path());
    let mut taps = 0;
    while !app.play.cur.as_ref().unwrap().over {
        finger(&mut app, BOARD.x + 90 + (taps % 7) * 177, 900, 0);
        confirm(&mut app);
        taps += 1;
        assert!(taps < 100);
    }
    assert_eq!(last(&app, PRESENT).f[5], MODE_CONTENT, "a clean board");
    finger(&mut app, BOARD.x + 90, 900, 0);
    let r = app.play.store.record("four");
    assert_eq!((r.plays, r.save), (1, None));
    press(&mut app, |a| *a == Act::Games(GameAct::Start(0)));
    assert!(!app.play.cur.as_ref().unwrap().over);
    app.go(Screen::Home).unwrap();
    let back = crate::games::store::Store::load(d.path());
    assert_eq!(back.record("four").plays, 1);
}

#[test]
fn a_thumb_resting_beside_the_board_does_not_deaden_the_buttons() {
    let d = tempdir().unwrap();
    let (mut app, log) = traced(d.path(), false);
    let back = app.base_hits.of(&Act::Go(Screen::Games)).expect("Back");
    app.on_touch(PHASE_DOWN, 1, 20, 900, 0).unwrap();
    app.on_touch(PHASE_DOWN, 2, 400, 900, 10).unwrap();
    app.on_touch(PHASE_UP, 1, 20, 900, 20).unwrap();
    app.on_touch(PHASE_UP, 2, 400, 900, 30).unwrap();
    assert_eq!(*log.borrow(), [Input::Down(400, 900), Input::Tap(400, 900)]);
    // The thumb may also lift last.
    app.on_touch(PHASE_DOWN, 3, 20, 900, 1000).unwrap();
    app.on_touch(PHASE_DOWN, 4, 400, 900, 1010).unwrap();
    app.on_touch(PHASE_UP, 4, 400, 900, 1020).unwrap();
    app.on_touch(PHASE_UP, 3, 20, 900, 1030).unwrap();
    confirm(&mut app);
    let (x, y) = back.centre();
    app.on_touch(PHASE_DOWN, 5, x, y, 2000).unwrap();
    app.on_touch(PHASE_UP, 5, x, y, 2080).unwrap();
    assert_eq!(app.screen, Screen::Games);
}

#[test]
fn the_pen_plays_like_a_finger() {
    let (a, b) = (tempdir().unwrap(), tempdir().unwrap());
    let (mut pen, pen_log) = traced(a.path(), false);
    let (mut touch, touch_log) = traced(b.path(), false);
    let way = [(200, 500), (205, 505), (400, 700), (600, 900)];
    touch
        .on_touch(PHASE_DOWN, 3, way[0].0, way[0].1, 0)
        .unwrap();
    pen.on_pen(PHASE_DOWN, way[0].0, way[0].1, 2000, 0).unwrap();
    for (x, y) in &way[1..] {
        touch.on_touch(PHASE_MOVE, 3, *x, *y, 10).unwrap();
        pen.on_pen(PHASE_MOVE, *x, *y, 2000, 10).unwrap();
    }
    touch.on_touch(PHASE_UP, 3, 600, 900, 20).unwrap();
    pen.on_pen(PHASE_UP, 600, 900, 0, 20).unwrap();
    finger(&mut touch, 300, 400, 100);
    pen.on_pen(PHASE_DOWN, 300, 400, 2000, 100).unwrap();
    pen.on_pen(PHASE_UP, 303, 402, 0, 180).unwrap();
    let want = [
        Input::Down(200, 500),
        Input::Move(400, 700),
        Input::Move(600, 900),
        Input::Up(600, 900),
        Input::Down(300, 400),
        Input::Tap(300, 400),
    ];
    assert_eq!(*pen_log.borrow(), want);
    assert_eq!(*touch_log.borrow(), want);
    assert!(pen.base == touch.base);
    // The pen taps the buttons as well.
    let (x, y) = pen
        .base_hits
        .of(&Act::Games(GameAct::New))
        .unwrap()
        .centre();
    pen.on_pen(PHASE_DOWN, x, y, 2000, 300).unwrap();
    pen.on_pen(PHASE_UP, x, y, 0, 380).unwrap();
    assert_eq!(pen.play.card, GameCard::New);
    // Under a card the board is dead.
    pen.on_pen(PHASE_DOWN, 300, 400, 2000, 500).unwrap();
    pen.on_pen(PHASE_UP, 300, 400, 0, 580).unwrap();
    assert_eq!(pen_log.borrow().len(), want.len());
}

#[test]
fn a_drag_is_drawn_at_most_ten_times_a_second() {
    let d = tempdir().unwrap();
    let (mut app, log) = traced(d.path(), false);
    let ms = hand_clock(&mut app);
    let presents = |app: &Mem| {
        let sent = app.presenter.link.sent.iter();
        sent.filter(|m| m.ty == PRESENT).count()
    };
    app.on_touch(PHASE_DOWN, 1, 200, 500, 0).unwrap();
    confirm(&mut app);
    // A finger moving for one second, a message every 10 ms.
    let before = presents(&app);
    for i in 1..=100 {
        ms.set(i * 10);
        app.on_touch(PHASE_MOVE, 1, 200 + i as i32 * 5, 500, i as i64 * 10)
            .unwrap();
        app.idle(false).unwrap();
        confirm(&mut app);
    }
    let drawn = presents(&app) - before;
    assert!((8..=10).contains(&drawn), "{drawn}");
    let m = last(&app, PRESENT);
    assert_eq!(m.f[5], crate::proto::MODE_UI);
    assert!(m.f[3] < 200 && m.f[4] <= 40, "only what changed: {:?}", m.f);
    assert_eq!(
        log.borrow().len(),
        101 - 4,
        "every move past the first 24 px"
    );
    // Moves that wait for the panel are merged; the lift shows the last one.
    let before = presents(&app);
    for i in 0..5 {
        ms.set(2000 + i * 200);
        app.on_touch(PHASE_MOVE, 1, 300 + i as i32 * 50, 800, 2000)
            .unwrap();
    }
    assert_eq!(presents(&app) - before, 1, "one is out, not answered");
    app.on_touch(PHASE_UP, 1, 500, 800, 3000).unwrap();
    confirm(&mut app);
    assert!(app.shown.as_ref().unwrap() == &app.base);
    assert!(app.play_due().is_none(), "nothing left to do");
}

#[test]
fn a_second_finger_and_a_cancel_do_no_harm() {
    let d = tempdir().unwrap();
    let (mut app, log) = traced(d.path(), false);
    app.on_touch(PHASE_DOWN, 1, 200, 500, 0).unwrap();
    app.on_touch(PHASE_DOWN, 2, 700, 500, 0).unwrap();
    app.on_touch(PHASE_UP, 2, 700, 500, 50).unwrap();
    app.on_touch(PHASE_CANCEL, 1, 200, 500, 60).unwrap();
    assert_eq!(*log.borrow(), [Input::Down(200, 500), Input::Cancel]);
    // Leaving with a finger down tells the game.
    app.on_touch(PHASE_DOWN, 1, 200, 500, 100).unwrap();
    app.go(Screen::Home).unwrap();
    assert_eq!(log.borrow().last(), Some(&Input::Cancel));
}

#[test]
fn a_game_that_panics_ends_on_the_games_page_without_its_save() {
    let d = tempdir().unwrap();
    let (mut app, _) = traced(d.path(), true);
    app.play.store.record_mut("four").save = Some(serde_json::json!({}));
    let link = &mut app.presenter.link;
    link.push(msg(TOUCH, &[PHASE_DOWN, 1, 200, 500, 0]));
    assert_eq!(app.step(), None);
    assert_eq!(app.screen, Screen::Games);
    assert!(matches!(app.sheet, Some(Sheet::Trouble { .. })));
    assert_eq!(app.play.store.record("four").save, None);
    app.go(Screen::Games).unwrap();
    open_four(&mut app);
    assert_eq!(app.screen, Screen::Play);
}

#[test]
fn a_save_the_game_cannot_read_is_dropped() {
    let d = tempdir().unwrap();
    let mut s = crate::games::store::Store::default();
    let r = s.record_mut("four");
    (r.seen, r.level) = (true, 200);
    r.save = Some(serde_json::json!({"cells": "what"}));
    s.save(d.path()).unwrap();
    let mut app = home(d.path());
    app.go(Screen::Games).unwrap();
    open_four(&mut app);
    let cur = app.play.cur.as_ref().unwrap();
    assert_eq!(cur.level, games::four::ENTRY.levels.len() - 1);
    assert_eq!(app.play.store.record("four").save, None);
}

mod sleep;

// ------------------------------------------------------------- newspaper

/// Folio with a newspaper of two pages, a computer that gives `reply`, and a
/// radio in the given state. Page 1 has Refresh in the middle.
fn paper_app(d: &Path, on: bool, reply: Vec<u8>) -> (Mem, Script, Rc<Cell<u64>>, Fake) {
    use crate::paper::tests::computer;
    computer(d, reply, Duration::ZERO);
    std::fs::write(d.join("books/News.pdf"), old_paper()).unwrap();
    let mut app = home(d);
    let script = Script::default();
    app.receiver = Box::new(script.clone());
    let radio = Fake::new(Some(on));
    app.wifi = Wifi::new(Arc::new(radio.clone()), d);
    app.wifi.settle();
    let ms = hand_clock(&mut app);
    app.start_paper();
    (app, script, ms, radio)
}

fn old_paper() -> Vec<u8> {
    let link = "<</Type/Annot/Subtype/Link/Rect[200 300 412 400]/A<</S/URI/URI(folio:refresh)>>>>";
    crate::pdf_reader::full_pdf_with(2, &[link.to_string()])
}

fn new_paper() -> Vec<u8> {
    crate::paper::tests::ok(&crate::pdf_reader::full_pdf(3))
}

/// Seconds pass until the errand is over.
fn errand(app: &mut Mem, ms: &Cell<u64>) {
    for _ in 0..400 {
        if !app.paper.is_going() {
            app.wifi.settle();
            return;
        }
        app.wifi.settle();
        ms.set(ms.get() + 100);
        app.idle(true).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the errand does not end");
}

fn pages(app: &Mem) -> usize {
    app.pdf().unwrap().page_count()
}

#[test]
fn refresh_has_wifi_only_for_the_errand_and_opens_the_new_paper() {
    // Also for an owner who has Wi-Fi off: the tap is the leave.
    for on in [true, false] {
        let d = tempdir().unwrap();
        let (mut app, _, ms, radio) = paper_app(d.path(), on, new_paper());
        app.open_book("News.pdf", false).unwrap();
        assert_eq!((pages(&app), radio.on()), (2, Some(false)));
        app.pdf_effect(crate::pdf_reader::TouchEffect::Refresh)
            .unwrap();
        errand(&mut app, &ms);
        assert!(radio.sets().contains(&true));
        assert_eq!((pages(&app), radio.on()), (3, Some(false)));
        assert_eq!((app.screen, app.pdf().unwrap().page()), (Screen::Read, 0));
        // Once a day is enough.
        let sets = radio.sets().len();
        for _ in 0..5 {
            ms.set(ms.get() + 60_000);
            app.idle(true).unwrap();
            app.wifi.settle();
        }
        assert_eq!(radio.sets().len(), sets);
        app.presenter.link.push(Msg::new(STOP));
        assert_eq!(app.step(), Some(0));
        assert_eq!(radio.on(), Some(on), "as the owner had it");
    }
}

#[test]
fn the_daily_paper_comes_by_itself_only_if_the_owner_has_wifi_on() {
    let d = tempdir().unwrap();
    let (mut app, _, ms, radio) = paper_app(d.path(), true, new_paper());
    app.idle(true).unwrap();
    assert!(app.paper.is_going());
    errand(&mut app, &ms);
    assert_eq!(radio.on(), Some(false));
    app.open_book("News.pdf", false).unwrap();
    assert_eq!(pages(&app), 3);
    // A new start on the same day fetches nothing.
    app.start_paper();
    app.go(Screen::Home).unwrap();
    ms.set(ms.get() + 60_000);
    app.idle(true).unwrap();
    assert!(!app.paper.is_going());

    let d = tempdir().unwrap();
    let (mut app, _, _, radio) = paper_app(d.path(), false, new_paper());
    app.idle(true).unwrap();
    app.wifi.settle();
    assert!(!app.paper.is_going() && radio.sets().is_empty());
}

#[test]
fn no_wifi_leaves_the_old_paper_and_is_not_tried_again_at_once() {
    let d = tempdir().unwrap();
    let (mut app, script, ms, radio) = paper_app(d.path(), true, new_paper());
    script.set_wifi(false);
    app.idle(true).unwrap();
    errand(&mut app, &ms);
    assert_eq!(radio.on(), Some(false));
    let sets = radio.sets().len();
    // Nor after a restart.
    app.start_paper();
    for _ in 0..10 {
        ms.set(ms.get() + 60_000);
        app.idle(true).unwrap();
        app.wifi.settle();
    }
    assert_eq!(radio.sets().len(), sets);
    app.open_book("News.pdf", false).unwrap();
    assert_eq!(pages(&app), 2);
    // A tap tries, and says how it went.
    app.pdf_effect(crate::pdf_reader::TouchEffect::Refresh)
        .unwrap();
    errand(&mut app, &ms);
    assert!(app.bubble.as_ref().unwrap().text.starts_with("No Wi"));
    assert_eq!((pages(&app), radio.on()), (2, Some(false)));
}

#[test]
fn sleep_ends_an_errand_and_the_radio_is_off_first() {
    // While Wi-Fi comes up, and with the errand under way.
    for slices in [0, 3] {
        let d = tempdir().unwrap();
        let (mut app, _, ms, radio) = paper_app(d.path(), true, Vec::new());
        crate::paper::tests::computer(d.path(), new_paper(), Duration::from_secs(1));
        app.start_paper();
        app.idle(true).unwrap();
        for _ in 0..slices {
            second(&mut app, &ms);
        }
        assert!(app.paper.is_going());
        app.sleep(1).unwrap();
        assert!(app.rest.asleep(), "it does not hold off the sleep");
        assert!(!app.paper.is_going());
        assert_eq!(radio.on(), Some(false));
        app.wake_up(3600).unwrap();
        // Awake again, nothing is left behind and Folio goes on.
        ms.set(ms.get() + 60_000);
        app.idle(true).unwrap();
        app.wifi.settle();
        assert_eq!((app.screen, radio.on()), (Screen::Home, Some(false)));
        app.open_book("News.pdf", false).unwrap();
        assert_eq!(pages(&app), 2);
    }
}

#[test]
fn add_books_takes_wifi_over_from_an_errand() {
    let d = tempdir().unwrap();
    let (mut app, script, ms, radio) = paper_app(d.path(), true, new_paper());
    app.idle(true).unwrap();
    assert!(app.paper.is_going());
    app.go(Screen::Add).unwrap();
    app.idle(true).unwrap();
    assert!(!app.paper.is_going());
    second(&mut app, &ms);
    second(&mut app, &ms);
    assert_eq!((radio.on(), script.running()), (Some(true), 1));
    app.go(Screen::Home).unwrap();
    app.wifi.settle();
    assert_eq!((radio.on(), script.running()), (Some(false), 0));
}

#[test]
fn a_tap_on_refresh_does_not_open_add_books_for_an_owner_with_wifi_off() {
    let d = tempdir().unwrap();
    let (mut app, script, ms, radio) = paper_app(d.path(), false, new_paper());
    app.open_book("News.pdf", false).unwrap();
    app.pdf_effect(crate::pdf_reader::TouchEffect::Refresh)
        .unwrap();
    app.go(Screen::Add).unwrap();
    app.idle(true).unwrap();
    second(&mut app, &ms);
    assert_eq!(app.add.card(), &Card::WifiOff);
    assert_eq!((script.running(), radio.on()), (0, Some(false)));
}

#[test]
fn a_paper_that_comes_while_an_old_page_is_read_waits() {
    let d = tempdir().unwrap();
    let (mut app, _, ms, _) = paper_app(d.path(), true, new_paper());
    app.open_book("News.pdf", false).unwrap();
    app.pdf_go(1, true).unwrap();
    app.idle(true).unwrap();
    assert!(app.paper.is_going());
    errand(&mut app, &ms);
    assert_eq!((pages(&app), app.pdf().unwrap().page()), (2, 1));
    // Refresh, or opening it again, shows the new one.
    app.go(Screen::Home).unwrap();
    app.open_book("News.pdf", false).unwrap();
    assert_eq!((pages(&app), app.pdf().unwrap().page()), (3, 0));
}

#[test]
fn the_newspaper_keeps_the_size_it_is_read_in() {
    let front = "<</Type/Annot/Subtype/Link/Rect[200 300 412 400]/A<</S/URI/URI(folio:refresh)>>>>";
    let paper = |pages: usize, fronts: &[usize]| {
        let on: Vec<String> = (0..pages)
            .map(|p| {
                if fronts.contains(&p) {
                    front.into()
                } else {
                    String::new()
                }
            })
            .collect();
        crate::pdf_reader::full_pdf_with(pages, &on)
    };
    let d = tempdir().unwrap();
    let next = crate::paper::tests::ok(&paper(9, &[0, 3, 6]));
    let (mut app, _, ms, _) = paper_app(d.path(), true, next);
    std::fs::write(d.path().join("books/News.pdf"), paper(6, &[0, 2, 4])).unwrap();
    app.open_book("News.pdf", false).unwrap();
    let at = |app: &Mem| (app.pdf().unwrap().page(), app.scrub_current_number());
    assert_eq!(at(&app), (2, "1 of 2".into()), "the middle one at first");
    // A tap on the large A, and a page on.
    app.pdf_go(4, true).unwrap();
    app.pdf_turn(true).unwrap();
    assert_eq!(at(&app), (5, "2 of 2".into()));
    app.pdf_effect(crate::pdf_reader::TouchEffect::Refresh)
        .unwrap();
    errand(&mut app, &ms);
    assert_eq!(at(&app), (6, "1 of 3".into()), "the new one in that size");
    // Also after Folio was away.
    let kept = crate::paper::Kept::load(d.path());
    assert_eq!(kept.size, Some(2));
}

#[test]
fn refresh_in_another_book_or_without_a_computer_does_nothing() {
    let d = tempdir().unwrap();
    let (mut app, _, _, radio) = paper_app(d.path(), true, new_paper());
    std::fs::remove_file(d.path().join("paper.json")).unwrap();
    app.start_paper();
    app.open_book("News.pdf", false).unwrap();
    app.pdf_effect(crate::pdf_reader::TouchEffect::Refresh)
        .unwrap();
    app.idle(true).unwrap();
    app.wifi.settle();
    assert!(!app.paper.is_going() && !radio.sets().contains(&true));
}
