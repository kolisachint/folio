# Adding a game

Edit only your own file here (and add files of your own if it needs more,
e.g. `maze/` with `maze.rs` as its root), and name it in `mod.rs`: as a
module, in `ALL`, and in one or two of the groups of the Games page (`WORDS`,
`PUZZLES`, `TOGETHER`, `LITTLE`; a group holds 18 at most). Nothing else in
the app needs to change. `four.rs` is the example.

In your file:

```rust
pub const ENTRY: Entry = Entry {
    id: "maze",                 // the module's name; the key in state/games.json
    name: "Maze",               // under 400 px at serif bold 40
    rule: "Find the way out.",  // one line
    how_to: "...",              // at most 4 short sentences
    levels: &["Easy", "Medium", "Hard"],   // one to three
    ready: true,                // shown on the Games page, and tested
    icon,                       // fn(&mut Fonts, &mut Canvas, Rect): black and white
    new: |level, seed| Box::new(Maze::new(level, seed)),
    load: |v| Maze::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};
```

and implement `Game` (see its docs in `mod.rs`).

- Draw only inside `BOARD` (1240 x 1368 at 82,236), on a white page. Black
  and white, serif bold, thick lines (4 px or more), no fine grays.
- Big targets: the players are ten and five. A cell to tap should be 90 px or more.
- No timers, no animation, no threads: something happens only in `input` and
  `act`. A move against the tablet is answered there, in under 300 ms on a
  1 GHz Cortex-A7.
- `Reply::Same` means nothing at all changed; `Dirty(r)` that the board
  changed only inside `r`. The tests check both.
- Randomness only from `rng::Rng`, seeded by `new`. Keep `rng.state()` in the
  save if more numbers are needed later.
- `save` holds all `load` needs, the level too; `load` returns `None` for
  anything odd. The app drops the save when the game has an outcome.
- A drag: `Down`, `Move`..., `Up`; a tap: `Down`, `Tap`. A game that only
  wants taps looks at `Tap` (and perhaps `Up`, for a finger that slid).
- The status line has 1324 px at sans 38. The app shows the end card from
  `outcome()`, the title by its kind ("You won!", "Good try. One more?",
  "A draw!") and Play again, Harder and All games.
- For two or more at one tablet: "Two players" or `party::SEATS` on a game
  button before the first move, and an outcome that is `uncounted`.
- `LITTLE` is for a child who does not read: the game must explain itself.
- Helpers: `board.rs` (`Grid`, `line`, `disc`, `ring`, `centred`, `Pad`),
  `duel.rs` (the tablet's search in games for two), `party.rs` (players,
  counters, dice, letter keys), `pics.rs` (small pictures), `lexicon.rs` (words)
  and the drawing kit in `crate::kit`. No new dependencies.
- Work of others: MIT or as free, named at the top of the file and in
  `THIRD_PARTY.md`, which goes into the kit.

To look at a game while making it, without a tablet:
`cargo run -p folio-remarkable --example games -- maze 0 1 out.png "tap 300 400"`.
Then run `cargo test -p folio-remarkable games` and play it in the app with
`remarkable/scripts/host_run.py`.
