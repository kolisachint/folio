//! The chess pieces as shapes. The outlines are Inkboard's, MIT licence: see
//! `../THIRD_PARTY.md`.

use folio_layout::Canvas;

use super::rules::PieceKind;
use crate::kit::path::{fill, stroke, Path, Pt, Stroke};
use crate::kit::{Rect, INK, PAPER};

const PAWN: &[&[Pt]] = &[
    &[(0.40, 0.80), (0.60, 0.80), (0.55, 0.52), (0.45, 0.52)],
    &[(0.40, 0.50), (0.60, 0.50), (0.60, 0.55), (0.40, 0.55)],
];
const ROOK: &[&[Pt]] = &[
    &[(0.34, 0.44), (0.66, 0.44), (0.66, 0.80), (0.34, 0.80)],
    &[(0.30, 0.36), (0.70, 0.36), (0.70, 0.44), (0.30, 0.44)],
    &[(0.30, 0.26), (0.40, 0.26), (0.40, 0.37), (0.30, 0.37)],
    &[(0.45, 0.26), (0.55, 0.26), (0.55, 0.37), (0.45, 0.37)],
    &[(0.60, 0.26), (0.70, 0.26), (0.70, 0.37), (0.60, 0.37)],
];
const BISHOP: &[&[Pt]] = &[
    &[(0.42, 0.72), (0.58, 0.72), (0.58, 0.80), (0.42, 0.80)],
    &[(0.50, 0.24), (0.63, 0.50), (0.37, 0.50)],
];
const KNIGHT: &[&[Pt]] = &[&[
    (0.40, 0.80),
    (0.44, 0.64),
    (0.36, 0.58),
    (0.26, 0.60),
    (0.20, 0.52),
    (0.26, 0.42),
    (0.38, 0.34),
    (0.44, 0.24),
    (0.50, 0.16),
    (0.53, 0.24),
    (0.63, 0.30),
    (0.70, 0.44),
    (0.71, 0.62),
    (0.66, 0.80),
]];
const QUEEN: &[&[Pt]] = &[
    &[(0.34, 0.80), (0.66, 0.80), (0.60, 0.46), (0.40, 0.46)],
    &[(0.36, 0.42), (0.64, 0.42), (0.64, 0.47), (0.36, 0.47)],
    &[
        (0.34, 0.42),
        (0.28, 0.24),
        (0.42, 0.34),
        (0.50, 0.18),
        (0.58, 0.34),
        (0.72, 0.24),
        (0.66, 0.42),
    ],
];
const KING: &[&[Pt]] = &[
    &[(0.34, 0.80), (0.66, 0.80), (0.60, 0.46), (0.40, 0.46)],
    &[(0.34, 0.33), (0.66, 0.33), (0.62, 0.47), (0.38, 0.47)],
    &[(0.465, 0.12), (0.535, 0.12), (0.535, 0.34), (0.465, 0.34)],
    &[(0.41, 0.18), (0.59, 0.18), (0.59, 0.25), (0.41, 0.25)],
];

/// Discs of a piece: middle and radius.
fn discs(kind: PieceKind) -> &'static [(f32, f32, f32)] {
    match kind {
        PieceKind::Pawn => &[(0.5, 0.40, 0.135)],
        PieceKind::Bishop => &[(0.5, 0.56, 0.155), (0.5, 0.24, 0.05)],
        PieceKind::Queen => &[(0.28, 0.24, 0.04), (0.50, 0.18, 0.04), (0.72, 0.24, 0.04)],
        _ => &[],
    }
}

/// Draws a piece in the square `r`: black, or white with a black edge.
pub fn draw(c: &mut Canvas, r: Rect, kind: PieceKind, white: bool) {
    let s = r.w.min(r.h) as f32;
    let at = |p: Pt| (r.x as f32 + p.0 * s, r.y as f32 + p.1 * s);
    let (polys, foot) = match kind {
        PieceKind::Pawn => (PAWN, 0.20),
        PieceKind::Rook => (ROOK, 0.24),
        PieceKind::Bishop => (BISHOP, 0.22),
        PieceKind::Knight => (KNIGHT, 0.24),
        PieceKind::Queen => (QUEEN, 0.26),
        PieceKind::King => (KING, 0.26),
    };
    let base = [
        (0.5 - foot, 0.90),
        (0.5 + foot, 0.90),
        (0.44 + foot, 0.79),
        (0.56 - foot, 0.79),
    ];
    let mut path = Path::poly(&base.map(at), true);
    for p in polys {
        let points: Vec<Pt> = p.iter().map(|&p| at(p)).collect();
        path.join(Path::poly(&points, true));
    }
    for &(x, y, rad) in discs(kind) {
        let (x, y) = at((x, y));
        path.join(Path::circle(x, y, rad * s));
    }
    let edge = (s * 0.05).max(4.0);
    // A white rim, so that a piece stands out on a hatched square.
    stroke(c, &path, Stroke::round(edge * 2.4), PAPER);
    stroke(c, &path, Stroke::round(edge), INK);
    fill(c, &path, if white { PAPER } else { INK });
    let mark = if white { INK } else { PAPER };
    match kind {
        PieceKind::Knight => {
            let (x, y) = at((0.42, 0.40));
            fill(c, &Path::circle(x, y, s * 0.028), mark);
        }
        PieceKind::Bishop => {
            let slit = Path::line(at((0.5, 0.50)), at((0.5, 0.62)));
            stroke(c, &slit, Stroke::round(s * 0.03), mark);
            let slit = Path::line(at((0.44, 0.56)), at((0.56, 0.56)));
            stroke(c, &slit, Stroke::round(s * 0.03), mark);
        }
        _ => {}
    }
    let line = Path::line(at((0.56 - foot, 0.80)), at((0.44 + foot, 0.80)));
    stroke(c, &line, Stroke::sharp(s * 0.022), mark);
}
