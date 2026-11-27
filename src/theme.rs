use egui::{
    Align2, Color32, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Pos2, Rect,
    RichText, Rounding, Sense, Stroke, Style, Vec2, Visuals,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeKind {
    Noir,
    Paper,
    Win11Dark,
    Win11Light,
}

impl ThemeKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Noir => "NOIR",
            Self::Paper => "PAPER",
            Self::Win11Dark => "WIN11 DARK",
            Self::Win11Light => "WIN11 LIGHT",
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            Self::Noir => "NOIR",
            Self::Paper => "PAPER",
            Self::Win11Dark => "W11 DARK",
            Self::Win11Light => "W11 LIGHT",
        }
    }

    pub fn next(&self) -> Self {
        match self {
            Self::Noir => Self::Paper,
            Self::Paper => Self::Win11Dark,
            Self::Win11Dark => Self::Win11Light,
            Self::Win11Light => Self::Noir,
        }
    }

    pub fn is_win11(&self) -> bool {
        matches!(self, Self::Win11Dark | Self::Win11Light)
    }

    pub fn all() -> &'static [ThemeKind] {
        &[
            Self::Noir,
            Self::Paper,
            Self::Win11Dark,
            Self::Win11Light,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FontPreset {
    IbmPlex,
    SpaceMono,
    JetBrains,
    Fluent,
}

impl FontPreset {
    pub fn label(&self) -> &'static str {
        match self {
            Self::IbmPlex => "IBM PLEX",
            Self::SpaceMono => "SPACE MONO",
            Self::JetBrains => "JETBRAINS",
            Self::Fluent => "SEGOE / FLUENT",
        }
    }

    pub fn svg_stack(&self) -> &'static str {
        match self {
            Self::IbmPlex => "'IBM Plex Mono', 'JetBrains Mono', monospace",
            Self::SpaceMono => "'Space Mono', 'IBM Plex Mono', monospace",
            Self::JetBrains => "'JetBrains Mono', 'IBM Plex Mono', monospace",
            Self::Fluent => "'Segoe UI', 'IBM Plex Mono', sans-serif",
        }
    }

    pub fn all() -> &'static [FontPreset] {
        &[
            Self::IbmPlex,
            Self::SpaceMono,
            Self::JetBrains,
            Self::Fluent,
        ]
    }
}

const FONT_SPACE_GROTESK: &[u8] = include_bytes!("../assets/fonts/SpaceGrotesk-Medium.ttf");
const FONT_IBM_PLEX_MONO: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Medium.ttf");
const FONT_SPACE_MONO: &[u8] = include_bytes!("../assets/fonts/SpaceMono-Regular.ttf");
const FONT_JETBRAINS_MONO: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf");

pub fn apply_fonts(ctx: &egui::Context, preset: FontPreset) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        "space_grotesk".to_owned(),
        FontData::from_static(FONT_SPACE_GROTESK),
    );
    fonts.font_data.insert(
        "ibm_plex_mono".to_owned(),
        FontData::from_static(FONT_IBM_PLEX_MONO),
    );
    fonts.font_data.insert(
        "space_mono".to_owned(),
        FontData::from_static(FONT_SPACE_MONO),
    );
    fonts.font_data.insert(
        "jetbrains_mono".to_owned(),
        FontData::from_static(FONT_JETBRAINS_MONO),
    );

    // Optional Windows Segoe UI for calm Windows 11 Fluent mode
    let mut has_segoe = false;
    let segoe_path = PathBuf::from(r"C:\Windows\Fonts\segoeui.ttf");
    if segoe_path.exists() {
        if let Ok(bytes) = std::fs::read(&segoe_path) {
            fonts
                .font_data
                .insert("segoe_ui".to_owned(), FontData::from_owned(bytes));
            has_segoe = true;
        }
    }

    // Modern Japanese fallback (M PLUS 1p -> Noto Sans JP -> BIZ UDGothic -> Yu Gothic)
    let mut jp_candidates: Vec<PathBuf> = Vec::new();
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let user_fonts = PathBuf::from(local_app).join(r"Microsoft\Windows\Fonts");
        jp_candidates.push(user_fonts.join("MPLUS1p-Medium.ttf"));
        jp_candidates.push(user_fonts.join("MPLUS1p-Regular.ttf"));
    }
    jp_candidates.push(PathBuf::from(r"C:\Windows\Fonts\NotoSansJP-VF.ttf"));
    jp_candidates.push(PathBuf::from(r"C:\Windows\Fonts\BIZ-UDGothicR.ttc"));
    jp_candidates.push(PathBuf::from(r"C:\Windows\Fonts\YuGothM.ttc"));
    jp_candidates.push(PathBuf::from(r"C:\Windows\Fonts\meiryo.ttc"));

    let mut has_jp = false;
    for path in jp_candidates {
        if path.exists() {
            if let Ok(bytes) = std::fs::read(&path) {
                fonts
                    .font_data
                    .insert("jp_modern".to_owned(), FontData::from_owned(bytes));
                has_jp = true;
                break;
            }
        }
    }

    let mono_key = match preset {
        FontPreset::IbmPlex | FontPreset::Fluent => "ibm_plex_mono",
        FontPreset::SpaceMono => "space_mono",
        FontPreset::JetBrains => "jetbrains_mono",
    };

    if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
        if preset == FontPreset::Fluent && has_segoe {
            prop.insert(0, "segoe_ui".to_owned());
        } else {
            prop.insert(0, "space_grotesk".to_owned());
        }
        if has_jp {
            prop.insert(1, "jp_modern".to_owned());
        }
        prop.push(mono_key.to_owned());
    }

    if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
        mono.insert(0, mono_key.to_owned());
        if mono_key != "jetbrains_mono" {
            mono.insert(1, "jetbrains_mono".to_owned());
        }
        if has_jp {
            mono.push("jp_modern".to_owned());
        }
    }

    ctx.set_fonts(fonts);
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub is_dark: bool,
    pub is_fluent: bool,
    pub radius: f32,
    pub card_radius: f32,
    pub canvas: Color32,
    pub surface: Color32,
    pub card: Color32,
    pub well: Color32,
    pub hover: Color32,
    pub hairline: Color32,
    pub rule_strong: Color32,
    pub ink: Color32,
    pub ink_mid: Color32,
    pub ink_dim: Color32,
    pub dot_grid: Color32,
    pub accent: Color32,
    pub accent_fg: Color32,
    pub accent_soft: Color32,
    pub warn: Color32,
    pub danger: Color32,
}

impl ThemeKind {
    pub fn palette(&self) -> Palette {
        match self {
            ThemeKind::Noir => Palette {
                is_dark: true,
                is_fluent: false,
                radius: 2.0,
                card_radius: 3.0,
                canvas: Color32::from_rgb(6, 6, 7),
                surface: Color32::from_rgb(11, 11, 13),
                card: Color32::from_rgb(11, 11, 13),
                well: Color32::from_rgb(3, 3, 4),
                hover: Color32::from_rgb(20, 20, 24),
                hairline: Color32::from_rgb(30, 30, 35),
                rule_strong: Color32::from_rgb(64, 64, 74),
                ink: Color32::from_rgb(245, 245, 247),
                ink_mid: Color32::from_rgb(156, 156, 166),
                ink_dim: Color32::from_rgb(86, 86, 96),
                dot_grid: Color32::from_rgb(28, 28, 33),
                accent: Color32::from_rgb(245, 245, 247),
                accent_fg: Color32::from_rgb(6, 6, 7),
                accent_soft: Color32::from_rgba_unmultiplied(245, 245, 247, 22),
                warn: Color32::from_rgb(210, 210, 218),
                danger: Color32::from_rgb(245, 245, 247),
            },
            ThemeKind::Paper => Palette {
                is_dark: false,
                is_fluent: false,
                radius: 2.0,
                card_radius: 3.0,
                canvas: Color32::from_rgb(244, 243, 238),
                surface: Color32::from_rgb(250, 249, 246),
                card: Color32::from_rgb(250, 249, 246),
                well: Color32::from_rgb(236, 235, 229),
                hover: Color32::from_rgb(230, 229, 222),
                hairline: Color32::from_rgb(214, 212, 204),
                rule_strong: Color32::from_rgb(148, 146, 138),
                ink: Color32::from_rgb(12, 12, 14),
                ink_mid: Color32::from_rgb(84, 84, 90),
                ink_dim: Color32::from_rgb(144, 142, 136),
                dot_grid: Color32::from_rgb(216, 214, 206),
                accent: Color32::from_rgb(12, 12, 14),
                accent_fg: Color32::from_rgb(248, 247, 243),
                accent_soft: Color32::from_rgba_unmultiplied(12, 12, 14, 18),
                warn: Color32::from_rgb(64, 64, 70),
                danger: Color32::from_rgb(12, 12, 14),
            },
            // Calm, understated Windows 11 Mica Dark (serene slate + soft Fluent blue)
            ThemeKind::Win11Dark => Palette {
                is_dark: true,
                is_fluent: true,
                radius: 6.0,
                card_radius: 8.0,
                canvas: Color32::from_rgb(26, 27, 31),     // Calm Mica base
                surface: Color32::from_rgb(33, 34, 39),    // Elevated Mica pane
                card: Color32::from_rgb(39, 40, 46),       // Soft Fluent card
                well: Color32::from_rgb(21, 22, 26),       // Recessed chart well
                hover: Color32::from_rgb(47, 49, 56),      // Subtle hover surface
                hairline: Color32::from_rgb(52, 54, 62),   // Calm separator
                rule_strong: Color32::from_rgb(74, 77, 88),
                ink: Color32::from_rgb(241, 242, 245),
                ink_mid: Color32::from_rgb(168, 173, 184),
                ink_dim: Color32::from_rgb(112, 117, 130),
                dot_grid: Color32::TRANSPARENT,
                accent: Color32::from_rgb(118, 177, 244),  // Calm muted Win11 blue
                accent_fg: Color32::from_rgb(16, 20, 28),
                accent_soft: Color32::from_rgba_unmultiplied(118, 177, 244, 28),
                warn: Color32::from_rgb(228, 182, 108),    // Calm soft amber
                danger: Color32::from_rgb(232, 124, 124),  // Calm muted coral
            },
            // Calm, clean Windows 11 Mica Light
            ThemeKind::Win11Light => Palette {
                is_dark: false,
                is_fluent: true,
                radius: 6.0,
                card_radius: 8.0,
                canvas: Color32::from_rgb(242, 243, 246),  // Calm Mica alabaster
                surface: Color32::from_rgb(249, 250, 252), // Elevated sidebar/bar
                card: Color32::from_rgb(255, 255, 255),    // Crisp white Fluent card
                well: Color32::from_rgb(235, 237, 242),    // Soft recessed well
                hover: Color32::from_rgb(232, 234, 240),
                hairline: Color32::from_rgb(220, 223, 230),
                rule_strong: Color32::from_rgb(184, 189, 200),
                ink: Color32::from_rgb(24, 26, 31),
                ink_mid: Color32::from_rgb(86, 92, 104),
                ink_dim: Color32::from_rgb(134, 140, 152),
                dot_grid: Color32::TRANSPARENT,
                accent: Color32::from_rgb(15, 102, 182),   // Serene Win11 blue
                accent_fg: Color32::from_rgb(255, 255, 255),
                accent_soft: Color32::from_rgba_unmultiplied(15, 102, 182, 22),
                warn: Color32::from_rgb(180, 118, 28),
                danger: Color32::from_rgb(196, 62, 68),
            },
        }
    }
}

pub fn apply_theme(ctx: &egui::Context, kind: ThemeKind) {
    let p = kind.palette();
    let mut style = Style::default();
    let mut visuals = if p.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = p.canvas;
    visuals.window_fill = p.surface;
    visuals.extreme_bg_color = p.well;
    visuals.faint_bg_color = p.hover;
    visuals.override_text_color = Some(p.ink);

    let r = Rounding::same(p.radius);
    visuals.widgets.noninteractive.bg_fill = p.surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.hairline);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.ink);
    visuals.widgets.noninteractive.rounding = r;

    visuals.widgets.inactive.bg_fill = p.well;
    visuals.widgets.inactive.weak_bg_fill = p.well;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.hairline);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.ink);
    visuals.widgets.inactive.rounding = r;

    visuals.widgets.hovered.bg_fill = p.hover;
    visuals.widgets.hovered.weak_bg_fill = p.hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.rule_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.ink);
    visuals.widgets.hovered.rounding = r;

    visuals.widgets.active.bg_fill = p.accent;
    visuals.widgets.active.weak_bg_fill = p.accent;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.accent_fg);
    visuals.widgets.active.rounding = r;

    visuals.selection.bg_fill = p.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent);

    style.visuals = visuals;
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.scroll = egui::style::ScrollStyle::thin();
    style.spacing.window_margin = Margin::same(0.0);
    ctx.set_style(style);
}

/// Paints subtle dot grid in Swiss Monochrome modes, or stays serene smooth Mica in Win11 modes.
pub fn paint_stage_backdrop(painter: &egui::Painter, rect: Rect, p: &Palette) {
    if p.is_fluent {
        return;
    }
    let spacing = 26.0_f32;
    let mut y = rect.min.y + spacing * 0.5;
    while y < rect.max.y {
        let mut x = rect.min.x + spacing * 0.5;
        while x < rect.max.x {
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(x, y), Vec2::splat(1.2)),
                Rounding::ZERO,
                p.dot_grid,
            );
            x += spacing;
        }
        y += spacing;
    }
}

/// Container frame that adapts cleanly: hairline flat in Mono, soft elevated card in Win11.
pub fn adaptive_section_frame(p: &Palette) -> Frame {
    if p.is_fluent {
        Frame::none()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.hairline))
            .rounding(Rounding::same(p.card_radius))
            .inner_margin(Margin::same(14.0))
    } else {
        Frame::none()
            .fill(Color32::TRANSPARENT)
            .inner_margin(Margin::same(0.0))
    }
}

pub fn typo_switch(ui: &mut egui::Ui, label: &str, active: bool, p: &Palette) -> bool {
    let font = if p.is_fluent {
        FontId::proportional(11.0)
    } else {
        FontId::monospace(10.5)
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), p.ink);
    let desired = Vec2::new(galley.size().x + if p.is_fluent { 14.0 } else { 6.0 }, 24.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter_at(rect);

    if p.is_fluent {
        if active {
            painter.rect(
                rect,
                Rounding::same(p.radius),
                p.accent_soft,
                Stroke::new(1.0_f32, with_alpha(p.accent, 90)),
            );
        } else if resp.hovered() {
            painter.rect_filled(rect, Rounding::same(p.radius), p.hover);
        }
        let fg = if active { p.accent } else if resp.hovered() { p.ink } else { p.ink_mid };
        painter.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    } else {
        let fg = if active { p.ink } else if resp.hovered() { p.ink_mid } else { p.ink_dim };
        painter.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
        if active {
            painter.line_segment(
                [
                    Pos2::new(rect.min.x + 2.0, rect.max.y - 1.0),
                    Pos2::new(rect.max.x - 2.0, rect.max.y - 1.0),
                ],
                Stroke::new(1.5_f32, p.accent),
            );
        }
    }
    resp.clicked()
}

pub fn action_btn(ui: &mut egui::Ui, label: &str, solid: bool, p: &Palette) -> bool {
    let font = if p.is_fluent {
        FontId::proportional(11.0)
    } else {
        FontId::monospace(10.5)
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), p.ink);
    let desired = Vec2::new(galley.size().x + 20.0, 27.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter_at(rect);
    let (fill, stroke_col, fg) = if solid {
        let bg = if resp.hovered() {
            blend(p.accent, p.canvas, 0.14)
        } else {
            p.accent
        };
        (bg, bg, p.accent_fg)
    } else if resp.hovered() {
        (p.hover, p.rule_strong, p.ink)
    } else {
        (
            if p.is_fluent { p.card } else { Color32::TRANSPARENT },
            p.hairline,
            p.ink_mid,
        )
    };
    painter.rect(
        rect,
        Rounding::same(p.radius),
        fill,
        Stroke::new(1.0_f32, stroke_col),
    );
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    resp.clicked()
}

pub fn danger_btn(ui: &mut egui::Ui, label: &str, armed: bool, p: &Palette) -> bool {
    let font = if p.is_fluent {
        FontId::proportional(11.0)
    } else {
        FontId::monospace(10.5)
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), p.ink);
    let desired = Vec2::new(galley.size().x + 20.0, 27.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter_at(rect);
    let (fill, border, fg) = if armed {
        (p.danger, p.danger, p.accent_fg)
    } else if resp.hovered() {
        (with_alpha(p.danger, 28), p.danger, p.ink)
    } else {
        (Color32::TRANSPARENT, p.hairline, p.ink_mid)
    };
    painter.rect(
        rect,
        Rounding::same(p.radius),
        fill,
        Stroke::new(1.0_f32, border),
    );
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    resp.clicked()
}

pub fn rule(ui: &mut egui::Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        Stroke::new(1.0_f32, p.hairline),
    );
}

pub fn catalog_row(
    ui: &mut egui::Ui,
    key: &str,
    value: &str,
    copyable: bool,
    p: &Palette,
) -> bool {
    let w = ui.available_width();
    let row_resp = Frame::none()
        .inner_margin(Margin::symmetric(0.0, 5.5))
        .show(ui, |ui| {
            ui.set_width(w);
            ui.horizontal(|ui| {
                ui.add_sized(
                    [96.0, 16.0],
                    egui::Label::new(RichText::new(key).monospace().size(9.5).color(p.ink_dim))
                        .truncate(),
                );
                ui.add(
                    egui::Label::new(RichText::new(value).monospace().size(11.0).color(p.ink))
                        .wrap(),
                );
            });
        })
        .response;

    let clicked = if copyable {
        let r = row_resp.interact(Sense::click());
        if r.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            ui.painter().rect_filled(
                r.rect.expand2(Vec2::new(4.0, 0.0)),
                Rounding::same(p.radius),
                p.accent_soft,
            );
        }
        r.clicked()
    } else {
        false
    };

    rule(ui, p);
    clicked
}

pub fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let r = (a.r() as f32 * (1.0 - t) + b.r() as f32 * t) as u8;
    let g = (a.g() as f32 * (1.0 - t) + b.g() as f32 * t) as u8;
    let bl = (a.b() as f32 * (1.0 - t) + b.b() as f32 * t) as u8;
    Color32::from_rgb(r, g, bl)
}

/// Subtle Task-Manager heat tint for high CPU/Memory cells (calm amber/blue in Win11, clean luminance in Mono).
pub fn heat_tint(ratio: f32, p: &Palette) -> Color32 {
    let r = ratio.clamp(0.0, 1.0);
    if r < 0.08 {
        return Color32::TRANSPARENT;
    }
    if p.is_fluent {
        if r >= 0.55 {
            with_alpha(p.warn, (24.0 + r * 44.0) as u8)
        } else {
            with_alpha(p.accent, (14.0 + r * 38.0) as u8)
        }
    } else {
        with_alpha(p.ink, (10.0 + r * 36.0) as u8)
    }
}

/// Draws clean minimalist 14x14 vector icons for the calm Windows 11 left sidebar.
pub fn draw_nav_icon(painter: &egui::Painter, rect: Rect, index: usize, color: Color32) {
    let s = Stroke::new(1.3_f32, color);
    let r = rect.shrink(1.5);
    match index {
        // 0: Processes (3 crisp horizontal list rows)
        0 => {
            for k in 0..3 {
                let y = r.min.y + 2.0 + k as f32 * ((r.height() - 4.0) / 2.0);
                painter.line_segment([Pos2::new(r.min.x, y), Pos2::new(r.max.x, y)], s);
            }
        }
        // 1: Performance (oscilloscope pulse line)
        1 => {
            let pts = vec![
                Pos2::new(r.min.x, r.center().y + 1.0),
                Pos2::new(r.min.x + r.width() * 0.28, r.center().y + 1.0),
                Pos2::new(r.min.x + r.width() * 0.44, r.min.y + 1.0),
                Pos2::new(r.min.x + r.width() * 0.62, r.max.y - 1.0),
                Pos2::new(r.min.x + r.width() * 0.78, r.center().y + 1.0),
                Pos2::new(r.max.x, r.center().y + 1.0),
            ];
            painter.add(egui::Shape::line(pts, s));
        }
        // 2: Network (2 opposite transfer arrows)
        2 => {
            let y1 = r.min.y + r.height() * 0.30;
            let y2 = r.min.y + r.height() * 0.72;
            painter.line_segment([Pos2::new(r.min.x, y1), Pos2::new(r.max.x, y1)], s);
            painter.line_segment([Pos2::new(r.max.x - 3.0, y1 - 2.5), Pos2::new(r.max.x, y1)], s);
            painter.line_segment([Pos2::new(r.max.x - 3.0, y1 + 2.5), Pos2::new(r.max.x, y1)], s);
            painter.line_segment([Pos2::new(r.min.x, y2), Pos2::new(r.max.x, y2)], s);
            painter.line_segment([Pos2::new(r.min.x + 3.0, y2 - 2.5), Pos2::new(r.min.x, y2)], s);
            painter.line_segment([Pos2::new(r.min.x + 3.0, y2 + 2.5), Pos2::new(r.min.x, y2)], s);
        }
        // 3: Startup (power/launch square + upward arrow)
        3 => {
            painter.rect_stroke(r.shrink(0.5), Rounding::same(2.0), s);
            painter.line_segment([Pos2::new(r.center().x, r.max.y - 3.0), Pos2::new(r.center().x, r.min.y + 3.0)], s);
            painter.line_segment([Pos2::new(r.center().x - 2.5, r.min.y + 5.5), Pos2::new(r.center().x, r.min.y + 3.0)], s);
            painter.line_segment([Pos2::new(r.center().x + 2.5, r.min.y + 5.5), Pos2::new(r.center().x, r.min.y + 3.0)], s);
        }
        // 4: Alerts (minimal bell/triangle)
        _ => {
            let pts = vec![
                Pos2::new(r.center().x, r.min.y + 1.0),
                Pos2::new(r.max.x, r.max.y - 1.0),
                Pos2::new(r.min.x, r.max.y - 1.0),
                Pos2::new(r.center().x, r.min.y + 1.0),
            ];
            painter.add(egui::Shape::line(pts, s));
            painter.circle_filled(Pos2::new(r.center().x, r.max.y - 3.5), 1.0, color);
        }
    }
}
