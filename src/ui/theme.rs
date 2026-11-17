//! Colours, type scale and the reusable widgets that give Utter its look.

use eframe::egui::{
    self, Align2, Button, Color32, CornerRadius, FontId, Frame, Margin, Pos2, Rect, Response,
    RichText, Sense, Stroke, StrokeKind, TextStyle, Theme, Ui, Vec2, vec2,
};

// ---------------------------------------------------------------------------
// Palette (dark, calm, one violet accent)
// ---------------------------------------------------------------------------

pub const BG: Color32 = Color32::from_rgb(12, 13, 17);
pub const SIDEBAR: Color32 = Color32::from_rgb(16, 17, 22);
pub const CARD: Color32 = Color32::from_rgb(22, 24, 31);
pub const CARD_HI: Color32 = Color32::from_rgb(29, 32, 41);
pub const FIELD: Color32 = Color32::from_rgb(15, 16, 21);
pub const BORDER: Color32 = Color32::from_rgb(38, 41, 52);
pub const TEXT: Color32 = Color32::from_rgb(234, 235, 242);
pub const MUTED: Color32 = Color32::from_rgb(142, 147, 166);
pub const FAINT: Color32 = Color32::from_rgb(92, 97, 116);
pub const ACCENT: Color32 = Color32::from_rgb(139, 124, 255);
pub const ACCENT_2: Color32 = Color32::from_rgb(94, 196, 255);
pub const RED: Color32 = Color32::from_rgb(255, 94, 122);
pub const GREEN: Color32 = Color32::from_rgb(66, 220, 155);
pub const AMBER: Color32 = Color32::from_rgb(255, 186, 82);

pub fn soft(c: Color32) -> Color32 {
    c.gamma_multiply(0.16)
}

// ---------------------------------------------------------------------------
// Global style
// ---------------------------------------------------------------------------

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(Theme::Dark);
    ctx.style_mut_of(Theme::Dark, |style| {
        use egui::FontFamily::{Monospace, Proportional};
        style.text_styles = [
            (TextStyle::Heading, FontId::new(26.0, Proportional)),
            (TextStyle::Body, FontId::new(14.5, Proportional)),
            (TextStyle::Button, FontId::new(14.0, Proportional)),
            (TextStyle::Small, FontId::new(11.5, Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, Monospace)),
        ]
        .into();

        // App-like feel: clicking text doesn't start a text selection.
        style.interaction.selectable_labels = false;

        let s = &mut style.spacing;
        s.item_spacing = vec2(8.0, 8.0);
        s.button_padding = vec2(14.0, 7.0);
        s.interact_size.y = 30.0;
        s.combo_width = 220.0;
        s.text_edit_width = 320.0;

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.window_corner_radius = CornerRadius::same(14);
        v.menu_corner_radius = CornerRadius::same(10);
        v.extreme_bg_color = FIELD;
        v.text_edit_bg_color = Some(FIELD);
        v.faint_bg_color = CARD_HI;
        v.code_bg_color = FIELD;
        v.hyperlink_color = ACCENT;
        v.warn_fg_color = AMBER;
        v.error_fg_color = RED;
        v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
        v.selection.stroke = Stroke::new(1.0, ACCENT);

        let r = CornerRadius::same(9);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = CARD;
        w.noninteractive.weak_bg_fill = CARD;
        w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        w.noninteractive.fg_stroke = Stroke::new(1.0, MUTED);
        w.noninteractive.corner_radius = r;

        w.inactive.bg_fill = Color32::from_rgb(34, 37, 47);
        w.inactive.weak_bg_fill = Color32::from_rgb(34, 37, 47);
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        w.inactive.corner_radius = r;

        w.hovered.bg_fill = Color32::from_rgb(44, 47, 60);
        w.hovered.weak_bg_fill = Color32::from_rgb(44, 47, 60);
        w.hovered.bg_stroke = Stroke::new(1.0, ACCENT.gamma_multiply(0.6));
        w.hovered.fg_stroke = Stroke::new(1.5, TEXT);
        w.hovered.corner_radius = r;
        w.hovered.expansion = 0.0;

        w.active.bg_fill = Color32::from_rgb(54, 58, 74);
        w.active.weak_bg_fill = Color32::from_rgb(54, 58, 74);
        w.active.bg_stroke = Stroke::new(1.0, ACCENT);
        w.active.fg_stroke = Stroke::new(1.5, TEXT);
        w.active.corner_radius = r;
        w.active.expansion = 0.0;

        w.open = w.active;
    });
}

// ---------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Page heading with a one-line explanation under it.
pub fn page_header(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(title).size(26.0).strong().color(TEXT));
    ui.label(RichText::new(subtitle).size(14.0).color(MUTED));
    ui.add_space(14.0);
}

pub fn section_label(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text.to_uppercase())
            .size(11.0)
            .strong()
            .color(FAINT),
    );
}

pub fn primary_button(ui: &mut Ui, text: &str) -> Response {
    ui.add(
        Button::new(RichText::new(text).strong().color(Color32::WHITE))
            .fill(ACCENT)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(10))
            .min_size(vec2(0.0, 36.0)),
    )
}

pub fn danger_button(ui: &mut Ui, text: &str) -> Response {
    ui.add(
        Button::new(RichText::new(text).strong().color(Color32::WHITE))
            .fill(RED.gamma_multiply(0.85))
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(10))
            .min_size(vec2(0.0, 36.0)),
    )
}

pub fn ghost_button(ui: &mut Ui, text: &str) -> Response {
    ui.add(
        Button::new(RichText::new(text).color(TEXT))
            .fill(CARD_HI)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(CornerRadius::same(10))
            .min_size(vec2(0.0, 32.0)),
    )
}

pub fn small_button(ui: &mut Ui, text: &str) -> Response {
    ui.add(
        Button::new(RichText::new(text).size(12.5).color(MUTED))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(0.0, 26.0)),
    )
}

/// A small rounded label, e.g. "On-device · base.en".
pub fn chip(ui: &mut Ui, text: &str, color: Color32) {
    Frame::new()
        .fill(soft(color))
        .corner_radius(CornerRadius::same(99))
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(color));
        });
}

/// A selectable pill (used for writing styles and tabs).
pub fn pill(ui: &mut Ui, text: &str, selected: bool) -> Response {
    let (fill, stroke, color) = if selected {
        (soft(ACCENT), Stroke::new(1.0, ACCENT), TEXT)
    } else {
        (Color32::TRANSPARENT, Stroke::new(1.0, BORDER), MUTED)
    };
    ui.add(
        Button::new(RichText::new(text).size(13.0).color(color))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(99))
            .min_size(vec2(0.0, 28.0)),
    )
}

/// A keyboard key, e.g. ⌥ Space.
pub fn kbd(ui: &mut Ui, text: &str) {
    Frame::new()
        .fill(CARD_HI)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).monospace().size(13.0).color(TEXT));
        });
}

pub fn muted(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(MUTED));
}

/// Sidebar entry. Painted by hand for a cleaner look than a button.
pub fn nav_item(
    ui: &mut Ui,
    icon: &str,
    label: &str,
    selected: bool,
    badge: Option<Color32>,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(10), soft(ACCENT));
        p.rect_filled(
            Rect::from_min_size(Pos2::new(rect.left(), rect.top() + 9.0), vec2(3.0, 20.0)),
            CornerRadius::same(2),
            ACCENT,
        );
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(10), CARD);
    }
    let color = if selected { TEXT } else { MUTED };
    p.text(
        Pos2::new(rect.left() + 16.0, rect.center().y),
        Align2::LEFT_CENTER,
        icon,
        FontId::proportional(15.0),
        color,
    );
    p.text(
        Pos2::new(rect.left() + 42.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.5),
        color,
    );
    if let Some(c) = badge {
        p.circle_filled(Pos2::new(rect.right() - 16.0, rect.center().y), 4.0, c);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The big round record button with glowing rings that follow your voice.
pub fn orb(ui: &mut Ui, size: f32, state: OrbState, level: f32, time: f64) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let p = ui.painter();
    let c = rect.center();
    let base_r = size * 0.30;
    let t = time as f32;

    let color = match state {
        OrbState::Idle => ACCENT,
        OrbState::Recording => RED,
        OrbState::Working => ACCENT_2,
    };

    // Rings
    match state {
        OrbState::Recording => {
            let lv = level.clamp(0.0, 1.0);
            for i in 0..3 {
                let phase = (t * 1.6 + i as f32 * 0.33).fract();
                let r = base_r + 6.0 + phase * size * 0.18 + lv * size * 0.06;
                let a = (1.0 - phase) * (0.35 + lv * 0.5);
                p.circle_stroke(c, r, Stroke::new(2.0, color.gamma_multiply(a)));
            }
            p.circle_filled(
                c,
                base_r + 4.0 + lv * size * 0.08,
                color.gamma_multiply(0.18),
            );
        }
        OrbState::Working => {
            // Spinning arc made of dots.
            for i in 0..12 {
                let ang = t * 4.0 + i as f32 * std::f32::consts::TAU / 12.0;
                let r = base_r + 14.0;
                let pos = c + vec2(ang.cos(), ang.sin()) * r;
                let a = (i as f32 / 12.0).powf(1.5);
                p.circle_filled(pos, 2.6, color.gamma_multiply(a));
            }
        }
        OrbState::Idle => {
            let breathe = (t * 1.3).sin() * 0.5 + 0.5;
            p.circle_filled(c, base_r + 10.0 + breathe * 4.0, color.gamma_multiply(0.07));
            let hover = if resp.hovered() { 0.25 } else { 0.12 };
            p.circle_filled(c, base_r + 4.0, color.gamma_multiply(hover));
        }
    }

    // Core
    p.circle_filled(c, base_r, color);
    p.circle_filled(
        c - vec2(0.0, base_r * 0.25),
        base_r * 0.75,
        Color32::WHITE.gamma_multiply(0.06),
    );

    // Glyph: mic, stop square, or dots
    match state {
        OrbState::Recording => {
            let s = base_r * 0.55;
            p.rect_filled(
                Rect::from_center_size(c, Vec2::splat(s)),
                CornerRadius::same(4),
                Color32::WHITE,
            );
        }
        _ => draw_mic(p, c, base_r * 0.62, Color32::WHITE),
    }

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OrbState {
    Idle,
    Recording,
    Working,
}

/// A simple microphone drawn with shapes (no icon font needed).
pub fn draw_mic(p: &egui::Painter, c: Pos2, h: f32, color: Color32) {
    let w = h * 0.42;
    let body = Rect::from_center_size(c - vec2(0.0, h * 0.14), vec2(w, h * 0.62));
    p.rect_filled(body, CornerRadius::same((w / 2.0) as u8), color);
    let stroke = Stroke::new((h * 0.08).max(1.5), color);
    // cradle
    let r = w * 0.85;
    let cy = c.y - h * 0.06;
    let steps = 14;
    let mut prev: Option<Pos2> = None;
    for i in 0..=steps {
        let a = std::f32::consts::PI * (i as f32 / steps as f32);
        let pt = Pos2::new(c.x - r * a.cos(), cy + r * a.sin());
        if let Some(pp) = prev {
            p.line_segment([pp, pt], stroke);
        }
        prev = Some(pt);
    }
    // stem + base
    p.line_segment(
        [Pos2::new(c.x, cy + r), Pos2::new(c.x, cy + r + h * 0.16)],
        stroke,
    );
    p.line_segment(
        [
            Pos2::new(c.x - w * 0.5, cy + r + h * 0.16),
            Pos2::new(c.x + w * 0.5, cy + r + h * 0.16),
        ],
        stroke,
    );
}

/// A row of bars that dance with the input level.
pub fn level_bars(ui: &mut Ui, level: f32, time: f64, color: Color32, width: f32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    paint_level_bars(ui.painter(), rect, level, time, color);
}

pub fn paint_level_bars(p: &egui::Painter, rect: Rect, level: f32, time: f64, color: Color32) {
    let n = 24;
    let gap = 3.0;
    let bw = ((rect.width() - gap * (n as f32 - 1.0)) / n as f32).max(1.0);
    for i in 0..n {
        let x = rect.left() + i as f32 * (bw + gap);
        let wobble = ((time as f32 * 9.0 + i as f32 * 0.9).sin() * 0.5 + 0.5) * 0.6 + 0.4;
        let centre = 1.0 - ((i as f32 - n as f32 / 2.0).abs() / (n as f32 / 2.0)) * 0.6;
        let h = (rect.height() * (0.12 + level.clamp(0.0, 1.0) * wobble * centre)).max(3.0);
        let bar = Rect::from_center_size(Pos2::new(x + bw / 2.0, rect.center().y), vec2(bw, h));
        p.rect_filled(
            bar,
            CornerRadius::same(2),
            color.gamma_multiply(0.5 + 0.5 * centre),
        );
    }
}

/// Faint outline used to frame empty states.
pub fn empty_state(ui: &mut Ui, icon: &str, title: &str, body: &str) {
    ui.add_space(30.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(icon).size(34.0));
        ui.add_space(6.0);
        ui.label(RichText::new(title).size(17.0).strong().color(TEXT));
        ui.label(RichText::new(body).color(MUTED));
    });
    ui.add_space(30.0);
}

pub fn outline(p: &egui::Painter, rect: Rect, color: Color32) {
    p.rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(1.0, color),
        StrokeKind::Inside,
    );
}
