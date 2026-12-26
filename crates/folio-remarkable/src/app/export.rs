//! Export: a PDF with its writing, to a phone or computer.
//!
//! The PDF is built on a thread of its own as soon as the screen is up, and
//! again when a choice changes. When it is whole, the book server gives out
//! that one file, and nothing else, until the screen closes. The small pages
//! are drawn one by one between messages.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::add::QUIET_LIMIT;
use super::App;
use crate::link::Link;
use crate::proto::{MODE_CONTENT, MODE_UI};
use crate::receiver::{Config, Event, OutFile, Session, StartError, PORT};
use crate::screens::add::Card;
use crate::screens::export::{self, Act, ExportData, THUMB};
use crate::screens::{Drawn, Screen};
use crate::wifi::Reach;
use crate::worksheet::ExportWhat;

/// Progress is shown for a PDF that takes longer than this, and as often.
const PROGRESS_EVERY: Duration = Duration::from_millis(1500);
/// Longest wait for the worker to end when the screen closes.
const STOP_WAIT: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub(super) struct Export {
    data: ExportData,
    what: ExportWhat,
    /// Places in the page list whose small pages are to come.
    wanted: Vec<usize>,
    /// A PDF has to be built.
    due: bool,
    build: Option<Build>,
    made: Option<Made>,
    /// The PDF made last on this screen: the next one takes its place.
    last: Option<PathBuf>,
    session: Option<Box<dyn Session>>,
    active: Option<Instant>,
}

struct Made {
    path: PathBuf,
    pages: usize,
}

struct Build {
    news: Receiver<News>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    told: Instant,
}

enum News {
    /// Pages done, and all.
    Page(usize, usize),
    Done(Result<Made, String>),
}

impl Drop for Build {
    /// Stops the worker: it leaves nothing half made behind.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let until = Instant::now() + STOP_WAIT;
        if let Some(t) = self.thread.take() {
            while !t.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/// Why no PDF was made, for the reader of the screen.
fn plain(e: &folio_pdf::Error) -> String {
    use folio_pdf::Error;
    match e {
        Error::Password => "This PDF is protected, so its pages cannot be copied into a new one. “Answer pages only” still works.".into(),
        Error::Io(e) if matches!(e.kind(), io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded) => {
            "There is no space left on the tablet. Remove a book and try again.".into()
        }
        Error::Io(_) => "The PDF could not be saved on the tablet.".into(),
        Error::TooLarge(_) => "This PDF is too big to export. “Answer pages only” may still work.".into(),
        _ => "The PDF could not be made from this file.".into(),
    }
}

impl Export {
    /// The phone can fetch the PDF.
    pub(super) fn is_serving(&self) -> bool {
        self.session.is_some()
    }
}

impl<L: Link> App<L> {
    pub(super) fn enter_export(&mut self) {
        self.export = Export::default();
        self.new_export();
    }

    pub(super) fn leave_export(&mut self) {
        self.export = Export::default();
        self.wifi.leave();
    }

    /// The choices changed: other small pages, another PDF.
    fn new_export(&mut self) {
        let what = self.export.what;
        let pages: Vec<(usize, String)> = self.pdf().map_or(Vec::new(), |r| {
            let w = r.worksheet();
            (0..w.len())
                .filter(|&i| !what.answers_only || w.answer_number(i).is_some())
                .map(|i| (i, w.name(i)))
                .collect()
        });
        let shown = if pages.len() > 5 { 4 } else { 5 };
        let x = &mut self.export;
        x.session = None;
        x.build = None;
        x.made = None;
        x.due = !pages.is_empty();
        if !x.due {
            self.wifi.pause();
        }
        x.wanted = pages.iter().take(shown).map(|p| p.0).collect();
        x.data = ExportData {
            answers_only: what.answers_only,
            gray_print: what.gray_print,
            more: pages.len().saturating_sub(shown),
            pages: pages
                .into_iter()
                .take(shown)
                .map(|(_, name)| (None, name))
                .collect(),
            ..ExportData::default()
        };
    }

    pub(super) fn draw_export(&mut self) -> Drawn {
        export::draw(&mut self.fonts, &self.export.data)
    }

    pub(super) fn export_act(&mut self, a: Act) -> io::Result<()> {
        match a {
            Act::Back => return self.after_export(),
            Act::AnswersOnly(v) if v != self.export.what.answers_only => {
                self.export.what.answers_only = v;
                self.new_export();
            }
            Act::GrayPrint(v) if v != self.export.what.gray_print => {
                self.export.what.gray_print = v;
                self.new_export();
            }
            Act::Retry | Act::TurnOnWifi => {
                if a == Act::TurnOnWifi {
                    self.wifi.ask();
                } else {
                    self.wifi.retry();
                }
                self.export.session = None;
                self.export.data.card = Card::Starting;
                self.export.due = self.export.made.is_none();
            }
            _ => return Ok(()),
        }
        self.update()
    }

    /// For the hidden modes: the PDF or small pages are still to come.
    pub(super) fn export_busy(&self) -> bool {
        let x = &self.export;
        x.due || x.build.is_some() || !x.wanted.is_empty()
    }

    /// One slice between messages.
    pub(super) fn export_idle(&mut self, quiet: bool) -> io::Result<()> {
        if self.screen != Screen::Export {
            return Ok(());
        }
        if std::mem::take(&mut self.export.due) {
            self.start_build();
        }
        let (mut changed, mut told) = self.build_news();
        changed |= self.serve_export();
        changed |= self.phone_news();
        let card = &self.export.data.card;
        if !matches!(card, Card::Starting | Card::Waking | Card::Open { .. }) {
            self.wifi.pause();
        }
        if quiet && !changed && !self.touch.is_active() && !self.presenter.has_outstanding() {
            told |= self.draw_wanted();
        }
        if !changed && !told {
            return Ok(());
        }
        self.draw_base();
        let c = self.compose();
        self.present_changes(c, if changed { MODE_CONTENT } else { MODE_UI })
    }

    fn start_build(&mut self) {
        let now = self.now();
        let Some(r) = self.pdf() else { return };
        let job = r.export_job(self.export.what);
        let (root, last) = (self.root.clone(), self.export.last.clone());
        let job = match job {
            Ok(j) => j,
            Err(e) => {
                self.export.data.card = Card::Failed(plain(&e));
                return;
            }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (to, news) = channel();
        let stopped = Arc::clone(&stop);
        let work = move || {
            let pages = std::panic::AssertUnwindSafe(|| {
                job.run(&root, last.as_deref(), &mut |done, all| {
                    let _ = to.send(News::Page(done, all));
                    !stopped.load(Ordering::SeqCst)
                })
            });
            let made = match std::panic::catch_unwind(pages) {
                Ok(Ok(x)) => Ok(Made {
                    path: x.path,
                    pages: x.pages,
                }),
                Ok(Err(e)) => {
                    eprintln!("folio-remarkable: export: {e}");
                    Err(plain(&e))
                }
                Err(_) => Err("The PDF could not be made from this file.".into()),
            };
            let _ = to.send(News::Done(made));
        };
        let named = std::thread::Builder::new().name("export".into());
        match named.spawn(work) {
            Ok(t) => {
                self.export.build = Some(Build {
                    news,
                    stop,
                    thread: Some(t),
                    told: now,
                });
            }
            Err(e) => self.export.data.card = Card::Failed(e.to_string()),
        }
    }

    /// `(the card changed, only the progress did)`.
    fn build_news(&mut self) -> (bool, bool) {
        let now = self.now();
        let x = &mut self.export;
        let Some(b) = &mut x.build else {
            return (false, false);
        };
        let mut told = false;
        loop {
            match b.news.try_recv() {
                Ok(News::Page(done, all)) => {
                    if now.saturating_duration_since(b.told) >= PROGRESS_EVERY {
                        b.told = now;
                        x.data.progress = Some((done + 1, all));
                        told = true;
                    }
                }
                Ok(News::Done(r)) => {
                    x.data.progress = None;
                    match r {
                        Ok(m) => {
                            x.last = Some(m.path.clone());
                            x.made = Some(m);
                        }
                        Err(why) => x.data.card = Card::Failed(why),
                    }
                    x.build = None;
                    return (true, false);
                }
                Err(TryRecvError::Empty) => return (false, told),
                Err(TryRecvError::Disconnected) => {
                    x.build = None;
                    x.data.card = Card::Failed("The PDF could not be made from this file.".into());
                    return (true, false);
                }
            }
        }
    }

    /// The PDF is there: gives it out.
    fn serve_export(&mut self) -> bool {
        let Some(m) = &self.export.made else {
            return false;
        };
        let card = &self.export.data.card;
        if !matches!(card, Card::Starting | Card::Waking) {
            return false;
        }
        let now = self.now();
        let receiver = &self.receiver;
        let addr = match self.wifi.reach(now, || receiver.wifi_address()) {
            Reach::Up(addr) => Ok(addr),
            Reach::Waiting if *card == Card::Waking => return false,
            Reach::Waiting => Err(Card::Waking),
            Reach::Off => Err(Card::WifiOff),
            Reach::No => Err(Card::NoWifi),
        };
        let title = self.pdf().map_or(String::new(), |r| r.title.clone());
        let started = addr.and_then(|addr| {
            self.receiver
                .start(Config {
                    root: self.root.clone(),
                    addr,
                    port: PORT,
                    out: Some(OutFile {
                        path: m.path.clone(),
                        title: format!("{title}, answered"),
                        pages: m.pages,
                    }),
                })
                .map_err(|e| match e {
                    StartError::NoWifi => Card::NoWifi,
                    StartError::Busy(why) => Card::Failed(why),
                })
        });
        self.export.data.card = match started {
            Ok(s) => {
                let card = Card::Open {
                    url: s.url(),
                    address: s.address(),
                    code: s.code(),
                };
                self.export.session = Some(s);
                card
            }
            Err(card) => card,
        };
        self.export.active = Some(self.now());
        true
    }

    fn phone_news(&mut self) -> bool {
        let now = self.now();
        let x = &mut self.export;
        let Some(s) = &mut x.session else {
            return false;
        };
        let mut changed = false;
        for e in s.poll() {
            x.active = Some(now);
            match e {
                Event::Sent => {
                    changed |= !x.data.sent;
                    x.data.sent = true;
                }
                Event::Closed { reason } => {
                    x.data.card = Card::Failed(reason);
                    changed = true;
                }
                _ => {}
            }
        }
        let quiet = |t: Instant| now.saturating_duration_since(t) >= QUIET_LIMIT;
        if matches!(x.data.card, Card::Open { .. }) && x.active.is_some_and(quiet) {
            x.data.card = Card::Closed;
            changed = true;
        }
        if !matches!(x.data.card, Card::Open { .. }) {
            x.session = None;
            x.data.sent = false;
        }
        changed
    }

    /// Draws the next small page.
    fn draw_wanted(&mut self) -> bool {
        let x = &mut self.export;
        if x.wanted.is_empty() {
            return false;
        }
        // `wanted` holds the pages of the last places.
        let place = x.data.pages.len().checked_sub(x.wanted.len());
        let page = x.wanted.remove(0);
        let gray = x.what.gray_print;
        let size = (THUMB.0 as u32, THUMB.1 as u32);
        let image = self
            .pdf_parts()
            .and_then(|(r, fonts)| r.thumb_with(fonts, page, size, gray));
        let place = place.and_then(|i| self.export.data.pages.get_mut(i));
        if let (Some(p), Some(i)) = (place, image) {
            p.0 = Some(i);
            return true;
        }
        false
    }
}

#[cfg(test)]
impl Export {
    pub(super) fn data(&self) -> &ExportData {
        &self.data
    }
    pub(super) fn file(&self) -> Option<&PathBuf> {
        self.last.as_ref()
    }
}
