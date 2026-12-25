//! Browser support: page start-up, the Web Worker that keeps the page
//! responsive, and downloading exported GIFs.
//!
//! The worker loads this same WebAssembly module and calls the `worker_*`
//! exports below. Positions travel as FEN strings and moves as
//! `[from, to, promotion]` bytes.

use chess_ai::ai::{self, Difficulty};
use chess_ai::engine::{parse_fen, to_fen, GameState, Kind, Move};
use chess_ai::replay::{self, GifOptions};
use eframe::egui;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use wasm_bindgen::prelude::*;
use web_sys::{HtmlAnchorElement, HtmlCanvasElement, MessageEvent, Worker, WorkerOptions, WorkerType};

/// Script that hosts the worker, served next to the page.
const WORKER_URL: &str = "worker.js";
const GIF_NAME: &str = "chess_replay.gif";
const PROMOTIONS: [Kind; 4] = [Kind::Queen, Kind::Rook, Kind::Bishop, Kind::Knight];
/// `from` value meaning "no move".
const NO_MOVE: u8 = 255;

/// Run the game on the `<canvas id="chess">` element.
pub fn start() {
    // The worker loads this module too, but has no window to draw in.
    let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
    let canvas: HtmlCanvasElement = document
        .get_element_by_id("chess")
        .expect("page has no #chess element")
        .dyn_into()
        .expect("#chess is not a canvas");
    wasm_bindgen_futures::spawn_local(async move {
        let result = eframe::WebRunner::new()
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(|cc| Ok(Box::new(crate::ChessApp::new(cc.egui_ctx.clone())))),
            )
            .await;
        if let Some(status) = document.get_element_by_id("status") {
            match result {
                Ok(()) => status.remove(),
                Err(e) => status.set_text_content(Some(&format!("Could not start the game: {e:?}"))),
            }
        }
    });
}

enum Job {
    Move(Sender<Move>),
    Gif(Sender<Result<String, String>>),
}

/// Runs bot searches and GIF rendering off the page's main thread.
pub struct BackgroundWorker {
    worker: Worker,
    next_id: u32,
    jobs: Rc<RefCell<HashMap<u32, Job>>>,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
}

impl BackgroundWorker {
    pub fn new(ctx: egui::Context) -> Self {
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let worker = Worker::new_with_options(WORKER_URL, &options).expect("could not start worker");
        let jobs: Rc<RefCell<HashMap<u32, Job>>> = Rc::default();

        // Replies are `[id, bytes]`, or `[id, null]` when the job failed.
        let pending = jobs.clone();
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let reply = js_sys::Array::from(&event.data());
            let id = reply.get(0).as_f64().unwrap_or_default() as u32;
            let bytes = reply.get(1).dyn_into::<js_sys::Uint8Array>().ok();
            match pending.borrow_mut().remove(&id) {
                // Without a move the sender is dropped, which tells the game
                // that the bot had none.
                Some(Job::Move(tx)) => {
                    if let Some(mv) = bytes.and_then(|b| decode_move(&b.to_vec())) {
                        let _ = tx.send(mv);
                    }
                }
                Some(Job::Gif(tx)) => {
                    let result = match bytes {
                        Some(gif) => download(&gif)
                            .map(|()| format!("{GIF_NAME} (browser downloads)"))
                            .map_err(|e| format!("{e:?}")),
                        None => Err("rendering failed".into()),
                    };
                    let _ = tx.send(result);
                }
                None => {}
            }
            ctx.request_repaint();
        });
        worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));

        Self { worker, next_id: 0, jobs, _on_message: on_message }
    }

    pub fn choose_move(&mut self, state: &GameState, difficulty: Difficulty, tx: Sender<Move>) {
        let level = Difficulty::all().iter().position(|d| *d == difficulty).unwrap_or(0);
        self.post(Job::Move(tx), "worker_choose_move", to_fen(state).into(), (level as u32).into());
    }

    pub fn export_gif(
        &mut self,
        positions: &[GameState],
        last_moves: &[Option<Move>],
        tx: Sender<Result<String, String>>,
    ) {
        let fens = positions.iter().map(to_fen).collect::<Vec<_>>().join("\n");
        let moves: Vec<u8> = last_moves.iter().flat_map(|mv| encode_move(*mv)).collect();
        let moves = js_sys::Uint8Array::from(moves.as_slice());
        self.post(Job::Gif(tx), "worker_encode_gif", fens.into(), moves.into());
    }

    /// Ask the worker to call the exported function `name` with two arguments.
    fn post(&mut self, job: Job, name: &str, a: JsValue, b: JsValue) {
        let id = self.next_id;
        self.next_id += 1;
        let message = js_sys::Array::of4(&id.into(), &name.into(), &a, &b);
        // On failure the job (and its sender) is dropped, ending the wait.
        if self.worker.post_message(&message).is_ok() {
            self.jobs.borrow_mut().insert(id, job);
        }
    }
}

/// Have the browser download `gif`.
fn download(gif: &js_sys::Uint8Array) -> Result<(), JsValue> {
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("image/gif");
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(
        &js_sys::Array::of1(gif),
        &options,
    )?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let document = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
    let link: HtmlAnchorElement = document.create_element("a")?.dyn_into()?;
    link.set_href(&url);
    link.set_download(GIF_NAME);
    link.click();
    // Free the data later: the download may not have started reading it yet.
    let revoke = Closure::once_into_js(move || web_sys::Url::revoke_object_url(&url));
    web_sys::window()
        .ok_or("no window")?
        .set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 60_000)?;
    Ok(())
}

fn encode_move(mv: Option<Move>) -> [u8; 3] {
    let Some(mv) = mv else { return [NO_MOVE, 0, 0] };
    let promotion = mv
        .promotion
        .and_then(|kind| PROMOTIONS.iter().position(|k| *k == kind))
        .map_or(0, |i| i as u8 + 1);
    [mv.from as u8, mv.to as u8, promotion]
}

fn decode_move(bytes: &[u8]) -> Option<Move> {
    let &[from, to, promotion] = bytes else { return None };
    if from == NO_MOVE { return None; }
    let promotion = (promotion as usize).checked_sub(1).and_then(|i| PROMOTIONS.get(i).copied());
    Some(Move { from: from as usize, to: to as usize, promotion })
}

/// Worker side of [`BackgroundWorker::choose_move`].
#[wasm_bindgen]
pub fn worker_choose_move(fen: &str, level: usize) -> Vec<u8> {
    encode_move(ai::choose_move(&parse_fen(fen), Difficulty::all()[level])).to_vec()
}

/// Worker side of [`BackgroundWorker::export_gif`].
#[wasm_bindgen]
pub fn worker_encode_gif(fens: &str, moves: &[u8]) -> Result<Vec<u8>, String> {
    let positions: Vec<GameState> = fens.lines().map(parse_fen).collect();
    let moves: Vec<Option<Move>> = moves.chunks(3).map(decode_move).collect();
    replay::encode_gif(&positions, &moves, &GifOptions::default()).map_err(|e| e.to_string())
}
