//! Pen pressure in the browser. eframe turns the page's pointer events into egui pointer events,
//! which carry no pressure, and only touch events bring a force along. A pen in Chromium or Firefox
//! sends pointer events only, so its pressure is read here from `PointerEvent.pressure` and handed
//! to the canvas for the frame about to draw, where a touch force arrives too
//! (`CanvasState::set_pen_pressure`). A stylus that sends both (an Apple Pencil in Safari) is
//! counted once: the canvas takes the touch force of a frame that has one.

/// The pressure (0–1) a pointer event reports, when it is a pen's own: a mouse and a finger report
/// none (a finger's force comes with its touch event), and neither does a pen reporting 0 (in the
/// air) or exactly 0.5, what browsers report for a pressed pen that can't sense pressure.
pub fn pressure(pointer_type: &str, pressure: f32) -> Option<f32> {
    (pointer_type == "pen" && pressure.is_finite() && pressure > 0.0 && pressure != 0.5).then(|| pressure.min(1.0))
}

#[cfg(target_arch = "wasm32")]
pub use web::{install, take};

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::Cell;

    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::closure::Closure;

    thread_local! {
        /// The pressure of the latest pen pointer event since the last frame.
        static LATEST: Cell<Option<f32>> = const { Cell::new(None) };
    }

    /// Listen to the canvas's pen presses and moves, for the life of the page.
    pub fn install(canvas: &web_sys::HtmlCanvasElement) -> Result<(), wasm_bindgen::JsValue> {
        let listener = Closure::<dyn Fn(web_sys::PointerEvent)>::new(move |e: web_sys::PointerEvent| {
            if let Some(p) = super::pressure(&e.pointer_type(), e.pressure()) {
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
