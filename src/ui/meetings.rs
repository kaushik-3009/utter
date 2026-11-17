//! Meetings: record, jot your own notes alongside the live transcript, then
//! read AI notes that blend both, and ask questions about the meeting.

use super::settings_page::template_combo;
use super::theme::*;
use super::{MeetingTab, Page, UtterApp, markdown};
use crate::config::Settings;
use crate::engine::Cmd;
use crate::llm::ChatMsg;
use crate::storage::{self, Meeting};
use crate::templates;
use crate::transcribe::Segment;
use eframe::egui::{self, RichText, vec2};

/// One-click questions for the Ask tab.
const QUICK_PROMPTS: &[&str] = &[
    "Draft a follow-up email",
    "What did I commit to?",
    "List every action item with its owner",
    "What were the open questions?",
    "Summarise this in 3 bullets for Slack",
];

struct LiveView {
    title: String,
    secs: f32,
    level: f32,
    system_level: Option<f32>,
    system_error: Option<String>,
    segments: Vec<Segment>,
    paused: bool,
    queued: usize,
    finishing: bool,
    error: Option<String>,
}

impl UtterApp {
    pub(super) fn meetings_page(&mut self, ui: &mut egui::Ui, settings: &mut Settings, time: f64) {
        page_header(
            ui,
            "Meetings",
            "Record a call, jot your own notes, and get a clean write-up with action items.",
        );

        self.detected_call_banner(ui);
        self.live_or_start(ui, settings, time);
        ui.add_space(14.0);

        // Snapshot the list (cheap) so we don't hold the lock while drawing.
        let query = self.meeting_search.trim().to_string();
        let (total, rows): (usize, Vec<(String, String, String, f32, bool)>) = {
            let s = self.engine.shared.lock();
            let rows = s
                .meetings
                .iter()
                .filter(|m| query.is_empty() || m.matches(&query))
                .map(|m| {
                    (
                        m.id.clone(),
                        m.title.clone(),
                        m.started_at.clone(),
                        m.duration_secs,
                        m.notes.is_some(),
                    )
                })
                .collect();
            (s.meetings.len(), rows)
        };

        if total == 0 {
            card(ui, |ui| {
                empty_state(
                    ui,
                    "📝",
                    "No meetings yet",
                    "Start a recording above. Your transcript and notes will show up here.",
                );
            });
            return;
        }
        if self
            .selected_meeting
            .as_ref()
            .map(|id| !rows.iter().any(|r| &r.0 == id))
            .unwrap_or(true)
        {
            self.selected_meeting = rows.first().map(|r| r.0.clone());
        }

        let height = ui.available_height().max(320.0);
        ui.horizontal_top(|ui| {
            // ---- List ----
            ui.allocate_ui(vec2(270.0, height), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.meeting_search)
                        .hint_text("🔍  Search meetings")
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .id_salt("meeting-list")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if rows.is_empty() {
                            muted(ui, "No meetings match your search.");
                        }
                        for (id, title, started, secs, has_notes) in &rows {
                            let selected = self.selected_meeting.as_deref() == Some(id.as_str());
                            if meeting_row(ui, id, title, started, *secs, *has_notes, selected)
                                .clicked()
                            {
                                self.selected_meeting = Some(id.clone());
                                self.rename_buf = None;
                                self.confirm_delete_meeting = None;
                                self.my_notes_edit = None;
                            }
                            ui.add_space(6.0);
                        }
                    });
            });
            ui.add_space(10.0);

            // ---- Detail ----
            ui.vertical(|ui| {
                let selected = self.selected_meeting.clone().and_then(|id| {
                    self.engine
                        .shared
                        .lock()
                        .meetings
                        .iter()
                        .find(|m| m.id == id)
                        .cloned()
                });
                if let Some(m) = selected {
                    self.meeting_detail(ui, &m, settings);
                }
            });
        });
    }

    fn detected_call_banner(&mut self, ui: &mut egui::Ui) {
        let detected = self.engine.shared.lock().detected_call.clone();
        let Some(app) = detected else { return };
        egui::Frame::new()
            .fill(soft(ACCENT))
            .stroke(egui::Stroke::new(1.0, ACCENT.gamma_multiply(0.6)))
            .corner_radius(egui::CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("📞").size(18.0));
                    ui.label(
                        RichText::new(format!("You're on a {app} call. Take notes?"))
                            .strong()
                            .color(TEXT),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if small_button(ui, "Not now").clicked() {
                            self.engine.send(Cmd::DismissDetectedCall);
                        }
                        if primary_button(ui, "⏺  Start notes").clicked() {
                            self.engine
                                .send(Cmd::StartMeeting(std::mem::take(&mut self.meeting_title)));
                        }
                    });
                });
            });
        ui.add_space(12.0);
    }

    fn live_or_start(&mut self, ui: &mut egui::Ui, settings: &mut Settings, time: f64) {
        // Copy what we need out of the live meeting, then let go of the lock.
        let live = {
            let s = self.engine.shared.lock();
            s.live.as_ref().map(|l| LiveView {
                title: l.title.clone(),
                secs: l.recorded_secs,
                level: l.level.get(),
                system_level: l.system_level.as_ref().map(|lv| lv.get()),
                system_error: l.system_error.clone(),
                segments: l.segments.clone(),
                paused: l.paused,
                queued: l.queued,
                finishing: l.finishing,
                error: l.last_error.clone(),
            })
        };

        match live {
            None => card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.meeting_title)
                            .hint_text("What's this meeting about? (optional)")
                            .desired_width((ui.available_width() - 190.0).max(160.0)),
                    );
                    if primary_button(ui, "⏺  Start recording").clicked() {
                        self.live_notes.clear();
                        self.engine
                            .send(Cmd::StartMeeting(std::mem::take(&mut self.meeting_title)));
                    }
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Notes template").size(12.5).color(MUTED));
                    template_combo(ui, "start-template", &mut settings.meeting_template);
                    ui.add_space(8.0);
                    ui.checkbox(
                        &mut settings.meeting_system_audio,
                        "Record the other people too",
                    );
                });
                ui.add_space(2.0);
                let what = if settings.meeting_system_audio {
                    "Records your microphone (“Me”) and your computer's audio (“Them”). Wear headphones for the cleanest transcript."
                } else {
                    "Records your microphone only. Turn on “Record the other people too” to capture everyone on a call."
                };
                ui.label(RichText::new(what).size(12.5).color(FAINT));
            }),
            Some(l) => card(ui, |ui| self.live_card(ui, settings, l, time)),
        }
    }

    fn live_card(&mut self, ui: &mut egui::Ui, settings: &Settings, l: LiveView, time: f64) {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), egui::Sense::hover());
            let (dot, pulse) = if l.paused {
                (AMBER, 1.0)
            } else {
                (
                    RED,
                    ((time * 3.0).sin() as f32 * 0.35 + 0.65).clamp(0.3, 1.0),
                )
            };
            ui.painter()
                .circle_filled(r.center(), 6.0, dot.gamma_multiply(pulse));
            ui.label(RichText::new(&l.title).size(17.0).strong().color(TEXT));
            ui.label(
                RichText::new(storage::clock(l.secs))
                    .monospace()
                    .size(16.0)
                    .color(if l.paused { AMBER } else { RED }),
            );
            if l.paused {
                chip(ui, "Paused", AMBER);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if l.finishing {
                    ui.spinner();
                    ui.label(RichText::new("Finishing the transcript…").color(MUTED));
                } else {
                    if danger_button(ui, "■  Stop & save").clicked() {
                        self.engine
                            .send(Cmd::StopMeeting(std::mem::take(&mut self.live_notes)));
                    }
                    let label = if l.paused {
                        "▶  Resume"
                    } else {
                        "⏸  Pause"
                    };
                    if ghost_button(ui, label).clicked() {
                        self.engine.send(Cmd::PauseMeeting);
                    }
                }
            });
        });

        if !l.finishing {
            ui.horizontal(|ui| {
                let width = (ui.available_width() / 2.0 - 60.0).clamp(120.0, 300.0);
                let level = if l.paused { 0.0 } else { l.level };
                if l.system_level.is_some() {
                    ui.label(RichText::new("Me").size(12.0).color(FAINT));
                }
                level_bars(ui, level, time, RED, width, 20.0);
                if let Some(sys) = l.system_level {
                    ui.add_space(12.0);
                    ui.label(RichText::new("Them").size(12.0).color(FAINT));
                    let sys = if l.paused { 0.0 } else { sys };
                    level_bars(ui, sys, time, ACCENT_2, width, 20.0);
                }
            });
        }
        if let Some(e) = &l.system_error {
            ui.label(RichText::new(e).size(12.5).color(AMBER));
        }
        if l.queued > 0 {
            ui.label(
                RichText::new(format!(
                    "Transcribing {} part{}…",
                    l.queued,
                    if l.queued == 1 { "" } else { "s" }
                ))
                .size(12.5)
                .color(ACCENT_2),
            );
        }
        if let Some(e) = &l.error {
            ui.label(RichText::new(e).size(12.5).color(AMBER));
        }
        ui.add_space(8.0);

        // Your notes on the left, the live transcript on the right.
        ui.columns(2, |cols| {
            section_label(&mut cols[0], "MY NOTES");
            cols[0].add(
                egui::TextEdit::multiline(&mut self.live_notes)
                    .hint_text("Jot down what matters. The AI notes will build on it.\n\n- pricing: they want annual\n- follow up w/ Sam re: SSO")
                    .desired_rows(10)
                    .desired_width(f32::INFINITY)
                    .lock_focus(true),
            );

            section_label(&mut cols[1], "LIVE TRANSCRIPT");
            egui::Frame::new()
                .fill(FIELD)
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::same(12))
                .show(&mut cols[1], |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .id_salt("live-transcript")
                        .max_height(220.0)
                        .stick_to_bottom(true)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            if l.segments.is_empty() {
                                ui.label(
                                    RichText::new(format!(
                                        "The transcript appears here every ~{} seconds as people talk.",
                                        settings.meeting_chunk_secs
                                    ))
                                    .color(FAINT),
                                );
                            }
                            for s in &l.segments {
                                transcript_line(ui, s, true);
                            }
                        });
                });
        });
    }

    fn meeting_detail(&mut self, ui: &mut egui::Ui, m: &Meeting, settings: &Settings) {
        let (busy, asking) = {
            let s = self.engine.shared.lock();
            (s.meeting_jobs.contains(&m.id), s.asking.contains(&m.id))
        };

        card(ui, |ui| {
            // Title / rename
            match self.rename_buf.as_mut() {
                Some(buf) => {
                    let mut done = false;
                    let mut cancel = false;
                    ui.horizontal(|ui| {
                        let r = ui.add(egui::TextEdit::singleline(buf).desired_width(320.0));
                        if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                            || primary_button(ui, "Save").clicked()
                        {
                            done = true;
                        }
                        if small_button(ui, "Cancel").clicked() {
                            cancel = true;
                        }
                    });
                    if cancel {
                        self.rename_buf = None;
                    } else if done {
                        if let Some(t) = self.rename_buf.take() {
                            self.engine.send(Cmd::RenameMeeting(m.id.clone(), t));
                        }
                    }
                }
                None => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&m.title).size(20.0).strong().color(TEXT));
                        if small_button(ui, "Rename").clicked() {
                            self.rename_buf = Some(m.title.clone());
                        }
                    });
                }
            }
            ui.label(
                RichText::new(format!(
                    "{} · {} · {} words · {}",
                    m.started_at,
                    storage::duration_label(m.duration_secs),
                    m.word_count(),
                    m.engine
                ))
                .size(12.5)
                .color(MUTED),
            );
            ui.add_space(8.0);

            // Tabs + copy actions
            ui.horizontal_wrapped(|ui| {
                for (tab, label) in [
                    (MeetingTab::Notes, "Notes"),
                    (MeetingTab::MyNotes, "My notes"),
                    (MeetingTab::Transcript, "Transcript"),
                    (MeetingTab::Ask, "Ask ✨"),
                ] {
                    if pill(ui, label, self.meeting_tab == tab).clicked() {
                        self.meeting_tab = tab;
                    }
                }
                ui.add_space(12.0);
                match self.meeting_tab {
                    MeetingTab::Notes => {
                        if let Some(n) = &m.notes {
                            if small_button(ui, "Copy notes").clicked() {
                                ui.ctx().copy_text(n.clone());
                            }
                        }
                    }
                    MeetingTab::Transcript => {
                        if small_button(ui, "Copy transcript").clicked() {
                            ui.ctx().copy_text(m.transcript(self.show_timestamps));
                        }
                        ui.checkbox(&mut self.show_timestamps, "Timestamps");
                    }
                    MeetingTab::MyNotes | MeetingTab::Ask => {}
                }
                if small_button(ui, "Copy all as Markdown").clicked() {
                    ui.ctx().copy_text(m.to_markdown());
                }
                if small_button(ui, "Open folder").clicked() {
                    let _ = open::that(m.dir());
                }
            });
            ui.add_space(4.0);

            // AI actions
            ui.horizontal_wrapped(|ui| {
                if busy {
                    ui.spinner();
                    ui.label(RichText::new("Working on it…").color(MUTED));
                } else {
                    if settings.llm_ready() {
                        let label = if m.notes.is_some() {
                            "✨ Rewrite notes"
                        } else {
                            "✨ Write notes"
                        };
                        if ghost_button(ui, label).clicked() {
                            self.engine.send(Cmd::GenerateNotes(m.id.clone()));
                            self.meeting_tab = MeetingTab::Notes;
                        }
                        let mut tpl = if m.template.is_empty() {
                            settings.meeting_template.clone()
                        } else {
                            m.template.clone()
                        };
                        let before = tpl.clone();
                        template_combo(ui, &format!("tpl-{}", m.id), &mut tpl);
                        if tpl != before {
                            self.engine.send(Cmd::SetTemplate(m.id.clone(), tpl));
                        }
                    }
                    let has_recording = m.audio_path().is_file() || m.system_audio_path().is_file();
                    if has_recording
                        && ghost_button(ui, "↻ Re-transcribe")
                            .on_hover_text(format!(
                                "Run the recording through {} again",
                                settings.stt_label()
                            ))
                            .clicked()
                    {
                        self.engine.send(Cmd::Retranscribe(m.id.clone()));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.confirm_delete_meeting.as_deref() == Some(m.id.as_str()) {
                        if danger_button(ui, "Delete").clicked() {
                            self.engine.send(Cmd::DeleteMeeting(m.id.clone()));
                            self.confirm_delete_meeting = None;
                        }
                        if small_button(ui, "Keep").clicked() {
                            self.confirm_delete_meeting = None;
                        }
                        ui.label(RichText::new("Delete this meeting?").color(RED));
                    } else if small_button(ui, "🗑")
                        .on_hover_text("Delete meeting")
                        .clicked()
                    {
                        self.confirm_delete_meeting = Some(m.id.clone());
                    }
                });
            });
        });

        ui.add_space(10.0);
        match self.meeting_tab {
            MeetingTab::Ask => self.ask_tab(ui, m, settings, asking),
            _ => {
                egui::ScrollArea::vertical()
                    .id_salt(("meeting-body", &m.id))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        card(ui, |ui| match self.meeting_tab {
                            MeetingTab::Notes => self.notes_tab(ui, m, settings, busy),
                            MeetingTab::MyNotes => self.my_notes_tab(ui, m),
                            _ => transcript_tab(ui, m, self.show_timestamps),
                        });
                    });
            }
        }
    }

    fn notes_tab(&mut self, ui: &mut egui::Ui, m: &Meeting, settings: &Settings, busy: bool) {
        ui.style_mut().interaction.selectable_labels = true; // let people select text
        match &m.notes {
            Some(n) => {
                ui.label(
                    RichText::new(format!("Template: {}", templates::name_for(&m.template)))
                        .size(12.0)
                        .color(FAINT),
                );
                ui.add_space(4.0);
                markdown::render(ui, n);
            }
            None if busy => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Writing your notes…").color(MUTED));
                });
            }
            None if settings.llm_ready() => empty_state(
                ui,
                "✨",
                "No notes yet",
                "Click “Write notes” for a summary, decisions and action items, built on your own notes.",
            ),
            None => {
                empty_state(
                    ui,
                    "✨",
                    "Notes need an AI provider",
                    "Add an OpenRouter/OpenAI/Groq key, or use Ollama for free, local notes.",
                );
                ui.vertical_centered(|ui| {
                    if ghost_button(ui, "Open Settings").clicked() {
                        self.page = Page::Settings;
                    }
                });
            }
        }
    }

    fn my_notes_tab(&mut self, ui: &mut egui::Ui, m: &Meeting) {
        let editing = self
            .my_notes_edit
            .as_ref()
            .map(|(id, _)| id == &m.id)
            .unwrap_or(false);
        if editing {
            let mut save = false;
            let mut cancel = false;
            if let Some((_, text)) = self.my_notes_edit.as_mut() {
                ui.add(
                    egui::TextEdit::multiline(text)
                        .desired_rows(12)
                        .desired_width(f32::INFINITY),
                );
            }
            ui.horizontal(|ui| {
                save = primary_button(ui, "Save").clicked();
                cancel = small_button(ui, "Cancel").clicked();
            });
            if save {
                if let Some((id, text)) = self.my_notes_edit.take() {
                    self.engine.send(Cmd::SetMyNotes(id, text));
                }
            } else if cancel {
                self.my_notes_edit = None;
            }
            return;
        }
        if m.my_notes.trim().is_empty() {
            empty_state(
                ui,
                "✍",
                "You didn't take notes",
                "Add a few points now. “Rewrite notes” will weave them in.",
            );
        } else {
            ui.style_mut().interaction.selectable_labels = true;
            markdown::render(ui, &m.my_notes);
        }
        ui.add_space(6.0);
        if small_button(ui, "✎ Edit my notes").clicked() {
            self.my_notes_edit = Some((m.id.clone(), m.my_notes.clone()));
        }
    }

    fn ask_tab(&mut self, ui: &mut egui::Ui, m: &Meeting, settings: &Settings, asking: bool) {
        if !settings.llm_ready() {
            card(ui, |ui| {
                empty_state(
                    ui,
                    "✨",
                    "Ask needs an AI provider",
                    "Add a key in Settings, or use Ollama, to chat with your meetings.",
                );
            });
            return;
        }
        let mut send: Option<String> = None;

        // Input row sits at the bottom; the conversation fills the rest.
        egui::Panel::bottom(("ask-input", m.id.as_str()))
            .show_separator_line(false)
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for q in QUICK_PROMPTS {
                        if small_button(ui, q).clicked() && !asking {
                            send = Some(q.to_string());
                        }
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.ask_buf)
                            .hint_text("Ask anything about this meeting…")
                            .desired_width((ui.available_width() - 150.0).max(160.0)),
                    );
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (primary_button(ui, "Ask").clicked() || enter)
                        && !asking
                        && !self.ask_buf.trim().is_empty()
                    {
                        send = Some(std::mem::take(&mut self.ask_buf));
                        r.request_focus();
                    }
                    if !m.chat.is_empty() && small_button(ui, "Clear").clicked() {
                        self.engine.send(Cmd::ClearChat(m.id.clone()));
                    }
                });
            });

        egui::ScrollArea::vertical()
            .id_salt(("ask-chat", &m.id))
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if m.chat.is_empty() && !asking {
                    card(ui, |ui| {
                        empty_state(
                            ui,
                            "💬",
                            "Ask about this meeting",
                            "“What did we decide about pricing?” “Draft a follow-up email.” Answers come only from this meeting.",
                        );
                    });
                }
                for msg in &m.chat {
                    chat_bubble(ui, msg);
                    ui.add_space(8.0);
                }
                if asking {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Thinking…").color(MUTED));
                    });
                }
            });

        if let Some(q) = send {
            self.engine.send(Cmd::AskMeeting(m.id.clone(), q));
        }
    }
}

fn transcript_tab(ui: &mut egui::Ui, m: &Meeting, timestamps: bool) {
    ui.style_mut().interaction.selectable_labels = true;
    if m.segments.is_empty() {
        empty_state(
            ui,
            "🔇",
            "No speech detected",
            "Try Re-transcribe with a larger model, or check your microphone.",
        );
    }
    for s in &m.segments {
        transcript_line(ui, s, timestamps);
    }
}

fn chat_bubble(ui: &mut egui::Ui, msg: &ChatMsg) {
    let mine = msg.role == "user";
    let layout = if mine {
        egui::Layout::right_to_left(egui::Align::Min)
    } else {
        egui::Layout::left_to_right(egui::Align::Min)
    };
    ui.with_layout(layout, |ui| {
        let max = (ui.available_width() * 0.85).max(240.0);
        egui::Frame::new()
            .fill(if mine { soft(ACCENT) } else { CARD })
            .stroke(egui::Stroke::new(
                1.0,
                if mine {
                    ACCENT.gamma_multiply(0.5)
                } else {
                    BORDER
                },
            ))
            .corner_radius(egui::CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_max_width(max);
                ui.style_mut().interaction.selectable_labels = true;
                if mine {
                    ui.label(RichText::new(&msg.text).color(TEXT));
                } else {
                    ui.vertical(|ui| {
                        markdown::render(ui, &msg.text);
                        if small_button(ui, "Copy").clicked() {
                            ui.ctx().copy_text(msg.text.clone());
                        }
                    });
                }
            });
    });
}

fn meeting_row(
    ui: &mut egui::Ui,
    id: &str,
    title: &str,
    started: &str,
    secs: f32,
    has_notes: bool,
    selected: bool,
) -> egui::Response {
    let fill = if selected { soft(ACCENT) } else { CARD };
    let stroke = if selected {
        egui::Stroke::new(1.0, ACCENT.gamma_multiply(0.7))
    } else {
        egui::Stroke::new(1.0, BORDER)
    };
    let inner = egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).strong().color(TEXT));
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{started} · {}", storage::duration_label(secs)))
                        .size(12.0)
                        .color(MUTED),
                );
                if has_notes {
                    ui.label(RichText::new("✨").size(11.0));
                }
            });
        });
    ui.interact(
        inner.response.rect,
        ui.scope_id().with(("meeting-row", id)),
        egui::Sense::click(),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn transcript_line(ui: &mut egui::Ui, s: &Segment, timestamps: bool) {
    ui.horizontal_wrapped(|ui| {
        if timestamps {
            ui.label(
                RichText::new(storage::clock(s.start))
                    .monospace()
                    .size(12.0)
                    .color(FAINT),
            );
        }
        if !s.speaker.is_empty() {
            let color = if s.speaker == "Me" { ACCENT } else { ACCENT_2 };
            ui.label(RichText::new(&s.speaker).strong().size(12.5).color(color));
        }
        ui.label(RichText::new(&s.text).color(TEXT));
    });
    ui.add_space(2.0);
}
