//! Pen pressure in the browser. eframe turns the page's pointer events into egui pointer events,
//! which carry no pressure, and only touch events bring a force along. A pen in Chromium or Firefox
//! sends pointer events only, so its pressure is read here from `PointerEvent.pressure` and handed
//! to the canvas for the frame about to draw, where a touch force arrives too
//! (`CanvasState::set_pen_pressure`). A stylus that sends both (an Apple Pencil in Safari) is
//! counted once: the canvas takes the touch force of a frame that has one.

/// The pressure of a pen's press, read from its pointer events one at a time. A pen that can't
/// sense pressure reports a constant 0.5 while pressed, so 0.5 counts only once the press has
/// reported something else: a pressure-sensitive pen passing through 0.5 keeps that value.
#[derive(Debug, Default)]
pub struct PenPressure {
    /// The press under way has reported a pressure other than 0.5.
    sensitive: bool,
}

impl PenPressure {
    /// The pressure (0–1) of a pointer event (`down` for a press), when it is a pen's own: a mouse
    /// and a finger report none (a finger's force comes with its touch event), and neither does a
    /// pen in the air (0), nor one reporting only 0.5 since its press began.
    pub fn event(&mut self, pointer_type: &str, down: bool, pressure: f32) -> Option<f32> {
        if pointer_type != "pen" {
            self.sensitive = false;
            return None;
        }
        if down {
            self.sensitive = false;
        }
        if !pressure.is_finite() || pressure <= 0.0 {
            return None;
        }
        if pressure != 0.5 {
            self.sensitive = true;
        }
        self.sensitive.then(|| pressure.min(1.0))
    }
}

#[cfg(target_arch = "wasm32")]
pub use web::{install, take};

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::{Cell, RefCell};

    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::closure::Closure;

    thread_local! {
        /// The pressure of the latest pen pointer event since the last frame.
        static LATEST: Cell<Option<f32>> = const { Cell::new(None) };
        /// The press the pointer events belong to.
        static PRESS: RefCell<super::PenPressure> = RefCell::default();
    }

    /// Listen to the canvas's pointer presses and moves, for the life of the page.
    pub fn install(canvas: &web_sys::HtmlCanvasElement) -> Result<(), wasm_bindgen::JsValue> {
        let listener = Closure::<dyn Fn(web_sys::PointerEvent)>::new(move |e: web_sys::PointerEvent| {
            let down = e.type_() == "pointerdown";
            if let Some(p) = PRESS.with_borrow_mut(|press| press.event(&e.pointer_type(), down, e.pressure())) {
                LATEST.set(Some(p));
            }
        });
        canvas.add_event_listener_with_callback("pointerdown", listener.as_ref().unchecked_ref())?;
        canvas.add_event_listener_with_callback("pointermove", listener.as_ref().unchecked_ref())?;
        listener.forget();
        Ok(())
    }

    /// The pen pressure for the frame about to draw: the latest since the last frame, if any.
    pub fn take() -> Option<f32> {
        LATEST.take()
    }
}
