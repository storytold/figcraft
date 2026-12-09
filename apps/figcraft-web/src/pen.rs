//! Pen pressure in the browser. eframe turns the page's pointer events into egui pointer events,
//! which carry no pressure, and only touch events bring a force along. A pen in Chromium or Firefox
//! sends pointer events only, so its pressure is read here from `PointerEvent.pressure` and handed
//! to the canvas for the frame about to draw, where a touch force arrives too
//! (`CanvasState::set_pen_pressure`). A stylus that sends both (an Apple Pencil in Safari) is
//! counted once: the canvas takes the touch force of a frame that has one.

/// Where a pointer event stands in its press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// `pointerdown`: a press begins.
    Down,
    /// `pointermove`.
    Move,
    /// `pointerup` or `pointercancel`: the press is over.
    End,
}

/// The pressure of a pen's press, read from its pointer events one at a time, and what is waiting
/// for the next frame. A pen that can't sense pressure reports a constant 0.5 while pressed, so 0.5
/// counts only once the press has reported something else: a pressure-sensitive pen passing
/// through 0.5 keeps that value, and one that has shown its pressure tapers down to 0 while still
/// pressed. A press of any pointer, and any other pointer's event, drop what is waiting, so a mouse
/// press never draws with a pen's pressure; the end of the pen's own press keeps it for the frame
/// that ends the stroke.
#[derive(Debug, Default)]
pub struct PenPressure {
    /// The press under way has reported a pressure other than 0.5.
    sensitive: bool,
    /// The latest pen pressure since the last frame.
    pending: Option<f32>,
}

impl PenPressure {
    /// Read a pointer event: the pressure (0–1) it reports when it is a pen's own, which then waits
    /// for the next frame. A mouse and a finger report none (a finger's force comes with its touch
    /// event), and neither does a pen in the air (0 outside a press), nor one reporting only 0.5 or
    /// 0 since its press began.
    pub fn event(&mut self, pointer_type: &str, phase: Phase, pressure: f32) -> Option<f32> {
        if pointer_type != "pen" || phase == Phase::Down {
            self.sensitive = false;
            self.pending = None;
        }
        if phase == Phase::End {
            // The release's frame still takes the last pressure of the press.
            self.sensitive = false;
            return None;
        }
        if pointer_type != "pen" || !pressure.is_finite() || pressure < 0.0 {
            return None;
        }
        if pressure > 0.0 && pressure != 0.5 {
            self.sensitive = true;
        }
        let p = self.sensitive.then(|| pressure.min(1.0));
        if p.is_some() {
            self.pending = p;
        }
        p
    }

    /// The pen pressure for the frame about to draw: the latest since the last frame, if any.
    pub fn take(&mut self) -> Option<f32> {
        self.pending.take()
    }
}

#[cfg(target_arch = "wasm32")]
pub use web::{install, take};

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::RefCell;

    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::closure::Closure;

    use super::Phase;

    thread_local! {
        /// The press the pointer events belong to, and the pressure waiting for the next frame.
        static PRESS: RefCell<super::PenPressure> = RefCell::default();
    }

    /// Listen to the canvas's pointer presses, moves and releases, for the life of the page.
    pub fn install(canvas: &web_sys::HtmlCanvasElement) -> Result<(), wasm_bindgen::JsValue> {
        let listener = Closure::<dyn Fn(web_sys::PointerEvent)>::new(move |e: web_sys::PointerEvent| {
            let phase = match e.type_().as_str() {
                "pointerdown" => Phase::Down,
                "pointermove" => Phase::Move,
                _ => Phase::End,
            };
            PRESS.with_borrow_mut(|press| press.event(&e.pointer_type(), phase, e.pressure()));
        });
        for kind in ["pointerdown", "pointermove", "pointerup", "pointercancel"] {
            canvas.add_event_listener_with_callback(kind, listener.as_ref().unchecked_ref())?;
        }
        listener.forget();
        Ok(())
    }

    /// The pen pressure for the frame about to draw: the latest since the last frame, if any.
    pub fn take() -> Option<f32> {
        PRESS.with_borrow_mut(super::PenPressure::take)
    }
}
