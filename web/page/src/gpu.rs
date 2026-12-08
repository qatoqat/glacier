//! How long the graphics card takes for the game's drawing. A page can't see the card's load, but
//! Chromium's WebGL can time what the page has it do (EXT_disjoint_timer_query_webgl2).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use wasm_bindgen::JsCast;
use web_sys::{HtmlCanvasElement, WebGl2RenderingContext as Gl, WebGlQuery};

const TIME_ELAPSED: u32 = 0x88BF;
const GPU_DISJOINT: u32 = 0x8FBB;
/// Frames being timed at most: a browser that never answers isn't asked forever.
const WAITING: usize = 64;

#[derive(Debug)]
pub struct Timer {
    canvas: HtmlCanvasElement,
    gl: Gl,
    running: RefCell<Option<WebGlQuery>>,
    waiting: RefCell<VecDeque<WebGlQuery>>,
    ms: Cell<f64>,
}

impl Timer {
    /// For the canvas the game is drawn on, if its browser can do it.
    pub fn new(canvas: HtmlCanvasElement) -> Option<Self> {
        let gl: Gl = canvas.get_context("webgl2").ok()??.dyn_into().ok()?;
        gl.get_extension("EXT_disjoint_timer_query_webgl2").ok()??;
        Some(Self { canvas, gl, running: RefCell::default(), waiting: RefCell::default(), ms: Cell::new(0.0) })
    }

    pub fn is_for(&self, canvas: &HtmlCanvasElement) -> bool {
        &self.canvas == canvas
    }

    pub fn start(&self) {
        if self.running.borrow().is_some() || self.waiting.borrow().len() >= WAITING {
            return;
        }
        if let Some(query) = self.gl.create_query() {
            self.gl.begin_query(TIME_ELAPSED, &query);
            self.running.replace(Some(query));
        }
    }

    pub fn stop(&self) {
        if let Some(query) = self.running.take() {
            self.gl.end_query(TIME_ELAPSED);
            self.waiting.borrow_mut().push_back(query);
        }
        let mut waiting = self.waiting.borrow_mut();
        while let Some(query) = waiting.front() {
            if self.gl.get_query_parameter(query, Gl::QUERY_RESULT_AVAILABLE) != true {
                break;
            }
            let disjoint = self.gl.get_parameter(GPU_DISJOINT).is_ok_and(|d| d == true);
            let time = self.gl.get_query_parameter(query, Gl::QUERY_RESULT).as_f64().filter(|_| !disjoint);
            self.ms.set(self.ms.get() + time.unwrap_or(0.0) / 1e6);
            self.gl.delete_query(Some(query));
            waiting.pop_front();
        }
    }

    /// The time measured since the last call.
    pub fn take(&self) -> f64 {
        self.ms.take()
    }
}
