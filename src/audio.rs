//! Microphone capture.
//!
//! A `Recorder` owns a background thread that keeps the audio stream alive.
//! The audio callback mixes every chunk down to mono and appends it to a shared
//! buffer. Callers `drain()` that buffer and resample it to the 16 kHz mono
//! audio that Whisper (and every cloud speech API) expects.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SizedSample};
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::thread::JoinHandle;

/// Every speech engine wants 16 kHz mono.
pub const TARGET_RATE: u32 = 16_000;

// ---------------------------------------------------------------------------
// Live input level (for the pulsing orb and the meter)
// ---------------------------------------------------------------------------

/// A cheap, cloneable, thread-safe "how loud is it right now" value (0.0 to 1.0).
#[derive(Clone, Default)]
pub struct Level(Arc<AtomicU32>);

impl Level {
    pub fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed);
    }
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

// ---------------------------------------------------------------------------
// Devices
// ---------------------------------------------------------------------------

/// Names of all microphones / input devices.
pub fn input_device_names() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|d| d.description().ok().map(|desc| desc.name().to_string()))
        .collect()
}

fn find_device(name: Option<&str>) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    if let Some(wanted) = name {
        if let Ok(devices) = host.input_devices() {
            for d in devices {
                if d.description().map(|x| x.name() == wanted).unwrap_or(false) {
                    return Ok(d);
                }
            }
        }
        crate::output::warn(format!(
            "Microphone \"{wanted}\" not found; using the default one"
        ));
    }
    host.default_input_device()
        .ok_or_else(|| "No microphone found. Plug one in or check your sound settings.".into())
}

// ---------------------------------------------------------------------------
// Recorder
// ---------------------------------------------------------------------------

/// How many microphone recorders Utter has open right now, so call detection
/// can tell Utter's own use of the mic from another app's.
static OPEN_MICS: AtomicUsize = AtomicUsize::new(0);

#[cfg(target_os = "macos")]
pub fn utter_is_using_mic() -> bool {
    OPEN_MICS.load(Ordering::Relaxed) > 0
}

/// Counts one open microphone while it lives.
struct MicGuard;

impl MicGuard {
    fn new() -> Self {
        OPEN_MICS.fetch_add(1, Ordering::Relaxed);
        MicGuard
    }
}

impl Drop for MicGuard {
    fn drop(&mut self) {
        OPEN_MICS.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct Recorder {
    /// Mono samples at `sample_rate`, waiting to be drained.
    buffer: Arc<Mutex<Vec<f32>>>,
    level: Level,
    sample_rate: u32,
    stop_tx: crossbeam_channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
    _mic: Option<MicGuard>,
}

/// What to record.
#[derive(Clone, Debug)]
pub enum Source {
    /// A microphone (`None` = system default).
    Mic(Option<String>),
    /// Everything the computer is playing (the other people on a call).
    /// macOS 14.6+ and Windows; on macOS this asks for "System Audio Recording" permission.
    System,
}

impl Recorder {
    /// Opens the microphone and starts capturing right away.
    pub fn start(device_name: Option<&str>) -> Result<Self, String> {
        Self::start_source(Source::Mic(device_name.map(str::to_string)))
    }

    /// Starts recording from a microphone or from the computer's audio output.
    pub fn start_source(source: Source) -> Result<Self, String> {
        let buffer = Arc::new(Mutex::new(Vec::<f32>::with_capacity(48_000 * 30)));
        let level = Level::default();
        let (stop_tx, stop_rx) = crossbeam_channel::bounded::<()>(1);
        // The stream is created inside the thread (some platforms' streams can't
        // move between threads), so the thread reports back whether it worked.
        let (ready_tx, ready_rx) = crossbeam_channel::bounded::<Result<u32, String>>(1);

        let thread_buffer = buffer.clone();
        let thread_level = level.clone();
        // Counted from before the stream opens, so it never looks like another app.
        let mic = matches!(source, Source::Mic(_)).then(MicGuard::new);

        let thread = std::thread::Builder::new()
            .name("utter-mic".into())
            .spawn(move || {
                // For testing: UTTER_FAKE_MIC=clip.wav (16 kHz mono) plays a
                // recording in real time instead of opening the microphone.
                if let (Source::Mic(_), Ok(path)) = (&source, std::env::var("UTTER_FAKE_MIC")) {
                    let clip: Vec<f32> = hound::WavReader::open(&path)
                        .map(|mut r| {
                            r.samples::<i16>()
                                .map(|s| s.unwrap_or(0) as f32 / 32768.0)
                                .collect()
                        })
                        .unwrap_or_default();
                    let _ = ready_tx.send(Ok(TARGET_RATE));
                    let started = std::time::Instant::now();
                    let mut pos = 0;
                    loop {
                        if stop_rx
                            .recv_timeout(std::time::Duration::from_millis(20))
                            .is_ok()
                        {
                            return;
                        }
                        // Keep to real time (timers on Windows wake up late).
                        let due = (started.elapsed().as_secs_f64() * TARGET_RATE as f64) as usize;
                        let frame = due.saturating_sub(pos);
                        if frame == 0 {
                            continue;
                        }
                        let mut chunk = vec![0.0f32; frame];
                        if pos < clip.len() {
                            let end = (pos + frame).min(clip.len());
                            chunk[..end - pos].copy_from_slice(&clip[pos..end]);
                        }
                        pos += frame;
                        let rms = (chunk.iter().map(|s| s * s).sum::<f32>() / frame as f32).sqrt();
                        thread_level.set((rms * 6.0).min(1.0));
                        thread_buffer.lock().extend_from_slice(&chunk);
                    }
                }
                let stream = match open_stream(&source, thread_buffer, thread_level) {
                    Ok((stream, rate)) => {
                        let _ = ready_tx.send(Ok(rate));
                        stream
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                // Keep the stream alive until asked to stop.
                let _ = stop_rx.recv();
                drop(stream);
            })
            .map_err(|e| e.to_string())?;

        let sample_rate = ready_rx
            .recv()
            .map_err(|_| "The microphone thread stopped unexpectedly.".to_string())??;

        Ok(Self {
            buffer,
            level,
            sample_rate,
            stop_tx,
            thread: Some(thread),
            _mic: mic,
        })
    }

    pub fn level(&self) -> Level {
        self.level.clone()
    }

    /// Takes everything recorded since the last drain, resampled to 16 kHz mono.
    /// (Plain one-shot conversion: use for dictation, where you drain once.)
    pub fn drain_16k(&self) -> Vec<f32> {
        let raw = std::mem::take(&mut *self.buffer.lock());
        resample_once(&raw, self.sample_rate, TARGET_RATE)
    }

    /// Takes everything recorded since the last drain at the device's own rate.
    /// Use with a `Resampler` when draining repeatedly (meetings).
    pub fn drain_raw(&self) -> Vec<f32> {
        std::mem::take(&mut *self.buffer.lock())
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Stops the microphone. Anything not drained yet is returned at the
    /// device's own rate (for a `Resampler`).
    pub fn stop_raw(mut self) -> Vec<f32> {
        let _ = self.stop_tx.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.level.set(0.0);
        self.drain_raw()
    }

    /// Stops the microphone. Anything not drained yet is returned (16 kHz).
    pub fn stop(mut self) -> Vec<f32> {
        let _ = self.stop_tx.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.level.set(0.0);
        self.drain_16k()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.stop_tx.try_send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn open_stream(
    source: &Source,
    buffer: Arc<Mutex<Vec<f32>>>,
    level: Level,
) -> Result<(cpal::Stream, u32), String> {
    let (device, supported) = match source {
        Source::Mic(name) => {
            let device = find_device(name.as_deref())?;
            let cfg = device
                .default_input_config()
                .map_err(|e| format!("Couldn't read the microphone's format: {e}"))?;
            (device, cfg)
        }
        Source::System => {
            // cpal records an *output* device's audio when you open it as an input
            // (WASAPI loopback on Windows, a Core Audio process tap on macOS 14.6+).
            let device = cpal::default_host()
                .default_output_device()
                .ok_or_else(|| "No speakers/headphones found to record from.".to_string())?;
            let cfg = device
                .default_output_config()
                .map_err(|e| format!("Couldn't record the computer's audio: {e}"))?;
            (device, cfg)
        }
    };
    let format = supported.sample_format();
    let config = supported.config();
    let rate = config.sample_rate;

    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, config, buffer, level),
        SampleFormat::I16 => build::<i16>(&device, config, buffer, level),
        SampleFormat::U16 => build::<u16>(&device, config, buffer, level),
        SampleFormat::I32 => build::<i32>(&device, config, buffer, level),
        SampleFormat::I8 => build::<i8>(&device, config, buffer, level),
        SampleFormat::U8 => build::<u8>(&device, config, buffer, level),
        other => Err(format!("Unsupported microphone sample format: {other:?}")),
    }?;

    stream.play().map_err(|e| {
        format!("Couldn't start the microphone: {e}. On macOS, allow microphone access in System Settings → Privacy & Security → Microphone.")
    })?;
    Ok((stream, rate))
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    buffer: Arc<Mutex<Vec<f32>>>,
    level: Level,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: cpal::FromSample<T>,
{
    let channels = config.channels.max(1) as usize;
    let mut boosted = false;
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _info| {
                if !boosted {
                    boosted = true;
                    raise_thread_priority();
                }
                let mut sum_sq = 0.0f32;
                let mut mono = Vec::with_capacity(data.len() / channels + 1);
                for frame in data.chunks(channels) {
                    let s: f32 =
                        frame.iter().map(|&x| x.to_sample::<f32>()).sum::<f32>() / channels as f32;
                    sum_sq += s * s;
                    mono.push(s);
                }
                if !mono.is_empty() {
                    let rms = (sum_sq / mono.len() as f32).sqrt();
                    // Speech RMS is usually 0.01–0.2; stretch it into a 0–1 meter.
                    level.set((rms * 6.0).min(1.0));
                }
                buffer.lock().extend_from_slice(&mono);
            },
            |err| crate::output::warn(format!("Microphone stream error: {err}")),
            None,
        )
        .map_err(|e| format!("Couldn't open the microphone: {e}"))
}

/// Makes the audio thread time-critical, as audio apps do. Otherwise a busy
/// CPU (speech-to-text on every core) can keep it waiting long enough for
/// the sound driver's buffer to overflow, and bits of what you said are lost.
#[cfg(target_os = "windows")]
fn raise_thread_priority() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(thread: isize, priority: i32) -> i32;
    }
    const THREAD_PRIORITY_TIME_CRITICAL: i32 = 15;
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
    }
}

/// Core Audio already runs its callbacks on a real-time thread.
#[cfg(not(target_os = "windows"))]
fn raise_thread_priority() {}

// ---------------------------------------------------------------------------
// Resampling
// ---------------------------------------------------------------------------

/// Linear-interpolation resampler that keeps its position between calls, so
/// audio drained in pieces joins up seamlessly. Plenty good for speech.
pub struct Resampler {
    step: f64,
    pos: f64,
    last: f32,
}

impl Resampler {
    pub fn new(from_rate: u32, to_rate: u32) -> Self {
        Self {
            step: from_rate as f64 / to_rate as f64,
            pos: 0.0,
            last: 0.0,
        }
    }

    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if input.is_empty() {
            return Vec::new();
        }
        // Index 0 is the last sample of the previous call.
        let mut buf = Vec::with_capacity(input.len() + 1);
        buf.push(self.last);
        buf.extend_from_slice(&smooth(input, self.step));

        let mut out = Vec::with_capacity((input.len() as f64 / self.step) as usize + 2);
        let end = (buf.len() - 1) as f64;
        while self.pos < end {
            let i = self.pos as usize;
            let frac = (self.pos - i as f64) as f32;
            out.push(buf[i] * (1.0 - frac) + buf[i + 1] * frac);
            self.pos += self.step;
        }
        self.pos -= end;
        self.last = *buf.last().unwrap_or(&0.0);
        out
    }
}

/// When shrinking the sample rate a lot (48k → 16k), average neighbours first
/// so high frequencies don't fold back as noise (a cheap low-pass filter).
fn smooth(input: &[f32], step: f64) -> Vec<f32> {
    let width = step.round() as usize;
    if width < 2 {
        return input.to_vec();
    }
    let half = width / 2;
    let n = input.len();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let lo = i.saturating_sub(half);
        let hi = (i + half + 1).min(n);
        let sum: f32 = input[lo..hi].iter().sum();
        out.push(sum / (hi - lo) as f32);
    }
    out
}

pub fn resample_once(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if from_rate == to_rate {
        return input.to_vec();
    }
    Resampler::new(from_rate, to_rate).process(input)
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Peak-normalises quiet recordings a little so speech engines hear them better.
pub fn normalize(samples: &mut [f32]) {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak > 0.0001 && peak < 0.5 {
        let gain = (0.7 / peak).min(8.0);
        for s in samples.iter_mut() {
            *s *= gain;
        }
    }
}

/// True if there's (almost) nothing but silence. Saves an API call.
pub fn is_silent(samples: &[f32]) -> bool {
    if samples.is_empty() {
        return true;
    }
    let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
    rms < 0.002
}

pub fn duration_secs(samples_16k: &[f32]) -> f32 {
    samples_16k.len() as f32 / TARGET_RATE as f32
}

/// 16 kHz mono f32 → in-memory 16-bit WAV file (what the cloud APIs accept).
pub fn to_wav_bytes(samples: &[f32]) -> Result<Vec<u8>, String> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: TARGET_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = std::io::Cursor::new(Vec::<u8>::new());
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec).map_err(|e| e.to_string())?;
        for &s in samples {
            let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            writer.write_sample(v).map_err(|e| e.to_string())?;
        }
        writer.finalize().map_err(|e| e.to_string())?;
    }
    Ok(cursor.into_inner())
}

/// Streams a long recording to disk (meetings), so it never sits in RAM.
pub struct WavFile {
    writer: hound::WavWriter<std::io::BufWriter<std::fs::File>>,
}

impl WavFile {
    pub fn create(path: &std::path::Path) -> Result<Self, String> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: TARGET_RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let writer = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
        Ok(Self { writer })
    }

    pub fn write(&mut self, samples: &[f32]) {
        for &s in samples {
            let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            if self.writer.write_sample(v).is_err() {
                break;
            }
        }
    }

    pub fn finish(self) {
        let _ = self.writer.finalize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_shrinks_48k_to_16k() {
        let input = vec![0.5f32; 48_000];
        let out = resample_once(&input, 48_000, 16_000);
        assert!((out.len() as i64 - 16_000).abs() <= 2, "got {}", out.len());
    }

    #[test]
    fn resampler_joins_chunks() {
        let mut r = Resampler::new(48_000, 16_000);
        let mut total = 0;
        for _ in 0..10 {
            total += r.process(&vec![0.1f32; 4_800]).len();
        }
        assert!((total as i64 - 16_000).abs() <= 3, "got {total}");
    }

    #[test]
    fn wav_bytes_have_riff_header() {
        let wav = to_wav_bytes(&[0.0; 1600]).unwrap();
        assert_eq!(&wav[0..4], b"RIFF");
    }

    #[test]
    fn silence_is_detected() {
        assert!(is_silent(&[0.0; 16_000]));
        assert!(!is_silent(&[0.3; 16_000]));
    }
}
