//! Sound output for the board timer's music: one loop played over and over on the default output.
//! Windows (WASAPI) and macOS (Core Audio) through cpal; Linux and the BSDs through the sound
//! server's own protocol (PulseAudio, or PipeWire's PulseAudio service), spoken in pure Rust, so
//! the build needs no system audio library. Without an output the loop just doesn't play, and an
//! output that fails once the loop started (or while it was still opening) says so through
//! [`Sound::failed`].

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// How fast the volume moves to a new setting: the whole way in about 20 ms, so starting, a
/// volume change and the loop's own start never click.
const RAMP_SECS: f32 = 0.02;

/// What the log says when the loop can't play.
const NO_OUTPUT: &str = "no sound output for the timer music";

/// Asks the app to look again (an output failed on another thread).
pub type Wake = Arc<dyn Fn() + Send + Sync>;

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
    /// The app stopped the loop: nothing more is heard, whatever the output still asks for.
    silenced: bool,
    /// The output failed: the loop isn't heard.
    failed: bool,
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
            silenced: false,
            failed: false,
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 0.0 };
    }

    /// From now on only silence, for an output that is still closing (or still opening).
    pub fn silence(&mut self) {
        self.silenced = true;
    }

    /// The output failed, so the loop isn't heard.
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// The next `out.len() / channels` frames, the same sample in every channel; past the loop's
    /// end it goes on from its start. Between loop samples it reads the straight line between them.
    pub fn fill(&mut self, out: &mut [f32], channels: usize) {
        let len = self.pcm.len();
        if len == 0 || self.silenced {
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

pub type Shared = Arc<Mutex<LoopSource>>;

fn lock(shared: &Shared) -> MutexGuard<'_, LoopSource> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Fill `out` from the shared loop; silence while the app holds it (a volume change), never
/// waiting on the app from the output's thread.
fn fill_shared(shared: &Shared, out: &mut [f32], channels: usize) {
    match shared.try_lock() {
        Ok(mut src) => src.fill(out, channels),
        Err(_) => out.fill(0.0),
    }
}

/// The output failed after the app was told the loop plays: the loop says so, and the app is
/// asked to look.
fn report_failure(shared: &Shared, wake: &Wake, e: &str) {
    log::warn!("{NO_OUTPUT}: {e}");
    lock(shared).failed = true;
    wake();
}

/// The desktop's sound output: the loop playing, if any.
#[derive(Default)]
pub struct Sound {
    playing: Option<(Shared, output::Output)>,
}

impl Sound {
    /// Play `pcm` (`rate` samples a second) over and over at `volume`, in place of what plays.
    /// False when there is no output at all; an output that fails later says so through
    /// [`Self::failed`], after `wake`.
    pub fn play(&mut self, pcm: Arc<[f32]>, rate: u32, volume: f32, wake: Wake) -> bool {
        self.stop();
        match output::open(pcm, rate, volume, wake) {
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
            lock(shared).set_volume(volume);
        }
    }

    /// The loop playing isn't heard after all: its output failed.
    pub fn failed(&self) -> bool {
        self.playing.as_ref().is_some_and(|(shared, _)| lock(shared).failed())
    }

    pub fn stop(&mut self) {
        // Silent at once, even where the output takes a moment to close; dropping it closes it.
        if let Some((shared, _)) = self.playing.take() {
            lock(&shared).silence();
        }
    }
}

/// An output that opens on a thread of its own, the sound server taking its time to answer:
/// what stays with the app. Dropping it stops the sound.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
pub struct Background {
    _stop: std::sync::mpsc::Sender<()>,
}

/// Open an output on its own thread: `connect` reaches the sound server, `start` plays the loop
/// through it, and `close` ends it once the app stops the loop. A stop while it is still
/// connecting means it never starts; a failure on the way, unless the app already stopped the
/// loop, is kept in the loop and `wake` asks the app to look.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
pub fn in_background<C, H>(
    shared: Shared,
    wake: Wake,
    connect: impl FnOnce() -> Result<C, String> + Send + 'static,
    start: impl FnOnce(C, Shared) -> Result<H, String> + Send + 'static,
    close: impl FnOnce(H) -> Result<(), String> + Send + 'static,
) -> Result<Background, String> {
    use std::sync::mpsc;
    let (stop, stopped) = mpsc::channel::<()>();
    // The app only ever drops its end.
    let gone = move |stopped: &mpsc::Receiver<()>| !matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Empty));
    std::thread::Builder::new()
        .name("timer-music".into())
        .spawn(move || {
            let run = || {
                let link = connect()?;
                if gone(&stopped) {
                    return Ok(());
                }
                let playing = start(link, shared.clone())?;
                let _ = stopped.recv();
                close(playing)
            };
            if let Err(e) = run()
                && !gone(&stopped)
            {
                report_failure(&shared, &wake, &e);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Background { _stop: stop })
}

#[cfg(any(windows, target_os = "macos"))]
mod output {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};

    use super::{Arc, LoopSource, Mutex, Shared, Wake, fill_shared, report_failure};

    /// The open stream; dropping it stops the sound.
    pub struct Output {
        _stream: cpal::Stream,
    }

    pub fn open(pcm: Arc<[f32]>, rate: u32, volume: f32, wake: Wake) -> Result<(Shared, Output), String> {
        let device = cpal::default_host().default_output_device().ok_or("no output device")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let shared = Arc::new(Mutex::new(LoopSource::new(pcm, rate, config.sample_rate, volume)));
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, config, &shared, wake),
            SampleFormat::I16 => build::<i16>(&device, config, &shared, wake),
            SampleFormat::I32 => build::<i32>(&device, config, &shared, wake),
            SampleFormat::U16 => build::<u16>(&device, config, &shared, wake),
            SampleFormat::F64 => build::<f64>(&device, config, &shared, wake),
            other => Err(format!("unsupported sample format {other}")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        Ok((shared, Output { _stream: stream }))
    }

    fn build<T: SizedSample + FromSample<f32>>(
        device: &cpal::Device,
        config: StreamConfig,
        shared: &Shared,
        wake: Wake,
    ) -> Result<cpal::Stream, String> {
        let channels = usize::from(config.channels);
        let mut scratch: Vec<f32> = Vec::new();
        let source = shared.clone();
        let failing = shared.clone();
        device
            .build_output_stream(
                config,
                move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                    scratch.resize(out.len(), 0.0);
                    fill_shared(&source, &mut scratch, channels);
                    for (o, s) in out.iter_mut().zip(&scratch) {
                        *o = T::from_sample(*s);
                    }
                },
                move |e| report_failure(&failing, &wake, &e.to_string()),
                None,
            )
            .map_err(|e| e.to_string())
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod output {
    use pulseaudio::{AsPlaybackSource, Client, protocol};

    use super::{Arc, LoopSource, Mutex, Shared, Wake, fill_shared, in_background};

    pub use super::Background as Output;

    /// The loop's own rate: the server converts it to the output's.
    const OUT_RATE: u32 = 48_000;

    /// Connecting waits on the server: not on the window's thread.
    pub fn open(pcm: Arc<[f32]>, rate: u32, volume: f32, wake: Wake) -> Result<(Shared, Output), String> {
        if pulseaudio::socket_path_from_env().is_none() {
            return Err("no sound server".into());
        }
        let shared = Arc::new(Mutex::new(LoopSource::new(pcm, rate, OUT_RATE, volume)));
        let output = in_background(
            shared.clone(),
            wake,
            || Client::from_env(c"FigCraft").map_err(|e| e.to_string()),
            start,
            |(_client, stream)| pollster::block_on(stream.delete()).map_err(|e| e.to_string()),
        )?;
        Ok((shared, output))
    }

    /// The loop playing through `client`, which is kept as long as the stream.
    fn start(client: Client, shared: Shared) -> Result<(Client, pulseaudio::PlaybackStream), String> {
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
        Ok((client, stream))
    }
}
