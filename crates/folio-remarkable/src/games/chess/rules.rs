//! The rules of chess: pieces, squares, positions and every legal move.
//!
//! From Inkboard's `chess-core` (derived from Chesskom), copyright (c) 2026
//! Justin Wash and the Inkboard contributors, MIT licence: see
//! `../THIRD_PARTY.md`. Folio's: reading and writing FEN, and no panics.

/// The two sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Color {
    White,
    Black,
}

impl Color {
    #[inline]
    pub fn opponent(self) -> Color {
        match self {
            Color::White => Color::Black,
            Color::Black => Color::White,
        }
    }

    /// Direction a pawn of this color advances along the rank axis (+1 for white, -1 for black).
    #[inline]
    pub fn pawn_dir(self) -> i8 {
        match self {
            Color::White => 1,
            Color::Black => -1,
        }
    }
}

/// The six piece kinds, colorless.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PieceKind {
    Pawn,
    Knight,
    Bishop,
    Rook,
    Queen,
    King,
}

impl PieceKind {
    /// Lowercase letter used in FEN / algebraic notation (`p`, `n`, `b`, `r`, `q`, `k`).
    pub fn to_char(self) -> char {
        match self {
            PieceKind::Pawn => 'p',
            PieceKind::Knight => 'n',
            PieceKind::Bishop => 'b',
            PieceKind::Rook => 'r',
            PieceKind::Queen => 'q',
            PieceKind::King => 'k',
        }
    }

    pub fn from_char(c: char) -> Option<PieceKind> {
        Some(match c.to_ascii_lowercase() {
            'p' => PieceKind::Pawn,
            'n' => PieceKind::Knight,
            'b' => PieceKind::Bishop,
            'r' => PieceKind::Rook,
            'q' => PieceKind::Queen,
            'k' => PieceKind::King,
            _ => return None,
        })
    }
}

/// A colored piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Piece {
    pub color: Color,
    pub kind: PieceKind,
}

impl Piece {
    pub fn new(color: Color, kind: PieceKind) -> Piece {
        Piece { color, kind }
    }

    /// FEN letter: uppercase for white, lowercase for black.
    pub fn to_char(self) -> char {
        let c = self.kind.to_char();
        match self.color {
            Color::White => c.to_ascii_uppercase(),
            Color::Black => c,
        }
    }

    pub fn from_char(c: char) -> Option<Piece> {
        let kind = PieceKind::from_char(c)?;
        let color = if c.is_ascii_uppercase() {
            Color::White
        } else {
            Color::Black
        };
        Some(Piece { color, kind })
    }
}

/// A board square, indexed 0..=63 with `a1 = 0`, `b1 = 1`, ..., `h8 = 63`.
///
/// `rank = index / 8` (0 = rank 1), `file = index % 8` (0 = file a).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Square(pub u8);

impl Square {
    /// Build from file (0=a..7=h) and rank (0=rank1..7=rank8). Returns `None` if out of range.
    #[inline]
    pub fn from_file_rank(file: i8, rank: i8) -> Option<Square> {
        if (0..8).contains(&file) && (0..8).contains(&rank) {
            Some(Square((rank * 8 + file) as u8))
        } else {
            None
        }
    }

    #[inline]
    pub fn file(self) -> i8 {
        (self.0 % 8) as i8
    }

    #[inline]
    pub fn rank(self) -> i8 {
        (self.0 / 8) as i8
    }

    #[inline]
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Extra semantics a move can carry that aren't obvious from `from`/`to` alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MoveFlag {
    Normal,
    /// Pawn advancing two squares (sets an en-passant target).
    DoublePawnPush,
    /// Pawn capturing en passant (the captured pawn is not on `to`).
    EnPassant,
    CastleKingside,
    CastleQueenside,
}

/// A single move. Promotions carry the promoted-to piece kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Move {
    pub from: Square,
    pub to: Square,
    pub promotion: Option<PieceKind>,
    pub flag: MoveFlag,
}

impl Move {
    pub fn normal(from: Square, to: Square) -> Move {
        Move {
            from,
            to,
            promotion: None,
            flag: MoveFlag::Normal,
        }
    }
}

/// Castling availability for both sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CastlingRights {
    pub white_kingside: bool,
    pub white_queenside: bool,
    pub black_kingside: bool,
    pub black_queenside: bool,
}

impl CastlingRights {
    pub fn none() -> CastlingRights {
        CastlingRights {
            white_kingside: false,
            white_queenside: false,
            black_kingside: false,
            black_queenside: false,
        }
    }
}

/// A complete, self-contained board state. Cheap to clone (it's a fixed array
/// plus a few scalars), which the move generator relies on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    squares: [Option<Piece>; 64],
    pub side_to_move: Color,
    pub castling: CastlingRights,
    /// En-passant target square (the square a capturing pawn would move *to*).
    pub en_passant: Option<Square>,
    pub halfmove_clock: u32,
    pub fullmove_number: u32,
}

impl Position {
    /// The standard chess starting position.
    pub fn start() -> Position {
        Position::parse("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1")
            .unwrap_or_else(Position::empty)
    }

    fn empty() -> Position {
        Position {
            squares: [None; 64],
            side_to_move: Color::White,
            castling: CastlingRights::none(),
            en_passant: None,
            halfmove_clock: 0,
            fullmove_number: 1,
        }
    }

    /// A position written as FEN; `None` when it is no use for a game.
    pub fn parse(s: &str) -> Option<Position> {
        let w: Vec<&str> = s.split(' ').collect();
        let [board, side, castling, ep, half, full] = w[..] else {
            return None;
        };
        let mut p = Position::empty();
        let rows: Vec<&str> = board.split('/').collect();
        if rows.len() != 8 {
            return None;
        }
        for (r, row) in rows.into_iter().enumerate() {
            let mut file = 0;
            for l in row.chars() {
                if let Some(n) = l.to_digit(10) {
                    file += n as i8;
                    continue;
                }
                let sq = Square::from_file_rank(file, 7 - r as i8)?;
                p.set_piece(sq, Some(Piece::from_char(l)?));
                file += 1;
            }
            if file != 8 {
                return None;
            }
        }
        p.side_to_move = match side {
            "w" => Color::White,
            "b" => Color::Black,
            _ => return None,
        };
        // A right is kept only while king and rook are at home.
        let home = |sq: u8, l: char| p.piece_at(Square(sq)) == Piece::from_char(l);
        p.castling = CastlingRights {
            white_kingside: castling.contains('K') && home(4, 'K') && home(7, 'R'),
            white_queenside: castling.contains('Q') && home(4, 'K') && home(0, 'R'),
            black_kingside: castling.contains('k') && home(60, 'k') && home(63, 'r'),
            black_queenside: castling.contains('q') && home(60, 'k') && home(56, 'r'),
        };
        if let [f @ b'a'..=b'h', r @ (b'3' | b'6')] = ep.as_bytes() {
            let sq = Square::from_file_rank((f - b'a') as i8, (r - b'1') as i8)?;
            // The pawn that passed it must be there.
            let dir = p.side_to_move.pawn_dir();
            let from = Square::from_file_rank(sq.file(), sq.rank() - dir)?;
            let pawn = Piece::new(p.side_to_move.opponent(), PieceKind::Pawn);
            if p.piece_at(from) == Some(pawn) && p.piece_at(sq).is_none() {
                p.en_passant = Some(sq);
            }
        }
        p.halfmove_clock = half.parse().ok().filter(|&n| n <= 200)?;
        p.fullmove_number = full.parse().ok().filter(|&n| n < 10_000)?;
        // One king each, and no pawn on the first or last row.
        for color in [Color::White, Color::Black] {
            let king = Some(Piece::new(color, PieceKind::King));
            if p.squares.iter().filter(|s| **s == king).count() != 1 {
                return None;
            }
        }
        let ends = p.squares[..8].iter().chain(&p.squares[56..]);
        let pawn = |s: &Option<Piece>| s.is_some_and(|p| p.kind == PieceKind::Pawn);
        if ends.into_iter().any(pawn) {
            return None;
        }
        // Who has just moved is not in check.
        let other = p.side_to_move.opponent();
        let safe = p
            .king_square(other)
            .is_some_and(|k| !p.is_attacked(k, p.side_to_move));
        safe.then_some(p)
    }

    /// The position as FEN.
    pub fn fen(&self) -> String {
        let mut s = String::new();
        for r in (0..8).rev() {
            let mut gap = 0;
            for f in 0..8 {
                match self.squares[r * 8 + f] {
                    None => gap += 1,
                    Some(p) => {
                        if gap > 0 {
                            s.push_str(&gap.to_string());
                        }
                        gap = 0;
                        s.push(p.to_char());
                    }
                }
            }
            if gap > 0 {
                s.push_str(&gap.to_string());
            }
            if r > 0 {
                s.push('/');
            }
        }
        s.push(' ');
        s.push(if self.side_to_move == Color::White {
            'w'
        } else {
            'b'
        });
        s.push(' ');
        let c = self.castling;
        let mut any = false;
        for (on, l) in [
            (c.white_kingside, 'K'),
            (c.white_queenside, 'Q'),
            (c.black_kingside, 'k'),
            (c.black_queenside, 'q'),
        ] {
            if on {
                s.push(l);
                any = true;
            }
        }
        if !any {
            s.push('-');
        }
        s.push(' ');
        match self.en_passant {
            Some(sq) => {
                s.push((b'a' + sq.file() as u8) as char);
                s.push((b'1' + sq.rank() as u8) as char);
            }
            None => s.push('-'),
        }
        s + &format!(" {} {}", self.halfmove_clock, self.fullmove_number)
    }

    /// Neither side can ever give mate: bare kings, or one knight or bishop.
    pub fn too_few(&self) -> bool {
        let rest: Vec<Piece> = self
            .squares
            .iter()
            .flatten()
            .copied()
            .filter(|p| p.kind != PieceKind::King)
            .collect();
        let minor = |p: &Piece| matches!(p.kind, PieceKind::Knight | PieceKind::Bishop);
        rest.is_empty() || rest.len() == 1 && minor(&rest[0])
    }

    #[inline]
    pub fn piece_at(&self, sq: Square) -> Option<Piece> {
        self.squares[sq.index()]
    }

    #[inline]
    pub fn set_piece(&mut self, sq: Square, piece: Option<Piece>) {
        self.squares[sq.index()] = piece;
    }

    /// Locate the king of the given color. `None` only on malformed positions.
    pub fn king_square(&self, color: Color) -> Option<Square> {
        for i in 0..64u8 {
            let sq = Square(i);
            if let Some(p) = self.piece_at(sq) {
                if p.color == color && p.kind == PieceKind::King {
                    return Some(sq);
                }
            }
        }
        None
    }

    /// Is `sq` attacked by any piece of `by` color? (Ignores whose turn it is.)
    pub fn is_attacked(&self, sq: Square, by: Color) -> bool {
        let (f, r) = (sq.file(), sq.rank());

        // Pawn attacks: a pawn of `by` attacks `sq` if it sits one rank *behind*
        // sq (relative to its own advance direction) on an adjacent file.
        let pdir = by.pawn_dir();
        for df in [-1, 1] {
            if let Some(from) = Square::from_file_rank(f + df, r - pdir) {
                if self.piece_at(from) == Some(Piece::new(by, PieceKind::Pawn)) {
                    return true;
                }
            }
        }

        // Knight attacks.
        const KNIGHT: [(i8, i8); 8] = [
            (1, 2),
            (2, 1),
            (2, -1),
            (1, -2),
            (-1, -2),
            (-2, -1),
            (-2, 1),
            (-1, 2),
        ];
        for (df, dr) in KNIGHT {
            if let Some(from) = Square::from_file_rank(f + df, r + dr) {
                if self.piece_at(from) == Some(Piece::new(by, PieceKind::Knight)) {
                    return true;
                }
            }
        }

        // King attacks (adjacent squares).
        for df in -1..=1 {
            for dr in -1..=1 {
                if df == 0 && dr == 0 {
                    continue;
                }
                if let Some(from) = Square::from_file_rank(f + df, r + dr) {
                    if self.piece_at(from) == Some(Piece::new(by, PieceKind::King)) {
                        return true;
                    }
                }
            }
        }

        // Sliding attacks: rook/queen orthogonally, bishop/queen diagonally.
        const ORTHO: [(i8, i8); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
        const DIAG: [(i8, i8); 4] = [(1, 1), (1, -1), (-1, 1), (-1, -1)];
        if self.ray_hits(f, r, &ORTHO, by, PieceKind::Rook) {
            return true;
        }
        if self.ray_hits(f, r, &DIAG, by, PieceKind::Bishop) {
            return true;
        }
        false
    }

    /// Walk each ray from (f,r); return true if the first piece encountered is
    /// `by`-colored and is either `slider` or a queen.
    fn ray_hits(&self, f: i8, r: i8, dirs: &[(i8, i8)], by: Color, slider: PieceKind) -> bool {
        for &(df, dr) in dirs {
            let mut cf = f + df;
            let mut cr = r + dr;
            while let Some(sq) = Square::from_file_rank(cf, cr) {
                if let Some(p) = self.piece_at(sq) {
                    if p.color == by && (p.kind == slider || p.kind == PieceKind::Queen) {
                        return true;
                    }
                    break; // blocked by some piece
                }
                cf += df;
                cr += dr;
            }
        }
        false
    }

    /// Is the side to move currently in check?
    pub fn is_in_check(&self) -> bool {
        match self.king_square(self.side_to_move) {
            Some(k) => self.is_attacked(k, self.side_to_move.opponent()),
            None => false,
        }
    }

    /// All fully legal moves for the side to move.
    pub fn legal_moves(&self) -> Vec<Move> {
        let mut out = Vec::with_capacity(48);
        let us = self.side_to_move;
        for mv in self.pseudo_legal_moves() {
            let next = self.apply_unchecked(mv);
            // After our move it's the opponent's turn; verify *our* king is safe.
            if let Some(k) = next.king_square(us) {
                if !next.is_attacked(k, us.opponent()) {
                    out.push(mv);
                }
            }
        }
        out
    }

    /// Pseudo-legal moves (may leave own king in check; castling through/into
    /// check is filtered here, but pins are handled by `legal_moves`).
    pub fn pseudo_legal_moves(&self) -> Vec<Move> {
        let mut moves = Vec::with_capacity(48);
        let us = self.side_to_move;
        for i in 0..64u8 {
            let sq = Square(i);
            let piece = match self.piece_at(sq) {
                Some(p) if p.color == us => p,
                _ => continue,
            };
            match piece.kind {
                PieceKind::Pawn => self.gen_pawn(sq, us, &mut moves),
                PieceKind::Knight => self.gen_steps(sq, us, &KNIGHT_STEPS, &mut moves),
                PieceKind::King => {
                    self.gen_steps(sq, us, &KING_STEPS, &mut moves);
                    self.gen_castles(us, &mut moves);
                }
                PieceKind::Bishop => self.gen_slides(sq, us, &DIAG_DIRS, &mut moves),
                PieceKind::Rook => self.gen_slides(sq, us, &ORTHO_DIRS, &mut moves),
                PieceKind::Queen => {
                    self.gen_slides(sq, us, &DIAG_DIRS, &mut moves);
                    self.gen_slides(sq, us, &ORTHO_DIRS, &mut moves);
                }
            }
        }
        moves
    }

    fn gen_steps(&self, from: Square, us: Color, steps: &[(i8, i8)], out: &mut Vec<Move>) {
        for &(df, dr) in steps {
            if let Some(to) = Square::from_file_rank(from.file() + df, from.rank() + dr) {
                match self.piece_at(to) {
                    Some(p) if p.color == us => {}
                    _ => out.push(Move::normal(from, to)),
                }
            }
        }
    }

    fn gen_slides(&self, from: Square, us: Color, dirs: &[(i8, i8)], out: &mut Vec<Move>) {
        for &(df, dr) in dirs {
            let mut f = from.file() + df;
            let mut r = from.rank() + dr;
            while let Some(to) = Square::from_file_rank(f, r) {
                match self.piece_at(to) {
                    Some(p) if p.color == us => break,
                    Some(_) => {
                        out.push(Move::normal(from, to));
                        break;
                    }
                    None => out.push(Move::normal(from, to)),
                }
                f += df;
                r += dr;
            }
        }
    }

    fn gen_pawn(&self, from: Square, us: Color, out: &mut Vec<Move>) {
        let dir = us.pawn_dir();
        let start_rank = if us == Color::White { 1 } else { 6 };
        let promo_rank = if us == Color::White { 7 } else { 0 };
        let (f, r) = (from.file(), from.rank());

        // Single push.
        if let Some(one) = Square::from_file_rank(f, r + dir) {
            if self.piece_at(one).is_none() {
                self.push_pawn_move(from, one, promo_rank, MoveFlag::Normal, out);
                // Double push from the starting rank.
                if r == start_rank {
                    if let Some(two) = Square::from_file_rank(f, r + 2 * dir) {
                        if self.piece_at(two).is_none() {
                            out.push(Move {
                                from,
                                to: two,
                                promotion: None,
                                flag: MoveFlag::DoublePawnPush,
                            });
                        }
                    }
                }
            }
        }

        // Captures (including en passant).
        for df in [-1, 1] {
            if let Some(to) = Square::from_file_rank(f + df, r + dir) {
                if let Some(p) = self.piece_at(to) {
                    if p.color != us {
                        self.push_pawn_move(from, to, promo_rank, MoveFlag::Normal, out);
                    }
                } else if self.en_passant == Some(to) {
                    out.push(Move {
                        from,
                        to,
                        promotion: None,
                        flag: MoveFlag::EnPassant,
                    });
                }
            }
        }
    }

    fn push_pawn_move(
        &self,
        from: Square,
        to: Square,
        promo_rank: i8,
        flag: MoveFlag,
        out: &mut Vec<Move>,
    ) {
        if to.rank() == promo_rank {
            for kind in [
                PieceKind::Queen,
                PieceKind::Rook,
                PieceKind::Bishop,
                PieceKind::Knight,
            ] {
                out.push(Move {
                    from,
                    to,
                    promotion: Some(kind),
                    flag,
                });
            }
        } else {
            out.push(Move {
                from,
                to,
                promotion: None,
                flag,
            });
        }
    }

    fn gen_castles(&self, us: Color, out: &mut Vec<Move>) {
        // Can't castle out of check.
        let king_from = match self.king_square(us) {
            Some(k) => k,
            None => return,
        };
        let opp = us.opponent();
        if self.is_attacked(king_from, opp) {
            return;
        }
        let (rank, ks, qs) = match us {
            Color::White => (
                0,
                self.castling.white_kingside,
                self.castling.white_queenside,
            ),
            Color::Black => (
                7,
                self.castling.black_kingside,
                self.castling.black_queenside,
            ),
        };
        // King always starts on e-file for standard castling.
        let on = |file: u8| Square(rank as u8 * 8 + file);
        let e = on(4);
        if king_from != e {
            return;
        }

        // Kingside: f and g empty, king doesn't pass through/into attack.
        if ks {
            let fsq = on(5);
            let gsq = on(6);
            if self.piece_at(fsq).is_none()
                && self.piece_at(gsq).is_none()
                && !self.is_attacked(fsq, opp)
                && !self.is_attacked(gsq, opp)
            {
                out.push(Move {
                    from: e,
                    to: gsq,
                    promotion: None,
                    flag: MoveFlag::CastleKingside,
                });
            }
        }
        // Queenside: b, c, d empty; king passes over d and c.
        if qs {
            let dsq = on(3);
            let csq = on(2);
            let bsq = on(1);
            if self.piece_at(dsq).is_none()
                && self.piece_at(csq).is_none()
                && self.piece_at(bsq).is_none()
                && !self.is_attacked(dsq, opp)
                && !self.is_attacked(csq, opp)
            {
                out.push(Move {
                    from: e,
                    to: csq,
                    promotion: None,
                    flag: MoveFlag::CastleQueenside,
                });
            }
        }
    }

    /// Apply a move without checking legality, returning the resulting position.
    /// Assumes `mv` came from this position's generator (or is otherwise valid).
    pub fn apply_unchecked(&self, mv: Move) -> Position {
        let mut next = self.clone();
        let us = self.side_to_move;
        let mut piece = self
            .piece_at(mv.from)
            .unwrap_or(Piece::new(us, PieceKind::Pawn));
        let is_capture = self.piece_at(mv.to).is_some() || mv.flag == MoveFlag::EnPassant;
        let is_pawn = piece.kind == PieceKind::Pawn;

        next.set_piece(mv.from, None);

        // En-passant removes the passed pawn, which sits beside the destination.
        if mv.flag == MoveFlag::EnPassant {
            let cap_sq = Square(mv.from.rank() as u8 * 8 + mv.to.file() as u8);
            next.set_piece(cap_sq, None);
        }

        // Promotion swaps the pawn for the chosen piece.
        if let Some(kind) = mv.promotion {
            piece = Piece::new(us, kind);
        }
        next.set_piece(mv.to, Some(piece));

        // Move the rook when castling.
        match mv.flag {
            MoveFlag::CastleKingside => {
                let on = |file: u8| Square(mv.from.rank() as u8 * 8 + file);
                let rook_from = on(7);
                let rook_to = on(5);
                let rook = next.piece_at(rook_from);
                next.set_piece(rook_from, None);
                next.set_piece(rook_to, rook);
            }
            MoveFlag::CastleQueenside => {
                let on = |file: u8| Square(mv.from.rank() as u8 * 8 + file);
                let rook_from = on(0);
                let rook_to = on(3);
                let rook = next.piece_at(rook_from);
                next.set_piece(rook_from, None);
                next.set_piece(rook_to, rook);
            }
            _ => {}
        }

        // Update castling rights: king move revokes both sides; a rook leaving
        // its home square (moved or captured) revokes that side.
        if piece.kind == PieceKind::King {
            match us {
                Color::White => {
                    next.castling.white_kingside = false;
                    next.castling.white_queenside = false;
                }
                Color::Black => {
                    next.castling.black_kingside = false;
                    next.castling.black_queenside = false;
                }
            }
        }
        // Any move touching a corner square (as origin or destination) clears the
        // matching right — covers the rook moving away and the rook being captured.
        for sq in [mv.from, mv.to] {
            match (sq.file(), sq.rank()) {
                (0, 0) => next.castling.white_queenside = false,
                (7, 0) => next.castling.white_kingside = false,
                (0, 7) => next.castling.black_queenside = false,
                (7, 7) => next.castling.black_kingside = false,
                _ => {}
            }
        }

        // En-passant target only after a double push.
        next.en_passant = if mv.flag == MoveFlag::DoublePawnPush {
            let mid_rank = (mv.from.rank() + mv.to.rank()) / 2;
            Square::from_file_rank(mv.from.file(), mid_rank)
        } else {
            None
        };

        // Halfmove clock: reset on pawn move or capture, else increment.
        next.halfmove_clock = if is_pawn || is_capture {
            0
        } else {
            self.halfmove_clock + 1
        };
        if us == Color::Black {
            next.fullmove_number = self.fullmove_number + 1;
        }
        next.side_to_move = us.opponent();
        next
    }
}

const KNIGHT_STEPS: [(i8, i8); 8] = [
    (1, 2),
    (2, 1),
    (2, -1),
    (1, -2),
    (-1, -2),
    (-2, -1),
    (-2, 1),
    (-1, 2),
];
const KING_STEPS: [(i8, i8); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];
const ORTHO_DIRS: [(i8, i8); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
const DIAG_DIRS: [(i8, i8); 4] = [(1, 1), (1, -1), (-1, 1), (-1, -1)];
