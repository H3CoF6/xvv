//! Microphone capture for the talk channel.
//!
//! The camera only accepts 8 kHz mono ADPCM, so the capture side has to cope
//! with whatever rate and channel count the OS gives us. cpal reports the
//! negotiated configuration; we mix to mono and resample to
//! [`talk_svc::TALK_SAMPLE_RATE`] before handing samples to the session.
//!
//! Capture runs on its own thread with a blocking cpal stream, and the cpal
//! callback does the minimum possible work: convert, resample, push into a
//! channel that the Tauri command drains. The callback must never block or
//! allocate heavily, or the audio driver starts dropping buffers.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::error::XvvError;
use crate::net::talk_svc::TALK_SAMPLE_RATE;

/// A running microphone capture.
pub struct MicCapture {
    /// Samples arrive here already mono and at [`TALK_SAMPLE_RATE`].
    pub rx: Receiver<Vec<i16>>,
    running: Arc<AtomicBool>,
    /// Held so the stream stays alive; dropping it stops capture.
    _stream: cpal::Stream,
}

impl MicCapture {
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// Tell the capture callback to stop pushing samples.
    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

/// Convert one interleaved cpal buffer to mono 8 kHz PCM.
fn to_mono_resampled(samples: &[f32], channels: usize, from_rate: u32, out: &mut Vec<i16>) {
    if channels == 0 {
        return;
    }
    // Mix down to mono first.
    let mono: Vec<f32> = samples
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect();
    if mono.is_empty() {
        return;
    }
    // Linear interpolation is plenty: the source is speech bandwidth already
    // narrow enough that the camera's ADPCM is the dominant loss.
    let ratio = f64::from(from_rate) / f64::from(TALK_SAMPLE_RATE);
    if (ratio - 1.0).abs() < f64::EPSILON {
        out.extend(mono.iter().map(|&s| (s.clamp(-1.0, 1.0) * 32767.0) as i16));
        return;
    }
    let out_len = (mono.len() as f64 / ratio).floor() as usize;
    for i in 0..out_len {
        let src = i as f64 * ratio;
        let idx = src.floor() as usize;
        let frac = (src - idx as f64) as f32;
        let a = mono[idx.min(mono.len() - 1)];
        let b = mono[(idx + 1).min(mono.len() - 1)];
        let value = a + (b - a) * frac;
        out.push((value.clamp(-1.0, 1.0) * 32767.0) as i16);
    }
}

/// Start capturing from the default input device.
pub fn start() -> Result<MicCapture, XvvError> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or_else(|| XvvError::Config("no microphone found".into()))?;

    // Prefer a 16 kHz stereo config when the device offers one: it is the
    // closest common rate to 8 kHz and keeps the resampler cheap, but any
    // config works because we convert afterwards.
    let supported = device
        .supported_input_configs()
        .map_err(|e| XvvError::Config(format!("cannot query microphone formats: {e}")))?
        .collect::<Vec<_>>();
    if supported.is_empty() {
        return Err(XvvError::Config("microphone has no input formats".into()));
    }
    let config = supported
        .iter()
        .find(|c| c.sample_format() == cpal::SampleFormat::F32)
        .copied()
        .unwrap_or(supported[0])
        .with_max_sample_rate();

    let sample_rate = config.sample_rate();
    let channels = config.channels() as usize;
    let stream_config: cpal::StreamConfig = config.config();

    let (tx, rx): (Sender<Vec<i16>>, Receiver<Vec<i16>>) = std::sync::mpsc::channel();
    let running = Arc::new(AtomicBool::new(true));
    let out_rate = Arc::new(AtomicU32::new(sample_rate));

    // Guard against a callback outliving the capture if the stream is dropped
    // mid-buffer.
    let cb_running = Arc::clone(&running);
    let cb_rate = Arc::clone(&out_rate);
    let err_running = Arc::clone(&running);

    let sample_format = config.sample_format();
    let mut mono_buf: Vec<i16> = Vec::with_capacity(4096);

    let err_fn = move |err| {
        eprintln!("microphone stream error: {err}");
        err_running.store(false, Ordering::Relaxed);
    };

    let stream = match sample_format {
        cpal::SampleFormat::F32 => {
            let mut scratch = Vec::with_capacity(4096);
            device.build_input_stream(
                stream_config,
                move |data: &[f32], _| {
                    if !cb_running.load(Ordering::Relaxed) {
                        return;
                    }
                    scratch.clear();
                    mono_buf.clear();
                    to_mono_resampled(data, channels, cb_rate.load(Ordering::Relaxed), &mut scratch);
                    std::mem::swap(&mut mono_buf, &mut scratch);
                    if !mono_buf.is_empty() {
                        // A disconnected receiver just means talk stopped.
                        let _ = tx.send(mono_buf.clone());
                    }
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            device.build_input_stream(
                stream_config,
                move |data: &[i16], _| {
                    if !cb_running.load(Ordering::Relaxed) {
                        return;
                    }
                    // Widen to f32 so the shared resampler can be reused.
                    let widened: Vec<f32> =
                        data.iter().map(|&s| f32::from(s) / 32768.0).collect();
                    let mut converted = Vec::with_capacity(4096);
                    to_mono_resampled(
                        &widened,
                        channels,
                        cb_rate.load(Ordering::Relaxed),
                        &mut converted,
                    );
                    if !converted.is_empty() {
                        let _ = tx.send(converted);
                    }
                },
                err_fn,
                None,
            )
        }
        other => {
            return Err(XvvError::Config(format!(
                "unsupported microphone sample format: {other:?}"
            )));
        }
    }
    .map_err(|e| XvvError::Config(format!("cannot open microphone: {e}")))?;

    stream
        .play()
        .map_err(|e| XvvError::Config(format!("cannot start microphone: {e}")))?;

    Ok(MicCapture {
        rx,
        running,
        _stream: stream,
    })
}

/// Drain everything captured since the last call. `None` when capture ended.
pub fn drain(capture: &MicCapture) -> Vec<i16> {
    let mut out = Vec::new();
    while let Ok(chunk) = capture.rx.try_recv() {
        out.extend_from_slice(&chunk);
    }
    out
}

/// Wrapper so `AppState` can hold a capture without exposing cpal types.
pub type MicSlot = Mutex<Option<MicCapture>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_mix_down_averages_channels() {
        let mut out = Vec::new();
        // Two stereo frames at 8 kHz: identical channels stay identical.
        to_mono_resampled(&[1.0, 1.0, -1.0, -1.0], 2, 8000, &mut out);
        assert_eq!(out, vec![32767, -32767]);
    }

    #[test]
    fn resampling_halves_the_sample_count() {
        let mut out = Vec::new();
        // 16 kHz mono, 8 samples -> 4 samples at 8 kHz.
        let input = vec![0.0f32; 8];
        to_mono_resampled(&input, 1, 16000, &mut out);
        assert_eq!(out.len(), 4);
    }

    #[test]
    fn resampling_downsamples_a_ramp_without_exploding() {
        let mut out = Vec::new();
        let input: Vec<f32> = (0..4000).map(|i| (i as f32 / 4000.0) * 2.0 - 1.0).collect();
        to_mono_resampled(&input, 1, 44100, &mut out);
        assert!(!out.is_empty());
        assert!(out.iter().all(|&s| s > i16::MIN && s < i16::MAX));
        // Monotonic-ish: the ramp must not invert.
        assert!(out.first().unwrap() < out.last().unwrap());
    }

    #[test]
    fn zero_channels_is_a_no_op() {
        let mut out = Vec::new();
        to_mono_resampled(&[1.0, 2.0], 0, 8000, &mut out);
        assert!(out.is_empty());
    }
}
