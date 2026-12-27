//! Star battle: one star in every row, every column and every room, and no
//! two stars side by side. The puzzles were made for Folio, each with one
//! answer only.

use folio_layout::{Canvas, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{disc, line, Grid};
use super::party::star;
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, Path};
use crate::kit::shapes::outline;
use crate::kit::{block, Rect, INK};

pub const ENTRY: Entry = Entry {
    id: "starbattle",
    name: "Star battle",
    rule: "One star in every row, column and room.",
    how_to: "Every row, every column and every room with thick walls gets one star. \
             Two stars never touch, not even at a corner. \
             Tap a square once for a dot, no star here, and again for a star. \
             Drag over squares to fill them with dots.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Battle::new(level, seed)),
    load: |v| Battle::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// The rooms, row by row, a letter for each.
const EASY: [&str; 24] = [
    "abccdbbccdbbbedbbbedbbbed",
    "aabccaadccadddcaddddeeddd",
    "aaaabaaacbaadcbeadddddddd",
    "abbbbaabbbcccbbccdddceddd",
    "aabbbbabcbbdbbbbbbbebbbbb",
    "aaabbacbbbaaabdaeeeeaaaee",
    "aaaaabaaaaaacaaaaaadeeeee",
    "aabccaaaccaddccdddccdddde",
    "aaabbaacddaeeddaedddaeedd",
    "aaaaabcaaaccaddccccccccce",
    "aaaabaaaaaccaaaaaadaaeeee",
    "abbbbbbbbbbbbccddbeeddbee",
    "aaaabaacbbbbbbdbbbbbbbbeb",
    "aabccaaaccaaaacaadddeaadd",
    "abcccaccccaccccccccdccecc",
    "aabbbcbbbdcbbbdcbbbbccbeb",
    "aabbcaabbcadbbcaabccaaeee",
    "aabaacaaaacaaaacadddceedd",
    "abbbbacbbbdcbbedddeedddde",
    "aaaaabbcaabdeeeddeeedddee",
    "aabcdaaacdaaacdaeeddeeedd",
    "abcccacccdacccdaaceeaaeee",
    "abbbbbbbbbcbbddccccdcccee",
    "abbbbabbcbabbbbaadbbaadde",
];

const MEDIUM: [&str; 24] = [
    "abcddcabcddcaaccccccccceffeeeefffeee",
    "aabccaaabbaaaaaaadaeeeedaeeeefeeefff",
    "aaaaabcbddbbcbbbbbeebbbfeebbbfebbbbb",
    "abbbbbabbbbbcccbbbccddbbcceebfceeeef",
    "aabbbbaabbbbaabcddeefcddeefeddeeeeee",
    "aaabbbaaabbbaaacbbdeecfbdddffbddffbb",
    "aaaaaaabbaaacaaaaacaaaadeeeaadeeeffd",
    "aabbccaabbccadeeccaddcccacccffaaccff",
    "aaabbacaaaaacaaaadcefaadeefaaaeeeaaa",
    "aaaaaababaacbbbbdcbbbdddbeedddffeddd",
    "aaaaaabbaaccbdaaccbdeffcbbeffcbbbffc",
    "abbbbbaccddddccddddddddddeeddfdeeeef",
    "aaaabbaaaaaacaaaaacaaadaeefaddeffffd",
    "aabbccaabaddaaaadddeeedddedddfdddddf",
    "abccccabccccbbbbccbbbddcbbbbeebfffee",
    "aabbbbacbbbbacbbbbaabbbdaaeefdaaafff",
    "aabbbcaaaaccaaaaccaaaaadaefaadaeffff",
    "aaabbbccaabbaaaabbddaaebdddaebddddff",
    "abbbbbaccbbbdddbbbddddbeddddfeddfffe",
    "aaaaaabaaaccbaaaccbaaccdeeafcdeaafcd",
    "aabccdaabccdaaacccaaecccaaeeccaffccc",
    "abccccabddccadddddaaadeeaaadddaffddd",
    "abbbbcaabbccdeeffcddcffcddcccccccccc",
    "abbbbbacbbbbbcbbbbbbbdeeeeedefeeeeef",
];

const HARD: [&str; 24] = [
    "abcdeeeeabcddeeebbcceeeebbccfffebbbcfffebbbbffeeggbbffffbbbbhhff",
    "aabbccddaaaadcddaaadddddaaadddddaeedddddaeeffffdeeghffffeeghhfff",
    "aaaaabbbaccadbbbaccadbbbcccdddbecccdddbecccdfbbeccgdffffccgdhhff",
    "abbbbbbbaabbbbbbcdddddbecdddddeecddddffedddddeeeddghheeeggggggee",
    "aabbbbbcaabbbbccdbbebbffdbeeebffgggeeeefgggeehhhggggehhhggggehhh",
    "aaaabcccaadabcceafddbbceffddbbcdgffdddddggfdddddggggggdhgggggghh",
    "aaaaaaaabbaaaccdbeaaaaadeeeeeffdeeeeedddeeggggggehggggggehhggggg",
    "aabbccccaadbbcccaedbbcccaeeecccceeeecccceeeefcgheeeeffgheeeefhhh",
    "aaaabbbcdaaaeeecdaaaeeeefaaaeeeefaaeegghfaaegghhfaaegghhfffffhhh",
    "aaaaaabbaaaccbbbaaadddddaaaaadddaaaaeeddfaaaeeddffffeedghhffeedg",
    "aaaaabbbaaaabbccadaaaaaaedaaaaaaeeaaaffaeeegfffgeggggggggggggghh",
    "abbbbbccabbbbbbbbbbbbbbbbbbbbbbdeeebbbfdeeeeefffggeehfffgeeehfff",
    "aaaaabbbccaaaaabcccdaeeecffdaeeeffddeeeeffffeeeeggfffeeefffhheee",
    "aabbccbbaadbbbbeaadbbfeegfdfffeegfffffeegffffffeggffhhffggffffff",
    "abbccdeeaabaddeeaaaaadefaaaaddefgaaafeefgaffffffgghhffffgggfffff",
    "aabbbcccaaabbbbcaaaaccccadddeeecaddffdeeaadddddgaddddhggaadhhhhh",
    "aabbbcccaabbbbcbaabbbbbbaabbddebaabbbbebfbbbbggbffgggggbfhhggggb",
    "aaabbcccaaaabdccaaadddecaaddddeeaaddeeeeffeeeeggfeeeehhheeeehhhh",
    "abbbbbccabbbbbbbaddbdbbbaddddbbbebbbbbbfeeghbbbfeeghhbbbeggghhbb",
    "aaaaaabbaaaaaaabaaccacbbdcccacbedcccccfeggchcffegcchhffegccfffee",
    "aabcccccaabddcccaabddceeaaaacceeaaaaccccaffcccccaffcggccfffchhhc",
    "abbcddeeabbcddeeaaccdddeaacccceeaacceeeeaafcceegaafeeeegahhheeeg",
    "abbbbbccadbbbbceddddbbbedfdddgeefffgggegfffgggggfggggghhfffghhhh",
    "abbbbbccaabdbbcceabdbccceeeddffceeddggffeeddehhheeedehhheeeeeehh",
];

const SIZE: [usize; 3] = [5, 6, 8];

const DOT: u8 = 1;
const STAR: u8 = 2;

/// Puzzle `n` of a level, turned and mirrored in one of eight ways.
fn rooms(level: usize, n: usize, turn: usize) -> Vec<u8> {
    let size = SIZE[level];
    let s = [&EASY, &MEDIUM, &HARD][level][n].as_bytes();
    (0..size * size)
        .map(|i| {
            let (mut x, mut y) = (i % size, i / size);
            if turn & 1 != 0 {
                x = size - 1 - x;
            }
            if turn & 2 != 0 {
                y = size - 1 - y;
            }
            if turn & 4 != 0 {
                (x, y) = (y, x);
            }
            s[y * size + x] - b'a'
        })
        .collect()
}

/// The answer: the column of the star in each row. Stops at two answers and
/// gives them all.
fn answers(size: usize, rooms: &[u8]) -> Vec<Vec<usize>> {
    fn go(size: usize, rooms: &[u8], at: &mut Vec<usize>, used: u32, out: &mut Vec<Vec<usize>>) {
        let row = at.len();
        if row == size {
            out.push(at.clone());
            return;
        }
        for col in 0..size {
            let room = 1u32 << (16 + rooms[row * size + col]);
            let near = at.last().is_some_and(|&c| c.abs_diff(col) < 2);
            if near || used & (1 << col | room) != 0 {
                continue;
            }
            at.push(col);
            go(size, rooms, at, used | 1 << col | room, out);
            at.pop();
            if out.len() > 1 {
                return;
            }
        }
    }
    let mut out = Vec::new();
    go(size, rooms, &mut Vec::new(), 0, &mut out);
    out
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    puzzle: usize,
    turn: usize,
    cells: Vec<u8>,
    hints: u32,
    told: u8,
}

pub struct Battle {
    level: usize,
    puzzle: usize,
    turn: usize,
    rooms: Vec<u8>,
    right: Vec<usize>,
    cells: Vec<u8>,
    hints: u32,
    /// What the last hint did: 1 took a wrong star away, 2 put a star.
    told: u8,
    /// A drag that puts dots, or takes them away.
    drag: Option<(u8, Vec<u8>)>,
}

impl Battle {
    pub fn new(level: usize, seed: u64) -> Battle {
        let level = level.min(2);
        let mut rng = Rng::new(seed);
        Battle::at(level, rng.below(EASY.len()), rng.below(8))
    }

    fn at(level: usize, puzzle: usize, turn: usize) -> Battle {
        let size = SIZE[level];
        let rooms = rooms(level, puzzle, turn);
        Battle {
            level,
            puzzle,
            turn,
            right: answers(size, &rooms).pop().unwrap_or_default(),
            rooms,
            cells: vec![0; size * size],
            hints: 0,
            told: 0,
            drag: None,
        }
    }

    pub fn load(v: Value) -> Option<Battle> {
        let s: Saved = serde_json::from_value(v).ok()?;
        if s.level > 2 || s.puzzle >= EASY.len() || s.turn > 7 || s.told > 2 {
            return None;
        }
        let mut g = Battle::at(s.level, s.puzzle, s.turn);
        if s.cells.len() != g.cells.len() || s.cells.iter().any(|v| *v > STAR) {
            return None;
        }
        (g.cells, g.hints, g.told) = (s.cells, s.hints, s.told);
        (!g.over()).then_some(g)
    }

    fn size(&self) -> usize {
        SIZE[self.level]
    }
    fn grid(&self) -> Grid {
        let n = self.size();
        Grid::fit(Rect::new(BOARD.x, BOARD.y + 60, BOARD.w, BOARD.w), n, n)
    }
    fn stars(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.cells.len()).filter(|&i| self.cells[i] == STAR)
    }
    /// Two stars that cannot both stand.
    fn clash(&self, a: usize, b: usize) -> bool {
        let n = self.size();
        let (ax, ay, bx, by) = (a % n, a / n, b % n, b / n);
        a != b
            && (ax == bx
                || ay == by
                || self.rooms[a] == self.rooms[b]
                || (ax.abs_diff(bx) < 2 && ay.abs_diff(by) < 2))
    }
    fn wrong(&self, i: usize) -> bool {
        self.stars().any(|k| self.clash(i, k))
    }
    fn over(&self) -> bool {
        self.stars().count() == self.size() && !self.stars().any(|i| self.wrong(i))
    }
}

impl Game for Battle {
    fn draw(&self, _: &mut Fonts, c: &mut Canvas) {
        let g = self.grid();
        let n = self.size();
        g.lines(c, 2, 10);
        let all = g.rect();
        // The walls of the rooms, inside the edge.
        let wall = |c: &mut Canvas, x: i32, y: i32, w: i32, h: i32| {
            let (r, b) = ((x + w).min(all.right()), (y + h).min(all.bottom()));
            let (x, y) = (x.max(all.x), y.max(all.y));
            block(c, Rect::new(x, y, r - x, b - y), INK);
        };
        for i in 0..n * n {
            let (x, y) = (i % n, i / n);
            let r = g.cell(x, y);
            if x + 1 < n && self.rooms[i] != self.rooms[i + 1] {
                wall(c, r.right() - 5, r.y - 5, 11, r.h + 11);
            }
            if y + 1 < n && self.rooms[i] != self.rooms[i + n] {
                wall(c, r.x - 5, r.bottom() - 5, r.w + 11, 11);
            }
        }
        for (i, &v) in self.cells.iter().enumerate() {
            let r = g.cell(i % n, i / n);
            let (x, y) = r.centre();
            if v == DOT {
                disc(c, x, y, g.cell / 14, INK);
            } else if v == STAR {
                let s = g.cell as f32 * 0.36;
                fill(c, &star(x as f32, y as f32 + s * 0.06, s), INK);
                if self.wrong(i) {
                    outline(c, r.grow(-13), 5, INK);
                    let d = g.cell * 2 / 5;
                    line(c, (x - d, y + d), (x + d, y - d), 20, crate::kit::PAPER);
                    line(c, (x - d, y + d), (x + d, y - d), 8, INK);
                }
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        let n = self.size();
        let hit = |x, y| self.grid().hit(x, y).map(|(a, b)| b * n + a);
        match i {
            Input::Down(..) => {
                self.drag = None;
                Reply::Same
            }
            Input::Move(x, y) | Input::Up(x, y) => {
                let at = hit(x, y);
                if matches!(i, Input::Up(..)) && self.drag.is_none() {
                    return Reply::Same;
                }
                let mut reply = Reply::Same;
                if let Some(at) = at.filter(|&at| self.cells[at] != STAR) {
                    // The first square says whether dots come or go.
                    let old = &self.cells;
                    let (put, _) = self
                        .drag
                        .get_or_insert_with(|| (if old[at] == DOT { 0 } else { DOT }, old.clone()));
                    if self.cells[at] != *put {
                        self.cells[at] = *put;
                        self.told = 0;
                        reply = Reply::All;
                    }
                }
                if matches!(i, Input::Up(..)) {
                    self.drag = None;
                }
                reply
            }
            Input::Cancel => match self.drag.take() {
                Some((_, old)) if old != self.cells => {
                    self.cells = old;
                    Reply::All
                }
                _ => Reply::Same,
            },
            Input::Tap(x, y) => {
                let Some(at) = hit(x, y) else {
                    return Reply::Same;
                };
                self.cells[at] = (self.cells[at] + 1) % 3;
                self.told = 0;
                Reply::All
            }
        }
    }

    fn act(&mut self, k: u8) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        self.drag = None;
        let n = self.size();
        match k {
            0 => {
                if self.cells.iter().all(|v| *v == 0) {
                    return Reply::Same;
                }
                self.cells.fill(0);
                self.told = 0;
            }
            1 => {
                self.hints += 1;
                let good = |i: usize| self.right[i / n] == i % n;
                let bad = self.stars().find(|&i| !good(i));
                if let Some(i) = bad {
                    self.cells[i] = DOT;
                    self.told = 1;
                    return Reply::All;
                }
                let row = (0..n).find(|&r| self.cells[r * n + self.right[r]] != STAR);
                let Some(r) = row else {
                    return Reply::Same;
                };
                self.cells[r * n + self.right[r]] = STAR;
                self.told = 2;
            }
            _ => return Reply::Same,
        }
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        let on = !self.over();
        let any = self.cells.iter().any(|v| *v != 0);
        vec![
            GameButton::new("Clear").enabled(on && any),
            GameButton::new("Hint").enabled(on),
        ]
    }

    fn status(&self) -> String {
        let (n, all) = (self.stars().count(), self.size());
        if self.over() {
            return "Every star is in its place!".into();
        }
        match self.told {
            1 => return "One star was wrong. It is a dot now.".into(),
            2 => return "Here is a star for you.".into(),
            _ => {}
        }
        if self.stars().any(|i| self.wrong(i)) {
            return "Stars that are struck out are in each other’s way.".into();
        }
        format!("{n} of {all} stars")
    }

    fn outcome(&self) -> Option<Outcome> {
        self.over().then(|| {
            Outcome::won(match self.hints {
                0 => "All the stars, and not one hint!".to_string(),
                1 => "All the stars, with one hint.".into(),
                n => format!("All the stars, with {n} hints."),
            })
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            puzzle: self.puzzle,
            turn: self.turn,
            cells: self.cells.clone(),
            hints: self.hints,
            told: self.told,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let d = r.w / 3;
    let o = Rect::new(r.x + 1, r.y + 1, d * 3, d * 3);
    outline(c, o, 7, INK);
    for (x, y, w, h) in [(1, 0, 0, 2), (0, 2, 1, 0), (1, 1, 2, 0), (2, 1, 0, 2)] {
        // From the edge or the middle of another wall.
        let (dx, dy) = (if x == 0 { 0 } else { 3 }, if y == 0 { 0 } else { 3 });
        let (px, py) = (o.x + x * d - dx, o.y + y * d - dy);
        let (w, h) = (w * d + 5, h * d + 5);
        let q = Rect::new(px, py, w.min(o.right() - px), h.min(o.bottom() - py));
        block(c, q, INK);
    }
    for (x, y) in [(0, 1), (2, 0), (1, 2)] {
        let (cx, cy) = (o.x + x * d + d / 2, o.y + y * d + d / 2);
        let p: Path = star(cx as f32, cy as f32 + 1.0, d as f32 * 0.38);
        fill(c, &p, INK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_puzzle_has_one_answer() {
        for level in 0..3 {
            let size = SIZE[level];
            for n in 0..EASY.len() {
                for turn in 0..8 {
                    let r = rooms(level, n, turn);
                    assert_eq!(answers(size, &r).len(), 1, "{level} {n} {turn}");
                    for room in 0..size as u8 {
                        assert!(r.contains(&room));
                    }
                }
            }
        }
    }

    #[test]
    fn the_stars_win_and_a_clash_is_struck_out() {
        for level in 0..3 {
            let mut g = Battle::new(level, 5);
            let n = g.size();
            let tap = |g: &mut Battle, i: usize| {
                let (x, y) = g.grid().cell(i % n, i / n).centre();
                g.input(Input::Down(x, y));
                g.input(Input::Tap(x, y))
            };
            for _ in 0..2 {
                tap(&mut g, 0);
                tap(&mut g, 1);
            }
            assert!(g.wrong(0) && g.status().contains("struck"));
            for _ in 0..2 {
                g.act(1);
            }
            assert!(g.stars().all(|i| g.right[i / n] == i % n));
            g.act(0);
            for r in 0..n {
                assert!(g.outcome().is_none());
                assert!(Battle::load(g.save()).is_some());
                let i = r * n + g.right[r];
                tap(&mut g, i);
                tap(&mut g, i);
            }
            assert!(g.outcome().is_some());
        }
    }

    #[test]
    fn a_drag_puts_dots_and_a_cancel_takes_them_back() {
        let mut g = Battle::new(1, 3);
        let at = |g: &Battle, i: usize| g.grid().cell(i % 6, i / 6).centre();
        let (x, y) = at(&g, 0);
        g.input(Input::Down(x, y));
        for i in 0..5 {
            let (x, y) = at(&g, i);
            assert_eq!(g.input(Input::Move(x, y)), Reply::All);
        }
        assert_eq!(g.cells[..5], [DOT; 5]);
        g.input(Input::Cancel);
        assert_eq!(g.cells[..5], [0; 5]);
        let mut n = 0;
        while g.outcome().is_none() {
            g.act(1);
            n += 1;
            assert!(n < 20);
        }
    }
}
