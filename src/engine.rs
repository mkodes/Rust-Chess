//! Core chess rules: board representation, move generation, legality,
//! move application, FEN I/O, game-result detection and perft.
//!
//! Board indexing: square 0 = a8 (top-left from White's view), 63 = h1.
//! `row = square / 8` (0 = 8th rank), `col = square % 8` (0 = a-file).

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Color { White, Black }

impl Color {
    pub fn other(self) -> Color {
        match self { Color::White => Color::Black, Color::Black => Color::White }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind { Pawn, Knight, Bishop, Rook, Queen, King }

impl Kind {
    /// Display character used on the board (always upper case).
    pub fn char(self) -> char {
        match self {
            Kind::Pawn => 'P', Kind::Knight => 'N', Kind::Bishop => 'B',
            Kind::Rook => 'R', Kind::Queen => 'Q', Kind::King => 'K',
        }
    }
    /// Prefix used in SAN-style notation (empty for pawns).
    pub fn san_prefix(self) -> &'static str {
        match self {
            Kind::Pawn => "", Kind::Knight => "N", Kind::Bishop => "B",
            Kind::Rook => "R", Kind::Queen => "Q", Kind::King => "K",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Piece { pub color: Color, pub kind: Kind }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Move {
    pub from: usize,
    pub to: usize,
    /// Set when a pawn reaches the last rank.
    pub promotion: Option<Kind>,
}

// Castling-rights bits.
pub const WK: u8 = 1;
pub const WQ: u8 = 2;
pub const BK: u8 = 4;
pub const BQ: u8 = 8;

#[derive(Clone, Debug)]
pub struct GameState {
    pub board: [Option<Piece>; 64],
    pub white_to_move: bool,
    pub castling: u8,
    /// En-passant target square (the square a double-pushing pawn skipped).
    pub ep: Option<usize>,
    pub halfmove: u32,
    pub fullmove: u32,
}

#[inline] pub fn row(sq: usize) -> usize { sq / 8 }
#[inline] pub fn col(sq: usize) -> usize { sq % 8 }
#[inline] pub fn square(row: usize, col: usize) -> usize { row * 8 + col }

/// "e4"-style name of a square.
pub fn square_name(sq: usize) -> String {
    format!("{}{}", (b'a' + col(sq) as u8) as char, 8 - row(sq))
}

pub fn side_to_move(state: &GameState) -> Color {
    if state.white_to_move { Color::White } else { Color::Black }
}

impl GameState {
    pub fn new() -> GameState {
        let mut board = [None; 64];
        let back = [
            Kind::Rook, Kind::Knight, Kind::Bishop, Kind::Queen,
            Kind::King, Kind::Bishop, Kind::Knight, Kind::Rook,
        ];
        for c in 0..8 {
            board[square(0, c)] = Some(Piece { color: Color::Black, kind: back[c] });
            board[square(1, c)] = Some(Piece { color: Color::Black, kind: Kind::Pawn });
            board[square(6, c)] = Some(Piece { color: Color::White, kind: Kind::Pawn });
            board[square(7, c)] = Some(Piece { color: Color::White, kind: back[c] });
        }
        GameState {
            board,
            white_to_move: true,
            castling: WK | WQ | BK | BQ,
            ep: None,
            halfmove: 0,
            fullmove: 1,
        }
    }
}

const KNIGHT_DELTAS: [(isize, isize); 8] = [
    (-2, -1), (-2, 1), (-1, -2), (-1, 2), (1, -2), (1, 2), (2, -1), (2, 1),
];
const KING_DELTAS: [(isize, isize); 8] = [
    (-1, -1), (-1, 0), (-1, 1), (0, -1), (0, 1), (1, -1), (1, 0), (1, 1),
];
const ROOK_DIRS: [(isize, isize); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
const BISHOP_DIRS: [(isize, isize); 4] = [(-1, -1), (-1, 1), (1, -1), (1, 1)];
const QUEEN_DIRS: [(isize, isize); 8] = [
    (-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (-1, 1), (1, -1), (1, 1),
];

/// Is `target` attacked by any piece of color `by`?
pub fn is_attacked(board: &[Option<Piece>; 64], target: usize, by: Color) -> bool {
    let tr = row(target) as isize;
    let tc = col(target) as isize;

    // Pawn attacks: a white pawn sits one row *below* the square it attacks.
    let pawn_row = if by == Color::White { tr + 1 } else { tr - 1 };
    if (0..8).contains(&pawn_row) {
        for dc in [-1isize, 1] {
            let pc = tc + dc;
            if (0..8).contains(&pc) {
                if let Some(p) = board[square(pawn_row as usize, pc as usize)] {
                    if p.color == by && p.kind == Kind::Pawn { return true; }
                }
            }
        }
    }
    // Knights and king: fixed offsets.
    for (deltas, kind) in [(KNIGHT_DELTAS, Kind::Knight), (KING_DELTAS, Kind::King)] {
        for (dr, dc) in deltas {
            let r = tr + dr;
            let c = tc + dc;
            if (0..8).contains(&r) && (0..8).contains(&c) {
                if let Some(p) = board[square(r as usize, c as usize)] {
                    if p.color == by && p.kind == kind { return true; }
                }
            }
        }
    }
    // Sliding pieces: walk rays until blocked.
    for (dirs, kinds) in [
        (ROOK_DIRS, [Kind::Rook, Kind::Queen]),
        (BISHOP_DIRS, [Kind::Bishop, Kind::Queen]),
    ] {
        for (dr, dc) in dirs {
            let mut r = tr + dr;
            let mut c = tc + dc;
            while (0..8).contains(&r) && (0..8).contains(&c) {
                if let Some(p) = board[square(r as usize, c as usize)] {
                    if p.color == by && kinds.contains(&p.kind) { return true; }
                    break;
                }
                r += dr;
                c += dc;
            }
        }
    }
    false
}

pub fn king_square(board: &[Option<Piece>; 64], color: Color) -> Option<usize> {
    board.iter().position(|p| {
        matches!(p, Some(pc) if pc.color == color && pc.kind == Kind::King)
    })
}

pub fn in_check(state: &GameState, color: Color) -> bool {
    king_square(&state.board, color)
        .map_or(false, |k| is_attacked(&state.board, k, color.other()))
}

fn push_promotions(from: usize, to: usize, out: &mut Vec<Move>) {
    for k in [Kind::Queen, Kind::Rook, Kind::Bishop, Kind::Knight] {
        out.push(Move { from, to, promotion: Some(k) });
    }
}

/// All pseudo-legal moves for `color` (may leave own king in check).
fn pseudo_moves(state: &GameState, color: Color) -> Vec<Move> {
    let mut out = Vec::with_capacity(40);
    for from in 0..64 {
        let piece = match state.board[from] { Some(p) if p.color == color => p, _ => continue };
        let r = row(from) as isize;
        let c = col(from) as isize;
        match piece.kind {
            Kind::Pawn => {
                let dir: isize = if color == Color::White { -1 } else { 1 };
                let start_row = if color == Color::White { 6 } else { 1 };
                let promo_row = if color == Color::White { 0 } else { 7 };
                let f1 = square((r + dir) as usize, c as usize);
                if state.board[f1].is_none() {
                    if row(f1) == promo_row {
                        push_promotions(from, f1, &mut out);
                    } else {
                        out.push(Move { from, to: f1, promotion: None });
                        if row(from) == start_row {
                            let f2 = square((r + 2 * dir) as usize, c as usize);
                            if state.board[f2].is_none() {
                                out.push(Move { from, to: f2, promotion: None });
                            }
                        }
                    }
                }
                for dc in [-1isize, 1] {
                    let nc = c + dc;
                    let nr = r + dir;
                    if !(0..8).contains(&nc) || !(0..8).contains(&nr) { continue; }
                    let to = square(nr as usize, nc as usize);
                    if let Some(t) = state.board[to] {
                        if t.color != color {
                            if row(to) == promo_row { push_promotions(from, to, &mut out); }
                            else { out.push(Move { from, to, promotion: None }); }
                        }
                    } else if Some(to) == state.ep {
                        out.push(Move { from, to, promotion: None });
                    }
                }
            }
            Kind::Knight | Kind::King => {
                let deltas = if piece.kind == Kind::Knight { &KNIGHT_DELTAS[..] } else { &KING_DELTAS[..] };
                for (dr, dc) in deltas {
                    let nr = r + dr;
                    let nc = c + dc;
                    if !(0..8).contains(&nr) || !(0..8).contains(&nc) { continue; }
                    let to = square(nr as usize, nc as usize);
                    if let Some(t) = state.board[to] {
                        if t.color != color { out.push(Move { from, to, promotion: None }); }
                    } else {
                        out.push(Move { from, to, promotion: None });
                    }
                }
                if piece.kind == Kind::King {
                    gen_castling(state, color, from, &mut out);
                }
            }
            Kind::Bishop | Kind::Rook | Kind::Queen => {
                let dirs: &[(isize, isize)] = match piece.kind {
                    Kind::Bishop => &BISHOP_DIRS,
                    Kind::Rook => &ROOK_DIRS,
                    _ => &QUEEN_DIRS,
                };
                for &(dr, dc) in dirs {
                    let (mut nr, mut nc) = (r + dr, c + dc);
                    while (0..8).contains(&nr) && (0..8).contains(&nc) {
                        let to = square(nr as usize, nc as usize);
                        if let Some(t) = state.board[to] {
                            if t.color != color { out.push(Move { from, to, promotion: None }); }
                            break;
                        }
                        out.push(Move { from, to, promotion: None });
                        nr += dr;
                        nc += dc;
                    }
                }
            }
        }
    }
    out
}

fn gen_castling(state: &GameState, color: Color, king_sq: usize, out: &mut Vec<Move>) {
    let enemy = color.other();
    if color == Color::White && king_sq == 60 {
        // King on e1 (60). Kingside: f1(61), g1(62). Queenside: d1(59), c1(58), b1(57).
        if state.castling & WK != 0
            && state.board[61].is_none() && state.board[62].is_none()
            && !is_attacked(&state.board, 60, enemy)
            && !is_attacked(&state.board, 61, enemy)
            && !is_attacked(&state.board, 62, enemy)
        {
            out.push(Move { from: 60, to: 62, promotion: None });
        }
        if state.castling & WQ != 0
            && state.board[57].is_none() && state.board[58].is_none() && state.board[59].is_none()
            && !is_attacked(&state.board, 60, enemy)
            && !is_attacked(&state.board, 59, enemy)
            && !is_attacked(&state.board, 58, enemy)
        {
            out.push(Move { from: 60, to: 58, promotion: None });
        }
    } else if color == Color::Black && king_sq == 4 {
        // King on e8 (4). Kingside: f8(5), g8(6). Queenside: d8(3), c8(2), b8(1).
        if state.castling & BK != 0
            && state.board[5].is_none() && state.board[6].is_none()
            && !is_attacked(&state.board, 4, enemy)
            && !is_attacked(&state.board, 5, enemy)
            && !is_attacked(&state.board, 6, enemy)
        {
            out.push(Move { from: 4, to: 6, promotion: None });
        }
        if state.castling & BQ != 0
            && state.board[1].is_none() && state.board[2].is_none() && state.board[3].is_none()
            && !is_attacked(&state.board, 4, enemy)
            && !is_attacked(&state.board, 3, enemy)
            && !is_attacked(&state.board, 2, enemy)
        {
            out.push(Move { from: 4, to: 2, promotion: None });
        }
    }
}

/// All legal moves for the side to move.
pub fn legal_moves(state: &GameState) -> Vec<Move> {
    let color = side_to_move(state);
    pseudo_moves(state, color)
        .into_iter()
        .filter(|mv| {
            let mut next = state.clone();
            apply_move_in_place(&mut next, *mv);
            !in_check(&next, color)
        })
        .collect()
}

/// Apply `mv` and return the resulting position.
pub fn apply_move(state: &GameState, mv: Move) -> GameState {
    let mut s = state.clone();
    apply_move_in_place(&mut s, mv);
    s
}

fn apply_move_in_place(s: &mut GameState, mv: Move) {
    let piece = s.board[mv.from].expect("apply_move: empty source square");
    let ep_capture = piece.kind == Kind::Pawn && Some(mv.to) == s.ep && s.board[mv.to].is_none();
    let capture = s.board[mv.to].is_some() || ep_capture;

    // En passant: remove the captured pawn behind the target square.
    if ep_capture {
        let captured_sq = if s.white_to_move { mv.to + 8 } else { mv.to - 8 };
        s.board[captured_sq] = None;
    }
    // Castling: slide the rook as well.
    if piece.kind == Kind::King && (mv.to as isize - mv.from as isize).abs() == 2 {
        let (rook_from, rook_to) = if s.white_to_move {
            if mv.to > mv.from { (63, 61) } else { (56, 59) }
        } else {
            if mv.to > mv.from { (7, 5) } else { (0, 3) }
        };
        s.board[rook_to] = s.board[rook_from];
        s.board[rook_from] = None;
    }
    // Place the piece (with promotion).
    let placed = match mv.promotion {
        Some(k) => Piece { color: piece.color, kind: k },
        None => piece,
    };
    s.board[mv.to] = Some(placed);
    s.board[mv.from] = None;

    // En-passant target for the next ply.
    let row_diff = row(mv.to) as isize - row(mv.from) as isize;
    s.ep = if piece.kind == Kind::Pawn && row_diff.abs() == 2 {
        Some((mv.from + mv.to) / 2)
    } else {
        None
    };

    // Castling rights.
    if piece.kind == Kind::King {
        if piece.color == Color::White { s.castling &= !(WK | WQ); }
        else { s.castling &= !(BK | BQ); }
    }
    if mv.from == 56 || mv.to == 56 { s.castling &= !WQ; } // a1
    if mv.from == 63 || mv.to == 63 { s.castling &= !WK; } // h1
    if mv.from == 0 || mv.to == 0 { s.castling &= !BQ; }   // a8
    if mv.from == 7 || mv.to == 7 { s.castling &= !BK; }   // h8

    // Clocks.
    if piece.kind == Kind::Pawn || capture { s.halfmove = 0; }
    else { s.halfmove += 1; }
    if !s.white_to_move { s.fullmove += 1; }
    s.white_to_move = !s.white_to_move;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GameResult {
    Ongoing,
    /// The given color delivered checkmate (i.e. that color won).
    Checkmate(Color),
    Stalemate,
    DrawFiftyMove,
    DrawInsufficient,
}

pub fn game_result(state: &GameState) -> GameResult {
    let side = side_to_move(state);
    if legal_moves(state).is_empty() {
        return if in_check(state, side) {
            GameResult::Checkmate(side.other())
        } else {
            GameResult::Stalemate
        };
    }
    if state.halfmove >= 100 { return GameResult::DrawFiftyMove; }
    if insufficient_material(&state.board) { return GameResult::DrawInsufficient; }
    GameResult::Ongoing
}

fn insufficient_material(board: &[Option<Piece>; 64]) -> bool {
    let mut extras = 0;
    for p in board.iter().flatten() {
        if p.kind == Kind::King { continue; }
        extras += 1;
        if extras > 1 { return false; }
        if !matches!(p.kind, Kind::Knight | Kind::Bishop) { return false; }
    }
    true
}

// ---------------------------------------------------------------------------
// FEN
// ---------------------------------------------------------------------------

#[allow(dead_code)] // used by the test suite
pub fn parse_fen(fen: &str) -> GameState {
    let mut parts = fen.split_whitespace();
    let mut board = [None; 64];
    let mut i = 0;
    for row_str in parts.next().unwrap_or("8/8/8/8/8/8/8/8").split('/') {
        for ch in row_str.chars() {
            if let Some(d) = ch.to_digit(10) {
                i += d as usize;
            } else {
                let color = if ch.is_uppercase() { Color::White } else { Color::Black };
                let kind = match ch.to_ascii_lowercase() {
                    'p' => Kind::Pawn, 'n' => Kind::Knight, 'b' => Kind::Bishop,
                    'r' => Kind::Rook, 'q' => Kind::Queen, 'k' => Kind::King,
                    c => panic!("invalid FEN character: {c}"),
                };
                board[i] = Some(Piece { color, kind });
                i += 1;
            }
        }
    }
    let white_to_move = parts.next().map_or(true, |s| s == "w");
    let castling = parts.next().map_or(0, |s| {
        (if s.contains('K') { WK } else { 0 })
            | (if s.contains('Q') { WQ } else { 0 })
            | (if s.contains('k') { BK } else { 0 })
            | (if s.contains('q') { BQ } else { 0 })
    });
    let ep = match parts.next() {
        Some(s) if s != "-" => {
            let b = s.as_bytes();
            Some((8 - (b[1] - b'0') as usize) * 8 + (b[0] - b'a') as usize)
        }
        _ => None,
    };
    let halfmove = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let fullmove = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1);
    GameState { board, white_to_move, castling, ep, halfmove, fullmove }
}

#[allow(dead_code)] // used by the test suite
pub fn to_fen(state: &GameState) -> String {
    let mut s = String::new();
    for r in 0..8 {
        let mut empty = 0;
        for c in 0..8 {
            match state.board[square(r, c)] {
                None => empty += 1,
                Some(p) => {
                    if empty > 0 { s.push_str(&empty.to_string()); empty = 0; }
                    let ch = match p.kind {
                        Kind::Pawn => 'p', Kind::Knight => 'n', Kind::Bishop => 'b',
                        Kind::Rook => 'r', Kind::Queen => 'q', Kind::King => 'k',
                    };
                    s.push(if p.color == Color::White { ch.to_ascii_uppercase() } else { ch });
                }
            }
        }
        if empty > 0 { s.push_str(&empty.to_string()); }
        if r < 7 { s.push('/'); }
    }
    s.push_str(if state.white_to_move { " w " } else { " b " });
    let mut cs = String::new();
    if state.castling & WK != 0 { cs.push('K'); }
    if state.castling & WQ != 0 { cs.push('Q'); }
    if state.castling & BK != 0 { cs.push('k'); }
    if state.castling & BQ != 0 { cs.push('q'); }
    if cs.is_empty() { cs.push('-'); }
    s.push_str(&cs);
    s.push(' ');
    s.push_str(&match state.ep { Some(e) => square_name(e), None => "-".into() });
    s.push(' ');
    s.push_str(&state.halfmove.to_string());
    s.push(' ');
    s.push_str(&state.fullmove.to_string());
    s
}

// ---------------------------------------------------------------------------
// Perft (used by tests to validate move generation)
// ---------------------------------------------------------------------------

#[allow(dead_code)] // used by the test suite
pub fn perft(state: &GameState, depth: u32) -> u64 {
    if depth == 0 { return 1; }
    let moves = legal_moves(state);
    if depth == 1 { return moves.len() as u64; }
    moves.iter().map(|mv| perft(&apply_move(state, *mv), depth - 1)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_position_perft() {
        let s = GameState::new();
        assert_eq!(perft(&s, 1), 20);
        assert_eq!(perft(&s, 2), 400);
        assert_eq!(perft(&s, 3), 8_902);
        assert_eq!(perft(&s, 4), 197_281);
    }

    #[test]
    fn kiwipete_perft() {
        let s = parse_fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1");
        assert_eq!(perft(&s, 1), 48);
        assert_eq!(perft(&s, 2), 2_039);
        assert_eq!(perft(&s, 3), 97_862);
    }

    #[test]
    fn en_passant_and_pins_perft() {
        // Position 3 from the perft suite: heavy on en-passant/pin edge cases.
        let s = parse_fen("8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1");
        assert_eq!(perft(&s, 1), 14);
        assert_eq!(perft(&s, 2), 191);
        assert_eq!(perft(&s, 3), 2_812);
        assert_eq!(perft(&s, 4), 43_238);
    }

    #[test]
    fn promotion_perft() {
        let s = parse_fen("r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1");
        assert_eq!(perft(&s, 1), 6);
        assert_eq!(perft(&s, 2), 264);
        assert_eq!(perft(&s, 3), 9_467);
    }

    #[test]
    fn fools_market_is_checkmate() {
        // 1. f3 e5 2. g4 Qh4#
        let mut s = GameState::new();
        let mv = |from: usize, to: usize| Move { from, to, promotion: None };
        s = apply_move(&s, mv(53, 45)); // f2-f3
        s = apply_move(&s, mv(12, 28)); // e7-e5
        s = apply_move(&s, mv(54, 38)); // g2-g4
        s = apply_move(&s, mv(3, 39));  // d8-h4
        assert!(in_check(&s, Color::White));
        assert!(legal_moves(&s).is_empty());
        assert_eq!(game_result(&s), GameResult::Checkmate(Color::Black));
    }

    #[test]
    fn fen_roundtrip() {
        let s = GameState::new();
        assert_eq!(to_fen(&s), "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1");
        let s2 = parse_fen(&to_fen(&s));
        assert_eq!(to_fen(&s2), to_fen(&s));
    }
}
