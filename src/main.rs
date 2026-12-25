//! Graphical chess (egui/eframe): play against the bot with three
//! difficulty levels. Pieces use the classic Cburnett artwork (the
//! "no background", 3rd-letter-"t" SVGs from Wikimedia Commons), embedded
//! at compile time and rasterized at startup with resvg.

#[cfg(target_arch = "wasm32")]
mod web;

use chess_ai::ai::Difficulty;
use chess_ai::engine::{
    apply_move, game_result, in_check, king_square, legal_moves, side_to_move, square_name,
    Color, GameResult, GameState, Kind, Move,
};
use chess_ai::replay;
#[cfg(not(target_arch = "wasm32"))]
use chess_ai::replay::GifOptions;
use eframe::egui;
use std::collections::HashMap;
use std::sync::mpsc;

const LIGHT: egui::Color32 = egui::Color32::from_rgb(240, 217, 181);
const DARK: egui::Color32 = egui::Color32::from_rgb(181, 136, 99);
fn sel_color() -> egui::Color32 { egui::Color32::from_rgba_unmultiplied(70, 160, 70, 120) }
fn last_color() -> egui::Color32 { egui::Color32::from_rgba_unmultiplied(200, 200, 60, 90) }
fn check_color() -> egui::Color32 { egui::Color32::from_rgba_unmultiplied(255, 50, 50, 150) }
fn hint_color() -> egui::Color32 { egui::Color32::from_rgba_unmultiplied(20, 90, 30, 170) }
fn capture_hint_color() -> egui::Color32 { egui::Color32::from_rgba_unmultiplied(20, 20, 20, 110) }

struct ChessApp {
    /// Lets background threads wake the UI when they finish.
    #[cfg(not(target_arch = "wasm32"))]
    ctx: egui::Context,
    /// Browsers have no threads here, so a Web Worker does the slow work.
    #[cfg(target_arch = "wasm32")]
    worker: web::BackgroundWorker,
    state: GameState,
    /// (position before the move, the move itself) — used by Undo.
    history: Vec<(GameState, Option<Move>)>,
    selected: Option<usize>,
    selected_moves: Vec<Move>,
    last_move: Option<Move>,
    player_color: Color,
    difficulty: Difficulty,
    /// Receiver for the bot's move, computed on a background thread.
    bot_rx: Option<mpsc::Receiver<Move>>,
    /// A pawn move to the last rank waiting for a promotion choice.
    pending_promotion: Option<Move>,
    log: Vec<String>,
    result: Option<GameResult>,
    piece_textures: HashMap<(Color, Kind), egui::TextureHandle>,
    /// Receiver for the GIF replay, rendered on a background thread.
    /// Yields a description of where the file went.
    gif_rx: Option<mpsc::Receiver<Result<String, String>>>,
    /// Status line shown after a GIF export finished (or failed).
    gif_message: Option<String>,
}

impl ChessApp {
    fn new(ctx: egui::Context) -> ChessApp {
        let app = ChessApp {
            piece_textures: load_piece_textures(&ctx),
            #[cfg(target_arch = "wasm32")]
            worker: web::BackgroundWorker::new(ctx),
            #[cfg(not(target_arch = "wasm32"))]
            ctx,
            state: GameState::new(),
            history: Vec::new(),
            selected: None,
            selected_moves: Vec::new(),
            last_move: None,
            player_color: Color::White,
            difficulty: Difficulty::Medium,
            bot_rx: None,
            pending_promotion: None,
            log: Vec::new(),
            result: None,
            gif_rx: None,
            gif_message: None,
        };
        app
    }

    fn new_game(&mut self, color: Color, difficulty: Difficulty) {
        self.state = GameState::new();
        self.history.clear();
        self.selected = None;
        self.selected_moves.clear();
        self.last_move = None;
        self.pending_promotion = None;
        self.log.clear();
        self.result = None;
        self.gif_message = None;
        self.player_color = color;
        self.difficulty = difficulty;
        self.bot_rx = None;
        if color == Color::Black {
            self.start_bot();
        }
    }

    fn start_bot(&mut self) {
        if !matches!(self.result, None) { return; }
        let (tx, rx) = mpsc::channel();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let state = self.state.clone();
            let difficulty = self.difficulty;
            let ctx = self.ctx.clone();
            std::thread::spawn(move || {
                if let Some(mv) = chess_ai::ai::choose_move(&state, difficulty) {
                    let _ = tx.send(mv);
                }
                ctx.request_repaint();
            });
        }
        #[cfg(target_arch = "wasm32")]
        self.worker.choose_move(&self.state, self.difficulty, tx);
        self.bot_rx = Some(rx);
    }

    /// Collect the bot's move if the search thread finished.
    fn poll_bot(&mut self) {
        let Some(rx) = self.bot_rx.as_ref() else { return };
        match rx.try_recv() {
            Ok(mv) => {
                self.bot_rx = None;
                self.apply_move(mv);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                // Bot had no move (game already over) — just re-check status.
                self.bot_rx = None;
                let res = game_result(&self.state);
                if !matches!(res, GameResult::Ongoing) { self.result = Some(res); }
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    /// Start rendering an animated GIF replay of the game so far.
    fn start_gif_export(&mut self) {
        if self.gif_rx.is_some() || self.history.is_empty() {
            return;
        }
        // Snapshot: the position before each move, plus the final position.
        let mut positions: Vec<GameState> = Vec::with_capacity(self.history.len() + 1);
        let mut last_moves: Vec<Option<Move>> = Vec::with_capacity(self.history.len() + 1);
        for (state, mv) in &self.history {
            positions.push(state.clone());
            last_moves.push(*mv);
        }
        positions.push(self.state.clone());
        last_moves.push(None);

        self.gif_message = None;
        let (tx, rx) = mpsc::channel();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let ctx = self.ctx.clone();
            std::thread::spawn(move || {
                let result =
                    replay::export_gif_to_downloads(&positions, &last_moves, &GifOptions::default())
                        .map(|path| path.display().to_string())
                        .map_err(|e| e.to_string());
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
        #[cfg(target_arch = "wasm32")]
        self.worker.export_gif(&positions, &last_moves, tx);
        self.gif_rx = Some(rx);
    }

    /// Collect the GIF export result if the render thread finished.
    fn poll_gif(&mut self) {
        let Some(rx) = self.gif_rx.as_ref() else { return };
        match rx.try_recv() {
            Ok(Ok(saved_to)) => {
                self.gif_rx = None;
                self.gif_message = Some(format!("Saved: {saved_to}"));
            }
            Ok(Err(e)) => {
                self.gif_rx = None;
                self.gif_message = Some(format!("GIF export failed: {e}"));
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.gif_rx = None;
                self.gif_message = Some("GIF export failed.".into());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    fn apply_move(&mut self, mv: Move) {
        self.log.push(move_to_string(&self.state, mv));
        self.history.push((self.state.clone(), Some(mv)));
        self.state = apply_move(&self.state, mv);
        self.last_move = Some(mv);
        self.selected = None;
        self.selected_moves.clear();
        self.pending_promotion = None;

        let res = game_result(&self.state);
        if !matches!(res, GameResult::Ongoing) {
            self.result = Some(res);
        } else if side_to_move(&self.state) == self.player_color.other() {
            self.start_bot();
        }
    }

    fn undo(&mut self) {
        self.bot_rx = None; // abandon the bot's pending search
        self.pending_promotion = None;
        self.result = None;
        // Step back until it is the player's turn again (at most two plies).
        for _ in 0..2 {
            match self.history.pop() {
                Some((prev, _)) => {
                    self.state = prev;
                    if side_to_move(&self.state) == self.player_color { break; }
                }
                None => break,
            }
        }
        self.log.truncate(self.history.len());
        self.last_move = self.history.last().and_then(|(_, mv)| *mv);
        self.selected = None;
        self.selected_moves.clear();
        if side_to_move(&self.state) == self.player_color.other() {
            self.start_bot();
        }
    }

    fn on_square_clicked(&mut self, sq: usize) {
        if self.result.is_some() || self.pending_promotion.is_some() || self.bot_rx.is_some() {
            return;
        }
        if side_to_move(&self.state) != self.player_color { return; }

        // Try to complete the selected piece's move.
        if self.selected.is_some() {
            let targets: Vec<Move> = self.selected_moves.iter().copied().filter(|m| m.to == sq).collect();
            if !targets.is_empty() {
                if targets[0].promotion.is_some() {
                    self.pending_promotion = Some(targets[0]);
                } else {
                    self.apply_move(targets[0]);
                }
                return;
            }
        }
        // Otherwise select / reselect one of our own pieces.
        if let Some(p) = self.state.board[sq] {
            if p.color == self.player_color {
                if self.selected == Some(sq) {
                    self.selected = None;
                    self.selected_moves.clear();
                } else {
                    self.selected = Some(sq);
                    self.selected_moves = legal_moves(&self.state).into_iter()
                        .filter(|m| m.from == sq).collect();
                }
                return;
            }
        }
        self.selected = None;
        self.selected_moves.clear();
    }

    fn status_text(&self) -> String {
        if let Some(res) = &self.result {
            return match res {
                GameResult::Checkmate(w) => format!(
                    "Checkmate — {} wins!",
                    if *w == Color::White { "White" } else { "Black" }
                ),
                GameResult::Stalemate => "Draw — stalemate.".into(),
                GameResult::DrawFiftyMove => "Draw — fifty-move rule.".into(),
                GameResult::DrawInsufficient => "Draw — insufficient material.".into(),
                GameResult::Ongoing => String::new(),
            };
        }
        let side = side_to_move(&self.state);
        let who = if side == self.player_color { "Your move" } else { "Bot is thinking" };
        if in_check(&self.state, side) { format!("{who} — CHECK!") } else { who.to_string() }
    }

    fn status_color(&self, visuals: &egui::Visuals) -> egui::Color32 {
        match &self.result {
            Some(GameResult::Checkmate(w)) if *w == self.player_color => egui::Color32::from_rgb(40, 160, 40),
            Some(GameResult::Checkmate(_)) => egui::Color32::from_rgb(200, 60, 60),
            Some(_) => egui::Color32::GRAY,
            None => {
                let side = side_to_move(&self.state);
                if in_check(&self.state, side) { egui::Color32::from_rgb(220, 60, 60) }
                else { visuals.text_color() }
            }
        }
    }

    /// Draw the board; returns the clicked square, if any.
    fn draw_board(&self, ui: &mut egui::Ui) -> Option<usize> {
        let coord_margin = 22.0;
        let avail = ui.available_size();
        let board_px = (avail.x - coord_margin).min(avail.y - coord_margin).floor().max(320.0);
        let sq = board_px / 8.0;
        let total = egui::vec2(board_px + coord_margin, board_px + coord_margin);

        let (rect, response) = ui.allocate_at_least(total, egui::Sense::click());
        let painter = ui.painter();
        // Leave the left margin for rank numbers; board starts after it.
        let origin = egui::pos2(rect.min.x + coord_margin, rect.min.y);
        let board_rect = egui::Rect::from_min_size(origin, egui::vec2(board_px, board_px));

        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        let side = side_to_move(&self.state);
        let checked = in_check(&self.state, side);
        let checked_king = if checked { king_square(&self.state.board, side) } else { None };

        for r in 0..8 {
            for c in 0..8 {
                let s = r * 8 + c;
                let sq_rect = egui::Rect::from_min_size(
                    origin + egui::vec2(c as f32 * sq, r as f32 * sq),
                    egui::vec2(sq, sq),
                );
                let is_light = (r + c) % 2 == 0;
                painter.rect_filled(sq_rect, 0.0, if is_light { LIGHT } else { DARK });

                if self.last_move.map_or(false, |m| m.from == s || m.to == s) {
                    painter.rect_filled(sq_rect, 0.0, last_color());
                }
                if self.selected == Some(s) {
                    painter.rect_filled(sq_rect, 0.0, sel_color());
                }
                if checked_king == Some(s) {
                    painter.rect_filled(sq_rect, 0.0, check_color());
                }

                if let Some(p) = self.state.board[s] {
                    if let Some(tex) = self.piece_textures.get(&(p.color, p.kind)) {
                        painter.image(tex.id(), sq_rect, uv, egui::Color32::WHITE);
                    }
                }

                // Legal-move hints for the selected piece.
                if self.selected_moves.iter().any(|m| m.to == s) {
                    let center = sq_rect.center();
                    if self.state.board[s].is_some() || Some(s) == self.state.ep {
                        painter.circle_stroke(center, sq * 0.44, egui::Stroke::new(sq * 0.09, capture_hint_color()));
                    } else {
                        painter.circle_filled(center, sq * 0.14, hint_color());
                    }
                }
            }
        }

        // Coordinates.
        let small = egui::FontId::proportional((sq * 0.24).max(10.0));
        let coord_color = egui::Color32::from_gray(100);
        for c in 0..8 {
            let pos = origin + egui::vec2((c as f32 + 0.5) * sq, board_px + sq * 0.18);
            painter.text(pos, egui::Align2::CENTER_CENTER, format!("{}", (b'a' + c as u8) as char), small.clone(), coord_color);
        }
        for r in 0..8 {
            let pos = origin + egui::vec2(-sq * 0.18, (r as f32 + 0.5) * sq);
            painter.text(pos, egui::Align2::CENTER_CENTER, format!("{}", 8 - r), small.clone(), coord_color);
        }
        let _ = board_rect;

        if response.clicked() {
            if let Some(pointer) = response.interact_pointer_pos() {
                let x = pointer.x - origin.x;
                let y = pointer.y - origin.y;
                if x >= 0.0 && y >= 0.0 && x < board_px && y < board_px {
                    let c = (x / sq) as usize;
                    let r = (y / sq) as usize;
                    if c < 8 && r < 8 { return Some(r * 8 + c); }
                }
            }
        }
        None
    }
}

fn load_piece_textures(ctx: &egui::Context) -> HashMap<(Color, Kind), egui::TextureHandle> {
    const TEX_SIZE: u32 = 512;
    // tiny-skia/resvg output is premultiplied alpha.
    replay::render_pieces(TEX_SIZE)
        .into_iter()
        .map(|((color, kind), pixels)| {
            let image = egui::ColorImage::from_rgba_premultiplied([TEX_SIZE as usize; 2], &pixels);
            let name = format!("piece_{color:?}_{kind:?}");
            let tex = ctx.load_texture(name, image, egui::TextureOptions::LINEAR);
            ((color, kind), tex)
        })
        .collect()
}

/// SAN-like notation for the move list ("Nf3", "exd5", "O-O", "e8=Q+").
fn move_to_string(state: &GameState, mv: Move) -> String {
    let piece = state.board[mv.from].expect("move from empty square");
    let base = if piece.kind == Kind::King && (mv.to as isize - mv.from as isize).abs() == 2 {
        if mv.to > mv.from { "O-O".to_string() } else { "O-O-O".to_string() }
    } else {
        let mut s = String::new();
        if piece.kind != Kind::Pawn { s.push_str(piece.kind.san_prefix()); }
        let capture = state.board[mv.to].is_some()
            || (piece.kind == Kind::Pawn && Some(mv.to) == state.ep);
        if capture {
            if piece.kind == Kind::Pawn {
                s.push_str(&square_name(mv.from)[..1]); // originating file
            }
            s.push('x');
        }
        s.push_str(&square_name(mv.to));
        if let Some(k) = mv.promotion {
            s.push('=');
            s.push(k.char() as _);
        }
        s
    };
    // Append +/# when the move gives check or mate.
    let next = apply_move(state, mv);
    if in_check(&next, side_to_move(&next)) {
        return if legal_moves(&next).is_empty() { format!("{base}#") } else { format!("{base}+") };
    }
    base
}

impl eframe::App for ChessApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_bot();
        self.poll_gif();

        // Top control bar.
        egui::TopBottomPanel::top("controls").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(6.0);
                ui.strong("Chess vs Bot");
                ui.add_space(14.0);

                ui.label("Difficulty:");
                egui::ComboBox::from_id_salt("difficulty")
                    .selected_text(self.difficulty.label())
                    .show_ui(ui, |ui| {
                        for d in Difficulty::all() {
                            ui.selectable_value(&mut self.difficulty, d, d.label());
                        }
                    });

                ui.add_space(10.0);
                ui.label("Play as:");
                ui.radio_value(&mut self.player_color, Color::White, "White");
                ui.radio_value(&mut self.player_color, Color::Black, "Black");

                ui.add_space(10.0);
                if ui.button("New Game").clicked() {
                    let (color, diff) = (self.player_color, self.difficulty);
                    self.new_game(color, diff);
                }
                let can_undo = self.bot_rx.is_none()
                    && self.pending_promotion.is_none()
                    && self.history.len() >= 2
                    && (self.result.is_some() || side_to_move(&self.state) == self.player_color);
                if ui.add_enabled(can_undo, egui::Button::new("Undo")).clicked() {
                    self.undo();
                }

                let can_export = !self.history.is_empty() && self.gif_rx.is_none();
                if ui.add_enabled(can_export, egui::Button::new("Export GIF")).clicked() {
                    self.start_gif_export();
                }
                if self.gif_rx.is_some() {
                    ui.label("rendering replay\u{2026}");
                } else if let Some(msg) = &self.gif_message {
                    ui.label(msg);
                }

                ui.add_space(14.0);
                ui.separator();
                ui.add_space(14.0);

                ui.colored_label(self.status_color(ui.visuals()), self.status_text());
                if self.bot_rx.is_some() { ui.spinner(); }
            });
            ui.add_space(6.0);
        });

        // Move list on the right.
        egui::SidePanel::right("moves")
            .default_width(230.0)
            .show(ctx, |ui| {
                ui.strong("Moves");
                ui.add_space(4.0);
                ui.separator();
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        let mut i = 0;
                        while i < self.log.len() {
                            ui.horizontal(|ui| {
                                ui.label(format!("{}.", i / 2 + 1));
                                ui.monospace(&self.log[i]);
                                if i + 1 < self.log.len() { ui.monospace(&self.log[i + 1]); }
                            });
                            i += 2;
                        }
                    });
            });

        // Board in the middle.
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                if let Some(sq) = self.draw_board(ui) {
                    self.on_square_clicked(sq);
                }
            });
        });

        // Promotion chooser.
        if self.pending_promotion.is_some() {
            egui::Window::new("Promote pawn")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Promote to:");
                    ui.horizontal(|ui| {
                        for k in [Kind::Queen, Kind::Rook, Kind::Bishop, Kind::Knight] {
                            let btn = egui::Button::new(
                                egui::RichText::new(k.char().to_string()).size(24.0),
                            );
                            if ui.add(btn).clicked() {
                                if let Some(mv) = self.pending_promotion {
                                    self.apply_move(Move { promotion: Some(k), ..mv });
                                }
                            }
                        }
                    });
                });
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {
    web::start();
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1024.0, 760.0])
            .with_min_inner_size([720.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Chess — play against the bot",
        options,
        Box::new(|cc| Ok(Box::new(ChessApp::new(cc.egui_ctx.clone())))),
    )
}
