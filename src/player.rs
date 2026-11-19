//! Plays a meeting's recording back from any moment, so you can hear what
//! was actually said next to a line of the transcript. The microphone track
//! and the computer-audio track (if any) are mixed together.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SizedSample};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

/// What's playing: the meeting, where we are, and how to stop it.
struct Playing {
    meeting: String,
    stop: Arc<AtomicBool>,
    /// Position in milliseconds into the recording.
    pos_ms: Arc<AtomicU64>,
    total_secs: f32,
}

static NOW: Mutex<Option<Playing>> = Mutex::new(None);

/// (meeting id, seconds in, total seconds) while something is playing.
pub fn status() -> Option<(String, f32, f32)> {
    let now = NOW.lock();
    let p = now.as_ref()?;
    if p.stop.load(Ordering::Relaxed) {
        return None;
    }
    Some((
        p.meeting.clone(),
        p.pos_ms.load(Ordering::Relaxed) as f32 / 1000.0,
        p.total_secs,
    ))
}

pub fn stop() {
    if let Some(p) = NOW.lock().take() {
        p.stop.store(true, Ordering::Relaxed);
    }
}

/// Starts playing `tracks` (mixed) from `from_secs`, replacing whatever was playing.
pub fn play(meeting: &str, tracks: Vec<PathBuf>, from_secs: f32) -> Result<(), String> {
    stop();
    let (samples, rate) = load_mix(&tracks)?;
    if samples.is_empty() {
        return Err("This recording is empty.".into());
    }
    let total_secs = samples.len() as f32 / rate as f32;
    let start = ((from_secs.max(0.0) * rate as f32) as usize).min(samples.len());
    let stop_flag = Arc::new(AtomicBool::new(false));
    let pos_ms = Arc::new(AtomicU64::new((from_secs.max(0.0) * 1000.0) as u64));
    *NOW.lock() = Some(Playing {
        meeting: meeting.to_string(),
        stop: stop_flag.clone(),
        pos_ms: pos_ms.clone(),
        total_secs,
    });

    // cpal streams can't move between threads, so one thread owns it.
    let (ready_tx, ready_rx) = crossbeam_channel::bounded::<Result<(), String>>(1);
    std::thread::spawn(move || {
        let stream = match open(Arc::new(samples), rate, start, stop_flag.clone(), pos_ms) {
            Ok(s) => s,
            Err(e) => {
                stop_flag.store(true, Ordering::Relaxed);
                let _ = ready_tx.send(Err(e));
                return;
            }
        };
        let _ = ready_tx.send(Ok(()));
        while !stop_flag.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(stream);
    });
    ready_rx
        .recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|_| Err("The speakers didn't respond.".into()))
}

/// Reads each track as mono and adds them together (they share a clock).
fn load_mix(tracks: &[PathBuf]) -> Result<(Vec<f32>, u32), String> {
    let mut mix: Vec<f32> = Vec::new();
    let mut rate = 16_000;
    for path in tracks.iter().filter(|p| p.is_file()) {
        let mut reader = hound::WavReader::open(path)
            .map_err(|e| format!("Couldn't open the recording: {e}"))?;
        let spec = reader.spec();
        let ch = spec.channels.max(1) as usize;
        let raw: Vec<f32> = match spec.sample_format {
            hound::SampleFormat::Int => reader
                .samples::<i16>()
                .filter_map(Result::ok)
                .map(|s| s as f32 / i16::MAX as f32)
                .collect(),
            hound::SampleFormat::Float => reader.samples::<f32>().filter_map(Result::ok).collect(),
        };
        let mono: Vec<f32> = raw
            .chunks(ch)
            .map(|f| f.iter().sum::<f32>() / ch as f32)
            .collect();
        if mix.is_empty() {
            rate = spec.sample_rate;
            mix = mono;
        } else {
            // Tracks are written at the same rate; if not, stretch to match.
            let mono = if spec.sample_rate == rate {
                mono
            } else {
                resample(&mono, spec.sample_rate, rate)
            };
            if mono.len() > mix.len() {
                mix.resize(mono.len(), 0.0);
            }
            for (m, s) in mix.iter_mut().zip(mono) {
                *m += s;
            }
        }
    }
    if mix.is_empty() {
        return Err("This meeting has no recording to play.".into());
    }
    for s in &mut mix {
        *s = s.clamp(-1.0, 1.0);
    }
    Ok((mix, rate))
}

fn resample(src: &[f32], from: u32, to: u32) -> Vec<f32> {
    if src.is_empty() || from == to {
        return src.to_vec();
    }
    let step = from as f64 / to as f64;
    let n = (src.len() as f64 / step) as usize;
    (0..n)
        .map(|i| {
            let x = i as f64 * step;
            let j = x as usize;
            let t = (x - j as f64) as f32;
            let a = src[j.min(src.len() - 1)];
            let b = src[(j + 1).min(src.len() - 1)];
            a + (b - a) * t
        })
        .collect()
}

fn open(
    samples: Arc<Vec<f32>>,
    rate: u32,
    start: usize,
    stop: Arc<AtomicBool>,
    pos_ms: Arc<AtomicU64>,
) -> Result<cpal::Stream, String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| "No speakers or headphones found.".to_string())?;
    let supported = device
        .default_output_config()
        .map_err(|e| format!("Couldn't use the speakers: {e}"))?;
    let format = supported.sample_format();
    let config = supported.config();
    let src = Source {
        samples,
        pos: start as f64,
        step: rate as f64 / config.sample_rate as f64,
        rate,
        stop,
        pos_ms,
    };
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, config, src),
        SampleFormat::I16 => build::<i16>(&device, config, src),
        SampleFormat::U16 => build::<u16>(&device, config, src),
        SampleFormat::I32 => build::<i32>(&device, config, src),
        other => Err(format!("Unsupported speaker format: {other:?}")),
    }?;
    stream
        .play()
        .map_err(|e| format!("Couldn't start playback: {e}"))?;
    Ok(stream)
}

/// The recording, read at the speakers' rate.
struct Source {
    samples: Arc<Vec<f32>>,
    pos: f64,
    step: f64,
    rate: u32,
    stop: Arc<AtomicBool>,
    pos_ms: Arc<AtomicU64>,
}

impl Source {
    fn next(&mut self) -> f32 {
        let j = self.pos as usize;
        if j + 1 >= self.samples.len() {
            self.stop.store(true, Ordering::Relaxed);
            return 0.0;
        }
        let t = (self.pos - j as f64) as f32;
        let (a, b) = (self.samples[j], self.samples[j + 1]);
        self.pos += self.step;
        a + (b - a) * t
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut src: Source,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + cpal::FromSample<f32>,
{
    let channels = config.channels.max(1) as usize;
    device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _| {
                for frame in data.chunks_mut(channels) {
                    let s = if src.stop.load(Ordering::Relaxed) {
                        0.0
                    } else {
                        src.next()
                    };
                    for out in frame {
                        *out = T::from_sample(s);
                    }
                }
                let ms = src.pos / src.rate as f64 * 1000.0;
                src.pos_ms.store(ms as u64, Ordering::Relaxed);
            },
            |err| crate::output::warn(format!("Playback error: {err}")),
            None,
        )
        .map_err(|e| format!("Couldn't open the speakers: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_keeps_duration() {
        let one_sec: Vec<f32> = (0..16_000).map(|i| (i as f32 / 100.0).sin()).collect();
        let out = resample(&one_sec, 16_000, 48_000);
        assert!((out.len() as i64 - 48_000).abs() <= 1);
    }
}
