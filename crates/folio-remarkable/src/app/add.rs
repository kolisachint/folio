//! Add books: runs the server while its screen is shown and lists what
//! arrives. Every way out of the screen goes through [`App::go`], which
//! calls [`App::leave_add`]; that stops the server.

use std::io;
use std::time::{Duration, Instant};

use super::App;
use crate::library;
use crate::link::Link;
use crate::proto::{Msg, ACTIVE, MODE_CONTENT, MODE_UI};
use crate::receiver::{Config, Event, Session, StartError, PORT};
use crate::screens::add::{self, Act, AddData, Card, Item, What};
use crate::screens::covers::BookFace;
use crate::screens::{Drawn, Screen};
use crate::wifi::Reach;

/// Without a page load or an upload byte for this long, the server stops.
/// The shell quits only after its own idle time from then (`tell_active`).
pub(super) const QUIET_LIMIT: Duration = Duration::from_secs(600);

/// Far less than the shell's idle time.
const ACTIVE_EVERY: Duration = Duration::from_secs(30);

fn quiet_limit() -> Duration {
    // check_states.py does not wait ten minutes.
    #[cfg(debug_assertions)]
    if let Some(s) = std::env::var("FOLIO_QUIET_S")
        .ok()
        .and_then(|s| s.parse().ok())
    {
        return Duration::from_secs(s);
    }
    QUIET_LIMIT
}

/// Progress is drawn in steps of this many percent, and not more often
/// than [`PROGRESS_EVERY`].
const PROGRESS_STEP: u8 = 20;
const PROGRESS_EVERY: Duration = Duration::from_secs(1);
/// A book lies down once its title is known, or after this long without it.
const LANDING: Duration = Duration::from_secs(2);

pub(super) struct Add {
    card: Card,
    pub(super) session: Option<Box<dyn Session>>,
    /// Newest first.
    rows: Vec<Row>,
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
    /// It is all here, and is being read for its title, since then.
    Landing(String, Instant),
    /// Its path.
    Arrived(String),
    Refused(String),
}

fn is_space(reason: &str) -> bool {
    reason.to_lowercase().contains("space")
}

impl Add {
    pub(super) fn new(now: Instant) -> Add {
        Add {
            card: Card::Starting,
            session: None,
            rows: Vec::new(),
            last_active: now,
            last_drawn: now,
        }
    }
}

#[cfg(test)]
impl Add {
    pub(super) fn card(&self) -> &Card {
        &self.card
    }
    pub(super) fn rows(&self) -> usize {
        self.rows.len()
    }
}

impl<L: Link> App<L> {
    /// The server starts in the next idle slice, so "Getting ready…" is on
    /// the panel meanwhile.
    pub(super) fn enter_add(&mut self) {
        self.add = Add::new(self.now());
    }

    /// Tells the shell, every [`ACTIVE_EVERY`], that the server runs or a PDF
    /// is being made: the owner is at the phone and touches nothing here.
    pub(super) fn tell_active(&mut self) -> io::Result<()> {
        let served = self.add.session.is_some() || self.export.is_serving();
        if !served && !self.export_busy() {
            self.told_active = None;
            return Ok(());
        }
        let now = self.now();
        let due = |t: Instant| now.saturating_duration_since(t) >= ACTIVE_EVERY;
        if self.told_active.is_none_or(due) {
            self.told_active = Some(now);
            self.presenter.link.send_msg(&Msg::new(ACTIVE))?;
        }
        Ok(())
    }

    /// Stops the server.
    pub(super) fn leave_add(&mut self) {
        self.add.session = None;
        self.wifi.leave();
    }

    pub(super) fn add_act(&mut self, a: Act) -> io::Result<()> {
        match a {
            Act::Retry => self.wifi.retry(),
            Act::TurnOnWifi => self.wifi.ask(),
        }
        self.add.session = None;
        self.add.card = Card::Starting;
        self.update()
    }

    pub(super) fn draw_add(&mut self) -> Drawn {
        let d = self.add_data();
        add::draw(&mut self.fonts, &d)
    }

    fn add_data(&self) -> AddData {
        let items = self.add.rows.iter().map(|r| Item {
            name: r.name.clone(),
            what: match &r.kind {
                Kind::Receiving(_, shown) => What::Receiving(*shown),
                Kind::Landing(..) => What::Receiving(100),
                Kind::Refused(why) => What::Refused(why.clone()),
                Kind::Arrived(rel) => What::Arrived(match self.lib.index(rel) {
                    Some(i) => self.lib.face(i, None),
                    None => BookFace {
                        rel: rel.clone(),
                        title: r.name.clone(),
                        ..Default::default()
                    },
                }),
            },
        });
        AddData {
            card: self.add.card.clone(),
            items: items.collect(),
        }
    }

    /// One slice between messages: start, take events, watch the clock.
    pub(super) fn add_idle(&mut self) -> io::Result<()> {
        if self.screen != Screen::Add {
            return Ok(());
        }
        let now = self.now();
        let a = &mut self.add;
        if matches!(a.card, Card::Starting | Card::Waking) {
            let receiver = &self.receiver;
            let started = match self.wifi.reach(now, || receiver.wifi_address()) {
                Reach::Waiting if a.card == Card::Waking => return Ok(()),
                Reach::Waiting => Err(Card::Waking),
                Reach::Off => Err(Card::WifiOff),
                Reach::No => Err(Card::NoWifi),
                Reach::Up(addr) => receiver
                    .start(Config {
                        root: self.root.clone(),
                        addr,
                        port: PORT,
                        out: None,
                    })
                    .map_err(|e| match e {
                        StartError::NoWifi => Card::NoWifi,
                        StartError::Busy(why) => Card::Failed(why),
                    }),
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
                Err(card) => a.card = card,
            }
            if !matches!(a.card, Card::Waking | Card::Open { .. }) {
                self.wifi.pause();
            }
            a.last_active = (self.clock)();
            return self.update();
        }
        let Some(session) = &mut a.session else {
            return Ok(());
        };
        let events = session.poll();
        let mut changed = false;
        let mut arrived = false;
        for e in events {
            a.last_active = now;
            match e {
                Event::Active | Event::Sent => {}
                Event::Progress { id, name, percent } => {
                    let percent = percent.min(100);
                    match a.rows.iter_mut().find(|r| r.id == id) {
                        Some(r) => {
                            if let Kind::Receiving(p, _) = &mut r.kind {
                                *p = percent;
                            }
                        }
                        None => {
                            let kind = Kind::Receiving(percent, percent);
                            let name = library::file_title(&name);
                            a.rows.insert(0, Row { id, name, kind });
                            changed = true;
                        }
                    }
                }
                Event::Arrived { id, rel, .. } => {
                    let name = library::file_title(&rel);
                    a.rows.retain(|r| r.id != id);
                    let kind = Kind::Landing(rel, now);
                    a.rows.insert(0, Row { id, name, kind });
                    arrived = true;
                    changed = true;
                }
                Event::Refused { id, name, reason } => {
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
        if open && now.saturating_duration_since(a.last_active) >= quiet_limit() {
            a.card = Card::Closed;
            changed = true;
        }
        if !matches!(a.card, Card::Open { .. }) {
            // Stopped: a file on its way will not come.
            a.session = None;
            a.rows.retain(|r| !matches!(r.kind, Kind::Receiving(..)));
            self.wifi.pause();
        }
        if arrived {
            // A new book is in the folder; its title comes from the
            // librarian.
            self.rescan();
            self.lib.want(&self.root, Vec::new());
        }
        // The newest is on top, and that one is seen to land.
        let mut lands = false;
        for (i, r) in self.add.rows.iter_mut().enumerate() {
            let Kind::Landing(rel, since) = &r.kind else {
                continue;
            };
            let waited = now.saturating_duration_since(*since);
            if self.lib.knows(rel) || waited >= LANDING {
                r.kind = Kind::Arrived(rel.clone());
                changed = true;
                lands |= i == 0;
            }
        }
        let a = &mut self.add;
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
        self.drop_motion();
        if let Some(place) = self.add_data().top().filter(|_| lands) {
            return self.drop_book(place);
        }
        self.draw_base();
        let c = self.compose();
        self.present_changes(c, if changed { MODE_CONTENT } else { MODE_UI })
    }
}
