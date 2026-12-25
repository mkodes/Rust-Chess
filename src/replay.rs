//! Off-screen board rendering and GIF export.
//!
//! Reuses the exact Cburnett SVG artwork, board palette and highlight
//! colours of the live game to turn a list of positions into an animated
//! GIF replay. Shared by the in-app "Export GIF" button and the
//! `replay_cli` helper binary.

use crate::engine::{in_check, king_square, side_to_move, Color, GameState, Kind, Move};
use color_quant::NeuQuant;
use gif::{DisposalMethod, Encoder, Frame, Repeat};
use std::borrow::Cow;
use std::collections::HashMap;
use std::io;
use std::path::Path;

/// Coordinate margin around the board, matching the live board.
pub const MARGIN: u32 = 22;

const LIGHT: [u8; 3] = [240, 217, 181];
const DARK: [u8; 3] = [181, 136, 99];
/// egui light-theme panel fill — the margin around the board.
const MARGIN_BG: [u8; 3] = [248, 248, 248];
/// (rgb, alpha) overlays, same values as the live board.
const LAST_MOVE_OVERLAY: ([u8; 3], u8) = ([200, 200, 60], 90);
const CHECK_OVERLAY: ([u8; 3], u8) = ([255, 50, 50], 150);
const COORD_GRAY: u8 = 100;

/// Settings for a GIF replay export.
#[derive(Clone)]
pub struct GifOptions {
    /// Edge length of one board square in pixels.
    pub square: u32,
    /// How long each frame is shown, in milliseconds.
    pub delay_ms: u32,
    /// Draw rank/file coordinates around the board.
    pub coordinates: bool,
}

impl Default for GifOptions {
    fn default() -> Self {
        Self { square: 60, delay_ms: 500, coordinates: true }
    }
}

/// Canvas dimensions for the given options.
pub fn canvas_size(opts: &GifOptions) -> (u32, u32) {
    let side = MARGIN + 8 * opts.square;
    (side, side)
}

// ---------------------------------------------------------------------------
// Piece artwork: Cburnett SVG set ("no background", 3rd letter "t" variants)
// from Wikimedia Commons, embedded at compile time and rasterized with resvg.
// ---------------------------------------------------------------------------

fn piece_svg_sources() -> Vec<(Color, Kind, &'static str, &'static [u8])> {
    vec![
        (Color::White, Kind::King,   "Chess_klt45.svg", include_bytes!("../assets/pieces/Chess_klt45.svg")),
        (Color::White, Kind::Queen,  "Chess_qlt45.svg", include_bytes!("../assets/pieces/Chess_qlt45.svg")),
        (Color::White, Kind::Rook,   "Chess_rlt45.svg", include_bytes!("../assets/pieces/Chess_rlt45.svg")),
        (Color::White, Kind::Bishop, "Chess_blt45.svg", include_bytes!("../assets/pieces/Chess_blt45.svg")),
        (Color::White, Kind::Knight, "Chess_nlt45.svg", include_bytes!("../assets/pieces/Chess_nlt45.svg")),
        (Color::White, Kind::Pawn,   "Chess_plt45.svg", include_bytes!("../assets/pieces/Chess_plt45.svg")),
        (Color::Black, Kind::King,   "Chess_kdt45.svg", include_bytes!("../assets/pieces/Chess_kdt45.svg")),
        (Color::Black, Kind::Queen,  "Chess_qdt45.svg", include_bytes!("../assets/pieces/Chess_qdt45.svg")),
        (Color::Black, Kind::Rook,   "Chess_rdt45.svg", include_bytes!("../assets/pieces/Chess_rdt45.svg")),
        (Color::Black, Kind::Bishop, "Chess_bdt45.svg", include_bytes!("../assets/pieces/Chess_bdt45.svg")),
        (Color::Black, Kind::Knight, "Chess_ndt45.svg", include_bytes!("../assets/pieces/Chess_ndt45.svg")),
        (Color::Black, Kind::Pawn,   "Chess_pdt45.svg", include_bytes!("../assets/pieces/Chess_pdt45.svg")),
    ]
}

/// Rasterize an SVG to premultiplied-alpha RGBA pixels at the given size.
fn render_svg_to_rgba(svg: &[u8], size: u32) -> Vec<u8> {
    let opt = usvg::Options::default();
    let tree = usvg::Tree::from_data(svg, &opt).expect("invalid piece SVG");
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).expect("failed to allocate pixmap");
    let scale = size as f32 / tree.size().width().max(tree.size().height());
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.data().to_vec()
}

/// Rasterize every piece at `size` px; returns premultiplied RGBA buffers
/// (`size * size * 4` bytes each), keyed by (color, kind).
pub fn render_pieces(size: u32) -> HashMap<(Color, Kind), Vec<u8>> {
    piece_svg_sources()
        .into_iter()
        .map(|(color, kind, _name, svg)| ((color, kind), render_svg_to_rgba(&svg, size)))
        .collect()
}

// ---------------------------------------------------------------------------
// Tiny 3x5 bitmap font for the coordinate labels (digits 1-8, letters a-h).
// ---------------------------------------------------------------------------

fn glyph(ch: char) -> Option<[u8; 5]> {
    Some(match ch {
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        'a' | 'A' => [0b010, 0b101, 0b111, 0b101, 0b101],
        'b' | 'B' => [0b110, 0b101, 0b110, 0b101, 0b110],
        'c' | 'C' => [0b011, 0b100, 0b100, 0b100, 0b011],
        'd' | 'D' => [0b110, 0b101, 0b101, 0b101, 0b110],
        'e' | 'E' => [0b111, 0b100, 0b110, 0b100, 0b111],
        'f' | 'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
        'g' | 'G' => [0b011, 0b100, 0b101, 0b101, 0b011],
        'h' | 'H' => [0b101, 0b101, 0b111, 0b101, 0b101],
        _ => return None,
    })
}

fn draw_glyph(buf: &mut [u8], w: usize, x: i32, y: i32, rows: [u8; 5], scale: i32, gray: u8) {
    for (r, &row) in rows.iter().enumerate() {
        for c in 0..3 {
            if row & (1 << (2 - c)) != 0 {
                // Fill one scale x scale block, clamped to the canvas.
                for dy in 0..scale {
                    for dx in 0..scale {
                        let px = x + c as i32 * scale + dx;
                        let py = y + r as i32 * scale + dy;
                        if px < 0 || py < 0 || px >= w as i32 || py >= w as i32 { continue; }
                        let i = (py as usize * w + px as usize) * 4;
                        buf[i] = gray; buf[i + 1] = gray; buf[i + 2] = gray; buf[i + 3] = 255;
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Frame rendering (premultiplied RGBA; frames are fully opaque).
// ---------------------------------------------------------------------------

fn fill_rect(buf: &mut [u8], w: usize, x: usize, y: usize, size: usize, rgb: [u8; 3]) {
    for row in y..y + size {
        for col in x..x + size {
            let i = (row * w + col) * 4;
            buf[i] = rgb[0]; buf[i + 1] = rgb[1]; buf[i + 2] = rgb[2]; buf[i + 3] = 255;
        }
    }
}

/// Alpha-blend a premultiplied overlay colour over an opaque region.
fn overlay_rect(buf: &mut [u8], w: usize, x: usize, y: usize, size: usize, rgb: [u8; 3], alpha: u8) {
    let a = alpha as u32;
    let inv = 255 - a;
    for row in y..y + size {
        for col in x..x + size {
            let i = (row * w + col) * 4;
            for k in 0..3 {
                buf[i + k] = ((rgb[k] as u32 * a / 255) + buf[i + k] as u32 * inv / 255) as u8;
            }
        }
    }
}

/// Composite a premultiplied RGBA piece image (same size as the region).
fn blit_piece(buf: &mut [u8], w: usize, x0: usize, y0: usize, size: usize, piece: &[u8]) {
    for row in 0..size {
        for col in 0..size {
            let si = (row * size + col) * 4;
            let di = ((y0 + row) * w + (x0 + col)) * 4;
            let inv = 255 - piece[si + 3] as u32;
            for k in 0..3 {
                buf[di + k] = (piece[si + k] as u32 + buf[di + k] as u32 * inv / 255) as u8;
            }
            buf[di + 3] = 255;
        }
    }
}

/// Render one board position to a premultiplied RGBA frame, matching the
/// live board's colours, last-move/check highlights and coordinates.
pub fn render_frame(
    state: &GameState,
    last_move: Option<Move>,
    opts: &GifOptions,
    pieces: &HashMap<(Color, Kind), Vec<u8>>,
) -> Vec<u8> {
    let sq = opts.square as usize;
    let m = MARGIN as usize;
    let w = m + 8 * sq;
    let mut buf = vec![0u8; w * w * 4];

    // Margin background.
    for px in buf.chunks_exact_mut(4) {
        px[0] = MARGIN_BG[0]; px[1] = MARGIN_BG[1]; px[2] = MARGIN_BG[2]; px[3] = 255;
    }

    let side = side_to_move(state);
    let checked = in_check(state, side);
    let checked_king = if checked { king_square(&state.board, side) } else { None };

    for r in 0..8 {
        for c in 0..8 {
            let s = r * 8 + c;
            let x0 = m + c * sq;
            let y0 = r * sq;
            let is_light = (r + c) % 2 == 0;
            fill_rect(&mut buf, w, x0, y0, sq, if is_light { LIGHT } else { DARK });

            if last_move.map_or(false, |mv| mv.from == s || mv.to == s) {
                overlay_rect(&mut buf, w, x0, y0, sq, LAST_MOVE_OVERLAY.0, LAST_MOVE_OVERLAY.1);
            }
            if checked_king == Some(s) {
                overlay_rect(&mut buf, w, x0, y0, sq, CHECK_OVERLAY.0, CHECK_OVERLAY.1);
            }
            if let Some(p) = state.board[s] {
                if let Some(tex) = pieces.get(&(p.color, p.kind)) {
                    blit_piece(&mut buf, w, x0, y0, sq, tex);
                }
            }
        }
    }

    if opts.coordinates {
        let scale = (opts.square / 30).max(1) as i32;
        let gw = 3 * scale;
        let gh = 5 * scale;
        // Rank numbers, centred in the left margin.
        for r in 0..8 {
            if let Some(rows) = glyph((b'0' + (8 - r) as u8) as char) {
                let x = (MARGIN / 2) as i32 - gw / 2;
                let y = r as i32 * sq as i32 + sq as i32 / 2 - gh / 2;
                draw_glyph(&mut buf, w, x, y, rows, scale, COORD_GRAY);
            }
        }
        // File letters, centred in the bottom margin.
        for c in 0..8 {
            if let Some(rows) = glyph((b'a' + c as u8) as char) {
                let x = MARGIN as i32 + c as i32 * sq as i32 + sq as i32 / 2 - gw / 2;
                let y = 8 * sq as i32 + (MARGIN as i32 - gh) / 2;
                draw_glyph(&mut buf, w, x, y, rows, scale, COORD_GRAY);
            }
        }
    }

    buf
}

// ---------------------------------------------------------------------------
// GIF encoding.
// ---------------------------------------------------------------------------

/// Render `positions` (with the move that led to each one highlighted) as an
/// infinitely looping GIF and write it to `path`.
pub fn export_gif(
    path: &Path,
    positions: &[GameState],
    last_moves: &[Option<Move>],
    opts: &GifOptions,
) -> io::Result<()> {
    std::fs::write(path, encode_gif(positions, last_moves, opts)?)
}

/// Render `positions` as an infinitely looping GIF and save it as
/// `chess_replay.gif` in the user's Downloads folder. Earlier exports are
/// kept: a taken name becomes `chess_replay (1).gif`, and so on.
#[cfg(not(target_arch = "wasm32"))]
pub fn export_gif_to_downloads(
    positions: &[GameState],
    last_moves: &[Option<Move>],
    opts: &GifOptions,
) -> io::Result<std::path::PathBuf> {
    let dir = dirs::download_dir().ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "could not find the Downloads folder")
    })?;
    save_unique(&dir, &encode_gif(positions, last_moves, opts)?)
}

/// Write `bytes` to the first free `chess_replay*.gif` name in `dir`.
#[cfg(not(target_arch = "wasm32"))]
fn save_unique(dir: &Path, bytes: &[u8]) -> io::Result<std::path::PathBuf> {
    use std::io::Write;
    let mut n = 0;
    loop {
        let path = dir.join(match n {
            0 => "chess_replay.gif".to_string(),
            _ => format!("chess_replay ({n}).gif"),
        });
        match std::fs::File::create_new(&path) {
            Ok(mut file) => return file.write_all(bytes).map(|()| path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Render `positions` (with the move that led to each one highlighted) as an
/// infinitely looping GIF, returned as the bytes of the file.
///
/// A global 256-colour palette is trained with NeuQuant on a handful of
/// evenly spaced frames; each stored frame is then reduced to the bounding
/// box of pixels that changed since the previous frame, which keeps the file
/// small.
pub fn encode_gif(
    positions: &[GameState],
    last_moves: &[Option<Move>],
    opts: &GifOptions,
) -> io::Result<Vec<u8>> {
    if positions.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "no positions to export"));
    }
    let sq = opts.square;
    let m = MARGIN;
    let w = (m + 8 * sq) as usize;
    let pieces = render_pieces(sq);

    // --- Train the palette on a few evenly spaced frames. ---
    let n = positions.len();
    let sample_count = 8.min(n);
    let mut samples = Vec::with_capacity(sample_count * w * w * 4);
    for k in 0..sample_count {
        let i = if sample_count == 1 { 0 } else { k * (n - 1) / (sample_count - 1) };
        samples.extend_from_slice(&render_frame(
            &positions[i],
            last_moves.get(i).copied().flatten(),
            opts,
            &pieces,
        ));
    }
    let nq = NeuQuant::new(10, 256, &samples);
    drop(samples);
    let palette = nq.color_map_rgb();

    // 5-bit-per-channel lookup table so per-pixel quantisation is O(1).
    let mut lut = [0u8; 32768];
    let mut tmp = [0u8; 4];
    for r in 0..32 {
        for g in 0..32 {
            for b in 0..32 {
                tmp[0] = (r * 8) as u8;
                tmp[1] = (g * 8) as u8;
                tmp[2] = (b * 8) as u8;
                tmp[3] = 255;
                lut[(r << 10) | (g << 5) | b] = nq.index_of(&tmp).min(255) as u8;
            }
        }
    }

    let mut out = Vec::new();
    let mut enc = Encoder::new(&mut out, w as u16, w as u16, &palette)
        .map_err(|e| io::Error::other(e))?;
    enc.set_repeat(Repeat::Infinite).map_err(io::Error::other)?;

    let mut prev: Vec<u8> = Vec::new();
    for (i, state) in positions.iter().enumerate() {
        let frame = render_frame(
            state,
            last_moves.get(i).copied().flatten(),
            opts,
            &pieces,
        );
        let mut indices = vec![0u8; w * w];
        for (px, dst) in frame.chunks_exact(4).zip(indices.iter_mut()) {
            let key = ((px[0] as usize) >> 3) << 10 | ((px[1] as usize) >> 3) << 5 | ((px[2] as usize) >> 3);
            *dst = lut[key];
        }

        // Bounding box of everything that changed since the previous frame.
        let mut bbox: Option<(usize, usize, usize, usize)> = None;
        if !prev.is_empty() {
            let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
            let mut changed = false;
            for (y, row) in indices.chunks(w).enumerate() {
                let prev_row = &prev[y * w..(y + 1) * w];
                for (x, &v) in row.iter().enumerate() {
                    if v != prev_row[x] {
                        changed = true;
                        if x < x0 { x0 = x; }
                        if x > x1 { x1 = x; }
                        if y < y0 { y0 = y; }
                        if y > y1 { y1 = y; }
                    }
                }
            }
            if changed { bbox = Some((x0, y0, x1, y1)); }
        }
        let (left, top, fw, fh) = match bbox {
            Some((x0, y0, x1, y1)) => {
                (x0 as u16, y0 as u16, (x1 - x0 + 1) as u16, (y1 - y0 + 1) as u16)
            }
            // First frame (or an unchanged position): write the full canvas.
            None => (0, 0, w as u16, w as u16),
        };
        let mut sub = Vec::with_capacity(fw as usize * fh as usize);
        for y in top as usize..top as usize + fh as usize {
            let row = &indices[y * w + left as usize..y * w + left as usize + fw as usize];
            sub.extend_from_slice(row);
        }

        enc.write_frame(&Frame {
            delay: (opts.delay_ms / 10).max(2) as u16,
            dispose: DisposalMethod::Keep,
            transparent: None,
            needs_user_input: false,
            top,
            left,
            width: fw,
            height: fh,
            interlaced: false,
            palette: None,
            buffer: Cow::Owned(sub),
        }).map_err(io::Error::other)?;
        prev = indices;
    }
    drop(enc); // writes the GIF trailer
    Ok(out)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn saving_never_overwrites_an_earlier_export() {
        let dir = std::env::temp_dir().join(format!("chess-ai-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = save_unique(&dir, b"one").unwrap();
        let second = save_unique(&dir, b"two").unwrap();
        assert_eq!(first, dir.join("chess_replay.gif"));
        assert_eq!(second, dir.join("chess_replay (1).gif"));
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        assert_eq!(std::fs::read(&second).unwrap(), b"two");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn encoded_gif_is_complete() {
        let opts = GifOptions { square: 20, ..Default::default() };
        let gif = encode_gif(&[GameState::new()], &[None], &opts).unwrap();
        assert!(gif.starts_with(b"GIF89a"));
        assert_eq!(gif.last(), Some(&0x3B));
    }
}
