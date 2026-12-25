# Chess (Rust) — play against a bot with 3 difficulty levels

A complete chess game written in Rust with a graphical interface built on
[egui](https://github.com/emilk/egui) / [eframe](https://github.com/emilk/eframe).

## Features

- Full chess rules: castling, en passant, pawn promotion (with a chooser
  window), check / checkmate / stalemate detection, the fifty-move rule and
  insufficient-material draws.
- Play as White or Black against the bot.
- Three bot levels:
  - **Easy** — picks a random legal move.
  - **Medium** — fixed-depth (3 ply) alpha-beta search with quiescence search.
  - **Hard** — iterative deepening (up to 6 ply) alpha-beta search with a
    1.5 s thinking budget, piece-square-table evaluation and MVV-LVA move
    ordering.
- The bot thinks on a background thread, so the UI never freezes.
- Move hints, last-move and check highlights, move list in SAN-like
  notation, and Undo.
- Pieces use the classic **Cburnett** artwork — the "no background" (3rd
  letter `t`) SVGs from the [Wikimedia Commons SVG chess pieces category](
  https://commons.wikimedia.org/wiki/Category:SVG_chess_pieces). They are
  embedded in the binary at compile time and rasterized at startup with
  [`resvg`](https://crates.io/crates/resvg), so the game ships as a single
  portable `.exe` with no external asset files.

### Piece artwork attribution

The chess piece images are the Cburnett set by Colin M.L. Burnett, taken from
[Wikimedia Commons](https://commons.wikimedia.org/wiki/Category:SVG_chess_pieces)
and used under the licenses stated there.

## Running

Download the zip then cd into that directory with:

```sh
cd <path-to-folder>/Rust-Chess-main
```

Then execute this to run the game:

```sh
cargo run --release --bin chess-ai
```

> Use `--release`: the Hard bot relies on the optimizer to search deeply.

### In the browser

The same game also compiles to WebAssembly (`wasm32-unknown-unknown`). The
sibling `chess-rust-web` project builds it and serves it on a single page.

## Replay feature
To replay a game, either export the game within the chess game or use the `replay_cli` binary like so:
```sh
cargo run --release --bin replay_cli <positions-txt-file> <output-gif-name>
```

For example:
```sh
cargo run --release --bin replay_cli positions.txt game_replay.gif
```

**Export GIF** in the game saves `chess_replay.gif` to your Downloads folder
(`chess_replay (1).gif`, ... if that name is taken). In the browser it is an
ordinary download, so it goes wherever the browser puts those.

## Tests

The move generator is validated against the standard perft suite
(start position, Kiwipete, en-passant/pin and promotion positions):

```sh
cargo test --release
```

## Project layout

| File           | Contents                                              |
|----------------|-------------------------------------------------------|
| `src/engine.rs`| Board representation, move generation, legality, FEN, perft |
| `src/ai.rs`    | Bot: negamax + alpha-beta + quiescence, 3 difficulties |
| `src/replay.rs`| Off-screen board rendering and GIF export             |
| `src/main.rs`  | egui/eframe GUI                                       |
| `src/web.rs`   | Browser entry point, Web Worker and GIF download      |

## Controls

- Click one of your pieces to select it; dots show legal moves, rings show
  captures. Click a highlighted square to move.
- **New Game** applies the current difficulty / color choices.
- **Undo** takes back your last move (and the bot's reply).
