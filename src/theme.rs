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
    pub fn label(&self, ja: bool) -> &'static str {
        if ja {
            match self {
                Self::Noir => "モノクロ暗",
                Self::Paper => "モノクロ明",
                Self::Win11Dark => "Win11 ダーク",
                Self::Win11Light => "Win11 ライト",
            }
        } else {
            match self {
                Self::Noir => "NOIR",
                Self::Paper => "PAPER",
                Self::Win11Dark => "WIN11 DARK",
                Self::Win11Light => "WIN11 LIGHT",
            }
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
            Self::IbmPlex => "IBM Plex",
            Self::SpaceMono => "Space Mono",
            Self::JetBrains => "JetBrains",
            Self::Fluent => "Segoe UI",
        }
    }

    pub fn svg_stack(&self) -> &'static str {
        match self {
            Self::IbmPlex => "'IBM Plex Mono', 'JetBrains Mono', monospace",
            Self::SpaceMono => "'Space Mono', 'IBM Plex Mono', monospace",
            Self::JetBrains => "'JetBrains Mono', 'IBM Plex Mono', monospace",
            Self::Fluent => "'Segoe UI', 'Yu Gothic UI', sans-serif",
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

    // Modern Japanese font (Windows + macOS Hiragino / PingFang)
    let mut jp_candidates: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "macos")]
    {
        jp_candidates.push(PathBuf::from("/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc"));
        jp_candidates.push(PathBuf::from("/System/Library/Fonts/ヒラギノ角ゴシック W4.ttc"));
        jp_candidates.push(PathBuf::from("/System/Library/Fonts/Hiragino Sans GB.ttc"));
        jp_candidates.push(PathBuf::from("/Library/Fonts/Osaka.ttf"));
        jp_candidates.push(PathBuf::from("/System/Library/Fonts/Supplemental/Arial Unicode.ttf"));
    }
    #[cfg(windows)]
    {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let user_fonts = PathBuf::from(local_app).join(r"Microsoft\Windows\Fonts");
            jp_candidates.push(user_fonts.join("MPLUS1p-Medium.ttf"));
            jp_candidates.push(user_fonts.join("MPLUS1p-Regular.ttf"));
        }
        jp_candidates.push(PathBuf::from(r"C:\Windows\Fonts\YuGothM.ttc"));
        jp_candidates.push(PathBuf::from(r"C:\Windows\Fonts\BIZ-UDGothicR.ttc"));
        jp_candidates.push(PathBuf::from(r"C:\Windows\Fonts\meiryo.ttc"));
    }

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
    /// Control corner radius: 2px in Swiss Mono, crisp 4px in Win11 (WinUI 3 standard)
    pub radius: f32,
    /// Card / Table container corner radius: 2px in Swiss Mono, calm 8px in Win11
    pub card_radius: f32,
    pub canvas: Color32,
    pub surface: Color32,
    pub card: Color32,
    pub table_header: Color32,
    pub row_alt: Color32,
    pub selected_row: Color32,
    pub control_bg: Color32,
    pub control_hover: Color32,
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
    pub heat_low: Color32,
    pub heat_high: Color32,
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
                card_radius: 2.0,
                canvas: Color32::from_rgb(6, 6, 7),
                surface: Color32::from_rgb(11, 11, 13),
                card: Color32::from_rgb(11, 11, 13),
                table_header: Color32::from_rgb(16, 16, 19),
                row_alt: Color32::from_rgb(13, 13, 16),
                selected_row: Color32::from_rgb(245, 245, 247),
                control_bg: Color32::from_rgb(15, 15, 18),
                control_hover: Color32::from_rgb(26, 26, 31),
                well: Color32::from_rgb(3, 3, 4),
                hover: Color32::from_rgb(22, 22, 27),
                hairline: Color32::from_rgb(32, 32, 38),
                rule_strong: Color32::from_rgb(64, 64, 74),
                ink: Color32::from_rgb(245, 245, 247),
                ink_mid: Color32::from_rgb(162, 162, 172),
                ink_dim: Color32::from_rgb(94, 94, 105),
                dot_grid: Color32::from_rgb(28, 28, 33),
                accent: Color32::from_rgb(245, 245, 247),
                accent_fg: Color32::from_rgb(6, 6, 7),
                accent_soft: Color32::from_rgba_unmultiplied(245, 245, 247, 20),
                heat_low: Color32::from_rgba_unmultiplied(245, 245, 247, 16),
                heat_high: Color32::from_rgba_unmultiplied(245, 245, 247, 42),
                warn: Color32::from_rgb(210, 210, 218),
                danger: Color32::from_rgb(245, 245, 247),
            },
            ThemeKind::Paper => Palette {
                is_dark: false,
                is_fluent: false,
                radius: 2.0,
                card_radius: 2.0,
                canvas: Color32::from_rgb(244, 243, 238),
                surface: Color32::from_rgb(250, 249, 246),
                card: Color32::from_rgb(250, 249, 246),
                table_header: Color32::from_rgb(239, 238, 232),
                row_alt: Color32::from_rgb(246, 245, 241),
                selected_row: Color32::from_rgb(12, 12, 14),
                control_bg: Color32::from_rgb(248, 247, 243),
                control_hover: Color32::from_rgb(233, 232, 225),
                well: Color32::from_rgb(236, 235, 229),
                hover: Color32::from_rgb(232, 231, 224),
                hairline: Color32::from_rgb(214, 212, 204),
                rule_strong: Color32::from_rgb(148, 146, 138),
                ink: Color32::from_rgb(12, 12, 14),
                ink_mid: Color32::from_rgb(84, 84, 90),
                ink_dim: Color32::from_rgb(142, 140, 134),
                dot_grid: Color32::from_rgb(216, 214, 206),
                accent: Color32::from_rgb(12, 12, 14),
                accent_fg: Color32::from_rgb(248, 247, 243),
                accent_soft: Color32::from_rgba_unmultiplied(12, 12, 14, 16),
                heat_low: Color32::from_rgba_unmultiplied(12, 12, 14, 14),
                heat_high: Color32::from_rgba_unmultiplied(12, 12, 14, 34),
                warn: Color32::from_rgb(64, 64, 70),
                danger: Color32::from_rgb(12, 12, 14),
            },
            // Authentic Calm Windows 11 Dark (WinUI 3 Neutral Slate surfaces, ZERO blue-on-blue!)
            ThemeKind::Win11Dark => Palette {
                is_dark: true,
                is_fluent: true,
                radius: 4.0,
                card_radius: 8.0,
                canvas: Color32::from_rgb(28, 28, 30),       // Calm Mica base (#1C1C1E)
                surface: Color32::from_rgb(32, 32, 35),      // Calm sidebar / chrome (#202023)
                card: Color32::from_rgb(38, 38, 42),         // Elevated WinUI card (#26262A)
                table_header: Color32::from_rgb(44, 44, 49), // Crisp neutral header
                row_alt: Color32::from_rgb(41, 41, 46),      // Subtle zebra stripe
                selected_row: Color32::from_rgb(54, 56, 64), // Calm NEUTRAL selected row (NO blue wash!)
                control_bg: Color32::from_rgb(45, 45, 50),   // Win11 Standard Control Fill
                control_hover: Color32::from_rgb(56, 57, 63),
                well: Color32::from_rgb(24, 24, 27),         // Recessed chart / input well
                hover: Color32::from_rgb(49, 50, 56),
                hairline: Color32::from_rgb(56, 57, 64),     // Subtle crisp border
                rule_strong: Color32::from_rgb(78, 80, 90),
                ink: Color32::from_rgb(243, 244, 246),
                ink_mid: Color32::from_rgb(174, 178, 188),
                ink_dim: Color32::from_rgb(122, 126, 138),
                dot_grid: Color32::TRANSPARENT,
                accent: Color32::from_rgb(96, 165, 250),     // Calm Win11 accent (used sparingly!)
                accent_fg: Color32::from_rgb(12, 15, 22),
                accent_soft: Color32::from_rgba_unmultiplied(96, 165, 250, 22),
                // Authentic Windows Task Manager warm amber heat tints (zero conflict with blue!)
                heat_low: Color32::from_rgba_unmultiplied(217, 168, 84, 22),
                heat_high: Color32::from_rgba_unmultiplied(224, 136, 64, 56),
                warn: Color32::from_rgb(232, 184, 96),
                danger: Color32::from_rgb(228, 108, 114),
            },
            // Authentic Calm Windows 11 Light (WinUI 3 Alabaster + Crisp White Cards)
            ThemeKind::Win11Light => Palette {
                is_dark: false,
                is_fluent: true,
                radius: 4.0,
                card_radius: 8.0,
                canvas: Color32::from_rgb(243, 243, 245),     // Calm Mica light (#F3F3F5)
                surface: Color32::from_rgb(247, 247, 249),    // Sidebar / titlebar
                card: Color32::from_rgb(255, 255, 255),       // Pure white card
                table_header: Color32::from_rgb(247, 248, 250),
                row_alt: Color32::from_rgb(250, 250, 252),
                selected_row: Color32::from_rgb(234, 236, 242), // Calm NEUTRAL slate selection
                control_bg: Color32::from_rgb(251, 251, 253),
                control_hover: Color32::from_rgb(240, 241, 246),
                well: Color32::from_rgb(240, 241, 245),
                hover: Color32::from_rgb(242, 243, 247),
                hairline: Color32::from_rgb(225, 227, 233),
                rule_strong: Color32::from_rgb(190, 194, 204),
                ink: Color32::from_rgb(26, 28, 34),
                ink_mid: Color32::from_rgb(92, 97, 110),
                ink_dim: Color32::from_rgb(138, 144, 158),
                dot_grid: Color32::TRANSPARENT,
                accent: Color32::from_rgb(0, 103, 192),       // Official calm Win11 blue (#0067C0)
                accent_fg: Color32::from_rgb(255, 255, 255),
                accent_soft: Color32::from_rgba_unmultiplied(0, 103, 192, 18),
                heat_low: Color32::from_rgba_unmultiplied(234, 179, 76, 30),
                heat_high: Color32::from_rgba_unmultiplied(228, 134, 52, 68),
                warn: Color32::from_rgb(180, 110, 20),
                danger: Color32::from_rgb(196, 52, 60),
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

    visuals.widgets.inactive.bg_fill = p.control_bg;
    visuals.widgets.inactive.weak_bg_fill = p.control_bg;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.hairline);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.ink);
    visuals.widgets.inactive.rounding = r;

    visuals.widgets.hovered.bg_fill = p.control_hover;
    visuals.widgets.hovered.weak_bg_fill = p.control_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.rule_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.ink);
    visuals.widgets.hovered.rounding = r;

    let active_bg = if p.is_fluent { p.selected_row } else { p.control_hover };
    visuals.widgets.active.bg_fill = active_bg;
    visuals.widgets.active.weak_bg_fill = active_bg;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.rule_strong);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.ink);
    visuals.widgets.active.rounding = r;

    visuals.selection.bg_fill = p.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent);

    // Clean crisp popup menu shadow/border (right-click menu)
    visuals.popup_shadow = egui::Shadow::NONE;
    visuals.window_rounding = Rounding::same(p.card_radius);
    visuals.window_stroke = Stroke::new(1.0_f32, p.rule_strong);

    style.visuals = visuals;
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.scroll = egui::style::ScrollStyle::thin();
    style.spacing.window_margin = Margin::same(0.0);
    ctx.set_style(style);
}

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

/// Clean segmented / filter tab switch.
/// In Win11: NEUTRAL elevated pill + crisp ink text (ZERO blue-on-blue!).
/// In Mono: Pure typographic text + crisp 1.5px bottom underline.
pub fn typo_switch(ui: &mut egui::Ui, label: &str, active: bool, p: &Palette) -> bool {
    let font = if p.is_fluent {
        FontId::proportional(11.5)
    } else {
        FontId::monospace(10.5)
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), p.ink);
    let desired = Vec2::new(
        galley.size().x + if p.is_fluent { 18.0 } else { 8.0 },
        if p.is_fluent { 26.0 } else { 24.0 },
    );
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    let draw_rect = rect.shrink(0.5);

    if p.is_fluent {
        if active {
            painter.rect(
                draw_rect,
                Rounding::same(p.radius),
                p.selected_row,
                Stroke::new(1.0_f32, p.rule_strong),
            );
            // Clean inset 2px bottom accent pill (never overlaps corner curves or border)
            let pip_w = (draw_rect.width() - 16.0).max(12.0);
            let pip_rect = Rect::from_center_size(
                Pos2::new(draw_rect.center().x, draw_rect.max.y - 2.5),
                Vec2::new(pip_w, 2.0),
            );
            painter.rect_filled(pip_rect, Rounding::same(1.0), p.accent);
        } else if resp.hovered() {
            painter.rect_filled(draw_rect, Rounding::same(p.radius), p.control_hover);
        }
        let fg = if active || resp.hovered() { p.ink } else { p.ink_mid };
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

/// Crisp WinUI 3 / Swiss Mono button.
/// `primary == true` uses solid accent with guaranteed high-contrast foreground (`accent_fg`).
pub fn action_btn(ui: &mut egui::Ui, label: &str, primary: bool, p: &Palette) -> bool {
    let font = if p.is_fluent {
        FontId::proportional(11.5)
    } else {
        FontId::monospace(10.5)
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), p.ink);
    let desired = Vec2::new(galley.size().x + 20.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    let draw_rect = rect.shrink(0.5);
    let (fill, stroke_col, fg) = if primary {
        let bg = if resp.hovered() {
            blend(p.accent, p.canvas, 0.14)
        } else {
            p.accent
        };
        (bg, bg, p.accent_fg)
    } else if resp.hovered() {
        (p.control_hover, p.rule_strong, p.ink)
    } else {
        (
            if p.is_fluent { p.control_bg } else { Color32::TRANSPARENT },
            p.hairline,
            if p.is_fluent { p.ink } else { p.ink_mid },
        )
    };
    painter.rect(
        draw_rect,
        Rounding::same(p.radius),
        fill,
        Stroke::new(1.0_f32, stroke_col),
    );
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    resp.clicked()
}

/// Compact inline table row button (22px tall, crisp unclipped rounding).
pub fn compact_btn(ui: &mut egui::Ui, label: &str, p: &Palette) -> bool {
    let font = if p.is_fluent {
        FontId::proportional(10.5)
    } else {
        FontId::monospace(9.5)
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), p.ink);
    let desired = Vec2::new(galley.size().x + 14.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    let draw_rect = rect.shrink(0.5);
    let (fill, stroke_col, fg) = if resp.hovered() {
        (p.control_hover, p.rule_strong, p.ink)
    } else {
        (
            if p.is_fluent { p.control_bg } else { Color32::TRANSPARENT },
            p.hairline,
            if p.is_fluent { p.ink } else { p.ink_mid },
        )
    };
    painter.rect(
        draw_rect,
        Rounding::same(p.radius),
        fill,
        Stroke::new(1.0_f32, stroke_col),
    );
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    resp.clicked()
}

/// Option / Toggle chip button: avoids heavy solid accent wash on multi-choice rows in Win11.
pub fn toggle_btn(ui: &mut egui::Ui, label: &str, active: bool, p: &Palette) -> bool {
    if !p.is_fluent {
        return action_btn(ui, label, active, p);
    }
    let font = FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), p.ink);
    let desired = Vec2::new(galley.size().x + 18.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    let draw_rect = rect.shrink(0.5);
    let (fill, border, fg) = if active {
        (p.selected_row, p.accent, p.ink)
    } else if resp.hovered() {
        (p.control_hover, p.rule_strong, p.ink)
    } else {
        (p.control_bg, p.hairline, p.ink_mid)
    };
    painter.rect(draw_rect, Rounding::same(p.radius), fill, Stroke::new(1.0_f32, border));
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    resp.clicked()
}

pub fn danger_btn(ui: &mut egui::Ui, label: &str, armed: bool, p: &Palette) -> bool {
    let font = if p.is_fluent {
        FontId::proportional(11.5)
    } else {
        FontId::monospace(10.5)
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), p.ink);
    let desired = Vec2::new(galley.size().x + 20.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    let draw_rect = rect.shrink(0.5);
    let (fill, border, fg) = if armed {
        (p.danger, p.danger, p.accent_fg)
    } else if resp.hovered() {
        (with_alpha(p.danger, 26), p.danger, p.ink)
    } else {
        (
            if p.is_fluent { p.control_bg } else { Color32::TRANSPARENT },
            p.hairline,
            if p.is_fluent { p.ink } else { p.ink_mid },
        )
    };
    painter.rect(draw_rect, Rounding::same(p.radius), fill, Stroke::new(1.0_f32, border));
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
    // Reserve a paint slot BEHIND the labels so hover fill never covers the text!
    let bg_idx = ui.painter().add(egui::Shape::Noop);

    let row_resp = Frame::none()
        .inner_margin(Margin::symmetric(2.0, 5.5))
        .show(ui, |ui| {
            ui.set_width(w);
            let key_w = 112.0_f32;
            let val_w = (w - key_w - 10.0).max(60.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(key_w, 18.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_width(key_w);
                        ui.set_max_width(key_w);
                        ui.add(
                            egui::Label::new(
                                RichText::new(key)
                                    .font(if p.is_fluent {
                                        FontId::proportional(11.0)
                                    } else {
                                        FontId::monospace(9.5)
                                    })
                                    .color(p.ink_dim),
                            )
                            .truncate(),
                        );
                    },
                );
                ui.allocate_ui_with_layout(
                    Vec2::new(val_w, 18.0),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.set_min_width(val_w);
                        ui.set_max_width(val_w);
                        ui.add(
                            egui::Label::new(RichText::new(value).monospace().size(11.0).color(p.ink))
                                .wrap(),
                        );
                    },
                );
            });
        })
        .response;

    let clicked = if copyable {
        let r = row_resp.interact(Sense::click());
        if r.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            ui.painter().set(
                bg_idx,
                egui::Shape::rect_filled(
                    r.rect.expand2(Vec2::new(4.0, 0.0)),
                    Rounding::same(p.radius),
                    p.hover,
                ),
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

/// Subtle warm amber heat-shading for Windows 11 (matching official Win11 Task Manager!)
/// and clean monochrome luminance shading for NOIR / PAPER. Never blue-on-blue!
pub fn heat_tint(ratio: f32, p: &Palette) -> Color32 {
    let r = ratio.clamp(0.0, 1.0);
    if r < 0.06 {
        return Color32::TRANSPARENT;
    }
    if r >= 0.45 {
        p.heat_high
    } else {
        p.heat_low
    }
}

pub fn draw_nav_icon(painter: &egui::Painter, rect: Rect, index: usize, color: Color32) {
    let s = Stroke::new(1.3_f32, color);
    let r = rect.shrink(1.5);
    match index {
        0 => {
            for k in 0..3 {
                let y = r.min.y + 2.0 + k as f32 * ((r.height() - 4.0) / 2.0);
                painter.line_segment([Pos2::new(r.min.x, y), Pos2::new(r.max.x, y)], s);
            }
        }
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
        3 => {
            painter.rect_stroke(r.shrink(0.5), Rounding::same(2.0), s);
            painter.line_segment([Pos2::new(r.center().x, r.max.y - 3.0), Pos2::new(r.center().x, r.min.y + 3.0)], s);
            painter.line_segment([Pos2::new(r.center().x - 2.5, r.min.y + 5.5), Pos2::new(r.center().x, r.min.y + 3.0)], s);
            painter.line_segment([Pos2::new(r.center().x + 2.5, r.min.y + 5.5), Pos2::new(r.center().x, r.min.y + 3.0)], s);
        }
        4 => {
            // Diagnostics / Insights: crisp precision radar scope
            let c = r.center();
            let rad = (r.width().min(r.height()) * 0.42).max(3.5);
            painter.circle_stroke(c, rad, s);
            painter.circle_filled(c, 1.3, color);
            painter.line_segment([Pos2::new(c.x, r.min.y), Pos2::new(c.x, c.y - rad + 1.5)], s);
            painter.line_segment([Pos2::new(c.x, c.y + rad - 1.5), Pos2::new(c.x, r.max.y)], s);
            painter.line_segment([Pos2::new(r.min.x, c.y), Pos2::new(c.x - rad + 1.5, c.y)], s);
            painter.line_segment([Pos2::new(c.x + rad - 1.5, c.y), Pos2::new(r.max.x, c.y)], s);
        }
        6 => {
            // Hardware: crisp CPU chip / chassis die icon
            let inner = r.shrink(2.5);
            painter.rect_stroke(inner, Rounding::same(1.5), s);
            for offset in [-2.5_f32, 2.5] {
                painter.line_segment([Pos2::new(inner.center().x + offset, r.min.y), Pos2::new(inner.center().x + offset, inner.min.y)], s);
                painter.line_segment([Pos2::new(inner.center().x + offset, inner.max.y), Pos2::new(inner.center().x + offset, r.max.y)], s);
                painter.line_segment([Pos2::new(r.min.x, inner.center().y + offset), Pos2::new(inner.min.x, inner.center().y + offset)], s);
                painter.line_segment([Pos2::new(inner.max.x, inner.center().y + offset), Pos2::new(r.max.x, inner.center().y + offset)], s);
            }
        }
        7 => {
            // Devices & Adapters: crisp peripheral hub / connector icon
            let cx = r.center().x;
            painter.line_segment([Pos2::new(cx, r.min.y + 1.0), Pos2::new(cx, r.max.y - 2.0)], s);
            painter.circle_filled(Pos2::new(cx, r.max.y - 2.0), 1.8, color);
            painter.line_segment([Pos2::new(cx, r.center().y + 1.5), Pos2::new(r.min.x + 2.0, r.center().y - 1.5)], s);
            painter.line_segment([Pos2::new(cx, r.center().y), Pos2::new(r.max.x - 2.0, r.center().y - 3.0)], s);
            painter.circle_filled(Pos2::new(r.min.x + 2.0, r.center().y - 2.0), 1.4, color);
            painter.circle_filled(Pos2::new(r.max.x - 2.0, r.center().y - 3.5), 1.4, color);
        }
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
