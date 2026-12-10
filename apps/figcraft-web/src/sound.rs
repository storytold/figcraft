//! Sound output for the board timer's music in the browser: the loop in a Web Audio buffer played
//! over and over through a volume node.
//!
//! Browsers keep a page's audio suspended until the person interacts with it, and only audio made
//! or resumed while handling that interaction is sure to be let through. The app acts on a click a
//! frame later, outside it, so from the start of the page every click, tap or key (caught before
//! anything else handles it) lets the page's audio through, music or not: Start's own click unlocks
//! the audio its timer then plays on, and a timer someone else started before you touched the page
//! plays from your first click. Only the timer starts loops, so letting the audio through never
//! makes a sound by itself, and music that stopped meanwhile doesn't come back.

use std::cell::RefCell;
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

/// What the log says when the loop can't play, or can't play yet.
const NO_OUTPUT: &str = "no sound output for the timer music";
const HELD: &str = "the browser didn't let the timer music play yet";

type Listener = Closure<dyn FnMut(web_sys::Event)>;

pub struct WebSound {
    /// The page's audio, made at the first interaction (or the first loop, if that comes first).
    ctx: Rc<RefCell<Option<AudioContext>>>,
    playing: Option<(AudioBufferSourceNode, GainNode)>,
    /// The page's interaction listeners, kept for as long as the page.
    _listeners: Vec<Listener>,
}

/// The page's audio context, made now if there is none yet.
fn context(ctx: &RefCell<Option<AudioContext>>) -> Result<AudioContext, JsValue> {
    if let Some(c) = ctx.borrow().as_ref() {
        return Ok(c.clone());
    }
    let c = AudioContext::new()?;
    *ctx.borrow_mut() = Some(c.clone());
    Ok(c)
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
                log::warn!("{HELD}: {e:?}");
            }
        }),
        Err(e) => log::warn!("{HELD}: {e:?}"),
    }
}

impl WebSound {
    /// The page's sound output, listening from now on for the interactions that let its audio
    /// through: in the capture phase, so the canvas's handlers can't keep one from it.
    pub fn new() -> Self {
        let ctx: Rc<RefCell<Option<AudioContext>>> = Rc::default();
        let mut listeners = Vec::new();
        if let Some(window) = web_sys::window() {
            for kind in GESTURES {
                let ctx = ctx.clone();
                let listener: Listener = Closure::new(move |_: web_sys::Event| match context(&ctx) {
                    Ok(c) => resume(&c),
                    Err(e) => log::warn!("{NO_OUTPUT}: {e:?}"),
                });
                match window.add_event_listener_with_callback_and_bool(kind, listener.as_ref().unchecked_ref(), true) {
                    Ok(()) => listeners.push(listener),
                    Err(e) => log::warn!("couldn't listen for {kind} to let the timer music play: {e:?}"),
                }
            }
        }
        Self { ctx, playing: None, _listeners: listeners }
    }

    /// The browser has Web Audio.
    pub fn available(&self) -> bool {
        self.ctx.borrow().is_some()
            || web_sys::window().is_some_and(|w| js_sys::Reflect::has(&w, &JsValue::from_str("AudioContext")).unwrap_or(false))
    }

    pub fn play(&mut self, pcm: &[f32], rate: u32, volume: f32) -> bool {
        self.stop();
        match self.start(pcm, rate, volume) {
            Ok(playing) => {
                self.playing = Some(playing);
                true
            }
            Err(e) => {
                log::warn!("{NO_OUTPUT}: {e:?}");
                false
            }
        }
    }

    fn start(&mut self, pcm: &[f32], rate: u32, volume: f32) -> Result<(AudioBufferSourceNode, GainNode), JsValue> {
        let ctx = context(&self.ctx)?;
        // Already let through by an earlier interaction, as a rule; where the browser still holds
        // it, the next interaction lets it through ([`Self::new`]) and the loop plays from then.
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
        let Some((source, gain)) = self.playing.take() else { return };
        let node: &AudioScheduledSourceNode = &source;
        let ctx = self.ctx.borrow();
        if let Some(ctx) = ctx.as_ref().filter(|c| c.state() == AudioContextState::Running) {
            // Heard now: faded out, then stopped a moment later.
            let at = ctx.current_time();
            let _ = gain.gain().set_target_at_time(0.0, at, RAMP);
            if node.stop_with_when(at + RAMP * 8.0).is_err() {
                let _ = node.stop();
            }
        } else {
            // Still held by the browser: its clock stands still, so a fade would only play out
            // once the next interaction lets the audio through. Gone at once instead.
            gain.gain().set_value(0.0);
            let _ = node.stop();
            let _ = source.disconnect();
            let _ = gain.disconnect();
        }
    }
}
