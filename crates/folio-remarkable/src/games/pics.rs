//! Small drawings for the games a child plays without reading. Each is made
//! for a 60 x 60 box and drawn at any size, black on white or as a black
//! shape with white lines, and either way round.
//!
//! The first twenty are from PaperGames by Christopher Müller (MIT, see
//! `THIRD_PARTY.md` beside this file); the rest were drawn for Folio.

use folio_layout::Canvas;

use crate::kit::path::{fill, stroke, At, Path, Stroke};
use crate::kit::{Rect, INK, PAPER};
use Part::{Fill, Fine, Line, Pane, Spot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Animals,
    Vehicles,
    Plants,
    Home,
    Sky,
    Food,
}

#[derive(Debug, Clone, Copy)]
enum Part {
    /// An outlined shape: white, or black when the picture is dark.
    Fill(&'static str),
    /// A line of this width.
    Line(&'static str, f32),
    /// A thin line on a shape: white when the picture is dark.
    Fine(&'static str),
    /// A window: always white.
    Pane(&'static str),
    /// An eye: white when the picture is dark.
    Spot(&'static str),
}

#[derive(Debug, Clone, Copy)]
pub struct Pic {
    pub name: &'static str,
    pub group: Group,
    /// It looks different in a mirror.
    pub turns: bool,
    parts: &'static [Part],
}

/// How a picture is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Look {
    pub dark: bool,
    pub mirror: bool,
}

pub const COUNT: usize = 37;

pub static PICS: [Pic; COUNT] = [
    Pic {
        name: "fish",
        group: Group::Animals,
        turns: true,
        parts: &[
            Fill("M40 30L56 16V44Z"),
            Fill("M7 30a19 12 0 1 0 38 0a19 12 0 1 0 -38 0Z"),
            Fill("M16 20Q24 6 34 19Z"),
            Spot("M11.6 27a2.4 2.4 0 1 0 4.8 0a2.4 2.4 0 1 0 -4.8 0Z"),
            Fine("M33 22Q37 30 33 38"),
        ],
    },
    Pic {
        name: "bird",
        group: Group::Animals,
        turns: true,
        parts: &[
            Fill("M14 28L2 20L5 36Z"),
            Fill("M11 33a17 12 0 1 0 34 0a17 12 0 1 0 -34 0Z"),
            Fill("M33 20a9 9 0 1 0 18 0a9 9 0 1 0 -18 0Z"),
            Fill("M50 18L58 22L50 25Z"),
            Line("M26 45L24 55M32 45L34 55M20 55H28M30 55H38", 3.0),
            Spot("M41.8 18a2.2 2.2 0 1 0 4.4 0a2.2 2.2 0 1 0 -4.4 0Z"),
            Fine("M20 30Q28 38 36 28"),
        ],
    },
    Pic {
        name: "cat",
        group: Group::Animals,
        turns: true,
        parts: &[
            Line("M40 50C58 52 58 34 50 30", 6.0),
            Fill("M15 42a14 14 0 1 0 28 0a14 14 0 1 0 -28 0Z"),
            Fill("M18 20a11 11 0 1 0 22 0a11 11 0 1 0 -22 0Z"),
            Fill("M19 16L20 3L29 11ZM39 16L38 3L29 11Z"),
            Spot("M23 19a2 2 0 1 0 4 0a2 2 0 1 0 -4 0Z"),
            Spot("M31 19a2 2 0 1 0 4 0a2 2 0 1 0 -4 0Z"),
            Fine("M27 25H31M29 22V25M20 24L14 23M20 27L14 29M38 24L44 23M38 27L44 29"),
        ],
    },
    Pic {
        name: "snail",
        group: Group::Animals,
        turns: true,
        parts: &[
            Fill("M9.5 40H44.5A5.5 5.5 0 0 1 50 45.5V45.5A5.5 5.5 0 0 1 44.5 51H9.5A5.5 5.5 0 0 1 4 45.5V45.5A5.5 5.5 0 0 1 9.5 40Z"),
            Fill("M46 35a6 6 0 1 0 12 0a6 6 0 1 0 -12 0Z"),
            Line("M51 30L48 17M55 31L58 19", 3.0),
            Fill("M11 29a15 15 0 1 0 30 0a15 15 0 1 0 -30 0Z"),
            Spot("M45.6 17a2.4 2.4 0 1 0 4.8 0a2.4 2.4 0 1 0 -4.8 0Z"),
            Spot("M55.6 19a2.4 2.4 0 1 0 4.8 0a2.4 2.4 0 1 0 -4.8 0Z"),
            Fine("M26 29m0 0a3 3 0 1 1 4 3a8 8 0 1 1-9-8"),
        ],
    },
    Pic {
        name: "turtle",
        group: Group::Animals,
        turns: true,
        parts: &[
            Fill("M2 42L8 38L10 46Z"),
            Fill("M16 40H19A4 4 0 0 1 23 44V48A4 4 0 0 1 19 52H16A4 4 0 0 1 12 48V44A4 4 0 0 1 16 40Z"),
            Fill("M40 40H43A4 4 0 0 1 47 44V48A4 4 0 0 1 43 52H40A4 4 0 0 1 36 48V44A4 4 0 0 1 40 40Z"),
            Fill("M46.5 33a6.5 6.5 0 1 0 13 0a6.5 6.5 0 1 0 -13 0Z"),
            Fill("M6 42Q6 14 30 14Q54 14 54 42Z"),
            Spot("M53 31a2 2 0 1 0 4 0a2 2 0 1 0 -4 0Z"),
            Fine("M18 42Q20 26 30 24M30 24Q40 26 42 42M30 24V42"),
        ],
    },
    Pic {
        name: "car",
        group: Group::Vehicles,
        turns: true,
        parts: &[
            Fill("M3 42V34Q3 30 8 29L17 28L24 16H43L51 28L55 29Q58 31 58 35V42Z"),
            Fill("M8 43a8 8 0 1 0 16 0a8 8 0 1 0 -16 0Z"),
            Fill("M38 43a8 8 0 1 0 16 0a8 8 0 1 0 -16 0Z"),
            Pane("M22 28L27 19H34V28ZM37 28V19H41L47 28Z"),
            Spot("M13.5 43a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0 -5 0Z"),
            Spot("M43.5 43a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0 -5 0Z"),
        ],
    },
    Pic {
        name: "boat",
        group: Group::Vehicles,
        turns: true,
        parts: &[
            Line("M30 6V44", 3.0),
            Fill("M33 9V40L54 40Z"),
            Fill("M27 17V40L12 40Z"),
            Fill("M4 44H56L47 56H13Z"),
            Fine("M12 49H46"),
        ],
    },
    Pic {
        name: "rocket",
        group: Group::Vehicles,
        turns: false,
        parts: &[
            Fill("M24 46L30 58L36 46Z"),
            Fill("M19 32L8 48L19 44ZM41 32L52 48L41 44Z"),
            Fill("M30 3Q43 14 43 38H17Q17 14 30 3Z"),
            Fill("M25 38H35A2 2 0 0 1 37 40V43A2 2 0 0 1 35 45H25A2 2 0 0 1 23 43V40A2 2 0 0 1 25 38Z"),
            Pane("M25 22a5 5 0 1 0 10 0a5 5 0 1 0 -10 0Z"),
        ],
    },
    Pic {
        name: "plane",
        group: Group::Vehicles,
        turns: true,
        parts: &[
            Fill("M10 30L3 12H14L22 30Z"),
            Fill("M22 34L12 53H24L38 34Z"),
            Fill("M3 31a27 7.5 0 1 0 54 0a27 7.5 0 1 0 -54 0Z"),
            Fine("M44 28H52M36 28H40"),
        ],
    },
    Pic {
        name: "bike",
        group: Group::Vehicles,
        turns: true,
        parts: &[
            Line("M2 41a11 11 0 1 0 22 0a11 11 0 1 0 -22 0Z", 3.0),
            Line("M36 41a11 11 0 1 0 22 0a11 11 0 1 0 -22 0Z", 3.0),
            Line("M13 41L26 41L36 20L47 41M26 41L22 22M36 20L42 14H50M18 21H27", 3.0),
            Spot("M10.4 41a2.6 2.6 0 1 0 5.2 0a2.6 2.6 0 1 0 -5.2 0Z"),
            Spot("M44.4 41a2.6 2.6 0 1 0 5.2 0a2.6 2.6 0 1 0 -5.2 0Z"),
            Fine("M13 41L7 33M13 41L19 49M47 41L41 33M47 41L53 49"),
        ],
    },
    Pic {
        name: "tree",
        group: Group::Plants,
        turns: true,
        parts: &[
            Fill("M25 34H35V56H25Z"),
            Fill("M7 28a13 13 0 1 0 26 0a13 13 0 1 0 -26 0Z"),
            Fill("M24 24a15 15 0 1 0 30 0a15 15 0 1 0 -30 0Z"),
            Fill("M17 14a12 12 0 1 0 24 0a12 12 0 1 0 -24 0Z"),
        ],
    },
    Pic {
        name: "flower",
        group: Group::Plants,
        turns: true,
        parts: &[
            Line("M30 24V58", 3.0),
            Fill("M30 46Q44 42 48 32Q36 34 30 46Z"),
            Fill("M23.5 7a6.5 6.5 0 1 0 13 0a6.5 6.5 0 1 0 -13 0Z"),
            Fill("M33.5 14a6.5 6.5 0 1 0 13 0a6.5 6.5 0 1 0 -13 0Z"),
            Fill("M30.5 25a6.5 6.5 0 1 0 13 0a6.5 6.5 0 1 0 -13 0Z"),
            Fill("M16.5 25a6.5 6.5 0 1 0 13 0a6.5 6.5 0 1 0 -13 0Z"),
            Fill("M13.5 14a6.5 6.5 0 1 0 13 0a6.5 6.5 0 1 0 -13 0Z"),
            Fill("M24 17a6 6 0 1 0 12 0a6 6 0 1 0 -12 0Z"),
            Spot("M27.4 17a2.6 2.6 0 1 0 5.2 0a2.6 2.6 0 1 0 -5.2 0Z"),
        ],
    },
    Pic {
        name: "mushroom",
        group: Group::Plants,
        turns: false,
        parts: &[
            Fill("M28 28H32A7 7 0 0 1 39 35V47A7 7 0 0 1 32 54H28A7 7 0 0 1 21 47V35A7 7 0 0 1 28 28Z"),
            Fill("M3 32Q3 6 30 6Q57 6 57 32Z"),
            Pane("M14.8 22a3.2 3.2 0 1 0 6.4 0a3.2 3.2 0 1 0 -6.4 0Z"),
            Pane("M28.8 15a3.2 3.2 0 1 0 6.4 0a3.2 3.2 0 1 0 -6.4 0Z"),
            Pane("M39.8 25a3.2 3.2 0 1 0 6.4 0a3.2 3.2 0 1 0 -6.4 0Z"),
        ],
    },
    Pic {
        name: "leaf",
        group: Group::Plants,
        turns: true,
        parts: &[
            Fill("M10 50Q4 12 54 6Q56 46 10 50Z"),
            Line("M10 50L2 58", 3.0),
            Fine("M10 50Q26 32 46 14M24 36L24 24M32 28L44 28M18 42L12 34"),
        ],
    },
    Pic {
        name: "apple",
        group: Group::Plants,
        turns: true,
        parts: &[
            Fill("M30 16Q40 8 50 18Q58 28 52 42Q46 56 36 54Q30 52 24 54Q14 56 8 42Q2 28 10 18Q20 8 30 16Z"),
            Line("M30 16Q30 9 34 3", 3.0),
            Fill("M34 10Q42 0 52 6Q44 14 34 10Z"),
            Fine("M14 26Q16 20 21 19"),
        ],
    },
    Pic {
        name: "house",
        group: Group::Home,
        turns: true,
        parts: &[
            Fill("M38 8H47V24H38Z"),
            Fill("M9 28H51V55H9Z"),
            Fill("M3 30L30 6L57 30Z"),
            Pane("M14 38H24V55H14Z"),
            Pane("M32 36H43V46H32Z"),
        ],
    },
    Pic {
        name: "cup",
        group: Group::Home,
        turns: true,
        parts: &[
            Line("M43 22H48Q57 22 57 31Q57 40 46 42", 3.0),
            Fill("M8 16H44V36Q44 52 26 52Q8 52 8 36Z"),
            Fill("M8.5 52H43.5A2.5 2.5 0 0 1 46 54.5V54.5A2.5 2.5 0 0 1 43.5 57H8.5A2.5 2.5 0 0 1 6 54.5V54.5A2.5 2.5 0 0 1 8.5 52Z"),
            Fine("M14 24H38"),
        ],
    },
    Pic {
        name: "key",
        group: Group::Home,
        turns: true,
        parts: &[
            Line("M24 30H56", 7.0),
            Line("M45 33V42M54 33V39", 6.0),
            Fill("M3 30a11 11 0 1 0 22 0a11 11 0 1 0 -22 0Z"),
            Pane("M7.5 30a4.5 4.5 0 1 0 9 0a4.5 4.5 0 1 0 -9 0Z"),
        ],
    },
    Pic {
        name: "umbrella",
        group: Group::Home,
        turns: true,
        parts: &[
            Line("M30 30V50Q30 57 23 57Q18 57 18 52", 3.0),
            Fill("M3 30Q3 5 30 5Q57 5 57 30Q48 23 41 30Q35 23 30 30Q25 23 19 30Q12 23 3 30Z"),
            Fine("M30 6V28M20 8Q14 18 19 28M40 8Q46 18 41 28"),
        ],
    },
    Pic {
        name: "chair",
        group: Group::Home,
        turns: true,
        parts: &[
            Fill("M12 4H15A2 2 0 0 1 17 6V32A2 2 0 0 1 15 34H12A2 2 0 0 1 10 32V6A2 2 0 0 1 12 4Z"),
            Fill("M12 30H46A2 2 0 0 1 48 32V35A2 2 0 0 1 46 37H12A2 2 0 0 1 10 35V32A2 2 0 0 1 12 30Z"),
            Fill("M10 37H16V56H10Z"),
            Fill("M42 37H48V56H42Z"),
        ],
    },
    Pic {
        name: "dog",
        group: Group::Animals,
        turns: true,
        parts: &[
            Fill("M44 40Q56 38 57 26 L51 28 Q50 34 42 34Z"),
            Fill("M11 42a17 13 0 1 0 34 0a17 13 0 1 0 -34 0Z"),
            Fill("M16 46H19A2 2 0 0 1 21 48V55A2 2 0 0 1 19 57H16A2 2 0 0 1 14 55V48A2 2 0 0 1 16 46Z"),
            Fill("M36 46H39A2 2 0 0 1 41 48V55A2 2 0 0 1 39 57H36A2 2 0 0 1 34 55V48A2 2 0 0 1 36 46Z"),
            Fill("M7 22a13 12 0 1 0 26 0a13 12 0 1 0 -26 0Z"),
            Fill("M9 14Q2 18 5 32Q11 33 12 22Z"),
            Fill("M30 13Q38 16 36 31Q30 33 28 22Z"),
            Spot("M14 20a2 2 0 1 0 4 0a2 2 0 1 0 -4 0Z"),
            Spot("M23 20a2 2 0 1 0 4 0a2 2 0 1 0 -4 0Z"),
            Spot("M17 27a3 2.2 0 1 0 6 0a3 2.2 0 1 0 -6 0Z"),
            Fine("M20 29V32M16 32Q20 35 24 32"),
        ],
    },
    Pic {
        name: "pig",
        group: Group::Animals,
        turns: true,
        parts: &[
            Fill("M50 30Q58 28 56 20"),
            Fill("M11 34a21 15 0 1 0 42 0a21 15 0 1 0 -42 0Z"),
            Fill("M20 44H23A2 2 0 0 1 25 46V53A2 2 0 0 1 23 55H20A2 2 0 0 1 18 53V46A2 2 0 0 1 20 44Z"),
            Fill("M40 44H43A2 2 0 0 1 45 46V53A2 2 0 0 1 43 55H40A2 2 0 0 1 38 53V46A2 2 0 0 1 40 44Z"),
            Fill("M4 27a13 12 0 1 0 26 0a13 12 0 1 0 -26 0Z"),
            Fill("M8 18L5 7L16 14ZM20 14L29 7L27 19Z"),
            Spot("M11.2 24a1.8 1.8 0 1 0 3.6 0a1.8 1.8 0 1 0 -3.6 0Z"),
            Spot("M20.2 24a1.8 1.8 0 1 0 3.6 0a1.8 1.8 0 1 0 -3.6 0Z"),
            Pane("M11 31a6 4 0 1 0 12 0a6 4 0 1 0 -12 0Z"),
            Spot("M13.8 31a1.2 1.2 0 1 0 2.4 0a1.2 1.2 0 1 0 -2.4 0Z"),
            Spot("M17.8 31a1.2 1.2 0 1 0 2.4 0a1.2 1.2 0 1 0 -2.4 0Z"),
        ],
    },
    Pic {
        name: "bee",
        group: Group::Animals,
        turns: true,
        parts: &[
            Fill("M15 16a9 12 0 1 0 18 0a9 12 0 1 0 -18 0Z"),
            Fill("M30 16a9 12 0 1 0 18 0a9 12 0 1 0 -18 0Z"),
            Fill("M11 35a21 14 0 1 0 42 0a21 14 0 1 0 -42 0Z"),
            Line("M14 25L8 15M19 23L15 12", 3.0),
            Fine("M28 22V48M37 22V48M45 25V45"),
            Spot("M14.6 33a2.4 2.4 0 1 0 4.8 0a2.4 2.4 0 1 0 -4.8 0Z"),
            Fine("M53 35L58 35"),
        ],
    },
    Pic {
        name: "sun",
        group: Group::Sky,
        turns: false,
        parts: &[
            Fill("M16 30a14 14 0 1 0 28 0a14 14 0 1 0 -28 0Z"),
            Line("M30 3V10M30 50V57M3 30H10M50 30H57M11 11L16 16M44 44L49 49M49 11L44 16M16 44L11 49", 3.0),
            Spot("M23.2 28a1.8 1.8 0 1 0 3.6 0a1.8 1.8 0 1 0 -3.6 0Z"),
            Spot("M33.2 28a1.8 1.8 0 1 0 3.6 0a1.8 1.8 0 1 0 -3.6 0Z"),
            Fine("M24 34Q30 39 36 34"),
        ],
    },
    Pic {
        name: "star",
        group: Group::Sky,
        turns: false,
        parts: &[
            Fill("M30 3L37.6 21.5L57.5 23L42.3 35.9L47 55.3L30 44.8L13 55.3L17.7 35.9L2.5 23L22.4 21.5Z"),
            Spot("M23.2 28a1.8 1.8 0 1 0 3.6 0a1.8 1.8 0 1 0 -3.6 0Z"),
            Spot("M33.2 28a1.8 1.8 0 1 0 3.6 0a1.8 1.8 0 1 0 -3.6 0Z"),
            Fine("M25 34Q30 38 35 34"),
        ],
    },
    Pic {
        name: "moon",
        group: Group::Sky,
        turns: true,
        parts: &[
            Fill("M40 5A27 27 0 1 0 55 42A23 23 0 0 1 40 5Z"),
            Spot("M18.2 26a1.8 1.8 0 1 0 3.6 0a1.8 1.8 0 1 0 -3.6 0Z"),
            Fine("M14 38Q20 42 26 38"),
        ],
    },
    Pic {
        name: "bus",
        group: Group::Vehicles,
        turns: true,
        parts: &[
            Fill("M8 12H52A5 5 0 0 1 57 17V40A5 5 0 0 1 52 45H8A5 5 0 0 1 3 40V17A5 5 0 0 1 8 12Z"),
            Fill("M9 46a7 7 0 1 0 14 0a7 7 0 1 0 -14 0Z"),
            Fill("M37 46a7 7 0 1 0 14 0a7 7 0 1 0 -14 0Z"),
            Pane("M8 18H18V28H8Z"),
            Pane("M21 18H31V28H21Z"),
            Pane("M34 18H44V28H34Z"),
            Pane("M47 18H54V36H47Z"),
            Fine("M3 35H45"),
            Spot("M13.8 46a2.2 2.2 0 1 0 4.4 0a2.2 2.2 0 1 0 -4.4 0Z"),
            Spot("M41.8 46a2.2 2.2 0 1 0 4.4 0a2.2 2.2 0 1 0 -4.4 0Z"),
        ],
    },
    Pic {
        name: "egg",
        group: Group::Food,
        turns: false,
        parts: &[
            Fill("M30 5Q48 22 48 38Q48 56 30 56Q12 56 12 38Q12 22 30 5Z"),
            Fine("M22 20Q17 28 18 36"),
        ],
    },
    Pic {
        name: "cake",
        group: Group::Food,
        turns: false,
        parts: &[
            Line("M30 10V20", 3.0),
            Fill("M30 2Q35 7 30 11Q25 7 30 2Z"),
            Fill("M13 20H47A3 3 0 0 1 50 23V33A3 3 0 0 1 47 36H13A3 3 0 0 1 10 33V23A3 3 0 0 1 13 20Z"),
            Fill("M7 36H53A3 3 0 0 1 56 39V52A3 3 0 0 1 53 55H7A3 3 0 0 1 4 52V39A3 3 0 0 1 7 36Z"),
            Fine("M10 27Q15 33 20 27Q25 33 30 27Q35 33 40 27Q45 33 50 27M4 44Q10 50 17 44Q23 50 30 44Q36 50 43 44Q49 50 56 44"),
        ],
    },
    Pic {
        name: "hat",
        group: Group::Home,
        turns: false,
        parts: &[
            Fill("M15 40Q12 10 22 8Q30 12 38 8Q48 10 45 40Z"),
            Fill("M2 42Q30 30 58 42Q52 53 30 53Q8 53 2 42Z"),
            Fine("M15 34Q30 27 45 34"),
        ],
    },
    Pic {
        name: "ball",
        group: Group::Home,
        turns: false,
        parts: &[
            Fill("M5 30a25 25 0 1 0 50 0a25 25 0 1 0 -50 0Z"),
            Fine("M30 5Q14 30 30 55M30 5Q46 30 30 55M5 30H55"),
        ],
    },
    Pic {
        name: "book",
        group: Group::Home,
        turns: false,
        parts: &[
            Fill("M30 14Q18 6 4 10V48Q18 44 30 52Q42 44 56 48V10Q42 6 30 14Z"),
            Fine("M30 14V52M10 18Q18 17 25 21M10 27Q18 26 25 30M10 36Q18 35 25 39M50 18Q42 17 35 21M50 27Q42 26 35 30M50 36Q42 35 35 39"),
        ],
    },
    Pic {
        name: "bed",
        group: Group::Home,
        turns: true,
        parts: &[
            Fill("M5 12H8A2 2 0 0 1 10 14V50A2 2 0 0 1 8 52H5A2 2 0 0 1 3 50V14A2 2 0 0 1 5 12Z"),
            Fill("M52 26H55A2 2 0 0 1 57 28V50A2 2 0 0 1 55 52H52A2 2 0 0 1 50 50V28A2 2 0 0 1 52 26Z"),
            Fill("M10 32H50V45H10Z"),
            Fill("M16 24H22A4 4 0 0 1 26 28V29A4 4 0 0 1 22 33H16A4 4 0 0 1 12 29V28A4 4 0 0 1 16 24Z"),
            Fine("M26 32Q30 39 26 45"),
        ],
    },
    Pic {
        name: "pen",
        group: Group::Home,
        turns: true,
        parts: &[
            Fill("M10 50L14 36L44 6L54 16L24 46Z"),
            Fine("M14 36L24 46M38 12L48 22"),
            Spot("M10 50L12 44L16 48Z"),
        ],
    },
    Pic {
        name: "box",
        group: Group::Home,
        turns: false,
        parts: &[
            Fill("M6 22L30 32V57L6 46Z"),
            Fill("M54 22L30 32V57L54 46Z"),
            Fill("M6 22L30 13L54 22L30 32Z"),
            Fill("M6 22L30 13L22 5L1 14Z"),
            Fill("M54 22L30 13L38 5L59 14Z"),
        ],
    },
    Pic {
        name: "kite",
        group: Group::Home,
        turns: true,
        parts: &[
            Line("M30 42Q38 48 30 52Q24 55 30 58", 3.0),
            Fill("M30 2L50 20L30 43L10 20Z"),
            Fine("M30 2V43M10 20H50"),
        ],
    },
    Pic {
        name: "bell",
        group: Group::Home,
        turns: false,
        parts: &[
            Fill("M25 51a5 5 0 1 0 10 0a5 5 0 1 0 -10 0Z"),
            Fill("M30 6Q46 8 46 28Q46 40 54 47H6Q14 40 14 28Q14 8 30 6Z"),
            Fill("M26 6a4 4 0 1 0 8 0a4 4 0 1 0 -8 0Z"),
            Fine("M16 38H44"),
        ],
    },
];

/// The number of the picture with this name.
pub fn find(name: &str) -> Option<usize> {
    PICS.iter().position(|p| p.name == name)
}

/// Draws picture `n` as large as fits in the middle of `r`.
pub fn draw(c: &mut Canvas, n: usize, r: Rect, look: Look) {
    let Some(p) = PICS.get(n) else { return };
    let size = r.w.min(r.h) as f32;
    let s = size / 60.0;
    let (x, y) = (
        r.x as f32 + (r.w as f32 - size) / 2.0,
        r.y as f32 + (r.h as f32 - size) / 2.0,
    );
    let at = if look.mirror {
        At {
            sx: -s,
            sy: s,
            dx: x + size,
            dy: y,
        }
    } else {
        At::new(s, x, y)
    };
    let (body, mark) = if look.dark {
        (INK, PAPER)
    } else {
        (PAPER, INK)
    };
    let thin = Stroke::round((1.8 * s).max(3.0));
    for part in p.parts {
        match *part {
            Fill(d) => {
                let path = Path::parse(d, at);
                fill(c, &path, body);
                stroke(c, &path, Stroke::round((2.4 * s).max(4.0)), INK);
                if look.dark {
                    // Shapes that touch stay apart.
                    stroke(c, &path, Stroke::round((0.9 * s).max(2.0)), PAPER);
                }
            }
            Line(d, w) => stroke(c, &Path::parse(d, at), Stroke::round((w * s).max(4.0)), INK),
            Fine(d) => stroke(c, &Path::parse(d, at), thin, mark),
            Pane(d) => {
                let path = Path::parse(d, at);
                fill(c, &path, PAPER);
                stroke(c, &path, thin, INK);
            }
            Spot(d) => fill(c, &Path::parse(d, at), mark),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::page;

    #[test]
    fn every_picture_stays_in_its_box_and_none_are_alike() {
        let r = Rect::new(300, 300, 240, 240);
        let mut seen: Vec<Vec<u8>> = Vec::new();
        for (n, p) in PICS.iter().enumerate() {
            assert_eq!(find(p.name), Some(n));
            for look in [
                Look::default(),
                Look {
                    dark: true,
                    mirror: false,
                },
                Look {
                    dark: false,
                    mirror: true,
                },
            ] {
                let mut c = page();
                draw(&mut c, n, r, look);
                let edge = r.grow(8);
                for (i, &v) in c.pixels.iter().enumerate() {
                    let (x, y) = (i as i32 % 1404, i as i32 / 1404);
                    assert!(v == PAPER || edge.contains(x, y), "{} {x},{y}", p.name);
                }
                if look.mirror && !p.turns {
                    continue;
                }
                assert!(!seen.contains(&c.pixels), "{} {look:?}", p.name);
                seen.push(c.pixels);
            }
        }
    }
}
