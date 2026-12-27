//! Games: the Games page, the page of one game, the fingers and the pen on
//! its board, and `state/games.json`.
//!
//! There is no timer. A change while a finger drags is drawn at most every
//! [`DRAG_EVERY`]; the file is written when a screen is left, when Folio
//! quits and otherwise at most every few seconds.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use super::{diff_rect, App, Sheet, SAVE_INTERVAL};
use crate::games::store::Store;
use crate::games::{self, End, Entry, Game, Input, Reply, Tab, BOARD};
use crate::kit::{self, Rect};
use crate::link::{rect_union, Link};
use crate::proto::{MODE_CONTENT, MODE_UI, PHASE_CANCEL, PHASE_DOWN, PHASE_MOVE, PHASE_UP};
use crate::screens::games::{self as screen, Act, Card, PlayData, TileData};
use crate::screens::{Drawn, Hits, Screen};
use crate::state::now_ms;

/// The least time between two pictures of a drag.
const DRAG_EVERY: Duration = Duration::from_millis(100);
/// A finger or the pen within this of where it came down has not moved.
const TAP_WITHIN: i32 = 24;

pub(super) struct Play {
    pub(super) store: Store,
    /// The store differs from the file.
    dirty: bool,
    last_save: Instant,
    pub(super) cur: Option<Current>,
    /// The game being loaded, to know whose panic it was.
    opening: Option<&'static str>,
    pub(super) card: Card,
    contact: Option<Contact>,
    /// A drag changed something the panel does not show.
    pending: bool,
    drawn: Instant,
}

pub(super) struct Current {
    pub(super) entry: &'static Entry,
    pub(super) game: Box<dyn Game>,
    pub(super) level: usize,
    /// Its end was counted.
    pub(super) over: bool,
}

/// The finger or pen on the board.
#[derive(Debug, Clone, Copy)]
struct Contact {
    /// The finger's id; `None` is the pen.
    who: Option<i32>,
    from: (i32, i32),
    moved: bool,
}

impl Play {
    pub(super) fn new(root: &Path, now: Instant) -> Play {
        Play {
            store: Store::load(root),
            dirty: false,
            last_save: now,
            cur: None,
            opening: None,
            card: Card::None,
            contact: None,
            pending: false,
            drawn: now,
        }
    }
}

impl<L: Link> App<L> {
    pub(super) fn draw_games(&mut self) -> Drawn {
        let store = &self.play.store;
        let tab = Tab::from_index(store.tab);
        let tiles: Vec<TileData> = tab
            .ready()
            .map(|entry| {
                let r = store.record(entry.id);
                TileData {
                    entry,
                    level: usize::from(r.level).min(entry.levels.len() - 1),
                    wins: r.wins,
                    plays: r.plays,
                    waiting: r.save.is_some(),
                }
            })
            .collect();
        screen::page(&mut self.fonts, tab, &tiles)
    }

    pub(super) fn draw_play(&mut self) -> Drawn {
        match &self.play.cur {
            Some(cur) => screen::play(
                &mut self.fonts,
                &PlayData {
                    entry: cur.entry,
                    level: cur.level,
                    game: cur.game.as_ref(),
                    card: self.play.card,
                },
            ),
            None => Drawn {
                canvas: kit::page(),
                hits: Hits::new(),
            },
        }
    }

    /// A tile: the game that waits, or a new one.
    fn open_game(&mut self, id: &str) -> io::Result<()> {
        let Some(entry) = games::entry(id) else {
            return Ok(());
        };
        self.play.opening = Some(entry.id);
        let record = self.play.store.record(entry.id);
        let level = usize::from(record.level).min(entry.levels.len() - 1);
        let game = record.save.and_then(|v| (entry.load)(v));
        if game.is_none() && self.play.store.record(entry.id).save.is_some() {
            self.play.store.record_mut(entry.id).save = None;
            self.play.dirty = true;
        }
        let game = game.unwrap_or_else(|| (entry.new)(level, now_ms()));
        self.play.cur = Some(Current {
            entry,
            level,
            over: game.outcome().is_some(),
            game,
        });
        self.play.card = match record.seen {
            true => Card::None,
            false => Card::HowTo { first: true },
        };
        self.go(Screen::Play)?;
        self.play.opening = None;
        Ok(())
    }

    /// Another group on the Games page; it is shown again next time.
    fn show_tab(&mut self, t: Tab) -> io::Result<()> {
        if self.play.store.tab == t.index() {
            return Ok(());
        }
        self.play.store.tab = t.index();
        self.play.dirty = true;
        self.save_games_sometimes();
        self.present_play(Some(MODE_CONTENT), None)
    }

    /// The page of a game is left: it waits in the store.
    pub(super) fn leave_play(&mut self) {
        self.cancel_contact();
        self.play.cur = None;
        self.play.card = Card::None;
        self.play.pending = false;
        self.save_games();
    }

    pub(super) fn games_act(&mut self, a: Act) -> io::Result<()> {
        match a {
            Act::Open(id) => self.open_game(id),
            Act::Tab(t) => self.show_tab(t),
            Act::HowTo => self.put_card(Card::HowTo { first: false }),
            Act::New => self.put_card(Card::New),
            Act::Close => {
                if let (Card::HowTo { first: true }, Some(cur)) = (self.play.card, &self.play.cur) {
                    self.play.store.record_mut(cur.entry.id).seen = true;
                    self.play.dirty = true;
                }
                self.put_card(Card::None)
            }
            Act::Start(level) => self.start_game(usize::from(level)),
            Act::Button(n) => {
                let Some(cur) = &mut self.play.cur else {
                    return Ok(());
                };
                let reply = cur.game.act(n);
                self.changed(reply, false)
            }
        }
    }

    fn put_card(&mut self, card: Card) -> io::Result<()> {
        self.play.card = card;
        self.present_play(Some(MODE_CONTENT), None)
    }

    fn start_game(&mut self, level: usize) -> io::Result<()> {
        let Some(cur) = &mut self.play.cur else {
            return Ok(());
        };
        let level = level.min(cur.entry.levels.len() - 1);
        let record = self.play.store.record_mut(cur.entry.id);
        (record.level, record.save) = (level as u8, None);
        self.play.dirty = true;
        cur.level = level;
        cur.game = (cur.entry.new)(level, now_ms());
        cur.over = false;
        self.play.card = Card::None;
        self.present_play(Some(MODE_CONTENT), Some(BOARD))
    }

    /// The game answered: keep it, count its end, show it.
    fn changed(&mut self, reply: Reply, drag: bool) -> io::Result<()> {
        if reply == Reply::Same {
            return Ok(());
        }
        let Some(cur) = &mut self.play.cur else {
            return Ok(());
        };
        let outcome = cur.game.outcome();
        let record = self.play.store.record_mut(cur.entry.id);
        record.level = cur.level as u8;
        self.play.dirty = true;
        let ends = outcome.is_some() && !cur.over;
        cur.over = outcome.is_some();
        match outcome {
            None => record.save = Some(cur.game.save()),
            Some(o) => {
                // A finished game does not wait.
                record.save = None;
                if ends && o.counted {
                    record.plays = record.plays.saturating_add(1);
                    record.wins = record.wins.saturating_add(u32::from(o.end == End::Won));
                    record.best = record.best.max(o.score.unwrap_or(0));
                }
            }
        }
        if ends {
            self.play.contact = None;
            self.present_play(Some(MODE_CONTENT), Some(BOARD))?;
        } else if drag {
            self.play.pending = true;
            self.play_flush()?;
        } else {
            self.present_play(None, None)?;
        }
        self.save_games_sometimes();
        Ok(())
    }

    /// Draws the page again and presents what differs, and `also`. Without a
    /// `mode` a small change is drawn fast.
    fn present_play(&mut self, mode: Option<i32>, also: Option<Rect>) -> io::Result<()> {
        self.play.pending = false;
        self.play.drawn = self.now();
        self.draw_base();
        let c = self.compose();
        let Some(old) = &self.shown else {
            return self.present(c, None, MODE_CONTENT);
        };
        let also = also.map(|r| (r.x, r.y, r.w, r.h));
        let rect = match (diff_rect(old, &c), also) {
            (Some(a), Some(b)) => rect_union(a, b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => return Ok(()),
        };
        let small = rect.2 * rect.3 <= BOARD.w * BOARD.h / 3;
        let mode = mode.unwrap_or(if small { MODE_UI } else { MODE_CONTENT });
        self.present(c, Some(rect), mode)
    }

    /// When the picture of a drag is due.
    pub(super) fn play_due(&self) -> Option<Instant> {
        self.play.pending.then(|| self.play.drawn + DRAG_EVERY)
    }

    /// Draws a drag, if it is time and the panel has had the last one.
    pub(super) fn play_flush(&mut self) -> io::Result<()> {
        let due = self.play_due().is_some_and(|t| self.now() >= t);
        if !due || self.presenter.has_outstanding() {
            return Ok(());
        }
        self.present_play(Some(MODE_UI), None)
    }

    /// A finger (`who` is its id) or the pen (`None`) at a place on the
    /// page. True when it belongs to the board, so nothing else is to see it.
    pub(super) fn play_contact(
        &mut self,
        who: Option<i32>,
        phase: i32,
        x: i32,
        y: i32,
    ) -> io::Result<bool> {
        if self.screen != Screen::Play {
            return Ok(false);
        }
        match self.play.contact {
            // A second finger, or a resting hand, does nothing.
            Some(c) if c.who != who => return Ok(true),
            // Its lifting was lost.
            Some(_) if phase == PHASE_DOWN => self.cancel_contact(),
            _ => {}
        }
        let playable = self.sheet.is_none()
            && self.play.card == Card::None
            && self.play.cur.as_ref().is_some_and(|c| !c.over);
        let (input, drag) = match (self.play.contact, phase) {
            (None, PHASE_DOWN) if playable && BOARD.contains(x, y) => {
                // A thumb resting beside the board: its lifting will not be
                // heard, so it must not stay down for the buttons.
                self.touch.reset();
                self.unpress()?;
                self.play.contact = Some(Contact {
                    who,
                    from: (x, y),
                    moved: false,
                });
                (Input::Down(x, y), false)
            }
            (None, _) => return Ok(false),
            (Some(mut c), PHASE_MOVE) => {
                let far = (x - c.from.0).abs() > TAP_WITHIN || (y - c.from.1).abs() > TAP_WITHIN;
                if !c.moved && !far {
                    return Ok(true);
                }
                c.moved = true;
                self.play.contact = Some(c);
                (Input::Move(x, y), true)
            }
            (Some(c), PHASE_UP) => {
                self.play.contact = None;
                let input = match c.moved {
                    true => Input::Up(x, y),
                    false => Input::Tap(c.from.0, c.from.1),
                };
                (input, false)
            }
            (Some(_), PHASE_CANCEL) => {
                self.play.contact = None;
                (Input::Cancel, false)
            }
            (Some(_), _) => return Ok(true),
        };
        let Some(cur) = &mut self.play.cur else {
            return Ok(true);
        };
        let reply = cur.game.input(input);
        self.changed(reply, drag)?;
        // What a drag had not yet shown, and its end did not change.
        if self.play.contact.is_none() && self.play.pending {
            self.present_play(None, None)?;
        }
        Ok(true)
    }

    /// The touch on the board is forgotten.
    pub(super) fn cancel_contact(&mut self) {
        if self.play.contact.take().is_none() {
            return;
        }
        let Some(cur) = &mut self.play.cur else {
            return;
        };
        if cur.game.input(Input::Cancel) != Reply::Same {
            self.play.pending = true;
            if !cur.over {
                self.play.store.record_mut(cur.entry.id).save = Some(cur.game.save());
                self.play.dirty = true;
            }
        }
    }

    pub(super) fn save_games(&mut self) {
        if !self.play.dirty {
            return;
        }
        match self.play.store.save(&self.root) {
            Ok(()) => self.play.dirty = false,
            Err(e) => eprintln!("folio-remarkable: saving the games failed: {e}"),
        }
        self.play.last_save = self.now();
    }

    pub(super) fn save_games_sometimes(&mut self) {
        let since = self.now().saturating_duration_since(self.play.last_save);
        if since >= SAVE_INTERVAL {
            self.save_games();
        }
    }

    /// After a panic: was it a game's? Then its save is dropped and the Games
    /// page is shown.
    pub(super) fn after_game_panic(&mut self) -> Option<io::Result<()>> {
        let id = self
            .play
            .opening
            .take()
            .or(self.play.cur.as_ref().map(|c| c.entry.id))?;
        // The game is not asked anything more.
        self.play.contact = None;
        self.play.pending = false;
        self.play.cur = None;
        self.play.store.record_mut(id).save = None;
        self.play.dirty = true;
        Some(self.go(Screen::Games).and_then(|()| {
            self.open_sheet(Sheet::Trouble {
                title: "Something went wrong".into(),
                body: "That game could not go on. You can start a new one.".into(),
            })
        }))
    }
}
