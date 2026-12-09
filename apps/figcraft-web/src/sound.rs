//! Sound output for the board timer's music in the browser: the loop in a Web Audio buffer played
//! over and over through a volume node.
//!
//! Browsers keep a page's audio suspended until the person interacts with it, and only a resume
//! asked for while handling that interaction is sure to be let through. So a click, tap or key on
//! the page (caught before anything else handles it) resumes the audio whenever music is waiting to
//! be heard: a timer someone else started before you touched the page plays from your first click.
//! Music that stopped meanwhile (the timer paused or stopped, or you muted it) is not waiting, so
//! nothing starts.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use web_sys::{AudioBufferSourceNode, AudioContext, AudioContextState, AudioScheduledSourceNode, GainNode};

/// How quickly the volume moves to a new setting (seconds to about two thirds of the way), so a
/// start, stop or change never clicks.
const RAMP: f64 = 0.01;

/// The interactions browsers accept as the person's go-ahead for sound.
const GESTURES: [&str; 4] = ["pointerdown", "pointerup", "touchend", "keydown"];

type Listener = Closure<dyn FnMut(web_sys::Event)>;

#[derive(Default)]
pub struct WebSound {
    ctx: Rc<RefCell<Option<AudioContext>>>,
    playing: Option<(AudioBufferSourceNode, GainNode)>,
    /// A loop plays (or waits for the page's audio to be let through).
    wanted: Rc<Cell<bool>>,
    /// The page's interaction listeners, once installed (kept for as long as the page).
    listeners: Vec<Listener>,
}

/// Ask the browser to let `ctx` play, and say so in the log when it refuses (the next interaction
/// asks again).
fn resume(ctx: &AudioContext) {
    if ctx.state() == AudioContextState::Running {
        return;
    }
    match ctx.resume() {
        Ok(promise) => wasm_bindgen_futures::spawn_local(async move {
            if let Err(e) = wasm_bindgen_futures::JsFuture::from(promise).await {
                log::warn!("the browser didn't let the timer music play yet: {e:?}");
            }
        }),
        Err(e) => log::warn!("the browser didn't let the timer music play yet: {e:?}"),
    }
}

impl WebSound {
    /// The browser has Web Audio.
    pub fn available(&self) -> bool {
        self.ctx.borrow().is_some()
            || web_sys::window().is_some_and(|w| js_sys::Reflect::has(&w, &JsValue::from_str("AudioContext")).unwrap_or(false))
    }

    /// Resume the audio from the page's own interactions while music waits for it. Installed once,
    /// in the capture phase, so the canvas's handlers can't keep the interaction from it.
    fn listen(&mut self) {
        if !self.listeners.is_empty() {
            return;
        }
        let Some(window) = web_sys::window() else { return };
        for kind in GESTURES {
            let (ctx, wanted) = (self.ctx.clone(), self.wanted.clone());
            let listener: Listener = Closure::new(move |_: web_sys::Event| {
                if wanted.get()
                    && let Some(ctx) = ctx.borrow().as_ref()
                {
                    resume(ctx);
                }
            });
            match window.add_event_listener_with_callback_and_bool(kind, listener.as_ref().unchecked_ref(), true) {
                Ok(()) => self.listeners.push(listener),
                Err(e) => log::warn!("couldn't listen for {kind} to let the timer music play: {e:?}"),
            }
        }
    }

    pub fn play(&mut self, pcm: &[f32], rate: u32, volume: f32) -> bool {
        self.stop();
        match self.start(pcm, rate, volume) {
            Ok(playing) => {
                self.playing = Some(playing);
                self.wanted.set(true);
                self.listen();
                true
            }
            Err(e) => {
                log::warn!("no sound output for the timer music: {e:?}");
                false
            }
        }
    }

    fn start(&mut self, pcm: &[f32], rate: u32, volume: f32) -> Result<(AudioBufferSourceNode, GainNode), JsValue> {
        let existing = self.ctx.borrow().clone();
        let ctx = match existing {
            Some(ctx) => ctx,
            None => {
                let ctx = AudioContext::new()?;
                *self.ctx.borrow_mut() = Some(ctx.clone());
                ctx
            }
        };
        // Let through at once when this comes from your own click (Start); otherwise from your next
        // interaction with the page ([`Self::listen`]).
        resume(&ctx);
        let len = u32::try_from(pcm.len()).map_err(|_| JsValue::from_str("loop too long"))?;
        let buffer = ctx.create_buffer(1, len.max(1), rate as f32)?;
        buffer.copy_to_channel(pcm, 0)?;
        let source = ctx.create_buffer_source()?;
        source.set_buffer(Some(&buffer));
        source.set_loop(true);
        let gain = ctx.create_gain()?;
        gain.gain().set_value(0.0);
        gain.gain().set_target_at_time(volume.clamp(0.0, 1.0), ctx.current_time(), RAMP)?;
        source.connect_with_audio_node(&gain)?;
        gain.connect_with_audio_node(&ctx.destination())?;
        source.start()?;
        Ok((source, gain))
    }

    pub fn set_volume(&mut self, volume: f32) {
        if let (Some(ctx), Some((_, gain))) = (self.ctx.borrow().as_ref(), &self.playing) {
            let _ = gain.gain().set_target_at_time(volume.clamp(0.0, 1.0), ctx.current_time(), RAMP);
        }
    }

    pub fn stop(&mut self) {
        // Nothing waits to be heard: a later interaction doesn't start anything.
        self.wanted.set(false);
        let Some((source, gain)) = self.playing.take() else { return };
        // Faded out, then stopped a moment later.
        let at = self.ctx.borrow().as_ref().map_or(0.0, AudioContext::current_time);
        let _ = gain.gain().set_target_at_time(0.0, at, RAMP);
        let node: &AudioScheduledSourceNode = &source;
        if node.stop_with_when(at + RAMP * 8.0).is_err() {
            let _ = node.stop();
        }
    }
}
