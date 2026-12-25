//! The chess bot: negamax search with alpha-beta pruning, quiescence search
//! and piece-square-table evaluation. Three difficulty levels.

use crate::engine::{
    apply_move, in_check, legal_moves, Color, GameState, Kind, Move,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Difficulty { Easy, Medium, Hard }

impl Difficulty {
    pub fn label(&self) -> &'static str {
        match self {
            Difficulty::Easy => "Easy",
            Difficulty::Medium => "Medium",
            Difficulty::Hard => "Hard",
        }
    }
    pub fn all() -> [Difficulty; 3] {
        [Difficulty::Easy, Difficulty::Medium, Difficulty::Hard]
    }
}

const MATE: i32 = 1_000_000;

fn kind_index(k: Kind) -> usize {
    match k {
        Kind::Pawn => 0, Kind::Knight => 1, Kind::Bishop => 2,
        Kind::Rook => 3, Kind::Queen => 4, Kind::King => 5,
    }
}

/// Material values in centipawns.
const VALUES: [i32; 6] = [100, 320, 330, 500, 900, 20_000];

// Piece-square tables, written from White's perspective with the first row
// being the 8th rank (matching our square indexing). For Black the square is
// mirrored vertically (`sq ^ 56`).
const PAWN_PST: [i32; 64] = [
     0,  0,  0,  0,  0,  0,  0,  0,
    50, 50, 50, 50, 50, 50, 50, 50,
    10, 10, 20, 30, 30, 20, 10, 10,
     5,  5, 10, 25, 25, 10,  5,  5,
     0,  0,  0, 20, 20,  0,  0,  0,
     5, -5,-10,  0,  0,-10, -5,  5,
     5, 10, 10,-20,-20, 10, 10,  5,
     0,  0,  0,  0,  0,  0,  0,  0,
];
const KNIGHT_PST: [i32; 64] = [
   -50,-40,-30,-30,-30,-30,-40,-50,
   -40,-20,  0,  0,  0,  0,-20,-40,
   -30,  0, 10, 15, 15, 10,  0,-30,
   -30,  5, 15, 20, 20, 15,  5,-30,
   -30,  0, 15, 20, 20, 15,  0,-30,
   -30,  5, 10, 15, 15, 10,  5,-30,
   -40,-20,  0,  5,  5,  0,-20,-40,
   -50,-40,-30,-30,-30,-30,-40,-50,
];
const BISHOP_PST: [i32; 64] = [
   -20,-10,-10,-10,-10,-10,-10,-20,
   -10,  0,  0,  0,  0,  0,  0,-10,
   -10,  0,  5, 10, 10,  5,  0,-10,
   -10,  5,  5, 10, 10,  5,  5,-10,
   -10,  0, 10, 10, 10, 10,  0,-10,
   -10, 10, 10, 10, 10, 10, 10,-10,
   -10,  5,  0,  0,  0,  0,  5,-10,
   -20,-10,-10,-10,-10,-10,-10,-20,
];
const ROOK_PST: [i32; 64] = [
     0,  0,  0,  0,  0,  0,  0,  0,
     5, 10, 10, 10, 10, 10, 10,  5,
    -5,  0,  0,  0,  0,  0,  0, -5,
    -5,  0,  0,  0,  0,  0,  0, -5,
    -5,  0,  0,  0,  0,  0,  0, -5,
    -5,  0,  0,  0,  0,  0,  0, -5,
    -5,  0,  0,  0,  0,  0,  0, -5,
     0,  0,  0,  5,  5,  0,  0, 10,
];
const QUEEN_PST: [i32; 64] = [
   -20,-10,-10, -5, -5,-10,-10,-20,
   -10,  0,  0,  0,  0,  0,  0,-10,
   -10,  0,  5,  5,  5,  5,  0,-10,
    -5,  0,  5,  5,  5,  5,  0, -5,
     0,  0,  5,  5,  5,  5,  0, -5,
   -10,  5,  5,  5,  5,  5,  0,-10,
   -10,  0,  5,  0,  0,  0,  0,-10,
   -20,-10,-10, -5, -5,-10,-10,-20,
];
const KING_PST: [i32; 64] = [
   -30,-40,-40,-50,-50,-40,-40,-30,
   -30,-40,-40,-50,-50,-40,-40,-30,
   -30,-40,-40,-50,-50,-40,-40,-30,
   -30,-40,-40,-50,-50,-40,-40,-30,
   -20,-30,-30,-40,-40,-30,-30,-20,
   -10,-20,-20,-20,-20,-20,-20,-10,
    20, 20,  0,  0,  0,  0, 20, 20,
    20, 30, 10,  0,  0, 10, 30, 20,
];

fn pst(color: Color, kind: Kind, sq: usize) -> i32 {
    let table = match kind {
        Kind::Pawn => &PAWN_PST,
        Kind::Knight => &KNIGHT_PST,
        Kind::Bishop => &BISHOP_PST,
        Kind::Rook => &ROOK_PST,
        Kind::Queen => &QUEEN_PST,
        Kind::King => &KING_PST,
    };
    if color == Color::White { table[sq] } else { table[sq ^ 56] }
}

/// Static evaluation from White's perspective (positive = good for White).
pub fn evaluate(state: &GameState) -> i32 {
    let mut score = 0;
    for (sq, slot) in state.board.iter().enumerate() {
        if let Some(p) = slot {
            let v = VALUES[kind_index(p.kind)] + pst(p.color, p.kind, sq);
            if p.color == Color::White { score += v; } else { score -= v; }
        }
    }
    score
}

// ---------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------

struct Searcher {
    deadline: Option<Instant>,
    nodes: u32,
    aborted: bool,
}

impl Searcher {
    /// Called at every node; returns true when the search should be abandoned.
    fn tick(&mut self) -> bool {
        self.nodes = self.nodes.wrapping_add(1);
        if self.nodes & 1023 == 0 {
            if let Some(dl) = self.deadline {
                if Instant::now() >= dl { self.aborted = true; }
            }
        }
        self.aborted
    }
}

/// MVV-LVA-ish ordering score: captures first, big victims before small ones.
fn move_score(state: &GameState, mv: &Move) -> i32 {
    let mut s = 0;
    if let Some(victim) = state.board[mv.to] {
        let attacker = state.board[mv.from].map_or(0, |p| VALUES[kind_index(p.kind)]);
        s += 10 * VALUES[kind_index(victim.kind)] - attacker;
    }
    if let Some(k) = mv.promotion { s += VALUES[kind_index(k)]; }
    s
}

fn order_moves(state: &GameState, mut moves: Vec<Move>) -> Vec<Move> {
    moves.sort_by(|a, b| move_score(state, b).cmp(&move_score(state, a)));
    moves
}

fn negamax(state: &GameState, depth: u32, mut alpha: i32, beta: i32, ply: u32, se: &mut Searcher) -> i32 {
    if se.tick() { return alpha; }
    let moves = legal_moves(state);
    if moves.is_empty() {
        let color = if state.white_to_move { Color::White } else { Color::Black };
        return if in_check(state, color) { -(MATE - ply as i32) } else { 0 };
    }
    if state.halfmove >= 100 { return 0; } // fifty-move draw
    if depth == 0 { return quiesce(state, alpha, beta, 6, se); }

    let mut best = i32::MIN;
    for mv in &order_moves(state, moves) {
        let next = apply_move(state, *mv);
        let score = -negamax(&next, depth - 1, -beta, -alpha, ply + 1, se);
        if se.aborted { return best.max(alpha); }
        if score > best { best = score; }
        if best > alpha { alpha = best; }
        if alpha >= beta { break; }
    }
    best
}

/// Capture-only search at the horizon so the bot doesn't hang material on
/// quiet-looking positions.
fn quiesce(state: &GameState, alpha_in: i32, beta: i32, qdepth: u32, se: &mut Searcher) -> i32 {
    if se.tick() { return alpha_in; }
    let sign = if state.white_to_move { 1 } else { -1 };
    let stand = sign * evaluate(state);
    if stand >= beta { return beta; }
    if qdepth == 0 { return stand.max(alpha_in); }

    let mut alpha = alpha_in.max(stand);
    let mut caps: Vec<Move> = legal_moves(state)
        .into_iter()
        .filter(|mv| state.board[mv.to].is_some() || mv.promotion.is_some() || Some(mv.to) == state.ep)
        .collect();
    caps.sort_by(|a, b| move_score(state, b).cmp(&move_score(state, a)));
    for mv in &caps {
        let next = apply_move(state, *mv);
        let score = -quiesce(&next, -beta, -alpha, qdepth - 1, se);
        if se.aborted { return alpha; }
        if score >= beta { return beta; }
        if score > alpha { alpha = score; }
    }
    alpha
}

/// One root iteration at a fixed depth. Returns None if the deadline hit.
fn root_iteration(state: &GameState, moves: &[Move], depth: u32, deadline: Option<Instant>) -> Option<Move> {
    let mut se = Searcher { deadline, nodes: 0, aborted: false };
    let mut alpha = -MATE;
    let mut scored: Vec<(Move, i32)> = Vec::with_capacity(moves.len());
    for mv in &order_moves(state, moves.to_vec()) {
        let next = apply_move(state, *mv);
        let score = -negamax(&next, depth - 1, -MATE, -alpha, 1, &mut se);
        if se.aborted { return None; }
        scored.push((*mv, score));
        if score > alpha { alpha = score; }
    }
    let best_score = scored.iter().map(|(_, s)| *s).max()?;
    // Random tie-breaking so games don't repeat identically.
    let candidates: Vec<Move> = scored.iter().filter(|(_, s)| *s == best_score).map(|(m, _)| *m).collect();
    Some(candidates[rand_index(candidates.len())])
}

fn rand_index(n: usize) -> usize {
    if n <= 1 { return 0; }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E3779B97F4A7C15);
    let mut x = nanos | 1;
    for _ in 0..8 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
    }
    (x % n as u64) as usize
}

/// Pick the bot's move for the given difficulty. Returns None if there are
/// no legal moves (checkmate/stalemate).
pub fn choose_move(state: &GameState, difficulty: Difficulty) -> Option<Move> {
    let moves = legal_moves(state);
    if moves.is_empty() { return None; }
    match difficulty {
        // Easy: pick a uniformly random legal move.
        Difficulty::Easy => Some(moves[rand_index(moves.len())]),
        // Medium: fixed-depth search with quiescence.
        Difficulty::Medium => {
            root_iteration(state, &moves, 3, None).or_else(|| Some(moves[0]))
        }
        // Hard: iterative deepening up to depth 6 with a 1.5 s budget;
        // keeps the best move from the last fully completed depth.
        Difficulty::Hard => {
            let deadline = Instant::now() + Duration::from_millis(1500);
            let mut best: Option<Move> = None;
            for depth in 1..=6u32 {
                match root_iteration(state, &moves, depth, Some(deadline)) {
                    Some(mv) => best = Some(mv),
                    None => break,
                }
                if Instant::now() >= deadline { break; }
            }
            best.or_else(|| Some(moves[0]))
        }
    }
}
