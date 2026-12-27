//! Word groups: find the words that belong together. The words and the
//! groups are Folio's own; a game takes groups so that only one answer
//! fits.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::centred;
use super::party::key;
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::text::{fit_size, text_centre};
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "wordgroups",
    name: "Word groups",
    rule: "Find four words that belong together.",
    how_to: "Four words belong together, like four fruits. \
             Tap the four, then tap Check. \
             Take care: some words seem to fit in two groups. \
             Find every group to win.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Groups::new(level, seed)),
    load: |v| Groups::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// Name, the words shown, and more that fit too: those are never shown
/// beside this group.
type Set = (&'static str, &'static str, &'static str);

/// Things a small child knows.
const PLAIN: [Set; 26] = [
    ("Fruits", "APPLE BANANA ORANGE MANGO GRAPE PEAR PLUM KIWI LEMON CHERRY", "TOMATO"),
    ("Colours", "RED BLUE GREEN YELLOW PINK ORANGE BROWN BLACK WHITE PURPLE", "PLUM GOLD"),
    ("Farm animals", "COW PIG SHEEP GOAT HORSE HEN DUCK DONKEY", "LAMB CALF CHICK FOAL TURKEY DOG CAT"),
    ("Wild animals", "LION TIGER ZEBRA MONKEY GIRAFFE BEAR ELEPHANT WOLF", "FOX SEAL WHALE SHARK CUB DEER"),
    ("Sea animals", "FISH CRAB SHARK WHALE DOLPHIN OCTOPUS SEAL", "TURTLE"),
    ("Birds", "OWL CROW PARROT EAGLE ROBIN PENGUIN SWAN PEACOCK HEN DUCK", "KITE CHICK TURKEY"),
    ("Insects", "BEE ANT FLY MOTH WASP BEETLE CRICKET", "BUTTERFLY"),
    ("Clothes", "HAT SHIRT SOCK COAT SCARF SHOE DRESS SKIRT", "BOOT"),
    ("Parts of the body", "HAND FOOT NOSE EAR EYE KNEE ARM LEG HEAD HEART", "MOUTH"),
    ("Family", "MUM DAD SISTER BROTHER UNCLE AUNT COUSIN GRANDPA", "BABY"),
    ("In a school bag", "PEN PENCIL RULER BOOK CHALK GLUE RUBBER CRAYON", "LAPTOP"),
    ("They carry people", "CAR BUS TRAIN BIKE PLANE BOAT VAN SHIP", "HORSE ROCKET DONKEY SCOOTER ELEPHANT"),
    ("Weather", "RAIN SNOW WIND SUN CLOUD FOG STORM HAIL", "ICE"),
    ("Shapes", "CIRCLE SQUARE TRIANGLE STAR OVAL HEART CUBE DIAMOND", "MOON CROSS"),
    ("Numbers", "ONE TWO THREE FOUR FIVE SIX SEVEN EIGHT", ""),
    ("Food", "BREAD RICE CHEESE EGG SOUP PIZZA CAKE PASTA", "FISH LAMB APPLE BANANA ORANGE MANGO GRAPE PEAR PLUM KIWI LEMON CHERRY CARROT POTATO PEA ONION BEAN CORN CABBAGE BUTTER TOMATO CHOCOLATE CRAB DUCK MILK"),
    ("Drinks", "MILK WATER TEA JUICE COFFEE COLA LEMONADE COCOA", "SOUP"),
    ("In a room", "TABLE CHAIR BED SOFA DESK SHELF STOOL CUPBOARD", "LAMP DOOR"),
    ("Toys", "BALL DOLL KITE ROBOT TEDDY YOYO BLOCKS", "CAR TRAIN PLANE BOAT BUS"),
    ("Vegetables", "CARROT POTATO PEA ONION CABBAGE CORN BEAN SPINACH", "TOMATO"),
    ("Music", "DRUM PIANO GUITAR FLUTE VIOLIN TRUMPET HARP", "BELL TRIANGLE"),
    ("Sports", "FOOTBALL CRICKET TENNIS HOCKEY SWIMMING JUDO GOLF RUGBY", "CHESS"),
    ("In the kitchen", "SPOON FORK PLATE CUP BOWL PAN POT JUG", "KNIFE TABLE CHAIR GLASS CUPBOARD SHELF STOOL"),
    ("Days", "MONDAY TUESDAY FRIDAY SUNDAY SATURDAY THURSDAY", ""),
    ("In the sky at night", "MOON STAR PLANET COMET", "OWL ROCKET CLOUD MARS VENUS MOTH PLANE"),
    ("People at work", "DOCTOR TEACHER FARMER PILOT NURSE BAKER SAILOR", "COOK KING QUEEN"),
];

/// A little more to think.
const FINER: [Set; 24] = [
    ("Baby animals", "PUPPY KITTEN CALF LAMB FOAL CHICK CUB", "KID BABY"),
    ("Ways to move", "RUN JUMP HOP SKIP WALK SWIM CLIMB", "FLY RIDE MARCH SWIMMING ROW"),
    ("Big", "HUGE GIANT ENORMOUS VAST MASSIVE", ""),
    ("Small", "TINY LITTLE MINI TEENY WEE", ""),
    ("Happy", "GLAD JOLLY MERRY CHEERFUL JOYFUL", ""),
    ("Fast", "QUICK SPEEDY SWIFT RAPID HASTY", ""),
    ("Cold", "CHILLY ICY FROSTY FREEZING NIPPY", "SNOWY"),
    ("Parts of a tree", "ROOT LEAF BRANCH TRUNK BARK TWIG", ""),
    ("Parts of a book", "PAGE COVER CHAPTER INDEX TITLE", "LEAF"),
    ("Animals say it", "MOO WOOF MEOW OINK QUACK ROAR", "BARK CHEEP BUZZ"),
    ("Planets", "MARS VENUS EARTH SATURN JUPITER MERCURY", ""),
    ("Chess pieces", "KING QUEEN KNIGHT BISHOP ROOK PAWN", "CASTLE"),
    ("In a fairy tale", "PRINCE DRAGON CASTLE WITCH FAIRY GIANT KING", "QUEEN KNIGHT WOLF PRINCESS BEAR"),
    ("Water all round", "RIVER LAKE SEA OCEAN POND STREAM", "WATER RAIN"),
    ("Hello!", "HI HELLO NAMASTE HOLA BONJOUR CIAO", ""),
    ("Ways to cook", "BOIL FRY BAKE ROAST GRILL", "TOAST"),
    ("Precious stones", "RUBY PEARL DIAMOND EMERALD SAPPHIRE", "AMBER"),
    ("They tell the time", "CLOCK WATCH SUNDIAL HOURGLASS PHONE", "SUN"),
    ("They melt", "ICE BUTTER CHOCOLATE SNOWMAN CANDLE", "CHEESE SNOW HAIL ICICLE"),
    ("They have wings", "PLANE BAT EAGLE FAIRY BEE BUTTERFLY", "OWL CROW PARROT ROBIN PENGUIN SWAN PEACOCK HEN DUCK FLY MOTH WASP BEETLE CRICKET DRAGON CHICK"),
    ("They have stripes", "ZEBRA TIGER BEE FLAG WASP", "CROSSING SOCK SCARF SHIRT"),
    ("They have a shell", "EGG NUT SNAIL TURTLE CRAB", "TORTOISE COCONUT PEA"),
    ("In a hospital", "DOCTOR NURSE BED MEDICINE BANDAGE", "PATIENT"),
    ("In the garden", "ROSE LAWN SPADE HEDGE TULIP", "TREE BEE SNAIL ROBIN ROOT LEAF TWIG BEETLE BUTTERFLY SWING WASP ANT BRANCH POND WORM"),
];

/// Games with the words themselves.
const TRICKY: [Set; 24] = [
    ("They go before BALL", "FOOT SNOW BASKET EYE HAND BASE", ""),
    (
        "They go after SUN",
        "FLOWER SHINE LIGHT SET RISE BURN",
        "HAT GLASSES DAY BEAM DIAL FISH SHADE BATH",
    ),
    (
        "They go after RAIN",
        "BOW COAT DROP FALL FOREST",
        "STORM WATER CLOUD",
    ),
    (
        "They go before FISH",
        "STAR JELLY GOLD SWORD CAT CLOWN",
        "SHELL SUN ANGEL",
    ),
    ("They go after BED", "ROOM TIME SIDE BUG SPREAD", "ROCK"),
    (
        "They go before CAKE",
        "CUP PAN CHEESE FRUIT BIRTHDAY",
        "SPONGE CHOCOLATE CARROT FISH LEMON FAIRY",
    ),
    (
        "They go after BUTTER",
        "FLY CUP MILK FINGERS SCOTCH",
        "BEAN",
    ),
    (
        "They go before BOOK",
        "NOTE COOK STORY TEXT SCRAP",
        "HAND WORD PICTURE",
    ),
    (
        "They go after FIRE",
        "WORK PLACE FLY WOOD SIDE",
        "ENGINE ALARM BALL LIGHT BRANCH",
    ),
    (
        "They go after WATER",
        "FALL MELON PROOF COLOUR WHEEL",
        "FRONT BOTTLE LINE",
    ),
    ("They sound like a number", "WON TOO FOR ATE", "TO FORE"),
    (
        "They sound like a letter",
        "SEA TEA EYE PEA QUEUE WHY",
        "BEE ARE YOU OWE JAY OH EH",
    ),
    (
        "The same from both ends",
        "LEVEL NOON RADAR KAYAK MUM",
        "DAD EYE WOW POP MADAM EVE",
    ),
    (
        "An animal hides inside",
        "BOWL BRAT BEARD GOATEE COWARD CROWD",
        "PLANT SCATTER SEALED CATCH CHENILLE",
    ),
    (
        "They have keys",
        "PIANO LAPTOP MAP CAR LOCK",
        "DOOR PHONE COMPUTER HOUSE",
    ),
    (
        "They have teeth",
        "COMB SAW ZIP SHARK CROCODILE",
        "MOUTH TIGER LION WOLF DOG CAT BAT",
    ),
    (
        "You can catch it",
        "BALL COLD BUS FISH THIEF",
        "TRAIN FLY BUTTERFLY CRAB",
    ),
    (
        "You peel it",
        "BANANA ORANGE ONION STICKER POTATO",
        "MANGO KIWI EGG CARROT APPLE LEMON",
    ),
    (
        "They rhyme with SHOE",
        "BLUE GLUE ZOO NEW CHEW",
        "TWO TOO YOU QUEUE STEW FLEW WHO THROUGH",
    ),
    (
        "They rhyme with BEAR",
        "HAIR CHAIR SQUARE STAIR WEAR",
        "PEAR AIR HARE CARE FAIR MARE SHARE WHERE THERE",
    ),
    (
        "The first letter is silent",
        "KNEE WRITE GNOME HOUR KNIT WRIST",
        "KNIGHT KNIFE HONEST WRONG KNOCK",
    ),
    (
        "Add S for a new word",
        "TAR TOP PIN KEY LED WING",
        "OAR TABLE TICK TEAM MILE ICE NOW WE TALL LOW CAR NAIL PLATE HOP HIP ROOM POT",
    ),
    (
        "Things with a tail",
        "KITE COMET MOUSE PEACOCK COIN",
        "CAT HORSE DOG FISH LION TIGER MONKEY COW PIG PLANE SHARK WHALE BRAT",
    ),
    (
        "Two of the same letter",
        "BUBBLE MIRROR SUMMER PUPPET RABBIT",
        "BUTTER ENOUGH MIDDLE",
    ),
];

/// The groups of a level, and how many a game has.
fn sets(level: usize) -> Vec<&'static Set> {
    match level {
        0 => PLAIN.iter().collect(),
        1 => PLAIN.iter().chain(&FINER).collect(),
        _ => FINER.iter().chain(&TRICKY).collect(),
    }
}

const GROUPS: [usize; 3] = [3, 4, 4];

fn has(s: &Set, w: &str) -> bool {
    s.1.split(' ').chain(s.2.split(' ')).any(|x| x == w)
}

/// In how many ways can the words be shared out, four to each group? Stops
/// at two.
fn answers(groups: &[&Set], words: &[&str]) -> usize {
    fn go(fits: &[Vec<usize>], i: usize, left: &mut [usize]) -> usize {
        let Some(can) = fits.get(i) else {
            return 1;
        };
        let mut n = 0;
        for &g in can {
            if left[g] > 0 {
                left[g] -= 1;
                n += go(fits, i + 1, left);
                left[g] += 1;
                if n > 1 {
                    break;
                }
            }
        }
        n
    }
    let mut fits: Vec<Vec<usize>> = words
        .iter()
        .map(|w| (0..groups.len()).filter(|&g| has(groups[g], w)).collect())
        .collect();
    fits.sort_by_key(Vec::len);
    go(&fits, 0, &mut vec![4; groups.len()])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Said {
    Nothing,
    Yes,
    /// Three of the four belong together.
    Near,
    No,
    /// The name of a group, as a hint.
    Hint(u8),
}

#[derive(Serialize, Deserialize)]
struct Saved {
    /// The groups, as places in the list of the level.
    groups: Vec<usize>,
    /// The words of each group, four each.
    words: Vec<String>,
    /// The places of the words that are left.
    order: Vec<u8>,
    chosen: Vec<u8>,
    /// The groups found, in turn.
    found: Vec<u8>,
    misses: u32,
    said: Said,
    level: usize,
    rng: u64,
}

pub struct Groups {
    groups: Vec<usize>,
    words: Vec<&'static str>,
    order: Vec<u8>,
    chosen: Vec<u8>,
    found: Vec<u8>,
    misses: u32,
    said: Said,
    level: usize,
    rng: Rng,
}

const ROW: i32 = 262;
const KEY: Rect = Rect::new(BOARD.x + 420, BOARD.y + 1190, 400, 150);

impl Groups {
    pub fn new(level: usize, seed: u64) -> Groups {
        let level = level.min(2);
        let mut rng = Rng::new(seed);
        let list = sets(level);
        let n = GROUPS[level];
        let mut best: Option<(Vec<usize>, Vec<&'static str>)> = None;
        // On Hard a few words should fit two groups; the first good game of
        // some tries is taken.
        for _ in 0..200 {
            let mut all: Vec<usize> = (0..list.len()).collect();
            rng.shuffle(&mut all);
            all.truncate(n);
            let mut words: Vec<&'static str> = Vec::new();
            for &g in &all {
                let mut w: Vec<&str> = list[g].1.split(' ').collect();
                rng.shuffle(&mut w);
                w.retain(|w| !words.contains(w));
                w.truncate(4);
                words.extend(w);
            }
            let chosen: Vec<&Set> = all.iter().map(|&g| list[g]).collect();
            if words.len() != 4 * n || answers(&chosen, &words) != 1 {
                continue;
            }
            let double = words
                .iter()
                .filter(|w| chosen.iter().filter(|s| has(s, w)).count() > 1)
                .count();
            let good = match level {
                0 => double == 0,
                1 => double <= 2,
                _ => double >= 1,
            };
            if best.is_none() || good {
                best = Some((all, words));
            }
            if good {
                break;
            }
        }
        let (groups, words) = best.unwrap_or_else(|| {
            let words = |g: usize| list[g].1.split(' ').take(4);
            ((0..n).collect(), (0..n).flat_map(words).collect())
        });
        let mut order: Vec<u8> = (0..words.len() as u8).collect();
        rng.shuffle(&mut order);
        Groups {
            groups,
            words,
            order,
            chosen: Vec::new(),
            found: Vec::new(),
            misses: 0,
            said: Said::Nothing,
            level,
            rng,
        }
    }

    pub fn load(v: Value) -> Option<Groups> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let n = *GROUPS.get(s.level)?;
        let list = sets(s.level);
        if s.groups.len() != n || s.words.len() != 4 * n {
            return None;
        }
        let mut words = Vec::new();
        for (i, w) in s.words.iter().enumerate() {
            let set = list.get(s.groups[i / 4])?;
            words.push(set.1.split(' ').find(|x| x == w)?);
        }
        let all_new = |l: &[u8], most: usize| {
            let mut seen = vec![false; most];
            l.iter().all(|&i| {
                let new = seen.get_mut(usize::from(i));
                new.is_some_and(|n| !std::mem::replace(n, true))
            })
        };
        let left = 4 * (n - s.found.len().min(n));
        let odd = !all_new(&s.found, n)
            || s.found.len() > n
            || !all_new(&s.order, 4 * n)
            || s.order.len() != left
            || s.order.iter().any(|i| s.found.contains(&(i / 4)))
            || !all_new(&s.chosen, 4 * n)
            || s.chosen.len() > 4
            || s.chosen.iter().any(|i| !s.order.contains(i))
            || matches!(s.said, Said::Hint(g) if usize::from(g) >= n);
        (!odd).then_some(Groups {
            groups: s.groups,
            words,
            order: s.order,
            chosen: s.chosen,
            found: s.found,
            misses: s.misses,
            said: s.said,
            level: s.level,
            rng: Rng::new(s.rng),
        })
    }

    fn over(&self) -> bool {
        self.found.len() == self.groups.len()
    }
    fn title(&self, g: u8) -> &'static str {
        sets(self.level)[self.groups[usize::from(g)]].0
    }

    /// The tile of the word at place `k` of the ones left.
    fn tile(&self, k: usize) -> Rect {
        let row = (self.found.len() + k / 4) as i32;
        let w = BOARD.w / 4;
        Rect::new(
            BOARD.x + (k as i32 % 4) * w + 7,
            BOARD.y + 8 + row * ROW,
            w - 14,
            ROW - 16,
        )
    }

    fn check(&mut self) -> Reply {
        if self.chosen.len() != 4 {
            return Reply::Same;
        }
        let mut n = [0; 4];
        for i in &self.chosen {
            n[usize::from(i / 4)] += 1;
        }
        let g = (0..4).max_by_key(|&g| n[g]).unwrap_or(0) as u8;
        self.said = match n[usize::from(g)] {
            4 => {
                self.found.push(g);
                self.order.retain(|i| i / 4 != g);
                self.chosen.clear();
                Said::Yes
            }
            most => {
                self.misses += 1;
                if most == 3 {
                    Said::Near
                } else {
                    Said::No
                }
            }
        };
        Reply::All
    }
}

/// One line in a box, as big as fits.
fn fitted(f: &mut Fonts, c: &mut Canvas, r: Rect, s: &str, sizes: &[f32], ink: u8) {
    let (px, _) = fit_size(f, Face::SansBold, sizes, s, (r.w - 24) as f32, 1);
    centred(f, c, r, Face::SansBold, px, s, ink);
}

const SIZES: [f32; 6] = [56.0, 52.0, 48.0, 44.0, 40.0, 36.0];

impl Game for Groups {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        for (row, &g) in self.found.iter().enumerate() {
            let r = Rect::new(
                BOARD.x + 7,
                BOARD.y + 8 + row as i32 * ROW,
                BOARD.w - 14,
                ROW - 16,
            );
            block(c, r, INK);
            let y = r.y as f32 + 48.0;
            text_centre(
                f,
                c,
                Face::SerifBold,
                60.0,
                702.0,
                y,
                74.0,
                self.title(g),
                PAPER,
            );
            let words = &self.words[usize::from(g) * 4..usize::from(g) * 4 + 4];
            let s = words.join(",  ");
            let low = Rect::new(r.x, r.y + 134, r.w, 80);
            fitted(f, c, low, &s, &[44.0, 40.0, 36.0, 32.0], PAPER);
        }
        for (k, i) in self.order.iter().enumerate() {
            let r = self.tile(k);
            let on = self.chosen.contains(i);
            let p = Path::rounded(
                r.x as f32 + 3.0,
                r.y as f32 + 3.0,
                r.w as f32 - 6.0,
                r.h as f32 - 6.0,
                24.0,
            );
            if on {
                fill(c, &p, INK);
            }
            stroke(c, &p, Stroke::round(6.0), INK);
            let ink = if on { PAPER } else { INK };
            fitted(f, c, r, self.words[usize::from(*i)], &SIZES, ink);
        }
        if !self.over() {
            key(f, c, KEY, "Check", 64.0, self.chosen.len() == 4);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if self.over() {
            return Reply::Same;
        }
        if KEY.contains(x, y) {
            return self.check();
        }
        let hit = (0..self.order.len()).find(|&k| self.tile(k).contains(x, y));
        let Some(i) = hit.map(|k| self.order[k]) else {
            return Reply::Same;
        };
        if self.chosen.contains(&i) {
            self.chosen.retain(|c| *c != i);
        } else if self.chosen.len() == 4 {
            return Reply::Same;
        } else {
            self.chosen.push(i);
        }
        // A hint stays to be read while the four are looked for.
        if !matches!(self.said, Said::Hint(_)) {
            self.said = Said::Nothing;
        }
        Reply::All
    }

    fn act(&mut self, n: u8) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        match n {
            0 => {
                let old = self.order.clone();
                self.rng.shuffle(&mut self.order);
                if old == self.order {
                    self.order.rotate_left(1);
                }
            }
            1 if !self.chosen.is_empty() => self.chosen.clear(),
            2 => {
                let last = match self.said {
                    Said::Hint(g) => g + 1,
                    _ => 0,
                };
                let n = self.groups.len() as u8;
                let g = (0..n)
                    .map(|k| (last + k) % n)
                    .find(|g| !self.found.contains(g));
                match g.map(Said::Hint) {
                    Some(h) if h != self.said => self.said = h,
                    _ => return Reply::Same,
                }
            }
            _ => return Reply::Same,
        }
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        let on = !self.over();
        vec![
            GameButton::new("Shuffle").enabled(on),
            GameButton::new("Clear").enabled(on && !self.chosen.is_empty()),
            GameButton::new("Hint").enabled(on),
        ]
    }

    fn status(&self) -> String {
        match self.said {
            _ if self.over() => "All together!".into(),
            Said::Yes => format!("Yes: {}!", self.title(*self.found.last().unwrap_or(&0))),
            Said::Near => "So near! Three of them belong together.".into(),
            Said::No => "Not these four. Try others.".into(),
            Said::Hint(g) => format!("Look for: {}", self.title(g)),
            Said::Nothing => match self.chosen.len() {
                4 => "Tap Check.".into(),
                n => format!("{n} of 4 chosen"),
            },
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        let n = self.groups.len();
        self.over().then(|| {
            Outcome::won(match self.misses {
                0 => format!("All {n} groups, and not one miss!"),
                1 => format!("All {n} groups, with one miss."),
                m => format!("All {n} groups, with {m} misses."),
            })
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            groups: self.groups.clone(),
            words: self.words.iter().map(|w| (*w).into()).collect(),
            order: self.order.clone(),
            chosen: self.chosen.clone(),
            found: self.found.clone(),
            misses: self.misses,
            said: self.said,
            level: self.level,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// Sixteen tiles, four of them black.
fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let d = r.w / 4;
    for k in 0..16 {
        let q = Rect::new(r.x + k % 4 * d + 3, r.y + k / 4 * d + 3, d - 6, d - 6);
        if [2, 4, 9, 15].contains(&k) {
            block(c, q, INK);
        } else {
            outline(c, q, 4, INK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choose(g: &mut Groups, i: u8) -> Reply {
        let k = g.order.iter().position(|o| *o == i).unwrap();
        let (x, y) = g.tile(k).centre();
        g.input(Input::Tap(x, y))
    }

    fn check(g: &mut Groups) -> Reply {
        let (x, y) = KEY.centre();
        g.input(Input::Tap(x, y))
    }

    #[test]
    fn the_lists_are_clean() {
        for s in PLAIN.iter().chain(&FINER).chain(&TRICKY) {
            let mut w: Vec<&str> = s.1.split(' ').collect();
            assert!(w.len() >= 4, "{}", s.0);
            w.extend(s.2.split(' ').filter(|w| !w.is_empty()));
            let n = w.len();
            assert!(w
                .iter()
                .all(|w| w.len() <= 10 && w.bytes().all(|b| b.is_ascii_uppercase())));
            w.sort_unstable();
            w.dedup();
            assert_eq!(w.len(), n, "{}: twice", s.0);
        }
    }

    #[test]
    fn every_game_has_one_answer() {
        for level in [0, 1, 2] {
            for seed in 0..150 {
                let g = Groups::new(level, seed);
                let list = sets(level);
                let sets: Vec<&Set> = g.groups.iter().map(|&i| list[i]).collect();
                assert_eq!(answers(&sets, &g.words), 1);
                let mut w = g.words.clone();
                w.sort_unstable();
                w.dedup();
                assert_eq!(w.len(), 4 * GROUPS[level]);
            }
        }
    }

    #[test]
    fn finding_the_groups_wins() {
        for level in [0, 1, 2] {
            let mut g = Groups::new(level, 6);
            for i in [0, 1, 2, 4] {
                assert_eq!(choose(&mut g, i), Reply::All);
            }
            assert_eq!(choose(&mut g, 5), Reply::Same, "four are enough");
            check(&mut g);
            assert_eq!((g.said, g.misses), (Said::Near, 1));
            g.act(1);
            for k in 0..GROUPS[level] as u8 {
                g.act(2);
                assert!(g.status().starts_with("Look for"));
                g.act(0);
                for i in 0..4 {
                    choose(&mut g, k * 4 + i);
                }
                assert!(Groups::load(g.save()).is_some());
                assert_eq!(check(&mut g), Reply::All);
            }
            assert!(g.outcome().unwrap().text.contains("one miss"));
        }
    }
}
