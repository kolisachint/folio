//! The games: rules and drawing, nothing of the app. `games/README.md` says
//! how to add one.
//!
//! A game is one module with a `pub const ENTRY: Entry`, listed in [`ALL`].
//! The app (`app/play.rs`, `screens/games.rs`) draws the head, the status
//! line, the game's buttons, New game, How to play and the end card; the
//! game draws only inside [`BOARD`] and gets the fingers and the pen there.
//! There are no timers: nothing happens unless the child touches the screen.

use folio_layout::{Canvas, Fonts};
use serde_json::Value;

use crate::kit::Rect;

pub mod board;
pub mod rng;
pub mod store;

pub mod duel;
pub mod party;
pub mod pics;

pub mod bees;
pub mod beetle;
pub mod bigtic;
pub mod checkers;
pub mod chess;
pub mod code;
pub mod crossword;
pub mod differences;
pub mod dotjoin;
pub mod dots;
pub mod drawguess;
pub mod four;
pub mod lexicon;
pub mod lights;
pub mod ludo;
pub mod mancala;
pub mod market;
pub mod maze;
pub mod merge;
pub mod oddone;
pub mod pairs;
pub mod picsudoku;
pub mod picture_grid;
pub mod pipes;
pub mod pyramid;
pub mod racetrack;
pub mod reversi;
pub mod seabattle;
pub mod slide;
pub mod snakes;
pub mod soccer;
pub mod sos;
pub mod starbattle;
pub mod sudoku;
pub mod tictac;
pub mod traffic;
pub mod unscramble;
pub mod word_guess;
pub mod word_search;
pub mod wordgroups;
pub mod wordladder;
pub mod wordwheel;

#[cfg(test)]
mod generic_tests;

/// Where a game draws, in page pixels.
pub const BOARD: Rect = Rect::new(82, 236, 1240, 1368);
/// The most buttons a game has of its own.
pub const BUTTONS_MAX: usize = 4;

/// One finger, or the pen, on the board. A touch that starts in [`BOARD`]
/// gives `Down`, then either `Tap` (it stayed within 24 px; the place is
/// that of the `Down`) or `Move`s and one `Up`, or `Cancel` (drop whatever
/// the touch began). Later places may lie outside the board. Every `Move`
/// is passed on; the panel is drawn at most about ten times a second.
/// Nothing is passed on once the game has an outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Tap(i32, i32),
    Down(i32, i32),
    Move(i32, i32),
    Up(i32, i32),
    Cancel,
}

/// What an input changed. The app draws again and presents what differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    /// Nothing at all: the board, the status, the buttons, the outcome and
    /// the save are as before.
    Same,
    /// On the board only pixels inside this rectangle changed. The status,
    /// buttons and outcome may have changed too.
    Dirty(Rect),
    /// Anything may have changed.
    All,
}

/// A button of the game, under the board. Its index in
/// [`Game::buttons`] comes back in [`Game::act`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameButton {
    pub label: &'static str,
    /// Black: a mode that is on.
    pub on: bool,
    /// Dashed and dead when not.
    pub enabled: bool,
}

impl GameButton {
    pub const fn new(label: &'static str) -> Self {
        GameButton {
            label,
            on: false,
            enabled: true,
        }
    }
    pub const fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Won,
    Lost,
    Draw,
}

/// How a game ended, for the end card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub end: End,
    /// One short, kind sentence.
    pub text: String,
    pub score: Option<u32>,
    /// In place of "You won!", "Good try. One more?" or "A draw!".
    pub title: Option<&'static str>,
    /// Counts in the plays and wins on the tile; not for two players.
    pub counted: bool,
}

impl Outcome {
    fn new(end: End, text: impl Into<String>) -> Self {
        Outcome {
            end,
            text: text.into(),
            score: None,
            title: None,
            counted: true,
        }
    }
    pub fn won(text: impl Into<String>) -> Self {
        Outcome::new(End::Won, text)
    }
    pub fn lost(text: impl Into<String>) -> Self {
        Outcome::new(End::Lost, text)
    }
    pub fn draw(text: impl Into<String>) -> Self {
        Outcome::new(End::Draw, text)
    }
    pub fn score(mut self, score: u32) -> Self {
        self.score = Some(score);
        self
    }
    pub fn title(mut self, title: &'static str) -> Self {
        self.title = Some(title);
        self
    }
    pub fn uncounted(mut self) -> Self {
        self.counted = false;
        self
    }
    pub fn heading(&self) -> &'static str {
        self.title.unwrap_or(match self.end {
            End::Won => "You won!",
            End::Lost => "Good try. One more?",
            End::Draw => "A draw!",
        })
    }
}

/// One game being played.
pub trait Game {
    /// Draws the board on a white page, inside [`BOARD`] only.
    fn draw(&self, f: &mut Fonts, c: &mut Canvas);
    /// A finger or the pen on the board.
    fn input(&mut self, i: Input) -> Reply;
    /// The game's own button `n` (only an enabled one).
    fn act(&mut self, _n: u8) -> Reply {
        Reply::Same
    }
    /// At most [`BUTTONS_MAX`].
    fn buttons(&self) -> Vec<GameButton> {
        Vec::new()
    }
    /// One line over the board, e.g. "Your turn".
    fn status(&self) -> String;
    fn outcome(&self) -> Option<Outcome> {
        None
    }
    /// Everything [`Entry::load`] needs, the level too.
    fn save(&self) -> Value;
}

/// A game in the list.
#[derive(Debug)]
pub struct Entry {
    /// The key in `state/games.json`: the module's name.
    pub id: &'static str,
    pub name: &'static str,
    /// The rule in one line.
    pub rule: &'static str,
    /// At most 4 short sentences.
    pub how_to: &'static str,
    /// Names of the levels, easiest first; one to three.
    pub levels: &'static [&'static str],
    /// Only ready games are shown.
    pub ready: bool,
    /// A big, simple black-and-white picture inside the square given.
    pub icon: fn(&mut Fonts, &mut Canvas, Rect),
    /// A new game at a level (an index into `levels`).
    pub new: fn(usize, u64) -> Box<dyn Game>,
    /// A saved one; `None` when the value is no use.
    pub load: fn(Value) -> Option<Box<dyn Game>>,
}

/// The entry of a game that is not written yet.
pub const fn stub(id: &'static str) -> Entry {
    Entry {
        id,
        name: "",
        rule: "",
        how_to: "",
        levels: &["Easy"],
        ready: false,
        icon: |_, _, _| {},
        new: |_, _| Box::new(Stub),
        load: |_| None,
    }
}

struct Stub;

impl Game for Stub {
    fn draw(&self, _: &mut Fonts, _: &mut Canvas) {}
    fn input(&mut self, _: Input) -> Reply {
        Reply::Same
    }
    fn status(&self) -> String {
        String::new()
    }
    fn save(&self) -> Value {
        Value::Null
    }
}

/// Every game.
pub static ALL: [&Entry; 41] = [
    &four::ENTRY,
    &sudoku::ENTRY,
    &picture_grid::ENTRY,
    &lights::ENTRY,
    &slide::ENTRY,
    &bees::ENTRY,
    &dots::ENTRY,
    &reversi::ENTRY,
    &pairs::ENTRY,
    &code::ENTRY,
    &word_search::ENTRY,
    &word_guess::ENTRY,
    &maze::ENTRY,
    &merge::ENTRY,
    &pyramid::ENTRY,
    &tictac::ENTRY,
    &bigtic::ENTRY,
    &sos::ENTRY,
    &seabattle::ENTRY,
    &snakes::ENTRY,
    &ludo::ENTRY,
    &checkers::ENTRY,
    &mancala::ENTRY,
    &soccer::ENTRY,
    &racetrack::ENTRY,
    &beetle::ENTRY,
    &drawguess::ENTRY,
    &chess::ENTRY,
    &market::ENTRY,
    &wordwheel::ENTRY,
    &wordladder::ENTRY,
    &crossword::ENTRY,
    &wordgroups::ENTRY,
    &unscramble::ENTRY,
    &traffic::ENTRY,
    &pipes::ENTRY,
    &starbattle::ENTRY,
    &picsudoku::ENTRY,
    &dotjoin::ENTRY,
    &differences::ENTRY,
    &oddone::ENTRY,
];

/// The groups of the Games page. A game may stand in two of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Words,
    Puzzles,
    /// For two or more people at one tablet; most play against it too.
    Together,
    /// Games that need no reading.
    Little,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Words, Tab::Puzzles, Tab::Together, Tab::Little];

    pub fn name(self) -> &'static str {
        match self {
            Tab::Words => "Words",
            Tab::Puzzles => "Puzzles",
            Tab::Together => "Together",
            Tab::Little => "Little ones",
        }
    }

    /// Its games, in the order of the tiles: at most [`TILES_MAX`].
    fn games(self) -> &'static [&'static Entry] {
        match self {
            Tab::Words => &WORDS,
            Tab::Puzzles => &PUZZLES,
            Tab::Together => &TOGETHER,
            Tab::Little => &LITTLE,
        }
    }

    /// Those that are shown.
    pub fn ready(self) -> impl Iterator<Item = &'static Entry> {
        self.games().iter().copied().filter(|e| e.ready)
    }

    /// The number kept in `state/games.json`.
    pub fn from_index(n: u8) -> Tab {
        Tab::ALL.get(usize::from(n)).copied().unwrap_or_default()
    }
    pub fn index(self) -> u8 {
        self as u8
    }
}

/// The most tiles on the Games page.
pub const TILES_MAX: usize = 18;

static WORDS: [&Entry; 7] = [
    &wordwheel::ENTRY,
    &wordladder::ENTRY,
    &crossword::ENTRY,
    &wordgroups::ENTRY,
    &unscramble::ENTRY,
    &word_search::ENTRY,
    &word_guess::ENTRY,
];

static PUZZLES: [&Entry; 12] = [
    &merge::ENTRY,
    &sudoku::ENTRY,
    &traffic::ENTRY,
    &pipes::ENTRY,
    &starbattle::ENTRY,
    &picture_grid::ENTRY,
    &lights::ENTRY,
    &slide::ENTRY,
    &bees::ENTRY,
    &code::ENTRY,
    &maze::ENTRY,
    &pyramid::ENTRY,
];

static TOGETHER: [&Entry; 18] = [
    &tictac::ENTRY,
    &bigtic::ENTRY,
    &four::ENTRY,
    &snakes::ENTRY,
    &ludo::ENTRY,
    &market::ENTRY,
    &chess::ENTRY,
    &checkers::ENTRY,
    &reversi::ENTRY,
    &mancala::ENTRY,
    &seabattle::ENTRY,
    &dots::ENTRY,
    &sos::ENTRY,
    &soccer::ENTRY,
    &racetrack::ENTRY,
    &drawguess::ENTRY,
    &beetle::ENTRY,
    &pairs::ENTRY,
];

static LITTLE: [&Entry; 12] = [
    &dotjoin::ENTRY,
    &oddone::ENTRY,
    &differences::ENTRY,
    &picsudoku::ENTRY,
    &tictac::ENTRY,
    &snakes::ENTRY,
    &beetle::ENTRY,
    &pairs::ENTRY,
    &maze::ENTRY,
    &unscramble::ENTRY,
    &drawguess::ENTRY,
    &ludo::ENTRY,
];

/// The games shown.
pub fn ready() -> impl Iterator<Item = &'static Entry> {
    ALL.into_iter().filter(|e| e.ready)
}

/// A ready game by its id.
pub fn entry(id: &str) -> Option<&'static Entry> {
    ready().find(|e| e.id == id)
}
