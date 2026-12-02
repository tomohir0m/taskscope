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
        ChassisFormFactor::MacMini => draw_mac_mini(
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
        ChassisFormFactor::MacStudio => draw_mac_studio(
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
        ChassisFormFactor::MacPro => draw_mac_pro(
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
        ChassisFormFactor::IMac => draw_imac(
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
        ChassisFormFactor::MacBookPro => draw_macbook_pro(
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
        ChassisFormFactor::MacBookAir => draw_macbook_air(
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

fn draw_mac_header(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
    fallback_title: &str,
    yen_per_kwh: f32,
    p: &Palette,
) {
    let tp = &snap.thermal_power;
    let yen_per_h = (tp.total_watts / 1000.0) * yen_per_kwh;
    let left = if !snap.detected_model.is_empty() {
        format!("{}  ·  {}", fallback_title, snap.detected_model)
    } else {
        fallback_title.to_string()
    };
    painter.text(
        Pos2::new(area.min.x + 2.0, area.min.y + 8.0),
        Align2::LEFT_CENTER,
        truncate(&left, 62),
        FontId::proportional(10.5),
        p.ink,
    );
    painter.text(
        Pos2::new(area.max.x - 2.0, area.min.y + 8.0),
        Align2::RIGHT_CENTER,
        format!("{:.0} W  ·  ¥{:.2}/h", tp.total_watts, yen_per_h),
        FontId::monospace(9.5),
        p.ink_mid,
    );
}

/// 1. Mac mini — Bottom-cover-removed square unibody top-down cutaway
#[allow(clippy::too_many_arguments)]
fn draw_mac_mini(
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
    let yen_per_h = (tp.total_watts / 1000.0) * yen_per_kwh;

    draw_mac_header(
        painter,
        area,
        snap,
        if ja { "MAC MINI — 底面開放 内部レイアウト" } else { "MAC MINI — UNIBODY INTERNAL CUTAWAY" },
        yen_per_kwh,
        p,
    );

    let side = (area.width() - 24.0).min(area.height() - 28.0).max(200.0);
    let body = Rect::from_center_size(
        Pos2::new(area.center().x, area.min.y + 20.0 + (area.height() - 20.0) * 0.5),
        Vec2::new(side, side),
    );
    // Machined aluminum rounded-square shell
    painter.rect(body, Rounding::same(28.0), p.surface, Stroke::new(2.2_f32, p.rule_strong));
    let inner = body.shrink(12.0);
    painter.rect(inner, Rounding::same(20.0), p.well, Stroke::new(1.0_f32, p.hairline));

    let cpu_col = thermal_color(tp.cpu_temp_c, p);
    let gpu_temp = gpu.temp_c.unwrap_or(tp.cpu_temp_c);
    let gpu_col = thermal_color(gpu_temp, p);

    // Top-left: Massive circular centrifugal turbine blower (iconic Mac mini layout)
    let fan_box = Rect::from_min_size(
        Pos2::new(inner.min.x + 10.0, inner.min.y + 10.0),
        Vec2::new(inner.width() * 0.44, inner.height() * 0.44),
    );
    draw_part_box(
        painter,
        fan_box,
        ChassisPart::RearFan,
        selected_part,
        hover_pos,
        clicked_pos,
        p.card,
        p.hairline,
        p,
        &mut inter,
        format!("MAC MINI TURBINE FAN · {} RPM", tp.cpu_fan_rpm),
    );
    let fr = (fan_box.width().min(fan_box.height()) * 0.37).clamp(16.0, 48.0);
    let rpm_spd = (tp.cpu_fan_rpm as f64 / 240.0).clamp(1.2, 11.0);
    draw_spinning_fan(painter, Pos2::new(fan_box.center().x, fan_box.center().y - 6.0), fr, (anim_time * rpm_spd) as f32, cpu_col, p);
    painter.text(
        Pos2::new(fan_box.center().x, fan_box.max.y - 10.0),
        Align2::CENTER_CENTER,
        format!("BLOWER {} RPM", tp.cpu_fan_rpm),
        FontId::monospace(8.5),
        p.ink_mid,
    );

    // Top-right: Internal 150W PSU module
    let psu_r = Rect::from_min_max(
        Pos2::new(fan_box.max.x + 8.0, inner.min.y + 10.0),
        Pos2::new(inner.max.x - 10.0, fan_box.max.y),
    );
    draw_part_box(
        painter,
        psu_r,
        ChassisPart::Psu,
        selected_part,
        hover_pos,
        clicked_pos,
        p.card,
        p.rule_strong,
        p,
        &mut inter,
        format!("INTERNAL PSU · {:.0}W · ¥{:.2}/h", tp.total_watts, yen_per_h),
    );
    painter.text(Pos2::new(psu_r.center().x, psu_r.center().y - 14.0), Align2::CENTER_CENTER, "INTERNAL PSU", FontId::monospace(8.5), p.ink_dim);
    painter.text(Pos2::new(psu_r.center().x, psu_r.center().y + 3.0), Align2::CENTER_CENTER, format!("{:.0} W", tp.total_watts), FontId::monospace(14.0), p.accent);
    painter.text(Pos2::new(psu_r.center().x, psu_r.center().y + 20.0), Align2::CENTER_CENTER, format!("¥{:.2}/h", yen_per_h), FontId::monospace(8.5), p.ink_mid);

    // Bottom half: Logic board with SoC (CPU + GPU), Unified RAM, NVMe NAND, Rear I/O
    let lb = Rect::from_min_max(
        Pos2::new(inner.min.x + 10.0, fan_box.max.y + 8.0),
        Pos2::new(inner.max.x - 10.0, inner.max.y - 26.0),
    );
    draw_part_box(
        painter,
        lb,
        ChassisPart::Motherboard,
        selected_part,
        hover_pos,
        clicked_pos,
        with_alpha(p.surface, 230),
        p.hairline,
        p,
        &mut inter,
        format!("LOGIC BOARD · {}", truncate(&snap.cpu_brand, 32)),
    );

    let pad = 8.0_f32;
    let half_w = (lb.width() - pad * 3.0) * 0.5;
    let half_h = (lb.height() - pad * 3.0) * 0.5;

    let cpu_r = Rect::from_min_size(Pos2::new(lb.min.x + pad, lb.min.y + pad), Vec2::new(half_w, half_h));
    let gpu_r = Rect::from_min_size(Pos2::new(cpu_r.max.x + pad, lb.min.y + pad), Vec2::new(half_w, half_h));
    let ram_r = Rect::from_min_size(Pos2::new(lb.min.x + pad, cpu_r.max.y + pad), Vec2::new(half_w, half_h));
    let ssd_r = Rect::from_min_size(Pos2::new(ram_r.max.x + pad, gpu_r.max.y + pad), Vec2::new(half_w, half_h));

    draw_part_box(painter, cpu_r, ChassisPart::Cpu, selected_part, hover_pos, clicked_pos, with_alpha(cpu_col, 26), cpu_col, p, &mut inter, format!("SoC CPU · {:.1}% · {:.0}°C · {:.0}W", snap.cpu_total_pct, tp.cpu_temp_c, tp.cpu_watts));
    painter.text(Pos2::new(cpu_r.center().x, cpu_r.center().y - 7.0), Align2::CENTER_CENTER, format!("CPU {:.0}%", snap.cpu_total_pct), FontId::monospace(10.5), p.ink);
    painter.text(Pos2::new(cpu_r.center().x, cpu_r.center().y + 8.0), Align2::CENTER_CENTER, format!("{:.0}°C · {}C", tp.cpu_temp_c, snap.logical_cores), FontId::monospace(8.5), cpu_col);

    draw_part_box(painter, gpu_r, ChassisPart::Gpu, selected_part, hover_pos, clicked_pos, with_alpha(gpu_col, 26), gpu_col, p, &mut inter, format!("SoC GPU · {:.1}% · {}", gpu.util_pct, gpu.name));
    painter.text(Pos2::new(gpu_r.center().x, gpu_r.center().y - 7.0), Align2::CENTER_CENTER, format!("GPU {:.0}%", gpu.util_pct), FontId::monospace(10.5), p.ink);
    painter.text(Pos2::new(gpu_r.center().x, gpu_r.center().y + 8.0), Align2::CENTER_CENTER, format!("{:.0} MB", gpu.vram_used_mb), FontId::monospace(8.5), gpu_col);

    draw_part_box(painter, ram_r, ChassisPart::Ram, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("UNIFIED MEMORY · {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb));
    painter.text(ram_r.center(), Align2::CENTER_CENTER, format!("RAM {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(9.0), p.ink);

    let disk_rate = snap.disk_read_kbs + snap.disk_write_kbs;
    draw_part_box(painter, ssd_r, ChassisPart::Storage, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("APPLE SSD · {}", format_rate_kbs(disk_rate)));
    painter.text(ssd_r.center(), Align2::CENTER_CENTER, format!("SSD {}", format_rate_kbs(disk_rate)), FontId::monospace(9.0), p.ink);

    // Rear I/O bar (Thunderbolt / HDMI / Ethernet / Net rate)
    let io_r = Rect::from_min_max(
        Pos2::new(inner.min.x + 18.0, inner.max.y - 21.0),
        Pos2::new(inner.max.x - 18.0, inner.max.y - 5.0),
    );
    draw_part_box(
        painter,
        io_r,
        ChassisPart::Network,
        selected_part,
        hover_pos,
        clicked_pos,
        p.card,
        p.hairline,
        p,
        &mut inter,
        format!("REAR I/O (TB4 / HDMI / ETH) · ↓{} ↑{}", format_rate_kbs(snap.net_rx_kbs), format_rate_kbs(snap.net_tx_kbs)),
    );
    painter.text(
        io_r.center(),
        Align2::CENTER_CENTER,
        format!("TB4 · HDMI · ETH  |  ↓{} ↑{}", format_rate_kbs(snap.net_rx_kbs), format_rate_kbs(snap.net_tx_kbs)),
        FontId::monospace(8.0),
        p.ink_mid,
    );

    inter
}

/// 2. Mac Studio — Tall machined aluminum block front/internal vertical thermal stack cutaway
#[allow(clippy::too_many_arguments)]
fn draw_mac_studio(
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
    let yen_per_h = (tp.total_watts / 1000.0) * yen_per_kwh;

    draw_mac_header(
        painter,
        area,
        snap,
        if ja { "MAC STUDIO — 縦型サーマルスタック 内部構造図" } else { "MAC STUDIO — VERTICAL THERMAL STACK CUTAWAY" },
        yen_per_kwh,
        p,
    );

    let max_h = (area.height() - 28.0).max(210.0);
    let w = (max_h * 1.18).min(area.width() - 24.0);
    let h = (w / 1.18).min(max_h);
    let body = Rect::from_center_size(
        Pos2::new(area.center().x, area.min.y + 20.0 + (area.height() - 20.0) * 0.5),
        Vec2::new(w, h),
    );

    painter.rect(body, Rounding::same(22.0), p.surface, Stroke::new(2.2_f32, p.rule_strong));
    let inner = body.shrink(11.0);
    painter.rect(inner, Rounding::same(14.0), p.well, Stroke::new(1.0_f32, p.hairline));

    let cpu_col = thermal_color(tp.cpu_temp_c, p);
    let gpu_temp = gpu.temp_c.unwrap_or(tp.cpu_temp_c);
    let gpu_col = thermal_color(gpu_temp, p);

    // Top deck: Twin massive double-sided centrifugal blowers
    let blower_h = inner.height() * 0.34;
    let b_gap = 10.0_f32;
    let bw = (inner.width() - 20.0 - b_gap) * 0.5;
    let lblow = Rect::from_min_size(Pos2::new(inner.min.x + 10.0, inner.min.y + 8.0), Vec2::new(bw, blower_h));
    let rblow = Rect::from_min_size(Pos2::new(lblow.max.x + b_gap, inner.min.y + 8.0), Vec2::new(bw, blower_h));

    draw_part_box(painter, lblow, ChassisPart::RearFan, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("LEFT BLOWER · {} RPM", tp.cpu_fan_rpm));
    draw_part_box(painter, rblow, ChassisPart::FrontFans, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("RIGHT BLOWER · {} RPM", tp.case_fan_rpm));

    let br = (bw.min(blower_h) * 0.35).clamp(14.0, 36.0);
    let spd = (tp.cpu_fan_rpm as f64 / 240.0).clamp(1.2, 11.0);
    draw_spinning_fan(painter, lblow.center(), br, (anim_time * spd) as f32, cpu_col, p);
    draw_spinning_fan(painter, rblow.center(), br, -(anim_time * spd * 0.95) as f32, gpu_col, p);

    // Middle deck: Finned Copper/Aluminum Thermal Module + M-Series Max/Ultra SoC
    let mid_top = lblow.max.y + 8.0;
    let mid_h = inner.height() * 0.34;
    let soc_zone = Rect::from_min_size(Pos2::new(inner.min.x + 10.0, mid_top), Vec2::new(inner.width() - 20.0, mid_h));
    painter.rect(soc_zone, Rounding::same(6.0), with_alpha(p.surface, 230), Stroke::new(1.0_f32, p.hairline));

    // Subtle vertical cooling fin lines across heatsink
    let fin_col = with_alpha(p.warn, 55);
    let fins = 18;
    for i in 1..fins {
        let fx = soc_zone.min.x + (i as f32 / fins as f32) * soc_zone.width();
        painter.line_segment([Pos2::new(fx, soc_zone.min.y + 3.0), Pos2::new(fx, soc_zone.max.y - 3.0)], Stroke::new(0.8_f32, fin_col));
    }

    let cw = (soc_zone.width() - 32.0) / 3.0;
    let cpu_r = Rect::from_min_size(Pos2::new(soc_zone.min.x + 8.0, soc_zone.min.y + 8.0), Vec2::new(cw, soc_zone.height() - 16.0));
    let gpu_r = Rect::from_min_size(Pos2::new(cpu_r.max.x + 8.0, soc_zone.min.y + 8.0), Vec2::new(cw, soc_zone.height() - 16.0));
    let mem_r = Rect::from_min_size(Pos2::new(gpu_r.max.x + 8.0, soc_zone.min.y + 8.0), Vec2::new(cw, soc_zone.height() - 16.0));

    draw_part_box(painter, cpu_r, ChassisPart::Cpu, selected_part, hover_pos, clicked_pos, with_alpha(cpu_col, 30), cpu_col, p, &mut inter, format!("M-SERIES CPU · {:.1}% · {:.0}°C · {:.0}W", snap.cpu_total_pct, tp.cpu_temp_c, tp.cpu_watts));
    painter.text(Pos2::new(cpu_r.center().x, cpu_r.center().y - 9.0), Align2::CENTER_CENTER, format!("CPU {:.0}%", snap.cpu_total_pct), FontId::monospace(11.0), p.ink);
    painter.text(Pos2::new(cpu_r.center().x, cpu_r.center().y + 8.0), Align2::CENTER_CENTER, format!("{:.0}°C · {:.0}W", tp.cpu_temp_c, tp.cpu_watts), FontId::monospace(8.5), cpu_col);

    draw_part_box(painter, gpu_r, ChassisPart::Gpu, selected_part, hover_pos, clicked_pos, with_alpha(gpu_col, 30), gpu_col, p, &mut inter, format!("STUDIO GPU · {:.1}% · {:.0} MB", gpu.util_pct, gpu.vram_used_mb));
    painter.text(Pos2::new(gpu_r.center().x, gpu_r.center().y - 9.0), Align2::CENTER_CENTER, format!("GPU {:.0}%", gpu.util_pct), FontId::monospace(11.0), p.ink);
    painter.text(Pos2::new(gpu_r.center().x, gpu_r.center().y + 8.0), Align2::CENTER_CENTER, format!("{:.0} MB", gpu.vram_used_mb), FontId::monospace(8.5), gpu_col);

    draw_part_box(painter, mem_r, ChassisPart::Ram, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("UNIFIED RAM · {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb));
    painter.text(Pos2::new(mem_r.center().x, mem_r.center().y - 8.0), Align2::CENTER_CENTER, "UNIFIED", FontId::monospace(8.5), p.ink_dim);
    painter.text(Pos2::new(mem_r.center().x, mem_r.center().y + 7.0), Align2::CENTER_CENTER, format!("{:.1}/{:.0}G", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(9.5), p.ink);

    // Bottom deck: 370W Circular PSU + SSD + Front SDXC/TB4 I/O
    let bot_top = soc_zone.max.y + 8.0;
    let bot_h = (inner.max.y - bot_top - 8.0).max(34.0);
    let psu_w = (inner.width() - 28.0) * 0.44;
    let ssd_w = (inner.width() - 28.0) * 0.28;
    let io_w = (inner.width() - 28.0) - psu_w - ssd_w - 8.0;

    let psu_r = Rect::from_min_size(Pos2::new(inner.min.x + 10.0, bot_top), Vec2::new(psu_w, bot_h));
    let ssd_r = Rect::from_min_size(Pos2::new(psu_r.max.x + 8.0, bot_top), Vec2::new(ssd_w, bot_h));
    let net_r = Rect::from_min_size(Pos2::new(ssd_r.max.x + 8.0, bot_top), Vec2::new(io_w, bot_h));

    draw_part_box(painter, psu_r, ChassisPart::Psu, selected_part, hover_pos, clicked_pos, p.card, p.rule_strong, p, &mut inter, format!("STUDIO 370W PSU · {:.0}W · ¥{:.2}/h", tp.total_watts, yen_per_h));
    painter.text(Pos2::new(psu_r.center().x, psu_r.center().y - 7.0), Align2::CENTER_CENTER, format!("PSU {:.0} W", tp.total_watts), FontId::monospace(10.5), p.accent);
    painter.text(Pos2::new(psu_r.center().x, psu_r.center().y + 9.0), Align2::CENTER_CENTER, format!("¥{:.2}/h · 360°吸気", yen_per_h), FontId::monospace(8.0), p.ink_mid);

    let disk_rate = snap.disk_read_kbs + snap.disk_write_kbs;
    draw_part_box(painter, ssd_r, ChassisPart::Storage, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("MODULAR SSD · {}", format_rate_kbs(disk_rate)));
    painter.text(ssd_r.center(), Align2::CENTER_CENTER, format!("SSD\n{}", format_rate_kbs(disk_rate)), FontId::monospace(8.5), p.ink);

    draw_part_box(painter, net_r, ChassisPart::Network, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("10GbE / TB4 / SDXC · ↓{} ↑{}", format_rate_kbs(snap.net_rx_kbs), format_rate_kbs(snap.net_tx_kbs)));
    painter.text(net_r.center(), Align2::CENTER_CENTER, format!("10GbE\n↓{}", format_rate_kbs(snap.net_rx_kbs)), FontId::monospace(8.0), p.ink_mid);

    // Animated upward airflow arrows (intake bottom -> exhaust top rear)
    let phase = ((anim_time * 1.4) % 1.0) as f32;
    for frac in [0.22_f32, 0.78] {
        let ax = inner.min.x + inner.width() * frac;
        let ay = inner.max.y - 16.0 - phase * (inner.height() - 32.0);
        painter.text(Pos2::new(ax, ay), Align2::CENTER_CENTER, "▲", FontId::monospace(10.0), with_alpha(p.accent, 140));
    }

    inter
}

/// 3. Mac Pro — Stainless steel space-frame tower side-open cutaway (3 axial fans + PCIe/MPX + DIMM)
#[allow(clippy::too_many_arguments)]
fn draw_mac_pro(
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
    let yen_per_h = (tp.total_watts / 1000.0) * yen_per_kwh;

    draw_mac_header(
        painter,
        area,
        snap,
        if ja { "MAC PRO — タワー側面開放 内部パーツ図" } else { "MAC PRO — STAINLESS TOWER INTERNAL CUTAWAY" },
        yen_per_kwh,
        p,
    );

    let max_h = (area.height() - 42.0).max(210.0);
    let w = (max_h * 1.15).min(area.width() - 28.0);
    let h = (w / 1.15).min(max_h);
    let body = Rect::from_center_size(
        Pos2::new(area.center().x, area.min.y + 26.0 + (area.height() - 32.0) * 0.5),
        Vec2::new(w, h),
    );

    // Iconic stainless steel top handle rails & feet
    let rail_s = Stroke::new(3.0_f32, p.rule_strong);
    painter.line_segment([Pos2::new(body.min.x + 22.0, body.min.y - 8.0), Pos2::new(body.max.x - 22.0, body.min.y - 8.0)], rail_s);
    painter.line_segment([Pos2::new(body.min.x + 22.0, body.min.y - 8.0), Pos2::new(body.min.x + 22.0, body.min.y)], rail_s);
    painter.line_segment([Pos2::new(body.max.x - 22.0, body.min.y - 8.0), Pos2::new(body.max.x - 22.0, body.min.y)], rail_s);
    painter.line_segment([Pos2::new(body.min.x + 26.0, body.max.y), Pos2::new(body.min.x + 26.0, body.max.y + 8.0)], rail_s);
    painter.line_segment([Pos2::new(body.max.x - 26.0, body.max.y), Pos2::new(body.max.x - 26.0, body.max.y + 8.0)], rail_s);

    painter.rect(body, Rounding::same(8.0), p.surface, Stroke::new(2.2_f32, p.rule_strong));
    let inner = body.shrink(10.0);
    painter.rect(inner, Rounding::same(4.0), p.well, Stroke::new(1.0_f32, p.hairline));

    let cpu_col = thermal_color(tp.cpu_temp_c, p);
    let gpu_temp = gpu.temp_c.unwrap_or(tp.cpu_temp_c);
    let gpu_col = thermal_color(gpu_temp, p);

    // Right wall: 3 massive front axial intake fans (signature Mac Pro lattice intake)
    let fan_col_w = (inner.width() * 0.19).clamp(44.0, 86.0);
    let front_col = Rect::from_min_max(
        Pos2::new(inner.max.x - fan_col_w - 4.0, inner.min.y + 6.0),
        Pos2::new(inner.max.x - 4.0, inner.max.y - 6.0),
    );
    draw_part_box(painter, front_col, ChassisPart::FrontFans, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("3× AXIAL INTAKE FANS · {} RPM", tp.case_fan_rpm));
    let fan_r = ((front_col.height() / 6.6).min(front_col.width() * 0.40)).clamp(11.0, 26.0);
    let spd = (tp.case_fan_rpm as f64 / 230.0).clamp(1.2, 10.0);
    for i in 0..3 {
        let fy = front_col.min.y + front_col.height() * (0.18 + i as f32 * 0.32);
        draw_spinning_fan(painter, Pos2::new(front_col.center().x, fy), fan_r, (anim_time * spd + i as f64) as f32, p.accent, p);
    }

    // Left main chamber
    let main_r = Rect::from_min_max(
        Pos2::new(inner.min.x + 6.0, inner.min.y + 6.0),
        Pos2::new(front_col.min.x - 8.0, inner.max.y - 6.0),
    );

    // Top row: Central CPU thermal shroud + RAM bank
    let top_h = main_r.height() * 0.36;
    let cpu_r = Rect::from_min_size(main_r.min, Vec2::new(main_r.width() * 0.58, top_h));
    let ram_r = Rect::from_min_max(
        Pos2::new(cpu_r.max.x + 8.0, main_r.min.y),
        Pos2::new(main_r.max.x, main_r.min.y + top_h),
    );
    draw_part_box(painter, cpu_r, ChassisPart::Cpu, selected_part, hover_pos, clicked_pos, with_alpha(cpu_col, 26), cpu_col, p, &mut inter, format!("MAC PRO CPU · {:.1}% · {:.0}°C · {:.0}W", snap.cpu_total_pct, tp.cpu_temp_c, tp.cpu_watts));
    painter.text(Pos2::new(cpu_r.center().x, cpu_r.center().y - 10.0), Align2::CENTER_CENTER, format!("CPU {:.0}% ({}C)", snap.cpu_total_pct, snap.logical_cores), FontId::monospace(10.5), p.ink);
    painter.text(Pos2::new(cpu_r.center().x, cpu_r.center().y + 9.0), Align2::CENTER_CENTER, format!("{:.0}°C · {:.0}W", tp.cpu_temp_c, tp.cpu_watts), FontId::monospace(9.0), cpu_col);

    draw_part_box(painter, ram_r, ChassisPart::Ram, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("MEMORY BANK · {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb));
    painter.text(Pos2::new(ram_r.center().x, ram_r.center().y - 8.0), Align2::CENTER_CENTER, "DIMM / UNIFIED", FontId::monospace(8.5), p.ink_dim);
    painter.text(Pos2::new(ram_r.center().x, ram_r.center().y + 8.0), Align2::CENTER_CENTER, format!("{:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(9.5), p.ink);

    // Middle row: Full-length PCIe / MPX GPU Expansion Bay
    let pcie_top = cpu_r.max.y + 8.0;
    let pcie_h = main_r.height() * 0.34;
    let gpu_r = Rect::from_min_size(Pos2::new(main_r.min.x, pcie_top), Vec2::new(main_r.width(), pcie_h));
    draw_part_box(painter, gpu_r, ChassisPart::Gpu, selected_part, hover_pos, clicked_pos, with_alpha(gpu_col, 24), gpu_col, p, &mut inter, format!("PCIe / MPX GPU · {:.1}% · {:.0} MB", gpu.util_pct, gpu.vram_used_mb));
    painter.text(Pos2::new(gpu_r.min.x + 10.0, gpu_r.min.y + 13.0), Align2::LEFT_CENTER, format!("PCIe / MPX BAY · {}", truncate(&gpu.name, 26)), FontId::monospace(9.0), p.ink);
    painter.text(Pos2::new(gpu_r.min.x + 10.0, gpu_r.max.y - 14.0), Align2::LEFT_CENTER, format!("GPU {:.1}% · VRAM {:.0} MB · {:.0}°C · {:.0}W", gpu.util_pct, gpu.vram_used_mb, gpu_temp, tp.gpu_watts), FontId::monospace(9.0), gpu_col);

    // Bottom row: 1.4kW PSU + Storage + 10GbE I/O
    let bot_top = gpu_r.max.y + 8.0;
    let bot_h = (main_r.max.y - bot_top).max(34.0);
    let psu_w = main_r.width() * 0.44;
    let ssd_w = main_r.width() * 0.28;
    let psu_r = Rect::from_min_size(Pos2::new(main_r.min.x, bot_top), Vec2::new(psu_w, bot_h));
    let ssd_r = Rect::from_min_size(Pos2::new(psu_r.max.x + 8.0, bot_top), Vec2::new(ssd_w, bot_h));
    let net_r = Rect::from_min_max(Pos2::new(ssd_r.max.x + 8.0, bot_top), Pos2::new(main_r.max.x, main_r.max.y));

    draw_part_box(painter, psu_r, ChassisPart::Psu, selected_part, hover_pos, clicked_pos, p.card, p.rule_strong, p, &mut inter, format!("MAC PRO PSU · {:.0}W · ¥{:.2}/h", tp.total_watts, yen_per_h));
    painter.text(Pos2::new(psu_r.center().x, psu_r.center().y - 7.0), Align2::CENTER_CENTER, format!("PSU {:.0} W", tp.total_watts), FontId::monospace(10.5), p.accent);
    painter.text(Pos2::new(psu_r.center().x, psu_r.center().y + 9.0), Align2::CENTER_CENTER, format!("¥{:.2}/h", yen_per_h), FontId::monospace(8.5), p.ink_mid);

    let disk_rate = snap.disk_read_kbs + snap.disk_write_kbs;
    draw_part_box(painter, ssd_r, ChassisPart::Storage, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("SSD STORAGE · {}", format_rate_kbs(disk_rate)));
    painter.text(ssd_r.center(), Align2::CENTER_CENTER, format!("SSD\n{}", format_rate_kbs(disk_rate)), FontId::monospace(8.5), p.ink);

    draw_part_box(painter, net_r, ChassisPart::Network, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("DUAL 10GbE · ↓{} ↑{}", format_rate_kbs(snap.net_rx_kbs), format_rate_kbs(snap.net_tx_kbs)));
    painter.text(net_r.center(), Align2::CENTER_CENTER, format!("10GbE\n↓{}", format_rate_kbs(snap.net_rx_kbs)), FontId::monospace(8.0), p.ink_mid);

    // Laminar right-to-left airflow arrows
    let phase = ((anim_time * 1.3) % 1.0) as f32;
    for frac in [0.24_f32, 0.54] {
        let ay = inner.min.y + inner.height() * frac;
        let ax = front_col.min.x - 10.0 - phase * (main_r.width() - 20.0);
        painter.text(Pos2::new(ax, ay), Align2::CENTER_CENTER, "◀", FontId::monospace(10.0), with_alpha(p.accent, 130));
    }

    inter
}

/// 4. iMac — Rear-enclosure-removed ultra-thin all-in-one (compact chin logic board + twin micro fans + stand)
#[allow(clippy::too_many_arguments)]
fn draw_imac(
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
    let yen_per_h = (tp.total_watts / 1000.0) * yen_per_kwh;

    draw_mac_header(
        painter,
        area,
        snap,
        if ja { "IMAC — 背面パネル開放 オールインワン内部図" } else { "IMAC — ALL-IN-ONE REAR CUTAWAY" },
        yen_per_kwh,
        p,
    );

    let avail_h = (area.height() - 30.0).max(220.0);
    let stand_h = (avail_h * 0.16).clamp(26.0, 48.0);
    let disp_h = avail_h - stand_h - 6.0;
    let disp_w = (disp_h * 1.56).min(area.width() - 20.0);
    let disp_rect = Rect::from_min_size(
        Pos2::new(area.center().x - disp_w * 0.5, area.min.y + 20.0),
        Vec2::new(disp_w, disp_h),
    );

    // Iconic aluminum L-stand underneath
    let neck_w = (disp_w * 0.18).clamp(44.0, 86.0);
    let neck = Rect::from_min_size(
        Pos2::new(disp_rect.center().x - neck_w * 0.5, disp_rect.max.y - 2.0),
        Vec2::new(neck_w, stand_h),
    );
    painter.rect(neck, Rounding::same(2.0), p.surface, Stroke::new(1.5_f32, p.rule_strong));
    let foot = Rect::from_min_size(
        Pos2::new(disp_rect.center().x - neck_w * 1.1, neck.max.y - 5.0),
        Vec2::new(neck_w * 2.2, 6.0),
    );
    painter.rect(foot, Rounding::same(2.0), p.surface, Stroke::new(1.5_f32, p.rule_strong));

    // Ultra-thin Display Body
    painter.rect(disp_rect, Rounding::same(10.0), p.surface, Stroke::new(2.0_f32, p.rule_strong));
    let inner = disp_rect.shrink(9.0);
    painter.rect(inner, Rounding::same(6.0), p.well, Stroke::new(1.0_f32, p.hairline));

    let cpu_col = thermal_color(tp.cpu_temp_c, p);
    let gpu_temp = gpu.temp_c.unwrap_or(tp.cpu_temp_c);
    let gpu_col = thermal_color(gpu_temp, p);

    // Upper 48%: Thin Retina display backlight plane & top I/O summary
    let upper_h = inner.height() * 0.44;
    let upper_r = Rect::from_min_size(inner.min, Vec2::new(inner.width(), upper_h));
    painter.text(
        Pos2::new(upper_r.center().x, upper_r.center().y - 12.0),
        Align2::CENTER_CENTER,
        if ja { "4.5K / 5K RETINA ディスプレイ背面バックライト層" } else { "RETINA DISPLAY BACKLIGHT PLANE" },
        FontId::monospace(9.0),
        p.ink_dim,
    );
    painter.text(
        Pos2::new(upper_r.center().x, upper_r.center().y + 8.0),
        Align2::CENTER_CENTER,
        format!("SYSTEM {:.0} W  ·  ¥{:.2}/h  ·  NET ↓{} ↑{}", tp.total_watts, yen_per_h, format_rate_kbs(snap.net_rx_kbs), format_rate_kbs(snap.net_tx_kbs)),
        FontId::monospace(9.5),
        p.ink_mid,
    );

    // Lower 52%: Iconic compact iMac "chin" logic board, twin blowers, speakers, heatpipes
    let chin = Rect::from_min_max(
        Pos2::new(inner.min.x + 6.0, upper_r.max.y + 4.0),
        Pos2::new(inner.max.x - 6.0, inner.max.y - 6.0),
    );
    draw_part_box(painter, chin, ChassisPart::Motherboard, selected_part, hover_pos, clicked_pos, with_alpha(p.surface, 230), p.hairline, p, &mut inter, format!("IMAC LOGIC BOARD · {}", truncate(&snap.cpu_brand, 28)));

    let fan_w = (chin.width() * 0.16).clamp(44.0, 78.0);
    let lfan = Rect::from_min_size(Pos2::new(chin.min.x + 8.0, chin.min.y + 8.0), Vec2::new(fan_w, chin.height() - 16.0));
    let rfan = Rect::from_min_size(Pos2::new(chin.max.x - 8.0 - fan_w, chin.min.y + 8.0), Vec2::new(fan_w, chin.height() - 16.0));
    draw_part_box(painter, lfan, ChassisPart::RearFan, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("LEFT MICRO BLOWER · {} RPM", tp.cpu_fan_rpm));
    draw_part_box(painter, rfan, ChassisPart::FrontFans, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("RIGHT MICRO BLOWER · {} RPM", tp.case_fan_rpm));

    let br = (fan_w * 0.36).min(lfan.height() * 0.34).clamp(11.0, 24.0);
    let spd = (tp.cpu_fan_rpm as f64 / 250.0).clamp(1.2, 10.0);
    draw_spinning_fan(painter, lfan.center(), br, (anim_time * spd) as f32, cpu_col, p);
    draw_spinning_fan(painter, rfan.center(), br, -(anim_time * spd) as f32, gpu_col, p);

    // Copper heatpipe bar linking twin fans through central SoC
    let py = chin.min.y + chin.height() * 0.34;
    painter.line_segment([Pos2::new(lfan.max.x, py), Pos2::new(rfan.min.x, py)], Stroke::new(4.0_f32, with_alpha(p.warn, 150)));

    let mid_l = lfan.max.x + 8.0;
    let mid_r = rfan.min.x - 8.0;
    let mid_w = (mid_r - mid_l).max(120.0);
    let cw = (mid_w - 16.0) / 3.0;
    let top_row_h = (chin.height() - 22.0) * 0.56;
    let bot_row_h = (chin.height() - 22.0) - top_row_h;

    let cpu_r = Rect::from_min_size(Pos2::new(mid_l, chin.min.y + 8.0), Vec2::new(cw, top_row_h));
    let gpu_r = Rect::from_min_size(Pos2::new(cpu_r.max.x + 8.0, chin.min.y + 8.0), Vec2::new(cw, top_row_h));
    let ram_r = Rect::from_min_size(Pos2::new(gpu_r.max.x + 8.0, chin.min.y + 8.0), Vec2::new(cw, top_row_h));

    let ssd_r = Rect::from_min_size(Pos2::new(mid_l, cpu_r.max.y + 6.0), Vec2::new(mid_w * 0.5 - 4.0, bot_row_h));
    let psu_r = Rect::from_min_size(Pos2::new(ssd_r.max.x + 8.0, cpu_r.max.y + 6.0), Vec2::new(mid_w * 0.5 - 4.0, bot_row_h));

    draw_part_box(painter, cpu_r, ChassisPart::Cpu, selected_part, hover_pos, clicked_pos, with_alpha(cpu_col, 26), cpu_col, p, &mut inter, format!("iMac CPU · {:.1}% · {:.0}°C", snap.cpu_total_pct, tp.cpu_temp_c));
    painter.text(Pos2::new(cpu_r.center().x, cpu_r.center().y - 7.0), Align2::CENTER_CENTER, format!("CPU {:.0}%", snap.cpu_total_pct), FontId::monospace(10.0), p.ink);
    painter.text(Pos2::new(cpu_r.center().x, cpu_r.center().y + 7.0), Align2::CENTER_CENTER, format!("{:.0}°C", tp.cpu_temp_c), FontId::monospace(8.5), cpu_col);

    draw_part_box(painter, gpu_r, ChassisPart::Gpu, selected_part, hover_pos, clicked_pos, with_alpha(gpu_col, 26), gpu_col, p, &mut inter, format!("iMac GPU · {:.1}% · {:.0} MB", gpu.util_pct, gpu.vram_used_mb));
    painter.text(Pos2::new(gpu_r.center().x, gpu_r.center().y - 7.0), Align2::CENTER_CENTER, format!("GPU {:.0}%", gpu.util_pct), FontId::monospace(10.0), p.ink);
    painter.text(Pos2::new(gpu_r.center().x, gpu_r.center().y + 7.0), Align2::CENTER_CENTER, format!("{:.0}MB", gpu.vram_used_mb), FontId::monospace(8.5), gpu_col);

    draw_part_box(painter, ram_r, ChassisPart::Ram, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("MEMORY · {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb));
    painter.text(ram_r.center(), Align2::CENTER_CENTER, format!("RAM\n{:.1}/{:.0}G", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(8.5), p.ink);

    let disk_rate = snap.disk_read_kbs + snap.disk_write_kbs;
    draw_part_box(painter, ssd_r, ChassisPart::Storage, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("APPLE SSD · {}", format_rate_kbs(disk_rate)));
    painter.text(ssd_r.center(), Align2::CENTER_CENTER, format!("SSD {}", format_rate_kbs(disk_rate)), FontId::monospace(8.5), p.ink);

    draw_part_box(painter, psu_r, ChassisPart::Psu, selected_part, hover_pos, clicked_pos, p.card, p.rule_strong, p, &mut inter, format!("MAGNETIC POWER · {:.0}W · ¥{:.2}/h", tp.total_watts, yen_per_h));
    painter.text(psu_r.center(), Align2::CENTER_CENTER, format!("PWR {:.0}W · ¥{:.1}/h", tp.total_watts, yen_per_h), FontId::monospace(8.5), p.accent);

    inter
}

/// 5. MacBook Pro — Bottom-case-removed aluminum unibody (dual blowers + heatpipe + 6-cell battery + speakers)
#[allow(clippy::too_many_arguments)]
fn draw_macbook_pro(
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
    let yen_per_h = (tp.total_watts / 1000.0) * yen_per_kwh;

    draw_mac_header(
        painter,
        area,
        snap,
        if ja { "MACBOOK PRO — 底面カバー開放 内部レイアウト" } else { "MACBOOK PRO — BOTTOM-OFF INTERNAL CUTAWAY" },
        yen_per_kwh,
        p,
    );

    let aspect = 1.46_f32;
    let max_w = area.width() - 16.0;
    let max_h = area.height() - 28.0;
    let (w, h) = if max_w / max_h > aspect { (max_h * aspect, max_h) } else { (max_w, max_w / aspect) };
    let deck = Rect::from_center_size(
        Pos2::new(area.center().x, area.min.y + 20.0 + (area.height() - 20.0) * 0.5),
        Vec2::new(w, h),
    );

    painter.rect(deck, Rounding::same(16.0), p.surface, Stroke::new(2.2_f32, p.rule_strong));
    let inner = deck.shrink(10.0);
    painter.rect(inner, Rounding::same(10.0), p.well, Stroke::new(1.0_f32, p.hairline));

    let cpu_col = thermal_color(tp.cpu_temp_c, p);
    let gpu_temp = gpu.temp_c.unwrap_or(tp.cpu_temp_c);
    let gpu_col = thermal_color(gpu_temp, p);

    let top_h = inner.height() * 0.48;
    let top_zone = Rect::from_min_size(inner.min, Vec2::new(inner.width(), top_h));

    // Dual centrifugal fans flanking central SoC logic board
    let fan_w = (top_zone.width() * 0.17).clamp(46.0, 84.0);
    let lfan = Rect::from_min_size(Pos2::new(top_zone.min.x + 6.0, top_zone.min.y + 6.0), Vec2::new(fan_w, top_zone.height() - 12.0));
    let rfan = Rect::from_min_size(Pos2::new(top_zone.max.x - 6.0 - fan_w, top_zone.min.y + 6.0), Vec2::new(fan_w, top_zone.height() - 12.0));
    draw_part_box(painter, lfan, ChassisPart::RearFan, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("LEFT FAN · {} RPM", tp.cpu_fan_rpm));
    draw_part_box(painter, rfan, ChassisPart::FrontFans, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("RIGHT FAN · {} RPM", tp.case_fan_rpm));

    let br = (fan_w * 0.36).min(lfan.height() * 0.34).clamp(12.0, 26.0);
    let spd = (tp.cpu_fan_rpm as f64 / 240.0).clamp(1.2, 11.0);
    draw_spinning_fan(painter, lfan.center(), br, (anim_time * spd) as f32, cpu_col, p);
    draw_spinning_fan(painter, rfan.center(), br, -(anim_time * spd) as f32, gpu_col, p);

    // Dual heatpipes
    let py = top_zone.min.y + top_zone.height() * 0.32;
    painter.line_segment([Pos2::new(lfan.max.x, py - 3.0), Pos2::new(rfan.min.x, py - 3.0)], Stroke::new(3.5_f32, with_alpha(p.warn, 150)));
    painter.line_segment([Pos2::new(lfan.max.x, py + 3.0), Pos2::new(rfan.min.x, py + 3.0)], Stroke::new(3.5_f32, with_alpha(p.warn, 115)));

    let mid_l = lfan.max.x + 8.0;
    let mid_r = rfan.min.x - 8.0;
    let mid_w = (mid_r - mid_l).max(120.0);
    let half_w = (mid_w - 8.0) * 0.5;
    let row1_h = (top_zone.height() - 20.0) * 0.58;
    let row2_h = (top_zone.height() - 20.0) - row1_h;

    let cpu_r = Rect::from_min_size(Pos2::new(mid_l, top_zone.min.y + 6.0), Vec2::new(half_w, row1_h));
    let gpu_r = Rect::from_min_size(Pos2::new(cpu_r.max.x + 8.0, top_zone.min.y + 6.0), Vec2::new(half_w, row1_h));
    let ram_r = Rect::from_min_size(Pos2::new(mid_l, cpu_r.max.y + 8.0), Vec2::new(half_w, row2_h));
    let ssd_r = Rect::from_min_size(Pos2::new(ram_r.max.x + 8.0, gpu_r.max.y + 8.0), Vec2::new(half_w, row2_h));

    draw_part_box(painter, cpu_r, ChassisPart::Cpu, selected_part, hover_pos, clicked_pos, with_alpha(cpu_col, 26), cpu_col, p, &mut inter, format!("CPU · {:.1}% · {:.0}°C · {:.0}W", snap.cpu_total_pct, tp.cpu_temp_c, tp.cpu_watts));
    painter.text(Pos2::new(cpu_r.center().x, cpu_r.center().y - 8.0), Align2::CENTER_CENTER, format!("CPU {:.0}%", snap.cpu_total_pct), FontId::monospace(10.5), p.ink);
    painter.text(Pos2::new(cpu_r.center().x, cpu_r.center().y + 8.0), Align2::CENTER_CENTER, format!("{:.0}°C · {:.0}W", tp.cpu_temp_c, tp.cpu_watts), FontId::monospace(8.5), cpu_col);

    draw_part_box(painter, gpu_r, ChassisPart::Gpu, selected_part, hover_pos, clicked_pos, with_alpha(gpu_col, 26), gpu_col, p, &mut inter, format!("GPU · {:.1}% · {:.0} MB", gpu.util_pct, gpu.vram_used_mb));
    painter.text(Pos2::new(gpu_r.center().x, gpu_r.center().y - 8.0), Align2::CENTER_CENTER, format!("GPU {:.0}%", gpu.util_pct), FontId::monospace(10.5), p.ink);
    painter.text(Pos2::new(gpu_r.center().x, gpu_r.center().y + 8.0), Align2::CENTER_CENTER, format!("{:.0} MB", gpu.vram_used_mb), FontId::monospace(8.5), gpu_col);

    draw_part_box(painter, ram_r, ChassisPart::Ram, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("UNIFIED RAM · {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb));
    painter.text(ram_r.center(), Align2::CENTER_CENTER, format!("RAM {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(8.5), p.ink);

    let disk_rate = snap.disk_read_kbs + snap.disk_write_kbs;
    draw_part_box(painter, ssd_r, ChassisPart::Storage, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("APPLE SSD · {}", format_rate_kbs(disk_rate)));
    painter.text(ssd_r.center(), Align2::CENTER_CENTER, format!("SSD {}", format_rate_kbs(disk_rate)), FontId::monospace(8.5), p.ink);

    // Lower 52%: Speaker chambers left/right + 6-cell segmented Li-Po Battery array
    let spk_w = (inner.width() * 0.11).clamp(24.0, 44.0);
    let bot_top = top_zone.max.y + 6.0;
    let bot_h = (inner.max.y - bot_top - 6.0).max(52.0);
    let lspk = Rect::from_min_size(Pos2::new(inner.min.x + 6.0, bot_top), Vec2::new(spk_w, bot_h));
    let rspk = Rect::from_min_size(Pos2::new(inner.max.x - 6.0 - spk_w, bot_top), Vec2::new(spk_w, bot_h));
    painter.rect(lspk, Rounding::same(4.0), p.card, Stroke::new(0.8_f32, p.hairline));
    painter.rect(rspk, Rounding::same(4.0), p.card, Stroke::new(0.8_f32, p.hairline));
    painter.text(lspk.center(), Align2::CENTER_CENTER, "SPK", FontId::monospace(7.5), p.ink_dim);
    painter.text(rspk.center(), Align2::CENTER_CENTER, "SPK", FontId::monospace(7.5), p.ink_dim);

    let bat_zone = Rect::from_min_max(
        Pos2::new(lspk.max.x + 8.0, bot_top),
        Pos2::new(rspk.min.x - 8.0, inner.max.y - 6.0),
    );
    let bat_label = match tp.battery_pct {
        Some(pct) => format!("6-CELL LI-PO BATTERY {:.0}% ({}) · {:.0}W · ¥{:.2}/h", pct, if tp.battery_charging { "MagSafe AC" } else { "BAT" }, tp.total_watts, yen_per_h),
        None => format!("6-CELL LI-PO BATTERY · {:.0}W · ¥{:.2}/h", tp.total_watts, yen_per_h),
    };
    draw_part_box(painter, bat_zone, ChassisPart::Battery, selected_part, hover_pos, clicked_pos, p.card, p.rule_strong, p, &mut inter, bat_label.clone());
    let cells = bat_zone.shrink2(Vec2::new(10.0, 12.0));
    let cw = (cells.width() - 25.0) / 6.0;
    let fill_frac = tp.battery_pct.unwrap_or(100.0) / 100.0;
    for i in 0..6 {
        let cr = Rect::from_min_size(
            Pos2::new(cells.min.x + i as f32 * (cw + 5.0), cells.min.y + 12.0),
            Vec2::new(cw, (cells.height() - 14.0).max(16.0)),
        );
        let cf = ((fill_frac * 6.0) - i as f32).clamp(0.0, 1.0);
        painter.rect(cr, Rounding::same(3.0), p.well, Stroke::new(0.8_f32, p.hairline));
        painter.rect_filled(
            Rect::from_min_size(cr.min + Vec2::splat(1.0), Vec2::new((cr.width() - 2.0) * cf, cr.height() - 2.0)),
            Rounding::same(2.0),
            with_alpha(p.accent, 65),
        );
    }
    painter.text(Pos2::new(bat_zone.center().x, bat_zone.min.y + 12.0), Align2::CENTER_CENTER, bat_label, FontId::monospace(8.5), p.ink);

    inter
}

/// 6. MacBook Air — Ultra-thin fanless unibody cutaway (passive aluminum/graphite heat spreader + 4-cell battery)
#[allow(clippy::too_many_arguments)]
fn draw_macbook_air(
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
    let yen_per_h = (tp.total_watts / 1000.0) * yen_per_kwh;

    draw_mac_header(
        painter,
        area,
        snap,
        if ja { "MACBOOK AIR — ファンレス底面開放 内部レイアウト" } else { "MACBOOK AIR — FANLESS INTERNAL CUTAWAY" },
        yen_per_kwh,
        p,
    );

    let aspect = 1.48_f32;
    let max_w = area.width() - 16.0;
    let max_h = area.height() - 28.0;
    let (w, h) = if max_w / max_h > aspect { (max_h * aspect, max_h) } else { (max_w, max_w / aspect) };
    let deck = Rect::from_center_size(
        Pos2::new(area.center().x, area.min.y + 20.0 + (area.height() - 20.0) * 0.5),
        Vec2::new(w, h),
    );

    painter.rect(deck, Rounding::same(16.0), p.surface, Stroke::new(2.0_f32, p.rule_strong));
    let inner = deck.shrink(10.0);
    painter.rect(inner, Rounding::same(10.0), p.well, Stroke::new(1.0_f32, p.hairline));

    let cpu_col = thermal_color(tp.cpu_temp_c, p);
    let gpu_temp = gpu.temp_c.unwrap_or(tp.cpu_temp_c);
    let gpu_col = thermal_color(gpu_temp, p);

    // Top 42%: Compact logic board + Passive Graphite Heat Spreader (NO FANS!)
    let top_h = inner.height() * 0.42;
    let lb = Rect::from_min_size(Pos2::new(inner.min.x + 8.0, inner.min.y + 6.0), Vec2::new(inner.width() - 16.0, top_h));
    draw_part_box(painter, lb, ChassisPart::Motherboard, selected_part, hover_pos, clicked_pos, with_alpha(p.surface, 230), p.hairline, p, &mut inter, format!("COMPACT LOGIC BOARD · FANLESS PASSIVE COOLING"));

    // Passive heat spreader badge on left
    let spread_w = (lb.width() * 0.22).clamp(64.0, 118.0);
    let spread_r = Rect::from_min_size(Pos2::new(lb.min.x + 8.0, lb.min.y + 8.0), Vec2::new(spread_w, lb.height() - 16.0));
    draw_part_box(painter, spread_r, ChassisPart::RearFan, selected_part, hover_pos, clicked_pos, with_alpha(cpu_col, 18), p.hairline, p, &mut inter, format!("PASSIVE HEAT SPREADER · FANLESS (0 dB) · {:.0}°C", tp.cpu_temp_c));
    let pulse = ((anim_time * 1.6).sin() * 0.5 + 0.5) as f32;
    painter.circle_stroke(spread_r.center(), 10.0 + pulse * 10.0, Stroke::new(1.0_f32, with_alpha(cpu_col, 120)));
    painter.text(Pos2::new(spread_r.center().x, spread_r.center().y - 8.0), Align2::CENTER_CENTER, if ja { "ファンレス" } else { "FANLESS" }, FontId::monospace(9.5), p.ink);
    painter.text(Pos2::new(spread_r.center().x, spread_r.center().y + 8.0), Align2::CENTER_CENTER, "0 RPM · 0 dB", FontId::monospace(8.0), cpu_col);

    // Center-right: M-series CPU + GPU + Unified RAM + SSD
    let rest_l = spread_r.max.x + 8.0;
    let rest_w = (lb.max.x - 8.0 - rest_l).max(120.0);
    let cw = (rest_w - 8.0) * 0.5;
    let r1h = (lb.height() - 22.0) * 0.58;
    let r2h = (lb.height() - 22.0) - r1h;

    let cpu_r = Rect::from_min_size(Pos2::new(rest_l, lb.min.y + 8.0), Vec2::new(cw, r1h));
    let gpu_r = Rect::from_min_size(Pos2::new(cpu_r.max.x + 8.0, lb.min.y + 8.0), Vec2::new(cw, r1h));
    let ram_r = Rect::from_min_size(Pos2::new(rest_l, cpu_r.max.y + 6.0), Vec2::new(cw, r2h));
    let ssd_r = Rect::from_min_size(Pos2::new(ram_r.max.x + 8.0, gpu_r.max.y + 6.0), Vec2::new(cw, r2h));

    draw_part_box(painter, cpu_r, ChassisPart::Cpu, selected_part, hover_pos, clicked_pos, with_alpha(cpu_col, 26), cpu_col, p, &mut inter, format!("APPLE SILICON CPU · {:.1}% · {:.0}°C · {:.0}W", snap.cpu_total_pct, tp.cpu_temp_c, tp.cpu_watts));
    painter.text(Pos2::new(cpu_r.center().x, cpu_r.center().y - 7.0), Align2::CENTER_CENTER, format!("CPU {:.0}%", snap.cpu_total_pct), FontId::monospace(10.5), p.ink);
    painter.text(Pos2::new(cpu_r.center().x, cpu_r.center().y + 8.0), Align2::CENTER_CENTER, format!("{:.0}°C · {:.0}W", tp.cpu_temp_c, tp.cpu_watts), FontId::monospace(8.5), cpu_col);

    draw_part_box(painter, gpu_r, ChassisPart::Gpu, selected_part, hover_pos, clicked_pos, with_alpha(gpu_col, 26), gpu_col, p, &mut inter, format!("APPLE SILICON GPU · {:.1}% · {:.0} MB", gpu.util_pct, gpu.vram_used_mb));
    painter.text(Pos2::new(gpu_r.center().x, gpu_r.center().y - 7.0), Align2::CENTER_CENTER, format!("GPU {:.0}%", gpu.util_pct), FontId::monospace(10.5), p.ink);
    painter.text(Pos2::new(gpu_r.center().x, gpu_r.center().y + 8.0), Align2::CENTER_CENTER, format!("{:.0} MB", gpu.vram_used_mb), FontId::monospace(8.5), gpu_col);

    draw_part_box(painter, ram_r, ChassisPart::Ram, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("UNIFIED RAM · {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb));
    painter.text(ram_r.center(), Align2::CENTER_CENTER, format!("RAM {:.1}/{:.0} GB", snap.ram_used_gb, snap.ram_total_gb), FontId::monospace(8.5), p.ink);

    let disk_rate = snap.disk_read_kbs + snap.disk_write_kbs;
    draw_part_box(painter, ssd_r, ChassisPart::Storage, selected_part, hover_pos, clicked_pos, p.card, p.hairline, p, &mut inter, format!("APPLE SSD · {}", format_rate_kbs(disk_rate)));
    painter.text(ssd_r.center(), Align2::CENTER_CENTER, format!("SSD {}", format_rate_kbs(disk_rate)), FontId::monospace(8.5), p.ink);

    // Lower 56%: Wide 4-cell Li-Po Battery occupying the majority of the chassis
    let bat_zone = Rect::from_min_max(
        Pos2::new(inner.min.x + 8.0, lb.max.y + 8.0),
        Pos2::new(inner.max.x - 8.0, inner.max.y - 6.0),
    );
    let bat_label = match tp.battery_pct {
        Some(pct) => format!("4-CELL LI-PO BATTERY {:.0}% ({}) · {:.0}W · ¥{:.2}/h", pct, if tp.battery_charging { "MagSafe AC" } else { "BAT" }, tp.total_watts, yen_per_h),
        None => format!("4-CELL LI-PO BATTERY · {:.0}W · ¥{:.2}/h", tp.total_watts, yen_per_h),
    };
    draw_part_box(painter, bat_zone, ChassisPart::Battery, selected_part, hover_pos, clicked_pos, p.card, p.rule_strong, p, &mut inter, bat_label.clone());
    let cells = bat_zone.shrink2(Vec2::new(12.0, 14.0));
    let cw4 = (cells.width() - 18.0) / 4.0;
    let fill_frac = tp.battery_pct.unwrap_or(100.0) / 100.0;
    for i in 0..4 {
        let cr = Rect::from_min_size(
            Pos2::new(cells.min.x + i as f32 * (cw4 + 6.0), cells.min.y + 12.0),
            Vec2::new(cw4, (cells.height() - 14.0).max(18.0)),
        );
        let cf = ((fill_frac * 4.0) - i as f32).clamp(0.0, 1.0);
        painter.rect(cr, Rounding::same(4.0), p.well, Stroke::new(0.8_f32, p.hairline));
        painter.rect_filled(
            Rect::from_min_size(cr.min + Vec2::splat(1.0), Vec2::new((cr.width() - 2.0) * cf, cr.height() - 2.0)),
            Rounding::same(3.0),
            with_alpha(p.accent, 65),
        );
    }
    painter.text(Pos2::new(bat_zone.center().x, bat_zone.min.y + 12.0), Align2::CENTER_CENTER, bat_label, FontId::monospace(8.5), p.ink);

    inter
}
