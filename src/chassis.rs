use crate::monitor::{format_rate_kbs, MonitorSnapshot};
use crate::store::{ChassisFormFactor, PerfVizMode};
use crate::theme::{with_alpha, Palette};
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Stroke, Vec2};
use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChassisPart {
    Cpu,
    Gpu,
    Ram,
    Storage,
    Psu,
    Motherboard,
    FrontFans,
    RearFan,
    Network,
    Battery,
}

impl ChassisPart {
    pub fn label(&self, ja: bool) -> &'static str {
        if ja {
            match self {
                Self::Cpu => "CPU / クーラー",
                Self::Gpu => "GPU グラフィックボード",
                Self::Ram => "メモリ (RAM DIMM)",
                Self::Storage => "ストレージ (NVMe / SSD)",
                Self::Psu => "電源ユニット (PSU / 電力)",
                Self::Motherboard => "マザーボード / VRM",
                Self::FrontFans => "フロント吸気ファン",
                Self::RearFan => "リア排気ファン",
                Self::Network => "ネットワーク I/O",
                Self::Battery => "バッテリー / 電源",
            }
        } else {
            match self {
                Self::Cpu => "CPU & COOLER",
                Self::Gpu => "GRAPHICS CARD (GPU)",
                Self::Ram => "SYSTEM MEMORY (RAM)",
                Self::Storage => "NVMe / STORAGE",
                Self::Psu => "POWER SUPPLY (PSU)",
                Self::Motherboard => "MOTHERBOARD / VRM",
                Self::FrontFans => "FRONT INTAKE FANS",
                Self::RearFan => "REAR EXHAUST FAN",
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
            Self::Storage | Self::Network => Some(PerfVizMode::Io),
            Self::Psu | Self::Motherboard | Self::FrontFans | Self::RearFan | Self::Battery => {
                Some(PerfVizMode::ThermalsPower)
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct ChassisInteraction {
    pub hovered_part: Option<ChassisPart>,
    pub clicked_part: Option<ChassisPart>,
    pub hover_telemetry: Option<String>,
}

/// Extensible entry point for rendering any registered PC form-factor cutaway.
#[allow(clippy::too_many_arguments)]
pub fn draw_chassis_cutaway(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
    form: ChassisFormFactor,
    yen_per_kwh: f32,
    anim_time: f64,
    selected_part: Option<ChassisPart>,
    hover_pos: Option<Pos2>,
    clicked_pos: Option<Pos2>,
    ja: bool,
    p: &Palette,
) -> ChassisInteraction {
    match form {
        ChassisFormFactor::DesktopAtx => draw_desktop_atx(
            painter,
            area,
            snap,
            yen_per_kwh,
            anim_time,
            selected_part,
            hover_pos,
            clicked_pos,
            ja,
            p,
        ),
        ChassisFormFactor::Laptop => draw_laptop_cutaway(
            painter,
            area,
            snap,
            yen_per_kwh,
            anim_time,
            selected_part,
            hover_pos,
            clicked_pos,
            ja,
            p,
        ),
    }
}

fn thermal_color(temp_c: f32, p: &Palette) -> Color32 {
    if temp_c >= 80.0 {
        p.danger
    } else if temp_c >= 65.0 {
        p.warn
    } else {
        p.accent
    }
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
        with_alpha(p.canvas, if p.is_dark { 185 } else { 220 }),
        Stroke::new(1.2_f32, p.rule_strong),
    );
    painter.circle_stroke(
        center,
        (r - 2.5).max(3.0),
        Stroke::new(0.8_f32, with_alpha(p.hairline, 170)),
    );

    let blades = 7usize;
    let blade_col = with_alpha(accent, if p.is_dark { 195 } else { 180 });
    for i in 0..blades {
        let a0 = angle + (i as f32 / blades as f32) * TAU;
        let a1 = a0 + 0.34;
        let inner = Pos2::new(center.x + a0.cos() * (r * 0.28), center.y + a0.sin() * (r * 0.28));
        let outer0 = Pos2::new(center.x + a0.cos() * (r * 0.86), center.y + a0.sin() * (r * 0.86));
        let outer1 = Pos2::new(center.x + a1.cos() * (r * 0.82), center.y + a1.sin() * (r * 0.82));
        painter.add(egui::Shape::convex_polygon(
            vec![inner, outer0, outer1],
            blade_col,
            Stroke::NONE,
        ));
    }

    painter.circle(
        center,
        (r * 0.26).max(3.0),
        p.surface,
        Stroke::new(1.0_f32, accent),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_part_box(
    painter: &egui::Painter,
    rect: Rect,
    part: ChassisPart,
    selected: Option<ChassisPart>,
    hover_pos: Option<Pos2>,
    clicked_pos: Option<Pos2>,
    fill: Color32,
    base_stroke: Color32,
    p: &Palette,
    out: &mut ChassisInteraction,
    telemetry: String,
) -> bool {
    let hovered = hover_pos.map(|hp| rect.contains(hp)).unwrap_or(false);
    let is_sel = selected == Some(part);
    if hovered {
        out.hovered_part = Some(part);
        out.hover_telemetry = Some(telemetry);
    }
    if clicked_pos.map(|cp| rect.contains(cp)).unwrap_or(false) {
        out.clicked_part = Some(part);
    }
    let stroke_col = if is_sel || hovered {
        p.accent
    } else {
        base_stroke
    };
    let stroke_w = if is_sel { 2.0_f32 } else if hovered { 1.6_f32 } else { 1.0_f32 };
    let r = if p.is_fluent { 5.0 } else { 2.0 };
    painter.rect(rect, Rounding::same(r), fill, Stroke::new(stroke_w, stroke_col));
    hovered || is_sel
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

#[allow(clippy::too_many_arguments)]
fn draw_desktop_atx(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
    yen_per_kwh: f32,
    anim_time: f64,
    selected_part: Option<ChassisPart>,
    hover_pos: Option<Pos2>,
    clicked_pos: Option<Pos2>,
    ja: bool,
    p: &Palette,
) -> ChassisInteraction {
    let mut inter = ChassisInteraction::default();
    let tp = &snap.thermal_power;
    let gpu = &snap.gpu;

    let aspect = 1.24_f32;
    let max_w = (area.width() - 12.0).max(260.0);
    let max_h = (area.height() - 28.0).max(220.0);
    let (case_w, case_h) = if max_w / max_h > aspect {
        (max_h * aspect, max_h)
    } else {
        (max_w, max_w / aspect)
    };
    let case_rect = Rect::from_center_size(
        Pos2::new(area.center().x, area.center().y + 4.0),
        Vec2::new(case_w, case_h),
    );

    painter.text(
        Pos2::new(area.min.x + 2.0, area.min.y + 8.0),
        Align2::LEFT_CENTER,
        if ja {
            "ATX デスクトップ内部図（サイドパネル開放・リアルタイム監視）"
        } else {
            "ATX DESKTOP CUTAWAY (SIDE PANEL OPEN · LIVE TELEMETRY)"
        },
        FontId::proportional(10.5),
        p.ink,
    );
    let yen_per_h = (tp.total_watts as f64 / 1000.0) * yen_per_kwh as f64;
    painter.text(
        Pos2::new(area.max.x - 2.0, area.min.y + 8.0),
        Align2::RIGHT_CENTER,
        format!(
            "{:.0} W  ·  ¥{:.1}/h  ·  {}",
            tp.total_watts,
            yen_per_h,
            if tp.lhm_connected {
                if ja { "WMI実測連携中" } else { "LHM LIVE" }
            } else if ja {
                "GPU実測+推定"
            } else {
                "GPU LIVE + EST"
            }
        ),
        FontId::monospace(9.5),
        p.ink_mid,
    );

    // 1. Outer ATX Case Frame, Feet, Top Vent & Front Intake Mesh
    let foot_h = 8.0_f32;
    let foot_w = case_w * 0.12;
    for fx in [case_rect.min.x + case_w * 0.08, case_rect.max.x - case_w * 0.08 - foot_w] {
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(fx, case_rect.max.y - 1.0), Vec2::new(foot_w, foot_h)),
            Rounding::same(2.0),
            p.rule_strong,
        );
    }

    painter.rect(
        case_rect,
        Rounding::same(if p.is_fluent { 8.0 } else { 3.0 }),
        p.surface,
        Stroke::new(2.0_f32, p.rule_strong),
    );
    let inner = case_rect.shrink(9.0);
    painter.rect(
        inner,
        Rounding::same(if p.is_fluent { 5.0 } else { 1.0 }),
        p.well,
        Stroke::new(1.0_f32, p.hairline),
    );

    let vent_count = 14;
    let vent_l = inner.min.x + inner.width() * 0.14;
    let vent_r = inner.max.x - inner.width() * 0.22;
    for i in 0..vent_count {
        let t = i as f32 / (vent_count - 1) as f32;
        let vx = vent_l + (vent_r - vent_l) * t;
        painter.line_segment(
            [Pos2::new(vx, case_rect.min.y + 3.0), Pos2::new(vx + 6.0, case_rect.min.y + 3.0)],
            Stroke::new(1.5_f32, p.ink_dim),
        );
    }

    let front_x = case_rect.max.x - 4.0;
    for i in 0..18 {
        let y = inner.min.y + 8.0 + (inner.height() - 16.0) * (i as f32 / 17.0);
        painter.line_segment(
            [Pos2::new(front_x - 2.0, y), Pos2::new(front_x + 1.0, y)],
            Stroke::new(1.3_f32, p.ink_dim),
        );
    }

    let psu_h = inner.height() * 0.23;
    let main_chamber = Rect::from_min_max(
        inner.min,
        Pos2::new(inner.max.x, inner.max.y - psu_h - 4.0),
    );
    let psu_chamber = Rect::from_min_max(
        Pos2::new(inner.min.x, main_chamber.max.y + 4.0),
        inner.max,
    );

    // Subtle animated airflow arrows (Front Right Intake -> Rear Left Exhaust)
    let flow_phase = ((anim_time * 0.55) % 1.0) as f32;
    for row_frac in [0.28_f32, 0.62_f32] {
        let y = main_chamber.min.y + main_chamber.height() * row_frac;
        let x = main_chamber.max.x - 24.0 - flow_phase * (main_chamber.width() - 48.0);
        let arrow_col = if flow_phase < 0.45 {
            with_alpha(p.accent, 95)
        } else {
            with_alpha(p.warn, 95)
        };
        painter.line_segment([Pos2::new(x + 12.0, y), Pos2::new(x, y)], Stroke::new(1.3_f32, arrow_col));
        painter.line_segment([Pos2::new(x, y), Pos2::new(x + 4.0, y - 3.0)], Stroke::new(1.3_f32, arrow_col));
        painter.line_segment([Pos2::new(x, y), Pos2::new(x + 4.0, y + 3.0)], Stroke::new(1.3_f32, arrow_col));
    }

    // 2. Motherboard PCB
    let mb_rect = Rect::from_min_max(
        Pos2::new(main_chamber.min.x + main_chamber.width() * 0.16, main_chamber.min.y + 8.0),
        Pos2::new(main_chamber.max.x - main_chamber.width() * 0.20, main_chamber.max.y - 6.0),
    );
    let mb_temp = tp.mb_temp_c.unwrap_or(35.0);
    draw_part_box(
        painter,
        mb_rect,
        ChassisPart::Motherboard,
        selected_part,
        hover_pos,
        clicked_pos,
        with_alpha(p.card, if p.is_dark { 220 } else { 235 }),
        p.hairline,
        p,
        &mut inter,
        format!("MOTHERBOARD / VRM · {:.0}°C", mb_temp),
    );
    let vrm_rect = Rect::from_min_size(
        Pos2::new(mb_rect.min.x + 8.0, mb_rect.min.y + 8.0),
        Vec2::new(mb_rect.width() * 0.42, 12.0),
    );
    painter.rect_filled(vrm_rect, Rounding::same(1.5), with_alpha(p.rule_strong, 110));
    painter.text(
        Pos2::new(mb_rect.max.x - 6.0, mb_rect.min.y + 10.0),
        Align2::RIGHT_CENTER,
        format!("MB {:.0}°C", mb_temp),
        FontId::monospace(8.5),
        p.ink_dim,
    );

    // 3. Rear Exhaust Fan
    let rear_fan_rect = Rect::from_min_size(
        Pos2::new(main_chamber.min.x + 6.0, main_chamber.min.y + 12.0),
        Vec2::new((mb_rect.min.x - main_chamber.min.x - 12.0).max(38.0), main_chamber.height() * 0.36),
    );
    let case_rpm = tp.case_fan_rpm;
    let case_speed = (case_rpm as f64 / 300.0).clamp(1.2, 9.0);
    draw_part_box(
        painter,
        rear_fan_rect,
        ChassisPart::RearFan,
        selected_part,
        hover_pos,
        clicked_pos,
        with_alpha(p.surface, 180),
        p.hairline,
        p,
        &mut inter,
        format!("REAR EXHAUST FAN · {} RPM", case_rpm),
    );
    let rf_rad = (rear_fan_rect.width().min(rear_fan_rect.height() - 16.0) * 0.44).clamp(10.0, 28.0);
    draw_spinning_fan(
        painter,
        Pos2::new(rear_fan_rect.center().x, rear_fan_rect.center().y - 6.0),
        rf_rad,
        (anim_time * case_speed) as f32,
        p.ink_mid,
        p,
    );
    painter.text(
        Pos2::new(rear_fan_rect.center().x, rear_fan_rect.max.y - 7.0),
        Align2::CENTER_CENTER,
        format!("{} RPM", case_rpm),
        FontId::monospace(8.0),
        p.ink_dim,
    );

    // 4. Rear I/O / Network Port
    let net_rect = Rect::from_min_size(
        Pos2::new(main_chamber.min.x + 6.0, rear_fan_rect.max.y + 8.0),
        Vec2::new(rear_fan_rect.width(), (main_chamber.max.y - rear_fan_rect.max.y - 14.0).clamp(38.0, 74.0)),
    );
    let net_active = (snap.net_rx_kbs + snap.net_tx_kbs) > 5.0;
    draw_part_box(
        painter,
        net_rect,
        ChassisPart::Network,
        selected_part,
        hover_pos,
        clicked_pos,
        with_alpha(p.surface, 180),
        if net_active { p.accent } else { p.hairline },
        p,
        &mut inter,
        format!(
            "NETWORK · ↓{} ↑{}",
            format_rate_kbs(snap.net_rx_kbs),
            format_rate_kbs(snap.net_tx_kbs)
        ),
    );
    painter.text(
        Pos2::new(net_rect.center().x, net_rect.min.y + 11.0),
        Align2::CENTER_CENTER,
        "NIC I/O",
        FontId::monospace(8.0),
        p.ink_dim,
    );
    painter.text(
        Pos2::new(net_rect.center().x, net_rect.center().y + 2.0),
        Align2::CENTER_CENTER,
        format!("↓{}", format_rate_kbs(snap.net_rx_kbs)),
        FontId::monospace(8.0),
        if snap.net_rx_kbs > 5.0 { p.accent } else { p.ink_mid },
    );
    painter.text(
        Pos2::new(net_rect.center().x, net_rect.max.y - 10.0),
        Align2::CENTER_CENTER,
        format!("↑{}", format_rate_kbs(snap.net_tx_kbs)),
        FontId::monospace(8.0),
        p.ink_dim,
    );

    // 5. Front Intake Fans (×2)
    let front_col_x = mb_rect.max.x + 8.0;
    let front_col_w = (main_chamber.max.x - front_col_x - 6.0).max(46.0);
    let front_fans_rect = Rect::from_min_max(
        Pos2::new(front_col_x, main_chamber.min.y + 10.0),
        Pos2::new(front_col_x + front_col_w, main_chamber.max.y - 8.0),
    );
    draw_part_box(
        painter,
        front_fans_rect,
        ChassisPart::FrontFans,
        selected_part,
        hover_pos,
        clicked_pos,
        with_alpha(p.surface, 170),
        p.hairline,
        p,
        &mut inter,
        format!("FRONT INTAKE FANS (×2) · {} RPM", case_rpm),
    );
    let ff_rad = (front_col_w * 0.36).min(front_fans_rect.height() * 0.19).clamp(11.0, 27.0);
    for (idx, frac) in [0.27_f32, 0.67_f32].iter().enumerate() {
        let fc = Pos2::new(
            front_fans_rect.center().x,
            front_fans_rect.min.y + front_fans_rect.height() * *frac,
        );
        draw_spinning_fan(
            painter,
            fc,
            ff_rad,
            -(anim_time * case_speed + idx as f64 * 0.7) as f32,
            p.accent,
            p,
        );
    }
    painter.text(
        Pos2::new(front_fans_rect.center().x, front_fans_rect.max.y - 9.0),
        Align2::CENTER_CENTER,
        format!("IN {} RPM", case_rpm),
        FontId::monospace(8.0),
        p.ink_dim,
    );

    // 6. CPU Cooler & Socket
    let cpu_rect = Rect::from_min_size(
        Pos2::new(mb_rect.min.x + 12.0, mb_rect.min.y + 26.0),
        Vec2::new(mb_rect.width() * 0.48, mb_rect.height() * 0.40),
    );
    let cpu_col = thermal_color(tp.cpu_temp_c, p);
    draw_part_box(
        painter,
        cpu_rect,
        ChassisPart::Cpu,
        selected_part,
        hover_pos,
        clicked_pos,
        with_alpha(cpu_col, if p.is_dark { 26 } else { 18 }),
        cpu_col,
        p,
        &mut inter,
        format!(
            "CPU {} · {:.1}% · {:.0}°C · {:.0}W · {} RPM",
            truncate(&snap.cpu_brand, 24),
            snap.cpu_total_pct,
            tp.cpu_temp_c,
            tp.cpu_watts,
            tp.cpu_fan_rpm
        ),
    );
    let cpu_fan_r = (cpu_rect.height() * 0.34).min(cpu_rect.width() * 0.24).clamp(12.0, 30.0);
    let cpu_fan_c = Pos2::new(cpu_rect.min.x + cpu_fan_r + 10.0, cpu_rect.center().y + 4.0);
    let cpu_speed = (tp.cpu_fan_rpm as f64 / 260.0).clamp(1.5, 11.0);
    draw_spinning_fan(painter, cpu_fan_c, cpu_fan_r, (anim_time * cpu_speed) as f32, cpu_col, p);

    let cpu_tx = cpu_fan_c.x + cpu_fan_r + 10.0;
    painter.text(Pos2::new(cpu_rect.min.x + 8.0, cpu_rect.min.y + 10.0), Align2::LEFT_CENTER, "CPU", FontId::monospace(9.5), cpu_col);
    painter.text(
        Pos2::new(cpu_rect.max.x - 7.0, cpu_rect.min.y + 10.0),
        Align2::RIGHT_CENTER,
        format!("{:.0}°C{}", tp.cpu_temp_c, if tp.cpu_temp_measured { "" } else { "~" }),
        FontId::monospace(9.5),
        cpu_col,
    );
    painter.text(Pos2::new(cpu_tx, cpu_rect.center().y - 10.0), Align2::LEFT_CENTER, format!("{:.1}%", snap.cpu_total_pct), FontId::monospace(14.0), p.ink);
    painter.text(Pos2::new(cpu_tx, cpu_rect.center().y + 7.0), Align2::LEFT_CENTER, format!("{:.0}W · {}MHz", tp.cpu_watts, snap.cpu_freq_mhz), FontId::monospace(8.5), p.ink_mid);
    painter.text(Pos2::new(cpu_tx, cpu_rect.center().y + 20.0), Align2::LEFT_CENTER, format!("FAN {} RPM", tp.cpu_fan_rpm), FontId::monospace(8.5), p.ink_dim);

    // 7. RAM DIMM Slots (×4)
    let ram_rect = Rect::from_min_max(
        Pos2::new(cpu_rect.max.x + 12.0, cpu_rect.min.y),
        Pos2::new(mb_rect.max.x - 10.0, cpu_rect.max.y),
    );
    let ram_ratio = if snap.ram_total_gb > 0.0 {
        (snap.ram_used_gb / snap.ram_total_gb).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    draw_part_box(
        painter,
        ram_rect,
        ChassisPart::Ram,
        selected_part,
        hover_pos,
        clicked_pos,
        with_alpha(p.surface, 200),
        if ram_ratio > 0.85 { p.danger } else { p.hairline },
        p,
        &mut inter,
        format!(
            "MEMORY · {:.1} / {:.1} GB ({:.0}%)",
            snap.ram_used_gb,
            snap.ram_total_gb,
            ram_ratio * 100.0
        ),
    );
    painter.text(Pos2::new(ram_rect.center().x, ram_rect.min.y + 10.0), Align2::CENTER_CENTER, format!("RAM {:.0}%", ram_ratio * 100.0), FontId::monospace(9.0), p.ink);
    let sticks_area = Rect::from_min_max(
        Pos2::new(ram_rect.min.x + 10.0, ram_rect.min.y + 22.0),
        Pos2::new(ram_rect.max.x - 10.0, ram_rect.max.y - 22.0),
    );
    let stick_gap = 5.0_f32;
    let stick_w = ((sticks_area.width() - stick_gap * 3.0) / 4.0).max(5.0);
    for i in 0..4 {
        let sx = sticks_area.min.x + i as f32 * (stick_w + stick_gap);
        let sr = Rect::from_min_size(Pos2::new(sx, sticks_area.min.y), Vec2::new(stick_w, sticks_area.height()));
        painter.rect(sr, Rounding::same(1.5), p.well, Stroke::new(0.8_f32, p.hairline));
        let fh = (sr.height() - 2.0) * ram_ratio;
        let fcol = if ram_ratio > 0.85 { p.danger } else { p.accent };
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(sr.min.x + 1.0, sr.max.y - 1.0 - fh),
                Pos2::new(sr.max.x - 1.0, sr.max.y - 1.0),
            ),
            Rounding::same(1.0),
            with_alpha(fcol, 195),
        );
    }
    painter.text(Pos2::new(ram_rect.center().x, ram_rect.max.y - 10.0), Align2::CENTER_CENTER, format!("{:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(8.5), p.ink_mid);

    // 8. M.2 NVMe SSD Slot
    let ssd_rect = Rect::from_min_size(
        Pos2::new(cpu_rect.min.x, cpu_rect.max.y + 8.0),
        Vec2::new(mb_rect.width() - 22.0, (mb_rect.height() * 0.13).clamp(24.0, 34.0)),
    );
    let disk_rate = snap.disk_read_kbs + snap.disk_write_kbs;
    let ssd_temp_str = tp.ssd_temp_c.map(|t| format!("{:.0}°C", t)).unwrap_or_else(|| "—".into());
    let main_disk_str = snap
        .disks
        .first()
        .map(|d| format!("{} {:.0}/{:.0}GB", d.mount, d.used_gb, d.total_gb))
        .unwrap_or_default();
    draw_part_box(
        painter,
        ssd_rect,
        ChassisPart::Storage,
        selected_part,
        hover_pos,
        clicked_pos,
        with_alpha(p.surface, 210),
        if disk_rate > 5120.0 { p.warn } else { p.hairline },
        p,
        &mut inter,
        format!("M.2 NVMe / SSD · {} · Temp {} · {}", format_rate_kbs(disk_rate), ssd_temp_str, main_disk_str),
    );
    let led_col = if disk_rate > 50.0 && ((anim_time * 6.0) as i64 % 2 == 0) { p.warn } else { p.accent };
    painter.circle_filled(Pos2::new(ssd_rect.min.x + 10.0, ssd_rect.center().y), 3.0, led_col);
    painter.text(Pos2::new(ssd_rect.min.x + 20.0, ssd_rect.center().y), Align2::LEFT_CENTER, format!("M.2 NVMe  ·  {}", main_disk_str), FontId::monospace(8.5), p.ink);
    painter.text(Pos2::new(ssd_rect.max.x - 8.0, ssd_rect.center().y), Align2::RIGHT_CENTER, format!("I/O {}  ·  {}", format_rate_kbs(disk_rate), ssd_temp_str), FontId::monospace(8.5), p.ink_mid);

    // 9. Horizontal PCIe Graphics Card (GPU)
    let gpu_rect = Rect::from_min_max(
        Pos2::new(mb_rect.min.x + 6.0, ssd_rect.max.y + 10.0),
        Pos2::new(mb_rect.max.x + 14.0, mb_rect.max.y - 8.0),
    );
    let gpu_temp = gpu.temp_c.unwrap_or(45.0);
    let gpu_col = thermal_color(gpu_temp, p);
    draw_part_box(
        painter,
        gpu_rect,
        ChassisPart::Gpu,
        selected_part,
        hover_pos,
        clicked_pos,
        with_alpha(gpu_col, if p.is_dark { 28 } else { 18 }),
        gpu_col,
        p,
        &mut inter,
        format!(
            "GPU {} · {:.0}% · VRAM {:.0}/{:.0}MB · {:.0}°C · {:.0}W",
            gpu.name, gpu.util_pct, gpu.vram_used_mb, gpu.vram_total_mb, gpu_temp, tp.gpu_watts
        ),
    );
    painter.line_segment(
        [Pos2::new(gpu_rect.min.x + 4.0, gpu_rect.min.y + 3.0), Pos2::new(gpu_rect.max.x - 4.0, gpu_rect.min.y + 3.0)],
        Stroke::new(2.0_f32, with_alpha(gpu_col, 160)),
    );
    let gpu_fan_r = (gpu_rect.height() * 0.30).min(gpu_rect.width() * 0.11).clamp(11.0, 24.0);
    let gpu_fan_pct = gpu.fan_pct.unwrap_or((gpu.util_pct * 0.7).max(20.0));
    let gpu_speed = ((gpu_fan_pct as f64 / 15.0).max(0.8)).min(10.0);
    let gf1 = Pos2::new(gpu_rect.min.x + gpu_fan_r + 12.0, gpu_rect.center().y + 6.0);
    let gf2 = Pos2::new(gf1.x + gpu_fan_r * 2.35, gpu_rect.center().y + 6.0);
    draw_spinning_fan(painter, gf1, gpu_fan_r, (anim_time * gpu_speed) as f32, gpu_col, p);
    draw_spinning_fan(painter, gf2, gpu_fan_r, (anim_time * gpu_speed + 0.5) as f32, gpu_col, p);

    painter.text(Pos2::new(gpu_rect.min.x + 8.0, gpu_rect.min.y + 12.0), Align2::LEFT_CENTER, truncate(&gpu.name, 28), FontId::monospace(8.5), p.ink);
    painter.text(Pos2::new(gpu_rect.max.x - 8.0, gpu_rect.min.y + 12.0), Align2::RIGHT_CENTER, format!("{:.0}°C · {:.0}W · FAN {:.0}%", gpu_temp, tp.gpu_watts, gpu_fan_pct), FontId::monospace(8.5), gpu_col);

    let gtx = gf2.x + gpu_fan_r + 12.0;
    if gtx + 65.0 < gpu_rect.max.x {
        painter.text(Pos2::new(gtx, gpu_rect.center().y - 2.0), Align2::LEFT_CENTER, format!("GPU {:.0}%", gpu.util_pct), FontId::monospace(12.5), p.ink);
        let vram_str = if gpu.vram_total_mb > 0.0 {
            format!("VRAM {:.1}/{:.1}GB", gpu.vram_used_mb / 1024.0, gpu.vram_total_mb / 1024.0)
        } else {
            "VRAM —".into()
        };
        painter.text(Pos2::new(gtx, gpu_rect.center().y + 13.0), Align2::LEFT_CENTER, vram_str, FontId::monospace(8.5), p.ink_mid);
        if let Some(clk) = gpu.clock_core_mhz {
            painter.text(Pos2::new(gpu_rect.max.x - 8.0, gpu_rect.center().y + 13.0), Align2::RIGHT_CENTER, format!("{} MHz", clk), FontId::monospace(8.0), p.ink_dim);
        }
    }

    // 10. Bottom PSU Shroud
    let psu_box = Rect::from_min_max(
        Pos2::new(psu_chamber.min.x + 6.0, psu_chamber.min.y + 4.0),
        Pos2::new(psu_chamber.max.x - 6.0, psu_chamber.max.y - 4.0),
    );
    let yen_month_8h = yen_per_h * 8.0 * 30.0;
    draw_part_box(
        painter,
        psu_box,
        ChassisPart::Psu,
        selected_part,
        hover_pos,
        clicked_pos,
        p.card,
        p.rule_strong,
        p,
        &mut inter,
        format!(
            "PSU / POWER · {:.0} W (GPU {:.0}W + CPU {:.0}W + SYS {:.0}W) · ¥{:.1}/h · ¥{:.0}/月(8h)",
            tp.total_watts, tp.gpu_watts, tp.cpu_watts, tp.system_misc_watts, yen_per_h, yen_month_8h
        ),
    );
    let psu_fan_r = (psu_box.height() * 0.36).clamp(10.0, 20.0);
    draw_spinning_fan(painter, Pos2::new(psu_box.min.x + psu_fan_r + 12.0, psu_box.center().y), psu_fan_r, (anim_time * 2.2) as f32, p.ink_dim, p);
    let ptx = psu_box.min.x + psu_fan_r * 2.0 + 24.0;
    painter.text(Pos2::new(ptx, psu_box.center().y - 10.0), Align2::LEFT_CENTER, format!("PSU  ·  {:.0} W", tp.total_watts), FontId::monospace(12.0), p.ink);
    painter.text(Pos2::new(ptx, psu_box.center().y + 9.0), Align2::LEFT_CENTER, format!("GPU {:.0}W  +  CPU {:.0}W  +  SYS {:.0}W", tp.gpu_watts, tp.cpu_watts, tp.system_misc_watts), FontId::monospace(8.5), p.ink_mid);
    painter.text(Pos2::new(psu_box.max.x - 10.0, psu_box.center().y - 10.0), Align2::RIGHT_CENTER, format!("¥{:.1} / h", yen_per_h), FontId::monospace(11.5), p.accent);
    painter.text(
        Pos2::new(psu_box.max.x - 10.0, psu_box.center().y + 9.0),
        Align2::RIGHT_CENTER,
        if ja {
            format!("月 ¥{:.0} (8h/日) · 累計 {:.1}Wh", yen_month_8h, tp.session_wh)
        } else {
            format!("¥{:.0}/mo (8h/d) · {:.1}Wh", yen_month_8h, tp.session_wh)
        },
        FontId::monospace(8.5),
        p.ink_dim,
    );

    inter
}

#[allow(clippy::too_many_arguments)]
fn draw_laptop_cutaway(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
    yen_per_kwh: f32,
    anim_time: f64,
    selected_part: Option<ChassisPart>,
    hover_pos: Option<Pos2>,
    clicked_pos: Option<Pos2>,
    ja: bool,
    p: &Palette,
) -> ChassisInteraction {
    let mut inter = ChassisInteraction::default();
    let tp = &snap.thermal_power;
    let gpu = &snap.gpu;

    let aspect = 1.46_f32;
    let max_w = (area.width() - 12.0).max(260.0);
    let max_h = (area.height() - 28.0).max(200.0);
    let (cw, ch) = if max_w / max_h > aspect {
        (max_h * aspect, max_h)
    } else {
        (max_w, max_w / aspect)
    };
    let deck = Rect::from_center_size(
        Pos2::new(area.center().x, area.center().y + 4.0),
        Vec2::new(cw, ch),
    );

    painter.text(
        Pos2::new(area.min.x + 2.0, area.min.y + 8.0),
        Align2::LEFT_CENTER,
        if ja {
            "ノート PC 内部図（ボトムカバー開放・リアルタイム監視）"
        } else {
            "LAPTOP CUTAWAY (BOTTOM COVER OPEN · LIVE TELEMETRY)"
        },
        FontId::proportional(10.5),
        p.ink,
    );
    let yen_per_h = (tp.total_watts as f64 / 1000.0) * yen_per_kwh as f64;
    painter.text(
        Pos2::new(area.max.x - 2.0, area.min.y + 8.0),
        Align2::RIGHT_CENTER,
        format!("{:.0} W  ·  ¥{:.1}/h", tp.total_watts, yen_per_h),
        FontId::monospace(9.5),
        p.ink_mid,
    );

    painter.rect(deck, Rounding::same(12.0), p.surface, Stroke::new(2.0_f32, p.rule_strong));
    let inner = deck.shrink(10.0);
    painter.rect(inner, Rounding::same(8.0), p.well, Stroke::new(1.0_f32, p.hairline));

    let top_h = inner.height() * 0.58;
    let top_zone = Rect::from_min_size(inner.min, Vec2::new(inner.width(), top_h));
    let bat_zone = Rect::from_min_max(
        Pos2::new(inner.min.x + 8.0, top_zone.max.y + 8.0),
        Pos2::new(inner.max.x - 8.0, inner.max.y - 6.0),
    );

    let fan_w = top_zone.width() * 0.17;
    let lfan = Rect::from_min_size(Pos2::new(top_zone.min.x + 6.0, top_zone.min.y + 6.0), Vec2::new(fan_w, top_zone.height() * 0.62));
    let rfan = Rect::from_min_size(Pos2::new(top_zone.max.x - 6.0 - fan_w, top_zone.min.y + 6.0), Vec2::new(fan_w, top_zone.height() * 0.62));
    let cpu_col = thermal_color(tp.cpu_temp_c, p);
    let gpu_temp = gpu.temp_c.unwrap_or(45.0);
    let gpu_col = thermal_color(gpu_temp, p);

    draw_part_box(painter, lfan, ChassisPart::RearFan, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("CPU BLOWER FAN · {} RPM", tp.cpu_fan_rpm));
    draw_part_box(painter, rfan, ChassisPart::FrontFans, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("GPU BLOWER FAN · {:.0}%", gpu.fan_pct.unwrap_or(30.0)));
    let br = (fan_w * 0.36).min(lfan.height() * 0.36).clamp(11.0, 26.0);
    draw_spinning_fan(painter, lfan.center(), br, (anim_time * (tp.cpu_fan_rpm as f64 / 260.0).clamp(1.5, 10.0)) as f32, cpu_col, p);
    draw_spinning_fan(painter, rfan.center(), br, -(anim_time * 4.0) as f32, gpu_col, p);

    let pipe_y = top_zone.min.y + top_zone.height() * 0.28;
    painter.line_segment([Pos2::new(lfan.max.x, pipe_y - 3.0), Pos2::new(rfan.min.x, pipe_y - 3.0)], Stroke::new(3.5_f32, with_alpha(p.warn, 150)));
    painter.line_segment([Pos2::new(lfan.max.x, pipe_y + 3.0), Pos2::new(rfan.min.x, pipe_y + 3.0)], Stroke::new(3.5_f32, with_alpha(p.warn, 120)));

    let mid_l = lfan.max.x + 10.0;
    let mid_r = rfan.min.x - 10.0;
    let mid_w = (mid_r - mid_l).max(120.0);
    let die_w = (mid_w - 10.0) * 0.5;
    let die_h = top_zone.height() * 0.44;
    let cpu_die = Rect::from_min_size(Pos2::new(mid_l, top_zone.min.y + 10.0), Vec2::new(die_w, die_h));
    let gpu_die = Rect::from_min_size(Pos2::new(mid_l + die_w + 10.0, top_zone.min.y + 10.0), Vec2::new(die_w, die_h));

    draw_part_box(painter, cpu_die, ChassisPart::Cpu, selected_part, hover_pos, clicked_pos, with_alpha(cpu_col, 26), cpu_col, p, &mut inter, format!("CPU · {:.1}% · {:.0}°C · {:.0}W", snap.cpu_total_pct, tp.cpu_temp_c, tp.cpu_watts));
    painter.text(Pos2::new(cpu_die.center().x, cpu_die.center().y - 10.0), Align2::CENTER_CENTER, format!("CPU {:.0}%", snap.cpu_total_pct), FontId::monospace(11.5), p.ink);
    painter.text(Pos2::new(cpu_die.center().x, cpu_die.center().y + 8.0), Align2::CENTER_CENTER, format!("{:.0}°C · {:.0}W", tp.cpu_temp_c, tp.cpu_watts), FontId::monospace(9.0), cpu_col);

    draw_part_box(painter, gpu_die, ChassisPart::Gpu, selected_part, hover_pos, clicked_pos, with_alpha(gpu_col, 26), gpu_col, p, &mut inter, format!("GPU · {:.0}% · {:.0}°C · {:.0}W", gpu.util_pct, gpu_temp, tp.gpu_watts));
    painter.text(Pos2::new(gpu_die.center().x, gpu_die.center().y - 10.0), Align2::CENTER_CENTER, format!("GPU {:.0}%", gpu.util_pct), FontId::monospace(11.5), p.ink);
    painter.text(Pos2::new(gpu_die.center().x, gpu_die.center().y + 8.0), Align2::CENTER_CENTER, format!("{:.0}°C · {:.0}W", gpu_temp, tp.gpu_watts), FontId::monospace(9.0), gpu_col);

    let lower_y = cpu_die.max.y + 10.0;
    let lower_h = (top_zone.max.y - lower_y - 4.0).max(28.0);
    let ram_r = Rect::from_min_size(Pos2::new(mid_l, lower_y), Vec2::new(die_w, lower_h));
    let ssd_r = Rect::from_min_size(Pos2::new(mid_l + die_w + 10.0, lower_y), Vec2::new(die_w, lower_h));

    let ram_pct = if snap.ram_total_gb > 0.0 { snap.ram_used_gb / snap.ram_total_gb * 100.0 } else { 0.0 };
    draw_part_box(painter, ram_r, ChassisPart::Ram, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("SO-DIMM RAM · {:.1}/{:.0} GB ({:.0}%)", snap.ram_used_gb, snap.ram_total_gb, ram_pct));
    painter.text(ram_r.center(), Align2::CENTER_CENTER, format!("SO-DIMM {:.1}/{:.0}GB", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(9.0), p.ink);

    let disk_rate = snap.disk_read_kbs + snap.disk_write_kbs;
    draw_part_box(painter, ssd_r, ChassisPart::Storage, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("M.2 NVMe · {}", format_rate_kbs(disk_rate)));
    painter.text(ssd_r.center(), Align2::CENTER_CENTER, format!("M.2 {}", format_rate_kbs(disk_rate)), FontId::monospace(9.0), p.ink);

    let bat_label = match tp.battery_pct {
        Some(pct) => format!("BATTERY {:.0}% ({})  ·  {:.0} W  ·  ¥{:.1}/h", pct, if tp.battery_charging { "AC" } else { "BAT" }, tp.total_watts, yen_per_h),
        None => format!("POWER / BATTERY BAY  ·  {:.0} W  ·  ¥{:.1}/h", tp.total_watts, yen_per_h),
    };
    draw_part_box(painter, bat_zone, ChassisPart::Battery, selected_part, hover_pos, clicked_pos, p.card, p.rule_strong, p, &mut inter, bat_label.clone());
    let cells_area = bat_zone.shrink2(Vec2::new(14.0, 14.0));
    let cell_w = (cells_area.width() - 18.0) / 4.0;
    let fill_frac = tp.battery_pct.unwrap_or(100.0) / 100.0;
    for i in 0..4 {
        let cr = Rect::from_min_size(
            Pos2::new(cells_area.min.x + i as f32 * (cell_w + 6.0), cells_area.min.y + 12.0),
            Vec2::new(cell_w, (cells_area.height() - 16.0).max(16.0)),
        );
        let cell_fill = ((fill_frac * 4.0) - i as f32).clamp(0.0, 1.0);
        painter.rect(cr, Rounding::same(3.0), p.well, Stroke::new(0.8_f32, p.hairline));
        painter.rect_filled(
            Rect::from_min_size(cr.min + Vec2::splat(1.0), Vec2::new((cr.width() - 2.0) * cell_fill, cr.height() - 2.0)),
            Rounding::same(2.0),
            with_alpha(p.accent, 60),
        );
    }
    painter.text(Pos2::new(bat_zone.center().x, bat_zone.min.y + 13.0), Align2::CENTER_CENTER, bat_label, FontId::monospace(9.5), p.ink);

    inter
}
