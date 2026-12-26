//! Drawing ahead on a thread of its own. The tablet's cores are slow: looking
//! at a scanned page for its margins takes up to 300 ms and drawing it up to
//! 650 ms, and a tap or a drag must not wait for either when it need not.
//!
//! The thread has its own document over the same file bytes and does one task
//! at a time, taken on only when it has nothing else to do. The caller
//! collects what is finished when it next needs something.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use folio_layout::GrayImage;
use folio_parse::pdf::hayro_syntax::PdfData;
use folio_parse::pdf::PdfDoc;

use crate::margins::{self, PageInk};
use crate::{damaged, draw_key, guard, look, Key};

/// The parsers go deep in damaged files.
const STACK: usize = 8 << 20;

/// One piece of work for the helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Task {
    /// Look at a page for its margins.
    Look(usize),
    /// Draw a rendering; with bolder print when `true`.
    Draw(Key, bool),
    /// The same for a small picture, which is kept apart from the cache.
    Small(Key, bool),
}

/// What became of a task.
pub(crate) enum Done {
    Look(usize, PageInk),
    /// `None`: the page did not render.
    Draw(Key, bool, Option<GrayImage>),
    Small(Key, bool, Option<GrayImage>),
}

#[derive(Default)]
struct Desk {
    /// Waiting to be done.
    todo: Option<Task>,
    /// Being done.
    now: Option<Task>,
    done: Vec<Done>,
    /// Tasks taken on since the start (tests: work settles).
    asked: u64,
    stop: bool,
    /// The thread has ended.
    dead: bool,
}

#[derive(Default)]
struct Shared {
    desk: Mutex<Desk>,
    bell: Condvar,
}

impl Shared {
    fn desk(&self) -> MutexGuard<'_, Desk> {
        self.desk.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, desk: MutexGuard<'a, Desk>) -> MutexGuard<'a, Desk> {
        self.bell.wait(desk).unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) struct Helper {
    shared: Arc<Shared>,
}

impl Helper {
    /// Starts the thread. It runs `prepare` first and then opens the file for
    /// itself. `None`: there is no thread to be had.
    pub(crate) fn start(data: PdfData, prepare: fn()) -> Option<Helper> {
        let shared = Arc::new(Shared::default());
        let sh = Arc::clone(&shared);
        let made = thread::Builder::new()
            .name("pdf".into())
            .stack_size(STACK)
            .spawn(move || work(&sh, data, prepare));
        match made {
            Ok(_) => Some(Helper { shared }),
            Err(e) => {
                eprintln!("folio-pdf: no thread to draw ahead: {e}");
                None
            }
        }
    }

    /// What is finished, without waiting; `true` when no more will come.
    pub(crate) fn take(&self) -> (Vec<Done>, bool) {
        let mut desk = self.shared.desk();
        (std::mem::take(&mut desk.done), desk.dead)
    }

    /// Takes `t` on if there is nothing else to do and nothing to collect, so
    /// that work under way is finished and used.
    pub(crate) fn offer(&self, t: Task) {
        let mut desk = self.shared.desk();
        if desk.now.is_none() && desk.todo.is_none() && desk.done.is_empty() {
            desk.todo = Some(t);
            desk.asked += 1;
            self.shared.bell.notify_all();
        }
    }

    /// The caller needs something now. If the thread is making it
    /// (`making`), waits until that is finished; else, if it is only waiting
    /// to be made (`queued`), gives it up.
    pub(crate) fn claim(&self, making: impl Fn(&Task) -> bool, queued: impl Fn(&Task) -> bool) {
        let mut desk = self.shared.desk();
        if let Some(t) = desk.now.filter(|t| making(t)) {
            while desk.now == Some(t) && !desk.dead {
                desk = self.shared.wait(desk);
            }
        } else if desk.todo.as_ref().is_some_and(queued) {
            desk.todo = None;
        }
    }

    /// Whether a rendering that `fits` is on its way: waiting, being made,
    /// or finished and not collected.
    pub(crate) fn coming(&self, fits: impl Fn(&Key, bool) -> bool) -> bool {
        let desk = self.shared.desk();
        let asked = [desk.todo, desk.now].into_iter().flatten();
        asked
            .filter_map(|t| match t {
                Task::Draw(k, darker) => Some((k, darker)),
                Task::Look(_) | Task::Small(..) => None,
            })
            .chain(desk.done.iter().filter_map(|d| match d {
                Done::Draw(k, darker, Some(_)) => Some((*k, *darker)),
                _ => None,
            }))
            .any(|(k, darker)| fits(&k, darker))
    }

    /// Work under way, or finished and not collected.
    pub(crate) fn pending(&self) -> bool {
        let desk = self.shared.desk();
        desk.now.is_some() || desk.todo.is_some() || !desk.done.is_empty()
    }

    pub(crate) fn busy(&self) -> bool {
        let desk = self.shared.desk();
        desk.now.is_some() || desk.todo.is_some()
    }

    pub(crate) fn asked(&self) -> u64 {
        self.shared.desk().asked
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // The thread ends after the task it has; nobody waits for it.
        self.shared.desk().stop = true;
        self.shared.bell.notify_all();
    }
}

/// Says that the thread has ended, however it did.
struct Gone<'a>(&'a Shared);

impl Drop for Gone<'_> {
    fn drop(&mut self) {
        let mut desk = self.0.desk();
        desk.dead = true;
        desk.now = None;
        desk.todo = None;
        self.0.bell.notify_all();
    }
}

fn work(sh: &Shared, data: PdfData, prepare: fn()) {
    let _gone = Gone(sh);
    prepare();
    let Ok(doc) = guard(|| PdfDoc::open_shared(data).map_err(|_| damaged("not a readable PDF")))
    else {
        return;
    };
    loop {
        let task = {
            let mut desk = sh.desk();
            loop {
                if desk.stop {
                    return;
                }
                if let Some(t) = desk.todo.take() {
                    desk.now = Some(t);
                    break t;
                }
                desk = sh.wait(desk);
            }
        };
        let done = do_task(&doc, task);
        let mut desk = sh.desk();
        desk.now = None;
        desk.done.push(done);
        sh.bell.notify_all();
    }
}

/// Does one task. A page that brings the parser down costs that task only.
fn do_task(doc: &PdfDoc, task: Task) -> Done {
    match task {
        Task::Look(page) => {
            let found = catch_unwind(AssertUnwindSafe(|| {
                #[cfg(test)]
                assert!(page != tests::PANIC_PAGE, "a test's panic");
                look(doc, page)
            }));
            let blank = || margins::read_page(&[], 0, 0, (595.0, 842.0), false);
            Done::Look(page, found.unwrap_or_else(|_| blank()))
        }
        Task::Draw(key, darker) => {
            let image = catch_unwind(AssertUnwindSafe(|| draw_key(doc, &key, darker)));
            Done::Draw(key, darker, image.ok().and_then(Result::ok))
        }
        Task::Small(key, darker) => {
            let image = catch_unwind(AssertUnwindSafe(|| draw_key(doc, &key, darker)));
            Done::Small(key, darker, image.ok().and_then(Result::ok))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use crate::{Margins, Pdf, Placement};

    use super::*;

    /// Looking at this page panics, in tests.
    pub(super) const PANIC_PAGE: usize = usize::MAX;

    /// A Letter PDF whose pages are full of lines. `broken`: a page whose size
    /// is not one a page can have.
    fn lined_pdf(pages: usize, broken: Option<usize>) -> Vec<u8> {
        let mut objects = vec![
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            format!(
                "<</Type/Pages/Count {pages}/Kids[{}]>>",
                (0..pages)
                    .map(|i| format!("{} 0 R ", 3 + 2 * i))
                    .collect::<String>()
            ),
        ];
        for i in 0..pages {
            let bars: String = (0..45)
                .map(|k| {
                    format!(
                        "72 {} {} 7 re f ",
                        60 + k * 15,
                        300 + (k * 37 + i * 11) % 160
                    )
                })
                .collect();
            let size = match broken == Some(i) {
                true => "2000000 2000000",
                false => "612 792",
            };
            objects.push(format!(
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 {size}]/Contents {} 0 R>>",
                4 + 2 * i
            ));
            objects.push(format!(
                "<</Length {}>>stream\n{bars}\nendstream",
                bars.len() + 1
            ));
        }
        let mut out = String::from("%PDF-1.4\n");
        let mut at = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            at.push(out.len());
            out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
        }
        let xref = out.len();
        out += &format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1);
        for a in &at {
            out += &format!("{a:010} 00000 n \n");
        }
        out += &format!(
            "trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n",
            at.len() + 1
        );
        out.into_bytes()
    }

    fn open(pages: usize, broken: Option<usize>) -> Pdf {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let name = format!("folio-pdf-helper-{}-{n}.pdf", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, lined_pdf(pages, broken)).unwrap();
        let pdf = Pdf::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        pdf
    }

    fn helped(pages: usize) -> Pdf {
        let mut pdf = open(pages, None);
        pdf.start_helper(|| {});
        assert!(pdf.has_helper());
        pdf
    }

    fn until(mut what: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !what() {
            assert!(Instant::now() < end, "it did not come");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn idle(pdf: &Pdf) {
        until(|| !pdf.helper_busy());
    }

    /// The thread has the task, or has done it already.
    fn taken(pdf: &Pdf) {
        let sh = &pdf.helper.as_ref().unwrap().shared;
        until(|| sh.desk().todo.is_none());
    }

    const VIEW: (u32, u32) = (702, 936);

    fn at(pdf: &mut Pdf, page: usize, zoom: f32) -> Placement {
        let f = pdf.frame(page, Margins::Printed, VIEW, &[]).unwrap();
        f.place(zoom, 0.3, 0.4, VIEW.0 as f32, VIEW.1 as f32, false)
    }

    fn view(pdf: &mut Pdf, page: usize, zoom: f32) -> Vec<u8> {
        let a = at(pdf, page, zoom);
        pdf.render_placed(page, &a, VIEW.0, VIEW.1).unwrap().pixels
    }

    #[test]
    fn what_the_helper_draws_is_what_is_drawn_inline() {
        let (mut plain, mut pdf) = (open(3, None), helped(3));
        for darker in [false, true] {
            plain.set_darker(darker);
            pdf.set_darker(darker);
            for (page, zoom) in [(0, 1.0), (1, 2.5)] {
                let a = at(&mut plain, page, zoom);
                let room = (VIEW.0 / 4, VIEW.1 / 4);
                assert!(pdf.print_ahead(page, &a, VIEW, room).unwrap());
                idle(&pdf);
                assert!(!pdf.print_ahead(page, &a, VIEW, room).unwrap(), "held");
                assert!(plain.print_ahead(page, &a, VIEW, room).unwrap());
                let before = pdf.inline_renders();
                let (got, want) = (view(&mut pdf, page, zoom), view(&mut plain, page, zoom));
                assert!(got == want, "page {page} at {zoom}, darker {darker}");
                assert_eq!(pdf.inline_renders(), before, "from the helper");
            }
        }
    }

    #[test]
    fn the_margins_found_by_the_helper_are_the_same() {
        let (mut plain, mut pdf) = (open(9, None), helped(9));
        until(|| pdf.survey_ahead());
        assert_eq!(pdf.known_survey(), Some(plain.survey()));
        assert_eq!(pdf.inline_renders(), 0);
        // A page outside the sample.
        let page = (0..9)
            .find(|p| pdf.known_survey().unwrap().seen(*p).is_none())
            .unwrap_or(8);
        pdf.page_ink.remove(&page);
        let sampled = pdf.known_survey().unwrap().seen(page).is_some();
        assert_eq!(pdf.look_ahead(page), !sampled);
        idle(&pdf);
        assert!(!pdf.look_ahead(page), "known");
        let want = plain.frame(page, Margins::Thin, VIEW, &[]).unwrap();
        assert_eq!(pdf.frame(page, Margins::Thin, VIEW, &[]).unwrap(), want);
        assert_eq!(pdf.inline_renders(), 0);
    }

    #[test]
    fn a_print_during_a_draw_gets_the_right_page() {
        let (mut plain, mut pdf) = (open(3, None), helped(3));
        let (want1, want2) = (view(&mut plain, 1, 1.0), view(&mut plain, 2, 1.0));
        let a = at(&mut pdf, 1, 1.0);
        assert!(pdf.print_ahead(1, &a, VIEW, (0, 0)).unwrap());
        taken(&pdf);
        assert!(view(&mut pdf, 1, 1.0) == want1);
        assert_eq!(pdf.inline_renders(), 0, "waited for, not drawn twice");
        // Another page while one is drawn: drawn here and now.
        let a = at(&mut pdf, 0, 2.0);
        assert!(pdf.print_ahead(0, &a, VIEW, VIEW).unwrap());
        taken(&pdf);
        assert!(view(&mut pdf, 2, 1.0) == want2);
        assert_eq!(pdf.inline_renders(), 1);
    }

    #[test]
    fn what_is_only_queued_is_drawn_inline_and_given_up() {
        static GO: AtomicBool = AtomicBool::new(false);
        let (mut plain, mut pdf) = (open(2, None), open(2, None));
        pdf.start_helper(|| {
            let end = Instant::now() + Duration::from_secs(60);
            while !GO.load(Ordering::SeqCst) && Instant::now() < end {
                thread::sleep(Duration::from_millis(1));
            }
        });
        let a = at(&mut pdf, 1, 1.0);
        assert!(pdf.print_ahead(1, &a, VIEW, (0, 0)).unwrap());
        assert!(view(&mut pdf, 1, 1.0) == view(&mut plain, 1, 1.0));
        assert_eq!(pdf.inline_renders(), 1);
        assert!(!pdf.helper_busy(), "given up");
        GO.store(true, Ordering::SeqCst);
    }

    #[test]
    fn a_look_that_is_only_queued_is_made_inline_and_given_up() {
        static GO: AtomicBool = AtomicBool::new(false);
        let (mut plain, mut pdf) = (open(30, None), open(30, None));
        pdf.start_helper(|| {
            let end = Instant::now() + Duration::from_secs(60);
            while !GO.load(Ordering::SeqCst) && Instant::now() < end {
                thread::sleep(Duration::from_millis(1));
            }
        });
        pdf.survey();
        let page = (0..30)
            .find(|p| pdf.known_survey().unwrap().seen(*p).is_none())
            .unwrap();
        assert!(pdf.look_ahead(page));
        let before = pdf.inline_renders();
        let want = plain.frame(page, Margins::Thin, VIEW, &[]).unwrap();
        assert_eq!(pdf.frame(page, Margins::Thin, VIEW, &[]).unwrap(), want);
        assert_eq!(pdf.inline_renders(), before + 1);
        assert!(!pdf.helper_busy(), "given up");
        GO.store(true, Ordering::SeqCst);
    }

    #[test]
    fn a_darker_print_does_not_show_the_old_look() {
        let (mut plain, mut pdf) = (open(2, None), helped(2));
        plain.set_darker(true);
        let a = at(&mut pdf, 1, 1.0);
        assert!(pdf.print_ahead(1, &a, VIEW, (0, 0)).unwrap());
        taken(&pdf);
        pdf.set_darker(true);
        let want = view(&mut plain, 1, 1.0);
        assert!(view(&mut pdf, 1, 1.0) == want, "while it is drawn");
        idle(&pdf);
        pdf.collect();
        assert_eq!(pdf.cache_len(), 1, "the old look is not kept");
        assert!(view(&mut pdf, 1, 1.0) == want);
    }

    #[test]
    fn only_a_rendering_that_holds_the_view_is_coming() {
        let mut pdf = helped(2);
        let a = at(&mut pdf, 0, 2.0);
        assert!(!pdf.is_coming(0, &a, VIEW.0, VIEW.1));
        assert!(pdf.print_ahead(0, &a, VIEW, VIEW).unwrap());
        assert!(pdf.is_coming(0, &a, VIEW.0, VIEW.1));
        assert!(!pdf.is_coming(1, &a, VIEW.0, VIEW.1));
        // Nothing else is taken on beside it.
        let asked = pdf.helper_asked();
        assert!(pdf.print_ahead(1, &a, VIEW, (0, 0)).unwrap());
        assert_eq!(pdf.helper_asked(), asked);
        assert!(!pdf.is_coming(1, &a, VIEW.0, VIEW.1));
    }

    #[test]
    fn a_small_picture_made_ahead_is_the_one_made_here() {
        let (mut plain, mut pdf) = (open(9, None), helped(9));
        for darker in [false, true] {
            pdf.set_darker(darker);
            plain.set_darker(darker);
            assert!(pdf.small_ahead(1, 196, 1568));
            idle(&pdf);
            assert!(pdf.helper_pending(), "not collected");
            assert!(!pdf.small_ahead(1, 196, 1568), "kept");
            assert!(!pdf.helper_pending());
            let before = pdf.inline_renders();
            let want = plain.small(1, 196, 1568).unwrap();
            assert!(pdf.small_kept(1, 196, 1568).unwrap() == want);
            assert_eq!(pdf.inline_renders(), before);
        }
        // Only a few are kept, the latest used.
        for page in 2..9 {
            pdf.small_kept(page, 196, 1568).unwrap();
        }
        assert_eq!(pdf.smalls.len(), crate::MAX_SMALLS);
        assert_eq!(pdf.cache_len(), 0, "apart from the cache");
    }

    #[test]
    fn a_damaged_page_neither_loops_nor_kills_the_helper() {
        let mut pdf = open(3, Some(1));
        pdf.start_helper(|| {});
        let a = at(&mut pdf, 0, 1.0);
        assert!(pdf.print_ahead(1, &a, VIEW, (0, 0)).is_err());
        until(|| !pdf.look_ahead(1));
        // A draw that fails in the thread, and a panic there.
        let key = pdf.key(0, &a, VIEW, (0, 0)).unwrap();
        let gone = Key { page: 99, ..key };
        pdf.helper.as_ref().unwrap().offer(Task::Draw(gone, false));
        idle(&pdf);
        pdf.collect();
        assert!(pdf.failed.contains(&(gone, false)));
        pdf.helper.as_ref().unwrap().offer(Task::Look(PANIC_PAGE));
        idle(&pdf);
        pdf.collect();
        assert!(pdf.has_helper());
        // What failed is not asked for again.
        pdf.failed.push((key, false));
        let asked = pdf.helper_asked();
        assert!(!pdf.print_ahead(0, &a, VIEW, (0, 0)).unwrap());
        assert!(!pdf.is_coming(0, &a, VIEW.0, VIEW.1));
        assert_eq!(pdf.helper_asked(), asked);
        // And the helper still draws.
        let a = at(&mut pdf, 2, 1.0);
        assert!(pdf.print_ahead(2, &a, VIEW, (0, 0)).unwrap());
        idle(&pdf);
        assert!(!pdf.print_ahead(2, &a, VIEW, (0, 0)).unwrap(), "drawn");
        assert_eq!(pdf.cache_len(), 1);
    }

    #[test]
    fn a_helper_that_dies_leaves_the_work_to_the_caller() {
        let (mut plain, mut pdf) = (open(2, None), open(2, None));
        pdf.start_helper(|| panic!("a test's panic"));
        until(|| {
            pdf.collect();
            !pdf.has_helper()
        });
        assert!(view(&mut pdf, 1, 1.0) == view(&mut plain, 1, 1.0));
        let a = at(&mut pdf, 0, 1.0);
        assert!(!pdf.is_coming(0, &a, VIEW.0, VIEW.1));
        assert!(pdf.print_ahead(0, &a, VIEW, (0, 0)).unwrap());
        assert_eq!(pdf.cache_len(), 2);
    }

    #[test]
    fn dropping_a_pdf_with_work_under_way_does_not_hang() {
        let mut pdf = helped(2);
        let a = at(&mut pdf, 0, 2.0);
        assert!(pdf.print_ahead(0, &a, VIEW, VIEW).unwrap());
        taken(&pdf);
        let sh = Arc::clone(&pdf.helper.as_ref().unwrap().shared);
        drop(pdf);
        until(|| sh.desk().dead);
    }

    #[test]
    fn a_reopened_file_has_no_helper() {
        assert!(!helped(1).reopen().unwrap().has_helper());
    }
}
