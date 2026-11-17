//! The window: sidebar, pages, toasts and the floating "listening" pill.

mod dictate;
mod history;
mod markdown;
mod meetings;
mod models_page;
mod settings_page;
pub mod theme;

use crate::config::{Settings, SttProvider};
use crate::engine::{Cmd, Engine, Phase, Toast, ToastKind};
use crate::hotkey::{self, Action, Hotkeys};
use crate::{autostart, transcribe, tray};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke,
    ViewportBuilder, ViewportId, pos2, vec2,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use std::time::Instant;
use theme::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Dictate,
    Meetings,
    History,
    Models,
    Settings,
}

pub struct UtterApp {
    engine: Engine,
    hotkeys: Hotkeys,
    page: Page,

    // Per-page UI state
    meeting_title: String,
    /// "My notes" typed while a meeting records; sent along when it stops.
    live_notes: String,
    meeting_search: String,
    ask_buf: String,
    /// Editing a saved meeting's "My notes": (meeting id, text).
    my_notes_edit: Option<(String, String)>,
    selected_meeting: Option<String>,
    meeting_tab: MeetingTab,
    rename_buf: Option<String>,
    confirm_delete_meeting: Option<String>,
    show_timestamps: bool,

    history_search: String,
    confirm_clear_history: bool,
    show_raw: Option<i64>,

    custom_repo: String,
    custom_file: String,
    custom_error: Option<String>,

    hotkey_bufs: HashMap<Action, String>,
    hotkey_feedback: HashMap<Action, (bool, String)>,
    devices: Vec<String>,
    reveal_keys: bool,
    new_rule_app: String,
    new_snippet: (String, String),

    // Menu-bar icon & background mode
    tray: Option<tray::Tray>,
    tray_tried: bool,
    quit: tray::QuitFlag,
    /// Launched at login with --background: start tucked away.
    start_hidden: bool,
    first_frame: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MeetingTab {
    Notes,
    MyNotes,
    Transcript,
    Ask,
}

impl UtterApp {
    pub fn new(cc: &eframe::CreationContext<'_>, start_hidden: bool) -> Self {
        theme::apply(&cc.egui_ctx);

        let settings = Settings::load();
        let onboarded = settings.onboarded;
        let shortcuts = [
            (Action::Dictate, settings.hotkey.clone()),
            (Action::Command, settings.command_hotkey.clone()),
            (Action::PasteLast, settings.paste_last_hotkey.clone()),
        ];
        if settings.launch_at_login {
            // Re-point it at this copy of the app, in case it moved.
            let _ = autostart::set(true);
        }
        let settings = Arc::new(parking_lot::Mutex::new(settings));

        let engine = Engine::start(cc.egui_ctx.clone(), settings);
        // Must happen on the main thread (macOS).
        let mut hotkeys = Hotkeys::new(engine.tx.clone());
        let mut hotkey_bufs = HashMap::new();
        let mut hotkey_feedback = HashMap::new();
        for (action, text) in shortcuts {
            if let Err(e) = hotkeys.apply(action, &text) {
                hotkey_feedback.insert(action, (false, e));
            }
            hotkey_bufs.insert(action, text);
        }

        Self {
            engine,
            hotkeys,
            page: Page::Dictate,
            meeting_title: String::new(),
            live_notes: String::new(),
            meeting_search: String::new(),
            ask_buf: String::new(),
            my_notes_edit: None,
            selected_meeting: None,
            meeting_tab: MeetingTab::Notes,
            rename_buf: None,
            confirm_delete_meeting: None,
            show_timestamps: true,
            history_search: String::new(),
            confirm_clear_history: false,
            show_raw: None,
            custom_repo: String::new(),
            custom_file: String::new(),
            custom_error: None,
            hotkey_bufs,
            hotkey_feedback,
            devices: Vec::new(),
            reveal_keys: !onboarded,
            new_rule_app: String::new(),
            new_snippet: (String::new(), String::new()),
            tray: None,
            tray_tried: false,
            quit: Arc::new(AtomicBool::new(false)),
            start_hidden,
            first_frame: true,
        }
    }

    /// Shows a toast from the UI side.
    fn toast(&self, kind: ToastKind, text: impl Into<String>) {
        let mut s = self.engine.shared.lock();
        s.toasts.push(Toast {
            text: text.into(),
            kind,
            at: Instant::now(),
        });
    }

    /// Menu-bar icon (created once, on the main thread, after the event loop started).
    fn ensure_tray(&mut self, ctx: &egui::Context, wanted: bool) {
        if !wanted || self.tray_tried {
            return;
        }
        self.tray_tried = true;
        match tray::Tray::new(ctx, self.engine.tx.clone(), self.quit.clone()) {
            Ok(t) => self.tray = Some(t),
            Err(e) => eprintln!("No menu-bar icon: {e}"),
        }
    }

    /// Closing the window keeps Utter running (shortcuts keep working) when
    /// "Keep running in the background" is on. "Quit" in the menu really quits.
    fn handle_close(&mut self, ctx: &egui::Context, settings: &Settings, live: bool) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let quitting = self.quit.load(Ordering::SeqCst);
        if live {
            // Never lose a meeting by accident.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            self.quit.store(false, Ordering::SeqCst);
            self.page = Page::Meetings;
            self.toast(
                ToastKind::Info,
                "A meeting is recording. Stop & save it first, then quit.",
            );
            return;
        }
        if !quitting && settings.run_in_background && self.tray.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // Minimised (not hidden): the window keeps running, so the
            // listening pill still shows while you dictate.
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }
}

impl eframe::App for UtterApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let time = ctx.input(|i| i.time);

        // Work on a copy of the settings; save if anything changed this frame.
        let before = self.engine.settings.lock().clone();
        let mut settings = before.clone();

        let (phase, level, live, busy, command_mode) = {
            let s = self.engine.shared.lock();
            (
                s.phase,
                s.level.get(),
                s.live.is_some(),
                !s.downloads.is_empty() || !s.meeting_jobs.is_empty() || !s.asking.is_empty(),
                s.command_mode,
            )
        };

        self.ensure_tray(&ctx, settings.run_in_background);
        if self.first_frame {
            self.first_frame = false;
            if self.start_hidden && self.tray.is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
        self.handle_close(&ctx, &settings, live);

        // Keep animations smooth only while something is happening.
        let animating = phase != Phase::Idle || live || busy;
        if animating {
            ctx.request_repaint_after(Duration::from_millis(33));
        } else if self.page == Page::Dictate {
            ctx.request_repaint_after(Duration::from_millis(60)); // gentle "breathing" orb
        } else {
            ctx.request_repaint_after(Duration::from_millis(1000));
        }

        egui::Panel::left("nav")
            .exact_size(214.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(SIDEBAR)
                    .inner_margin(Margin::symmetric(12, 18)),
            )
            .show(ui, |ui| self.sidebar(ui, &settings, phase, live, time));

        egui::CentralPanel::no_frame()
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(30, 24)),
            )
            .show(ui, |ui| match self.page {
                Page::Dictate => self.dictate_page(ui, &mut settings, phase, level, time),
                Page::Meetings => self.meetings_page(ui, &mut settings, time),
                Page::History => self.history_page(ui),
                Page::Models => self.models_page(ui, &mut settings),
                Page::Settings => self.settings_page(ui, &mut settings),
            });

        self.draw_toasts(&ctx);
        if settings.overlay {
            draw_overlay(&ctx, phase, command_mode, level, time);
        }

        if settings != before {
            if before.stt_provider == SttProvider::Local
                && settings.stt_provider != SttProvider::Local
            {
                transcribe::unload_local(); // give the RAM back
            }
            if settings.launch_at_login != before.launch_at_login {
                if let Err(e) = autostart::set(settings.launch_at_login) {
                    settings.launch_at_login = before.launch_at_login;
                    self.toast(
                        ToastKind::Error,
                        format!("Couldn't change launch at login: {e}"),
                    );
                }
            }
            if settings.stt_provider == SttProvider::Local
                && (settings.stt_model != before.stt_model
                    || before.stt_provider != SttProvider::Local)
            {
                self.engine.send(Cmd::WarmUp);
            }
            *self.engine.settings.lock() = settings.clone();
            if let Err(e) = settings.save() {
                eprintln!("{e}");
            }
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Transparent so the floating pill has no box around it.
        [0.0, 0.0, 0.0, 0.0]
    }
}

impl UtterApp {
    fn sidebar(
        &mut self,
        ui: &mut egui::Ui,
        settings: &Settings,
        phase: Phase,
        live: bool,
        time: f64,
    ) {
        // Brand
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let (rect, _) = ui.allocate_exact_size(vec2(30.0, 30.0), egui::Sense::hover());
            let p = ui.painter();
            p.circle_filled(rect.center(), 15.0, ACCENT);
            draw_mic(p, rect.center(), 17.0, Color32::WHITE);
            ui.add_space(4.0);
            ui.label(RichText::new("Utter").size(20.0).strong().color(TEXT));
        });
        ui.add_space(22.0);

        let rec_dot = (phase == Phase::Recording).then_some(RED);
        let live_dot = live.then_some(RED);
        let items = [
            (Page::Dictate, "🎤", "Dictate", rec_dot),
            (Page::Meetings, "📝", "Meetings", live_dot),
            (Page::History, "🕘", "History", None),
            (Page::Models, "📦", "Models", None),
            (Page::Settings, "⚙", "Settings", None),
        ];
        for (page, icon, label, badge) in items {
            if nav_item(ui, icon, label, self.page == page, badge).clicked() {
                self.page = page;
                if page == Page::Settings && self.devices.is_empty() {
                    self.devices = crate::audio::input_device_names();
                }
            }
            ui.add_space(2.0);
        }

        // Status card pinned to the bottom.
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            Frame::new()
                .fill(CARD)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let (dot, text) = match phase {
                        Phase::Idle if live => (RED, "Recording meeting"),
                        Phase::Idle => (GREEN, "Ready"),
                        Phase::Recording if self.engine.shared.lock().command_mode => {
                            (ACCENT, "Listening for a command…")
                        }
                        Phase::Recording => (RED, "Listening…"),
                        Phase::Transcribing => (ACCENT_2, "Transcribing…"),
                        Phase::Polishing => (ACCENT, "Polishing…"),
                    };
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
                        let pulse = if phase == Phase::Idle && !live {
                            1.0
                        } else {
                            ((time * 4.0).sin() as f32 * 0.35 + 0.65).clamp(0.3, 1.0)
                        };
                        ui.painter()
                            .circle_filled(r.center(), 4.5, dot.gamma_multiply(pulse));
                        ui.label(RichText::new(text).strong().color(TEXT));
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Dictate").size(12.0).color(FAINT));
                        kbd(ui, &hotkey::pretty(&settings.hotkey));
                    });
                    if !settings.command_hotkey.trim().is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Command").size(12.0).color(FAINT));
                            kbd(ui, &hotkey::pretty(&settings.command_hotkey));
                        });
                    }
                    ui.label(RichText::new(settings.stt_label()).size(12.0).color(MUTED));
                });
        });
    }

    fn draw_toasts(&mut self, ctx: &egui::Context) {
        let toasts = {
            let mut s = self.engine.shared.lock();
            s.toasts.retain(|t| {
                let life = if t.kind == ToastKind::Error { 8.0 } else { 4.0 };
                t.at.elapsed().as_secs_f32() < life
            });
            s.toasts.clone()
        };
        if toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        egui::Area::new(egui::Id::unique("toasts"))
            .anchor(Align2::RIGHT_BOTTOM, vec2(-20.0, -20.0))
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                ui.set_max_width(380.0);
                for t in toasts {
                    let color = match t.kind {
                        ToastKind::Info => ACCENT_2,
                        ToastKind::Success => GREEN,
                        ToastKind::Error => RED,
                    };
                    Frame::new()
                        .fill(CARD_HI)
                        .stroke(Stroke::new(1.0, color.gamma_multiply(0.6)))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (r, _) =
                                    ui.allocate_exact_size(vec2(8.0, 8.0), egui::Sense::hover());
                                ui.painter().circle_filled(r.center(), 4.0, color);
                                ui.label(RichText::new(&t.text).color(TEXT));
                            });
                        });
                    ui.add_space(6.0);
                }
            });
    }
}

/// A small always-on-top pill near the bottom of the screen while you dictate,
/// so you can see Utter is listening even when its window is hidden.
fn draw_overlay(ctx: &egui::Context, phase: Phase, command_mode: bool, level: f32, time: f64) {
    if phase == Phase::Idle {
        return;
    }
    let monitor = ctx
        .input(|i| i.viewport().monitor_size)
        .unwrap_or(vec2(1440.0, 900.0));
    let size = vec2(250.0, 46.0);
    let pos = pos2((monitor.x - size.x) / 2.0, monitor.y - size.y - 96.0);

    let builder = ViewportBuilder::default()
        .with_title("Utter")
        .with_inner_size(size)
        .with_position(pos)
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_has_shadow(false)
        .with_active(false) // never steal focus from the app you're dictating into
        .with_mouse_passthrough(true);

    ctx.show_viewport_immediate(
        ViewportId::from_hash_of("utter-overlay"),
        builder,
        move |ui, _class| {
            let rect = ui.max_rect();
            let p = ui.painter();
            p.rect_filled(
                rect,
                CornerRadius::same(23),
                Color32::from_rgba_unmultiplied(18, 19, 25, 240),
            );
            p.rect_stroke(
                rect.shrink(0.5),
                CornerRadius::same(23),
                Stroke::new(1.0, BORDER),
                egui::StrokeKind::Inside,
            );
            let (color, label) = match phase {
                Phase::Recording if command_mode => (ACCENT, "Command"),
                Phase::Recording => (RED, "Listening"),
                Phase::Transcribing => (ACCENT_2, "Transcribing"),
                Phase::Polishing => (ACCENT, "Polishing"),
                Phase::Idle => (GREEN, ""),
            };
            let dot = pos2(rect.left() + 22.0, rect.center().y);
            let pulse = ((time * 5.0).sin() as f32 * 0.3 + 0.7).clamp(0.3, 1.0);
            p.circle_filled(dot, 6.0, color.gamma_multiply(pulse));
            p.text(
                pos2(rect.left() + 38.0, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(14.0),
                TEXT,
            );
            let bars = egui::Rect::from_min_max(
                pos2(rect.left() + 136.0, rect.top() + 12.0),
                pos2(rect.right() - 18.0, rect.bottom() - 12.0),
            );
            let lv = if phase == Phase::Recording {
                level
            } else {
                0.15
            };
            paint_level_bars(p, bars, lv, time, color);
        },
    );
}
