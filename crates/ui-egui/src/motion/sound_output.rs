//! The system's default sound output, through cpal (WASAPI on Windows, Core Audio on macOS). The
//! stream lives on a thread of its own, which keeps it until [`Output`] is dropped: a stream may
//! not move between threads on every system, and the UI only shares the [`Mix`] with it.

use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use super::Mix;

pub const SUPPORTED: bool = true;

/// The open output; dropping it closes the stream.
pub struct Output {
    _stop: mpsc::Sender<()>,
}

impl Output {
    /// Opens the default output and plays `mix` on it, or says why there is none.
    pub fn open(mix: Arc<Mutex<Mix>>) -> Result<Output, String> {
        let (ready_tx, ready_rx) = mpsc::channel();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("figcraft-sound".into())
            .spawn(move || match start(mix) {
                Ok(stream) => {
                    let _ = ready_tx.send(Ok(()));
                    // Held until the sender goes with the `Output`.
                    let _ = stop_rx.recv();
                    drop(stream);
                }
                Err(why) => {
                    let _ = ready_tx.send(Err(why));
                }
            })
            .map_err(|e| e.to_string())?;
        ready_rx.recv().map_err(|e| e.to_string())??;
        Ok(Output { _stop: stop_tx })
    }

    /// An output with no stream behind it, for tests of what the timeline does with one.
    #[cfg(test)]
    pub fn detached() -> Output {
        Output { _stop: mpsc::channel().0 }
    }
}

fn start(mix: Arc<Mutex<Mix>>) -> Result<cpal::Stream, String> {
    let device = cpal::default_host().default_output_device().ok_or("no sound output device")?;
    let config = device.default_output_config().map_err(|e| e.to_string())?;
    let format = config.sample_format();
    let config: cpal::StreamConfig = config.into();
    let stream = match format {
        cpal::SampleFormat::F32 => stream::<f32>(&device, config, mix),
        cpal::SampleFormat::I16 => stream::<i16>(&device, config, mix),
        cpal::SampleFormat::U16 => stream::<u16>(&device, config, mix),
        cpal::SampleFormat::I32 => stream::<i32>(&device, config, mix),
        other => Err(format!("the sound output takes {other} samples")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

fn stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mix: Arc<Mutex<Mix>>,
) -> Result<cpal::Stream, String> {
    let channels = usize::from(config.channels.max(1));
    let rate = config.sample_rate;
    let on_error = mix.clone();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                let mut m = mix.lock().unwrap_or_else(PoisonError::into_inner);
                for frame in data.chunks_mut(channels) {
                    let [l, r] = m.next_frame(rate);
                    for (c, s) in frame.iter_mut().enumerate() {
                        // A one-channel output takes both sides; more take left and right in turn.
                        let v = if channels == 1 {
                            (l + r) / 2.0
                        } else if c % 2 == 0 {
                            l
                        } else {
                            r
                        };
                        *s = T::from_sample(v);
                    }
                }
            },
            move |e: cpal::Error| {
                log::warn!("sound output: {e}");
                // A glitch, a reroute or a refused priority leaves the stream playing; the rest end it.
                if !matches!(e.kind(), cpal::ErrorKind::Xrun | cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::RealtimeDenied) {
                    on_error.lock().unwrap_or_else(PoisonError::into_inner).failed = true;
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}
