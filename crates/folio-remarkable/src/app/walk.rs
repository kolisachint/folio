//! Hidden modes for a person to look at: `--screens-out` writes every
//! screen, `--check-books` opens every book.

use std::fs;
use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::time::{Duration, Instant};

use folio_layout::Canvas;

use super::{App, OpenBook};
use crate::kit::{H, W};
use crate::link::MemoryLink;
use crate::proto::{MODE_FULL, PRESENT};
use crate::screens::{books, games, Act, Hit, Screen, Tab};
use crate::state::State;

/// Walks through the app for the first book of each kind (English, Hindi,
/// PDF) and writes every screen as a PNG. State goes to a copy of `root`'s
/// inside `out`, so nothing under `root` changes.
pub fn run_screens(root: &Path, out: &Path) -> i32 {
    match walk_screens(root, out) {
        Ok(n) => {
            println!("wrote {n} screens to {}", out.display());
            0
        }
        Err(e) => {
            eprintln!("folio-remarkable: cannot write screens: {e}");
            1
        }
    }
}

struct Walk<'a> {
    app: App<MemoryLink>,
    out: &'a Path,
    n: usize,
}

impl Walk<'_> {
    fn shot(&mut self, name: &str) -> io::Result<()> {
        settle(&mut self.app)?;
        let Some(c) = self.app.shown.clone() else {
            return Ok(());
        };
        self.n += 1;
        let path = self.out.join(format!("{:02}-{name}.png", self.n));
        save(&c, &path)
    }

    /// Does what a button that is on screen does. False: no such button.
    fn press(&mut self, want: impl Fn(&Hit) -> bool) -> io::Result<bool> {
        let hits = match self.app.sheet {
            Some(_) => &self.app.sheet_hits,
            None => &self.app.base_hits,
        };
        let Some(h) = hits.iter().find(|h| want(h)).cloned() else {
            return Ok(false);
        };
        let (x, y) = h.rect.centre();
        self.app.on_tap(x, y)?;
        Ok(true)
    }

    fn act(&mut self, a: Act, name: &str) -> io::Result<()> {
        self.app.act(a)?;
        self.shot(name)
    }

    fn book(&mut self, rel: &str, kind: &str) -> io::Result<()> {
        self.app.open_book(rel, true)?;
        if self.app.read.tip {
            self.shot("tip")?;
            self.press(|_| true)?;
        }
        self.shot(&format!("{kind}-first"))?;
        for _ in 0..3 {
            self.app.turn(true)?;
        }
        self.app.toggle_mark()?;
        self.app.bubble = None;
        self.app.update()?;
        self.shot(&format!("{kind}-page"))?;
        self.app.open_tools()?;
        self.shot(&format!("{kind}-tools"))?;
        for (tab, name) in [
            (Tab::Home, "home"),
            (Tab::Contents, "contents"),
            (Tab::Bookmarks, "bookmarks"),
            (Tab::Highlights, "highlights"),
            (Tab::Text, "text"),
        ] {
            self.act(Act::Menu(tab), &format!("{kind}-menu-{name}"))?;
        }
        if self.app.pdf().is_some() {
            self.app.shut()?;
            self.app.start_writing()?;
            self.shot(&format!("{kind}-write"))?;
            self.act(
                Act::Write(crate::screens::write::Act::AddPage),
                &format!("{kind}-write-add"),
            )?;
            self.app.go(Screen::Export)?;
            self.shot(&format!("{kind}-export"))?;
        } else {
            self.app.go(Screen::End)?;
            self.shot(&format!("{kind}-end"))?;
        }
        Ok(())
    }
}

/// Runs the idle work until nothing is left of it.
fn settle(app: &mut App<MemoryLink>) -> io::Result<()> {
    for _ in 0..4000 {
        confirm(app)?;
        app.idle(true)?;
        let counting = app.text().is_some_and(|r| !r.all_known());
        if !app.lib.busy() && !app.stale && !counting && !app.thumbs_wanted() && !app.export_busy()
        {
            break;
        }
    }
    confirm(app)
}

/// Answers every PRESENT, as the shell would.
fn confirm(app: &mut App<MemoryLink>) -> io::Result<()> {
    while app.presenter.has_outstanding() {
        let sent = &app.presenter.link.sent;
        let Some(m) = sent.iter().rev().find(|m| m.ty == PRESENT).copied() else {
            break;
        };
        app.presenter.on_presented(m.f[0])?;
    }
    Ok(())
}

fn save(c: &Canvas, path: &Path) -> io::Result<()> {
    let img = image::GrayImage::from_raw(c.width, c.height, c.pixels.clone())
        .ok_or_else(|| io::Error::other("bad canvas"))?;
    img.save(path).map_err(io::Error::other)
}

fn walk_screens(root: &Path, out: &Path) -> io::Result<usize> {
    let copy = out.join("root");
    fs::create_dir_all(copy.join("state"))?;
    let books = copy.join("books");
    if !books.exists() {
        std::os::unix::fs::symlink(fs::canonicalize(root.join("books"))?, &books)?;
    }
    for e in fs::read_dir(root.join("state"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if e.path().is_file() {
            fs::copy(e.path(), copy.join("state").join(e.file_name()))?;
        }
    }
    let state = State::load(&copy);
    let link = MemoryLink::new(W as usize, H as usize);
    let app = App::new(link, &copy, W as u32, H as u32, state);
    let mut w = Walk { app, out, n: 0 };
    w.app.go(Screen::Home)?;
    w.shot("home")?;
    let rels: Vec<String> = w.app.lib.entries.iter().map(|e| e.rel.clone()).collect();
    let pdf = |r: &String| r.to_lowercase().ends_with(".pdf");
    let hindi = |t: &str| folio_layout::fonts::has_devanagari(t);
    let first = |want: &dyn Fn(&crate::library::LibEntry) -> bool| {
        w.app
            .lib
            .entries
            .iter()
            .find(|e| want(e))
            .map(|e| e.rel.clone())
    };
    let english = first(&|e| !pdf(&e.rel) && !hindi(&e.title));
    let in_hindi = first(&|e| !pdf(&e.rel) && hindi(&e.title));
    let a_pdf = first(&|e| pdf(&e.rel));
    for (rel, kind) in [(english, "book"), (in_hindi, "hindi"), (a_pdf, "pdf")] {
        if let Some(rel) = rel {
            w.book(&rel, kind)?;
        }
    }
    w.act(Act::Go(Screen::Home), "home-reading")?;
    w.act(Act::Go(Screen::Games), "games")?;
    for e in crate::games::ready() {
        w.act(Act::Games(games::Act::Open(e.id)), e.id)?;
    }
    w.act(Act::Go(Screen::Books), "books")?;
    if let Some(rel) = rels.first() {
        for (a, name) in [
            (books::Act::Hold(rel.clone()), "book-held"),
            (books::Act::AskMove(rel.clone()), "book-move"),
            (books::Act::AskRemove(rel.clone()), "book-remove"),
        ] {
            w.act(Act::Books(a), name)?;
        }
    }
    w.act(Act::Rest, "rest")?;
    w.app.go(Screen::Closed)?;
    w.shot("closed")?;
    Ok(w.n)
}

/// Opens every book under `root`, turns 15 pages, shows its menus, and
/// prints what went wrong: errors, panics, steps over 2 s, empty pages and
/// letters no font has. Writes one sheet of small pages per book.
pub fn run_check(root: &Path, out: &Path) -> i32 {
    let _ = fs::create_dir_all(out);
    let link = MemoryLink::new(W as usize, H as usize);
    let state = State::default();
    let mut app = App::new(link, root, W as u32, H as u32, state);
    app.state.set.tip_seen = true;
    if app.go(Screen::Home).is_err() {
        return 1;
    }
    let rels: Vec<String> = app.lib.entries.iter().map(|e| e.rel.clone()).collect();
    for (n, rel) in rels.iter().enumerate() {
        let done = catch_unwind(AssertUnwindSafe(|| check_book(&mut app, rel)));
        let pages = match done {
            Ok(Ok(pages)) => pages,
            Ok(Err(e)) => {
                println!("{n:03} ERROR {rel}: {e}");
                continue;
            }
            Err(_) => {
                println!("{n:03} PANIC {rel}");
                continue;
            }
        };
        let name = Path::new(rel).file_stem().unwrap_or_default();
        let name = format!("{n:03} {}.png", name.to_string_lossy());
        if let Err(e) = contact_sheet(&pages).save(out.join(name)) {
            println!("{n:03} {e}");
        }
    }
    println!("checked {} books", rels.len());
    0
}

fn check_book(app: &mut App<MemoryLink>, rel: &str) -> io::Result<Vec<Canvas>> {
    let mut pages = Vec::new();
    let mut note = |app: &mut App<MemoryLink>, what: &str, t: Instant| {
        let took = t.elapsed();
        if took > Duration::from_secs(2) {
            println!("SLOW {rel}: {what} {:.1} s", took.as_secs_f32());
        }
        if let Some(super::Sheet::Trouble { body, .. }) = &app.sheet {
            println!("FAILED {rel}: {what}: {body}");
        }
        let missing: usize = app
            .read
            .lines
            .iter()
            .flat_map(|l| &l.spans)
            .map(|s| app.fonts.missing_glyphs(s.face, s.size, &s.text))
            .sum();
        if missing > 0 {
            println!("BOXES {rel}: {what}: {missing}");
        }
        if let Some(c) = &app.shown {
            let body = (c.width * 60) as usize..(c.width * 1700) as usize;
            if !c.pixels[body].iter().any(|&v| v < 200) {
                println!("EMPTY {rel}: {what}");
            }
            pages.push(c.clone());
        }
        let _ = confirm(app);
    };
    let t = Instant::now();
    app.open_book(rel, true)?;
    note(app, "open", t);
    if app.sheet.is_some() {
        return Ok(pages);
    }
    for i in 0..15 {
        let t = Instant::now();
        app.turn(true)?;
        if app.screen != Screen::Read {
            break;
        }
        note(app, &format!("turn {i}"), t);
    }
    if app.screen == Screen::Read {
        for tab in [Tab::Contents, Tab::Bookmarks] {
            let t = Instant::now();
            app.open_menu(tab)?;
            note(app, "menu", t);
        }
    }
    // Every chapter, laid out from its first page.
    if let Some(OpenBook::Text(r)) = &mut app.open {
        for m in 0..r.book.spine_len() {
            if let Err(e) = r.book.chapter_safe(m) {
                println!("CHAPTER {rel}: {m}: {e}");
            }
        }
    }
    let t = Instant::now();
    app.show(MODE_FULL)?;
    note(app, "show", t);
    Ok(pages)
}

/// Pages side by side, a quarter of their size.
fn contact_sheet(pages: &[Canvas]) -> image::GrayImage {
    let (w, h) = (W as u32 / 4, H as u32 / 4);
    let across = 6;
    let rows = (pages.len() as u32).div_ceil(across).max(1);
    let mut out =
        image::GrayImage::from_pixel(across * (w + 8), rows * (h + 8), image::Luma([160]));
    for (i, p) in pages.iter().enumerate() {
        let small = super::fit(p, w, h);
        let (x, y) = (i as u32 % across * (w + 8), i as u32 / across * (h + 8));
        if let Some(g) = image::GrayImage::from_raw(w, h, small.pixels) {
            image::imageops::replace(&mut out, &g, i64::from(x), i64::from(y));
        }
    }
    out
}
