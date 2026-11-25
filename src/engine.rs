//! The engine: everything that happens off the UI thread.
//!
//! The UI, the global shortcuts and the tray menu send `Cmd`s down a channel.
//! The engine thread reacts (starting/stopping the microphone) and hands slow
//! work (transcription, AI calls, downloads) to short-lived worker threads.
//! Everything the UI draws lives in `Shared`, behind one mutex.

use crate::audio::{self, Level, Recorder, Resampler, Source, WavFile};
use crate::config::{HotkeyMode, OutputMode, Settings, SttProvider, WritingStyle};
use crate::hotkey::Action;
use crate::live::{self, PhraseCutter};
use crate::llm::{self, ChatMsg};
use crate::output::{self, Cue};
use crate::storage::{self, Dictation, Meeting};
use crate::transcribe::{self, Segment};
use crate::{app_context, calendar, detect, models, speakers, textproc};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Called whenever `Shared` changes, so the UI can refresh.
pub type Notify = Arc<dyn Fn() + Send + Sync>;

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
    /// Files a meeting in a folder ("" takes it out).
    SetFolder(String, String),
    DeleteMeeting(String),
    SetMyNotes(String, String),
    SetTemplate(String, String),
    AskMeeting(String, String),
    ClearChat(String),
    /// A question across meetings, and the folder to keep to ("" = all).
    AskAll(String, String),
    /// Change one line of a meeting's notes in place, or add one after it.
    EditNoteLine {
        id: String,
        /// Your own notes rather than the AI's.
        mine: bool,
        line: usize,
        text: String,
        insert: bool,
    },
    /// Meeting, speaker label as recorded ("Them"), and the name to show.
    RenameSpeaker(String, String, String),
    /// Your edit of a meeting's AI notes.
    SetNotes(String, String),
    /// Tick or untick the task on a line of a meeting's AI notes.
    ToggleTask(String, usize),
    ClearAllChat,
    DismissDetectedCall,

    Download {
        url: String,
        file: String,
    },
    /// Delete these dictations from History.
    DeleteDictations(Vec<i64>),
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
    /// Questions asked across all meetings, and the answers.
    pub all_chat: Vec<ChatMsg>,
    pub asking_all: bool,
    /// e.g. Some("Zoom") while a call is detected and no meeting is recording.
    pub detected_call: Option<String>,
    /// A calendar event that's starting, while no meeting is recording.
    pub starting_event: Option<String>,
    /// Today's and the coming week's events, from your calendar link.
    pub calendar: Vec<calendar::Event>,
    pub calendar_error: Option<String>,
    pub downloads: BTreeMap<String, DownloadState>,
    pub toasts: Vec<Toast>,
}

pub struct Engine {
    pub tx: Sender<Cmd>,
    pub shared: Arc<Mutex<Shared>>,
    pub settings: Arc<Mutex<Settings>>,
}

impl Engine {
    pub fn start(notify: Notify, settings: Arc<Mutex<Settings>>) -> Self {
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
            all_chat: Vec::new(),
            asking_all: false,
            detected_call: None,
            starting_event: None,
            calendar: Vec::new(),
            calendar_error: None,
            downloads: BTreeMap::new(),
            toasts: Vec::new(),
        }));
        {
            let mut s = shared.lock();
            s.last = s.history.first().cloned();
        }
        let (tx, rx) = crossbeam_channel::unbounded();

        let worker = Worker {
            notify,
            shared: shared.clone(),
            settings: settings.clone(),
        };
        let detector = worker.clone();
        let calendar_worker = worker.clone();
        std::thread::Builder::new()
            .name("utter-calendar".into())
            .spawn(move || calendar_worker.watch_calendar())
            .expect("couldn't start the calendar thread");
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
    notify: Notify,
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
    /// Hands-free: a double tap of the hold shortcut keeps it listening
    /// (no stop on release or on silence) until the shortcut is pressed again.
    locked: bool,
    last_voice: Instant,
    /// Filled in by a background thread a moment after recording starts.
    app: Arc<Mutex<Option<String>>>,
    /// Set when each phrase is typed as you speak.
    live: Option<LiveRun>,
}

/// The recording side of a live dictation: phrases go to a typing thread.
struct LiveRun {
    resampler: Resampler,
    cutter: PhraseCutter,
    tx: Sender<LiveMsg>,
    /// The shortcut is still held down (hold-to-talk).
    holding: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    /// The typing thread is waiting for work, so it can take a partial look.
    idle: Arc<AtomicBool>,
    /// How much of the current phrase (all of it, and its speech) was last
    /// sent for a look.
    sent: usize,
    sent_speech: usize,
    /// That look was taken in a gap between words, with nothing said since.
    gap_look: bool,
}

/// Work for the typing thread of a live dictation.
enum LiveMsg {
    /// The phrase so far, while you're still saying it. In a gap between
    /// words (`gap`), every word heard is typed; otherwise all but the last
    /// two, which may still change.
    Partial { audio: Vec<f32>, gap: bool },
    /// A finished phrase (you paused): the rest of its words are typed.
    /// `covered`: the last look was taken in this pause and nothing was said
    /// after it, so its words are the phrase's words (no second pass).
    Phrase { audio: Vec<f32>, covered: bool },
}

/// Speech needed before the first partial look, and new audio between looks.
const PARTIAL_MIN: usize = audio::TARGET_RATE as usize * 4 / 10;
const PARTIAL_STEP: usize = audio::TARGET_RATE as usize / 4;
/// A gap between words this long gets a look right away.
const WORD_GAP: usize = audio::TARGET_RATE as usize * 12 / 100;

impl LiveRun {
    /// Sends the phrase so far for a partial look, when the typing thread is
    /// free and there's enough new audio.
    fn look(&mut self) {
        let speech = self.cutter.speech();
        if speech > self.sent_speech {
            self.gap_look = false; // you've said more since
        }
        if !self.idle.load(Ordering::SeqCst) || speech < PARTIAL_MIN || speech <= self.sent_speech {
            return;
        }
        let pending = self.cutter.pending();
        let gap = self.cutter.quiet_run() >= WORD_GAP;
        if gap || pending.len() >= self.sent + PARTIAL_STEP {
            self.idle.store(false, Ordering::SeqCst);
            self.sent = pending.len();
            self.sent_speech = speech;
            self.gap_look = gap;
            let _ = self.tx.send(LiveMsg::Partial {
                audio: pending.to_vec(),
                gap,
            });
        }
    }

    /// Sends a finished phrase with `speech` samples of speech in it.
    fn phrase(&mut self, phrase: Vec<f32>, speech: usize) {
        // A long phrase can be cut before its end (at its quietest point):
        // then the look heard more than this phrase, and its words aren't
        // this phrase's.
        let covered = self.gap_look && speech == self.sent_speech && self.cutter.speech() == 0;
        self.sent = 0;
        self.sent_speech = 0;
        self.gap_look = false;
        let _ = self.tx.send(LiveMsg::Phrase {
            audio: phrase,
            covered,
        });
    }
}

/// Types the pieces of a live dictation one after another.
struct Typist<'a> {
    paste: bool,
    restore_clipboard: bool,
    held: &'a [enigo::Key],
    holding: &'a AtomicBool,
    /// What's just before the cursor, as far as we know: your last
    /// dictation, if it went into the same app a moment ago.
    before: Option<String>,
    typed: String,
    /// Where the current phrase began in `typed` (in characters) and whether
    /// a period was held back then, so a wrong early guess can be erased and
    /// the phrase typed again. `None` when that isn't safe.
    phrase_start: Option<(usize, bool)>,
    /// A sentence's final period, held back in case you carry on ("and...").
    held_period: bool,
    pressed_again: bool,
    /// Your clipboard, put back once the last piece is pasted.
    saved_clipboard: Option<Option<String>>,
    /// Why typing into the app failed (e.g. no Accessibility permission on
    /// macOS). From then on pieces are only collected, and the whole text
    /// is copied at the end, so the dictation isn't lost.
    blocked: Option<String>,
}

impl Typist<'_> {
    /// Types `text` after what's already there. With `hold`, its final
    /// period waits for the next piece.
    /// Notes that a new phrase starts here.
    fn mark_phrase_start(&mut self) {
        self.phrase_start = Some((self.typed.chars().count(), self.held_period));
    }

    /// Erases what was typed for the current phrase (its words typed early
    /// were wrong), so it can be typed again. Returns whether it did.
    fn erase_phrase(&mut self) -> bool {
        let Some((start, held)) = self.phrase_start else {
            return false;
        };
        let count = self.typed.chars().count().saturating_sub(start);
        if self.blocked.is_none() {
            let holding = self.holding;
            match output::erase_live(count, self.held, || holding.load(Ordering::SeqCst)) {
                Ok(again) => self.pressed_again |= again,
                Err(e) => {
                    self.blocked = Some(e);
                    return false;
                }
            }
        }
        self.typed = self.typed.chars().take(start).collect();
        self.held_period = held;
        true
    }

    fn put(&mut self, text: &str, hold: bool) -> Result<(), String> {
        let (mut text, period) = if hold {
            live::hold_period(text)
        } else {
            (text.trim_end_matches([' ', '\t']).to_string(), false)
        };
        let mut piece = String::new();
        if self.held_period && !live::continues(&text) {
            piece.push('.');
        }
        self.held_period = period;
        let mut context = if self.typed.is_empty() {
            self.before.clone().unwrap_or_default()
        } else {
            self.typed.clone()
        };
        context.push_str(&piece);
        // A new line starts with a capital, also across pieces.
        if context.ends_with('\n')
            && let Some(first) = text.chars().next().filter(|c| c.is_lowercase())
        {
            text = first.to_uppercase().chain(text.chars().skip(1)).collect();
        }
        piece.push_str(&live::join_piece(&context, &text));
        // Spaces alone are nothing to type; a line break is.
        if piece.trim_matches([' ', '\t']).is_empty() {
            return Ok(());
        }
        if self.blocked.is_some() {
            self.typed.push_str(&piece);
            return Ok(());
        }
        if self.paste && self.restore_clipboard && self.saved_clipboard.is_none() {
            self.saved_clipboard = Some(output::clipboard_text());
        }
        let holding = self.holding;
        match output::deliver_live(&piece, self.paste, self.held, || {
            holding.load(Ordering::SeqCst)
        }) {
            Ok(again) => self.pressed_again |= again,
            Err(e) => self.blocked = Some(e),
        }
        self.typed.push_str(&piece);
        Ok(())
    }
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
    /// A quick tap of the hold shortcut: a second press soon after locks
    /// hands-free; otherwise it stops when this runs out.
    tap: Option<(Action, Instant)>,
}

/// How long a press counts as a tap, and how soon the second tap must come.
const TAP: Duration = Duration::from_millis(350);
const DOUBLE_TAP: Duration = Duration::from_millis(450);

impl Worker {
    fn run(self, rx: Receiver<Cmd>) {
        let mut st = State::default();
        loop {
            // Check the microphone often while recording, so phrases go out quickly.
            let wait = if st.active.is_some() { 20 } else { 120 };
            match rx.recv_timeout(Duration::from_millis(wait)) {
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
                        // Second tap of a double tap: keep listening hands-free.
                        if let Some((tapped, at)) = st.tap
                            && tapped == action
                            && at.elapsed() < DOUBLE_TAP
                        {
                            st.tap = None;
                            if let Some(a) = st.active.as_mut() {
                                a.by_hold = false;
                                a.locked = true;
                                if let Some(live) = &a.live {
                                    live.holding.store(false, Ordering::SeqCst);
                                }
                                self.toast(
                                    ToastKind::Info,
                                    "Hands-free: keep talking, press the shortcut again to finish.",
                                );
                            }
                            return;
                        }
                        let locked_here = st
                            .active
                            .as_ref()
                            .is_some_and(|a| a.kind == action && a.locked);
                        if locked_here {
                            self.finish(st);
                            return;
                        }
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
                        let tapped = st
                            .active
                            .as_ref()
                            .is_some_and(|a| a.started.elapsed() < TAP);
                        if release_stops && tapped && mode == HotkeyMode::Hold {
                            // Maybe the first half of a double tap: wait a moment.
                            st.tap = Some((action, Instant::now()));
                        } else if release_stops {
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
                    if let Some(live) = &a.live {
                        live.cancelled.store(true, Ordering::SeqCst);
                        live.holding.store(false, Ordering::SeqCst);
                    }
                    drop(a.rec.stop());
                    self.set_phase(Phase::Idle);
                    self.toast(ToastKind::Info, "Cancelled.");
                }
            }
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
                    let model = s.stt_model.clone();
                    std::thread::spawn(move || transcribe::preload_local(&model));
                }
                // Phonon: start its local server now so the first dictation
                // doesn't wait for it.
                if s.stt_provider == SttProvider::Phonon {
                    std::thread::spawn(move || {
                        let base = if s.stt_base_url.trim().is_empty() {
                            crate::config::PHONON_URL.to_string()
                        } else {
                            s.stt_base_url.clone()
                        };
                        match crate::phonon::ensure_running(&base, &s.stt_model) {
                            // One throwaway request, so the first real phrase is quick.
                            Ok(()) => drop(transcribe::transcribe(&s, &[0.0; 16_000])),
                            Err(e) => crate::output::warn(format!("Phonon: {e}")),
                        }
                    });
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
            Cmd::SetFolder(id, folder) => {
                let folder = folder.trim().to_string();
                self.update_meeting(&id, |m| m.folder = folder);
            }
            Cmd::SetMyNotes(id, notes) => self.update_meeting(&id, |m| m.my_notes = notes),
            Cmd::SetTemplate(id, t) => self.update_meeting(&id, |m| m.template = t),
            Cmd::SetNotes(id, notes) => self.update_meeting(&id, |m| {
                m.notes = Some(notes).filter(|n| !n.trim().is_empty());
                m.notes_edited = true;
            }),
            Cmd::EditNoteLine {
                id,
                mine,
                line,
                text,
                insert,
            } => self.update_meeting(&id, |m| {
                let edit = |md: &str| {
                    if insert {
                        storage::insert_line(md, line, &text)
                    } else {
                        // The field shows plain text; keep the line's bold etc.
                        let old = md.lines().nth(line).unwrap_or("");
                        let kept = storage::keep_emphasis(storage::line_parts(old).1, &text);
                        storage::set_line(md, line, &kept)
                    }
                };
                if mine {
                    m.my_notes = edit(&m.my_notes);
                } else if let Some(n) = m.notes.as_mut() {
                    *n = edit(n);
                    m.notes_edited = true;
                }
            }),
            Cmd::RenameSpeaker(id, label, name) => self.update_meeting(&id, |m| {
                let name = name.trim().to_string();
                if name.is_empty() || name == label {
                    m.speaker_names.remove(&label);
                } else {
                    m.speaker_names.insert(label, name);
                }
            }),
            Cmd::ToggleTask(id, line) => self.update_meeting(&id, |m| {
                if let Some(n) = m.notes.as_mut() {
                    *n = storage::toggle_task(n, line);
                }
            }),
            Cmd::ClearChat(id) => self.update_meeting(&id, |m| m.chat.clear()),
            Cmd::AskMeeting(id, q) => {
                let w = self.clone();
                std::thread::spawn(move || w.ask(&id, q));
            }
            Cmd::AskAll(q, folder) => {
                let w = self.clone();
                std::thread::spawn(move || w.ask_all(q, folder));
            }
            Cmd::ClearAllChat => {
                let mut s = self.shared.lock();
                if !s.asking_all {
                    s.all_chat.clear();
                }
            }
            Cmd::DeleteMeeting(id) => self.delete_meeting(&id),
            Cmd::DismissDetectedCall => {
                let mut s = self.shared.lock();
                s.detected_call = None;
                s.starting_event = None;
            }

            Cmd::Download { url, file } => {
                let w = self.clone();
                std::thread::spawn(move || w.download(url, file));
            }
            Cmd::DeleteDictations(ids) => {
                let mut s = self.shared.lock();
                s.history.retain(|d| !ids.contains(&d.id));
                if s.last.as_ref().is_some_and(|d| ids.contains(&d.id)) {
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
        (self.notify)();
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
        if let Some((_, at)) = st.tap
            && at.elapsed() >= DOUBLE_TAP
        {
            // Just a short tap, no second one: stop as usual.
            st.tap = None;
            if st.active.as_ref().is_some_and(|a| a.by_hold) {
                self.finish(st);
            }
        }
        let Some(a) = st.active.as_mut() else { return };
        if let Some(live) = a.live.as_mut() {
            let fresh = live.resampler.process(&a.rec.drain_raw());
            if let Some(phrase) = live.cutter.push(&fresh) {
                let speech = live.cutter.cut_speech();
                live.phrase(phrase, speech);
            }
            live.look();
        }
        let now = Instant::now();
        if a.rec.level().get() > VOICE_LEVEL {
            a.last_voice = now;
        }
        let elapsed = a.started.elapsed().as_secs_f32();
        let too_long = elapsed > max as f32;
        let went_quiet = !a.by_hold
            && !a.locked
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
        (self.notify)();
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
        (self.notify)();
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
        (self.notify)();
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
                "Voice commands need an AI provider. Add a key in Settings → API keys, or use Ollama.",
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
                let live = (kind == Action::Dictate
                    && settings.live_typing
                    && settings.output != OutputMode::CopyOnly)
                    .then(|| self.start_live(&rec, by_hold, app.clone()));
                st.active = Some(Active {
                    rec,
                    kind,
                    started: Instant::now(),
                    by_hold,
                    locked: false,
                    last_voice: Instant::now(),
                    app,
                    live,
                });
                (self.notify)();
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
        if let Some(mut live) = a.live {
            live.holding.store(false, Ordering::SeqCst);
            let fresh = live.resampler.process(&a.rec.stop_raw());
            if let Some(phrase) = live.cutter.push(&fresh) {
                let speech = live.cutter.cut_speech();
                live.phrase(phrase, speech);
            }
            let speech = live.cutter.speech();
            let rest = std::mem::take(&mut live.cutter).finish();
            if !rest.is_empty() {
                live.phrase(rest, speech);
            }
            self.sound(Cue::Stop);
            self.set_phase(Phase::Transcribing);
            return; // the typing thread ends once it has typed the last phrase
        }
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
        let (text, used) = self.shape_text(&settings, &raw, app.as_deref());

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

    /// Starts the thread that transcribes and types each phrase as it comes.
    fn start_live(
        &self,
        rec: &Recorder,
        by_hold: bool,
        app: Arc<Mutex<Option<String>>>,
    ) -> LiveRun {
        let (tx, rx) = crossbeam_channel::unbounded::<LiveMsg>();
        let holding = Arc::new(AtomicBool::new(by_hold));
        let cancelled = Arc::new(AtomicBool::new(false));
        let idle = Arc::new(AtomicBool::new(true));
        let w = self.clone();
        let (h, c, i) = (holding.clone(), cancelled.clone(), idle.clone());
        std::thread::spawn(move || w.type_phrases(rx, app, h, c, i));
        LiveRun {
            resampler: Resampler::new(rec.sample_rate(), audio::TARGET_RATE),
            cutter: PhraseCutter::default(),
            tx,
            holding,
            cancelled,
            idle,
            sent: 0,
            sent_speech: 0,
            gap_look: false,
        }
    }

    /// The typing side of a live dictation. Runs until the recording stops
    /// and the last phrase is typed, then saves the whole thing to history.
    fn type_phrases(
        &self,
        rx: Receiver<LiveMsg>,
        app: Arc<Mutex<Option<String>>>,
        holding: Arc<AtomicBool>,
        cancelled: Arc<AtomicBool>,
        idle: Arc<AtomicBool>,
    ) {
        let settings = self.settings.lock().clone();
        let held = output::hotkey_modifiers(&settings.hotkey);
        // UTTER_TIMING=1 logs when each piece is typed and what it took.
        let timing = std::env::var_os("UTTER_TIMING").is_some();
        let started = Instant::now();
        let mut typist = Typist {
            paste: settings.output == OutputMode::Paste,
            restore_clipboard: settings.restore_clipboard,
            held: &held,
            holding: &holding,
            before: None,
            typed: String::new(),
            phrase_start: Some((0, false)),
            held_period: false,
            pressed_again: false,
            saved_clipboard: None,
            blocked: None,
        };
        let mut raw_all = String::new();
        let mut secs = 0.0;
        let mut used = WritingStyle::Verbatim;
        let mut failed = false;
        // The current phrase's latest partial look (its words, its text, and
        // whether it was taken in a gap), and its words typed so far.
        let mut look: Vec<String> = Vec::new();
        let mut look_text = String::new();
        let mut look_gap = false;
        let mut done: Vec<String> = Vec::new();
        // A message already taken from the channel while checking for the end.
        let mut next: Option<LiveMsg> = None;
        loop {
            let msg = match next.take() {
                Some(m) => m,
                None => {
                    idle.store(true, Ordering::SeqCst);
                    match rx.recv() {
                        Ok(m) => m,
                        Err(_) => break,
                    }
                }
            };
            if cancelled.load(Ordering::SeqCst) {
                continue;
            }
            let t0 = Instant::now();
            let (partial, gap, covered, mut samples) = match msg {
                LiveMsg::Partial { audio, gap } => (true, gap, false, audio),
                LiveMsg::Phrase { audio, covered } => (false, false, covered, audio),
            };
            let len = audio::duration_secs(&samples);
            let app_name = app.lock().clone();
            if typist.before.is_none() {
                typist.before = Some(self.recent_text(app_name.as_deref()));
            }
            // With AI polish for this app, it needs whole phrases.
            let polish = settings.style_for_app(app_name.as_deref()) != WritingStyle::Verbatim
                && settings.llm_ready();
            if partial && polish {
                continue;
            }
            // Without an AI service, a non-Verbatim tone means the on-device clean-up.
            let local_clean = settings.style_for_app(app_name.as_deref()) != WritingStyle::Verbatim
                && !settings.llm_ready();
            // For a finished phrase: its words already typed from partial
            // looks, and the last look's text if it heard the whole phrase.
            let (mut typed_words, heard) = if partial {
                (Vec::new(), None)
            } else {
                secs += len;
                look.clear();
                let text = std::mem::take(&mut look_text);
                let gap = std::mem::take(&mut look_gap);
                let heard = (covered && gap && !text.is_empty()).then_some(text);
                (std::mem::take(&mut done), heard)
            };
            if heard.is_none() && (len < MIN_DICTATION_SECS || audio::is_silent(&samples)) {
                // Words typed early belong to what comes next.
                done = typed_words;
                continue;
            }
            audio::normalize(&mut samples);
            let result = match heard {
                Some(text) => Ok(text),
                None => transcribe::transcribe(&settings, &samples).map(|t| t.text),
            };
            let raw = match result {
                Ok(text) if partial => text.trim().to_string(),
                Ok(text) => live::drop_repeat(&live::collapse_loops(text.trim())),
                Err(e) => {
                    if !failed {
                        self.sound(Cue::Error);
                        self.toast(ToastKind::Error, e);
                    }
                    failed = true;
                    done = typed_words;
                    continue;
                }
            };
            if !partial {
                // Words typed early past this phrase's end are the next
                // phrase's: keep them as typed, so they aren't typed again.
                let (mine, next) = live::split_typed(&raw, std::mem::take(&mut typed_words));
                typed_words = mine;
                done = next;
            }
            // Later words are typed already: this phrase's last bit (its
            // period) can't go back in before them.
            let mut passed = !partial && !done.is_empty();
            if cancelled.load(Ordering::SeqCst) {
                continue;
            }
            let t1 = Instant::now();

            if partial {
                if live::is_noise_tag(&raw) || live::implausible(&raw, len) {
                    continue;
                }
                let words: Vec<String> = raw
                    .split_whitespace()
                    .filter(|w| !live::is_junk_word(w))
                    .map(str::to_string)
                    .collect();
                // Words Whisper marked as cut off aren't typed yet.
                let whole = words.len()
                    - words
                        .iter()
                        .rev()
                        .take_while(|w| live::unfinished(w))
                        .count();
                // In a gap between words, all of them are safe to type.
                // Otherwise the last two may still change (unless the
                // previous look heard them the same way).
                let safe = if gap {
                    whole
                } else {
                    live::agreed(&look, &words).max(whole.saturating_sub(2))
                }
                .min(whole);
                look = words;
                look_text = raw.clone();
                look_gap = gap;
                let agree = safe;
                let start = live::typed_through(&look, &done);
                if agree <= start {
                    continue;
                }
                let mut new: Vec<String> = look[start..agree].to_vec();
                if agree == look.len()
                    && let Some(w) = new.last_mut()
                {
                    // The audio may stop mid-sentence: its punctuation can wait.
                    *w = w
                        .trim_end_matches(['.', ',', '?', '!', ';', ':'])
                        .to_string();
                }
                let count = new.len();
                let mut text = new.join(" ");
                if local_clean {
                    text = textproc::drop_fillers(&text);
                }
                if settings.voice_commands {
                    text = textproc::apply_voice_commands_live(&text);
                }
                let text = textproc::expand_snippets(&text, &settings.snippets);
                if let Err(e) = typist.put(&text, false) {
                    self.toast(ToastKind::Error, e);
                    break;
                }
                done.extend(new);
                if timing {
                    output::log_error(&format!(
                        "timing: at {:.1}s typed {count} word(s) early from a {len:.1}s look{}: speech-to-text {} ms, paste {} ms",
                        started.elapsed().as_secs_f32(),
                        if gap { " (word gap)" } else { "" },
                        (t1 - t0).as_millis(),
                        t1.elapsed().as_millis()
                    ));
                }
                continue;
            }

            // A finished phrase. If the words typed early were a wrong
            // guess ("send before" for "send the"), erase them and type the
            // phrase again as it was finally heard.
            // Words already typed past this phrase (the next one's) go too:
            // the next phrase types them again from its own audio.
            if !typed_words.is_empty()
                && !live::typed_matches(&typed_words, &raw)
                && typist.erase_phrase()
            {
                done.clear();
                passed = false;
                if timing {
                    output::log_error(&format!(
                        "timing: corrected {:?} to {raw:?}",
                        typed_words.join(" ")
                    ));
                }
                typed_words.clear();
            }
            let (text, style) = if typed_words.is_empty() {
                if live::is_noise_tag(&raw) {
                    continue;
                }
                self.shape_text(&settings, &raw, app_name.as_deref())
            } else {
                let mut rest = live::rest_after(&raw, &typed_words);
                if local_clean {
                    rest = textproc::drop_fillers(&rest);
                }
                if settings.voice_commands {
                    rest = textproc::apply_voice_commands_live(&rest);
                }
                (
                    textproc::expand_snippets(&rest, &settings.snippets),
                    if local_clean {
                        WritingStyle::Clean
                    } else {
                        WritingStyle::Verbatim
                    },
                )
            };
            let text = if passed { String::new() } else { text };
            let t2 = Instant::now();
            // Once you've let go and nothing else is coming, this is the last
            // phrase: type its period now rather than in a second paste.
            let last = !holding.load(Ordering::SeqCst)
                && match rx.try_recv() {
                    Ok(more) => {
                        next = Some(more);
                        false
                    }
                    Err(TryRecvError::Disconnected) => true,
                    Err(TryRecvError::Empty) => false,
                };
            if let Err(e) = typist.put(&text, !last) {
                self.toast(ToastKind::Error, e);
                break;
            }
            // The next phrase starts here, unless some of its words are
            // already typed (then it can't be cleanly erased).
            if done.is_empty() {
                typist.mark_phrase_start();
            } else {
                typist.phrase_start = None;
            }
            if timing {
                output::log_error(&format!(
                    "timing: at {:.1}s {len:.1}s phrase done ({} word(s) were typed early{}): speech-to-text {} ms, polish {} ms, paste {} ms",
                    started.elapsed().as_secs_f32(),
                    typed_words.len(),
                    if covered {
                        ", reused the last look"
                    } else {
                        ""
                    },
                    (t1 - t0).as_millis(),
                    (t2 - t1).as_millis(),
                    t2.elapsed().as_millis()
                ));
            }
            let raw_piece = live::join_piece(&raw_all, &raw);
            raw_all.push_str(&raw_piece);
            if style != WritingStyle::Verbatim {
                used = style;
            }
        }
        // The last phrase's period, held back in case you kept talking.
        if typist.held_period && !cancelled.load(Ordering::SeqCst) && !typist.typed.is_empty() {
            typist.held_period = false;
            if typist.blocked.is_some()
                || output::deliver_live(".", typist.paste, &held, || false).is_ok()
            {
                typist.typed.push('.');
            }
        }
        // Couldn't type into the app: copy everything instead, and say why.
        if let Some(e) = typist.blocked.take() {
            typist.saved_clipboard = None;
            if !cancelled.load(Ordering::SeqCst) && !typist.typed.trim().is_empty() {
                self.sound(Cue::Error);
                match output::set_clipboard(typist.typed.trim_start()) {
                    Ok(()) => self.toast(
                        ToastKind::Error,
                        format!(
                            "{e} Your words are copied: paste them with {}.",
                            if cfg!(target_os = "macos") {
                                "⌘V"
                            } else {
                                "Ctrl+V"
                            }
                        ),
                    ),
                    Err(_) => self.toast(ToastKind::Error, e),
                }
            }
        }
        if typist.pressed_again {
            output::release_keys(&held);
        }
        if let Some(previous) = typist.saved_clipboard.take() {
            // Wait until the app has read the clipboard before putting yours back.
            std::thread::sleep(Duration::from_millis(400));
            match previous {
                Some(text) => {
                    let _ = output::set_clipboard(&text);
                }
                None => {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.clear();
                    }
                }
            }
        }
        let typed = std::mem::take(&mut typist.typed);
        if cancelled.load(Ordering::SeqCst) {
            self.idle_unless_recording();
            return;
        }
        if typed.trim().is_empty() {
            self.idle_unless_recording();
            if !failed {
                self.toast(
                    ToastKind::Info,
                    "Didn't catch anything. Speak while the shortcut is active.",
                );
            }
            return;
        }
        let app = app.lock().clone();
        self.shared.lock().last_app = app.clone();
        self.remember(Dictation {
            id: chrono::Local::now().timestamp_millis(),
            at: storage::now_short(),
            raw: raw_all,
            text: typed,
            style: used,
            secs,
            engine: settings.stt_label(),
            app,
            command: None,
        });
    }

    /// Your last dictation's text if it went into `app` in the last 20
    /// seconds (so the next one carries on with a space), else nothing.
    fn recent_text(&self, app: Option<&str>) -> String {
        let s = self.shared.lock();
        match &s.last {
            // Only when we know it's the same app: with no app (unknown, or
            // Utter itself) a new dictation starts fresh, with no joining space.
            Some(last)
                if app.is_some()
                    && last.app.as_deref() == app
                    && chrono::Local::now().timestamp_millis() - last.id < 20_000 =>
            {
                last.text.clone()
            }
            _ => String::new(),
        }
    }

    /// Spoken edits, snippets and AI polish for one piece of dictated text.
    fn shape_text(
        &self,
        settings: &Settings,
        raw: &str,
        app: Option<&str>,
    ) -> (String, WritingStyle) {
        let mut text = raw.to_string();
        if settings.voice_commands {
            text = textproc::apply_voice_commands(&text);
        }
        let mut used = WritingStyle::Verbatim;
        if let Some(expansion) = textproc::whole_snippet(&text, &settings.snippets) {
            text = expansion.to_string();
        } else {
            let style = settings.style_for_app(app);
            if style != WritingStyle::Verbatim {
                if settings.llm_ready() {
                    self.phase_unless_recording(Phase::Polishing);
                    match llm::polish(settings, &text, style, app) {
                        Ok(t) if !t.trim().is_empty() => {
                            text = t;
                            used = style;
                        }
                        Ok(_) => {}
                        Err(e) => self.toast(ToastKind::Error, format!("AI polish skipped: {e}")),
                    }
                } else {
                    // No AI service: the basic clean-up runs on this computer.
                    text = textproc::clean_up(&text);
                    used = WritingStyle::Clean;
                }
            }
            text = textproc::expand_snippets(&text, &settings.snippets);
        }
        (text, used)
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
        // The calendar event this is: the one on now (if no title was
        // typed), or the nearest one with the same title.
        let now = chrono::Local::now().naive_local();
        let event = {
            let s = self.shared.lock();
            let t = title.trim();
            if t.is_empty() {
                s.calendar.iter().find(|e| e.is_current(now)).cloned()
            } else {
                s.calendar
                    .iter()
                    .filter(|e| e.title == t)
                    .min_by_key(|e| (e.start - now).num_minutes().abs())
                    .cloned()
            }
        };
        let (title, attendees) = match event {
            Some(e) if title.trim().is_empty() => (e.title, e.attendees),
            Some(e) => (title, e.attendees),
            None => (title, Vec::new()),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let pause = Arc::new(AtomicBool::new(false));
        let my_notes = Arc::new(Mutex::new(String::new()));
        let w = self.clone();
        let (s2, p2, n2) = (stop.clone(), pause.clone(), my_notes.clone());
        let handle = std::thread::spawn(move || w.record_meeting(title, attendees, s2, p2, n2));
        st.meeting = Some(MeetingRun {
            stop,
            pause,
            my_notes,
            handle,
        });
        let mut s = self.shared.lock();
        s.detected_call = None;
        s.starting_event = None;
    }

    fn record_meeting(
        &self,
        title: String,
        attendees: Vec<String>,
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
        (self.notify)();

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
                (tw.notify)();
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
            (self.notify)();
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
        (self.notify)();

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
        let mut meeting = Meeting {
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
            attendees,
            folder: String::new(),
            speaker_names: Default::default(),
            notes_edited: false,
        };
        // Tell the other people apart by voice ("Them" becomes Speaker 1, 2…).
        if meeting.has_system_audio && speakers::available() {
            let path = meeting.system_audio_path();
            if let Err(e) = speakers::label_meeting(&mut meeting.segments, &path) {
                eprintln!("speakers: {e}");
            }
        }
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
        (self.notify)();
    }

    fn generate_notes(&self, id: &str) {
        let Some(m) = self.meeting(id) else { return };
        if !self.shared.lock().meeting_jobs.insert(id.to_string()) {
            return; // already working on it
        }
        (self.notify)();
        let settings = self.settings.lock().clone();
        let template = if m.template.is_empty() {
            settings.meeting_template.clone()
        } else {
            m.template.clone()
        };
        let result = llm::meeting_notes(
            &settings,
            &m.title_with_people(),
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
                    mm.notes_edited = false;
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
        (self.notify)();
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
            &m.title_with_people(),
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

    fn ask_all(&self, question: String, folder: String) {
        let question = question.trim().to_string();
        if question.is_empty() {
            return;
        }
        let (history, material) = {
            let mut s = self.shared.lock();
            if s.asking_all {
                return;
            }
            s.asking_all = true;
            s.all_chat.push(ChatMsg {
                role: "user".into(),
                text: question.clone(),
            });
            // Pick by everything asked so far, so follow-ups keep context.
            let asked: Vec<&str> = s
                .all_chat
                .iter()
                .filter(|m| m.role == "user")
                .map(|m| m.text.as_str())
                .collect();
            let in_folder: Vec<storage::Meeting>;
            let meetings = if folder.is_empty() {
                &s.meetings
            } else {
                in_folder = s
                    .meetings
                    .iter()
                    .filter(|m| m.folder == folder)
                    .cloned()
                    .collect();
                &in_folder
            };
            let material = storage::context_for_question(meetings, &asked.join(" "), 60_000);
            (s.all_chat.clone(), material)
        };
        (self.notify)();
        let settings = self.settings.lock().clone();
        let result = if material.trim().is_empty() {
            Ok("You don't have any meetings yet. Record one and ask again.".to_string())
        } else {
            llm::ask_all(&settings, &material, &history)
        };
        let error = {
            let mut s = self.shared.lock();
            s.asking_all = false;
            match result {
                Ok(answer) => {
                    s.all_chat.push(ChatMsg {
                        role: "assistant".into(),
                        text: answer,
                    });
                    None
                }
                Err(e) => {
                    s.all_chat.pop();
                    Some(e)
                }
            }
        };
        if let Some(e) = error {
            self.toast(ToastKind::Error, e);
        }
        (self.notify)();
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
        (self.notify)();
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
            if m.has_system_audio
                && speakers::available()
                && let Err(e) = speakers::label_meeting(&mut segments, &m.system_audio_path())
            {
                eprintln!("speakers: {e}");
            }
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

    /// Keeps your calendar fresh (every 5 minutes, or when the link
    /// changes) and offers to take notes as each meeting starts.
    fn watch_calendar(self) {
        let mut last_url = String::new();
        let mut fetched: Option<Instant> = None;
        let mut offered: HashSet<String> = HashSet::new();
        loop {
            let (url, offer) = {
                let s = self.settings.lock();
                (s.calendar_url.trim().to_string(), s.detect_meetings)
            };
            if url.is_empty() {
                if !last_url.is_empty() {
                    let mut s = self.shared.lock();
                    s.calendar.clear();
                    s.calendar_error = None;
                    s.starting_event = None;
                    drop(s);
                    last_url.clear();
                    (self.notify)();
                }
                std::thread::sleep(Duration::from_secs(3));
                continue;
            }
            if url != last_url || fetched.is_none_or(|t| t.elapsed() > Duration::from_secs(300)) {
                if url != last_url {
                    // Wait for typing to settle before fetching a new link.
                    std::thread::sleep(Duration::from_secs(2));
                    if self.settings.lock().calendar_url.trim() != url {
                        continue;
                    }
                }
                let now = chrono::Local::now().naive_local();
                let result = calendar::fetch(
                    &url,
                    now - chrono::Duration::hours(12),
                    now + chrono::Duration::days(8),
                );
                {
                    let mut s = self.shared.lock();
                    match result {
                        Ok(events) => {
                            s.calendar = events;
                            s.calendar_error = None;
                        }
                        Err(e) => s.calendar_error = Some(e),
                    }
                }
                last_url = url;
                fetched = Some(Instant::now());
                (self.notify)();
            }
            {
                // An offer nobody took goes away 10 minutes in.
                let now = chrono::Local::now().naive_local();
                let mut s = self.shared.lock();
                let stale = s.starting_event.as_ref().is_some_and(|t| {
                    !s.calendar
                        .iter()
                        .any(|e| &e.title == t && now < e.start + chrono::Duration::minutes(10))
                });
                if stale {
                    s.starting_event = None;
                    drop(s);
                    (self.notify)();
                }
            }
            if offer {
                let now = chrono::Local::now().naive_local();
                let starting = {
                    let s = self.shared.lock();
                    if s.live.is_some() {
                        None
                    } else {
                        s.calendar
                            .iter()
                            .find(|e| {
                                now >= e.start - chrono::Duration::minutes(1)
                                    && now < e.start + chrono::Duration::minutes(5)
                            })
                            .cloned()
                    }
                };
                if let Some(e) = starting
                    && offered.insert(format!("{}|{}", e.title, e.start))
                {
                    self.shared.lock().starting_event = Some(e.title.clone());
                    output::notify(
                        "Utter",
                        &format!("“{}” is starting. Open Utter to take notes.", e.title),
                    );
                    (self.notify)();
                }
            }
            std::thread::sleep(Duration::from_secs(20));
        }
    }

    /// Polls for calls (Zoom, Teams, browser calls…) every few seconds and offers to take notes.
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
                            &format!("Looks like a {app} call started. Open Utter to take notes."),
                        );
                        self.toast(
                            ToastKind::Info,
                            format!("Looks like a {app} call. Start notes from Meetings."),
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
            (self.notify)();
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
            (self.notify)();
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
pub(crate) fn quiet_cut_point(samples: &[f32], target: usize) -> usize {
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
