//! Add books: runs the server while its screen is shown and lists what
//! arrives. The session lives inside [`Screen::Add`], so whatever replaces
//! the screen (or ends the app) also stops the server.

use std::io;
use std::time::{Duration, Instant};

use super::{App, Screen};
use crate::library;
use crate::link::Link;
use crate::proto::{MODE_CONTENT, MODE_FULL, MODE_UI};
use crate::receiver::{Config, Event, Session, StartError, PORT};
use crate::screens::add::{AddData, ArrivedRow, Card, What, ROWS_PER_PAGE};

/// Without a page load or an upload byte for this long, the server stops.
/// Shorter than the shell's own 30 minutes without a touch.
pub(super) const QUIET_LIMIT: Duration = Duration::from_secs(600);
/// Progress is drawn in steps of this many percent, and not more often
/// than [`PROGRESS_EVERY`].
const PROGRESS_STEP: u8 = 20;
const PROGRESS_EVERY: Duration = Duration::from_secs(1);

pub(super) struct AddBooks {
    card: Card,
    session: Option<Box<dyn Session>>,
    /// Newest first.
    rows: Vec<Row>,
    pub(super) page: usize,
    /// Opened from All books: Done goes back there.
    from_books: bool,
    last_active: Instant,
    last_drawn: Instant,
}

struct Row {
    id: u64,
    name: String,
    kind: Kind,
}

enum Kind {
    /// Percent received, and percent on the screen.
    Receiving(u8, u8),
    Arrived {
        rel: String,
        shelf: String,
    },
    Refused(String),
}

fn is_space(reason: &str) -> bool {
    reason.to_lowercase().contains("space")
}

impl<L: Link> App<L> {
    /// Opens the screen. The server starts in the next idle slice, so
    /// "Getting ready…" is on the panel meanwhile.
    pub(super) fn show_add(&mut self) -> io::Result<()> {
        let from_books = matches!(self.screen, Screen::Books);
        self.hold_book();
        let now = (self.clock)();
        self.screen = Screen::Add(Box::new(AddBooks {
            card: Card::Starting,
            session: None,
            rows: Vec::new(),
            page: 0,
            from_books,
            last_active: now,
            last_drawn: now,
        }));
        self.redraw_desk(Some(MODE_FULL))
    }

    pub(super) fn add_done(&mut self) -> io::Result<()> {
        let Screen::Add(a) = &self.screen else {
            return Ok(());
        };
        if a.from_books {
            self.show_books()
        } else {
            self.show_home(MODE_FULL)
        }
    }

    pub(super) fn add_retry(&mut self) -> io::Result<()> {
        if let Screen::Add(a) = &mut self.screen {
            a.session = None;
            a.card = Card::Starting;
        }
        self.redraw_desk(Some(MODE_CONTENT))
    }

    pub(super) fn open_arrived(&mut self, i: usize) -> io::Result<()> {
        let rel = match &self.screen {
            Screen::Add(a) => match a.rows.get(i).map(|r| &r.kind) {
                Some(Kind::Arrived { rel, .. }) => rel.clone(),
                _ => return Ok(()),
            },
            _ => return Ok(()),
        };
        // Stop the server before the book is read.
        self.stop_receiving();
        self.open_rel(&rel)
    }

    /// Stops the server now (leaving the screen does it too).
    pub(super) fn stop_receiving(&mut self) {
        if let Screen::Add(a) = &mut self.screen {
            a.session = None;
        }
    }

    pub(super) fn add_data(&mut self) -> Option<AddData> {
        let Screen::Add(a) = &mut self.screen else {
            return None;
        };
        let pages = a.rows.len().div_ceil(ROWS_PER_PAGE).max(1);
        a.page = a.page.min(pages - 1);
        let mut rows = Vec::new();
        for (index, r) in a
            .rows
            .iter()
            .enumerate()
            .skip(a.page * ROWS_PER_PAGE)
            .take(ROWS_PER_PAGE)
        {
            let mut title = r.name.clone();
            let what = match &r.kind {
                Kind::Receiving(_, shown) => What::Receiving(*shown),
                Kind::Refused(why) => What::Refused(why.clone()),
                Kind::Arrived { rel, shelf } => {
                    let e = self.entries.iter().find(|e| e.rel == *rel);
                    if let Some(e) = e {
                        title = e.title.clone();
                    }
                    What::Arrived {
                        author: e.and_then(|e| e.author.clone()).unwrap_or_default(),
                        shelf: shelf.replace('/', ", "),
                    }
                }
            };
            rows.push(ArrivedRow { index, title, what });
        }
        Some(AddData {
            card: a.card.clone(),
            rows,
            page: a.page,
            pages,
        })
    }

    /// One slice between messages: start, take events, watch the clock.
    pub(super) fn add_slice(&mut self) -> io::Result<()> {
        let now = (self.clock)();
        let root = self.root.clone();
        let Screen::Add(a) = &mut self.screen else {
            return Ok(());
        };
        if a.card == Card::Starting {
            let started = match self.receiver.wifi_address() {
                Some(addr) => self.receiver.start(Config {
                    root,
                    addr,
                    port: PORT,
                }),
                None => Err(StartError::NoWifi),
            };
            match started {
                Ok(s) => {
                    a.card = Card::Open {
                        url: s.url(),
                        address: s.address(),
                        code: s.code(),
                    };
                    a.session = Some(s);
                }
                Err(StartError::NoWifi) => a.card = Card::NoWifi,
                Err(StartError::Busy(why)) => a.card = Card::Failed(why),
            }
            a.last_active = (self.clock)();
            return self.redraw_desk(None);
        }
        let Some(session) = &mut a.session else {
            return Ok(());
        };
        let events = session.poll();
        let mut changed = false;
        let mut arrived = Vec::new();
        for e in events {
            match e {
                Event::Active => a.last_active = now,
                Event::Progress { id, name, percent } => {
                    a.last_active = now;
                    let percent = percent.min(100);
                    match a.rows.iter_mut().find(|r| r.id == id) {
                        Some(r) => {
                            if let Kind::Receiving(p, _) = &mut r.kind {
                                *p = percent;
                            }
                        }
                        None => {
                            let kind = Kind::Receiving(percent, percent);
                            a.rows.insert(0, Row { id, name, kind });
                            changed = true;
                        }
                    }
                }
                Event::Arrived { id, rel, shelf } => {
                    a.last_active = now;
                    let name = library::file_title(&rel);
                    a.rows.retain(|r| r.id != id);
                    let kind = Kind::Arrived {
                        rel: rel.clone(),
                        shelf: shelf.unwrap_or_default(),
                    };
                    a.rows.insert(0, Row { id, name, kind });
                    arrived.push(rel);
                    changed = true;
                }
                Event::Refused { id, name, reason } => {
                    a.last_active = now;
                    a.rows.retain(|r| r.id != id);
                    if is_space(&reason) {
                        a.card = Card::NoSpace;
                    } else {
                        let kind = Kind::Refused(reason);
                        a.rows.insert(0, Row { id, name, kind });
                    }
                    changed = true;
                }
                Event::Closed { reason } => {
                    a.card = if is_space(&reason) {
                        Card::NoSpace
                    } else if reason.contains("10 minutes") {
                        Card::Closed
                    } else {
                        Card::Failed(reason)
                    };
                    changed = true;
                }
            }
        }
        let open = matches!(a.card, Card::Open { .. });
        if open && now.saturating_duration_since(a.last_active) >= QUIET_LIMIT {
            a.card = Card::Closed;
            changed = true;
        }
        if !matches!(a.card, Card::Open { .. }) {
            // Stopped: a file on its way will not come.
            a.session = None;
            a.rows.retain(|r| !matches!(r.kind, Kind::Receiving(..)));
        }
        if !changed {
            // Progress alone: its row, now and then, in the fast mode.
            let due = now.saturating_duration_since(a.last_drawn) >= PROGRESS_EVERY;
            let moved = a.rows.iter().any(|r| match r.kind {
                Kind::Receiving(p, shown) => p / PROGRESS_STEP != shown / PROGRESS_STEP,
                _ => false,
            });
            if !due || !moved {
                return Ok(());
            }
        }
        for r in &mut a.rows {
            if let Kind::Receiving(p, shown) = &mut r.kind {
                *shown = *p;
            }
        }
        a.last_drawn = now;
        for rel in &arrived {
            self.learn_book(rel);
        }
        if changed {
            self.redraw_desk(None)
        } else {
            self.redraw_desk_as(None, MODE_UI)
        }
    }

    /// A new book is in the folder: list it with its real title at once.
    fn learn_book(&mut self, rel: &str) {
        self.rescan();
        let Some(i) = self.entries.iter().position(|e| e.rel == rel) else {
            return;
        };
        if self.lib_pending.contains(&i) {
            self.lib_pending.retain(|&p| p != i);
            self.fill_entry(i);
        }
        if let Err(e) = self.lib_cache.save(&self.root) {
            eprintln!("folio-remarkable: saving library cache failed: {e}");
        }
    }
}
