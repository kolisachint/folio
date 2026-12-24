//! The slow work of the library, on a thread of its own: opening a book
//! for its title and length, and making its covers. A tap never waits for
//! it. The app asks with [`Librarian::ask`] and collects with
//! [`Librarian::take`] between messages.
//!
//! One book is worked on at a time, and it is opened once for all that is
//! wanted of it. What was asked before and not begun is given up when the
//! next question comes, so nothing goes on for a screen that is left.

use std::collections::{HashSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use folio_layout::GrayImage;

use crate::art::store::{self, Found, Size, Stamp};
use crate::book::Book;
use crate::libmeta::LibMeta;
use crate::library;

/// What is wanted of one book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub rel: String,
    /// Its title, author and length.
    pub meta: bool,
    pub covers: Vec<Size>,
    /// Nobody waits for it: only the disk is filled, so that a screen
    /// opened later is complete at once.
    pub ahead: bool,
}

/// What became of a job.
#[derive(Debug)]
pub struct Done {
    pub rel: String,
    pub meta: Option<LibMeta>,
    /// `None`: the book has no picture.
    pub covers: Vec<(Size, Option<GrayImage>)>,
}

#[derive(Default)]
struct Desk {
    todo: VecDeque<Job>,
    /// The job being done, unless it is one ahead.
    now: Option<Job>,
    done: Vec<Done>,
    /// Done ahead since Folio started; not looked at again.
    filled: HashSet<String>,
    stop: bool,
}

struct Shared {
    root: PathBuf,
    desk: Mutex<Desk>,
    bell: Condvar,
}

impl Shared {
    fn desk(&self) -> MutexGuard<'_, Desk> {
        self.desk.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Librarian {
    shared: Arc<Shared>,
    started: bool,
}

impl Librarian {
    /// Its thread starts with the first question.
    pub fn new(root: &Path) -> Librarian {
        Librarian {
            shared: Arc::new(Shared {
                root: root.to_path_buf(),
                desk: Mutex::default(),
                bell: Condvar::new(),
            }),
            started: false,
        }
    }

    /// Asks for this and for nothing asked before.
    pub fn ask(&mut self, jobs: Vec<Job>) {
        let mut desk = self.shared.desk();
        // What is being done right now is not asked for twice.
        let now = desk.now.clone();
        let new = jobs.into_iter().filter(|j| Some(j) != now.as_ref());
        desk.todo = new
            .filter(|j| !(j.ahead && desk.filled.contains(&j.rel)))
            .collect();
        let idle = desk.todo.is_empty();
        drop(desk);
        if idle {
            return;
        }
        if !self.started {
            let sh = Arc::clone(&self.shared);
            let made = thread::Builder::new()
                .name("library".into())
                // Parsers go deep in damaged files.
                .stack_size(4 << 20)
                .spawn(move || work(&sh));
            match made {
                Ok(_) => self.started = true,
                Err(e) => eprintln!("folio-remarkable: no thread for the library: {e}"),
            }
        }
        self.shared.bell.notify_one();
    }

    /// What is finished, without waiting.
    pub fn take(&mut self) -> Vec<Done> {
        std::mem::take(&mut self.shared.desk().done)
    }

    /// Something somebody waits for is still to come.
    pub fn busy(&self) -> bool {
        let d = self.shared.desk();
        d.now.is_some() || !d.done.is_empty() || d.todo.iter().any(|j| !j.ahead)
    }
}

impl Drop for Librarian {
    fn drop(&mut self) {
        // The thread ends after the book it has open; nobody waits for it.
        self.shared.desk().stop = true;
        self.shared.bell.notify_one();
    }
}

fn work(sh: &Shared) {
    loop {
        let job = {
            let mut desk = sh.desk();
            loop {
                if desk.stop {
                    return;
                }
                if let Some(j) = desk.todo.pop_front() {
                    desk.now = (!j.ahead).then(|| j.clone());
                    break j;
                }
                desk = sh.bell.wait(desk).unwrap_or_else(PoisonError::into_inner);
            }
        };
        let done = catch_unwind(AssertUnwindSafe(|| do_job(&sh.root, &job)));
        let done = done.unwrap_or_else(|_| Done {
            // Its file name and a made cover will do.
            rel: job.rel.clone(),
            meta: job
                .meta
                .then(|| library::meta_of(&library::books_dir(&sh.root), &job.rel, None)),
            covers: job.covers.iter().map(|s| (*s, None)).collect(),
        });
        let mut desk = sh.desk();
        desk.now = None;
        if job.ahead {
            desk.filled.insert(job.rel);
        } else {
            desk.done.push(done);
        }
    }
}

fn do_job(root: &Path, job: &Job) -> Done {
    let (books, state) = (library::books_dir(root), root.join("state"));
    let stamp = Stamp::of(&books.join(&job.rel));
    // A little file for each size says whether the book must be opened.
    let mut covers = Vec::new();
    let mut make = Vec::new();
    for &size in &job.covers {
        match store::read(&state, &job.rel, stamp, size) {
            Found::Picture(p) => covers.push((size, Some(p))),
            Found::NoPicture => covers.push((size, None)),
            Found::Unknown => make.push(size),
        }
    }
    let mut book = match (job.meta, make.is_empty()) {
        (false, true) => None,
        _ => Book::open_safe(&books, &job.rel).ok(),
    };
    let meta = job
        .meta
        .then(|| library::meta_of(&books, &job.rel, book.as_ref()));
    if !make.is_empty() {
        let (w, h) = store::SOURCE;
        let picture = book.as_mut().and_then(|b| {
            catch_unwind(AssertUnwindSafe(|| b.cover_source(w, h)))
                .ok()
                .flatten()
        });
        let made = store::make(&state, &job.rel, stamp, picture.as_ref(), &make);
        covers.extend(make.into_iter().zip(made));
    }
    Done {
        rel: job.rel.clone(),
        meta,
        covers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, Instant};

    fn wait(l: &mut Librarian) -> Vec<Done> {
        let end = Instant::now() + Duration::from_secs(20);
        let mut out = Vec::new();
        while l.busy() {
            assert!(Instant::now() < end, "still busy");
            out.extend(l.take());
            thread::sleep(Duration::from_millis(2));
        }
        out
    }

    fn job(rel: &str, covers: Vec<Size>) -> Job {
        Job {
            rel: rel.into(),
            meta: true,
            covers,
            ahead: false,
        }
    }

    #[test]
    fn titles_and_covers_come_from_one_look_and_damage_does_no_harm() {
        let d = tempfile::tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        let from = Path::new(env!("CARGO_MANIFEST_DIR"));
        let pdf = from.join("../folio-app/tests/fixtures/three-page.pdf");
        fs::copy(pdf, books.join("a.pdf")).unwrap();
        fs::write(books.join("b.epub"), "no zip").unwrap();
        fs::write(books.join("c.txt"), "Some words").unwrap();
        let mut l = Librarian::new(d.path());
        assert!(!l.busy());
        let all = ["a.pdf", "b.epub", "c.txt", "gone.md"];
        l.ask(
            all.iter()
                .map(|r| job(r, vec![store::TILE, store::END]))
                .collect(),
        );
        let done = wait(&mut l);
        let get = |rel: &str| done.iter().find(|x| x.rel == rel).unwrap();
        let a = get("a.pdf");
        assert_eq!(a.meta.as_ref().unwrap().pages, 3);
        assert!(a
            .covers
            .iter()
            .all(|(s, p)| p.as_ref().is_some_and(|p| p.w <= s.0)));
        assert_eq!(get("b.epub").meta.as_ref().unwrap().title, "b");
        assert_eq!(get("c.txt").meta.as_ref().unwrap().chars, 10);
        for rel in ["b.epub", "c.txt", "gone.md"] {
            assert_eq!(get(rel).covers.len(), 2);
            assert!(get(rel).covers.iter().all(|c| c.1.is_none()), "{rel}");
        }
        // Next time the disk has it.
        let stamp = Stamp::of(&books.join("a.pdf"));
        let found = store::read(&d.path().join("state"), "a.pdf", stamp, store::END);
        assert!(matches!(found, Found::Picture(_)));
    }

    #[test]
    fn a_new_question_takes_the_place_of_the_old_one() {
        let d = tempfile::tempdir().unwrap();
        let mut l = Librarian::new(d.path());
        l.ask(
            (0..200)
                .map(|i| job(&format!("{i}.txt"), Vec::new()))
                .collect(),
        );
        l.ask(vec![job("last.txt", Vec::new())]);
        let done = wait(&mut l);
        assert!(done.len() < 200, "{}", done.len());
        assert_eq!(done.last().unwrap().rel, "last.txt");
    }
}
