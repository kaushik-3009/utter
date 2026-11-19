//! Tells the other people on a call apart.
//!
//! Utter records two streams in a meeting: your microphone ("Me") and the
//! computer's audio ("Them"). Everyone else on the call shares that second
//! stream, so on its own the transcript can't say who said what. After a
//! meeting, this runs speaker diarization on the computer-audio recording
//! (sherpa-onnx: a pyannote model finds where voices start and stop, and a
//! WeSpeaker model turns each stretch into a voiceprint that is grouped by
//! similarity), then relabels each "Them" line as "Speaker 1", "Speaker 2"…
//! You can rename those in the Transcript tab as usual.
//!
//! Models live in `<models>/speakers/`. Without them, or without the
//! sherpa-onnx DLLs next to Utter.exe, nothing changes and "Them" stays.

// Builds without the `speakers` feature only use `available()` (false).
#![cfg_attr(not(feature = "speakers"), allow(dead_code))]

use crate::transcribe::Segment;

/// One stretch of one voice, in seconds from the start of the recording.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub start: f32,
    pub end: f32,
    pub speaker: i32,
}

/// Gives each "Them" segment the voice that overlaps it most, as "Speaker N"
/// numbered by who speaks first. Leaves everything as it is when only one
/// voice was found (then "Them" is that person, and a 1:1 can still be named
/// after the invitee). Returns how many voices were found among the lines.
pub fn relabel(segments: &mut [Segment], turns: &[Turn]) -> usize {
    let pick = |s: &Segment| -> Option<i32> {
        let mut best: Option<(f32, i32)> = None;
        for t in turns {
            let overlap = s.end.min(t.end) - s.start.max(t.start);
            if overlap > 0.0 && best.is_none_or(|(b, _)| overlap > b) {
                best = Some((overlap, t.speaker));
            }
        }
        if let Some((_, sp)) = best {
            return Some(sp);
        }
        // No overlap (a short line between turns): the nearest turn.
        turns
            .iter()
            .map(|t| {
                let gap = if s.end < t.start {
                    t.start - s.end
                } else {
                    s.start - t.end
                };
                (gap, t.speaker)
            })
            .filter(|(gap, _)| *gap < 2.0)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, sp)| sp)
    };

    let picks: Vec<Option<i32>> = segments
        .iter()
        .map(|s| (s.speaker == "Them").then(|| pick(s)).flatten())
        .collect();

    // Number voices by first appearance, so the first to talk is Speaker 1.
    let mut order: Vec<i32> = Vec::new();
    let mut by_time: Vec<(f32, i32)> = segments
        .iter()
        .zip(&picks)
        .filter_map(|(s, p)| p.map(|p| (s.start, p)))
        .collect();
    by_time.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, p) in by_time {
        if !order.contains(&p) {
            order.push(p);
        }
    }
    if order.len() < 2 {
        return order.len();
    }
    for (s, p) in segments.iter_mut().zip(picks) {
        if let Some(p) = p
            && let Some(n) = order.iter().position(|&o| o == p)
        {
            s.speaker = format!("Speaker {}", n + 1);
        }
    }
    order.len()
}

#[cfg(feature = "speakers")]
mod engine {
    use super::Turn;
    use std::path::PathBuf;

    fn dir() -> PathBuf {
        crate::config::models_dir().join("speakers")
    }

    fn segmentation_model() -> PathBuf {
        dir().join("pyannote-segmentation-3.0.onnx")
    }

    fn embedding_model() -> PathBuf {
        dir().join("wespeaker_en_voxceleb_resnet34_LM.onnx")
    }

    /// The models are downloaded and the sherpa-onnx DLL can be loaded. On
    /// Windows the DLL is delay-loaded, so this check must pass before any
    /// call into it (a missing DLL would otherwise crash at that call).
    pub fn available() -> bool {
        segmentation_model().is_file() && embedding_model().is_file() && dll_loads()
    }

    #[cfg(windows)]
    fn dll_loads() -> bool {
        use std::sync::OnceLock;
        static OK: OnceLock<bool> = OnceLock::new();
        *OK.get_or_init(|| {
            use std::os::windows::ffi::OsStrExt;
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn LoadLibraryExW(
                    name: *const u16,
                    file: *mut std::ffi::c_void,
                    flags: u32,
                ) -> *mut std::ffi::c_void;
            }
            const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x8;
            // Only from Utter's own folder, and with its own onnxruntime.dll:
            // Windows ships an older onnxruntime.dll in System32 that crashes
            // sherpa-onnx if it gets picked up instead.
            let Some(dir) = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(PathBuf::from))
            else {
                return false;
            };
            if !dir.join("onnxruntime.dll").is_file() {
                return false;
            }
            let path: Vec<u16> = dir
                .join("sherpa-onnx-c-api.dll")
                .as_os_str()
                .encode_wide()
                .chain([0])
                .collect();
            // Kept loaded: the delay-load helper then finds it in memory.
            !unsafe {
                LoadLibraryExW(
                    path.as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_WITH_ALTERED_SEARCH_PATH,
                )
            }
            .is_null()
        })
    }

    #[cfg(not(windows))]
    fn dll_loads() -> bool {
        true
    }

    pub fn diarize(samples: &[f32]) -> Result<Vec<Turn>, String> {
        use sherpa_onnx::{
            FastClusteringConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig,
            OfflineSpeakerSegmentationModelConfig, OfflineSpeakerSegmentationPyannoteModelConfig,
            SpeakerEmbeddingExtractorConfig,
        };
        if !available() {
            return Err("Speaker detection isn't set up.".into());
        }
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 4) as i32)
            .unwrap_or(2);
        let config = OfflineSpeakerDiarizationConfig {
            segmentation: OfflineSpeakerSegmentationModelConfig {
                pyannote: OfflineSpeakerSegmentationPyannoteModelConfig {
                    model: Some(segmentation_model().to_string_lossy().into_owned()),
                    ..Default::default()
                },
                num_threads: threads,
                ..Default::default()
            },
            embedding: SpeakerEmbeddingExtractorConfig {
                model: Some(embedding_model().to_string_lossy().into_owned()),
                num_threads: threads,
                ..Default::default()
            },
            clustering: FastClusteringConfig {
                // Let it work out how many people spoke.
                num_clusters: -1,
                threshold: std::env::var("UTTER_SPEAKER_THRESHOLD")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0.5),
                ..Default::default()
            },
            ..Default::default()
        };
        let sd = OfflineSpeakerDiarization::create(&config)
            .ok_or("Couldn't load the speaker models.")?;
        let result = sd
            .process(samples)
            .ok_or("Speaker detection failed on this recording.")?;
        Ok(result
            .sort_by_start_time()
            .into_iter()
            .map(|s| Turn {
                start: s.start,
                end: s.end,
                speaker: s.speaker,
            })
            .collect())
    }
}

/// Speaker detection can run on this computer.
pub fn available() -> bool {
    #[cfg(feature = "speakers")]
    {
        engine::available()
    }
    #[cfg(not(feature = "speakers"))]
    {
        false
    }
}

/// Splits the "Them" lines of a meeting by voice, using its computer-audio
/// recording. Ok(n) is how many voices were found; segments are only
/// changed when there were two or more.
pub fn label_meeting(
    segments: &mut [Segment],
    system_audio: &std::path::Path,
) -> Result<usize, String> {
    #[cfg(feature = "speakers")]
    {
        if !segments.iter().any(|s| s.speaker == "Them") {
            return Ok(0);
        }
        let samples = crate::storage::read_wav(system_audio)?;
        let turns = engine::diarize(&samples)?;
        Ok(relabel(segments, &turns))
    }
    #[cfg(not(feature = "speakers"))]
    {
        let _ = (segments, system_audio);
        Err("Speaker detection isn't in this build.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::{Turn, relabel};
    use crate::transcribe::Segment;

    /// Runs speaker detection on a WAV and prints the turns. Run with:
    /// UTTER_SPEAKERS_WAV=call.wav cargo test --release --features speakers diarize_wav -- --ignored --nocapture
    #[cfg(feature = "speakers")]
    #[test]
    #[ignore]
    fn diarize_wav() {
        let Ok(path) = std::env::var("UTTER_SPEAKERS_WAV") else {
            return;
        };
        let samples = crate::storage::read_wav(std::path::Path::new(&path)).expect("wav");
        let t = std::time::Instant::now();
        let turns = super::engine::diarize(&samples).expect("diarize");
        println!(
            "{} turns, {} voices, {:?} for {:.1}s",
            turns.len(),
            turns
                .iter()
                .map(|t| t.speaker)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            t.elapsed(),
            samples.len() as f32 / 16000.0
        );
        for t in &turns {
            println!("{:6.1}-{:6.1}  speaker {}", t.start, t.end, t.speaker);
        }
    }

    fn seg(start: f32, end: f32, speaker: &str) -> Segment {
        Segment {
            start,
            end,
            text: String::new(),
            speaker: speaker.into(),
        }
    }

    fn turn(start: f32, end: f32, speaker: i32) -> Turn {
        Turn {
            start,
            end,
            speaker,
        }
    }

    #[test]
    fn splits_them_by_voice_in_order_of_first_words() {
        let mut s = vec![
            seg(0.0, 3.0, "Them"),
            seg(3.0, 5.0, "Me"),
            seg(5.0, 9.0, "Them"),
            seg(9.0, 12.0, "Them"),
        ];
        // The diarizer's own numbers are arbitrary: 7 talks first.
        let t = [turn(0.0, 3.2, 7), turn(5.1, 8.8, 2), turn(9.0, 12.0, 7)];
        assert_eq!(relabel(&mut s, &t), 2);
        let got: Vec<&str> = s.iter().map(|s| s.speaker.as_str()).collect();
        assert_eq!(got, ["Speaker 1", "Me", "Speaker 2", "Speaker 1"]);
    }

    #[test]
    fn one_voice_keeps_them() {
        let mut s = vec![seg(0.0, 3.0, "Them"), seg(4.0, 6.0, "Them")];
        let t = [turn(0.0, 6.0, 0)];
        assert_eq!(relabel(&mut s, &t), 1);
        assert!(s.iter().all(|s| s.speaker == "Them"));
    }

    #[test]
    fn line_between_turns_takes_the_nearest_voice() {
        let mut s = vec![
            seg(0.0, 2.0, "Them"),
            seg(2.3, 2.8, "Them"),
            seg(5.0, 7.0, "Them"),
        ];
        let t = [turn(0.0, 2.0, 0), turn(5.0, 7.0, 1)];
        relabel(&mut s, &t);
        let got: Vec<&str> = s.iter().map(|s| s.speaker.as_str()).collect();
        assert_eq!(got, ["Speaker 1", "Speaker 1", "Speaker 2"]);
    }
}
