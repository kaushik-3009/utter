//! Everything you've dictated, searchable, one click to copy again.

use super::UtterApp;
use super::theme::*;
use crate::engine::Cmd;
use eframe::egui::{self, RichText};

impl UtterApp {
    pub(super) fn history_page(&mut self, ui: &mut egui::Ui) {
        page_header(
            ui,
            "History",
            "Everything you've dictated, kept on this computer only.",
        );

        let items = self.engine.shared.lock().history.clone();
        let total_words: usize = items
            .iter()
            .filter(|d| d.command.is_none())
            .map(|d| d.text.split_whitespace().count())
            .sum();
        let total_secs: f32 = items.iter().map(|d| d.secs).sum();

        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.history_search)
                    .hint_text("🔍  Search your dictations")
                    .desired_width(320.0),
            );
            if !items.is_empty() {
                chip(ui, &format!("{} dictations", items.len()), ACCENT);
                chip(ui, &format!("{total_words} words"), ACCENT_2);
                // Typing averages ~40 wpm; speaking is ~3x faster.
                let saved_min = (total_words as f32 / 40.0 - total_secs / 60.0).max(0.0);
                if saved_min >= 1.0 {
                    chip(ui, &format!("~{saved_min:.0} min saved vs typing"), GREEN);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if items.is_empty() {
                    return;
                }
                if self.confirm_clear_history {
                    if danger_button(ui, "Clear all").clicked() {
                        self.engine.send(Cmd::ClearHistory);
                        self.confirm_clear_history = false;
                    }
                    if small_button(ui, "Keep").clicked() {
                        self.confirm_clear_history = false;
                    }
                    ui.label(RichText::new("Delete all history?").color(RED));
                } else if small_button(ui, "Clear history").clicked() {
                    self.confirm_clear_history = true;
                }
            });
        });
        ui.add_space(12.0);

        if items.is_empty() {
            card(ui, |ui| {
                empty_state(
                    ui,
                    "🕘",
                    "Nothing here yet",
                    "Your dictations will appear here, newest first.",
                );
            });
            return;
        }

        let q = self.history_search.trim().to_lowercase();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut shown = 0;
                for d in items.iter().filter(|d| {
                    q.is_empty()
                        || d.text.to_lowercase().contains(&q)
                        || d.raw.to_lowercase().contains(&q)
                        || d.command
                            .as_deref()
                            .map(|c| c.to_lowercase().contains(&q))
                            .unwrap_or(false)
                        || d.app
                            .as_deref()
                            .map(|a| a.to_lowercase().contains(&q))
                            .unwrap_or(false)
                }) {
                    shown += 1;
                    card(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&d.at).size(12.0).color(FAINT));
                            if d.command.is_some() {
                                chip(ui, "Command", ACCENT_2);
                            } else {
                                chip(ui, d.style.label(), ACCENT);
                            }
                            let place = d
                                .app
                                .as_deref()
                                .map(|a| format!(" · {a}"))
                                .unwrap_or_default();
                            ui.label(
                                RichText::new(format!("{:.1}s · {}{place}", d.secs, d.engine))
                                    .size(12.0)
                                    .color(FAINT),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if small_button(ui, "🗑").on_hover_text("Delete").clicked() {
                                        self.engine.send(Cmd::DeleteDictation(d.id));
                                    }
                                    if small_button(ui, "Copy").clicked() {
                                        ui.ctx().copy_text(d.text.clone());
                                    }
                                    if !d.raw.is_empty() && d.raw != d.text {
                                        let showing = self.show_raw == Some(d.id);
                                        if small_button(
                                            ui,
                                            match (showing, d.command.is_some()) {
                                                (true, _) => "Hide original",
                                                (false, true) => "Selected text",
                                                (false, false) => "Original",
                                            },
                                        )
                                        .clicked()
                                        {
                                            self.show_raw = if showing { None } else { Some(d.id) };
                                        }
                                    }
                                },
                            );
                        });
                        if let Some(cmd) = &d.command {
                            ui.label(RichText::new(format!("“{cmd}”")).italics().color(ACCENT));
                        }
                        ui.label(RichText::new(&d.text).color(TEXT));
                        if self.show_raw == Some(d.id) {
                            ui.add_space(2.0);
                            ui.label(RichText::new(&d.raw).italics().color(MUTED));
                        }
                    });
                    ui.add_space(8.0);
                }
                if shown == 0 {
                    empty_state(ui, "🔍", "No matches", "Try a different word.");
                }
            });
    }
}
