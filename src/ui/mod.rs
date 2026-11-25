//! The window, built with Slint (the layout lives in `ui/*.slint`).
//!
//! How it fits together:
//! - `Prefs` (a Slint global) mirrors the saved `Settings`. Widgets edit it and
//!   call `Prefs.changed()`; we read it back, apply side effects and save.
//! - `AppState` (another global) holds what we show. A timer copies the
//!   engine's `Shared` state into it: cheap status every tick, and the lists
//!   only when the engine says something changed.
//! - The tray icon and the floating "listening" pill are separate Slint
//!   components (`UtterTray`, `Overlay`).

slint::include_modules!();

mod dictate;
mod history;
mod markdown;
mod meetings;
mod models_page;
#[cfg(target_os = "macos")]
mod reopen;
mod settings_page;

use crate::config::{HotkeyMode, LlmProvider, OutputMode, Settings, SttProvider, WritingStyle};
use crate::engine::{self, Cmd, Engine, Phase, ToastKind};
use crate::hotkey::{self, Action, Hotkeys};
use crate::{autostart, templates, transcribe};
use parking_lot::Mutex;
use slint::winit_030::{WinitWindowAccessor, winit};
use slint::{CloseRequestResponse, ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

thread_local! {
    /// Set while the overlay window is being created, so the winit hook
    /// below can give that one window its special attributes.
    static CREATING_OVERLAY: Cell<bool> = const { Cell::new(false) };
}

/// Window attributes for the floating pill: no frame, always on top, never
/// takes focus from the app you're dictating into, and no taskbar button.
fn overlay_attributes(attrs: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    let attrs = attrs
        .with_active(false)
        .with_decorations(false)
        .with_resizable(false)
        .with_transparent(true)
        .with_window_level(winit::window::WindowLevel::AlwaysOnTop);
    #[cfg(target_os = "windows")]
    let attrs = {
        use winit::platform::windows::WindowAttributesExtWindows;
        attrs.with_skip_taskbar(true)
    };
    attrs
}

/// The main window: a light title bar that blends into the app.
fn main_attributes(attrs: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    let attrs = attrs.with_theme(Some(winit::window::Theme::Light));
    #[cfg(target_os = "windows")]
    let attrs = {
        use winit::platform::windows::{Color, WindowAttributesExtWindows};
        attrs
            .with_title_background_color(Some(Color::from_rgb(247, 244, 238)))
            .with_title_text_color(Color::from_rgb(43, 39, 34))
            .with_border_color(Some(Color::from_rgb(231, 225, 214)))
    };
    attrs
}

/// Opens the window and runs until the user quits.
pub fn run(start_hidden: bool) -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .with_winit_window_attributes_hook(|attrs| {
            if CREATING_OVERLAY.with(Cell::get) {
                overlay_attributes(attrs)
            } else {
                main_attributes(attrs)
            }
        })
        .select()?;

    let ctl = Ctl::new()?;
    ctl.state().set_is_mac(cfg!(target_os = "macos"));
    ctl.wire();
    ctl.push_prefs(&ctl.settings());
    ctl.rebuild_all();
    ctl.tick();

    let timer = slint::Timer::default();
    {
        let ctl = ctl.clone();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(50),
            move || ctl.tick(),
        );
    }

    let settings = ctl.settings();
    let hidden = start_hidden && settings.run_in_background && ctl.tray.is_some();
    if !hidden {
        ctl.app.show()?;
    }
    // The native window only exists once the event loop runs, so size it then.
    {
        let ctl = ctl.clone();
        slint::Timer::single_shot(Duration::from_millis(50), move || {
            ctl.fit_to_screen();
            ctl.apply_theme();
        });
    }
    // Picks up Windows switching between light and dark.
    let theme_timer = slint::Timer::default();
    {
        let ctl = ctl.clone();
        theme_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(2),
            move || ctl.apply_theme(),
        );
    }
    slint::run_event_loop_until_quit()?;
    ctl.remember_frame();
    let _ = ctl.overlay.hide();
    crate::phonon::stop();
    Ok(())
}

/// Everything the UI needs, shared by all the callbacks.
pub(crate) struct Ctl {
    app: AppWindow,
    overlay: Overlay,
    tray: Option<UtterTray>,
    engine: Engine,
    hotkeys: RefCell<Hotkeys>,
    /// Set by the engine whenever `Shared` changes.
    dirty: Arc<AtomicBool>,
    st: RefCell<UiState>,
}

#[derive(Default)]
struct UiState {
    /// Microphone names; the combo box shows "System default" first.
    devices: Vec<String>,
    /// Language codes in the order the combo box shows them.
    language_codes: Vec<String>,
    hotkey_feedback: HashMap<Action, (bool, String)>,
    custom_error: Option<String>,
    /// What the overlay currently shows (None = hidden).
    overlay_phase: Option<Phase>,
    last_page: Option<Page>,
    /// The chat last shown (meeting id + message texts).
    chat_key: Vec<SharedString>,
    /// The same for the chat across all meetings.
    all_chat_key: Vec<SharedString>,
    /// Dictations ticked in History, for copying or deleting together.
    history_selected: std::collections::HashSet<i64>,
    /// To-dos ticked off on the start page; they stay listed (struck out, so
    /// a wrong tick can be undone) until you open a meeting.
    todos_done: std::collections::HashSet<(String, i32)>,
    lists: Lists,
}

/// The last value pushed for each list, so we only replace a model (which
/// rebuilds its rows and drops keyboard focus) when its content changed.
#[derive(Default)]
struct Lists {
    toasts: Cached<Toast>,
    stats: Cached<Stat>,
    history: Cached<DictationRow>,
    history_chips: Cached<SharedString>,
    meetings: Cached<MeetingRow>,
    events: Cached<EventRow>,
    todos: Cached<TodoRow>,
    folders: Cached<SharedString>,
    live_segments: Cached<SegmentRow>,
    notes: Cached<MdLine>,
    my_notes: Cached<MdLine>,
    transcript: Cached<SegmentRow>,
    catalog: Cached<ModelRow>,
    custom_models: Cached<ModelRow>,
    stt_suggestions: Cached<SharedString>,
    llm_suggestions: Cached<SharedString>,
    shortcuts: Cached<ShortcutRow>,
    rules: Cached<RuleRow>,
    snippets: Cached<SnippetRow>,
    mics: Cached<SharedString>,
}

pub(crate) struct Cached<T>(Option<Vec<T>>);

impl<T> Default for Cached<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: Clone + PartialEq + 'static> Cached<T> {
    /// Calls `apply` with a fresh model only if `new` differs from last time.
    fn set(&mut self, new: Vec<T>, apply: impl FnOnce(ModelRc<T>)) {
        if self.0.as_ref() != Some(&new) {
            apply(model(new.clone()));
            self.0 = Some(new);
        }
    }

    /// Record a change the UI already shows (e.g. text typed into a row),
    /// so the next refresh doesn't rebuild the rows under the cursor.
    fn patch(&mut self, f: impl FnOnce(&mut Vec<T>)) {
        if let Some(v) = self.0.as_mut() {
            f(v);
        }
    }
}

pub(crate) fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

pub(crate) fn strings<S: Into<SharedString>>(
    items: impl IntoIterator<Item = S>,
) -> Vec<SharedString> {
    items.into_iter().map(Into::into).collect()
}

impl Ctl {
    fn new() -> Result<Rc<Self>, slint::PlatformError> {
        let settings = Settings::load();
        let shortcuts = [
            (Action::Dictate, settings.hotkey.clone()),
            (Action::Command, settings.command_hotkey.clone()),
            (Action::PasteLast, settings.paste_last_hotkey.clone()),
        ];
        if settings.launch_at_login {
            // Re-point it at this copy of the app, in case it moved.
            let _ = autostart::set(true);
        }
        let settings = Arc::new(Mutex::new(settings));

        let dirty = Arc::new(AtomicBool::new(true));
        let notify: engine::Notify = {
            let dirty = dirty.clone();
            Arc::new(move || dirty.store(true, Ordering::Relaxed))
        };
        let engine = Engine::start(notify, settings);

        let app = AppWindow::new()?;
        // Make sure the main window exists before the overlay flag is set.
        let _ = app.window().scale_factor();

        // Global shortcuts: main thread, once the event loop exists (macOS).
        let mut hotkeys = Hotkeys::new(engine.tx.clone());
        let mut hotkey_feedback = HashMap::new();
        for (action, text) in shortcuts {
            if let Err(e) = hotkeys.apply(action, &text) {
                hotkey_feedback.insert(action, (false, e));
            }
        }

        CREATING_OVERLAY.with(|c| c.set(true));
        let overlay = Overlay::new();
        let overlay = overlay.inspect(|o| {
            // Creates the window (and runs the attributes hook) right now.
            let _ = o.window().scale_factor();
        });
        CREATING_OVERLAY.with(|c| c.set(false));
        let overlay = overlay?;

        let tray = match UtterTray::new() {
            Ok(t) => Some(t),
            Err(e) => {
                crate::output::warn(format!("No tray icon: {e}"));
                None
            }
        };

        let st = UiState {
            devices: crate::audio::input_device_names(),
            hotkey_feedback,
            ..Default::default()
        };

        Ok(Rc::new(Self {
            app,
            overlay,
            tray,
            engine,
            hotkeys: RefCell::new(hotkeys),
            dirty,
            st: RefCell::new(st),
        }))
    }

    fn state(&self) -> AppState<'_> {
        self.app.global::<AppState>()
    }

    fn prefs(&self) -> Prefs<'_> {
        self.app.global::<Prefs>()
    }

    pub(crate) fn settings(&self) -> Settings {
        self.engine.settings.lock().clone()
    }

    pub(crate) fn send(&self, cmd: Cmd) {
        self.engine.send(cmd);
    }

    /// Shows a toast from the UI side.
    pub(crate) fn toast(&self, kind: ToastKind, text: impl Into<String>) {
        let mut s = self.engine.shared.lock();
        s.toasts.push(engine::Toast {
            text: text.into(),
            kind,
            at: Instant::now(),
        });
        drop(s);
        self.dirty.store(true, Ordering::Relaxed);
    }

    pub(crate) fn copy(&self, text: &str) {
        match crate::output::set_clipboard(text) {
            Ok(()) => self.toast(ToastKind::Success, "Copied."),
            Err(e) => self.toast(ToastKind::Error, format!("Couldn't copy: {e}")),
        }
    }

    /// Ask for a full refresh on the next tick.
    pub(crate) fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }

    pub(crate) fn go(&self, page: Page) {
        self.state().set_page(page);
    }

    /// Light or dark, from Settings › Appearance or else Windows' app mode.
    /// Runs at start, when settings change and every couple of seconds (so
    /// "Match Windows" follows a change made while Utter is open).
    pub(crate) fn apply_theme(&self) {
        static LAST_MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(u8::MAX);
        let mode = self.settings().appearance;
        let mut dark = mode == 2;
        self.app.window().with_winit_window(|w| {
            // Only once there's a native window: the first call comes before
            // it exists, and counting that one left the title bar light.
            let changed = LAST_MODE.swap(mode, Ordering::Relaxed) != mode;
            if mode == 0 {
                // Follow the system: no forced theme, then ask what it is.
                if changed {
                    w.set_theme(None);
                }
                dark = w.theme() == Some(winit::window::Theme::Dark);
            } else if changed {
                // Also turns the title bar dark or light.
                w.set_theme(Some(if dark {
                    winit::window::Theme::Dark
                } else {
                    winit::window::Theme::Light
                }));
            }
        });
        let theme = self.app.global::<Theme>();
        if theme.get_dark() != dark {
            theme.set_dark(dark);
        }
        // The frame too (also on the first run, to match the light cream).
        static FRAME_DARK: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(u8::MAX);
        if FRAME_DARK.swap(u8::from(dark), Ordering::Relaxed) != u8::from(dark) {
            #[cfg(windows)]
            self.app
                .window()
                .with_winit_window(|w| paint_frame(w, dark));
        }
    }

    /// Puts the window back where it was last, if that's still on a screen.
    /// Otherwise sizes it to fit the screen (minus taskbar and title bar) and
    /// centres it.
    fn fit_to_screen(&self) {
        let saved = self.settings().window_frame;
        self.app.window().with_winit_window(|w| {
            if let Some([x, y, width, height]) = saved {
                let on_screen = w.available_monitors().any(|m| {
                    let (p, sz) = (m.position(), m.size());
                    let (cx, cy) = (x + width.min(200), y + 20);
                    cx >= p.x
                        && cx < p.x + sz.width as i32
                        && cy >= p.y
                        && cy < p.y + sz.height as i32
                });
                if on_screen && width > 0 && height > 0 {
                    let _ = w.request_inner_size(winit::dpi::PhysicalSize::new(
                        width as u32,
                        height as u32,
                    ));
                    w.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
                    return;
                }
            }
            let Some(m) = w.current_monitor().or_else(|| w.primary_monitor()) else {
                return;
            };
            let scale = m.scale_factor();
            let (mw, mh) = (m.size().width as f64, m.size().height as f64);
            let origin = m.position();
            let width = (1100.0 * scale).min(mw - 80.0 * scale);
            let height = (700.0 * scale).min(mh - 150.0 * scale);
            let _ = w.request_inner_size(winit::dpi::PhysicalSize::new(width, height));
            let x = origin.x as f64 + ((mw - width) / 2.0).max(0.0);
            let y = origin.y as f64 + ((mh - height - 90.0 * scale) / 2.0).max(0.0);
            w.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
        });
    }

    /// Saves where the window is, so it opens there next time.
    fn remember_frame(&self) {
        let frame = self.app.window().with_winit_window(|w| {
            if w.is_minimized() == Some(true) || w.is_visible() == Some(false) {
                return None;
            }
            let p = w.outer_position().ok()?;
            let sz = w.inner_size();
            Some([p.x, p.y, sz.width as i32, sz.height as i32])
        });
        if let Some(Some(frame)) = frame {
            self.update_settings(|s| s.window_frame = Some(frame));
        }
    }

    fn show_window(&self) {
        let _ = self.app.show();
        self.app.window().set_minimized(false);
        self.app.window().with_winit_window(|w| w.focus_window());
    }

    // -----------------------------------------------------------------------
    // Settings <-> Prefs
    // -----------------------------------------------------------------------

    /// Copies the settings into the `Prefs` global the widgets bind to.
    pub(crate) fn push_prefs(&self, s: &Settings) {
        let p = self.prefs();
        p.set_polish(s.polish);
        p.set_style(index_of(&WritingStyle::ALL, &s.style));
        p.set_hotkey_mode(match s.hotkey_mode {
            HotkeyMode::Hold => 0,
            HotkeyMode::Toggle => 1,
        });
        p.set_voice_commands(s.voice_commands);
        p.set_live_typing(s.live_typing);
        p.set_app_aware(s.app_aware);
        p.set_auto_stop(s.auto_stop_silence_secs > 0.0);
        p.set_auto_stop_secs(if s.auto_stop_silence_secs > 0.0 {
            s.auto_stop_silence_secs
        } else {
            2.5
        });
        p.set_max_minutes((s.max_dictation_secs / 60).max(1) as f32);
        p.set_warm_up(s.warm_up);

        p.set_output(match s.output {
            OutputMode::Paste => 0,
            OutputMode::Type => 1,
            OutputMode::CopyOnly => 2,
        });
        p.set_restore_clipboard(s.restore_clipboard);
        p.set_sounds(s.sounds);
        p.set_overlay(s.overlay);

        {
            let mut st = self.st.borrow_mut();
            if let Some(d) = &s.input_device
                && !st.devices.contains(d)
            {
                st.devices.push(d.clone());
            }
            let mut mics = vec![SharedString::from("System default")];
            mics.extend(st.devices.iter().map(SharedString::from));
            let state = self.state();
            st.lists.mics.set(mics, |m| state.set_mics(m));
            let mic = s
                .input_device
                .as_ref()
                .and_then(|d| st.devices.iter().position(|x| x == d))
                .map(|i| i as i32 + 1)
                .unwrap_or(0);
            p.set_mic(mic);

            if st.language_codes.is_empty() {
                st.language_codes = settings_page::LANGUAGES
                    .iter()
                    .map(|(c, _)| c.to_string())
                    .collect();
            }
            if !st.language_codes.contains(&s.language) {
                st.language_codes.push(s.language.clone());
            }
            let names: Vec<SharedString> = st
                .language_codes
                .iter()
                .map(|c| settings_page::language_name(c).into())
                .collect();
            self.state().set_languages(model(names));
            p.set_language(
                st.language_codes
                    .iter()
                    .position(|c| c == &s.language)
                    .unwrap_or(0) as i32,
            );
        }
        p.set_vocabulary(s.vocabulary.as_str().into());

        p.set_stt_provider(index_of(&SttProvider::ALL, &s.stt_provider));
        p.set_stt_model(s.stt_model.as_str().into());
        p.set_stt_base_url(s.stt_base_url.as_str().into());
        p.set_llm_provider(index_of(&LlmProvider::ALL, &s.llm_provider));
        p.set_llm_model(s.llm_model.as_str().into());
        p.set_llm_base_url(s.llm_base_url.as_str().into());

        p.set_key_openrouter(s.keys.openrouter.as_str().into());
        p.set_key_openai(s.keys.openai.as_str().into());
        p.set_key_groq(s.keys.groq.as_str().into());
        p.set_key_huggingface(s.keys.huggingface.as_str().into());
        p.set_key_custom(s.keys.custom.as_str().into());

        p.set_meeting_save_audio(s.meeting_save_audio);
        p.set_meeting_auto_notes(s.meeting_auto_notes);
        p.set_meeting_system_audio(s.meeting_system_audio);
        p.set_detect_meetings(s.detect_meetings);
        p.set_calendar_url(s.calendar_url.as_str().into());
        p.set_meeting_template(template_index(&s.meeting_template));
        p.set_custom_template(s.custom_template.as_str().into());
        p.set_chunk_secs(s.meeting_chunk_secs as f32);

        p.set_run_in_background(s.run_in_background);
        p.set_launch_at_login(s.launch_at_login);
        p.set_appearance(i32::from(s.appearance));
        p.set_onboarded(s.onboarded);
    }

    /// Reads `Prefs` back into a copy of `base`.
    fn read_prefs(&self, base: &Settings) -> Settings {
        let p = self.prefs();
        let mut s = base.clone();
        s.polish = p.get_polish();
        s.style = pick(&WritingStyle::ALL, p.get_style(), s.style);
        s.hotkey_mode = if p.get_hotkey_mode() == 1 {
            HotkeyMode::Toggle
        } else {
            HotkeyMode::Hold
        };
        s.voice_commands = p.get_voice_commands();
        s.live_typing = p.get_live_typing();
        s.app_aware = p.get_app_aware();
        s.appearance = p.get_appearance().clamp(0, 2) as u8;
        s.auto_stop_silence_secs = if p.get_auto_stop() {
            p.get_auto_stop_secs().clamp(1.0, 8.0)
        } else {
            0.0
        };
        s.max_dictation_secs = (p.get_max_minutes().round().clamp(1.0, 30.0) as u32) * 60;
        s.warm_up = p.get_warm_up();

        s.output = match p.get_output() {
            1 => OutputMode::Type,
            2 => OutputMode::CopyOnly,
            _ => OutputMode::Paste,
        };
        s.restore_clipboard = p.get_restore_clipboard();
        s.sounds = p.get_sounds();
        s.overlay = p.get_overlay();

        {
            let st = self.st.borrow();
            let mic = p.get_mic();
            s.input_device = if mic <= 0 {
                None
            } else {
                st.devices.get(mic as usize - 1).cloned()
            };
            if let Some(code) = st.language_codes.get(p.get_language().max(0) as usize) {
                s.language = code.clone();
            }
        }
        s.vocabulary = p.get_vocabulary().to_string();

        s.stt_provider = pick(&SttProvider::ALL, p.get_stt_provider(), s.stt_provider);
        s.stt_model = p.get_stt_model().trim().to_string();
        s.stt_base_url = p.get_stt_base_url().trim().to_string();
        s.llm_provider = pick(&LlmProvider::ALL, p.get_llm_provider(), s.llm_provider);
        s.llm_model = p.get_llm_model().trim().to_string();
        s.llm_base_url = p.get_llm_base_url().trim().to_string();

        s.keys.openrouter = p.get_key_openrouter().trim().to_string();
        s.keys.openai = p.get_key_openai().trim().to_string();
        s.keys.groq = p.get_key_groq().trim().to_string();
        s.keys.huggingface = p.get_key_huggingface().trim().to_string();
        s.keys.custom = p.get_key_custom().trim().to_string();

        s.meeting_save_audio = p.get_meeting_save_audio();
        s.meeting_auto_notes = p.get_meeting_auto_notes();
        s.meeting_system_audio = p.get_meeting_system_audio();
        s.detect_meetings = p.get_detect_meetings();
        s.calendar_url = p.get_calendar_url().trim().to_string();
        s.meeting_template = template_id(p.get_meeting_template());
        s.custom_template = p.get_custom_template().to_string();
        s.meeting_chunk_secs = p.get_chunk_secs().round().clamp(10.0, 60.0) as u32;

        s.run_in_background = p.get_run_in_background();
        s.launch_at_login = p.get_launch_at_login();
        s.onboarded = p.get_onboarded();
        s
    }

    /// `Prefs.changed()`: something was edited in the window.
    fn prefs_changed(&self) {
        let before = self.settings();
        let after = self.read_prefs(&before);
        self.commit(before, after);
        self.apply_theme();
    }

    /// Changes settings from Rust (buttons that set several fields at once).
    pub(crate) fn update_settings(&self, f: impl FnOnce(&mut Settings)) {
        let before = self.settings();
        let mut after = before.clone();
        f(&mut after);
        self.commit(before, after);
        self.push_prefs(&self.settings());
    }

    /// Saves new settings and applies what has to happen when they change.
    fn commit(&self, before: Settings, mut after: Settings) {
        if after == before {
            return;
        }
        if before.stt_provider == SttProvider::Local && after.stt_provider != SttProvider::Local {
            transcribe::unload_local(); // give the RAM back
        }
        if after.launch_at_login != before.launch_at_login
            && let Err(e) = autostart::set(after.launch_at_login)
        {
            after.launch_at_login = before.launch_at_login;
            self.prefs().set_launch_at_login(before.launch_at_login);
            self.toast(
                ToastKind::Error,
                format!("Couldn't change launch at login: {e}"),
            );
        }
        let engine_changed =
            after.stt_provider != before.stt_provider || after.stt_model != before.stt_model;
        let warm_up = engine_changed
            && matches!(after.stt_provider, SttProvider::Local | SttProvider::Phonon);
        if engine_changed && before.stt_provider == SttProvider::Phonon {
            // A different Phonon model, or a different engine: stop the old server.
            crate::phonon::stop();
        }
        *self.engine.settings.lock() = after.clone();
        if let Err(e) = after.save() {
            crate::output::warn(e.to_string());
        }
        if warm_up {
            self.send(Cmd::WarmUp);
        }
        if let Some(tray) = &self.tray {
            tray.set_shown(after.run_in_background);
        }
        self.mark_dirty();
    }

    // -----------------------------------------------------------------------
    // Wiring
    // -----------------------------------------------------------------------

    fn wire(self: &Rc<Self>) {
        let state = self.state();

        // Static lists.
        state.set_style_names(model(strings(WritingStyle::ALL.map(|s| s.label()))));
        state.set_style_hints(model(strings(WritingStyle::ALL.map(|s| s.hint()))));
        let mut tpl: Vec<SharedString> = strings(templates::TEMPLATES.iter().map(|t| t.name));
        tpl.push("My template".into());
        state.set_templates(model(tpl));
        let mut hints: Vec<SharedString> =
            strings(templates::TEMPLATES.iter().map(|t| t.description));
        hints.push("Your own sections, written below.".into());
        state.set_template_hints(model(hints));
        state.set_llm_names(model(strings(LlmProvider::ALL.map(|p| p.label()))));
        state.set_stt_choices(model(
            SttProvider::ALL
                .iter()
                .map(|p| ChoiceRow {
                    title: p.label().into(),
                    body: if *p == SttProvider::Local && cfg!(any(feature = "vulkan", feature = "cuda", feature = "metal")) {
                        "Private and free. Runs on your computer (on its graphics card if it has one), works offline, and is very fast on a graphics card.".into()
                    } else {
                        p.blurb().into()
                    },
                    is_private: *p == SttProvider::Local,
                })
                .collect(),
        ));
        state.set_quick_prompts(model(strings(meetings::QUICK_PROMPTS.iter().copied())));
        state.set_data_dir(crate::config::data_dir().display().to_string().into());
        state.set_version(env!("CARGO_PKG_VERSION").into());
        state.set_local_available(transcribe::local_available());
        // Find the graphics card now, off the UI thread.
        #[cfg(feature = "local-whisper")]
        std::thread::spawn(|| {
            crate::transcribe::local::accelerator();
        });

        {
            let c = self.clone();
            self.prefs().on_changed(move || c.prefs_changed());
        }
        {
            let c = self.clone();
            state.on_copy(move |t| c.copy(&t));
        }
        state.on_open_url(|url| {
            let _ = open::that(url.as_str());
        });
        state.set_can_pick_files(cfg!(any(windows, target_os = "macos")));
        // Keys read from .env, so their empty fields can say where the key is.
        state.set_env_keys(
            std::rc::Rc::new(slint::VecModel::from(
                [
                    "OPENROUTER_API_KEY",
                    "OPENAI_API_KEY",
                    "GROQ_API_KEY",
                    "HF_TOKEN",
                ]
                .map(crate::config::env_has)
                .to_vec(),
            ))
            .into(),
        );
        state.set_demo(crate::demo::on());
        #[cfg(not(target_os = "macos"))]
        state.on_pick_calendar_file(|| crate::calendar::pick_file().unwrap_or_default().into());
        // macOS: the Open panel runs in another process, so wait for it off the
        // UI thread (the window keeps drawing) and fill in the path afterwards.
        #[cfg(target_os = "macos")]
        {
            let weak = self.app.as_weak();
            state.on_pick_calendar_file(move || {
                let weak = weak.clone();
                std::thread::spawn(move || {
                    if let Some(path) = crate::calendar::pick_file() {
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            let prefs = app.global::<Prefs>();
                            prefs.set_calendar_url(path.into());
                            prefs.invoke_changed();
                        });
                    }
                });
                "".into()
            });
        }

        dictate::wire(self);
        meetings::wire(self);
        history::wire(self);
        models_page::wire(self);
        settings_page::wire(self);
        self.wire_window();
        self.wire_tray();
    }

    /// Closing the window keeps Utter running (shortcuts keep working) when
    /// "Keep running in the background" is on. "Quit" in the tray really quits.
    fn wire_window(self: &Rc<Self>) {
        // macOS: clicking the Dock icon brings a closed window back.
        #[cfg(target_os = "macos")]
        {
            let weak = Rc::downgrade(self);
            reopen::install(move || {
                if let Some(c) = weak.upgrade() {
                    c.show_window();
                }
            });
            if let Some(tray) = &self.tray {
                tray.set_template_icon(true);
                // After the menu-bar item has its (now fixed) image.
                slint::Timer::single_shot(
                    std::time::Duration::from_millis(500),
                    reopen::template_tray_icons,
                );
            }
        }
        let c = self.clone();
        self.app.window().on_close_requested(move || {
            if c.engine.shared.lock().live.is_some() {
                // Never lose a meeting by accident.
                c.go(Page::Meetings);
                c.toast(
                    ToastKind::Info,
                    "A meeting is recording. Stop & save it first, then quit.",
                );
                return CloseRequestResponse::KeepWindowShown;
            }
            c.remember_frame();
            if c.settings().run_in_background && c.tray.is_some() {
                return CloseRequestResponse::HideWindow;
            }
            let _ = slint::quit_event_loop();
            CloseRequestResponse::HideWindow
        });
    }

    fn wire_tray(self: &Rc<Self>) {
        let Some(tray) = &self.tray else { return };
        tray.set_shown(self.settings().run_in_background);
        {
            let c = self.clone();
            tray.on_open_window(move || c.show_window());
        }
        {
            let c = self.clone();
            tray.on_toggle_dictation(move || c.send(Cmd::ToggleDictation));
        }
        {
            let c = self.clone();
            tray.on_toggle_meeting(move || {
                if c.engine.shared.lock().live.is_some() {
                    // Stop the same way the Stop button does, so the notes typed
                    // during the meeting are kept.
                    let state = c.state();
                    let notes = state.get_live_notes().to_string();
                    state.set_live_notes(SharedString::new());
                    c.send(Cmd::StopMeeting(notes));
                } else {
                    c.send(Cmd::ToggleMeeting);
                }
                c.go(Page::Meetings);
                c.show_window();
            });
        }
        {
            let c = self.clone();
            tray.on_copy_last(move || c.send(Cmd::CopyLast));
        }
        {
            let c = self.clone();
            tray.on_quit(move || {
                if c.engine.shared.lock().live.is_some() {
                    c.go(Page::Meetings);
                    c.show_window();
                    c.toast(
                        ToastKind::Info,
                        "A meeting is recording. Stop & save it first, then quit.",
                    );
                    return;
                }
                c.remember_frame();
                let _ = c.app.hide();
                let _ = c.overlay.hide();
                let _ = slint::quit_event_loop();
            });
        }
    }

    // -----------------------------------------------------------------------
    // Refresh
    // -----------------------------------------------------------------------

    /// Runs every 50 ms: copies the live status into the window.
    fn tick(&self) {
        let settings = self.settings();
        let state = self.state();

        let (phase, level, live, command_mode, rec_secs, toasts) = {
            let mut s = self.engine.shared.lock();
            s.toasts.retain(|t| {
                let life = if t.kind == ToastKind::Error { 8.0 } else { 2.5 };
                t.at.elapsed().as_secs_f32() < life
            });
            (
                s.phase,
                s.level.get(),
                s.live.is_some(),
                s.command_mode,
                s.recording_since
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.0),
                s.toasts
                    .iter()
                    .map(|t| Toast {
                        text: t.text.as_str().into(),
                        kind: match t.kind {
                            ToastKind::Info => 0,
                            ToastKind::Success => 1,
                            ToastKind::Error => 2,
                        },
                    })
                    .collect::<Vec<_>>(),
            )
        };

        state.set_phase(phase_index(phase));
        state.set_command_mode(command_mode);
        state.set_level(level);
        state.set_rec_clock(crate::storage::clock(rec_secs).into());
        state.set_live(live);
        let (text, kind) = match phase {
            Phase::Idle if live => ("Recording meeting", 2),
            Phase::Idle => ("Ready", 3),
            Phase::Recording if command_mode => ("Listening for a command…", 0),
            Phase::Recording => ("Listening…", 2),
            Phase::Transcribing => ("Transcribing…", 1),
            Phase::Polishing => ("Polishing…", 0),
        };
        state.set_status_text(text.into());
        state.set_status_kind(kind);
        self.st
            .borrow_mut()
            .lists
            .toasts
            .set(toasts, |m| state.set_toasts(m));

        // The animation clock moves only while something is animating.
        if phase != Phase::Idle || live {
            static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            let t = START
                .get_or_init(std::time::Instant::now)
                .elapsed()
                .as_secs_f32();
            self.app.global::<Clock>().set_t(t);
            self.overlay.global::<Clock>().set_t(t);
        }

        self.update_overlay(&settings, phase, command_mode, level);

        meetings::refresh_playback(self);

        // The live meeting card has a clock and level meters.
        if live {
            meetings::refresh_live(self, &settings);
        }

        let page = state.get_page();
        let page_changed = self.st.borrow().last_page != Some(page);
        if self.dirty.swap(false, Ordering::Relaxed) || page_changed {
            self.st.borrow_mut().last_page = Some(page);
            self.rebuild(&settings, page);
        }
    }

    /// Recomputes the sidebar and the page that's showing.
    fn rebuild(&self, settings: &Settings, page: Page) {
        let state = self.state();
        state.set_dictate_keys(hotkey::pretty(&settings.hotkey).into());
        state.set_command_keys(if settings.command_hotkey.trim().is_empty() {
            SharedString::new()
        } else {
            hotkey::pretty(&settings.command_hotkey).into()
        });
        state.set_dictate_caps(model(strings(hotkey::caps(&settings.hotkey))));
        state.set_command_caps(model(strings(hotkey::caps(&settings.command_hotkey))));
        state.set_paste_caps(model(strings(hotkey::caps(&settings.paste_last_hotkey))));
        // Two lines in the sidebar: the engine, then the model.
        let mut label = settings.stt_label().replacen(" · ", "\n", 1);
        if crate::demo::on() {
            label.push_str("\nDemo data (sample AI)");
        }
        state.set_stt_label(label.into());
        #[cfg(feature = "local-whisper")]
        state.set_accelerator(
            crate::transcribe::local::accelerator_if_known()
                .unwrap_or_default()
                .into(),
        );
        state.set_llm_ready(settings.llm_ready());

        match page {
            Page::Dictate => dictate::refresh(self, settings),
            Page::Meetings => meetings::refresh(self, settings),
            Page::History => history::refresh(self),
            Page::Models => models_page::refresh(self, settings),
            Page::Settings => settings_page::refresh(self, settings),
        }
    }

    fn rebuild_all(&self) {
        let settings = self.settings();
        dictate::refresh(self, &settings);
        meetings::refresh(self, &settings);
        history::refresh(self);
        models_page::refresh(self, &settings);
        settings_page::refresh(self, &settings);
        self.rebuild(&settings, self.state().get_page());
    }

    /// Shows the floating pill while dictating (if turned on), hides it otherwise.
    fn update_overlay(&self, settings: &Settings, phase: Phase, command_mode: bool, level: f32) {
        let want = (settings.overlay && phase != Phase::Idle).then_some(phase);
        self.overlay.set_phase(phase_index(phase));
        self.overlay.set_command_mode(command_mode);
        self.overlay.set_level(level);

        let mut st = self.st.borrow_mut();
        if st.overlay_phase.is_some() == want.is_some() {
            st.overlay_phase = want;
            return;
        }
        st.overlay_phase = want;
        drop(st);

        if want.is_none() {
            let _ = self.overlay.hide();
            return;
        }
        if self.overlay.show().is_err() {
            return;
        }
        // Bottom centre of the screen, clicks pass through to what's below.
        self.overlay.window().with_winit_window(|w| {
            let _ = w.set_cursor_hittest(false);
            let Some(monitor) = w.current_monitor().or_else(|| w.primary_monitor()) else {
                return;
            };
            let scale = monitor.scale_factor();
            let size = monitor.size();
            let origin = monitor.position();
            let (pw, ph) = (250.0 * scale, 46.0 * scale);
            let x = origin.x as f64 + (size.width as f64 - pw) / 2.0;
            let y = origin.y as f64 + size.height as f64 - ph - 96.0 * scale;
            w.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
        });
    }
}

/// Paints the window's title bar and border to match the app: dark mode for
/// the caption buttons, and on Windows 11 the app's own background and
/// border colours (older versions ignore what they don't know).
#[cfg(windows)]
fn paint_frame(w: &winit::window::Window, dark: bool) {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            attr: u32,
            value: *const std::ffi::c_void,
            size: u32,
        ) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowPos(
            hwnd: isize,
            after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
    }
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_TEXT_COLOR: u32 = 36;
    // SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED
    const REDRAW_FRAME: u32 = 0x1 | 0x2 | 0x4 | 0x10 | 0x20;
    // COLORREF is 0x00BBGGRR. These are Theme.bg, Theme.border and Theme.text.
    let rgb = |c: u32| ((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff);
    let (caption, border, text) = if dark {
        (rgb(0x1c1a17), rgb(0x3d3831), rgb(0xece6dc))
    } else {
        (rgb(0xf7f4ee), rgb(0xe2dbcf), rgb(0x2b2722))
    };
    let Ok(handle) = w.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return;
    };
    let hwnd = h.hwnd.get();
    let on: i32 = dark.into();
    let set = |attr: u32, value: &u32| {
        // SAFETY: a live window handle and a 4-byte value, as the API expects.
        unsafe { DwmSetWindowAttribute(hwnd, attr, std::ptr::from_ref(value).cast(), 4) };
    };
    // SAFETY: as above; a BOOL is 4 bytes.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const on).cast(),
            4,
        );
    }
    set(DWMWA_CAPTION_COLOR, &caption);
    set(DWMWA_BORDER_COLOR, &border);
    set(DWMWA_TEXT_COLOR, &text);
    // SAFETY: only asks Windows to redraw this window's frame.
    unsafe { SetWindowPos(hwnd, 0, 0, 0, 0, 0, REDRAW_FRAME) };
}

pub(crate) fn phase_index(p: Phase) -> i32 {
    match p {
        Phase::Idle => 0,
        Phase::Recording => 1,
        Phase::Transcribing => 2,
        Phase::Polishing => 3,
    }
}

fn index_of<T: PartialEq>(all: &[T], v: &T) -> i32 {
    all.iter().position(|x| x == v).unwrap_or(0) as i32
}

fn pick<T: Copy>(all: &[T], i: i32, fallback: T) -> T {
    usize::try_from(i)
        .ok()
        .and_then(|i| all.get(i).copied())
        .unwrap_or(fallback)
}

/// Template id → index in the combo box ("custom" is last).
pub(crate) fn template_index(id: &str) -> i32 {
    if id == "custom" {
        return templates::TEMPLATES.len() as i32;
    }
    templates::TEMPLATES
        .iter()
        .position(|t| t.id == id)
        .unwrap_or(0) as i32
}

/// Combo box index → template id.
pub(crate) fn template_id(i: i32) -> String {
    match usize::try_from(i)
        .ok()
        .and_then(|i| templates::TEMPLATES.get(i))
    {
        Some(t) => t.id.to_string(),
        None => "custom".to_string(),
    }
}
