//! Sound output for the board timer's music: one loop played over and over on the default output.
//! Windows (WASAPI) and macOS (Core Audio) through cpal; Linux and the BSDs through the sound
//! server's own protocol (PulseAudio, or PipeWire's PulseAudio service), spoken in pure Rust, so
//! the build needs no system audio library. Without an output the loop just doesn't play.

use std::sync::{Arc, Mutex, PoisonError};

/// How fast the volume moves to a new setting: the whole way in about 20 ms, so starting, a
/// volume change and the loop's own start never click.
const RAMP_SECS: f32 = 0.02;

/// What the log says when the loop can't play.
const NO_OUTPUT: &str = "no sound output for the timer music";

/// The loop as the output reads it: where it is, and the volume.
pub struct LoopSource {
    pcm: Arc<[f32]>,
    /// Loop samples per output sample (the loop's rate over the output's).
    step: f64,
    pos: f64,
    /// The volume asked for, and the one heard now (moving to it).
    volume: f32,
    gain: f32,
    /// The most the gain moves per output sample.
    ramp: f32,
}

impl LoopSource {
    pub fn new(pcm: Arc<[f32]>, rate: u32, out_rate: u32, volume: f32) -> Self {
        let out_rate = out_rate.max(1);
        Self {
            pcm,
            step: f64::from(rate.max(1)) / f64::from(out_rate),
            pos: 0.0,
            volume: volume.clamp(0.0, 1.0),
            gain: 0.0,
            ramp: 1.0 / (RAMP_SECS * out_rate as f32).max(1.0),
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 0.0 };
    }

    /// The next `out.len() / channels` frames, the same sample in every channel; past the loop's
    /// end it goes on from its start. Between loop samples it reads the straight line between them.
    pub fn fill(&mut self, out: &mut [f32], channels: usize) {
        let len = self.pcm.len();
        if len == 0 {
            out.fill(0.0);
            return;
        }
        for frame in out.chunks_mut(channels.max(1)) {
            let i = self.pos as usize % len;
            let f = (self.pos - self.pos.floor()) as f32;
            let a = self.pcm[i];
            let b = self.pcm[(i + 1) % len];
            self.gain += (self.volume - self.gain).clamp(-self.ramp, self.ramp);
            let s = (a + (b - a) * f) * self.gain;
            frame.fill(s);
            self.pos += self.step;
            if self.pos >= len as f64 {
                self.pos -= len as f64;
            }
        }
    }
}

type Shared = Arc<Mutex<LoopSource>>;

/// Fill `out` from the shared loop; silence while the app holds it (a volume change), never
/// waiting on the app from the output's thread.
fn fill_shared(shared: &Shared, out: &mut [f32], channels: usize) {
    match shared.try_lock() {
        Ok(mut src) => src.fill(out, channels),
        Err(_) => out.fill(0.0),
    }
}

/// The desktop's sound output: the loop playing, if any.
#[derive(Default)]
pub struct Sound {
    playing: Option<(Shared, Output)>,
}

impl Sound {
    /// Play `pcm` (`rate` samples a second) over and over at `volume`, in place of what plays.
    pub fn play(&mut self, pcm: Arc<[f32]>, rate: u32, volume: f32) -> bool {
        self.stop();
        match Output::open(pcm, rate, volume) {
            Ok(playing) => {
                self.playing = Some(playing);
                true
            }
            Err(e) => {
                log::warn!("{NO_OUTPUT}: {e}");
                false
            }
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        if let Some((shared, _)) = &self.playing {
            shared.lock().unwrap_or_else(PoisonError::into_inner).set_volume(volume);
        }
    }

    pub fn stop(&mut self) {
        // Dropping the output closes it.
        self.playing = None;
    }
}

#[cfg(any(windows, target_os = "macos"))]
use cpal_output::Output;
#[cfg(all(unix, not(target_os = "macos")))]
use pulse_output::Output;

#[cfg(any(windows, target_os = "macos"))]
mod cpal_output {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};

    use super::{Arc, LoopSource, Mutex, Shared, fill_shared};

    /// The open stream; dropping it stops the sound.
    pub struct Output {
        _stream: cpal::Stream,
    }

    impl Output {
        pub fn open(pcm: Arc<[f32]>, rate: u32, volume: f32) -> Result<(Shared, Output), String> {
            let device = cpal::default_host().default_output_device().ok_or("no output device")?;
            let supported = device.default_output_config().map_err(|e| e.to_string())?;
            let format = supported.sample_format();
            let config: StreamConfig = supported.into();
            let shared = Arc::new(Mutex::new(LoopSource::new(pcm, rate, config.sample_rate, volume)));
            let stream = match format {
                SampleFormat::F32 => build::<f32>(&device, config, shared.clone()),
                SampleFormat::I16 => build::<i16>(&device, config, shared.clone()),
                SampleFormat::I32 => build::<i32>(&device, config, shared.clone()),
                SampleFormat::U16 => build::<u16>(&device, config, shared.clone()),
                SampleFormat::F64 => build::<f64>(&device, config, shared.clone()),
                other => Err(format!("unsupported sample format {other}")),
            }?;
            stream.play().map_err(|e| e.to_string())?;
            Ok((shared, Output { _stream: stream }))
        }
    }

    fn build<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: StreamConfig, shared: Shared) -> Result<cpal::Stream, String> {
        let channels = usize::from(config.channels);
        let mut scratch: Vec<f32> = Vec::new();
        device
            .build_output_stream(
                config,
                move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                    scratch.resize(out.len(), 0.0);
                    fill_shared(&shared, &mut scratch, channels);
                    for (o, s) in out.iter_mut().zip(&scratch) {
                        *o = T::from_sample(*s);
                    }
                },
                |e| log::warn!("timer music output: {e}"),
                None,
            )
            .map_err(|e| e.to_string())
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod pulse_output {
    use std::sync::mpsc;

    use pulseaudio::{AsPlaybackSource, Client, protocol};

    use super::{Arc, LoopSource, Mutex, NO_OUTPUT, Shared, fill_shared};

    /// The loop's own rate: the server converts it to the output's.
    const OUT_RATE: u32 = 48_000;

    /// The thread that holds the stream; dropping this tells it to close the stream and end.
    pub struct Output {
        _stop: mpsc::Sender<()>,
    }

    impl Output {
        pub fn open(pcm: Arc<[f32]>, rate: u32, volume: f32) -> Result<(Shared, Output), String> {
            if pulseaudio::socket_path_from_env().is_none() {
                return Err("no sound server".into());
            }
            let shared = Arc::new(Mutex::new(LoopSource::new(pcm, rate, OUT_RATE, volume)));
            let (stop, stopped) = mpsc::channel::<()>();
            let source = shared.clone();
            // Connecting waits on the server: not on the window's thread.
            std::thread::Builder::new()
                .name("timer-music".into())
                .spawn(move || {
                    if let Err(e) = run(source, stopped) {
                        log::warn!("{NO_OUTPUT}: {e}");
                    }
                })
                .map_err(|e| e.to_string())?;
            Ok((shared, Output { _stop: stop }))
        }
    }

    fn run(shared: Shared, stopped: mpsc::Receiver<()>) -> Result<(), String> {
        let client = Client::from_env(c"FigCraft").map_err(|e| e.to_string())?;
        let params = protocol::PlaybackStreamParams {
            sample_spec: protocol::SampleSpec { format: protocol::SampleFormat::Float32Le, channels: 1, sample_rate: OUT_RATE },
            channel_map: protocol::ChannelMap::mono(),
            cvolume: Some(protocol::ChannelVolume::norm(1)),
            sink_name: Some(protocol::DEFAULT_SINK.to_owned()),
            ..Default::default()
        };
        let mut samples: Vec<f32> = Vec::new();
        let callback = move |buf: &mut [u8]| {
            let n = buf.len() / 4;
            samples.resize(n, 0.0);
            fill_shared(&shared, &mut samples, 1);
            for (chunk, s) in buf.chunks_exact_mut(4).zip(&samples) {
                chunk.copy_from_slice(&s.to_le_bytes());
            }
            n * 4
        };
        let stream = pollster::block_on(client.create_playback_stream(params, callback.as_playback_source())).map_err(|e| e.to_string())?;
        // Until the app stops it (or is gone).
        let _ = stopped.recv();
        pollster::block_on(stream.delete()).map_err(|e| e.to_string())
    }
}
