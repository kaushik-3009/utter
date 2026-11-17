//! A tiny Markdown renderer, just enough for AI meeting notes:
//! headings, bullets, checkboxes, numbered lists and paragraphs.

use super::theme::*;
use eframe::egui::{self, RichText};

pub fn render(ui: &mut egui::Ui, md: &str) {
    for raw in md.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        let indent = (line.len() - trimmed.len()) as f32 * 4.0;

        if trimmed.is_empty() {
            ui.add_space(4.0);
        } else if let Some(h) = trimmed.strip_prefix("### ") {
            ui.add_space(4.0);
            ui.label(RichText::new(plain(h)).size(14.5).strong().color(TEXT));
        } else if let Some(h) = trimmed.strip_prefix("## ") {
            ui.add_space(10.0);
            ui.label(RichText::new(plain(h)).size(16.5).strong().color(ACCENT));
            ui.add_space(2.0);
        } else if let Some(h) = trimmed.strip_prefix("# ") {
            ui.add_space(6.0);
            ui.label(RichText::new(plain(h)).size(20.0).strong().color(TEXT));
        } else if let Some(rest) = checkbox(trimmed) {
            let (done, text) = rest;
            row(
                ui,
                indent,
                if done { "☑" } else { "☐" },
                if done { GREEN } else { ACCENT_2 },
                text,
            );
        } else if let Some(text) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            row(ui, indent, "•", ACCENT, text);
        } else if let Some((num, text)) = numbered(trimmed) {
            row(ui, indent, &format!("{num}."), MUTED, text);
        } else {
            ui.label(RichText::new(plain(trimmed)).color(TEXT));
        }
    }
}

fn row(ui: &mut egui::Ui, indent: f32, marker: &str, color: egui::Color32, text: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.add_space(indent + 4.0);
        ui.label(RichText::new(marker).color(color));
        ui.label(RichText::new(plain(text)).color(TEXT));
    });
}

fn checkbox(s: &str) -> Option<(bool, &str)> {
    for (prefix, done) in [
        ("- [ ] ", false),
        ("- [x] ", true),
        ("- [X] ", true),
        ("* [ ] ", false),
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return Some((done, rest));
        }
    }
    None
}

fn numbered(s: &str) -> Option<(&str, &str)> {
    let dot = s.find(". ")?;
    let (num, rest) = s.split_at(dot);
    if !num.is_empty() && num.len() <= 3 && num.chars().all(|c| c.is_ascii_digit()) {
        Some((num, &rest[2..]))
    } else {
        None
    }
}

/// Drops inline markers (**bold**, `code`) — we render everything plain.
fn plain(s: &str) -> String {
    s.replace("**", "").replace("__", "").replace('`', "")
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_list_markers() {
        assert_eq!(super::checkbox("- [ ] Ship it"), Some((false, "Ship it")));
        assert_eq!(super::numbered("12. Twelve"), Some(("12", "Twelve")));
        assert_eq!(super::numbered("v1. nope"), None);
        assert_eq!(super::plain("**Bold** and `code`"), "Bold and code");
    }
}
