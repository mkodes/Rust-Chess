//! Command-line GIF replay renderer (uses the same renderer as the GUI's
//! "Export GIF" button).
//!
//! Usage:
//!   replay_cli <positions.txt> <out.gif> [--delay-ms N] [--square N] [--no-coordinates]
//!
//! The input file holds one position per line:
//!
//!     <FEN> [<uci-move>]
//!
//! where the optional UCI move (e.g. "e2e4", "e7e8q") is the move that
//! produced that position and gets highlighted in the animation. Blank lines
//! and lines starting with '#' are ignored.

use chess_ai::engine::{parse_fen, Kind, Move};
use chess_ai::replay::{export_gif, GifOptions};
use std::path::Path;
use std::process::exit;

fn parse_square(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.len() != 2 { return None; }
    let file = b[0].wrapping_sub(b'a');
    let rank_digit = b[1].wrapping_sub(b'0');
    if !(0..8).contains(&file) || !(1..=8).contains(&rank_digit) { return None; }
    Some((8 - rank_digit as usize) * 8 + file as usize)
}

fn parse_uci(s: &str) -> Option<Move> {
    let (from, to, promo) = match s.len() {
        4 => (s.get(0..2)?, s.get(2..4)?, None),
        5 => (s.get(0..2)?, s.get(2..4)?, Some(s.get(4..5)?)),
        _ => return None,
    };
    let from = parse_square(from)?;
    let to = parse_square(to)?;
    let promotion = match promo {
        None => None,
        Some("q") => Some(Kind::Queen),
        Some("r") => Some(Kind::Rook),
        Some("b") => Some(Kind::Bishop),
        Some("n") => Some(Kind::Knight),
        _ => return None,
    };
    Some(Move { from, to, promotion })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut positional: Vec<String> = Vec::new();
    let mut opts = GifOptions::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--delay-ms" => {
                opts.delay_ms = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(opts.delay_ms);
                i += 1;
            }
            "--square" => {
                opts.square = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(opts.square);
                i += 1;
            }
            "--no-coordinates" => opts.coordinates = false,
            other => positional.push(other.to_string()),
        }
        i += 1;
    }
    if positional.len() != 2 {
        eprintln!("usage: replay_cli <positions.txt> <out.gif> [--delay-ms N] [--square N] [--no-coordinates]");
        exit(1);
    }
    let input = &positional[0];
    let output = Path::new(&positional[1]);

    let text = match std::fs::read_to_string(input) {
        Ok(t) => t,
        Err(e) => { eprintln!("cannot read {input}: {e}"); exit(1); }
    };
    let mut positions = Vec::new();
    let mut last_moves = Vec::new();
    for (ln, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        let mut it = line.split_whitespace();
        let fen = it.next().unwrap_or("");
        let mv = it.next().and_then(parse_uci);
        if mv.is_some() && it.next().is_some() {
            eprintln!("line {}: too many fields", ln + 1);
            exit(1);
        }
        positions.push(parse_fen(fen));
        last_moves.push(mv);
    }
    if positions.is_empty() {
        eprintln!("no positions found in {input}");
        exit(1);
    }

    match export_gif(output, &positions, &last_moves, &opts) {
        Ok(()) => {
            let size = std::fs::metadata(output).map(|m| m.len()).unwrap_or(0);
            println!(
                "Wrote {} frames to {} ({:.1} KB)",
                positions.len(),
                output.display(),
                size as f64 / 1024.0
            );
        }
        Err(e) => { eprintln!("export failed: {e}"); exit(1); }
    }
}
