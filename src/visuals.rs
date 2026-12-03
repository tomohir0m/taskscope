use crate::monitor::{format_rate_kbs, MonitorSnapshot, SystemHistoryPoint};
use crate::store::PerfVizMode;
use crate::theme::{with_alpha, Palette};
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Sense, Shape, Stroke, Vec2};
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerfTimelineChannel {
    Cpu,
    Gpu,
    Memory,
    Disk,
}

#[derive(Debug, Default)]
pub struct PerfInteraction {
    pub hover_telemetry: Option<String>,
    pub clicked_pid: Option<u32>,
    pub hovered_seq: Option<u64>,
    pub clicked_seq: Option<u64>,
    pub channel: Option<PerfTimelineChannel>,
    pub hover_in_timeline: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn draw_perf_plate(
    ui: &mut egui::Ui,
    snap: &MonitorSnapshot,
    history: &VecDeque<SystemHistoryPoint>,
    core_history: &[VecDeque<f32>],
    mode: PerfVizMode,
    pinned_seq: Option<u64>,
    yen_per_kwh: f32,
    ja: bool,
    size: Vec2,
    p: &Palette,
) -> PerfInteraction {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let content = draw_adaptive_plate_frame(ui.painter(), rect, mode.cutout(), p);
    let painter = ui.painter_at(rect.shrink(1.0));
    let hover_pos = resp.hover_pos();
    let clicked_pos = if resp.clicked() {
        resp.interact_pointer_pos().or(hover_pos)
    } else {
        None
    };

    let res = match mode {
        PerfVizMode::Overview => {
            draw_mode_overview(&painter, content, snap, history, pinned_seq, ja, hover_pos, clicked_pos, p)
        }
        PerfVizMode::Cores => draw_mode_cores(&painter, content, snap, core_history, ja, hover_pos, p),
        PerfVizMode::Memory => draw_mode_memory(&painter, content, snap, ja, hover_pos, clicked_pos, p),
        PerfVizMode::Gpu => {
            draw_mode_gpu(&painter, content, snap, history, pinned_seq, ja, hover_pos, clicked_pos, p)
        }
        PerfVizMode::Io => {
            draw_mode_io(&painter, content, snap, history, pinned_seq, ja, hover_pos, clicked_pos, p)
        }
        PerfVizMode::ThermalsPower => {
            draw_mode_thermals_power(&painter, content, snap, history, yen_per_kwh, ja, hover_pos, p)
        }
    };

    if res.clicked_pid.is_some()
        || res.hover_in_timeline
        || (matches!(mode, PerfVizMode::Memory) && res.hover_telemetry.is_some())
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    res
}

fn draw_adaptive_plate_frame(
    painter: &egui::Painter,
    rect: Rect,
    mode_tag: &str,
    p: &Palette,
) -> Rect {
    if p.is_fluent {
        painter.rect(
            rect.shrink(0.5),
            Rounding::same(p.card_radius),
            p.card,
            Stroke::new(1.0_f32, p.hairline),
        );
        rect.shrink2(Vec2::new(20.0, 18.0))
    } else {
        painter.rect(
            rect.shrink(0.5),
            Rounding::same(2.0),
            p.well,
            Stroke::new(1.0_f32, p.hairline),
        );
        let arm = 9.0_f32;
        let m = 7.0_f32;
        let cs = Stroke::new(1.0_f32, p.rule_strong);
        painter.line_segment([Pos2::new(rect.min.x + m, rect.min.y + m), Pos2::new(rect.min.x + m + arm, rect.min.y + m)], cs);
        painter.line_segment([Pos2::new(rect.min.x + m, rect.min.y + m), Pos2::new(rect.min.x + m, rect.min.y + m + arm)], cs);
        painter.line_segment([Pos2::new(rect.max.x - m, rect.min.y + m), Pos2::new(rect.max.x - m - arm, rect.min.y + m)], cs);
        painter.line_segment([Pos2::new(rect.max.x - m, rect.min.y + m), Pos2::new(rect.max.x - m, rect.min.y + m + arm)], cs);
        painter.line_segment([Pos2::new(rect.min.x + m, rect.max.y - m), Pos2::new(rect.min.x + m + arm, rect.max.y - m)], cs);
        painter.line_segment([Pos2::new(rect.min.x + m, rect.max.y - m), Pos2::new(rect.min.x + m, rect.max.y - m - arm)], cs);
        painter.line_segment([Pos2::new(rect.max.x - m, rect.max.y - m), Pos2::new(rect.max.x - m - arm, rect.max.y - m)], cs);
        painter.line_segment([Pos2::new(rect.max.x - m, rect.max.y - m), Pos2::new(rect.max.x - m, rect.max.y - m - arm)], cs);

        let inner = rect.shrink2(Vec2::new(22.0, 24.0));
        painter.rect_stroke(inner, Rounding::ZERO, Stroke::new(1.0_f32, p.rule_strong));

        let top_text = " [ TASKSCOPE ] ";
        let tc = Pos2::new(inner.center().x, inner.min.y);
        let tg = painter.layout_no_wrap(top_text.into(), FontId::monospace(9.5), p.ink);
        painter.rect_filled(Rect::from_center_size(tc, Vec2::new(tg.size().x + 6.0, 14.0)), Rounding::ZERO, p.well);
        painter.text(tc, Align2::CENTER_CENTER, top_text, FontId::monospace(9.5), p.ink);

        let bot_text = format!(" [ {} ] ", mode_tag);
        let bc = Pos2::new(inner.center().x, inner.max.y);
        let bg = painter.layout_no_wrap(bot_text.clone(), FontId::monospace(9.5), p.ink_mid);
        painter.rect_filled(Rect::from_center_size(bc, Vec2::new(bg.size().x + 6.0, 14.0)), Rounding::ZERO, p.well);
        painter.text(bc, Align2::CENTER_CENTER, bot_text, FontId::monospace(9.5), p.ink_mid);

        inner.shrink2(Vec2::new(14.0, 14.0))
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_mode_overview(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
    history: &VecDeque<SystemHistoryPoint>,
    pinned_seq: Option<u64>,
    ja: bool,
    hover_pos: Option<Pos2>,
    clicked_pos: Option<Pos2>,
    p: &Palette,
) -> PerfInteraction {
    let gap = 9.0_f32;
    let ch_h = ((area.height() - gap * 4.0) / 5.0).max(46.0);
    let n = history.len();

    let max_disk = history.iter().map(|h| h.disk_total_kbs()).fold(256.0_f64, f64::max);
    let max_net = history.iter().map(|h| h.net_total_kbs()).fold(128.0_f64, f64::max);

    let ram_pct = if snap.ram_total_gb > 0.0 {
        (snap.ram_used_gb / snap.ram_total_gb * 100.0) as f32
    } else {
        0.0
    };

    let gpu_header = if snap.gpu.live_telemetry {
        let mut s = format!("{:.1}%", snap.gpu.util_pct);
        if snap.gpu.vram_total_mb > 0.0 {
            s.push_str(&format!(
                "  ·  {:.1}/{:.1} GB",
                snap.gpu.vram_used_mb / 1024.0,
                snap.gpu.vram_total_mb / 1024.0
            ));
        }
        if let Some(t) = snap.gpu.temp_c {
            s.push_str(&format!("  ·  {:.0}°C", t));
        }
        s
    } else {
        format!("{:.1}%", snap.gpu.util_pct)
    };

    let channels: [(&str, String, String, Vec<f32>, f32); 5] = [
        (
            "CPU",
            format!(
                "{:.1}%  ·  {} MHz  ·  {:.0}°C",
                snap.cpu_total_pct, snap.cpu_freq_mhz, snap.thermal_power.cpu_temp_c
            ),
            "100%".into(),
            history.iter().map(|h| h.cpu_pct).collect(),
            100.0,
        ),
        (
            "GPU",
            gpu_header,
            "100%".into(),
            history.iter().map(|h| h.gpu_pct).collect(),
            100.0,
        ),
        (
            if ja { "メモリ" } else { "MEMORY" },
            format!("{:.1} / {:.1} GB  ({:.0}%)", snap.ram_used_gb, snap.ram_total_gb, ram_pct),
            "100%".into(),
            history.iter().map(|h| h.ram_pct).collect(),
            100.0,
        ),
        (
            if ja { "ディスク I/O" } else { "DISK IO" },
            format!("R {}  ·  W {}", format_rate_kbs(snap.disk_read_kbs), format_rate_kbs(snap.disk_write_kbs)),
            format_rate_kbs(max_disk),
            history.iter().map(|h| h.disk_total_kbs() as f32).collect(),
            max_disk as f32,
        ),
        (
            if ja { "ネットワーク" } else { "NETWORK" },
            format!("↓ {}  ·  ↑ {}", format_rate_kbs(snap.net_rx_kbs), format_rate_kbs(snap.net_tx_kbs)),
            format_rate_kbs(max_net),
            history.iter().map(|h| h.net_total_kbs() as f32).collect(),
            max_net as f32,
        ),
    ];

    let y_axis_w = 48.0_f32;
    let plot_l = area.min.x + y_axis_w;
    let plot_r = area.max.x - 2.0;
    let plot_w = (plot_r - plot_l).max(60.0);

    let mut hover_idx: Option<usize> = None;
    let mut hover_channel: Option<PerfTimelineChannel> = None;
    if let Some(hp) = hover_pos {
        if area.contains(hp) && hp.x >= plot_l && n >= 2 {
            let t = ((hp.x - plot_l) / plot_w).clamp(0.0, 1.0);
            hover_idx = Some((t * (n - 1) as f32).round() as usize);
            let ci = ((hp.y - area.min.y) / (ch_h + gap)).floor().max(0.0) as usize;
            hover_channel = Some(match ci {
                0 => PerfTimelineChannel::Cpu,
                1 => PerfTimelineChannel::Gpu,
                2 => PerfTimelineChannel::Memory,
                _ => PerfTimelineChannel::Disk,
            });
        }
    }
    let mut clicked_seq: Option<u64> = None;
    if let Some(cp) = clicked_pos {
        if area.contains(cp) && cp.x >= plot_l && n >= 2 {
            let t = ((cp.x - plot_l) / plot_w).clamp(0.0, 1.0);
            let idx = (t * (n - 1) as f32).round() as usize;
            clicked_seq = history.get(idx).map(|h| h.seq);
        }
    }
    let pinned_idx = pinned_seq.and_then(|seq| history.iter().position(|h| h.seq == seq));

    for (ci, (title, current_str, y_max_lbl, values, max_val)) in channels.iter().enumerate() {
        let top = area.min.y + ci as f32 * (ch_h + gap);
        let box_rect = Rect::from_min_size(Pos2::new(area.min.x, top), Vec2::new(area.width(), ch_h));

        painter.text(
            Pos2::new(box_rect.min.x + 2.0, box_rect.min.y + 8.0),
            Align2::LEFT_CENTER,
            *title,
            if p.is_fluent || ja { FontId::proportional(11.0) } else { FontId::monospace(10.0) },
            p.ink,
        );
        painter.text(
            Pos2::new(box_rect.max.x - 2.0, box_rect.min.y + 8.0),
            Align2::RIGHT_CENTER,
            current_str,
            FontId::monospace(10.0),
            p.ink_mid,
        );

        let graph = Rect::from_min_max(
            Pos2::new(plot_l, box_rect.min.y + 20.0),
            Pos2::new(plot_r, box_rect.max.y - 2.0),
        );

        painter.text(
            Pos2::new(plot_l - 6.0, graph.min.y + 5.0),
            Align2::RIGHT_CENTER,
            y_max_lbl,
            FontId::monospace(8.0),
            p.ink_dim,
        );
        painter.text(
            Pos2::new(plot_l - 6.0, graph.max.y - 4.0),
            Align2::RIGHT_CENTER,
            "0",
            FontId::monospace(8.0),
            p.ink_dim,
        );

        painter.rect(
            graph,
            Rounding::same(if p.is_fluent { 4.0 } else { 0.0 }),
            if p.is_fluent { p.well } else { Color32::TRANSPARENT },
            Stroke::new(1.0_f32, p.hairline),
        );

        let grid_s = Stroke::new(0.7_f32, with_alpha(p.hairline, 115));
        for frac in [0.25_f32, 0.5, 0.75] {
            let y = graph.min.y + graph.height() * frac;
            painter.line_segment([Pos2::new(graph.min.x + 1.0, y), Pos2::new(graph.max.x - 1.0, y)], grid_s);
            let x = graph.min.x + graph.width() * frac;
            painter.line_segment([Pos2::new(x, graph.min.y + 1.0), Pos2::new(x, graph.max.y - 1.0)], grid_s);
        }

        if values.len() >= 2 {
            let max_v = max_val.max(1.0);
            let mut pts = Vec::with_capacity(values.len());
            for (i, &v) in values.iter().enumerate() {
                let x = graph.min.x + (i as f32 / (values.len() - 1) as f32) * graph.width();
                let norm = (v / max_v).clamp(0.0, 1.0);
                let y = graph.max.y - 2.0 - norm * (graph.height() - 4.0);
                pts.push(Pos2::new(x, y));
            }

            let fill_col = if p.is_fluent {
                with_alpha(p.accent, 20)
            } else {
                with_alpha(p.ink, 18)
            };
            for i in 0..(pts.len() - 1) {
                let quad = vec![
                    pts[i],
                    pts[i + 1],
                    Pos2::new(pts[i + 1].x, graph.max.y - 1.0),
                    Pos2::new(pts[i].x, graph.max.y - 1.0),
                ];
                painter.add(Shape::convex_polygon(quad, fill_col, Stroke::NONE));
            }

            let line_col = if p.is_fluent { p.accent } else { p.ink };
            painter.add(Shape::line(pts.clone(), Stroke::new(1.5_f32, line_col)));

            if let Some(pi) = pinned_idx {
                if let Some(&pt) = pts.get(pi) {
                    painter.circle_filled(pt, 3.6, p.accent);
                }
            }
            if let Some(hi) = hover_idx {
                if let Some(&pt) = pts.get(hi) {
                    painter.circle_filled(pt, 3.0, line_col);
                }
            }
        }
    }

    if let Some(pi) = pinned_idx {
        let sx = plot_l + (pi as f32 / (n - 1).max(1) as f32) * plot_w;
        painter.line_segment(
            [Pos2::new(sx, area.min.y + 18.0), Pos2::new(sx, area.max.y)],
            Stroke::new(1.5_f32, p.accent),
        );
    }

    let mut hover_telemetry = None;
    let mut hovered_seq = None;
    if let Some(hi) = hover_idx {
        if let Some(h) = history.get(hi) {
            hovered_seq = Some(h.seq);
            let sx = plot_l + (hi as f32 / (n - 1).max(1) as f32) * plot_w;
            painter.line_segment(
                [Pos2::new(sx, area.min.y + 18.0), Pos2::new(sx, area.max.y)],
                Stroke::new(1.0_f32, with_alpha(p.rule_strong, 180)),
            );
            hover_telemetry = Some(format!(
                "T-{}  ·  CPU {:.1}%  ·  GPU {:.1}%  ·  RAM {:.1}%  ·  DISK {}  ·  NET {}",
                n.saturating_sub(1 + hi),
                h.cpu_pct,
                h.gpu_pct,
                h.ram_pct,
                format_rate_kbs(h.disk_total_kbs()),
                format_rate_kbs(h.net_total_kbs())
            ));
        }
    }

    PerfInteraction {
        hover_telemetry,
        clicked_pid: None,
        hovered_seq,
        clicked_seq,
        channel: hover_channel,
        hover_in_timeline: hover_idx.is_some(),
    }
}

fn draw_mode_cores(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
    core_history: &[VecDeque<f32>],
    ja: bool,
    hover_pos: Option<Pos2>,
    p: &Palette,
) -> PerfInteraction {
    let cores = &snap.cpu_per_core;
    if cores.is_empty() {
        return PerfInteraction::default();
    }

    painter.text(
        Pos2::new(area.min.x + 2.0, area.min.y + 8.0),
        Align2::LEFT_CENTER,
        format!("{}  ({}物理 / {}論理)", snap.cpu_brand, snap.physical_cores, snap.logical_cores),
        FontId::proportional(10.5),
        p.ink_mid,
    );
    painter.text(
        Pos2::new(area.max.x - 2.0, area.min.y + 8.0),
        Align2::RIGHT_CENTER,
        if ja {
            format!("合計 {:.1}%  ·  {} MHz", snap.cpu_total_pct, snap.cpu_freq_mhz)
        } else {
            format!("TOTAL {:.1}%  ·  {} MHz", snap.cpu_total_pct, snap.cpu_freq_mhz)
        },
        FontId::monospace(10.0),
        p.ink,
    );

    let grid_area = Rect::from_min_max(Pos2::new(area.min.x, area.min.y + 26.0), area.max);
    let count = cores.len();
    let cols = if count <= 4 {
        2
    } else if count <= 24 {
        4
    } else {
        6
    };
    let rows = (count + cols - 1) / cols;
    let gap = 7.0_f32;
    let cw = (grid_area.width() - gap * (cols - 1) as f32) / cols as f32;
    let ch = ((grid_area.height() - gap * (rows - 1) as f32) / rows as f32).clamp(44.0, 110.0);

    let mut hover_telemetry = None;

    for (idx, &pct) in cores.iter().enumerate() {
        let c = idx % cols;
        let r = idx / cols;
        let tl = Pos2::new(
            grid_area.min.x + c as f32 * (cw + gap),
            grid_area.min.y + r as f32 * (ch + gap),
        );
        let tile = Rect::from_min_size(tl, Vec2::new(cw, ch));
        let hovered = hover_pos.map(|hp| tile.contains(hp)).unwrap_or(false);

        let bg = if hovered {
            p.hover
        } else if p.is_fluent {
            p.well
        } else {
            p.surface
        };
        let border = if hovered { p.rule_strong } else { p.hairline };
        painter.rect(tile, Rounding::same(p.radius), bg, Stroke::new(1.0_f32, border));

        let spark_rect = Rect::from_min_max(
            Pos2::new(tile.min.x + 2.0, tile.min.y + 20.0),
            Pos2::new(tile.max.x - 2.0, tile.max.y - 2.0),
        );
        let mut peak = pct;
        if let Some(dq) = core_history.get(idx) {
            if dq.len() >= 2 {
                let mut pts = Vec::with_capacity(dq.len());
                for (si, &sv) in dq.iter().enumerate() {
                    if sv > peak {
                        peak = sv;
                    }
                    let x = spark_rect.min.x + (si as f32 / (dq.len() - 1) as f32) * spark_rect.width();
                    let y = spark_rect.max.y - (sv / 100.0).clamp(0.0, 1.0) * spark_rect.height();
                    pts.push(Pos2::new(x, y));
                }
                let fill = if p.is_fluent {
                    with_alpha(p.accent, 22)
                } else {
                    with_alpha(p.ink, 20)
                };
                for i in 0..(pts.len() - 1) {
                    let quad = vec![
                        pts[i],
                        pts[i + 1],
                        Pos2::new(pts[i + 1].x, spark_rect.max.y),
                        Pos2::new(pts[i].x, spark_rect.max.y),
                    ];
                    painter.add(Shape::convex_polygon(quad, fill, Stroke::NONE));
                }
                let line_col = if p.is_fluent {
                    if pct >= 85.0 { p.warn } else { p.accent }
                } else {
                    p.ink
                };
                painter.add(Shape::line(pts, Stroke::new(1.3_f32, line_col)));
            }
        }

        painter.text(
            Pos2::new(tile.min.x + 7.0, tile.min.y + 11.0),
            Align2::LEFT_CENTER,
            format!("C{:02}", idx),
            FontId::monospace(8.5),
            p.ink_dim,
        );
        painter.text(
            Pos2::new(tile.max.x - 7.0, tile.min.y + 11.0),
            Align2::RIGHT_CENTER,
            format!("{:.0}%", pct),
            FontId::monospace(10.0),
            if pct >= 70.0 { p.ink } else { p.ink_mid },
        );

        if hovered {
            hover_telemetry = Some(format!(
                "コア {:02}  ·  現在 {:.1}%  ·  最大 {:.1}%  ·  {} MHz",
                idx, pct, peak, snap.cpu_freq_mhz
            ));
        }
    }

    PerfInteraction {
        hover_telemetry,
        ..Default::default()
    }
}

fn draw_mode_memory(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
    ja: bool,
    hover_pos: Option<Pos2>,
    clicked_pos: Option<Pos2>,
    p: &Palette,
) -> PerfInteraction {
    let ram_ratio = if snap.ram_total_gb > 0.0 {
        (snap.ram_used_gb / snap.ram_total_gb) as f32
    } else {
        0.0
    };
    let swap_ratio = if snap.swap_total_gb > 0.0 {
        (snap.swap_used_gb / snap.swap_total_gb) as f32
    } else {
        0.0
    };

    painter.text(
        Pos2::new(area.min.x + 2.0, area.min.y + 8.0),
        Align2::LEFT_CENTER,
        if ja {
            format!("物理メモリ  ·  {:.2} / {:.2} GB  ({:.1}%)", snap.ram_used_gb, snap.ram_total_gb, ram_ratio * 100.0)
        } else {
            format!("PHYSICAL RAM  ·  {:.2} / {:.2} GB  ({:.1}%)", snap.ram_used_gb, snap.ram_total_gb, ram_ratio * 100.0)
        },
        FontId::proportional(11.0),
        p.ink,
    );
    painter.text(
        Pos2::new(area.max.x - 2.0, area.min.y + 8.0),
        Align2::RIGHT_CENTER,
        if ja {
            format!("空き {:.2} GB", (snap.ram_total_gb - snap.ram_used_gb).max(0.0))
        } else {
            format!("FREE {:.2} GB", (snap.ram_total_gb - snap.ram_used_gb).max(0.0))
        },
        FontId::monospace(9.5),
        p.ink_dim,
    );

    let bar_rect = Rect::from_min_size(Pos2::new(area.min.x, area.min.y + 22.0), Vec2::new(area.width(), 12.0));
    let bar_rad = Rounding::same(if p.is_fluent { 3.0 } else { 1.0 });
    painter.rect(bar_rect, bar_rad, p.well, Stroke::new(1.0_f32, p.hairline));
    let used_w = (bar_rect.width() - 2.0) * ram_ratio.clamp(0.0, 1.0);
    painter.rect_filled(
        Rect::from_min_size(Pos2::new(bar_rect.min.x + 1.0, bar_rect.min.y + 1.0), Vec2::new(used_w, bar_rect.height() - 2.0)),
        bar_rad,
        p.accent,
    );

    let swap_y = bar_rect.max.y + 11.0;
    painter.text(
        Pos2::new(area.min.x + 2.0, swap_y),
        Align2::LEFT_CENTER,
        if ja {
            format!("スワップ / コミット  ·  {:.2} / {:.2} GB", snap.swap_used_gb, snap.swap_total_gb)
        } else {
            format!("SWAP / COMMIT  ·  {:.2} / {:.2} GB", snap.swap_used_gb, snap.swap_total_gb)
        },
        FontId::proportional(10.0),
        p.ink_dim,
    );
    let sbar = Rect::from_min_size(Pos2::new(area.min.x, swap_y + 10.0), Vec2::new(area.width(), 5.0));
    let srad = Rounding::same(if p.is_fluent { 2.5 } else { 0.0 });
    painter.rect_filled(sbar, srad, p.hairline);
    painter.rect_filled(
        Rect::from_min_size(sbar.min, Vec2::new(sbar.width() * swap_ratio.clamp(0.0, 1.0), sbar.height())),
        srad,
        p.ink_mid,
    );

    let list_top = sbar.max.y + 18.0;
    painter.text(
        Pos2::new(area.min.x + 2.0, list_top),
        Align2::LEFT_CENTER,
        if ja { "メモリ使用量 上位プロセス（クリックで詳細へ）" } else { "TOP MEMORY CONSUMERS (CLICK TO INSPECT)" },
        FontId::proportional(10.5),
        p.ink_dim,
    );

    let mut by_mem: Vec<_> = snap.processes.iter().collect();
    by_mem.sort_by(|a, b| b.memory_mb.partial_cmp(&a.memory_mb).unwrap_or(std::cmp::Ordering::Equal));

    let rows_area = Rect::from_min_max(Pos2::new(area.min.x, list_top + 14.0), area.max);
    let row_h = 26.0_f32;
    let gap = 5.0_f32;
    let max_rows = ((rows_area.height() + gap) / (row_h + gap)).floor().max(1.0) as usize;
    let top_mem = by_mem.first().map(|pr| pr.memory_mb).unwrap_or(1.0).max(1.0);

    let mut hover_telemetry = None;
    let mut clicked_pid = None;

    for (idx, pr) in by_mem.iter().take(max_rows.min(12)).enumerate() {
        let y = rows_area.min.y + idx as f32 * (row_h + gap);
        let r = Rect::from_min_size(Pos2::new(rows_area.min.x, y), Vec2::new(rows_area.width(), row_h));
        let hovered = hover_pos.map(|hp| r.contains(hp)).unwrap_or(false);
        if clicked_pos.map(|cp| r.contains(cp)).unwrap_or(false) {
            clicked_pid = Some(pr.pid);
        }

        let norm = (pr.memory_mb / top_mem).clamp(0.02, 1.0) as f32;
        painter.rect(
            r,
            Rounding::same(p.radius),
            if hovered { p.hover } else { p.well },
            Stroke::new(1.0_f32, if hovered { p.rule_strong } else { p.hairline }),
        );
        // Subtle neutral / warm bar fill (never loud blue wash!)
        let bar_fill = if p.is_fluent {
            if hovered { p.heat_high } else { p.heat_low }
        } else {
            with_alpha(p.ink, if hovered { 38 } else { 20 })
        };
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(r.min.x + 1.0, r.min.y + 1.0), Vec2::new((r.width() - 2.0) * norm, r.height() - 2.0)),
            Rounding::same(p.radius),
            bar_fill,
        );

        let pct_total = if snap.ram_total_gb > 0.0 {
            (pr.memory_mb / (snap.ram_total_gb * 1024.0)) * 100.0
        } else {
            0.0
        };
        painter.text(
            Pos2::new(r.min.x + 10.0, r.center().y),
            Align2::LEFT_CENTER,
            format!("{:02}  {}", idx + 1, pr.name),
            FontId::proportional(11.5),
            p.ink,
        );
        painter.text(
            Pos2::new(r.max.x - 10.0, r.center().y),
            Align2::RIGHT_CENTER,
            format!("{:.1} MB ({:.1}%)  ·  PID {}", pr.memory_mb, pct_total, pr.pid),
            FontId::monospace(10.0),
            p.ink_mid,
        );

        if hovered {
            hover_telemetry = Some(format!(
                "{} [PID {}]  ·  {:.1} MB ({:.1}%)  ·  CPU {:.1}%",
                pr.name, pr.pid, pr.memory_mb, pct_total, pr.cpu_pct
            ));
        }
    }

    PerfInteraction {
        hover_telemetry,
        clicked_pid,
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_mode_gpu(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
    history: &VecDeque<SystemHistoryPoint>,
    pinned_seq: Option<u64>,
    ja: bool,
    hover_pos: Option<Pos2>,
    clicked_pos: Option<Pos2>,
    p: &Palette,
) -> PerfInteraction {
    let gpu = &snap.gpu;

    // 1. Header: Adapter name + driver + PCIe + live vitals
    let mut left_hdr = gpu.name.clone();
    if let Some(drv) = &gpu.driver_version {
        left_hdr.push_str(&format!("  ·  DRV {}", drv));
    }
    if let (Some(g), Some(w)) = (gpu.pcie_gen, gpu.pcie_width) {
        left_hdr.push_str(&format!("  ·  PCIe {}.0 x{}", g, w));
    }
    painter.text(
        Pos2::new(area.min.x + 2.0, area.min.y + 8.0),
        Align2::LEFT_CENTER,
        left_hdr,
        FontId::monospace(9.5),
        p.ink,
    );

    let mut right_hdr = format!("{:.1}%", gpu.util_pct);
    if let Some(t) = gpu.temp_c {
        right_hdr.push_str(&format!("  ·  {:.0}°C", t));
    }
    if let Some(w) = gpu.power_w {
        if let Some(lim) = gpu.power_limit_w {
            right_hdr.push_str(&format!("  ·  {:.0}/{:.0}W", w, lim));
        } else {
            right_hdr.push_str(&format!("  ·  {:.0}W", w));
        }
    }
    if let Some(f) = gpu.fan_pct {
        right_hdr.push_str(&format!("  ·  FAN {:.0}%", f));
    }
    painter.text(
        Pos2::new(area.max.x - 2.0, area.min.y + 8.0),
        Align2::RIGHT_CENTER,
        right_hdr,
        FontId::monospace(9.5),
        p.ink_mid,
    );

    // 2. Main GPU Utilization + VRAM % dual chart
    let chart_h = (area.height() * 0.28).clamp(76.0, 140.0);
    let chart_rect = Rect::from_min_size(
        Pos2::new(area.min.x, area.min.y + 22.0),
        Vec2::new(area.width(), chart_h),
    );
    let g_vals: Vec<f32> = history.iter().map(|h| h.gpu_pct).collect();
    let v_vals: Vec<f32> = history.iter().map(|h| h.gpu_vram_pct).collect();
    draw_dual_chart(painter, chart_rect, &g_vals, &v_vals, 100.0, p);

    let n = history.len();
    let mut hovered_seq = None;
    let mut clicked_seq = None;
    let mut chart_hover_telemetry = None;
    if n >= 2 {
        if let Some(pi) = pinned_seq.and_then(|s| history.iter().position(|h| h.seq == s)) {
            let sx = chart_rect.min.x + (pi as f32 / (n - 1) as f32) * chart_rect.width();
            painter.line_segment(
                [Pos2::new(sx, chart_rect.min.y + 1.0), Pos2::new(sx, chart_rect.max.y - 1.0)],
                Stroke::new(1.5_f32, p.accent),
            );
        }
        if let Some(hp) = hover_pos {
            if chart_rect.contains(hp) {
                let t = ((hp.x - chart_rect.min.x) / chart_rect.width().max(1.0)).clamp(0.0, 1.0);
                let hi = (t * (n - 1) as f32).round() as usize;
                if let Some(h) = history.get(hi) {
                    hovered_seq = Some(h.seq);
                    let sx = chart_rect.min.x + (hi as f32 / (n - 1) as f32) * chart_rect.width();
                    painter.line_segment(
                        [Pos2::new(sx, chart_rect.min.y + 1.0), Pos2::new(sx, chart_rect.max.y - 1.0)],
                        Stroke::new(1.0_f32, with_alpha(p.rule_strong, 185)),
                    );
                    chart_hover_telemetry = Some(format!(
                        "T-{}  ·  GPU {:.1}%  ·  VRAM {:.1}%",
                        n.saturating_sub(1 + hi),
                        h.gpu_pct,
                        h.gpu_vram_pct
                    ));
                }
            }
        }
        if let Some(cp) = clicked_pos {
            if chart_rect.contains(cp) {
                let t = ((cp.x - chart_rect.min.x) / chart_rect.width().max(1.0)).clamp(0.0, 1.0);
                let ci = (t * (n - 1) as f32).round() as usize;
                clicked_seq = history.get(ci).map(|h| h.seq);
            }
        }
    }
    painter.text(
        Pos2::new(chart_rect.min.x + 6.0, chart_rect.min.y + 9.0),
        Align2::LEFT_CENTER,
        if ja { "GPU 使用率 (実線) / VRAM % (細線)" } else { "GPU UTIL (SOLID) / VRAM % (THIN)" },
        FontId::monospace(8.5),
        p.ink_dim,
    );
    painter.text(
        Pos2::new(chart_rect.max.x - 6.0, chart_rect.min.y + 9.0),
        Align2::RIGHT_CENTER,
        "100%",
        FontId::monospace(8.0),
        p.ink_dim,
    );

    // 3. Dedicated VRAM bar + Clocks strip
    let vram_top = chart_rect.max.y + 11.0;
    let vram_ratio = if gpu.vram_total_mb > 0.0 {
        (gpu.vram_used_mb / gpu.vram_total_mb) as f32
    } else {
        0.0
    };
    let vram_left = if gpu.vram_total_mb > 0.0 {
        format!(
            "VRAM  {:.0} / {:.0} MB  ({:.1}%)",
            gpu.vram_used_mb,
            gpu.vram_total_mb,
            vram_ratio * 100.0
        )
    } else {
        "VRAM  —".into()
    };
    painter.text(
        Pos2::new(area.min.x + 2.0, vram_top),
        Align2::LEFT_CENTER,
        vram_left,
        FontId::monospace(9.5),
        p.ink,
    );

    let mut clk_parts = Vec::new();
    if let Some(cc) = gpu.clock_core_mhz {
        clk_parts.push(format!("CORE {} MHz", cc));
    }
    if let Some(mc) = gpu.clock_mem_mhz {
        clk_parts.push(format!("MEM {} MHz", mc));
    }
    if let Some(mctl) = gpu.mem_ctrl_pct {
        clk_parts.push(format!("BUS {:.0}%", mctl));
    }
    if !clk_parts.is_empty() {
        painter.text(
            Pos2::new(area.max.x - 2.0, vram_top),
            Align2::RIGHT_CENTER,
            clk_parts.join("  ·  "),
            FontId::monospace(9.0),
            p.ink_dim,
        );
    }

    let vbar = Rect::from_min_size(
        Pos2::new(area.min.x, vram_top + 10.0),
        Vec2::new(area.width(), 7.0),
    );
    let vrad = Rounding::same(if p.is_fluent { 3.0 } else { 0.0 });
    painter.rect_filled(vbar, vrad, p.hairline);
    painter.rect_filled(
        Rect::from_min_size(vbar.min, Vec2::new(vbar.width() * vram_ratio.clamp(0.0, 1.0), vbar.height())),
        vrad,
        if vram_ratio >= 0.88 { p.warn } else { p.accent },
    );

    // 4. Four GPU Engine Cards (3D / Copy / Video Decode / Video Encode)
    let eng_top = vbar.max.y + 12.0;
    let eng_h = 44.0_f32;
    let eng_gap = 8.0_f32;
    let eng_w = (area.width() - eng_gap * 3.0) / 4.0;
    let engines: [(&str, f32); 4] = [
        ("3D", gpu.engine_3d_pct),
        ("COPY", gpu.engine_copy_pct),
        (if ja { "動画デコード" } else { "VIDEO DEC" }, gpu.engine_decode_pct),
        (if ja { "動画エンコード" } else { "VIDEO ENC" }, gpu.engine_encode_pct),
    ];

    let mut hover_telemetry = None;
    for (idx, (lbl, pct)) in engines.iter().enumerate() {
        let er = Rect::from_min_size(
            Pos2::new(area.min.x + idx as f32 * (eng_w + eng_gap), eng_top),
            Vec2::new(eng_w, eng_h),
        );
        let hov = hover_pos.map(|hp| er.contains(hp)).unwrap_or(false);
        painter.rect(
            er,
            Rounding::same(p.radius),
            if hov { p.hover } else { p.well },
            Stroke::new(1.0_f32, if hov { p.rule_strong } else { p.hairline }),
        );
        painter.text(
            Pos2::new(er.min.x + 8.0, er.min.y + 13.0),
            Align2::LEFT_CENTER,
            *lbl,
            FontId::proportional(9.5),
            p.ink_dim,
        );
        painter.text(
            Pos2::new(er.max.x - 8.0, er.min.y + 13.0),
            Align2::RIGHT_CENTER,
            format!("{:.1}%", pct),
            FontId::monospace(10.0),
            if *pct >= 75.0 { p.warn } else { p.ink },
        );
        let bar = Rect::from_min_size(
            Pos2::new(er.min.x + 8.0, er.max.y - 12.0),
            Vec2::new((er.width() - 16.0).max(8.0), 5.0),
        );
        painter.rect_filled(bar, vrad, p.hairline);
        painter.rect_filled(
            Rect::from_min_size(bar.min, Vec2::new(bar.width() * (*pct / 100.0).clamp(0.0, 1.0), bar.height())),
            vrad,
            if *pct >= 80.0 { p.warn } else { p.accent },
        );
        if hov {
            hover_telemetry = Some(format!("GPU ENGINE {}  ·  {:.1}%", lbl, pct));
        }
    }

    // 5. Top GPU Processes (clickable)
    let list_top = eng_top + eng_h + 14.0;
    painter.text(
        Pos2::new(area.min.x + 2.0, list_top),
        Align2::LEFT_CENTER,
        if ja { "GPU 使用 上位プロセス（クリックで詳細へ）" } else { "TOP GPU PROCESSES (CLICK TO INSPECT)" },
        FontId::proportional(10.0),
        p.ink_dim,
    );

    let mut by_gpu: Vec<_> = snap
        .processes
        .iter()
        .filter(|pr| pr.gpu_pct > 0.05 || pr.gpu_mem_mb >= 1.0)
        .collect();
    by_gpu.sort_by(|a, b| {
        b.gpu_pct
            .partial_cmp(&a.gpu_pct)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                b.gpu_mem_mb
                    .partial_cmp(&a.gpu_mem_mb)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    let rows_area = Rect::from_min_max(Pos2::new(area.min.x, list_top + 13.0), area.max);
    let row_h = 24.0_f32;
    let rgap = 4.0_f32;
    let max_rows = ((rows_area.height() + rgap) / (row_h + rgap)).floor().max(1.0) as usize;
    let mut clicked_pid = None;

    if by_gpu.is_empty() {
        painter.text(
            rows_area.center(),
            Align2::CENTER_CENTER,
            if ja { "アクティブな GPU プロセスは検出されていません" } else { "No active GPU processes detected" },
            FontId::proportional(10.5),
            p.ink_dim,
        );
    } else {
        let top_v = by_gpu
            .first()
            .map(|pr| pr.gpu_pct.max(1.0))
            .unwrap_or(100.0);
        for (idx, pr) in by_gpu.iter().take(max_rows.min(8)).enumerate() {
            let y = rows_area.min.y + idx as f32 * (row_h + rgap);
            if y + row_h > rows_area.max.y + 1.0 {
                break;
            }
            let r = Rect::from_min_size(Pos2::new(rows_area.min.x, y), Vec2::new(rows_area.width(), row_h));
            let hov = hover_pos.map(|hp| r.contains(hp)).unwrap_or(false);
            if clicked_pos.map(|cp| r.contains(cp)).unwrap_or(false) {
                clicked_pid = Some(pr.pid);
            }
            let norm = if pr.gpu_pct > 0.05 {
                (pr.gpu_pct / top_v).clamp(0.04, 1.0)
            } else {
                0.04
            };
            painter.rect(
                r,
                Rounding::same(p.radius),
                if hov { p.hover } else { p.well },
                Stroke::new(1.0_f32, if hov { p.rule_strong } else { p.hairline }),
            );
            let bar_fill = if p.is_fluent {
                if hov { p.heat_high } else { p.heat_low }
            } else {
                with_alpha(p.ink, if hov { 36 } else { 18 })
            };
            painter.rect_filled(
                Rect::from_min_size(
                    Pos2::new(r.min.x + 1.0, r.min.y + 1.0),
                    Vec2::new((r.width() - 2.0) * norm, r.height() - 2.0),
                ),
                Rounding::same(p.radius),
                bar_fill,
            );
            painter.text(
                Pos2::new(r.min.x + 9.0, r.center().y),
                Align2::LEFT_CENTER,
                format!("{:02}  {}", idx + 1, pr.name),
                FontId::proportional(11.0),
                p.ink,
            );
            let stat = if pr.gpu_mem_mb >= 1.0 {
                format!("GPU {:.1}%  ·  VRAM {:.0} MB  ·  PID {}", pr.gpu_pct, pr.gpu_mem_mb, pr.pid)
            } else {
                format!("GPU {:.1}%  ·  PID {}", pr.gpu_pct, pr.pid)
            };
            painter.text(
                Pos2::new(r.max.x - 9.0, r.center().y),
                Align2::RIGHT_CENTER,
                stat,
                FontId::monospace(9.5),
                p.ink_mid,
            );
            if hov {
                hover_telemetry = Some(format!(
                    "{} [PID {}]  ·  GPU {:.1}%  ·  VRAM {:.0} MB  ·  CPU {:.1}%",
                    pr.name, pr.pid, pr.gpu_pct, pr.gpu_mem_mb, pr.cpu_pct
                ));
            }
        }
    }

    if chart_hover_telemetry.is_some() {
        hover_telemetry = chart_hover_telemetry;
    } else if hover_telemetry.is_none() && hover_pos.map(|hp| area.contains(hp)).unwrap_or(false) {
        hover_telemetry = Some(format!(
            "{}  ·  GPU {:.1}%  ·  3D {:.0}% / DEC {:.0}% / ENC {:.0}%",
            gpu.name, gpu.util_pct, gpu.engine_3d_pct, gpu.engine_decode_pct, gpu.engine_encode_pct
        ));
    }

    PerfInteraction {
        hover_telemetry,
        clicked_pid,
        hovered_seq,
        clicked_seq,
        channel: if hovered_seq.is_some() || clicked_seq.is_some() {
            Some(PerfTimelineChannel::Gpu)
        } else {
            None
        },
        hover_in_timeline: hovered_seq.is_some(),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_mode_io(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
    history: &VecDeque<SystemHistoryPoint>,
    pinned_seq: Option<u64>,
    ja: bool,
    hover_pos: Option<Pos2>,
    clicked_pos: Option<Pos2>,
    p: &Palette,
) -> PerfInteraction {
    let io_h = (area.height() * 0.34).clamp(90.0, 170.0);
    let col_gap = 12.0_f32;
    let half_w = (area.width() - col_gap) * 0.5;

    let disk_box = Rect::from_min_size(area.min, Vec2::new(half_w, io_h));
    let net_box = Rect::from_min_size(Pos2::new(area.min.x + half_w + col_gap, area.min.y), Vec2::new(half_w, io_h));

    // Disk R/W chart
    painter.text(
        Pos2::new(disk_box.min.x + 2.0, disk_box.min.y + 8.0),
        Align2::LEFT_CENTER,
        if ja { "ディスク 読/書" } else { "DISK READ / WRITE" },
        FontId::proportional(10.5),
        p.ink,
    );
    painter.text(
        Pos2::new(disk_box.max.x - 2.0, disk_box.min.y + 8.0),
        Align2::RIGHT_CENTER,
        format!("R {}  ·  W {}", format_rate_kbs(snap.disk_read_kbs), format_rate_kbs(snap.disk_write_kbs)),
        FontId::monospace(9.5),
        p.ink_mid,
    );
    let dr: Vec<f32> = history.iter().map(|h| h.disk_read_kbs as f32).collect();
    let dw: Vec<f32> = history.iter().map(|h| h.disk_write_kbs as f32).collect();
    let dmax = dr.iter().chain(dw.iter()).copied().fold(256.0_f32, f32::max);
    let dchart = Rect::from_min_max(Pos2::new(disk_box.min.x, disk_box.min.y + 20.0), disk_box.max);
    draw_dual_chart(painter, dchart, &dr, &dw, dmax, p);
    painter.text(
        Pos2::new(dchart.max.x - 5.0, dchart.min.y + 9.0),
        Align2::RIGHT_CENTER,
        format_rate_kbs(dmax as f64),
        FontId::monospace(8.0),
        p.ink_dim,
    );

    // Network RX/TX chart
    painter.text(
        Pos2::new(net_box.min.x + 2.0, net_box.min.y + 8.0),
        Align2::LEFT_CENTER,
        if ja { "ネットワーク 受信/送信" } else { "NETWORK RX / TX" },
        FontId::proportional(10.5),
        p.ink,
    );
    painter.text(
        Pos2::new(net_box.max.x - 2.0, net_box.min.y + 8.0),
        Align2::RIGHT_CENTER,
        format!("↓ {}  ·  ↑ {}", format_rate_kbs(snap.net_rx_kbs), format_rate_kbs(snap.net_tx_kbs)),
        FontId::monospace(9.5),
        p.ink_mid,
    );
    let nr: Vec<f32> = history.iter().map(|h| h.net_rx_kbs as f32).collect();
    let nt: Vec<f32> = history.iter().map(|h| h.net_tx_kbs as f32).collect();
    let nmax = nr.iter().chain(nt.iter()).copied().fold(128.0_f32, f32::max);
    let nchart = Rect::from_min_max(Pos2::new(net_box.min.x, net_box.min.y + 20.0), net_box.max);
    draw_dual_chart(painter, nchart, &nr, &nt, nmax, p);
    painter.text(
        Pos2::new(nchart.max.x - 5.0, nchart.min.y + 9.0),
        Align2::RIGHT_CENTER,
        format_rate_kbs(nmax as f64),
        FontId::monospace(8.0),
        p.ink_dim,
    );

    let n = history.len();
    let mut io_hovered_seq = None;
    let mut io_clicked_seq = None;
    let mut io_chart_hover_telem = None;
    if n >= 2 {
        if let Some(pi) = pinned_seq.and_then(|s| history.iter().position(|h| h.seq == s)) {
            let frac = pi as f32 / (n - 1) as f32;
            for cr in [dchart, nchart] {
                let sx = cr.min.x + frac * cr.width();
                painter.line_segment(
                    [Pos2::new(sx, cr.min.y + 1.0), Pos2::new(sx, cr.max.y - 1.0)],
                    Stroke::new(1.5_f32, p.accent),
                );
            }
        }
        for cr in [dchart, nchart] {
            if let Some(hp) = hover_pos {
                if cr.contains(hp) {
                    let t = ((hp.x - cr.min.x) / cr.width().max(1.0)).clamp(0.0, 1.0);
                    let hi = (t * (n - 1) as f32).round() as usize;
                    if let Some(h) = history.get(hi) {
                        io_hovered_seq = Some(h.seq);
                        let frac = hi as f32 / (n - 1) as f32;
                        for r2 in [dchart, nchart] {
                            let sx = r2.min.x + frac * r2.width();
                            painter.line_segment(
                                [Pos2::new(sx, r2.min.y + 1.0), Pos2::new(sx, r2.max.y - 1.0)],
                                Stroke::new(1.0_f32, with_alpha(p.rule_strong, 185)),
                            );
                        }
                        io_chart_hover_telem = Some(format!(
                            "T-{}  ·  DISK {}  ·  NET {}",
                            n.saturating_sub(1 + hi),
                            format_rate_kbs(h.disk_total_kbs()),
                            format_rate_kbs(h.net_total_kbs())
                        ));
                    }
                }
            }
            if let Some(cp) = clicked_pos {
                if cr.contains(cp) {
                    let t = ((cp.x - cr.min.x) / cr.width().max(1.0)).clamp(0.0, 1.0);
                    let ci = (t * (n - 1) as f32).round() as usize;
                    io_clicked_seq = history.get(ci).map(|h| h.seq);
                }
            }
        }
    }

    // Lower section: Left = Volumes, Right = Top Disk I/O processes
    let lower_top = area.min.y + io_h + 16.0;
    let vol_box = Rect::from_min_max(
        Pos2::new(area.min.x, lower_top),
        Pos2::new(area.min.x + half_w, area.max.y),
    );
    let proc_box = Rect::from_min_max(
        Pos2::new(area.min.x + half_w + col_gap, lower_top),
        area.max,
    );

    painter.text(
        Pos2::new(vol_box.min.x + 2.0, vol_box.min.y + 7.0),
        Align2::LEFT_CENTER,
        if ja { "ストレージ ボリューム" } else { "STORAGE VOLUMES" },
        FontId::proportional(10.0),
        p.ink_dim,
    );
    let vrad = Rounding::same(if p.is_fluent { 2.5 } else { 0.0 });
    let mut y = vol_box.min.y + 24.0;
    for d in snap.disks.iter().take(6) {
        if y + 26.0 > vol_box.max.y {
            break;
        }
        let ratio = if d.total_gb > 0.0 {
            (d.used_gb / d.total_gb) as f32
        } else {
            0.0
        };
        let free_gb = (d.total_gb - d.used_gb).max(0.0);
        painter.text(
            Pos2::new(vol_box.min.x + 2.0, y),
            Align2::LEFT_CENTER,
            format!("{}  {}", d.mount, d.fs),
            FontId::monospace(9.5),
            p.ink,
        );
        painter.text(
            Pos2::new(vol_box.max.x - 2.0, y),
            Align2::RIGHT_CENTER,
            format!("{:.0}/{:.0} GB  (空き {:.0} GB)", d.used_gb, d.total_gb, free_gb),
            FontId::monospace(8.5),
            p.ink_mid,
        );
        let r = Rect::from_min_size(Pos2::new(vol_box.min.x, y + 10.0), Vec2::new(vol_box.width(), 6.0));
        painter.rect_filled(r, vrad, p.hairline);
        painter.rect_filled(
            Rect::from_min_size(r.min, Vec2::new(r.width() * ratio.clamp(0.0, 1.0), r.height())),
            vrad,
            if ratio >= 0.90 { p.danger } else if ratio >= 0.80 { p.warn } else { p.accent },
        );
        y += 30.0;
    }

    painter.text(
        Pos2::new(proc_box.min.x + 2.0, proc_box.min.y + 7.0),
        Align2::LEFT_CENTER,
        if ja { "ディスク I/O 上位プロセス（クリックで詳細）" } else { "TOP DISK I/O PROCESSES" },
        FontId::proportional(10.0),
        p.ink_dim,
    );

    let mut by_io: Vec<_> = snap
        .processes
        .iter()
        .filter(|pr| (pr.disk_read_kbs + pr.disk_write_kbs) > 0.5)
        .collect();
    by_io.sort_by(|a, b| {
        (b.disk_read_kbs + b.disk_write_kbs)
            .partial_cmp(&(a.disk_read_kbs + a.disk_write_kbs))
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut hover_telemetry = None;
    let mut clicked_pid = None;
    let row_h = 24.0_f32;
    let rgap = 4.0_f32;
    let mut py = proc_box.min.y + 20.0;
    if by_io.is_empty() {
        painter.text(
            Pos2::new(proc_box.center().x, proc_box.min.y + 52.0),
            Align2::CENTER_CENTER,
            if ja { "現在アクティブなディスク I/O はありません" } else { "No active disk I/O right now" },
            FontId::proportional(10.0),
            p.ink_dim,
        );
    } else {
        let top_io = by_io
            .first()
            .map(|pr| (pr.disk_read_kbs + pr.disk_write_kbs).max(1.0))
            .unwrap_or(1.0);
        for (idx, pr) in by_io.iter().take(7).enumerate() {
            if py + row_h > proc_box.max.y {
                break;
            }
            let r = Rect::from_min_size(Pos2::new(proc_box.min.x, py), Vec2::new(proc_box.width(), row_h));
            let hov = hover_pos.map(|hp| r.contains(hp)).unwrap_or(false);
            if clicked_pos.map(|cp| r.contains(cp)).unwrap_or(false) {
                clicked_pid = Some(pr.pid);
            }
            let total_kbs = pr.disk_read_kbs + pr.disk_write_kbs;
            let norm = (total_kbs / top_io).clamp(0.05, 1.0) as f32;
            painter.rect(
                r,
                Rounding::same(p.radius),
                if hov { p.hover } else { p.well },
                Stroke::new(1.0_f32, if hov { p.rule_strong } else { p.hairline }),
            );
            painter.rect_filled(
                Rect::from_min_size(
                    Pos2::new(r.min.x + 1.0, r.min.y + 1.0),
                    Vec2::new((r.width() - 2.0) * norm, r.height() - 2.0),
                ),
                Rounding::same(p.radius),
                if p.is_fluent { p.heat_low } else { with_alpha(p.ink, 18) },
            );
            painter.text(
                Pos2::new(r.min.x + 8.0, r.center().y),
                Align2::LEFT_CENTER,
                format!("{:02} {}", idx + 1, pr.name),
                FontId::proportional(10.5),
                p.ink,
            );
            painter.text(
                Pos2::new(r.max.x - 8.0, r.center().y),
                Align2::RIGHT_CENTER,
                format_rate_kbs(total_kbs),
                FontId::monospace(9.5),
                p.ink_mid,
            );
            if hov {
                hover_telemetry = Some(format!(
                    "{} [PID {}]  ·  DISK R {} / W {}",
                    pr.name,
                    pr.pid,
                    format_rate_kbs(pr.disk_read_kbs),
                    format_rate_kbs(pr.disk_write_kbs)
                ));
            }
            py += row_h + rgap;
        }
    }

    if io_chart_hover_telem.is_some() {
        hover_telemetry = io_chart_hover_telem;
    } else if hover_telemetry.is_none() && hover_pos.map(|hp| area.contains(hp)).unwrap_or(false) {
        hover_telemetry = Some(format!(
            "DISK R:{} W:{}  ·  NET ↓{} ↑{}",
            format_rate_kbs(snap.disk_read_kbs),
            format_rate_kbs(snap.disk_write_kbs),
            format_rate_kbs(snap.net_rx_kbs),
            format_rate_kbs(snap.net_tx_kbs)
        ));
    }

    PerfInteraction {
        hover_telemetry,
        clicked_pid,
        hovered_seq: io_hovered_seq,
        clicked_seq: io_clicked_seq,
        channel: if io_hovered_seq.is_some() || io_clicked_seq.is_some() {
            Some(PerfTimelineChannel::Disk)
        } else {
            None
        },
        hover_in_timeline: io_hovered_seq.is_some(),
    }
}

fn draw_mode_thermals_power(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
    history: &VecDeque<SystemHistoryPoint>,
    yen_per_kwh: f32,
    ja: bool,
    hover_pos: Option<Pos2>,
    p: &Palette,
) -> PerfInteraction {
    let tp = &snap.thermal_power;
    let kw = tp.total_watts / 1000.0;
    let yen_per_h = kw * yen_per_kwh;
    let yen_per_day_8h = yen_per_h * 8.0;
    let yen_per_month_8h = yen_per_day_8h * 30.0;
    let max_temp = tp
        .temps
        .iter()
        .map(|t| t.temp_c)
        .fold(tp.cpu_temp_c, f32::max);

    // 1. Top 4 KPI Cards
    let kpi_h = 62.0_f32;
    let gap = 8.0_f32;
    let kpi_w = (area.width() - gap * 3.0) / 4.0;
    let kpis: [(&str, String, String, Color32); 4] = [
        (
            if ja { "総消費電力" } else { "TOTAL POWER" },
            format!("{:.0} W", tp.total_watts),
            format!("GPU {:.0}W · CPU {:.0}W · 他 {:.0}W", tp.gpu_watts, tp.cpu_watts, tp.system_misc_watts),
            if tp.total_watts >= 350.0 { p.warn } else { p.accent },
        ),
        (
            if ja { "電気代（目安）" } else { "ELECTRICITY COST" },
            format!("¥{:.2} / h", yen_per_h),
            format!("月 ¥{:.0} (8h/日 · {:.0}円/kWh)", yen_per_month_8h, yen_per_kwh),
            p.ink,
        ),
        (
            if ja { "最高温度" } else { "PEAK TEMP" },
            format!("{:.0} °C", max_temp),
            format!(
                "CPU {:.0}°C · GPU {}",
                tp.cpu_temp_c,
                tp.gpu_temp_c.map(|t| format!("{:.0}°C", t)).unwrap_or_else(|| "—".into())
            ),
            if max_temp >= 82.0 { p.danger } else if max_temp >= 68.0 { p.warn } else { p.accent },
        ),
        (
            if ja { "ファン / セッション電力" } else { "FANS / SESSION WH" },
            format!("{} RPM", tp.cpu_fan_rpm),
            format!(
                "累計 {:.2} Wh · {}",
                tp.session_wh,
                if tp.lhm_connected { "LHM実測" } else { "標準センサー" }
            ),
            p.ink,
        ),
    ];

    for (idx, (title, big, sub, accent)) in kpis.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(area.min.x + idx as f32 * (kpi_w + gap), area.min.y),
            Vec2::new(kpi_w, kpi_h),
        );
        painter.rect(r, Rounding::same(p.radius), p.well, Stroke::new(1.0_f32, p.hairline));
        painter.text(
            Pos2::new(r.min.x + 10.0, r.min.y + 13.0),
            Align2::LEFT_CENTER,
            *title,
            FontId::proportional(9.5),
            p.ink_dim,
        );
        painter.text(
            Pos2::new(r.min.x + 10.0, r.min.y + 34.0),
            Align2::LEFT_CENTER,
            big,
            FontId::monospace(15.0),
            *accent,
        );
        painter.text(
            Pos2::new(r.min.x + 10.0, r.max.y - 11.0),
            Align2::LEFT_CENTER,
            sub,
            FontId::monospace(8.5),
            p.ink_mid,
        );
    }

    // 2. Power & Thermal History Dual Chart
    let chart_top = area.min.y + kpi_h + 12.0;
    let chart_h = (area.height() * 0.24).clamp(64.0, 118.0);
    let col_gap = 12.0_f32;
    let half_w = (area.width() - col_gap) * 0.5;

    let pwr_box = Rect::from_min_size(Pos2::new(area.min.x, chart_top), Vec2::new(half_w, chart_h));
    let tmp_box = Rect::from_min_size(Pos2::new(area.min.x + half_w + col_gap, chart_top), Vec2::new(half_w, chart_h));

    painter.text(
        Pos2::new(pwr_box.min.x + 2.0, pwr_box.min.y + 7.0),
        Align2::LEFT_CENTER,
        if ja { "消費電力 推移 (W)" } else { "POWER TREND (W)" },
        FontId::proportional(10.0),
        p.ink,
    );
    painter.text(
        Pos2::new(pwr_box.max.x - 2.0, pwr_box.min.y + 7.0),
        Align2::RIGHT_CENTER,
        format!("{:.0} W  ·  ¥{:.1}/日(8h)", tp.total_watts, yen_per_day_8h),
        FontId::monospace(9.0),
        p.ink_mid,
    );
    let w_vals: Vec<f32> = history.iter().map(|h| h.total_watts).collect();
    let w_max = w_vals.iter().copied().fold(250.0_f32, f32::max);
    draw_dual_chart(
        painter,
        Rect::from_min_max(Pos2::new(pwr_box.min.x, pwr_box.min.y + 18.0), pwr_box.max),
        &w_vals,
        &[],
        w_max,
        p,
    );

    painter.text(
        Pos2::new(tmp_box.min.x + 2.0, tmp_box.min.y + 7.0),
        Align2::LEFT_CENTER,
        if ja { "温度 推移 (GPU 実線 / CPU 細線)" } else { "TEMP TREND (GPU / CPU)" },
        FontId::proportional(10.0),
        p.ink,
    );
    painter.text(
        Pos2::new(tmp_box.max.x - 2.0, tmp_box.min.y + 7.0),
        Align2::RIGHT_CENTER,
        "100°C",
        FontId::monospace(8.5),
        p.ink_dim,
    );
    let gt_vals: Vec<f32> = history.iter().map(|h| h.gpu_temp_c).collect();
    let ct_vals: Vec<f32> = history.iter().map(|h| h.cpu_temp_c).collect();
    draw_dual_chart(
        painter,
        Rect::from_min_max(Pos2::new(tmp_box.min.x, tmp_box.min.y + 18.0), tmp_box.max),
        &gt_vals,
        &ct_vals,
        100.0,
        p,
    );

    // 3. Bottom Two Columns: Component Temperatures + Cooling Fans
    let bot_top = chart_top + chart_h + 14.0;
    let temp_col = Rect::from_min_max(
        Pos2::new(area.min.x, bot_top),
        Pos2::new(area.min.x + half_w, area.max.y),
    );
    let fan_col = Rect::from_min_max(
        Pos2::new(area.min.x + half_w + col_gap, bot_top),
        area.max,
    );
    let vrad = Rounding::same(if p.is_fluent { 2.5 } else { 0.0 });
    let mut hover_telemetry = None;

    painter.text(
        Pos2::new(temp_col.min.x + 2.0, temp_col.min.y + 7.0),
        Align2::LEFT_CENTER,
        if ja { "各部温度センサー" } else { "COMPONENT TEMPERATURES" },
        FontId::proportional(10.0),
        p.ink_dim,
    );
    let mut ty = temp_col.min.y + 22.0;
    for tr in tp.temps.iter().take(7) {
        if ty + 24.0 > temp_col.max.y {
            break;
        }
        let r = Rect::from_min_size(Pos2::new(temp_col.min.x, ty), Vec2::new(temp_col.width(), 22.0));
        let hov = hover_pos.map(|hp| r.contains(hp)).unwrap_or(false);
        let badge = if tr.measured {
            if ja { "実測" } else { "REAL" }
        } else if ja {
            "推定"
        } else {
            "EST"
        };
        let col = if tr.temp_c >= 82.0 {
            p.danger
        } else if tr.temp_c >= 68.0 {
            p.warn
        } else {
            p.accent
        };
        painter.text(
            Pos2::new(r.min.x + 2.0, r.min.y + 7.0),
            Align2::LEFT_CENTER,
            format!("{}  [{}]", tr.label, badge),
            FontId::proportional(10.0),
            p.ink,
        );
        painter.text(
            Pos2::new(r.max.x - 2.0, r.min.y + 7.0),
            Align2::RIGHT_CENTER,
            format!("{:.0} °C", tr.temp_c),
            FontId::monospace(10.0),
            col,
        );
        let bar = Rect::from_min_size(Pos2::new(r.min.x, r.min.y + 16.0), Vec2::new(r.width(), 5.0));
        painter.rect_filled(bar, vrad, p.hairline);
        painter.rect_filled(
            Rect::from_min_size(bar.min, Vec2::new(bar.width() * (tr.temp_c / 100.0).clamp(0.0, 1.0), bar.height())),
            vrad,
            col,
        );
        if hov {
            hover_telemetry = Some(format!("{}  ·  {:.1}°C ({})", tr.label, tr.temp_c, badge));
        }
        ty += 27.0;
    }

    painter.text(
        Pos2::new(fan_col.min.x + 2.0, fan_col.min.y + 7.0),
        Align2::LEFT_CENTER,
        if ja { "冷却ファン回転数" } else { "COOLING FANS" },
        FontId::proportional(10.0),
        p.ink_dim,
    );
    let mut fy = fan_col.min.y + 22.0;
    for fr in tp.fans.iter().take(7) {
        if fy + 24.0 > fan_col.max.y {
            break;
        }
        let r = Rect::from_min_size(Pos2::new(fan_col.min.x, fy), Vec2::new(fan_col.width(), 22.0));
        let hov = hover_pos.map(|hp| r.contains(hp)).unwrap_or(false);
        let badge = if fr.measured {
            if ja { "実測" } else { "REAL" }
        } else if ja {
            "推定"
        } else {
            "EST"
        };
        let ratio = fr
            .pct
            .map(|x| x / 100.0)
            .or_else(|| fr.rpm.map(|rpm| rpm as f32 / 3000.0))
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        let val_str = match (fr.rpm, fr.pct) {
            (Some(rpm), Some(pct)) => format!("{} RPM ({:.0}%)", rpm, pct),
            (Some(rpm), None) => format!("{} RPM", rpm),
            (None, Some(pct)) => format!("{:.0}%", pct),
            (None, None) => "—".into(),
        };
        painter.text(
            Pos2::new(r.min.x + 2.0, r.min.y + 7.0),
            Align2::LEFT_CENTER,
            format!("{}  [{}]", fr.label, badge),
            FontId::proportional(10.0),
            p.ink,
        );
        painter.text(
            Pos2::new(r.max.x - 2.0, r.min.y + 7.0),
            Align2::RIGHT_CENTER,
            &val_str,
            FontId::monospace(9.5),
            p.ink_mid,
        );
        let bar = Rect::from_min_size(Pos2::new(r.min.x, r.min.y + 16.0), Vec2::new(r.width(), 5.0));
        painter.rect_filled(bar, vrad, p.hairline);
        painter.rect_filled(
            Rect::from_min_size(bar.min, Vec2::new(bar.width() * ratio, bar.height())),
            vrad,
            if ratio >= 0.85 { p.warn } else { p.accent },
        );
        if hov {
            hover_telemetry = Some(format!("{}  ·  {} ({})", fr.label, val_str, badge));
        }
        fy += 27.0;
    }

    if hover_telemetry.is_none() && hover_pos.map(|hp| area.contains(hp)).unwrap_or(false) {
        hover_telemetry = Some(format!(
            "電力 {:.0}W (¥{:.2}/h · 月 ¥{:.0})  ·  最高温度 {:.0}°C",
            tp.total_watts, yen_per_h, yen_per_month_8h, max_temp
        ));
    }

    PerfInteraction {
        hover_telemetry,
        ..Default::default()
    }
}

fn draw_dual_chart(
    painter: &egui::Painter,
    rect: Rect,
    primary: &[f32],
    secondary: &[f32],
    max_val: f32,
    p: &Palette,
) {
    painter.rect(rect, Rounding::same(p.radius), p.well, Stroke::new(1.0_f32, p.hairline));
    let mid_y = rect.center().y;
    painter.line_segment(
        [Pos2::new(rect.min.x + 1.0, mid_y), Pos2::new(rect.max.x - 1.0, mid_y)],
        Stroke::new(0.7_f32, with_alpha(p.hairline, 120)),
    );
    let max_v = max_val.max(1.0);

    if secondary.len() >= 2 {
        let pts: Vec<Pos2> = secondary
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let x = rect.min.x + 1.0 + (i as f32 / (secondary.len() - 1) as f32) * (rect.width() - 2.0);
                let y = rect.max.y - 2.0 - (v / max_v).clamp(0.0, 1.0) * (rect.height() - 4.0);
                Pos2::new(x, y)
            })
            .collect();
        painter.add(Shape::line(pts, Stroke::new(1.1_f32, p.ink_dim)));
    }

    if primary.len() >= 2 {
        let pts: Vec<Pos2> = primary
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let x = rect.min.x + 1.0 + (i as f32 / (primary.len() - 1) as f32) * (rect.width() - 2.0);
                let y = rect.max.y - 2.0 - (v / max_v).clamp(0.0, 1.0) * (rect.height() - 4.0);
                Pos2::new(x, y)
            })
            .collect();
        let fill = if p.is_fluent { with_alpha(p.accent, 20) } else { with_alpha(p.ink, 18) };
        for i in 0..(pts.len() - 1) {
            let quad = vec![
                pts[i],
                pts[i + 1],
                Pos2::new(pts[i + 1].x, rect.max.y - 1.0),
                Pos2::new(pts[i].x, rect.max.y - 1.0),
            ];
            painter.add(Shape::convex_polygon(quad, fill, Stroke::NONE));
        }
        painter.add(Shape::line(pts, Stroke::new(1.5_f32, p.accent)));
    }
}

pub fn draw_mini_sparkline(
    ui: &mut egui::Ui,
    label: &str,
    current_val: &str,
    values: &[f32],
    max_val: f32,
    p: &Palette,
) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).size(10.5).color(p.ink_dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new(current_val).monospace().size(10.5).color(p.ink));
        });
    });
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
    let painter = ui.painter();
    painter.rect(rect.shrink(0.5), Rounding::same(p.radius), p.well, Stroke::new(1.0_f32, p.hairline));

    if values.len() >= 2 {
        let max_v = max_val.max(1.0);
        let mut pts = Vec::with_capacity(values.len());
        for (i, &v) in values.iter().enumerate() {
            let x = rect.min.x + 2.0 + (i as f32 / (values.len() - 1) as f32) * (rect.width() - 4.0);
            let norm = (v / max_v).clamp(0.0, 1.0);
            let y = rect.max.y - 2.0 - norm * (rect.height() - 4.0);
            pts.push(Pos2::new(x, y));
        }
        let col = if p.is_fluent { p.accent } else { p.ink };
        let fill = if p.is_fluent { with_alpha(p.accent, 22) } else { with_alpha(p.ink, 22) };
        for i in 0..(pts.len() - 1) {
            let quad = vec![
                pts[i],
                pts[i + 1],
                Pos2::new(pts[i + 1].x, rect.max.y - 1.0),
                Pos2::new(pts[i].x, rect.max.y - 1.0),
            ];
            painter.add(Shape::convex_polygon(quad, fill, Stroke::NONE));
        }
        painter.add(Shape::line(pts, Stroke::new(1.4_f32, col)));
    }
}

pub fn generate_perf_svg(
    snap: &MonitorSnapshot,
    history: &VecDeque<SystemHistoryPoint>,
    p: &Palette,
    font_stack: &str,
) -> String {
    let hex_col = |c: Color32| format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b());
    let bg = hex_col(p.canvas);
    let well = hex_col(p.well);
    let ink = hex_col(p.ink);
    let mid = hex_col(p.ink_mid);
    let accent = hex_col(p.accent);
    let rule = hex_col(p.hairline);

    let mut cpu_pts = Vec::new();
    let mut ram_pts = Vec::new();
    let n = history.len().max(2);
    for (i, h) in history.iter().enumerate() {
        let x = 90.0 + (i as f64 / (n - 1) as f64) * 1020.0;
        let cy = 360.0 - (h.cpu_pct as f64 / 100.0) * 180.0;
        let ry = 600.0 - (h.ram_pct as f64 / 100.0) * 180.0;
        cpu_pts.push(format!("{:.1},{:.1}", x, cy));
        ram_pts.push(format!("{:.1},{:.1}", x, ry));
    }

    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="720" viewBox="0 0 1200 720">
  <rect width="1200" height="720" fill="{bg}"/>
  <rect x="44" y="44" width="1112" height="632" rx="{rad}" fill="{well}" stroke="{rule}" stroke-width="1.2"/>
  <text x="90" y="96" fill="{ink}" font-family="{ff}" font-size="16" font-weight="700">TASKSCOPE · {host}</text>
  <text x="1110" y="96" text-anchor="end" fill="{mid}" font-family="{ff}" font-size="13">{cpu_brand}</text>
  <text x="90" y="164" fill="{mid}" font-family="{ff}" font-size="12">CPU  {cpu:.1}%</text>
  <rect x="90" y="176" width="1020" height="190" fill="none" stroke="{rule}"/>
  <polyline points="{cpu_line}" fill="none" stroke="{accent}" stroke-width="2"/>
  <text x="90" y="404" fill="{mid}" font-family="{ff}" font-size="12">MEMORY  {ru:.1} / {rt:.1} GB</text>
  <rect x="90" y="416" width="1020" height="190" fill="none" stroke="{rule}"/>
  <polyline points="{ram_line}" fill="none" stroke="{ink}" stroke-width="2"/>
  <text x="90" y="646" fill="{mid}" font-family="{ff}" font-size="11">PROCESSES {procs}  ·  UPTIME {up}s</text>
</svg>"##,
        bg = bg,
        well = well,
        rule = rule,
        ink = ink,
        mid = mid,
        accent = accent,
        ff = font_stack,
        rad = if p.is_fluent { 8 } else { 2 },
        host = snap.host_name.replace('&', "&amp;"),
        cpu_brand = snap.cpu_brand.replace('&', "&amp;"),
        cpu = snap.cpu_total_pct,
        cpu_line = cpu_pts.join(" "),
        ru = snap.ram_used_gb,
        rt = snap.ram_total_gb,
        ram_line = ram_pts.join(" "),
        procs = snap.processes.len(),
        up = snap.uptime_secs,
    )
}
