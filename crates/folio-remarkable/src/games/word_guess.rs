//! Word rocket: guess a word letter by letter, with a clue. Every wrong
//! letter takes fuel from the rocket; after eight it stays on the ground.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, disc, line, ring};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::text::{self, text_centre};
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "word_guess",
    name: "Word rocket",
    rule: "Guess the word before the fuel runs out.",
    how_to: "Read the clue and tap letters to guess the word. \
             A wrong letter uses some of the rocket’s fuel, and after 8 it stays on the ground. \
             Find the word and the rocket flies. \
             With A friend’s word one of you hides a word for the other.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Rocket::new(level, seed)),
    load: |v| Rocket::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const FUEL: usize = 8;

/// The letters in a friend's word.
const SHORTEST: usize = 3;
const LONGEST: usize = 10;

/// Words and clues by level: short common ones first.
pub(super) const WORDS: [&[(&str, &str)]; 3] = [
    &[
        ("CAT", "A pet that purrs"),
        ("DOG", "A pet that barks"),
        ("SUN", "It shines in the day"),
        ("BUS", "It carries many people to school"),
        ("COW", "It gives us milk"),
        ("EGG", "A hen lays it"),
        ("HAT", "You wear it on your head"),
        ("PEN", "You write with it in ink"),
        ("BED", "You sleep on it"),
        ("CUP", "You drink tea from it"),
        ("BOX", "It has a lid and holds things"),
        ("FOX", "A clever animal with a bushy tail"),
        ("ANT", "A tiny insect that works in a team"),
        ("BEE", "It makes honey"),
        ("OWL", "A bird that hoots at night"),
        ("ICE", "Frozen water"),
        ("JAM", "A sweet spread made of fruit"),
        ("KEY", "It opens a lock"),
        ("MAP", "It shows where places are"),
        ("NET", "It catches fish"),
        ("PIG", "A farm animal that says oink"),
        ("SKY", "Clouds float in it"),
        ("TOY", "Something to play with"),
        ("VAN", "A small lorry for carrying things"),
        ("ZOO", "A place to see wild animals"),
        ("FISH", "It swims and has fins"),
        ("FROG", "It jumps and says croak"),
        ("BIRD", "It has feathers and wings"),
        ("TREE", "It has a trunk and leaves"),
        ("MOON", "It shines at night"),
        ("STAR", "A tiny light in the night sky"),
        ("RAIN", "Water falling from clouds"),
        ("BOOK", "You read it"),
        ("BALL", "A round thing you throw and catch"),
        ("KITE", "It flies on a string in the wind"),
        ("MILK", "A white drink"),
        ("RICE", "Small white grains we cook and eat"),
        ("SHOE", "You wear it on your foot"),
        ("DOOR", "You open it to go into a room"),
        ("LION", "A big cat with a mane"),
        ("BEAR", "A big furry animal that likes honey"),
        ("DUCK", "A bird that says quack"),
        ("GOAT", "A farm animal with horns that says meh"),
        ("CAKE", "A sweet treat for birthdays"),
        ("SHIP", "A very big boat"),
        ("FIRE", "It is hot and gives light"),
        ("LEAF", "A flat green part of a plant"),
        ("NEST", "A bird’s home"),
        ("DRUM", "You beat it to make music"),
        ("SOAP", "It helps you wash your hands"),
        ("CRAB", "A sea animal that walks sideways"),
        ("JUG", "You pour water from it"),
        ("YAK", "A hairy ox that lives in the mountains"),
        ("APPLE", "A round fruit, red or green"),
        ("BREAD", "It is baked and cut into slices"),
        ("CHAIR", "You sit on it"),
        ("CLOCK", "It tells the time"),
        ("HOUSE", "A home with walls and a roof"),
        ("MOUSE", "A tiny animal that likes to nibble"),
        ("QUEEN", "A woman who rules a country"),
        ("RIVER", "Water that flows to the sea"),
        ("SNAKE", "A long animal with no legs"),
        ("TIGER", "A big cat with stripes"),
        ("TRAIN", "It runs on rails"),
        ("WATCH", "A small clock on your wrist"),
        ("ZEBRA", "A striped animal like a horse"),
        ("HORSE", "An animal you can ride"),
        ("MANGO", "A sweet yellow fruit of summer"),
        ("SHEEP", "It gives us wool"),
        ("SPOON", "You eat soup with it"),
    ],
    &[
        ("ELEPHANT", "An animal with a trunk"),
        ("GIRAFFE", "An animal with a very long neck"),
        ("MONKEY", "It swings from branches and likes bananas"),
        ("RABBIT", "It hops and has long ears"),
        ("DONKEY", "It looks like a small horse with long ears"),
        ("PARROT", "A bird that can copy words"),
        ("PEACOCK", "A bird with a fan of bright feathers"),
        ("DOLPHIN", "A clever sea animal that leaps"),
        ("PENGUIN", "A bird that swims but cannot fly"),
        ("SPIDER", "It spins a web"),
        ("TURTLE", "It carries its shell on its back"),
        ("CAMEL", "It crosses the desert and has a hump"),
        ("PLANET", "Earth is one of these"),
        ("ROCKET", "It takes people into space"),
        ("BRIDGE", "You cross a river on it"),
        ("CASTLE", "A big strong home for a king"),
        ("CANDLE", "It has a wick and gives light"),
        ("CARROT", "A long orange vegetable"),
        ("BANANA", "A long yellow fruit"),
        ("ORANGE", "A round juicy fruit and also a colour"),
        ("POTATO", "Chips are made from it"),
        ("TOMATO", "A red, soft fruit used in sauce"),
        ("CHEESE", "A food made from milk, often yellow"),
        ("BUTTER", "You spread it on bread"),
        ("GARDEN", "Flowers grow here near a house"),
        ("FOREST", "A large area full of trees"),
        ("DESERT", "A very dry, sandy land"),
        ("ISLAND", "Land with water all around it"),
        ("VALLEY", "Low land between hills"),
        ("WINTER", "The coldest season"),
        ("SUMMER", "The hottest season"),
        ("PENCIL", "You write with it and can rub it out"),
        ("WINDOW", "You look out through it"),
        ("PILLOW", "You rest your head on it"),
        ("MIRROR", "You see yourself in it"),
        ("BASKET", "You carry fruit or shopping in it"),
        ("BOTTLE", "It holds water and has a cap"),
        ("JACKET", "A short coat"),
        ("HELMET", "It protects your head"),
        ("GUITAR", "A music maker with strings you strum"),
        ("VIOLIN", "You play it with a bow"),
        ("DOCTOR", "A person who helps you when you are ill"),
        ("FARMER", "A person who grows food"),
        ("PILOT", "A person who flies a plane"),
        ("LIBRARY", "A place full of books to borrow"),
        ("KITCHEN", "A room where food is cooked"),
        ("BLANKET", "It keeps you warm in bed"),
        ("LANTERN", "A lamp you can carry"),
        ("RAINBOW", "Seven colours in the sky"),
        ("THUNDER", "The loud noise after lightning"),
        ("VOLCANO", "A mountain that can throw out hot lava"),
        ("COMPASS", "It shows where north is"),
        ("BICYCLE", "It has two wheels and pedals"),
        ("BALLOON", "You blow air into it"),
        ("DIAMOND", "A very hard, sparkling stone"),
        ("FEATHER", "Birds are covered in these"),
        ("MONSOON", "The season of heavy rains"),
        ("JOURNEY", "A long trip"),
        ("QUILT", "A thick padded cover for a bed"),
        ("WHEEL", "It is round and turns"),
        ("LEMON", "A sour yellow fruit"),
        ("OCEAN", "A very large sea"),
        ("CLOUD", "A white puff in the sky"),
        ("BEACH", "Sandy land by the sea"),
        ("MUSEUM", "A place that shows old and rare things"),
        ("MARKET", "A place to buy vegetables and more"),
        ("LADDER", "You climb its steps to reach high"),
        ("HAMMER", "A tool that drives in nails"),
        ("SQUARE", "A shape with four equal sides"),
        ("CIRCLE", "A perfectly round shape"),
    ],
    &[
        ("CROCODILE", "A reptile with a long snout and many teeth"),
        ("KANGAROO", "It hops and carries its baby in a pouch"),
        ("BUTTERFLY", "It was once a caterpillar"),
        ("SQUIRREL", "A bushy-tailed animal that hides nuts"),
        ("CHAMELEON", "A lizard that can change colour"),
        ("HEDGEHOG", "A small animal covered in spines"),
        ("FLAMINGO", "A pink bird that stands on one leg"),
        ("OCTOPUS", "A sea animal with eight arms"),
        ("JELLYFISH", "A soft, see-through sea animal that may sting"),
        ("PORCUPINE", "An animal with long sharp quills"),
        ("LEOPARD", "A big cat with spots that climbs trees"),
        ("BUFFALO", "A large, dark animal with curved horns"),
        ("MOSQUITO", "A tiny insect that buzzes and bites"),
        ("TORTOISE", "A slow land animal with a hard shell"),
        ("ASTRONAUT", "A person who travels in space"),
        ("TELESCOPE", "It makes faraway stars look closer"),
        ("SATELLITE", "It goes round a planet"),
        ("UNIVERSE", "Everything there is, all of space"),
        ("GALAXY", "A huge family of stars"),
        ("ECLIPSE", "When the Moon hides the Sun"),
        ("GRAVITY", "The pull that keeps us on the ground"),
        ("MAGNET", "It pulls iron towards it"),
        ("OXYGEN", "The gas we need to breathe"),
        ("SKELETON", "All the bones of your body"),
        ("MUSCLE", "It moves your body when it tightens"),
        ("ELECTRICITY", "It powers lamps and fans"),
        ("THERMOMETER", "It measures how hot you are"),
        ("MICROSCOPE", "It makes tiny things look big"),
        ("CALCULATOR", "It helps you do sums"),
        ("DICTIONARY", "A book that tells what words mean"),
        ("UMBRELLA", "It keeps you dry in the rain"),
        ("BACKPACK", "A bag you carry on your shoulders"),
        ("SCISSORS", "A tool with two blades for cutting paper"),
        ("WHISTLE", "You blow it and it makes a sharp sound"),
        ("TRUMPET", "A shiny brass music maker you blow"),
        ("ORCHESTRA", "A large group of people playing music"),
        ("LIGHTHOUSE", "A tall tower whose lamp warns ships"),
        ("SUBMARINE", "A boat that travels under water"),
        ("HELICOPTER", "A flying machine with spinning blades on top"),
        ("AMBULANCE", "It rushes sick people to hospital"),
        ("WINDMILL", "Its big arms turn in the wind"),
        ("PYRAMID", "An ancient stone tomb with a pointed top"),
        ("FORTRESS", "A strong place built to keep enemies out"),
        ("TREASURE", "Gold and jewels hidden away"),
        ("ADVENTURE", "An exciting and unusual experience"),
        ("MYSTERY", "Something puzzling that is not yet explained"),
        ("GLACIER", "A slow river of ice"),
        ("AVALANCHE", "A great slide of snow down a mountain"),
        ("EARTHQUAKE", "When the ground shakes"),
        ("WATERFALL", "A river dropping over a cliff"),
        ("HORIZON", "Where the sky seems to meet the land"),
        ("PENINSULA", "Land with water on three sides"),
        ("CONTINENT", "Asia is one of these"),
        ("LANGUAGE", "Hindi or English is one"),
        ("CALENDAR", "It shows the days and months"),
        ("FESTIVAL", "A time of joy and celebration"),
        ("ORCHARD", "A field of fruit trees"),
        ("HARVEST", "Gathering crops when they are ripe"),
        ("CUCUMBER", "A long green salad vegetable"),
        ("PINEAPPLE", "A spiky fruit with a leafy crown"),
        ("CARDAMOM", "A small green spice with black seeds"),
        ("SANDWICH", "A filling between two slices of bread"),
        ("JIGSAW", "A picture puzzle in many pieces"),
        ("QUIVER", "A case that holds arrows"),
        ("ZIGZAG", "A line that turns sharply left and right"),
        ("XYLOPHONE", "Wooden bars you tap to make notes"),
        ("LIZARD", "A small reptile that may climb walls"),
        ("WHIRLPOOL", "Water spinning round in a circle"),
        ("PARACHUTE", "It lets you float down slowly from a plane"),
    ],
];

/// Seven letters to a row, A to Z.
fn key(i: usize) -> Rect {
    let (col, row) = ((i % 7) as i32, (i / 7) as i32);
    // The last row stands in the middle.
    let shift = if row == 3 { 89 } else { 0 };
    Rect::new(BOARD.x + shift + col * 178, 1088 + row * 132, 172, 120)
}

fn key_at(x: i32, y: i32) -> Option<u8> {
    (0..26)
        .find(|&i| key(i).contains(x, y))
        .map(|i| b'A' + i as u8)
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    word: String,
    guessed: String,
    #[serde(default)]
    friend: Option<String>,
    #[serde(default)]
    hiding: bool,
}

#[derive(Debug, Clone)]
pub struct Rocket {
    level: usize,
    word: &'static str,
    clue: &'static str,
    /// Letters tried, in order.
    guessed: String,
    /// The word a friend hides, in place of `word`.
    friend: Option<String>,
    /// The friend still writes it.
    hiding: bool,
}

impl Rocket {
    pub fn new(level: usize, seed: u64) -> Rocket {
        let level = level.min(2);
        let list = WORDS[level];
        let (word, clue) = list[Rng::new(seed).below(list.len())];
        Rocket {
            level,
            word,
            clue,
            guessed: String::new(),
            friend: None,
            hiding: false,
        }
    }

    pub fn load(v: Value) -> Option<Rocket> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let &(word, clue) = WORDS.get(s.level)?.iter().find(|(w, _)| *w == s.word)?;
        let mut seen = [false; 26];
        for b in s.guessed.bytes() {
            if !b.is_ascii_uppercase() || std::mem::replace(&mut seen[usize::from(b - b'A')], true)
            {
                return None;
            }
        }
        let friend_fits = match &s.friend {
            Some(w) => {
                let least = if s.hiding { 0 } else { SHORTEST };
                (least..=LONGEST).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_uppercase())
            }
            None => !s.hiding,
        };
        if !friend_fits || (s.hiding && !s.guessed.is_empty()) {
            return None;
        }
        let g = Rocket {
            level: s.level,
            word,
            clue,
            guessed: s.guessed,
            friend: s.friend,
            hiding: s.hiding,
        };
        (g.wrong() <= FUEL).then_some(g)
    }

    fn word(&self) -> &str {
        self.friend.as_deref().unwrap_or(self.word)
    }

    fn wrong(&self) -> usize {
        self.guessed
            .chars()
            .filter(|&c| !self.word().contains(c))
            .count()
    }

    fn found(&self) -> bool {
        self.word().chars().all(|c| self.guessed.contains(c))
    }

    fn over(&self) -> bool {
        !self.hiding && (self.found() || self.wrong() >= FUEL)
    }

    fn guess(&mut self, letter: u8) -> Reply {
        let c = char::from(letter);
        if let Some(w) = self.friend.as_mut().filter(|_| self.hiding) {
            if w.len() >= LONGEST {
                return Reply::Same;
            }
            w.push(c);
            return Reply::All;
        }
        if self.over() || self.guessed.contains(c) {
            return Reply::Same;
        }
        self.guessed.push(c);
        Reply::All
    }

    fn draw_sky(&self, f: &mut Fonts, c: &mut Canvas) {
        let ground = 740;
        block(c, Rect::new(BOARD.x, ground, BOARD.w, 8), INK);
        let x = 560;
        if self.found() && !self.hiding {
            rocket(c, x, ground - 190, 300, true);
            for (sx, sy, r) in [
                (200, 320, 26),
                (330, 520, 18),
                (840, 300, 22),
                (900, 560, 30),
                (130, 640, 16),
            ] {
                star(c, sx, sy, r);
            }
        } else {
            rocket(c, x, ground, 380, false);
            // The legs of the launch tower.
            for dx in [-190, -150] {
                line(c, (x + dx, ground), (x + dx, ground - 330), 8, INK);
            }
            for k in 0..6 {
                let y = ground - 55 * k;
                line(c, (x - 190, y), (x - 150, y - 55), 5, INK);
            }
        }
        // The fuel tank: full cells are fuel left.
        let left = FUEL - self.wrong();
        let tank = Rect::new(1090, 300, 170, 8 * 46 + 8);
        outline(c, tank, 6, INK);
        for i in 0..FUEL {
            let r = Rect::new(tank.x + 12, tank.y + 12 + i as i32 * 46, tank.w - 24, 38);
            if i >= FUEL - left {
                block(c, r, INK);
            } else {
                outline(c, r, 2, INK);
            }
        }
        let cx = (tank.x + tank.w / 2) as f32;
        let y = tank.bottom() as f32 + 6.0;
        let s = format!("Fuel: {left}");
        text_centre(f, c, Face::SansBold, 40.0, cx, y, 54.0, &s, INK);
    }
}

/// A five-pointed star.
fn star(c: &mut Canvas, x: i32, y: i32, r: i32) {
    let points: Vec<(f32, f32)> = (0..10)
        .map(|k| {
            let t = k as f32 * std::f32::consts::PI / 5.0;
            let r = if k % 2 == 0 {
                r as f32
            } else {
                r as f32 * 0.45
            };
            (x as f32 + r * t.sin(), y as f32 - r * t.cos())
        })
        .collect();
    fill(c, &Path::poly(&points, true), INK);
}

/// A rocket `h` high standing on `bottom`, with its flame when flying (the
/// flame hangs below `bottom`, about 0.6 `h` more).
fn rocket(c: &mut Canvas, x: i32, bottom: i32, h: i32, flying: bool) {
    let (x, b, h) = (x as f32, bottom as f32, h as f32);
    let thick = (h / 45.0).max(4.0);
    let foot = b - h * 0.14;
    let w = h * 0.17;
    let fin = |s: f32| {
        Path::poly(
            &[
                (x + s * w, foot - h * 0.30),
                (x + s * w * 2.1, b),
                (x + s * w, foot),
            ],
            true,
        )
    };
    fill(c, &fin(-1.0), INK);
    fill(c, &fin(1.0), INK);
    let mut body = vec![(x - w, foot), (x - w, b - h * 0.68)];
    for k in 1..10 {
        let t = k as f32 / 10.0;
        body.push((x - w * (1.0 - t * t), b - h * (0.68 + 0.32 * t)));
    }
    body.push((x, b - h));
    let mirrored: Vec<(f32, f32)> = body
        .iter()
        .rev()
        .map(|&(px, py)| (2.0 * x - px, py))
        .collect();
    body.extend(mirrored);
    let body = Path::poly(&body, true);
    fill(c, &body, PAPER);
    stroke(c, &body, Stroke::round(thick), INK);
    // Nose and window.
    line(
        c,
        ((x - w * 0.8) as i32, (b - h * 0.76) as i32),
        ((x + w * 0.8) as i32, (b - h * 0.76) as i32),
        thick as i32,
        INK,
    );
    ring(
        c,
        x as i32,
        (b - h * 0.55) as i32,
        (w * 0.6) as i32,
        thick as i32 + 3,
        INK,
    );
    block(
        c,
        Rect::new(
            (x - w * 0.6) as i32,
            foot as i32,
            (w * 1.2) as i32,
            (h * 0.05) as i32,
        ),
        INK,
    );
    if flying {
        // A black flame of three tongues with a white heart.
        let top = foot + h * 0.08;
        let at = |dx: f32, dy: f32| (x + dx * w, top + dy * h);
        let outer = [
            at(-0.7, 0.0),
            at(-1.1, 0.34),
            at(-0.45, 0.24),
            at(0.0, 0.58),
            at(0.45, 0.24),
            at(1.1, 0.34),
            at(0.7, 0.0),
        ];
        fill(c, &Path::poly(&outer, true), INK);
        let heart = [at(-0.3, 0.02), at(0.0, 0.3), at(0.3, 0.02)];
        fill(c, &Path::poly(&heart, true), PAPER);
    }
}

impl Game for Rocket {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        self.draw_sky(f, c);
        let clue = match (&self.friend, self.hiding) {
            (None, _) => self.clue,
            (_, true) => "Write a secret word. The one who guesses looks away!",
            _ => "A word that a friend hid for you",
        };
        let clue = text::lines(f, Face::Serif, 42.0, clue, 1200.0, 2);
        let top = if clue.len() > 1 { 764.0 } else { 794.0 };
        for (i, l) in clue.iter().enumerate() {
            let y = top + i as f32 * 58.0;
            text_centre(f, c, Face::Serif, 42.0, 702.0, y, 58.0, l, INK);
        }
        // One place to a letter; the missing ones show when the game is lost.
        let places = if self.hiding {
            LONGEST
        } else {
            self.word().len()
        };
        let n = places as i32;
        let w = (1220 / n).min(130);
        let mut x = 702 - n * w / 2;
        let lost = self.over() && !self.found();
        let written = self.word().chars().map(Some);
        for l in written.chain(std::iter::repeat(None)).take(places) {
            let r = Rect::new(x + 6, 900, w - 12, 130);
            block(c, Rect::new(r.x, r.bottom(), r.w, 8), INK);
            x += w;
            let Some(l) = l else {
                continue;
            };
            if self.hiding || self.guessed.contains(l) {
                centred(f, c, r, Face::SansBold, 88.0, &l.to_string(), INK);
            } else if lost {
                centred(f, c, r, Face::Serif, 80.0, &l.to_string(), INK);
                outline(c, r.grow(-2), 3, INK);
            }
        }
        for i in 0..26 {
            let l = char::from(b'A' + i as u8);
            let r = key(i);
            let tried = self.guessed.contains(l);
            let s = l.to_string();
            if tried && self.word().contains(l) {
                block(c, r, INK);
                centred(f, c, r, Face::SansBold, 64.0, &s, PAPER);
            } else if tried {
                // Used up: no frame, struck through.
                centred(f, c, r, Face::Sans, 56.0, &s, INK);
                let (x, y) = r.centre();
                line(c, (x - 44, y + 40), (x + 44, y - 40), 8, INK);
            } else {
                outline(c, r, 5, INK);
                centred(f, c, r, Face::SansBold, 64.0, &s, INK);
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        match i {
            Input::Tap(x, y) | Input::Up(x, y) => match key_at(x, y) {
                Some(l) => self.guess(l),
                None => Reply::Same,
            },
            _ => Reply::Same,
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        if !self.guessed.is_empty() {
            return Reply::Same;
        }
        match (n, &mut self.friend) {
            (0, None) => (self.friend, self.hiding) = (Some(String::new()), true),
            // Back to a word of Folio's.
            (0, _) => (self.friend, self.hiding) = (None, false),
            (1, Some(w)) if self.hiding && !w.is_empty() => {
                w.pop();
            }
            (2, Some(w)) if self.hiding && w.len() >= SHORTEST => self.hiding = false,
            _ => return Reply::Same,
        }
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        if !self.guessed.is_empty() {
            return Vec::new();
        }
        let friend = GameButton::new("A friend’s word").on(self.friend.is_some());
        if !self.hiding {
            return vec![friend];
        }
        let n = self.word().len();
        vec![
            friend,
            GameButton::new("Undo").enabled(n > 0),
            GameButton::new("Hide it").enabled(n >= SHORTEST),
        ]
    }

    fn status(&self) -> String {
        if self.hiding {
            return "Write the word, then tap Hide it.".into();
        }
        let left = FUEL - self.wrong();
        if self.found() {
            "Lift off! You found the word.".into()
        } else if left == 0 {
            format!("The rocket needs more fuel. The word was {}.", self.word())
        } else if self.guessed.is_empty() {
            match self.friend {
                None => "Read the clue and tap a letter.".into(),
                Some(_) => "Which letters are in it? Tap one.".into(),
            }
        } else if self
            .guessed
            .chars()
            .next_back()
            .is_some_and(|c| self.word().contains(c))
        {
            "Yes! That letter is in the word.".into()
        } else {
            format!("Not in this word. Fuel left: {left}.")
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.over() {
            return None;
        }
        let word = self.word();
        let o = if self.found() {
            Outcome::won(format!("The rocket flies! The word was {word}."))
        } else {
            Outcome::lost(format!("The rocket needs more fuel. The word was {word}."))
        };
        // A friend's word is not one of the level.
        Some(if self.friend.is_some() {
            o.uncounted()
        } else {
            o
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            word: self.word.into(),
            guessed: self.guessed.clone(),
            friend: self.friend.clone(),
            hiding: self.hiding,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let (x, _) = r.centre();
    rocket(c, x, r.y + r.h * 58 / 100, r.h * 54 / 100, true);
    star(c, r.x + 24, r.y + 36, 18);
    star(c, r.right() - 24, r.y + 80, 14);
    disc(c, r.right() - 30, r.y + 24, 6, INK);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::End;

    fn tap(g: &mut Rocket, l: char) -> Reply {
        let (x, y) = key(usize::from(l as u8 - b'A')).centre();
        g.input(Input::Down(x, y));
        g.input(Input::Tap(x, y))
    }

    #[test]
    fn every_level_has_sixty_good_words_with_clues() {
        let mut f = Fonts::new();
        let mut all = Vec::new();
        for list in WORDS {
            assert!(list.len() >= 60);
            for &(w, clue) in list {
                assert!((3..=11).contains(&w.len()), "{w}");
                assert!(w.bytes().all(|b| b.is_ascii_uppercase()), "{w}");
                assert!(!clue.to_uppercase().contains(w), "{w}: {clue}");
                let lines = text::lines(&mut f, Face::Serif, 42.0, clue, 1200.0, 2);
                assert!(lines.join(" ") == clue, "{w}: clue too long");
                all.push(w);
            }
        }
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n, "a word twice");
        for seed in 0..500 {
            for (level, list) in WORDS.iter().enumerate() {
                let g = Rocket::new(level, seed);
                assert!(list.contains(&(g.word, g.clue)));
            }
        }
    }

    #[test]
    fn the_keys_are_all_twenty_six_and_big() {
        for i in 0..26 {
            let r = key(i);
            let (x, y) = r.centre();
            assert_eq!(key_at(x, y), Some(b'A' + i as u8));
            assert!(r.w >= 90 && r.h >= 90);
            assert!(r.x >= BOARD.x && r.right() <= BOARD.right());
            assert!(r.bottom() <= BOARD.bottom());
        }
    }

    #[test]
    fn the_word_found_wins_and_eight_wrong_letters_lose() {
        for level in 0..3 {
            let mut g = Rocket::new(level, 4);
            for l in g.word.chars() {
                tap(&mut g, l);
                assert!(Rocket::load(g.save()).is_some());
            }
            assert_eq!(g.outcome().unwrap().end, End::Won);
            assert_eq!(tap(&mut g, 'Q'), Reply::Same);

            let mut g = Rocket::new(level, 4);
            let wrong: Vec<char> = ('A'..='Z').filter(|&c| !g.word.contains(c)).collect();
            for (i, &l) in wrong.iter().take(FUEL).enumerate() {
                assert!(g.outcome().is_none());
                assert_eq!(tap(&mut g, l), Reply::All);
                assert_eq!(tap(&mut g, l), Reply::Same, "once only");
                assert_eq!(g.wrong(), i + 1);
            }
            let o = g.outcome().unwrap();
            assert_eq!(o.end, End::Lost);
            assert!(o.text.contains(g.word));
        }
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let good = Rocket::new(0, 1).save();
        assert!(Rocket::load(good.clone()).is_some());
        for (key, bad) in [
            ("level", serde_json::json!(3)),
            ("word", serde_json::json!("NOTAWORD")),
            ("guessed", serde_json::json!("AA")),
            ("guessed", serde_json::json!("a1")),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(Rocket::load(v).is_none(), "{key}");
        }
        assert!(Rocket::load(Value::Null).is_none());
    }

    #[test]
    fn a_friend_hides_a_word() {
        let mut g = Rocket::new(0, 1);
        assert_eq!(g.act(0), Reply::All);
        for l in "PIZZAS".chars() {
            assert_eq!(tap(&mut g, l), Reply::All);
            assert!(g.outcome().is_none() && Rocket::load(g.save()).is_some());
        }
        g.act(1);
        assert_eq!(g.act(2), Reply::All);
        assert!(!g.status().contains("PIZZA") && g.word() == "PIZZA");
        assert_eq!(g.buttons().len(), 1);
        for l in ['P', 'I', 'Z', 'A'] {
            tap(&mut g, l);
        }
        let o = g.outcome().unwrap();
        assert!(o.end == End::Won && !o.counted && o.text.contains("PIZZA"));
        let mut g = Rocket::new(0, 1);
        g.act(0);
        tap(&mut g, 'A');
        assert_eq!(g.act(2), Reply::Same, "too short");
        g.act(0);
        assert!(g.friend.is_none() && !g.hiding);
    }
}
