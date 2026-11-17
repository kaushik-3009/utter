//! The engine: everything that happens off the UI thread.
//!
//! The UI, the global shortcuts and the tray menu send `Cmd`s down a channel.
//! The engine thread reacts (starting/stopping the microphone) and hands slow
//! work (transcription, AI calls, downloads) to short-lived worker threads.
//! Everything the UI draws lives in `Shared`, behind one mutex.

use crate::audio::{self, Level, Recorder, Resampler, Source, WavFile};
use crate::config::{HotkeyMode, Settings, SttProvider, WritingStyle};
use crate::hotkey::Action;
use crate::llm::{self, ChatMsg};
use crate::output::{self, Cue};
use crate::storage::{self, Dictation, Meeting};
use crate::transcribe::{self, Segment};
use crate::{app_context, detect, models, textproc};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use eframe::egui;
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Shorter than this and we assume the shortcut was tapped by accident.
const MIN_DICTATION_SECS: f32 = 0.35;
/// Input level above which we count it as "you're talking" (for auto-stop).
const VOICE_LEVEL: f32 = 0.06;

// ---------------------------------------------------------------------------
// Commands and shared state
// ---------------------------------------------------------------------------

pub enum Cmd {
    HotkeyDown(Action),
    HotkeyUp(Action),
    /// The big button in the app / tray menu.
    ToggleDictation,
    CancelDictation,
    PasteLast,
    /// Put the last dictation on the clipboard (tray menu).
    CopyLast,
    WarmUp,

    StartMeeting(String),
    /// Carries what you typed in "My notes" while recording.
    StopMeeting(String),
    ToggleMeeting,
    PauseMeeting,
    GenerateNotes(String),
    Retranscribe(String),
    RenameMeeting(String, String),
    DeleteMeeting(String),
    SetMyNotes(String, String),
    SetTemplate(String, String),
    AskMeeting(String, String),
    ClearChat(String),
    DismissDetectedCall,

    Download {
        url: String,
        file: String,
    },
    DeleteDictation(i64),
    ClearHistory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Recording,
    Transcribing,
    Polishing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

#[derive(Clone)]
pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub at: Instant,
}

#[derive(Clone, Default)]
pub struct DownloadState {
    pub progress: f32,
    pub bytes: u64,
    pub error: Option<String>,
}

/// A meeting that is being recorded right now.
pub struct LiveMeeting {
    pub id: String,
    pub title: String,
    pub level: Level,
    /// Level of the computer's audio ("Them"), if it's being recorded.
    pub system_level: Option<Level>,
    pub system_error: Option<String>,
    pub segments: Vec<Segment>,
    /// Seconds of audio actually recorded (pauses don't count).
    pub recorded_secs: f32,
    pub paused: bool,
    /// Slices of audio waiting to be transcribed.
    pub queued: usize,
    /// Recording has stopped; the last slices are being transcribed.
    pub finishing: bool,
    pub last_error: Option<String>,
}

pub struct Shared {
    pub phase: Phase,
    /// The current recording is a voice command, not plain dictation.
    pub command_mode: bool,
    pub recording_since: Option<Instant>,
    pub level: Level,
    pub last: Option<Dictation>,
    pub last_app: Option<String>,
    pub history: Vec<Dictation>,
    pub live: Option<LiveMeeting>,
    pub meetings: Vec<Meeting>,
    /// Meeting ids with notes being written or audio being re-transcribed.
    pub meeting_jobs: HashSet<String>,
    /// Meeting ids waiting for an answer in "Ask".
    pub asking: HashSet<String>,
    /// e.g. Some("Zoom") while a call is detected and no meeting is recording.
    pub detected_call: Option<String>,
    pub downloads: BTreeMap<String, DownloadState>,
    pub toasts: Vec<Toast>,
}

pub struct Engine {
    pub tx: Sender<Cmd>,
    pub shared: Arc<Mutex<Shared>>,
    pub settings: Arc<Mutex<Settings>>,
}

impl Engine {
    pub fn start(ctx: egui::Context, settings: Arc<Mutex<Settings>>) -> Self {
        let shared = Arc::new(Mutex::new(Shared {
            phase: Phase::Idle,
            command_mode: false,
            recording_since: None,
            level: Level::default(),
            last: None,
            last_app: None,
            history: storage::load_history(),
            live: None,
            meetings: storage::load_meetings(),
            meeting_jobs: HashSet::new(),
            asking: HashSet::new(),
            detected_call: None,
            downloads: BTreeMap::new(),
            toasts: Vec::new(),
        }));
        {
            let mut s = shared.lock();
            s.last = s.history.first().cloned();
        }
        let (tx, rx) = crossbeam_channel::unbounded();

        let worker = Worker {
            ctx,
            shared: shared.clone(),
            settings: settings.clone(),
        };
        let detector = worker.clone();
        std::thread::Builder::new()
            .name("utter-engine".into())
            .spawn(move || worker.run(rx))
            .expect("couldn't start the engine thread");
        std::thread::Builder::new()
            .name("utter-detect".into())
            .spawn(move || detector.watch_for_calls())
            .expect("couldn't start the call detector");

        let _ = tx.send(Cmd::WarmUp);
        Self {
            tx,
            shared,
            settings,
        }
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
}

// ---------------------------------------------------------------------------
// The engine thread
// ---------------------------------------------------------------------------

/// Cheap to clone: handles to everything a background job needs.
#[derive(Clone)]
struct Worker {
    ctx: egui::Context,
    shared: Arc<Mutex<Shared>>,
    settings: Arc<Mutex<Settings>>,
}

/// A dictation or voice command being recorded.
struct Active {
    rec: Recorder,
    kind: Action,
    started: Instant,
    /// Started by holding the shortcut (so releasing it stops).
    by_hold: bool,
    last_voice: Instant,
    /// Filled in by a background thread a moment after recording starts.
    app: Arc<Mutex<Option<String>>>,
}

struct MeetingRun {
    stop: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    my_notes: Arc<Mutex<String>>,
    handle: std::thread::JoinHandle<()>,
}

#[derive(Default)]
struct State {
    active: Option<Active>,
    meeting: Option<MeetingRun>,
    keys_down: HashSet<Action>,
}

impl Worker {
    fn run(self, rx: Receiver<Cmd>) {
        let mut st = State::default();
        loop {
            match rx.recv_timeout(Duration::from_millis(120)) {
                Ok(cmd) => self.handle(cmd, &mut st),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.tick(&mut st);
        }
    }

    fn handle(&self, cmd: Cmd, st: &mut State) {
        let mode = self.settings.lock().hotkey_mode;
        match cmd {
            Cmd::HotkeyDown(action) => {
                if !st.keys_down.insert(action) {
                    return; // key auto-repeat
                }
                match action {
                    Action::PasteLast => {} // handled on release, once your fingers are off the keys
                    Action::Dictate | Action::Command => {
                        match (mode, st.active.as_ref().map(|a| a.kind)) {
                            (HotkeyMode::Hold, None) => self.start(st, action, true),
                            (HotkeyMode::Toggle, None) => self.start(st, action, false),
                            (HotkeyMode::Toggle, Some(kind)) if kind == action => self.finish(st),
                            _ => {}
                        }
                    }
                }
            }
            Cmd::HotkeyUp(action) => {
                st.keys_down.remove(&action);
                match action {
                    Action::PasteLast => self.paste_last(Duration::from_millis(300)),
                    _ => {
                        let release_stops = st
                            .active
                            .as_ref()
                            .map(|a| a.kind == action && a.by_hold)
                            .unwrap_or(false);
                        if release_stops {
                            self.finish(st);
                        }
                    }
                }
            }
            Cmd::ToggleDictation => {
                if st.active.is_some() {
                    self.finish(st);
                } else {
                    self.start(st, Action::Dictate, false);
                }
            }
            Cmd::CancelDictation => {
                if let Some(a) = st.active.take() {
                    drop(a.rec.stop());
                    self.set_phase(Phase::Idle);
                    self.toast(ToastKind::Info, "Cancelled.");
                }
            }
            Cmd::PasteLast => self.paste_last(Duration::from_millis(50)),
            Cmd::CopyLast => {
                let last = self.shared.lock().last.as_ref().map(|d| d.text.clone());
                match last {
                    Some(text) => match output::set_clipboard(&text) {
                        Ok(()) => self.toast(ToastKind::Success, "Copied your last dictation."),
                        Err(e) => self.toast(ToastKind::Error, e),
                    },
                    None => self.toast(ToastKind::Info, "Nothing to copy yet."),
                }
            }
            Cmd::WarmUp => {
                let s = self.settings.lock().clone();
                if s.warm_up
                    && s.stt_provider == SttProvider::Local
                    && models::is_downloaded(&s.stt_model)
                {
                    std::thread::spawn(move || transcribe::preload_local(&s.stt_model));
                }
            }

            Cmd::StartMeeting(title) => self.start_meeting(st, title),
            Cmd::StopMeeting(notes) => {
                if let Some(run) = st.meeting.as_ref() {
                    *run.my_notes.lock() = notes;
                    run.stop.store(true, Ordering::SeqCst);
                }
            }
            Cmd::ToggleMeeting => {
                let live = self.shared.lock().live.is_some();
                if live {
                    if let Some(run) = st.meeting.as_ref() {
                        run.stop.store(true, Ordering::SeqCst);
                    }
                } else {
                    self.start_meeting(st, String::new());
                }
            }
            Cmd::PauseMeeting => {
                if let Some(run) = st.meeting.as_ref() {
                    let paused = !run.pause.load(Ordering::SeqCst);
                    run.pause.store(paused, Ordering::SeqCst);
                    if let Some(live) = self.shared.lock().live.as_mut() {
                        live.paused = paused;
                    }
                }
            }
            Cmd::GenerateNotes(id) => {
                let w = self.clone();
                std::thread::spawn(move || w.generate_notes(&id));
            }
            Cmd::Retranscribe(id) => {
                let w = self.clone();
                std::thread::spawn(move || w.retranscribe(&id));
            }
            Cmd::RenameMeeting(id, title) => {
                let title = title.trim().to_string();
                if !title.is_empty() {
                    self.update_meeting(&id, |m| {
                        m.title = title;
                        m.auto_title = false;
                    });
                }
            }
            Cmd::SetMyNotes(id, notes) => self.update_meeting(&id, |m| m.my_notes = notes),
            Cmd::SetTemplate(id, t) => self.update_meeting(&id, |m| m.template = t),
            Cmd::ClearChat(id) => self.update_meeting(&id, |m| m.chat.clear()),
            Cmd::AskMeeting(id, q) => {
                let w = self.clone();
                std::thread::spawn(move || w.ask(&id, q));
            }
            Cmd::DeleteMeeting(id) => self.delete_meeting(&id),
            Cmd::DismissDetectedCall => self.shared.lock().detected_call = None,

            Cmd::Download { url, file } => {
                let w = self.clone();
                std::thread::spawn(move || w.download(url, file));
            }
            Cmd::DeleteDictation(id) => {
                let mut s = self.shared.lock();
                s.history.retain(|d| d.id != id);
                if s.last.as_ref().map(|d| d.id == id).unwrap_or(false) {
                    s.last = s.history.first().cloned();
                }
                storage::save_history(&s.history);
            }
            Cmd::ClearHistory => {
                let mut s = self.shared.lock();
                s.history.clear();
                s.last = None;
                storage::save_history(&s.history);
            }
        }
        self.ctx.request_repaint();
    }

    /// Runs ~8 times a second: auto-stop on silence, the length limit, cleanup.
    fn tick(&self, st: &mut State) {
        if st
            .meeting
            .as_ref()
            .map(|m| m.handle.is_finished())
            .unwrap_or(false)
        {
            st.meeting = None;
        }
        let (silence, max) = {
            let s = self.settings.lock();
            (s.auto_stop_silence_secs, s.max_dictation_secs.max(10))
        };
        let Some(a) = st.active.as_mut() else { return };
        let now = Instant::now();
        if a.rec.level().get() > VOICE_LEVEL {
            a.last_voice = now;
        }
        let elapsed = a.started.elapsed().as_secs_f32();
        let too_long = elapsed > max as f32;
        let went_quiet = !a.by_hold
            && silence > 0.0
            && elapsed > 1.5
            && now.duration_since(a.last_voice).as_secs_f32() > silence;
        if too_long {
            self.toast(
                ToastKind::Info,
                format!(
                    "Stopped after {} minutes (limit in Settings).",
                    (max / 60).max(1)
                ),
            );
        }
        if too_long || went_quiet {
            self.finish(st);
        }
    }

    // -- helpers ------------------------------------------------------------

    fn set_phase(&self, phase: Phase) {
        let mut s = self.shared.lock();
        s.phase = phase;
        if phase != Phase::Recording {
            s.recording_since = None;
        }
        if phase == Phase::Idle {
            s.command_mode = false;
        }
        drop(s);
        self.ctx.request_repaint();
    }

    fn toast(&self, kind: ToastKind, text: impl Into<String>) {
        let text = text.into();
        if kind == ToastKind::Error {
            output::log_error(&text);
        }
        let mut s = self.shared.lock();
        s.toasts.push(Toast {
            text,
            kind,
            at: Instant::now(),
        });
        if s.toasts.len() > 4 {
            s.toasts.remove(0);
        }
        drop(s);
        self.ctx.request_repaint();
    }

    fn sound(&self, cue: Cue) {
        if self.settings.lock().sounds {
            output::play(cue);
        }
    }

    fn update_meeting(&self, id: &str, change: impl FnOnce(&mut Meeting)) {
        let mut s = self.shared.lock();
        if let Some(m) = s.meetings.iter_mut().find(|m| m.id == id) {
            change(m);
            if let Err(e) = storage::save_meeting(m) {
                output::log_error(&format!("save meeting {id}: {e}"));
            }
        }
        drop(s);
        self.ctx.request_repaint();
    }

    fn meeting(&self, id: &str) -> Option<Meeting> {
        self.shared
            .lock()
            .meetings
            .iter()
            .find(|m| m.id == id)
            .cloned()
    }

    // -- dictation & voice commands -------------------------------------------

    fn start(&self, st: &mut State, kind: Action, by_hold: bool) {
        let settings = self.settings.lock().clone();
        if kind == Action::Command && !settings.llm_ready() {
            self.sound(Cue::Error);
            self.toast(
                ToastKind::Error,
                "Voice commands need an AI provider. Add a key in Settings → Keys, or use Ollama.",
            );
            return;
        }
        match Recorder::start(settings.input_device.as_deref()) {
            Ok(rec) => {
                // Find out which app you're in while you talk.
                let app: Arc<Mutex<Option<String>>> = Arc::default();
                if settings.app_aware || kind == Action::Command {
                    let slot = app.clone();
                    std::thread::spawn(move || *slot.lock() = app_context::frontmost_app());
                }
                {
                    let mut s = self.shared.lock();
                    s.phase = Phase::Recording;
                    s.command_mode = kind == Action::Command;
                    s.recording_since = Some(Instant::now());
                    s.level = rec.level();
                }
                self.sound(Cue::Start);
                st.active = Some(Active {
                    rec,
                    kind,
                    started: Instant::now(),
                    by_hold,
                    last_voice: Instant::now(),
                    app,
                });
                self.ctx.request_repaint();
            }
            Err(e) => {
                self.sound(Cue::Error);
                self.toast(ToastKind::Error, e);
                self.set_phase(Phase::Idle);
            }
        }
    }

    fn finish(&self, st: &mut State) {
        let Some(a) = st.active.take() else { return };
        let samples = a.rec.stop();
        self.sound(Cue::Stop);
        self.set_phase(Phase::Transcribing);
        let w = self.clone();
        let kind = a.kind;
        let app = a.app;
        std::thread::spawn(move || {
            let app_name = || app.lock().clone();
            match kind {
                Action::Command => w.process_command(samples, app_name),
                _ => w.process_dictation(samples, app_name),
            }
        });
    }

    /// Shared first half: silence checks + speech-to-text.
    fn transcribe_clip(&self, mut samples: Vec<f32>, settings: &Settings) -> Option<(String, f32)> {
        let secs = audio::duration_secs(&samples);
        if secs < MIN_DICTATION_SECS || audio::is_silent(&samples) {
            self.idle_unless_recording();
            self.toast(
                ToastKind::Info,
                "Didn't catch anything. Speak while the shortcut is active.",
            );
            return None;
        }
        audio::normalize(&mut samples);
        match transcribe::transcribe(settings, &samples) {
            Ok(t) if !t.text.trim().is_empty() => Some((t.text, secs)),
            Ok(_) => {
                self.idle_unless_recording();
                self.toast(ToastKind::Info, "Heard only silence.");
                None
            }
            Err(e) => {
                self.idle_unless_recording();
                self.sound(Cue::Error);
                self.toast(ToastKind::Error, e);
                None
            }
        }
    }

    fn process_dictation(&self, samples: Vec<f32>, app_name: impl Fn() -> Option<String>) {
        let settings = self.settings.lock().clone();
        let Some((raw, secs)) = self.transcribe_clip(samples, &settings) else {
            return;
        };
        let app = app_name();
        self.shared.lock().last_app = app.clone();

        let mut text = raw.clone();
        if settings.voice_commands {
            text = textproc::apply_voice_commands(&text);
        }
        let mut used = WritingStyle::Verbatim;
        if let Some(expansion) = textproc::whole_snippet(&text, &settings.snippets) {
            text = expansion.to_string();
        } else {
            let style = settings.style_for_app(app.as_deref());
            if style != WritingStyle::Verbatim {
                if settings.llm_ready() {
                    self.phase_unless_recording(Phase::Polishing);
                    match llm::polish(&settings, &text, style, app.as_deref()) {
                        Ok(t) if !t.trim().is_empty() => {
                            text = t;
                            used = style;
                        }
                        Ok(_) => {}
                        Err(e) => self.toast(ToastKind::Error, format!("AI polish skipped: {e}")),
                    }
                } else {
                    self.toast(
                        ToastKind::Info,
                        "AI polish is on but no AI provider is set up, so the text is unpolished.",
                    );
                }
            }
            text = textproc::expand_snippets(&text, &settings.snippets);
        }

        if let Err(e) = output::deliver(&text, settings.output, settings.restore_clipboard) {
            self.toast(ToastKind::Error, e);
        }
        self.remember(Dictation {
            id: chrono::Local::now().timestamp_millis(),
            at: storage::now_short(),
            raw,
            text,
            style: used,
            secs,
            engine: settings.stt_label(),
            app,
            command: None,
        });
    }

    fn process_command(&self, samples: Vec<f32>, app_name: impl Fn() -> Option<String>) {
        let settings = self.settings.lock().clone();
        let Some((instruction, secs)) = self.transcribe_clip(samples, &settings) else {
            return;
        };
        let app = app_name();
        self.shared.lock().last_app = app.clone();

        // Let go of the shortcut keys before we press ⌘C for you.
        std::thread::sleep(Duration::from_millis(200));
        let selection = output::grab_selection();
        self.phase_unless_recording(Phase::Polishing);
        let result = match llm::command(
            &settings,
            &instruction,
            selection.as_deref(),
            app.as_deref(),
        ) {
            Ok(r) if !r.trim().is_empty() => r,
            Ok(_) => {
                self.idle_unless_recording();
                self.toast(ToastKind::Info, "The AI returned nothing.");
                return;
            }
            Err(e) => {
                self.idle_unless_recording();
                self.sound(Cue::Error);
                self.toast(ToastKind::Error, e);
                return;
            }
        };
        if let Err(e) = output::deliver(&result, settings.output, settings.restore_clipboard) {
            self.toast(ToastKind::Error, e);
        }
        self.remember(Dictation {
            id: chrono::Local::now().timestamp_millis(),
            at: storage::now_short(),
            raw: selection.unwrap_or_default(),
            text: result,
            style: WritingStyle::Verbatim,
            secs,
            engine: settings.stt_label(),
            app,
            command: Some(instruction),
        });
    }

    fn remember(&self, entry: Dictation) {
        {
            let mut s = self.shared.lock();
            s.history.insert(0, entry.clone());
            s.last = Some(entry);
            storage::save_history(&s.history);
        }
        self.idle_unless_recording();
    }

    fn paste_last(&self, delay: Duration) {
        let Some(last) = self.shared.lock().last.clone() else {
            self.toast(ToastKind::Info, "Nothing to paste yet.");
            return;
        };
        let settings = self.settings.lock().clone();
        let w = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            if let Err(e) = output::deliver(&last.text, settings.output, settings.restore_clipboard)
            {
                w.toast(ToastKind::Error, e);
            }
        });
    }

    /// A new dictation may have started while this one was processing.
    fn idle_unless_recording(&self) {
        self.phase_unless_recording(Phase::Idle);
    }

    fn phase_unless_recording(&self, phase: Phase) {
        let recording = self.shared.lock().phase == Phase::Recording;
        if !recording {
            self.set_phase(phase);
        }
    }

    // -- meetings -------------------------------------------------------------

    fn start_meeting(&self, st: &mut State, title: String) {
        if st
            .meeting
            .as_ref()
            .map(|m| m.handle.is_finished())
            .unwrap_or(false)
        {
            st.meeting = None;
        }
        if st.meeting.is_some() {
            self.toast(
                ToastKind::Info,
                "A meeting is still being recorded or saved.",
            );
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let pause = Arc::new(AtomicBool::new(false));
        let my_notes = Arc::new(Mutex::new(String::new()));
        let w = self.clone();
        let (s2, p2, n2) = (stop.clone(), pause.clone(), my_notes.clone());
        let handle = std::thread::spawn(move || w.record_meeting(title, s2, p2, n2));
        st.meeting = Some(MeetingRun {
            stop,
            pause,
            my_notes,
            handle,
        });
        self.shared.lock().detected_call = None;
    }

    fn record_meeting(
        &self,
        title: String,
        stop: Arc<AtomicBool>,
        pause: Arc<AtomicBool>,
        my_notes: Arc<Mutex<String>>,
    ) {
        let settings = self.settings.lock().clone();
        let mic = match Recorder::start(settings.input_device.as_deref()) {
            Ok(r) => r,
            Err(e) => {
                self.toast(ToastKind::Error, e);
                return;
            }
        };
        let (system, system_error) = if settings.meeting_system_audio {
            match Recorder::start_source(Source::System) {
                Ok(r) => (Some(r), None),
                Err(e) => (None, Some(format!("Only your microphone is recorded: {e}"))),
            }
        } else {
            (None, None)
        };
        self.sound(Cue::Start);

        let id = storage::new_meeting_id();
        let auto_title = title.trim().is_empty();
        let title = if auto_title {
            format!("Meeting · {}", storage::now_label())
        } else {
            title.trim().to_string()
        };
        let started_at = storage::now_label();
        let dir = crate::config::meetings_dir().join(&id);
        let _ = std::fs::create_dir_all(&dir);
        let two_sources = system.is_some();

        let mut tracks: Vec<Track> = Vec::new();
        tracks.push(Track::new(
            mic,
            if two_sources { "Me" } else { "" },
            settings.meeting_save_audio.then(|| dir.join("audio.wav")),
        ));
        if let Some(sys) = system {
            tracks.push(Track::new(
                sys,
                "Them",
                settings.meeting_save_audio.then(|| dir.join("system.wav")),
            ));
        }

        self.shared.lock().live = Some(LiveMeeting {
            id: id.clone(),
            title: title.clone(),
            level: tracks[0].rec.level(),
            system_level: tracks.get(1).map(|t| t.rec.level()),
            system_error,
            segments: Vec::new(),
            recorded_secs: 0.0,
            paused: false,
            queued: 0,
            finishing: false,
            last_error: None,
        });
        self.ctx.request_repaint();

        // Transcription runs on its own thread so recording never stalls.
        let (job_tx, job_rx) = crossbeam_channel::unbounded::<Job>();
        let tw = self.clone();
        let tsettings = settings.clone();
        let transcriber = std::thread::spawn(move || {
            for job in job_rx {
                let result = transcribe_job(&tsettings, job.samples, job.offset, &job.speaker);
                let mut s = tw.shared.lock();
                if let Some(live) = s.live.as_mut() {
                    live.queued = live.queued.saturating_sub(1);
                    match result {
                        Ok(segs) => {
                            live.segments.extend(segs);
                            storage::sort_segments(&mut live.segments);
                        }
                        Err(e) => {
                            live.last_error = Some(format!(
                                "Part at {} couldn't be transcribed: {e}",
                                storage::clock(job.offset)
                            ));
                        }
                    }
                }
                drop(s);
                tw.ctx.request_repaint();
            }
        });

        let chunk_len =
            settings.meeting_chunk_secs.clamp(10, 120) as usize * audio::TARGET_RATE as usize;
        let send = |job: Job| {
            if audio::is_silent(&job.samples) {
                return;
            }
            if let Some(live) = self.shared.lock().live.as_mut() {
                live.queued += 1;
            }
            let _ = job_tx.send(job);
        };

        while !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(400));
            let paused = pause.load(Ordering::SeqCst);
            for t in tracks.iter_mut() {
                if let Some(job) = t.pump(paused, chunk_len) {
                    send(job);
                }
            }
            if let Some(live) = self.shared.lock().live.as_mut() {
                live.recorded_secs = tracks[0].recorded_secs();
            }
            self.ctx.request_repaint();
        }

        // Stop recording, flush the tails.
        let total_secs = tracks[0].recorded_secs();
        for t in tracks {
            for job in t.finish() {
                send(job);
            }
        }
        self.sound(Cue::Stop);
        if let Some(live) = self.shared.lock().live.as_mut() {
            live.finishing = true;
        }
        self.ctx.request_repaint();

        drop(send);
        drop(job_tx);
        let _ = transcriber.join();

        // Save it.
        let (segments, had_error) = {
            let mut s = self.shared.lock();
            match s.live.take() {
                Some(live) => (live.segments, live.last_error.is_some()),
                None => (Vec::new(), false),
            }
        };
        let my_notes = my_notes.lock().clone();
        let meeting = Meeting {
            id: id.clone(),
            title,
            started_at,
            duration_secs: total_secs,
            segments,
            notes: None,
            has_audio: settings.meeting_save_audio,
            engine: settings.stt_label(),
            my_notes,
            template: settings.meeting_template.clone(),
            chat: Vec::new(),
            has_system_audio: two_sources && settings.meeting_save_audio,
            auto_title,
        };
        if let Err(e) = storage::save_meeting(&meeting) {
            self.toast(ToastKind::Error, format!("Couldn't save the meeting: {e}"));
        }
        let nothing = meeting.segments.is_empty() && meeting.my_notes.trim().is_empty();
        self.shared.lock().meetings.insert(0, meeting);

        if had_error {
            self.toast(
                ToastKind::Error,
                "Some parts couldn't be transcribed. Open the meeting and use “Re-transcribe”.",
            );
        } else if nothing {
            self.toast(ToastKind::Info, "Saved, but no speech was detected.");
        } else {
            self.toast(ToastKind::Success, "Meeting saved.");
        }
        if settings.meeting_auto_notes && settings.llm_ready() && !nothing {
            self.generate_notes(&id);
        }
        self.ctx.request_repaint();
    }

    fn generate_notes(&self, id: &str) {
        let Some(m) = self.meeting(id) else { return };
        if !self.shared.lock().meeting_jobs.insert(id.to_string()) {
            return; // already working on it
        }
        self.ctx.request_repaint();
        let settings = self.settings.lock().clone();
        let template = if m.template.is_empty() {
            settings.meeting_template.clone()
        } else {
            m.template.clone()
        };
        let result = llm::meeting_notes(
            &settings,
            &m.title,
            &m.transcript(true),
            &m.my_notes,
            &template,
        );

        match result {
            Ok(notes) => {
                // Give auto-named meetings a real title.
                let title = if m.auto_title {
                    llm::meeting_title(&settings, &m.transcript(false), &notes).ok()
                } else {
                    None
                };
                self.update_meeting(id, |mm| {
                    mm.notes = Some(notes);
                    mm.template = template.clone();
                    if let Some(t) = title {
                        mm.title = t;
                        mm.auto_title = false;
                    }
                });
                self.shared.lock().meeting_jobs.remove(id);
                self.toast(ToastKind::Success, "Notes are ready.");
                output::notify("Utter", "Your meeting notes are ready.");
            }
            Err(e) => {
                self.shared.lock().meeting_jobs.remove(id);
                self.toast(ToastKind::Error, format!("Couldn't write notes: {e}"));
            }
        }
        self.ctx.request_repaint();
    }

    fn ask(&self, id: &str, question: String) {
        let question = question.trim().to_string();
        if question.is_empty() {
            return;
        }
        let Some(m) = self.meeting(id) else { return };
        if !self.shared.lock().asking.insert(id.to_string()) {
            return;
        }
        let mut history = m.chat.clone();
        history.push(ChatMsg {
            role: "user".into(),
            text: question.clone(),
        });
        self.update_meeting(id, |mm| mm.chat = history.clone());

        let settings = self.settings.lock().clone();
        let result = llm::ask_meeting(
            &settings,
            &m.title,
            &m.transcript(true),
            m.notes.as_deref().unwrap_or(""),
            &m.my_notes,
            &history,
        );
        self.shared.lock().asking.remove(id);
        match result {
            Ok(answer) => self.update_meeting(id, |mm| {
                mm.chat.push(ChatMsg {
                    role: "assistant".into(),
                    text: answer,
                })
            }),
            Err(e) => {
                self.update_meeting(id, |mm| {
                    mm.chat.pop();
                });
                self.toast(ToastKind::Error, e);
            }
        }
    }

    /// Runs the saved recording(s) through the current speech engine again,
    /// e.g. after downloading a better model.
    fn retranscribe(&self, id: &str) {
        let Some(m) = self.meeting(id) else { return };
        let mut sources: Vec<(std::path::PathBuf, &str)> = Vec::new();
        if m.audio_path().is_file() {
            sources.push((m.audio_path(), if m.has_system_audio { "Me" } else { "" }));
        }
        if m.has_system_audio && m.system_audio_path().is_file() {
            sources.push((m.system_audio_path(), "Them"));
        }
        if sources.is_empty() {
            self.toast(ToastKind::Error, "This meeting has no saved recording.");
            return;
        }
        if !self.shared.lock().meeting_jobs.insert(id.to_string()) {
            return;
        }
        self.ctx.request_repaint();
        let settings = self.settings.lock().clone();
        let chunk_len =
            settings.meeting_chunk_secs.clamp(10, 120) as usize * audio::TARGET_RATE as usize;

        let result = (|| -> Result<Vec<Segment>, String> {
            let mut segments = Vec::new();
            for (path, speaker) in &sources {
                let samples = storage::read_wav(path)?;
                let mut start = 0usize;
                while start < samples.len() {
                    let window = &samples[start..];
                    let cut = if window.len() > chunk_len {
                        quiet_cut_point(window, chunk_len)
                    } else {
                        window.len()
                    };
                    let chunk = window[..cut].to_vec();
                    let offset = start as f32 / audio::TARGET_RATE as f32;
                    if !audio::is_silent(&chunk) {
                        segments.extend(transcribe_job(&settings, chunk, offset, speaker)?);
                    }
                    start += cut;
                }
            }
            storage::sort_segments(&mut segments);
            Ok(segments)
        })();

        self.shared.lock().meeting_jobs.remove(id);
        match result {
            Ok(segments) => {
                let engine = settings.stt_label();
                self.update_meeting(id, |mm| {
                    mm.segments = segments;
                    mm.engine = engine;
                });
                self.toast(ToastKind::Success, "Transcript updated.");
            }
            Err(e) => self.toast(ToastKind::Error, format!("Re-transcribe failed: {e}")),
        }
    }

    fn delete_meeting(&self, id: &str) {
        match storage::delete_meeting(id) {
            Ok(()) => {
                self.shared.lock().meetings.retain(|m| m.id != id);
                self.toast(ToastKind::Info, "Meeting moved to the “deleted” folder.");
            }
            Err(e) => self.toast(ToastKind::Error, format!("Couldn't delete: {e}")),
        }
    }

    /// Polls for calls (Zoom) every few seconds and offers to take notes.
    fn watch_for_calls(self) {
        let mut in_call = false;
        loop {
            std::thread::sleep(Duration::from_secs(6));
            if !self.settings.lock().detect_meetings {
                in_call = false;
                continue;
            }
            let call = detect::active_call();
            match (in_call, call) {
                (false, Some(app)) => {
                    in_call = true;
                    let recording = self.shared.lock().live.is_some();
                    if !recording {
                        self.shared.lock().detected_call = Some(app.to_string());
                        output::notify(
                            "Utter",
                            &format!("{app} call started. Open Utter to take notes."),
                        );
                        self.toast(
                            ToastKind::Info,
                            format!("{app} call detected. Start notes from Meetings."),
                        );
                    }
                }
                (true, None) => {
                    in_call = false;
                    let recording = {
                        let mut s = self.shared.lock();
                        s.detected_call = None;
                        s.live.is_some()
                    };
                    if recording {
                        output::notify(
                            "Utter",
                            "Your call ended. Stop the recording when you're done.",
                        );
                        self.toast(
                            ToastKind::Info,
                            "Call ended. Stop the recording when you're done.",
                        );
                    }
                }
                _ => {}
            }
            self.ctx.request_repaint();
        }
    }

    // -- downloads ------------------------------------------------------------

    fn download(&self, url: String, file: String) {
        if self
            .shared
            .lock()
            .downloads
            .get(&file)
            .map(|d| d.error.is_none())
            .unwrap_or(false)
        {
            return; // already downloading
        }
        self.shared
            .lock()
            .downloads
            .insert(file.clone(), DownloadState::default());
        let token = self.settings.lock().keys.huggingface.clone();

        let result = models::download(&url, &file, &token, |progress, bytes| {
            if let Some(d) = self.shared.lock().downloads.get_mut(&file) {
                d.progress = progress;
                d.bytes = bytes;
            }
            self.ctx.request_repaint();
        });

        match result {
            Ok(()) => {
                self.shared.lock().downloads.remove(&file);
                self.toast(ToastKind::Success, format!("{file} is ready."));
                // If it's the selected model, load it now so the first dictation is instant.
                let s = self.settings.lock().clone();
                if s.warm_up && s.stt_provider == SttProvider::Local && s.stt_model == file {
                    transcribe::preload_local(&file);
                }
            }
            Err(e) => {
                if let Some(d) = self.shared.lock().downloads.get_mut(&file) {
                    d.error = Some(e.clone());
                }
                self.toast(ToastKind::Error, e);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Meeting audio tracks
// ---------------------------------------------------------------------------

struct Job {
    speaker: String,
    offset: f32,
    samples: Vec<f32>,
}

/// One audio source in a meeting (your mic, or the computer's audio).
struct Track {
    rec: Recorder,
    speaker: &'static str,
    resampler: Resampler,
    pending: Vec<f32>,
    /// Seconds of audio already sent off for transcription.
    offset: f32,
    wav: Option<WavFile>,
}

impl Track {
    fn new(rec: Recorder, speaker: &'static str, wav_path: Option<std::path::PathBuf>) -> Self {
        let resampler = Resampler::new(rec.sample_rate(), audio::TARGET_RATE);
        let wav = wav_path.and_then(|p| WavFile::create(&p).ok());
        Self {
            rec,
            speaker,
            resampler,
            pending: Vec::new(),
            offset: 0.0,
            wav,
        }
    }

    fn recorded_secs(&self) -> f32 {
        self.offset + audio::duration_secs(&self.pending)
    }

    /// Pulls new audio in; returns a slice to transcribe once enough has built up.
    fn pump(&mut self, paused: bool, chunk_len: usize) -> Option<Job> {
        let raw = self.rec.drain_raw();
        if paused {
            return None; // drop audio recorded while paused
        }
        let fresh = self.resampler.process(&raw);
        if let Some(w) = self.wav.as_mut() {
            w.write(&fresh);
        }
        self.pending.extend_from_slice(&fresh);
        if self.pending.len() < chunk_len {
            return None;
        }
        let cut = quiet_cut_point(&self.pending, chunk_len);
        let rest = self.pending.split_off(cut);
        let samples = std::mem::replace(&mut self.pending, rest);
        let job = Job {
            speaker: self.speaker.to_string(),
            offset: self.offset,
            samples,
        };
        self.offset += cut as f32 / audio::TARGET_RATE as f32;
        Some(job)
    }

    /// Stops the source and returns the last slice.
    fn finish(mut self) -> Vec<Job> {
        let tail = self.rec.stop();
        if let Some(w) = self.wav.as_mut() {
            w.write(&tail);
        }
        if let Some(w) = self.wav.take() {
            w.finish();
        }
        self.pending.extend_from_slice(&tail);
        if self.pending.is_empty() {
            return Vec::new();
        }
        vec![Job {
            speaker: self.speaker.to_string(),
            offset: self.offset,
            samples: std::mem::take(&mut self.pending),
        }]
    }
}

fn transcribe_job(
    settings: &Settings,
    mut samples: Vec<f32>,
    offset: f32,
    speaker: &str,
) -> Result<Vec<Segment>, String> {
    audio::normalize(&mut samples);
    let t = transcribe::transcribe(settings, &samples)?;
    Ok(t.segments
        .into_iter()
        .map(|mut s| {
            s.start += offset;
            s.end += offset;
            s.speaker = speaker.to_string();
            s
        })
        .collect())
}

/// Finds a good place to cut a long recording: the quietest 200 ms in the
/// 5 seconds before `target`, so we don't slice a word in half.
fn quiet_cut_point(samples: &[f32], target: usize) -> usize {
    let target = target.min(samples.len());
    let window = (audio::TARGET_RATE as usize) / 5; // 200 ms
    let search = (audio::TARGET_RATE as usize) * 5; // 5 s
    let begin = target.saturating_sub(search);
    if target < window * 2 {
        return target;
    }
    let mut best = target;
    let mut best_energy = f32::MAX;
    let mut pos = begin;
    while pos + window <= target {
        let e: f32 = samples[pos..pos + window].iter().map(|s| s * s).sum();
        if e < best_energy {
            best_energy = e;
            best = pos + window / 2;
        }
        pos += window / 2;
    }
    best.max(1)
}

#[cfg(test)]
mod tests {
    use super::quiet_cut_point;

    #[test]
    fn cuts_in_the_quiet_part() {
        let rate = 16_000;
        let mut s = vec![0.5f32; rate * 30];
        for x in &mut s[rate * 22..rate * 23] {
            *x = 0.0;
        }
        let cut = quiet_cut_point(&s, rate * 25);
        assert!(cut >= rate * 22 && cut <= rate * 23, "cut at {cut}");
    }
}
