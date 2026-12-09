//! Sound output for the board timer's music in the browser: the loop in a Web Audio buffer played
//! over and over through a volume node. The page's audio starts once the person has clicked or
//! typed on it (browsers hold sound until then); before that the loop waits silently.

use wasm_bindgen::JsValue;
use web_sys::{AudioBufferSourceNode, AudioContext, AudioScheduledSourceNode, GainNode};

/// How quickly the volume moves to a new setting (seconds to about two thirds of the way), so a
/// start, stop or change never clicks.
const RAMP: f64 = 0.01;

#[derive(Default)]
pub struct WebSound {
    ctx: Option<AudioContext>,
    playing: Option<(AudioBufferSourceNode, GainNode)>,
}

impl WebSound {
    /// The browser has Web Audio.
    pub fn available(&self) -> bool {
        self.ctx.is_some() || web_sys::window().is_some_and(|w| js_sys::Reflect::has(&w, &JsValue::from_str("AudioContext")).unwrap_or(false))
    }

    pub fn play(&mut self, pcm: &[f32], rate: u32, volume: f32) -> bool {
        self.stop();
        match self.start(pcm, rate, volume) {
            Ok(playing) => {
                self.playing = Some(playing);
                true
            }
            Err(e) => {
                log::warn!("no sound output for the timer music: {e:?}");
                false
            }
        }
    }

    fn start(&mut self, pcm: &[f32], rate: u32, volume: f32) -> Result<(AudioBufferSourceNode, GainNode), JsValue> {
        let ctx = match &self.ctx {
            Some(ctx) => ctx.clone(),
            None => {
                let ctx = AudioContext::new()?;
                self.ctx = Some(ctx.clone());
                ctx
            }
        };
        // Held until the page has had a click or a key: it starts then by itself.
        let _ = ctx.resume();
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
        if let (Some(ctx), Some((_, gain))) = (&self.ctx, &self.playing) {
            let _ = gain.gain().set_target_at_time(volume.clamp(0.0, 1.0), ctx.current_time(), RAMP);
        }
    }

    pub fn stop(&mut self) {
        let Some((source, gain)) = self.playing.take() else { return };
        // Faded out, then stopped a moment later.
        let at = self.ctx.as_ref().map_or(0.0, AudioContext::current_time);
        let _ = gain.gain().set_target_at_time(0.0, at, RAMP);
        let node: &AudioScheduledSourceNode = &source;
        if node.stop_with_when(at + RAMP * 8.0).is_err() {
            let _ = node.stop();
        }
    }
}
