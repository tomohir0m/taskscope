use crate::devices::{DriveMediaType, NetworkAdapterDetail, PhysicalDriveInfo};
use crate::monitor::{format_rate_kbs, MonitorSnapshot};
use crate::store::{ChassisFormFactor, PerfVizMode};
use crate::theme::{blend, with_alpha, Palette};
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Shape, Stroke, Vec2};
use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChassisPart {
    Cpu,
    Gpu,
    Ram,
    Storage,
    Hdd,
    Psu,
    FrontFans,
    RearFan,
    Network,
    Battery,
}

impl ChassisPart {
    pub fn label(&self, ja: bool) -> &'static str {
        if ja {
            match self {
                Self::Cpu => "CPU プロセッサ",
                Self::Gpu => "GPU グラフィックボード",
                Self::Ram => "メモリ (RAM)",
                Self::Storage => "NVMe / SSD ストレージ",
                Self::Hdd => "HDD ストレージ",
                Self::Psu => "電源ユニット (PSU)",
                Self::FrontFans => "吸気ファン",
                Self::RearFan => "排気ファン / 冷却",
                Self::Network => "ネットワーク I/O",
                Self::Battery => "バッテリー / 電源",
            }
        } else {
            match self {
                Self::Cpu => "CPU PROCESSOR",
                Self::Gpu => "GRAPHICS CARD (GPU)",
                Self::Ram => "SYSTEM MEMORY (RAM)",
                Self::Storage => "NVMe / SSD STORAGE",
                Self::Hdd => "HARD DISK DRIVE (HDD)",
                Self::Psu => "POWER SUPPLY (PSU)",
                Self::FrontFans => "INTAKE FANS",
                Self::RearFan => "EXHAUST / COOLING",
                Self::Network => "NETWORK I/O",
                Self::Battery => "BATTERY / POWER",
            }
        }
    }

    pub fn target_perf_mode(&self) -> Option<PerfVizMode> {
        match self {
            Self::Cpu => Some(PerfVizMode::Cores),
            Self::Gpu => Some(PerfVizMode::Gpu),
            Self::Ram => Some(PerfVizMode::Memory),
            Self::Storage | Self::Hdd => Some(PerfVizMode::Io),
            Self::Psu | Self::FrontFans | Self::RearFan | Self::Battery => {
                Some(PerfVizMode::ThermalsPower)
            }
            Self::Network => None,
        }
    }
}

#[derive(Debug, Default)]
pub struct ChassisInteraction {
    pub hovered_part: Option<ChassisPart>,
    pub clicked_part: Option<ChassisPart>,
    pub hover_telemetry: Option<String>,
}

pub struct ChassisContext<'a> {
    pub snap: &'a MonitorSnapshot,
    pub drives: &'a [PhysicalDriveInfo],
    pub net_adapters: &'a [NetworkAdapterDetail],
    pub yen_per_kwh: f32,
    pub anim_time: f64,
    pub selected_part: Option<ChassisPart>,
    pub hover_pos: Option<Pos2>,
    pub clicked_pos: Option<Pos2>,
    pub ja: bool,
    pub p: &'a Palette,
}

/// Extensible entry point for rendering any registered PC / Mac form-factor visual cutaway.
/// Draws directly onto the stage without redundant nested frames.
pub fn draw_chassis_stage(
    painter: &egui::Painter,
    area: Rect,
    form: ChassisFormFactor,
    ctx: &ChassisContext<'_>,
) -> ChassisInteraction {
    let resolved = form.resolve();
    match resolved {
        ChassisFormFactor::Auto | ChassisFormFactor::DesktopAtx => {
            draw_desktop_atx(painter, area, ctx)
        }
        ChassisFormFactor::Laptop => draw_laptop(painter, area, ctx),
        ChassisFormFactor::MacMini => draw_mac_mini(painter, area, ctx),
        ChassisFormFactor::MacStudio => draw_mac_studio(painter, area, ctx),
        ChassisFormFactor::MacPro => draw_mac_pro(painter, area, ctx),
        ChassisFormFactor::IMac => draw_imac(painter, area, ctx),
        ChassisFormFactor::MacBookPro => draw_macbook_pro(painter, area, ctx),
        ChassisFormFactor::MacBookAir => draw_macbook_air(painter, area, ctx),
    }
}

// ---------------------------------------------------------------------------
// Hardware Parsing & Visual Primitives
// ---------------------------------------------------------------------------

/// Computes a smooth 0.0..=1.0 "working hard / running hot" thermal stress factor.
fn system_heat_intensity(snap: &MonitorSnapshot) -> f32 {
    let tp = &snap.thermal_power;
    let load_heat = ((snap.cpu_total_pct.max(snap.gpu.util_pct) - 42.0) / 50.0).clamp(0.0, 1.0);
    let max_temp = tp.cpu_temp_c.max(tp.gpu_temp_c.unwrap_or(0.0));
    let temp_heat = ((max_temp - 58.0) / 30.0).clamp(0.0, 1.0);
    let pwr_heat = ((tp.total_watts - 160.0) / 220.0).clamp(0.0, 1.0);
    (load_heat * 0.45 + temp_heat * 0.40 + pwr_heat * 0.15).clamp(0.0, 1.0)
}

fn thermal_color(temp_c: f32, p: &Palette) -> Color32 {
    if temp_c >= 78.0 {
        Color32::from_rgb(238, 72, 68)
    } else if temp_c >= 64.0 {
        p.warn
    } else {
        p.accent
    }
}

/// Parses GPU model string into authentic `(brand_line, model_short, brand_accent_color)`.
fn parse_gpu_branding(raw: &str) -> (String, String, Color32) {
    let up = raw.to_uppercase();
    let clean = raw
        .replace("NVIDIA ", "")
        .replace("GeForce ", "")
        .replace("AMD ", "")
        .replace("Intel(R) ", "")
        .replace("Intel ", "");

    if up.contains("RTX") {
        let model = up
            .split("RTX")
            .nth(1)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| truncate(&clean, 14));
        (
            "GEFORCE RTX".into(),
            truncate(&model, 16),
            Color32::from_rgb(118, 185, 0),
        )
    } else if up.contains("GTX") {
        let model = up
            .split("GTX")
            .nth(1)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| truncate(&clean, 14));
        (
            "GEFORCE GTX".into(),
            truncate(&model, 16),
            Color32::from_rgb(118, 185, 0),
        )
    } else if up.contains("RADEON") || up.contains("RX ") {
        let model = up
            .split("RADEON")
            .nth(1)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| truncate(&clean, 14));
        (
            "RADEON".into(),
            truncate(&model, 16),
            Color32::from_rgb(230, 56, 62),
        )
    } else if up.contains("ARC") {
        (
            "INTEL ARC".into(),
            truncate(&clean, 16),
            Color32::from_rgb(0, 166, 255),
        )
    } else if up.contains("APPLE") || up.contains("M1") || up.contains("M2") || up.contains("M3") || up.contains("M4") {
        (
            "APPLE GPU".into(),
            truncate(&clean, 18),
            Color32::from_rgb(160, 178, 204),
        )
    } else {
        (
            "GPU".into(),
            truncate(&clean, 18),
            Color32::from_rgb(115, 160, 220),
        )
    }
}

/// Parses CPU brand string into concise die-engraved badge `(vendor_line, chip_code)`.
fn parse_cpu_engraving(raw: &str) -> (String, String) {
    let up = raw.to_uppercase();
    if up.contains("APPLE M") {
        let chip = raw.trim().to_string();
        return ("APPLE SILICON".into(), truncate(&chip, 16));
    }
    if up.contains("RYZEN") {
        let code = raw
            .split_whitespace()
            .skip_while(|w| !w.eq_ignore_ascii_case("ryzen"))
            .take(3)
            .collect::<Vec<_>>()
            .join(" ");
        return ("AMD".into(), truncate(&code, 16));
    }
    if up.contains("CORE") {
        let code = raw
            .split_whitespace()
            .find(|w| {
                let l = w.to_lowercase();
                l.starts_with("i9")
                    || l.starts_with("i7")
                    || l.starts_with("i5")
                    || l.starts_with("i3")
                    || l.contains("ultra")
            })
            .unwrap_or("CORE");
        return ("INTEL CORE".into(), truncate(code, 16));
    }
    if up.contains("XEON") {
        return ("INTEL XEON".into(), truncate(raw, 14));
    }
    ("CPU".into(), truncate(raw, 14))
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Draws the single outer chassis silhouette with dynamic red thermal glow when PC works hard.
fn draw_chassis_shell(
    painter: &egui::Painter,
    rect: Rect,
    rounding: f32,
    heat: f32,
    anim_time: f64,
    p: &Palette,
) {
    let hot_red = Color32::from_rgb(238, 62, 58);
    if heat > 0.08 {
        let pulse = 0.72 + 0.28 * ((anim_time * 3.2).sin() as f32 * 0.5 + 0.5);
        let alpha_outer = (heat * pulse * 46.0).round() as u8;
        let alpha_inner = (heat * pulse * 85.0).round() as u8;
        painter.rect_stroke(
            rect.expand(5.0),
            Rounding::same(rounding + 4.0),
            Stroke::new(4.0_f32, with_alpha(hot_red, alpha_outer)),
        );
        painter.rect_stroke(
            rect.expand(1.5),
            Rounding::same(rounding + 1.5),
            Stroke::new(2.0_f32, with_alpha(hot_red, alpha_inner)),
        );
    }

    let shell_border = if heat > 0.15 {
        blend(p.rule_strong, hot_red, (heat * 0.85).clamp(0.0, 0.9))
    } else {
        p.rule_strong
    };
    let shell_fill = if heat > 0.25 {
        blend(p.surface, hot_red, (heat - 0.25) * 0.10)
    } else {
        p.surface
    };

    painter.rect(
        rect,
        Rounding::same(rounding),
        shell_fill,
        Stroke::new(2.0_f32, shell_border),
    );
}

/// Unified interactive part container: ONE exact `Rect` for background, border, and hit-testing!
#[allow(clippy::too_many_arguments)]
fn draw_part_card(
    painter: &egui::Painter,
    rect: Rect,
    part: ChassisPart,
    ctx: &ChassisContext<'_>,
    fill: Color32,
    base_stroke: Color32,
    rounding: f32,
    telemetry: String,
    out: &mut ChassisInteraction,
) -> bool {
    let hovered = ctx.hover_pos.map(|hp| rect.contains(hp)).unwrap_or(false);
    let selected = ctx.selected_part == Some(part);
    if hovered {
        out.hovered_part = Some(part);
        out.hover_telemetry = Some(telemetry);
    }
    if ctx.clicked_pos.map(|cp| rect.contains(cp)).unwrap_or(false) {
        out.clicked_part = Some(part);
    }

    let eff_fill = if selected {
        blend(fill, ctx.p.accent, 0.12)
    } else if hovered {
        blend(fill, ctx.p.ink, 0.06)
    } else {
        fill
    };
    let stroke_col = if selected || hovered {
        ctx.p.accent
    } else {
        base_stroke
    };
    let stroke_w = if selected {
        2.0_f32
    } else if hovered {
        1.6_f32
    } else {
        1.0_f32
    };
    painter.rect(
        rect,
        Rounding::same(rounding),
        eff_fill,
        Stroke::new(stroke_w, stroke_col),
    );
    selected || hovered
}

fn draw_spinning_fan(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    angle: f32,
    accent: Color32,
    p: &Palette,
) {
    let r = radius.max(8.0);
    painter.circle(
        center,
        r,
        with_alpha(p.canvas, if p.is_dark { 190 } else { 225 }),
        Stroke::new(1.1_f32, p.rule_strong),
    );
    let blades = 7usize;
    let blade_col = with_alpha(accent, if p.is_dark { 195 } else { 175 });
    for i in 0..blades {
        let a0 = angle + (i as f32 / blades as f32) * TAU;
        let a1 = a0 + 0.34;
        let inner = Pos2::new(center.x + a0.cos() * (r * 0.27), center.y + a0.sin() * (r * 0.27));
        let outer0 = Pos2::new(center.x + a0.cos() * (r * 0.86), center.y + a0.sin() * (r * 0.86));
        let outer1 = Pos2::new(center.x + a1.cos() * (r * 0.80), center.y + a1.sin() * (r * 0.80));
        painter.add(Shape::convex_polygon(
            vec![inner, outer0, outer1],
            blade_col,
            Stroke::NONE,
        ));
    }
    painter.circle(center, (r * 0.25).max(3.0), p.surface, Stroke::new(1.0_f32, accent));
}

/// Hardware-authentic CPU Silicon Package & Metallic IHS (NO fan!)
fn draw_cpu_ihs(
    painter: &egui::Painter,
    rect: Rect,
    ctx: &ChassisContext<'_>,
    out: &mut ChassisInteraction,
) {
    let snap = ctx.snap;
    let tp = &snap.thermal_power;
    let p = ctx.p;
    let cpu_col = thermal_color(tp.cpu_temp_c, p);
    let hot_load = ((snap.cpu_total_pct - 55.0) / 45.0).clamp(0.0, 1.0);
    let hot_red = Color32::from_rgb(238, 68, 62);

    // Fiberglass green/slate PCB substrate outer card (exact hitbox!)
    let substrate_base = if p.is_dark {
        Color32::from_rgb(26, 44, 38)
    } else {
        Color32::from_rgb(218, 232, 224)
    };
    let substrate_fill = if hot_load > 0.1 {
        blend(substrate_base, hot_red, hot_load * 0.22)
    } else {
        substrate_base
    };

    draw_part_card(
        painter,
        rect,
        ChassisPart::Cpu,
        ctx,
        substrate_fill,
        if hot_load > 0.25 { hot_red } else { cpu_col },
        5.0,
        format!(
            "CPU · {:.1}% · {:.0}°C · {:.0}W · {} MHz",
            snap.cpu_total_pct, tp.cpu_temp_c, tp.cpu_watts, snap.cpu_freq_mhz
        ),
        out,
    );

    // Gold Pin-1 alignment triangle in bottom-left of substrate
    let tri = vec![
        Pos2::new(rect.min.x + 4.0, rect.max.y - 4.0),
        Pos2::new(rect.min.x + 12.0, rect.max.y - 4.0),
        Pos2::new(rect.min.x + 4.0, rect.max.y - 12.0),
    ];
    painter.add(Shape::convex_polygon(
        tri,
        Color32::from_rgb(218, 178, 72),
        Stroke::NONE,
    ));

    // Metallic beveled Integrated Heat Spreader (IHS) centered inside substrate
    let ihs = rect.shrink2(Vec2::new(
        (rect.width() * 0.10).clamp(6.0, 12.0),
        (rect.height() * 0.10).clamp(6.0, 12.0),
    ));
    let ihs_fill = if p.is_dark {
        blend(Color32::from_rgb(66, 72, 82), hot_red, hot_load * 0.26)
    } else {
        blend(Color32::from_rgb(210, 215, 222), hot_red, hot_load * 0.20)
    };
    let ihs_stroke = if hot_load > 0.25 {
        blend(p.rule_strong, hot_red, 0.7)
    } else {
        p.rule_strong
    };
    painter.rect(ihs, Rounding::same(6.0), ihs_fill, Stroke::new(1.2_f32, ihs_stroke));

    // Subtle metallic side mounting tabs on IHS
    let tab_h = (ihs.height() * 0.34).clamp(12.0, 26.0);
    let ltab = Rect::from_center_size(Pos2::new(ihs.min.x - 1.5, ihs.center().y), Vec2::new(4.0, tab_h));
    let rtab = Rect::from_center_size(Pos2::new(ihs.max.x + 1.5, ihs.center().y), Vec2::new(4.0, tab_h));
    painter.rect_filled(ltab, Rounding::same(1.0), ihs_fill);
    painter.rect_filled(rtab, Rounding::same(1.0), ihs_fill);

    // Laser-etched vendor & chip code on IHS
    let (vendor, chip) = parse_cpu_engraving(&snap.cpu_brand);
    painter.text(
        Pos2::new(ihs.center().x, ihs.min.y + ihs.height() * 0.20),
        Align2::CENTER_CENTER,
        vendor,
        FontId::monospace(8.0),
        p.ink_dim,
    );
    painter.text(
        Pos2::new(ihs.center().x, ihs.min.y + ihs.height() * 0.37),
        Align2::CENTER_CENTER,
        chip,
        FontId::monospace(9.5),
        p.ink,
    );
    painter.text(
        Pos2::new(ihs.center().x, ihs.min.y + ihs.height() * 0.58),
        Align2::CENTER_CENTER,
        format!("{:.0}% · {:.0}°C", snap.cpu_total_pct, tp.cpu_temp_c),
        FontId::monospace(10.5),
        if hot_load > 0.35 { hot_red } else { p.ink },
    );

    // Live per-core micro activity bars along bottom edge of IHS
    let cores = &snap.cpu_per_core;
    if !cores.is_empty() && ihs.height() >= 68.0 {
        let bar_area = Rect::from_min_max(
            Pos2::new(ihs.min.x + 8.0, ihs.max.y - 16.0),
            Pos2::new(ihs.max.x - 8.0, ihs.max.y - 6.0),
        );
        let n = cores.len().min(16);
        let gap = 2.0_f32;
        let bw = ((bar_area.width() - gap * (n.saturating_sub(1) as f32)) / n as f32).max(2.0);
        for (i, &pct) in cores.iter().take(n).enumerate() {
            let x = bar_area.min.x + i as f32 * (bw + gap);
            let h = ((pct / 100.0).clamp(0.12, 1.0)) * bar_area.height();
            let col = if pct >= 80.0 {
                hot_red
            } else if pct >= 55.0 {
                p.warn
            } else {
                p.accent
            };
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(x, bar_area.max.y - h),
                    Pos2::new((x + bw).min(bar_area.max.x), bar_area.max.y),
                ),
                Rounding::same(1.0),
                col,
            );
        }
    }
}

/// Hardware-authentic Graphics Card with brand logo (GEFORCE RTX / GTX / RADEON / ARC),
/// LED accent lightbar, spinning shroud fans, and unified hitbox = border!
fn draw_gpu_shroud(
    painter: &egui::Painter,
    rect: Rect,
    ctx: &ChassisContext<'_>,
    show_fans: bool,
    out: &mut ChassisInteraction,
) {
    let gpu = &ctx.snap.gpu;
    let tp = &ctx.snap.thermal_power;
    let p = ctx.p;
    let gpu_temp = gpu.temp_c.unwrap_or(tp.cpu_temp_c);
    let gpu_col = thermal_color(gpu_temp, p);
    let hot_load = ((gpu.util_pct - 55.0) / 45.0).clamp(0.0, 1.0);
    let hot_red = Color32::from_rgb(238, 68, 62);
    let (brand, model, brand_accent) = parse_gpu_branding(&gpu.name);

    let shroud_base = if p.is_dark {
        Color32::from_rgb(30, 33, 39)
    } else {
        Color32::from_rgb(228, 232, 238)
    };
    let shroud_fill = if hot_load > 0.15 {
        blend(shroud_base, hot_red, hot_load * 0.18)
    } else {
        shroud_base
    };

    draw_part_card(
        painter,
        rect,
        ChassisPart::Gpu,
        ctx,
        shroud_fill,
        if hot_load > 0.3 { hot_red } else { p.rule_strong },
        6.0,
        format!(
            "{} · {:.1}% · VRAM {:.0}/{:.0} MB · {:.0}°C · {:.0}W",
            gpu.name, gpu.util_pct, gpu.vram_used_mb, gpu.vram_total_mb, gpu_temp, tp.gpu_watts
        ),
        out,
    );

    // Top illuminated brand LED lightbar (inside exact rect)
    let led_col = if hot_load > 0.55 { hot_red } else { brand_accent };
    painter.rect_filled(
        Rect::from_min_size(
            Pos2::new(rect.min.x + 8.0, rect.min.y + 3.0),
            Vec2::new((rect.width() - 16.0).max(16.0), 3.0),
        ),
        Rounding::same(1.5),
        led_col,
    );

    // Metallic brand logo & model typography on left side
    let text_x = rect.min.x + 12.0;
    painter.text(
        Pos2::new(text_x, rect.min.y + 18.0),
        Align2::LEFT_CENTER,
        &brand,
        FontId::monospace(10.5),
        led_col,
    );
    painter.text(
        Pos2::new(text_x, rect.min.y + 34.0),
        Align2::LEFT_CENTER,
        &model,
        FontId::proportional(11.5),
        p.ink,
    );

    let stats_line = if gpu.vram_total_mb > 0.0 {
        format!(
            "{:.0}% · {:.0}°C · {:.0}W · {:.1}/{:.0}G",
            gpu.util_pct,
            gpu_temp,
            tp.gpu_watts,
            gpu.vram_used_mb / 1024.0,
            gpu.vram_total_mb / 1024.0
        )
    } else {
        format!("{:.0}% · {:.0}°C · {:.0}W", gpu.util_pct, gpu_temp, tp.gpu_watts)
    };
    painter.text(
        Pos2::new(text_x, rect.max.y - 16.0),
        Align2::LEFT_CENTER,
        stats_line,
        FontId::monospace(9.0),
        gpu_col,
    );

    // Optional twin shroud fans on the right side of the exact GPU card
    if show_fans && rect.width() >= 210.0 && rect.height() >= 64.0 {
        let fr = ((rect.height() * 0.30).min(rect.width() * 0.11)).clamp(14.0, 26.0);
        let fan_spd = (gpu.fan_pct.unwrap_or(28.0) as f64 / 14.0).clamp(0.8, 9.5);
        let cy = rect.center().y + 1.0;
        let f2_x = rect.max.x - fr - 14.0;
        let f1_x = f2_x - fr * 2.35;
        if f1_x - fr > rect.min.x + rect.width() * 0.44 {
            draw_spinning_fan(
                painter,
                Pos2::new(f1_x, cy),
                fr,
                (ctx.anim_time * fan_spd) as f32,
                led_col,
                p,
            );
            draw_spinning_fan(
                painter,
                Pos2::new(f2_x, cy),
                fr,
                -(ctx.anim_time * fan_spd * 0.96) as f32,
                led_col,
                p,
            );
        }
    }

    // Crisp VRAM fill line at bottom edge
    if gpu.vram_total_mb > 0.0 {
        let ratio = (gpu.vram_used_mb / gpu.vram_total_mb).clamp(0.0, 1.0) as f32;
        let bar = Rect::from_min_size(
            Pos2::new(rect.min.x + 8.0, rect.max.y - 6.0),
            Vec2::new((rect.width() - 16.0).max(8.0), 3.0),
        );
        painter.rect_filled(bar, Rounding::same(1.5), p.hairline);
        painter.rect_filled(
            Rect::from_min_size(bar.min, Vec2::new(bar.width() * ratio, bar.height())),
            Rounding::same(1.5),
            led_col,
        );
    }
}

/// Sleek M.2 NVMe / SSD module (NO round dot indicator!)
fn draw_nvme_ssd(
    painter: &egui::Painter,
    rect: Rect,
    ctx: &ChassisContext<'_>,
    out: &mut ChassisInteraction,
) {
    let snap = ctx.snap;
    let p = ctx.p;
    let disk_rate = snap.disk_read_kbs + snap.disk_write_kbs;
    let ssd_drive = ctx
        .drives
        .iter()
        .find(|d| matches!(d.media_type, DriveMediaType::Nvme | DriveMediaType::Ssd));
    let label = ssd_drive
        .map(|d| format!("{} · {}", d.media_type.label(), truncate(&d.model, 18)))
        .unwrap_or_else(|| "NVMe / SSD".into());
    let temp_str = ssd_drive
        .and_then(|d| d.temp_c)
        .or(snap.thermal_power.ssd_temp_c)
        .map(|t| format!(" · {:.0}°C", t))
        .unwrap_or_default();

    draw_part_card(
        painter,
        rect,
        ChassisPart::Storage,
        ctx,
        p.card,
        p.hairline,
        4.0,
        format!("{}{} · {}", label, temp_str, format_rate_kbs(disk_rate)),
        out,
    );

    // Subtle NAND chip rectangles along the stick (NO circle!)
    let chip_col = with_alpha(p.ink_dim, 45);
    let chip_h = (rect.height() - 10.0).clamp(8.0, 18.0);
    let chip_y = rect.center().y - chip_h * 0.5;
    for i in 0..2 {
        let cx = rect.max.x - 18.0 - i as f32 * 16.0;
        if cx > rect.center().x + 20.0 {
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(cx, chip_y), Vec2::new(12.0, chip_h)),
                Rounding::same(1.5),
                chip_col,
            );
        }
    }

    painter.text(
        Pos2::new(rect.min.x + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        format!("M.2 {}{}  ·  {}", ssd_drive.map(|d| d.media_type.label()).unwrap_or("SSD"), temp_str, format_rate_kbs(disk_rate)),
        FontId::monospace(8.5),
        p.ink,
    );
}

/// 3.5" / 2.5" HDD Enclosure Card (only drawn when physical HDDs exist!)
fn draw_hdd_cage(
    painter: &egui::Painter,
    rect: Rect,
    hdds: &[&PhysicalDriveInfo],
    ctx: &ChassisContext<'_>,
    out: &mut ChassisInteraction,
) {
    let p = ctx.p;
    let first = hdds[0];
    let temp_s = first
        .temp_c
        .map(|t| format!(" · {:.0}°C", t))
        .unwrap_or_default();
    let count_s = if hdds.len() > 1 {
        format!(" (+{})", hdds.len() - 1)
    } else {
        String::new()
    };

    draw_part_card(
        painter,
        rect,
        ChassisPart::Hdd,
        ctx,
        p.card,
        p.hairline,
        4.0,
        format!(
            "HDD{} · {} ({:.0} GB{})",
            count_s, first.model, first.size_gb, temp_s
        ),
        out,
    );

    // Subtle metallic platter + actuator arm icon on left
    let pr = (rect.height() * 0.34).clamp(9.0, 16.0);
    let pc = Pos2::new(rect.min.x + pr + 10.0, rect.center().y);
    painter.circle_stroke(pc, pr, Stroke::new(1.1_f32, p.rule_strong));
    painter.circle_stroke(pc, pr * 0.35, Stroke::new(0.9_f32, p.ink_dim));
    painter.line_segment(
        [Pos2::new(pc.x + pr * 0.85, pc.y + pr * 0.65), Pos2::new(pc.x + pr * 0.15, pc.y - pr * 0.15)],
        Stroke::new(1.3_f32, p.accent),
    );

    let tx = pc.x + pr + 10.0;
    painter.text(
        Pos2::new(tx, rect.center().y - 7.0),
        Align2::LEFT_CENTER,
        format!("HDD{} · {:.0} GB{}", count_s, first.size_gb, temp_s),
        FontId::monospace(9.0),
        p.ink,
    );
    painter.text(
        Pos2::new(tx, rect.center().y + 7.0),
        Align2::LEFT_CENTER,
        truncate(&first.model, 22),
        FontId::monospace(8.0),
        p.ink_dim,
    );
}

/// Network I/O visual: detects Wi-Fi vs Wired LAN and renders wireless arcs OR RJ-45 jack + live packet traffic!
fn draw_network_module(
    painter: &egui::Painter,
    rect: Rect,
    ctx: &ChassisContext<'_>,
    out: &mut ChassisInteraction,
) {
    let snap = ctx.snap;
    let p = ctx.p;

    let active_net = ctx
        .net_adapters
        .iter()
        .find(|n| n.connected && !n.gateway.is_empty())
        .or_else(|| ctx.net_adapters.iter().find(|n| n.connected && !n.ipv4.is_empty()))
        .or_else(|| ctx.net_adapters.iter().find(|n| n.connected));

    let is_wifi = active_net.map(|n| n.is_wifi).unwrap_or_else(|| {
        snap.networks.iter().any(|n| {
            let l = n.name.to_lowercase();
            (l.contains("wi-fi") || l.contains("wlan") || l.contains("wireless"))
                && (n.rx_kbs + n.tx_kbs > 0.1 || n.total_rx_mb > 1.0)
        })
    });

    let total_kbs = snap.net_rx_kbs + snap.net_tx_kbs;
    let active_pulse = ((ctx.anim_time * (2.5 + (total_kbs as f64 / 200.0).min(8.0))).sin() * 0.5 + 0.5) as f32;
    let mode_tag = if is_wifi {
        active_net
            .and_then(|n| n.ssid.as_ref())
            .map(|s| format!("Wi-Fi · {}", truncate(s, 14)))
            .unwrap_or_else(|| "Wi-Fi (無線)".into())
    } else {
        active_net
            .filter(|n| !n.link_speed.is_empty())
            .map(|n| format!("LAN · {}", n.link_speed))
            .unwrap_or_else(|| "Ethernet (有線LAN)".into())
    };

    draw_part_card(
        painter,
        rect,
        ChassisPart::Network,
        ctx,
        p.card,
        p.hairline,
        4.0,
        format!(
            "{} · ↓{} ↑{}",
            mode_tag,
            format_rate_kbs(snap.net_rx_kbs),
            format_rate_kbs(snap.net_tx_kbs)
        ),
        out,
    );

    // Left icon: Wi-Fi concentric arcs OR RJ-45 Ethernet port with blinking link/activity LEDs
    let icon_x = rect.min.x + 18.0;
    let icon_y = rect.center().y;
    if is_wifi {
        let base = Pos2::new(icon_x, icon_y + 7.0);
        painter.circle_filled(base, 2.2, p.accent);
        for (i, rad) in [6.0_f32, 10.5, 15.0].iter().enumerate() {
            let mut pts = Vec::with_capacity(9);
            for s in 0..=8 {
                let ang = -std::f32::consts::FRAC_PI_2 - 0.65 + (s as f32 / 8.0) * 1.30;
                pts.push(Pos2::new(base.x + ang.cos() * rad, base.y + ang.sin() * rad));
            }
            let col = if i == 2 && total_kbs > 1.0 {
                with_alpha(p.accent, (120.0 + active_pulse * 135.0) as u8)
            } else {
                p.accent
            };
            painter.add(Shape::line(pts, Stroke::new(1.3_f32, col)));
        }
    } else {
        // RJ-45 socket icon
        let jack = Rect::from_center_size(Pos2::new(icon_x, icon_y), Vec2::new(20.0, 18.0));
        painter.rect(jack, Rounding::same(2.0), p.well, Stroke::new(1.1_f32, p.rule_strong));
        // Link green LED + Activity amber LED blinking with traffic
        let green = Color32::from_rgb(66, 198, 108);
        let amber = Color32::from_rgb(240, 178, 42);
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(jack.min.x + 2.5, jack.min.y + 2.5), Vec2::new(4.0, 3.0)),
            Rounding::ZERO,
            green,
        );
        let act_alpha = if total_kbs > 0.5 {
            (90.0 + active_pulse * 165.0) as u8
        } else {
            45
        };
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(jack.max.x - 6.5, jack.min.y + 2.5), Vec2::new(4.0, 3.0)),
            Rounding::ZERO,
            with_alpha(amber, act_alpha),
        );
        // Copper pins at bottom of jack
        for k in 0..4 {
            let px = jack.min.x + 4.5 + k as f32 * 3.5;
            painter.line_segment(
                [Pos2::new(px, jack.max.y - 6.0), Pos2::new(px, jack.max.y - 2.0)],
                Stroke::new(1.0_f32, Color32::from_rgb(205, 168, 72)),
            );
        }
    }

    // Center-right: Connection label + RX/TX traffic rates
    let tx = rect.min.x + 36.0;
    painter.text(
        Pos2::new(tx, rect.center().y - 7.0),
        Align2::LEFT_CENTER,
        truncate(&mode_tag, 20),
        FontId::monospace(8.5),
        p.ink,
    );
    painter.text(
        Pos2::new(tx, rect.center().y + 7.0),
        Align2::LEFT_CENTER,
        format!(
            "↓{}  ↑{}",
            format_rate_kbs(snap.net_rx_kbs),
            format_rate_kbs(snap.net_tx_kbs)
        ),
        FontId::monospace(8.5),
        p.ink_mid,
    );

    // Mini packet pulse bars on far right
    if rect.width() >= 155.0 {
        let rx_n = ((snap.net_rx_kbs.log10().max(0.0) / 4.5) as f32).clamp(0.08, 1.0);
        let tx_n = ((snap.net_tx_kbs.log10().max(0.0) / 4.5) as f32).clamp(0.08, 1.0);
        let bx = rect.max.x - 18.0;
        let bh = (rect.height() - 12.0).clamp(10.0, 22.0);
        let by = rect.center().y + bh * 0.5;
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(bx, by - bh * rx_n), Pos2::new(bx + 5.0, by)),
            Rounding::same(1.0),
            p.accent,
        );
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(bx + 7.0, by - bh * tx_n), Pos2::new(bx + 12.0, by)),
            Rounding::same(1.0),
            p.ink_mid,
        );
    }
}

/// Minimal clean top summary line (NO cheesy explanatory text!)
fn draw_minimal_header(
    painter: &egui::Painter,
    area: Rect,
    title: &str,
    ctx: &ChassisContext<'_>,
) {
    let tp = &ctx.snap.thermal_power;
    let yen_h = (tp.total_watts / 1000.0) * ctx.yen_per_kwh;
    let p = ctx.p;
    let left = if !ctx.snap.detected_model.is_empty() {
        truncate(&ctx.snap.detected_model, 52)
    } else {
        title.to_string()
    };
    painter.text(
        Pos2::new(area.min.x + 2.0, area.min.y + 8.0),
        Align2::LEFT_CENTER,
        left,
        FontId::proportional(11.0),
        p.ink,
    );
    painter.text(
        Pos2::new(area.max.x - 2.0, area.min.y + 8.0),
        Align2::RIGHT_CENTER,
        format!("{:.0} W  ·  ¥{:.2}/h", tp.total_watts, yen_h),
        FontId::monospace(10.0),
        p.ink_mid,
    );
}

// ---------------------------------------------------------------------------
// 1. Desktop ATX Tower (Side-Panel-Removed, Realistic Parts, HDD Support, Thermal Glow)
// ---------------------------------------------------------------------------
fn draw_desktop_atx(
    painter: &egui::Painter,
    area: Rect,
    ctx: &ChassisContext<'_>,
) -> ChassisInteraction {
    let mut out = ChassisInteraction::default();
    let snap = ctx.snap;
    let tp = &snap.thermal_power;
    let p = ctx.p;
    let heat = system_heat_intensity(snap);
    let yen_h = (tp.total_watts / 1000.0) * ctx.yen_per_kwh;

    draw_minimal_header(painter, area, &snap.host_name, ctx);

    let aspect = 1.28_f32;
    let avail_w = (area.width() - 16.0).max(260.0);
    let avail_h = (area.height() - 30.0).max(220.0);
    let (cw, ch) = if avail_w / avail_h > aspect {
        (avail_h * aspect, avail_h)
    } else {
        (avail_w, avail_w / aspect)
    };
    let chassis = Rect::from_center_size(
        Pos2::new(area.center().x, area.min.y + 22.0 + avail_h * 0.5),
        Vec2::new(cw, ch),
    );

    // Single outer case shell with dynamic red heat glow
    draw_chassis_shell(painter, chassis, 10.0, heat, ctx.anim_time, p);
    let inner = chassis.shrink(12.0);

    // Layout columns: Left = Rear Fan + Net I/O, Middle = CPU IHS + RAM + NVMe + GPU + PSU/HDD, Right = Front Intake Fans
    let rear_w = (inner.width() * 0.14).clamp(48.0, 74.0);
    let front_w = (inner.width() * 0.14).clamp(48.0, 74.0);
    let gap = 10.0_f32;

    let mid_l = inner.min.x + rear_w + gap;
    let mid_r = inner.max.x - front_w - gap;
    let mid_w = (mid_r - mid_l).max(160.0);

    // Rear Exhaust Fan (top-left)
    let rear_fan_h = (inner.height() * 0.28).clamp(56.0, 96.0);
    let rear_fan_r = Rect::from_min_size(inner.min, Vec2::new(rear_w, rear_fan_h));
    draw_part_card(
        painter,
        rear_fan_r,
        ChassisPart::RearFan,
        ctx,
        p.card,
        p.hairline,
        5.0,
        format!("排気ファン · {} RPM", tp.case_fan_rpm),
        &mut out,
    );
    let rf_r = (rear_w * 0.36).min(rear_fan_h * 0.34).clamp(12.0, 24.0);
    draw_spinning_fan(
        painter,
        Pos2::new(rear_fan_r.center().x, rear_fan_r.center().y - 5.0),
        rf_r,
        -(ctx.anim_time * (tp.case_fan_rpm as f64 / 230.0).clamp(1.2, 10.0)) as f32,
        thermal_color(tp.cpu_temp_c, p),
        p,
    );
    painter.text(
        Pos2::new(rear_fan_r.center().x, rear_fan_r.max.y - 8.0),
        Align2::CENTER_CENTER,
        format!("{}", tp.case_fan_rpm),
        FontId::monospace(8.0),
        p.ink_dim,
    );

    // Front Intake Fans (right column, 2 fans)
    let front_r = Rect::from_min_max(
        Pos2::new(inner.max.x - front_w, inner.min.y),
        Pos2::new(inner.max.x, inner.max.y),
    );
    draw_part_card(
        painter,
        front_r,
        ChassisPart::FrontFans,
        ctx,
        p.card,
        p.hairline,
        5.0,
        format!("フロント吸気ファン ×2 · {} RPM", tp.case_fan_rpm),
        &mut out,
    );
    let ff_r = (front_w * 0.37).min(front_r.height() * 0.16).clamp(12.0, 26.0);
    let f_spd = (tp.case_fan_rpm as f64 / 240.0).clamp(1.2, 9.5);
    for (i, frac) in [0.24_f32, 0.56].iter().enumerate() {
        let fy = front_r.min.y + front_r.height() * frac;
        draw_spinning_fan(
            painter,
            Pos2::new(front_r.center().x, fy),
            ff_r,
            (ctx.anim_time * f_spd + i as f64 * 0.7) as f32,
            p.accent,
            p,
        );
    }
    painter.text(
        Pos2::new(front_r.center().x, front_r.max.y - 11.0),
        Align2::CENTER_CENTER,
        format!("{} RPM", tp.case_fan_rpm),
        FontId::monospace(8.0),
        p.ink_dim,
    );

    // Subtle non-interactive PCB trace backdrop behind CPU/RAM/NVMe/GPU (NO clickable overlap!)
    let pcb_rect = Rect::from_min_max(
        Pos2::new(mid_l - 4.0, inner.min.y),
        Pos2::new(mid_r + 4.0, inner.min.y + inner.height() * 0.76),
    );
    painter.rect_filled(pcb_rect, Rounding::same(4.0), with_alpha(p.well, 180));

    // Upper-middle: CPU IHS + RAM DIMM sticks
    let top_h = (inner.height() * 0.34).clamp(84.0, 138.0);
    let cpu_w = (mid_w * 0.56).clamp(108.0, 220.0);
    let cpu_r = Rect::from_min_size(Pos2::new(mid_l, inner.min.y + 4.0), Vec2::new(cpu_w, top_h));
    draw_cpu_ihs(painter, cpu_r, ctx, &mut out);

    // RAM DIMM bank (4 vertical memory sticks with live fill)
    let ram_r = Rect::from_min_max(
        Pos2::new(cpu_r.max.x + gap, inner.min.y + 4.0),
        Pos2::new(mid_r, inner.min.y + 4.0 + top_h),
    );
    let ram_pct = if snap.ram_total_gb > 0.0 {
        (snap.ram_used_gb / snap.ram_total_gb).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    draw_part_card(
        painter,
        ram_r,
        ChassisPart::Ram,
        ctx,
        p.card,
        p.hairline,
        5.0,
        format!(
            "RAM · {:.1} / {:.0} GB ({:.0}%)",
            snap.ram_used_gb,
            snap.ram_total_gb,
            ram_pct * 100.0
        ),
        &mut out,
    );
    let sticks_box = ram_r.shrink2(Vec2::new(10.0, 22.0));
    let sg = 4.0_f32;
    let sw = ((sticks_box.width() - sg * 3.0) / 4.0).max(6.0);
    for i in 0..4 {
        let sx = sticks_box.min.x + i as f32 * (sw + sg);
        let sr = Rect::from_min_size(Pos2::new(sx, sticks_box.min.y), Vec2::new(sw, sticks_box.height()));
        painter.rect(sr, Rounding::same(2.0), p.well, Stroke::new(0.8_f32, p.hairline));
        let fh = (sr.height() - 2.0) * ram_pct;
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(sr.min.x + 1.0, sr.max.y - 1.0 - fh),
                Pos2::new(sr.max.x - 1.0, sr.max.y - 1.0),
            ),
            Rounding::same(1.0),
            if ram_pct >= 0.85 { p.warn } else { p.accent },
        );
    }
    painter.text(
        Pos2::new(ram_r.center().x, ram_r.min.y + 11.0),
        Align2::CENTER_CENTER,
        "DDR RAM",
        FontId::monospace(8.5),
        p.ink_dim,
    );
    painter.text(
        Pos2::new(ram_r.center().x, ram_r.max.y - 10.0),
        Align2::CENTER_CENTER,
        format!("{:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb),
        FontId::monospace(8.5),
        p.ink,
    );

    // M.2 NVMe Stick (between CPU and GPU, NO round dot!)
    let nvme_top = cpu_r.max.y + 8.0;
    let nvme_h = 26.0_f32;
    let nvme_r = Rect::from_min_size(Pos2::new(mid_l, nvme_top), Vec2::new(mid_w, nvme_h));
    draw_nvme_ssd(painter, nvme_r, ctx, &mut out);

    // Graphics Card (full-width PCIe slot with real brand logo & spinning fans)
    let gpu_top = nvme_r.max.y + 8.0;
    let gpu_h = (inner.height() * 0.25).clamp(68.0, 108.0);
    let gpu_r = Rect::from_min_size(Pos2::new(mid_l, gpu_top), Vec2::new(mid_w, gpu_h));
    draw_gpu_shroud(painter, gpu_r, ctx, true, &mut out);

    // Bottom Shroud Row: PSU + Network I/O (+ HDD Cage whenever physical HDDs are present!)
    let bot_top = (gpu_r.max.y + 10.0).min(inner.max.y - 46.0);
    let bot_h = (inner.max.y - bot_top).max(44.0);
    let hdds: Vec<&PhysicalDriveInfo> = ctx
        .drives
        .iter()
        .filter(|d| d.media_type == DriveMediaType::Hdd)
        .collect();

    let bot_l = inner.min.x;
    let bot_total_w = (mid_r - bot_l).max(200.0);

    if !hdds.is_empty() {
        let psu_w = bot_total_w * 0.32;
        let hdd_w = bot_total_w * 0.34;
        let net_w = bot_total_w - psu_w - hdd_w - gap * 2.0;

        let psu_r = Rect::from_min_size(Pos2::new(bot_l, bot_top), Vec2::new(psu_w, bot_h));
        let hdd_r = Rect::from_min_size(Pos2::new(psu_r.max.x + gap, bot_top), Vec2::new(hdd_w, bot_h));
        let net_r = Rect::from_min_size(Pos2::new(hdd_r.max.x + gap, bot_top), Vec2::new(net_w, bot_h));

        draw_psu_unit(painter, psu_r, tp.total_watts, yen_h, ctx, &mut out);
        draw_hdd_cage(painter, hdd_r, &hdds, ctx, &mut out);
        draw_network_module(painter, net_r, ctx, &mut out);
    } else {
        let psu_w = bot_total_w * 0.45;
        let net_w = bot_total_w - psu_w - gap;
        let psu_r = Rect::from_min_size(Pos2::new(bot_l, bot_top), Vec2::new(psu_w, bot_h));
        let net_r = Rect::from_min_size(Pos2::new(psu_r.max.x + gap, bot_top), Vec2::new(net_w, bot_h));

        draw_psu_unit(painter, psu_r, tp.total_watts, yen_h, ctx, &mut out);
        draw_network_module(painter, net_r, ctx, &mut out);
    }

    out
}

fn draw_psu_unit(
    painter: &egui::Painter,
    rect: Rect,
    watts: f32,
    yen_h: f32,
    ctx: &ChassisContext<'_>,
    out: &mut ChassisInteraction,
) {
    let p = ctx.p;
    draw_part_card(
        painter,
        rect,
        ChassisPart::Psu,
        ctx,
        p.card,
        p.rule_strong,
        5.0,
        format!("PSU · {:.0}W · ¥{:.2}/h", watts, yen_h),
        out,
    );
    painter.text(
        Pos2::new(rect.min.x + 10.0, rect.center().y - 7.0),
        Align2::LEFT_CENTER,
        format!("PSU  {:.0} W", watts),
        FontId::monospace(10.0),
        p.accent,
    );
    painter.text(
        Pos2::new(rect.min.x + 10.0, rect.center().y + 8.0),
        Align2::LEFT_CENTER,
        format!("¥{:.2}/h · 累計 {:.1}Wh", yen_h, ctx.snap.thermal_power.session_wh),
        FontId::monospace(8.5),
        p.ink_mid,
    );
}

// ---------------------------------------------------------------------------
// 2. Windows Laptop Cutaway (Clean — NO weird lines connecting left & right fans!)
// ---------------------------------------------------------------------------
fn draw_laptop(
    painter: &egui::Painter,
    area: Rect,
    ctx: &ChassisContext<'_>,
) -> ChassisInteraction {
    let mut out = ChassisInteraction::default();
    let snap = ctx.snap;
    let tp = &snap.thermal_power;
    let p = ctx.p;
    let heat = system_heat_intensity(snap);
    let yen_h = (tp.total_watts / 1000.0) * ctx.yen_per_kwh;

    draw_minimal_header(painter, area, &snap.host_name, ctx);

    let aspect = 1.48_f32;
    let avail_w = (area.width() - 16.0).max(260.0);
    let avail_h = (area.height() - 30.0).max(220.0);
    let (w, h) = if avail_w / avail_h > aspect {
        (avail_h * aspect, avail_h)
    } else {
        (avail_w, avail_w / aspect)
    };
    let deck = Rect::from_center_size(
        Pos2::new(area.center().x, area.min.y + 22.0 + avail_h * 0.5),
        Vec2::new(w, h),
    );

    draw_chassis_shell(painter, deck, 14.0, heat, ctx.anim_time, p);
    let inner = deck.shrink(12.0);
    let gap = 8.0_f32;

    let top_h = inner.height() * 0.58;
    let fan_w = (inner.width() * 0.16).clamp(48.0, 84.0);
    let lfan = Rect::from_min_size(inner.min, Vec2::new(fan_w, top_h * 0.62));
    let rfan = Rect::from_min_size(
        Pos2::new(inner.max.x - fan_w, inner.min.y),
        Vec2::new(fan_w, top_h * 0.62),
    );
    let cpu_col = thermal_color(tp.cpu_temp_c, p);
    let gpu_col = thermal_color(snap.gpu.temp_c.unwrap_or(tp.cpu_temp_c), p);

    draw_part_card(painter, lfan, ChassisPart::RearFan, ctx, p.card, p.hairline, 6.0, format!("CPU ファン · {} RPM", tp.cpu_fan_rpm), &mut out);
    draw_part_card(painter, rfan, ChassisPart::FrontFans, ctx, p.card, p.hairline, 6.0, format!("GPU ファン · {:.0}%", snap.gpu.fan_pct.unwrap_or(30.0)), &mut out);
    let br = (fan_w * 0.36).min(lfan.height() * 0.35).clamp(12.0, 26.0);
    draw_spinning_fan(painter, lfan.center(), br, (ctx.anim_time * (tp.cpu_fan_rpm as f64 / 240.0).clamp(1.2, 10.0)) as f32, cpu_col, p);
    draw_spinning_fan(painter, rfan.center(), br, -(ctx.anim_time * 4.2) as f32, gpu_col, p);

    // Center: CPU IHS + GPU Shroud + RAM + NVMe + Network
    let mid_l = lfan.max.x + gap;
    let mid_r = rfan.min.x - gap;
    let mid_w = (mid_r - mid_l).max(150.0);
    let half_w = (mid_w - gap) * 0.5;
    let die_h = top_h * 0.58;

    let cpu_r = Rect::from_min_size(Pos2::new(mid_l, inner.min.y), Vec2::new(half_w, die_h));
    let gpu_r = Rect::from_min_size(Pos2::new(cpu_r.max.x + gap, inner.min.y), Vec2::new(half_w, die_h));
    draw_cpu_ihs(painter, cpu_r, ctx, &mut out);
    draw_gpu_shroud(painter, gpu_r, ctx, false, &mut out);

    let sub_y = cpu_r.max.y + gap;
    let sub_h = (top_h - die_h - gap).max(32.0);
    let col3_w = (inner.width() - gap * 2.0) / 3.0;
    let ram_r = Rect::from_min_size(Pos2::new(inner.min.x, sub_y), Vec2::new(col3_w, sub_h));
    let ssd_r = Rect::from_min_size(Pos2::new(ram_r.max.x + gap, sub_y), Vec2::new(col3_w, sub_h));
    let net_r = Rect::from_min_size(Pos2::new(ssd_r.max.x + gap, sub_y), Vec2::new(col3_w, sub_h));

    draw_part_card(painter, ram_r, ChassisPart::Ram, ctx, p.card, p.hairline, 4.0, format!("RAM · {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), &mut out);
    painter.text(ram_r.center(), Align2::CENTER_CENTER, format!("RAM {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(9.0), p.ink);
    draw_nvme_ssd(painter, ssd_r, ctx, &mut out);
    draw_network_module(painter, net_r, ctx, &mut out);

    // Bottom: 4-cell Battery Pack
    let bat_r = Rect::from_min_max(
        Pos2::new(inner.min.x, inner.min.y + top_h + gap),
        inner.max,
    );
    draw_battery_pack(painter, bat_r, 4, yen_h, ctx, &mut out);

    out
}

fn draw_battery_pack(
    painter: &egui::Painter,
    rect: Rect,
    cells: usize,
    yen_h: f32,
    ctx: &ChassisContext<'_>,
    out: &mut ChassisInteraction,
) {
    let tp = &ctx.snap.thermal_power;
    let p = ctx.p;
    let label = match tp.battery_pct {
        Some(pct) => format!(
            "BATTERY {:.0}% ({})  ·  {:.0} W  ·  ¥{:.2}/h",
            pct,
            if tp.battery_charging { "AC" } else { "BAT" },
            tp.total_watts,
            yen_h
        ),
        None => format!("BATTERY / POWER  ·  {:.0} W  ·  ¥{:.2}/h", tp.total_watts, yen_h),
    };
    draw_part_card(painter, rect, ChassisPart::Battery, ctx, p.card, p.rule_strong, 6.0, label.clone(), out);

    let cell_area = rect.shrink2(Vec2::new(10.0, 10.0));
    let cg = 5.0_f32;
    let cw = (cell_area.width() - cg * (cells.saturating_sub(1) as f32)) / cells as f32;
    let fill_frac = tp.battery_pct.unwrap_or(100.0) / 100.0;
    for i in 0..cells {
        let cr = Rect::from_min_size(
            Pos2::new(cell_area.min.x + i as f32 * (cw + cg), cell_area.min.y + 14.0),
            Vec2::new(cw, (cell_area.height() - 16.0).max(16.0)),
        );
        let cf = ((fill_frac * cells as f32) - i as f32).clamp(0.0, 1.0);
        painter.rect(cr, Rounding::same(3.0), p.well, Stroke::new(0.8_f32, p.hairline));
        painter.rect_filled(
            Rect::from_min_size(cr.min + Vec2::splat(1.0), Vec2::new((cr.width() - 2.0) * cf, cr.height() - 2.0)),
            Rounding::same(2.0),
            with_alpha(p.accent, 65),
        );
    }
    painter.text(
        Pos2::new(rect.center().x, rect.min.y + 12.0),
        Align2::CENTER_CENTER,
        label,
        FontId::monospace(9.0),
        p.ink,
    );
}

// ---------------------------------------------------------------------------
// 3..8 Mac Cutaways (Mac mini, Mac Studio, Mac Pro, iMac, MacBook Pro, MacBook Air)
// All clean, single-shell, realistic CPU/GPU/Network, ZERO overlapping Motherboards, ZERO particles!
// ---------------------------------------------------------------------------
fn draw_mac_mini(painter: &egui::Painter, area: Rect, ctx: &ChassisContext<'_>) -> ChassisInteraction {
    let mut out = ChassisInteraction::default();
    let snap = ctx.snap;
    let tp = &snap.thermal_power;
    let p = ctx.p;
    let heat = system_heat_intensity(snap);
    let yen_h = (tp.total_watts / 1000.0) * ctx.yen_per_kwh;

    draw_minimal_header(painter, area, "Mac mini", ctx);

    let side = (area.width() - 20.0).min(area.height() - 30.0).max(220.0);
    let body = Rect::from_center_size(
        Pos2::new(area.center().x, area.min.y + 22.0 + (area.height() - 24.0) * 0.5),
        Vec2::new(side, side),
    );
    draw_chassis_shell(painter, body, 26.0, heat, ctx.anim_time, p);
    let inner = body.shrink(14.0);
    let gap = 8.0_f32;

    let top_h = inner.height() * 0.36;
    let fan_r = Rect::from_min_size(inner.min, Vec2::new(inner.width() * 0.44, top_h));
    let psu_r = Rect::from_min_max(Pos2::new(fan_r.max.x + gap, inner.min.y), Pos2::new(inner.max.x, inner.min.y + top_h));

    draw_part_card(painter, fan_r, ChassisPart::RearFan, ctx, p.card, p.hairline, 8.0, format!("タービンファン · {} RPM", tp.cpu_fan_rpm), &mut out);
    let fr = (fan_r.width().min(fan_r.height()) * 0.34).clamp(14.0, 42.0);
    draw_spinning_fan(painter, fan_r.center(), fr, (ctx.anim_time * (tp.cpu_fan_rpm as f64 / 240.0).clamp(1.2, 10.0)) as f32, thermal_color(tp.cpu_temp_c, p), p);
    draw_psu_unit(painter, psu_r, tp.total_watts, yen_h, ctx, &mut out);

    let mid_y = fan_r.max.y + gap;
    let mid_h = inner.height() * 0.32;
    let hw = (inner.width() - gap) * 0.5;
    draw_cpu_ihs(painter, Rect::from_min_size(Pos2::new(inner.min.x, mid_y), Vec2::new(hw, mid_h)), ctx, &mut out);
    draw_gpu_shroud(painter, Rect::from_min_size(Pos2::new(inner.min.x + hw + gap, mid_y), Vec2::new(hw, mid_h)), ctx, false, &mut out);

    let r3_y = mid_y + mid_h + gap;
    let r3_h = (inner.max.y - r3_y - 38.0).max(26.0);
    let ram_r = Rect::from_min_size(Pos2::new(inner.min.x, r3_y), Vec2::new(hw, r3_h));
    let ssd_r = Rect::from_min_size(Pos2::new(inner.min.x + hw + gap, r3_y), Vec2::new(hw, r3_h));
    draw_part_card(painter, ram_r, ChassisPart::Ram, ctx, p.card, p.hairline, 4.0, format!("UNIFIED RAM · {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), &mut out);
    painter.text(ram_r.center(), Align2::CENTER_CENTER, format!("RAM {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(8.5), p.ink);
    draw_nvme_ssd(painter, ssd_r, ctx, &mut out);

    let net_r = Rect::from_min_max(Pos2::new(inner.min.x, r3_y + r3_h + gap), inner.max);
    draw_network_module(painter, net_r, ctx, &mut out);
    out
}

fn draw_mac_studio(painter: &egui::Painter, area: Rect, ctx: &ChassisContext<'_>) -> ChassisInteraction {
    let mut out = ChassisInteraction::default();
    let snap = ctx.snap;
    let tp = &snap.thermal_power;
    let p = ctx.p;
    let heat = system_heat_intensity(snap);
    let yen_h = (tp.total_watts / 1000.0) * ctx.yen_per_kwh;

    draw_minimal_header(painter, area, "Mac Studio", ctx);

    let max_h = (area.height() - 30.0).max(220.0);
    let w = (max_h * 1.18).min(area.width() - 20.0);
    let h = (w / 1.18).min(max_h);
    let body = Rect::from_center_size(
        Pos2::new(area.center().x, area.min.y + 22.0 + (area.height() - 24.0) * 0.5),
        Vec2::new(w, h),
    );
    draw_chassis_shell(painter, body, 22.0, heat, ctx.anim_time, p);
    let inner = body.shrink(14.0);
    let gap = 8.0_f32;

    let blower_h = inner.height() * 0.30;
    let hw = (inner.width() - gap) * 0.5;
    let lb = Rect::from_min_size(inner.min, Vec2::new(hw, blower_h));
    let rb = Rect::from_min_size(Pos2::new(lb.max.x + gap, inner.min.y), Vec2::new(hw, blower_h));
    draw_part_card(painter, lb, ChassisPart::RearFan, ctx, p.card, p.hairline, 6.0, format!("LEFT BLOWER · {} RPM", tp.cpu_fan_rpm), &mut out);
    draw_part_card(painter, rb, ChassisPart::FrontFans, ctx, p.card, p.hairline, 6.0, format!("RIGHT BLOWER · {} RPM", tp.case_fan_rpm), &mut out);
    let br = (hw.min(blower_h) * 0.35).clamp(14.0, 34.0);
    let spd = (tp.cpu_fan_rpm as f64 / 240.0).clamp(1.2, 10.0);
    draw_spinning_fan(painter, lb.center(), br, (ctx.anim_time * spd) as f32, thermal_color(tp.cpu_temp_c, p), p);
    draw_spinning_fan(painter, rb.center(), br, -(ctx.anim_time * spd * 0.95) as f32, thermal_color(snap.gpu.temp_c.unwrap_or(tp.cpu_temp_c), p), p);

    let mid_y = lb.max.y + gap;
    let mid_h = inner.height() * 0.36;
    let cw = (inner.width() - gap * 2.0) / 3.0;
    draw_cpu_ihs(painter, Rect::from_min_size(Pos2::new(inner.min.x, mid_y), Vec2::new(cw, mid_h)), ctx, &mut out);
    draw_gpu_shroud(painter, Rect::from_min_size(Pos2::new(inner.min.x + cw + gap, mid_y), Vec2::new(cw, mid_h)), ctx, false, &mut out);
    let mem_r = Rect::from_min_size(Pos2::new(inner.min.x + (cw + gap) * 2.0, mid_y), Vec2::new(cw, mid_h));
    draw_part_card(painter, mem_r, ChassisPart::Ram, ctx, p.card, p.hairline, 5.0, format!("UNIFIED RAM · {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), &mut out);
    painter.text(mem_r.center(), Align2::CENTER_CENTER, format!("UNIFIED\n{:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(9.5), p.ink);

    let bot_y = mid_y + mid_h + gap;
    let bot_h = (inner.max.y - bot_y).max(38.0);
    let psu_r = Rect::from_min_size(Pos2::new(inner.min.x, bot_y), Vec2::new(cw, bot_h));
    let ssd_r = Rect::from_min_size(Pos2::new(psu_r.max.x + gap, bot_y), Vec2::new(cw, bot_h));
    let net_r = Rect::from_min_size(Pos2::new(ssd_r.max.x + gap, bot_y), Vec2::new(cw, bot_h));
    draw_psu_unit(painter, psu_r, tp.total_watts, yen_h, ctx, &mut out);
    draw_nvme_ssd(painter, ssd_r, ctx, &mut out);
    draw_network_module(painter, net_r, ctx, &mut out);
    out
}

fn draw_mac_pro(painter: &egui::Painter, area: Rect, ctx: &ChassisContext<'_>) -> ChassisInteraction {
    let mut out = ChassisInteraction::default();
    let snap = ctx.snap;
    let tp = &snap.thermal_power;
    let p = ctx.p;
    let heat = system_heat_intensity(snap);
    let yen_h = (tp.total_watts / 1000.0) * ctx.yen_per_kwh;

    draw_minimal_header(painter, area, "Mac Pro", ctx);

    let max_h = (area.height() - 44.0).max(210.0);
    let w = (max_h * 1.18).min(area.width() - 24.0);
    let h = (w / 1.18).min(max_h);
    let body = Rect::from_center_size(
        Pos2::new(area.center().x, area.min.y + 28.0 + (area.height() - 34.0) * 0.5),
        Vec2::new(w, h),
    );

    // Stainless top handles & feet
    let rail_s = Stroke::new(2.8_f32, p.rule_strong);
    painter.line_segment([Pos2::new(body.min.x + 22.0, body.min.y - 8.0), Pos2::new(body.max.x - 22.0, body.min.y - 8.0)], rail_s);
    painter.line_segment([Pos2::new(body.min.x + 22.0, body.min.y - 8.0), Pos2::new(body.min.x + 22.0, body.min.y)], rail_s);
    painter.line_segment([Pos2::new(body.max.x - 22.0, body.min.y - 8.0), Pos2::new(body.max.x - 22.0, body.min.y)], rail_s);
    painter.line_segment([Pos2::new(body.min.x + 26.0, body.max.y), Pos2::new(body.min.x + 26.0, body.max.y + 8.0)], rail_s);
    painter.line_segment([Pos2::new(body.max.x - 26.0, body.max.y), Pos2::new(body.max.x - 26.0, body.max.y + 8.0)], rail_s);

    draw_chassis_shell(painter, body, 8.0, heat, ctx.anim_time, p);
    let inner = body.shrink(12.0);
    let gap = 8.0_f32;

    let fan_w = (inner.width() * 0.17).clamp(48.0, 80.0);
    let front_col = Rect::from_min_max(Pos2::new(inner.max.x - fan_w, inner.min.y), inner.max);
    draw_part_card(painter, front_col, ChassisPart::FrontFans, ctx, p.card, p.hairline, 5.0, format!("3× AXIAL FANS · {} RPM", tp.case_fan_rpm), &mut out);
    let fr = ((front_col.height() / 6.8).min(fan_w * 0.38)).clamp(12.0, 26.0);
    let spd = (tp.case_fan_rpm as f64 / 230.0).clamp(1.2, 10.0);
    for i in 0..3 {
        let fy = front_col.min.y + front_col.height() * (0.18 + i as f32 * 0.32);
        draw_spinning_fan(painter, Pos2::new(front_col.center().x, fy), fr, (ctx.anim_time * spd + i as f64) as f32, p.accent, p);
    }

    let main_w = (front_col.min.x - gap - inner.min.x).max(160.0);
    let top_h = inner.height() * 0.36;
    let cpu_r = Rect::from_min_size(inner.min, Vec2::new(main_w * 0.56, top_h));
    let ram_r = Rect::from_min_size(Pos2::new(cpu_r.max.x + gap, inner.min.y), Vec2::new(main_w - cpu_r.width() - gap, top_h));
    draw_cpu_ihs(painter, cpu_r, ctx, &mut out);
    draw_part_card(painter, ram_r, ChassisPart::Ram, ctx, p.card, p.hairline, 5.0, format!("MEMORY · {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), &mut out);
    painter.text(ram_r.center(), Align2::CENTER_CENTER, format!("MEMORY\n{:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(9.5), p.ink);

    let gpu_y = cpu_r.max.y + gap;
    let gpu_h = inner.height() * 0.32;
    draw_gpu_shroud(painter, Rect::from_min_size(Pos2::new(inner.min.x, gpu_y), Vec2::new(main_w, gpu_h)), ctx, true, &mut out);

    let bot_y = gpu_y + gpu_h + gap;
    let bot_h = (inner.max.y - bot_y).max(38.0);
    let cw = (main_w - gap * 2.0) / 3.0;
    draw_psu_unit(painter, Rect::from_min_size(Pos2::new(inner.min.x, bot_y), Vec2::new(cw, bot_h)), tp.total_watts, yen_h, ctx, &mut out);
    draw_nvme_ssd(painter, Rect::from_min_size(Pos2::new(inner.min.x + cw + gap, bot_y), Vec2::new(cw, bot_h)), ctx, &mut out);
    draw_network_module(painter, Rect::from_min_size(Pos2::new(inner.min.x + (cw + gap) * 2.0, bot_y), Vec2::new(cw, bot_h)), ctx, &mut out);
    out
}

fn draw_imac(painter: &egui::Painter, area: Rect, ctx: &ChassisContext<'_>) -> ChassisInteraction {
    let mut out = ChassisInteraction::default();
    let snap = ctx.snap;
    let tp = &snap.thermal_power;
    let p = ctx.p;
    let heat = system_heat_intensity(snap);
    let yen_h = (tp.total_watts / 1000.0) * ctx.yen_per_kwh;

    draw_minimal_header(painter, area, "iMac", ctx);

    let avail_h = (area.height() - 32.0).max(220.0);
    let stand_h = (avail_h * 0.16).clamp(24.0, 44.0);
    let disp_h = avail_h - stand_h - 4.0;
    let disp_w = (disp_h * 1.56).min(area.width() - 18.0);
    let disp_r = Rect::from_min_size(Pos2::new(area.center().x - disp_w * 0.5, area.min.y + 22.0), Vec2::new(disp_w, disp_h));

    let neck_w = (disp_w * 0.18).clamp(44.0, 84.0);
    let neck = Rect::from_min_size(Pos2::new(disp_r.center().x - neck_w * 0.5, disp_r.max.y - 2.0), Vec2::new(neck_w, stand_h));
    painter.rect(neck, Rounding::same(2.0), p.surface, Stroke::new(1.5_f32, p.rule_strong));
    let foot = Rect::from_min_size(Pos2::new(disp_r.center().x - neck_w * 1.1, neck.max.y - 5.0), Vec2::new(neck_w * 2.2, 6.0));
    painter.rect(foot, Rounding::same(2.0), p.surface, Stroke::new(1.5_f32, p.rule_strong));

    draw_chassis_shell(painter, disp_r, 10.0, heat, ctx.anim_time, p);
    let inner = disp_r.shrink(12.0);
    let gap = 8.0_f32;

    let upper_h = inner.height() * 0.36;
    painter.text(
        Pos2::new(inner.center().x, inner.min.y + upper_h * 0.5),
        Align2::CENTER_CENTER,
        "RETINA DISPLAY",
        FontId::monospace(10.0),
        p.ink_dim,
    );

    let chin_y = inner.min.y + upper_h;
    let chin_h = inner.max.y - chin_y;
    let fan_w = (inner.width() * 0.15).clamp(44.0, 74.0);
    let lfan = Rect::from_min_size(Pos2::new(inner.min.x, chin_y), Vec2::new(fan_w, chin_h));
    let rfan = Rect::from_min_size(Pos2::new(inner.max.x - fan_w, chin_y), Vec2::new(fan_w, chin_h));
    draw_part_card(painter, lfan, ChassisPart::RearFan, ctx, p.card, p.hairline, 6.0, format!("LEFT FAN · {} RPM", tp.cpu_fan_rpm), &mut out);
    draw_part_card(painter, rfan, ChassisPart::FrontFans, ctx, p.card, p.hairline, 6.0, format!("RIGHT FAN · {} RPM", tp.case_fan_rpm), &mut out);
    let br = (fan_w * 0.36).min(chin_h * 0.30).clamp(11.0, 24.0);
    let spd = (tp.cpu_fan_rpm as f64 / 240.0).clamp(1.2, 10.0);
    draw_spinning_fan(painter, lfan.center(), br, (ctx.anim_time * spd) as f32, thermal_color(tp.cpu_temp_c, p), p);
    draw_spinning_fan(painter, rfan.center(), br, -(ctx.anim_time * spd) as f32, thermal_color(snap.gpu.temp_c.unwrap_or(tp.cpu_temp_c), p), p);

    let ml = lfan.max.x + gap;
    let mw = (rfan.min.x - gap - ml).max(140.0);
    let r1h = (chin_h - gap) * 0.58;
    let r2h = chin_h - gap - r1h;
    let cw = (mw - gap * 2.0) / 3.0;
    draw_cpu_ihs(painter, Rect::from_min_size(Pos2::new(ml, chin_y), Vec2::new(cw, r1h)), ctx, &mut out);
    draw_gpu_shroud(painter, Rect::from_min_size(Pos2::new(ml + cw + gap, chin_y), Vec2::new(cw, r1h)), ctx, false, &mut out);
    let ram_r = Rect::from_min_size(Pos2::new(ml + (cw + gap) * 2.0, chin_y), Vec2::new(cw, r1h));
    draw_part_card(painter, ram_r, ChassisPart::Ram, ctx, p.card, p.hairline, 5.0, format!("RAM · {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), &mut out);
    painter.text(ram_r.center(), Align2::CENTER_CENTER, format!("RAM\n{:.1}/{:.0}G", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(8.5), p.ink);

    let r2y = chin_y + r1h + gap;
    draw_nvme_ssd(painter, Rect::from_min_size(Pos2::new(ml, r2y), Vec2::new(cw, r2h)), ctx, &mut out);
    draw_psu_unit(painter, Rect::from_min_size(Pos2::new(ml + cw + gap, r2y), Vec2::new(cw, r2h)), tp.total_watts, yen_h, ctx, &mut out);
    draw_network_module(painter, Rect::from_min_size(Pos2::new(ml + (cw + gap) * 2.0, r2y), Vec2::new(cw, r2h)), ctx, &mut out);
    out
}

fn draw_macbook_pro(painter: &egui::Painter, area: Rect, ctx: &ChassisContext<'_>) -> ChassisInteraction {
    let mut out = ChassisInteraction::default();
    let snap = ctx.snap;
    let tp = &snap.thermal_power;
    let p = ctx.p;
    let heat = system_heat_intensity(snap);
    let yen_h = (tp.total_watts / 1000.0) * ctx.yen_per_kwh;

    draw_minimal_header(painter, area, "MacBook Pro", ctx);

    let aspect = 1.46_f32;
    let avail_w = (area.width() - 16.0).max(260.0);
    let avail_h = (area.height() - 30.0).max(220.0);
    let (w, h) = if avail_w / avail_h > aspect { (avail_h * aspect, avail_h) } else { (avail_w, avail_w / aspect) };
    let deck = Rect::from_center_size(Pos2::new(area.center().x, area.min.y + 22.0 + avail_h * 0.5), Vec2::new(w, h));

    draw_chassis_shell(painter, deck, 16.0, heat, ctx.anim_time, p);
    let inner = deck.shrink(12.0);
    let gap = 8.0_f32;

    let top_h = inner.height() * 0.54;
    let fan_w = (inner.width() * 0.16).clamp(46.0, 82.0);
    let lfan = Rect::from_min_size(inner.min, Vec2::new(fan_w, top_h * 0.62));
    let rfan = Rect::from_min_size(Pos2::new(inner.max.x - fan_w, inner.min.y), Vec2::new(fan_w, top_h * 0.62));
    draw_part_card(painter, lfan, ChassisPart::RearFan, ctx, p.card, p.hairline, 6.0, format!("LEFT FAN · {} RPM", tp.cpu_fan_rpm), &mut out);
    draw_part_card(painter, rfan, ChassisPart::FrontFans, ctx, p.card, p.hairline, 6.0, format!("RIGHT FAN · {} RPM", tp.case_fan_rpm), &mut out);
    let br = (fan_w * 0.36).min(lfan.height() * 0.35).clamp(12.0, 26.0);
    let spd = (tp.cpu_fan_rpm as f64 / 240.0).clamp(1.2, 10.0);
    draw_spinning_fan(painter, lfan.center(), br, (ctx.anim_time * spd) as f32, thermal_color(tp.cpu_temp_c, p), p);
    draw_spinning_fan(painter, rfan.center(), br, -(ctx.anim_time * spd) as f32, thermal_color(snap.gpu.temp_c.unwrap_or(tp.cpu_temp_c), p), p);

    let ml = lfan.max.x + gap;
    let mw = (rfan.min.x - gap - ml).max(140.0);
    let hw = (mw - gap) * 0.5;
    let die_h = top_h * 0.62;
    draw_cpu_ihs(painter, Rect::from_min_size(Pos2::new(ml, inner.min.y), Vec2::new(hw, die_h)), ctx, &mut out);
    draw_gpu_shroud(painter, Rect::from_min_size(Pos2::new(ml + hw + gap, inner.min.y), Vec2::new(hw, die_h)), ctx, false, &mut out);

    let sub_y = inner.min.y + die_h + gap;
    let sub_h = (top_h - die_h - gap).max(30.0);
    let c3 = (inner.width() - gap * 2.0) / 3.0;
    let ram_r = Rect::from_min_size(Pos2::new(inner.min.x, sub_y), Vec2::new(c3, sub_h));
    draw_part_card(painter, ram_r, ChassisPart::Ram, ctx, p.card, p.hairline, 4.0, format!("UNIFIED RAM · {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), &mut out);
    painter.text(ram_r.center(), Align2::CENTER_CENTER, format!("RAM {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(8.5), p.ink);
    draw_nvme_ssd(painter, Rect::from_min_size(Pos2::new(ram_r.max.x + gap, sub_y), Vec2::new(c3, sub_h)), ctx, &mut out);
    draw_network_module(painter, Rect::from_min_size(Pos2::new(ram_r.max.x + gap + c3 + gap, sub_y), Vec2::new(c3, sub_h)), ctx, &mut out);

    let bat_r = Rect::from_min_max(Pos2::new(inner.min.x, inner.min.y + top_h + gap), inner.max);
    draw_battery_pack(painter, bat_r, 6, yen_h, ctx, &mut out);
    out
}

fn draw_macbook_air(painter: &egui::Painter, area: Rect, ctx: &ChassisContext<'_>) -> ChassisInteraction {
    let mut out = ChassisInteraction::default();
    let snap = ctx.snap;
    let tp = &snap.thermal_power;
    let p = ctx.p;
    let heat = system_heat_intensity(snap);
    let yen_h = (tp.total_watts / 1000.0) * ctx.yen_per_kwh;

    draw_minimal_header(painter, area, "MacBook Air", ctx);

    let aspect = 1.48_f32;
    let avail_w = (area.width() - 16.0).max(260.0);
    let avail_h = (area.height() - 30.0).max(220.0);
    let (w, h) = if avail_w / avail_h > aspect { (avail_h * aspect, avail_h) } else { (avail_w, avail_w / aspect) };
    let deck = Rect::from_center_size(Pos2::new(area.center().x, area.min.y + 22.0 + avail_h * 0.5), Vec2::new(w, h));

    draw_chassis_shell(painter, deck, 16.0, heat, ctx.anim_time, p);
    let inner = deck.shrink(12.0);
    let gap = 8.0_f32;

    let top_h = inner.height() * 0.50;
    let r1h = top_h * 0.62;
    let spread_w = (inner.width() * 0.20).clamp(64.0, 114.0);
    let spread_r = Rect::from_min_size(inner.min, Vec2::new(spread_w, r1h));
    let cpu_col = thermal_color(tp.cpu_temp_c, p);
    draw_part_card(painter, spread_r, ChassisPart::RearFan, ctx, with_alpha(cpu_col, 16), p.hairline, 6.0, format!("ファンレス (0 dB) · {:.0}°C", tp.cpu_temp_c), &mut out);
    painter.text(Pos2::new(spread_r.center().x, spread_r.center().y - 7.0), Align2::CENTER_CENTER, if ctx.ja { "ファンレス" } else { "FANLESS" }, FontId::monospace(9.5), p.ink);
    painter.text(Pos2::new(spread_r.center().x, spread_r.center().y + 8.0), Align2::CENTER_CENTER, "0 RPM · 0 dB", FontId::monospace(8.0), cpu_col);

    let ml = spread_r.max.x + gap;
    let mw = (inner.max.x - ml).max(140.0);
    let hw = (mw - gap) * 0.5;
    draw_cpu_ihs(painter, Rect::from_min_size(Pos2::new(ml, inner.min.y), Vec2::new(hw, r1h)), ctx, &mut out);
    draw_gpu_shroud(painter, Rect::from_min_size(Pos2::new(ml + hw + gap, inner.min.y), Vec2::new(hw, r1h)), ctx, false, &mut out);

    let sub_y = inner.min.y + r1h + gap;
    let sub_h = (top_h - r1h - gap).max(30.0);
    let c3 = (inner.width() - gap * 2.0) / 3.0;
    let ram_r = Rect::from_min_size(Pos2::new(inner.min.x, sub_y), Vec2::new(c3, sub_h));
    draw_part_card(painter, ram_r, ChassisPart::Ram, ctx, p.card, p.hairline, 4.0, format!("UNIFIED RAM · {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), &mut out);
    painter.text(ram_r.center(), Align2::CENTER_CENTER, format!("RAM {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(8.5), p.ink);
    draw_nvme_ssd(painter, Rect::from_min_size(Pos2::new(ram_r.max.x + gap, sub_y), Vec2::new(c3, sub_h)), ctx, &mut out);
    draw_network_module(painter, Rect::from_min_size(Pos2::new(ram_r.max.x + gap + c3 + gap, sub_y), Vec2::new(c3, sub_h)), ctx, &mut out);

    let bat_r = Rect::from_min_max(Pos2::new(inner.min.x, inner.min.y + top_h + gap), inner.max);
    draw_battery_pack(painter, bat_r, 4, yen_h, ctx, &mut out);
    out
}
