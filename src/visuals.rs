use crate::monitor::{format_rate_kbs, MonitorSnapshot, SystemHistoryPoint};
use crate::store::PerfVizMode;
use crate::theme::{with_alpha, Palette};
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Sense, Shape, Stroke, Vec2};
use std::collections::VecDeque;

#[derive(Debug, Default)]
pub struct PerfInteraction {
    pub hover_telemetry: Option<String>,
    pub clicked_pid: Option<u32>,
}

#[allow(clippy::too_many_arguments)]
pub fn draw_perf_plate(
    ui: &mut egui::Ui,
    snap: &MonitorSnapshot,
    history: &VecDeque<SystemHistoryPoint>,
    core_history: &[VecDeque<f32>],
    mode: PerfVizMode,
    size: Vec2,
    p: &Palette,
) -> PerfInteraction {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let painter = ui.painter_at(rect);

    let content = draw_adaptive_plate_frame(&painter, rect, mode.cutout(), p);
    let hover_pos = resp.hover_pos();
    let clicked_pos = if resp.clicked() {
        resp.interact_pointer_pos().or(hover_pos)
    } else {
        None
    };

    let res = match mode {
        PerfVizMode::Overview => draw_mode_overview(&painter, content, snap, history, hover_pos, p),
        PerfVizMode::Cores => draw_mode_cores(&painter, content, snap, core_history, hover_pos, p),
        PerfVizMode::Memory => draw_mode_memory(&painter, content, snap, hover_pos, clicked_pos, p),
        PerfVizMode::GpuIo => draw_mode_gpu_io(&painter, content, snap, history, hover_pos, p),
    };

    if res.clicked_pid.is_some() || (mode == PerfVizMode::Memory && res.hover_telemetry.is_some()) {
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
            rect,
            Rounding::same(p.card_radius),
            p.card,
            Stroke::new(1.0_f32, p.hairline),
        );
        rect.shrink2(Vec2::new(20.0, 18.0))
    } else {
        painter.rect(
            rect,
            Rounding::same(3.0),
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

// ---------------------------------------------------------------------------
// 01 OVERVIEW — 4-Channel Synchronized Oscilloscope with Grid & Y-Axis Ticks
// ---------------------------------------------------------------------------
fn draw_mode_overview(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
    history: &VecDeque<SystemHistoryPoint>,
    hover_pos: Option<Pos2>,
    p: &Palette,
) -> PerfInteraction {
    let gap = 12.0_f32;
    let ch_h = ((area.height() - gap * 3.0) / 4.0).max(58.0);
    let n = history.len();

    let max_disk = history.iter().map(|h| h.disk_total_kbs()).fold(256.0_f64, f64::max);
    let max_net = history.iter().map(|h| h.net_total_kbs()).fold(128.0_f64, f64::max);

    let ram_pct = if snap.ram_total_gb > 0.0 {
        (snap.ram_used_gb / snap.ram_total_gb * 100.0) as f32
    } else {
        0.0
    };

    let channels: [(&str, String, String, Vec<f32>, f32); 4] = [
        (
            if p.is_fluent { "CPU" } else { "CPU" },
            format!("{:.1}%  ·  {} MHz", snap.cpu_total_pct, snap.cpu_freq_mhz),
            "100%".into(),
            history.iter().map(|h| h.cpu_pct).collect(),
            100.0,
        ),
        (
            if p.is_fluent { "Memory" } else { "MEMORY" },
            format!("{:.1} / {:.1} GB  ({:.0}%)", snap.ram_used_gb, snap.ram_total_gb, ram_pct),
            "100%".into(),
            history.iter().map(|h| h.ram_pct).collect(),
            100.0,
        ),
        (
            if p.is_fluent { "Disk I/O" } else { "DISK IO" },
            format!("R {}  ·  W {}", format_rate_kbs(snap.disk_read_kbs), format_rate_kbs(snap.disk_write_kbs)),
            format_rate_kbs(max_disk),
            history.iter().map(|h| h.disk_total_kbs() as f32).collect(),
            max_disk as f32,
        ),
        (
            if p.is_fluent { "Network" } else { "NETWORK" },
            format!("↓ {}  ·  ↑ {}", format_rate_kbs(snap.net_rx_kbs), format_rate_kbs(snap.net_tx_kbs)),
            format_rate_kbs(max_net),
            history.iter().map(|h| h.net_total_kbs() as f32).collect(),
            max_net as f32,
        ),
    ];

    let y_axis_w = 46.0_f32;
    let plot_l = area.min.x + y_axis_w;
    let plot_r = area.max.x - 2.0;
    let plot_w = (plot_r - plot_l).max(60.0);

    let mut hover_idx: Option<usize> = None;
    if let Some(hp) = hover_pos {
        if area.contains(hp) && hp.x >= plot_l && n >= 2 {
            let t = ((hp.x - plot_l) / plot_w).clamp(0.0, 1.0);
            hover_idx = Some((t * (n - 1) as f32).round() as usize);
        }
    }

    for (ci, (title, current_str, y_max_lbl, values, max_val)) in channels.iter().enumerate() {
        let top = area.min.y + ci as f32 * (ch_h + gap);
        let box_rect = Rect::from_min_size(Pos2::new(area.min.x, top), Vec2::new(area.width(), ch_h));

        painter.text(
            Pos2::new(box_rect.min.x + 2.0, box_rect.min.y + 8.0),
            Align2::LEFT_CENTER,
            *title,
            if p.is_fluent { FontId::proportional(11.0) } else { FontId::monospace(10.0) },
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

        // Y-axis top & bottom scale ticks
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

        // Subtle gridlines (25%, 50%, 75% horizontal + 4 vertical intervals)
        let grid_s = Stroke::new(0.7_f32, with_alpha(p.hairline, 115));
        for frac in [0.25_f32, 0.5, 0.75] {
            let y = graph.min.y + graph.height() * frac;
            painter.line_segment([Pos2::new(graph.min.x + 1.0, y), Pos2::new(graph.max.x - 1.0, y)], grid_s);
        }
        for frac in [0.25_f32, 0.5, 0.75] {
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
                p.accent_soft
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

            if let Some(hi) = hover_idx {
                if let Some(&pt) = pts.get(hi) {
                    painter.circle_filled(pt, 3.0, line_col);
                }
            }
        }
    }

    let mut hover_telemetry = None;
    if let Some(hi) = hover_idx {
        if let Some(h) = history.get(hi) {
            let sx = plot_l + (hi as f32 / (n - 1).max(1) as f32) * plot_w;
            painter.line_segment(
                [Pos2::new(sx, area.min.y + 18.0), Pos2::new(sx, area.max.y)],
                Stroke::new(1.0_f32, with_alpha(p.accent, 140)),
            );
            hover_telemetry = Some(format!(
                "T-{}  ·  CPU {:.1}%  ·  RAM {:.1}%  ·  DISK {}  ·  NET {}",
                n.saturating_sub(1 + hi),
                h.cpu_pct,
                h.ram_pct,
                format_rate_kbs(h.disk_total_kbs()),
                format_rate_kbs(h.net_total_kbs())
            ));
        }
    }

    PerfInteraction {
        hover_telemetry,
        clicked_pid: None,
    }
}

// ---------------------------------------------------------------------------
// 02 CORES — Per-Core Live Sparkline Matrix (Every Logical Core!)
// ---------------------------------------------------------------------------
fn draw_mode_cores(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
    core_history: &[VecDeque<f32>],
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
        format!("{}  ({}P / {}L)", snap.cpu_brand, snap.physical_cores, snap.logical_cores),
        FontId::monospace(10.0),
        p.ink_mid,
    );
    painter.text(
        Pos2::new(area.max.x - 2.0, area.min.y + 8.0),
        Align2::RIGHT_CENTER,
        format!("TOTAL {:.1}%  ·  {} MHz", snap.cpu_total_pct, snap.cpu_freq_mhz),
        FontId::monospace(10.0),
        p.ink,
    );

    let grid_area = Rect::from_min_max(Pos2::new(area.min.x, area.min.y + 26.0), area.max);
    let count = cores.len();
    let cols = if count <= 4 {
        2
    } else if count <= 12 {
        4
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
        let border = if hovered { p.accent } else { p.hairline };
        painter.rect(tile, Rounding::same(p.radius), bg, Stroke::new(1.0_f32, border));

        // Live sparkline inside each core tile!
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
                    p.accent_soft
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

        // Core label (top-left) & current % (top-right)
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
                "CORE {:02}  ·  NOW {:.1}%  ·  PEAK {:.1}%  ·  {} MHz",
                idx, pct, peak, snap.cpu_freq_mhz
            ));
        }
    }

    PerfInteraction {
        hover_telemetry,
        clicked_pid: None,
    }
}

// ---------------------------------------------------------------------------
// 03 MEMORY — Stacked RAM Bar + Interactive Top Memory Consumers
// ---------------------------------------------------------------------------
fn draw_mode_memory(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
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
        format!(
            "PHYSICAL RAM  ·  {:.2} / {:.2} GB  ({:.1}%)",
            snap.ram_used_gb,
            snap.ram_total_gb,
            ram_ratio * 100.0
        ),
        FontId::monospace(10.0),
        p.ink,
    );
    painter.text(
        Pos2::new(area.max.x - 2.0, area.min.y + 8.0),
        Align2::RIGHT_CENTER,
        format!("FREE {:.2} GB", (snap.ram_total_gb - snap.ram_used_gb).max(0.0)),
        FontId::monospace(9.5),
        p.ink_dim,
    );

    let bar_rect = Rect::from_min_size(Pos2::new(area.min.x, area.min.y + 22.0), Vec2::new(area.width(), 16.0));
    painter.rect(bar_rect, Rounding::same(p.radius), p.well, Stroke::new(1.0_f32, p.hairline));
    let used_w = (bar_rect.width() - 2.0) * ram_ratio.clamp(0.0, 1.0);
    painter.rect_filled(
        Rect::from_min_size(Pos2::new(bar_rect.min.x + 1.0, bar_rect.min.y + 1.0), Vec2::new(used_w, bar_rect.height() - 2.0)),
        Rounding::same(p.radius),
        p.accent,
    );

    // Secondary Swap bar
    let swap_y = bar_rect.max.y + 10.0;
    painter.text(
        Pos2::new(area.min.x + 2.0, swap_y),
        Align2::LEFT_CENTER,
        format!("SWAP / COMMIT  ·  {:.2} / {:.2} GB", snap.swap_used_gb, snap.swap_total_gb),
        FontId::monospace(9.0),
        p.ink_dim,
    );
    let sbar = Rect::from_min_size(Pos2::new(area.min.x, swap_y + 10.0), Vec2::new(area.width(), 6.0));
    painter.rect_filled(sbar, Rounding::same(p.radius), p.hairline);
    painter.rect_filled(
        Rect::from_min_size(sbar.min, Vec2::new(sbar.width() * swap_ratio.clamp(0.0, 1.0), sbar.height())),
        Rounding::same(p.radius),
        p.ink_mid,
    );

    // Top Memory Consumers (click to inspect in PROCESSES)
    let list_top = sbar.max.y + 18.0;
    painter.text(
        Pos2::new(area.min.x + 2.0, list_top),
        Align2::LEFT_CENTER,
        if p.is_fluent { "Top memory processes (click to inspect)" } else { "TOP MEMORY CONSUMERS" },
        if p.is_fluent { FontId::proportional(10.5) } else { FontId::monospace(9.5) },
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
            if hovered { p.hover } else { p.surface },
            Stroke::new(1.0_f32, if hovered { p.accent } else { p.hairline }),
        );
        let bar_fill = if p.is_fluent {
            with_alpha(p.accent, if hovered { 54 } else { 30 })
        } else {
            with_alpha(p.ink, if hovered { 40 } else { 20 })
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
    }
}

// ---------------------------------------------------------------------------
// 04 GPU / IO — GPU Telemetry + Dual-Line Disk R/W & Net Down/Up Waveforms
// ---------------------------------------------------------------------------
fn draw_mode_gpu_io(
    painter: &egui::Painter,
    area: Rect,
    snap: &MonitorSnapshot,
    history: &VecDeque<SystemHistoryPoint>,
    hover_pos: Option<Pos2>,
    p: &Palette,
) -> PerfInteraction {
    let gpu = &snap.gpu;

    // Top 42%: GPU Utilization + VRAM
    let gpu_h = area.height() * 0.40;
    let gpu_rect = Rect::from_min_size(area.min, Vec2::new(area.width(), gpu_h));

    painter.text(
        Pos2::new(gpu_rect.min.x + 2.0, gpu_rect.min.y + 8.0),
        Align2::LEFT_CENTER,
        &gpu.name,
        FontId::monospace(10.0),
        p.ink,
    );
    let gpu_right = if gpu.live_telemetry {
        let mut s = format!("{:.0}%", gpu.util_pct);
        if let Some(t) = gpu.temp_c {
            s.push_str(&format!("  ·  {:.0}°C", t));
        }
        if let Some(w) = gpu.power_w {
            s.push_str(&format!("  ·  {:.0}W", w));
        }
        s
    } else {
        "ADAPTER".into()
    };
    painter.text(
        Pos2::new(gpu_rect.max.x - 2.0, gpu_rect.min.y + 8.0),
        Align2::RIGHT_CENTER,
        gpu_right,
        FontId::monospace(10.0),
        p.ink_mid,
    );

    let gchart = Rect::from_min_max(
        Pos2::new(gpu_rect.min.x, gpu_rect.min.y + 22.0),
        Pos2::new(gpu_rect.max.x, gpu_rect.max.y - 28.0),
    );
    let g_vals: Vec<f32> = history.iter().map(|h| h.gpu_pct).collect();
    draw_dual_chart(painter, gchart, &g_vals, &[], 100.0, p);

    let vram_ratio = if gpu.vram_total_mb > 0.0 {
        (gpu.vram_used_mb / gpu.vram_total_mb) as f32
    } else {
        0.0
    };
    let vy = gchart.max.y + 8.0;
    painter.text(
        Pos2::new(gpu_rect.min.x + 2.0, vy),
        Align2::LEFT_CENTER,
        if gpu.vram_total_mb > 0.0 {
            format!("VRAM  {:.0} / {:.0} MB ({:.0}%)", gpu.vram_used_mb, gpu.vram_total_mb, vram_ratio * 100.0)
        } else {
            "VRAM  —".into()
        },
        FontId::monospace(9.0),
        p.ink_dim,
    );
    let vbar = Rect::from_min_size(Pos2::new(gpu_rect.min.x, vy + 10.0), Vec2::new(gpu_rect.width(), 6.0));
    painter.rect_filled(vbar, Rounding::same(p.radius), p.hairline);
    painter.rect_filled(
        Rect::from_min_size(vbar.min, Vec2::new(vbar.width() * vram_ratio.clamp(0.0, 1.0), vbar.height())),
        Rounding::same(p.radius),
        p.accent,
    );

    // Middle 34%: Side-by-side Dual-Line DISK (Read/Write) & NETWORK (Down/Up) Oscilloscopes
    let io_top = gpu_rect.max.y + 14.0;
    let io_h = area.height() * 0.31;
    let col_gap = 12.0_f32;
    let half_w = (area.width() - col_gap) * 0.5;

    let disk_box = Rect::from_min_size(Pos2::new(area.min.x, io_top), Vec2::new(half_w, io_h));
    let net_box = Rect::from_min_size(Pos2::new(area.min.x + half_w + col_gap, io_top), Vec2::new(half_w, io_h));

    // Disk Read vs Write
    painter.text(Pos2::new(disk_box.min.x + 2.0, disk_box.min.y + 7.0), Align2::LEFT_CENTER, "DISK R / W", FontId::monospace(9.5), p.ink);
    painter.text(
        Pos2::new(disk_box.max.x - 2.0, disk_box.min.y + 7.0),
        Align2::RIGHT_CENTER,
        format!("{} / {}", format_rate_kbs(snap.disk_read_kbs), format_rate_kbs(snap.disk_write_kbs)),
        FontId::monospace(9.0),
        p.ink_mid,
    );
    let dr: Vec<f32> = history.iter().map(|h| h.disk_read_kbs as f32).collect();
    let dw: Vec<f32> = history.iter().map(|h| h.disk_write_kbs as f32).collect();
    let dmax = dr.iter().chain(dw.iter()).copied().fold(256.0_f32, f32::max);
    draw_dual_chart(
        painter,
        Rect::from_min_max(Pos2::new(disk_box.min.x, disk_box.min.y + 19.0), disk_box.max),
        &dr,
        &dw,
        dmax,
        p,
    );

    // Network RX vs TX
    painter.text(Pos2::new(net_box.min.x + 2.0, net_box.min.y + 7.0), Align2::LEFT_CENTER, "NET ↓ / ↑", FontId::monospace(9.5), p.ink);
    painter.text(
        Pos2::new(net_box.max.x - 2.0, net_box.min.y + 7.0),
        Align2::RIGHT_CENTER,
        format!("{} / {}", format_rate_kbs(snap.net_rx_kbs), format_rate_kbs(snap.net_tx_kbs)),
        FontId::monospace(9.0),
        p.ink_mid,
    );
    let nr: Vec<f32> = history.iter().map(|h| h.net_rx_kbs as f32).collect();
    let nt: Vec<f32> = history.iter().map(|h| h.net_tx_kbs as f32).collect();
    let nmax = nr.iter().chain(nt.iter()).copied().fold(128.0_f32, f32::max);
    draw_dual_chart(
        painter,
        Rect::from_min_max(Pos2::new(net_box.min.x, net_box.min.y + 19.0), net_box.max),
        &nr,
        &nt,
        nmax,
        p,
    );

    // Bottom: Storage Volume Bars
    let vol_top = io_top + io_h + 14.0;
    let mut y = vol_top;
    for d in snap.disks.iter().take(3) {
        if y + 22.0 > area.max.y {
            break;
        }
        let ratio = if d.total_gb > 0.0 {
            (d.used_gb / d.total_gb) as f32
        } else {
            0.0
        };
        painter.text(
            Pos2::new(area.min.x + 2.0, y),
            Align2::LEFT_CENTER,
            format!("{}  {}", d.mount, d.fs),
            FontId::monospace(9.5),
            p.ink,
        );
        painter.text(
            Pos2::new(area.max.x - 2.0, y),
            Align2::RIGHT_CENTER,
            format!("{:.0} / {:.0} GB ({:.0}%)", d.used_gb, d.total_gb, ratio * 100.0),
            FontId::monospace(9.0),
            p.ink_mid,
        );
        let r = Rect::from_min_size(Pos2::new(area.min.x, y + 9.0), Vec2::new(area.width(), 5.0));
        painter.rect_filled(r, Rounding::same(p.radius), p.hairline);
        painter.rect_filled(
            Rect::from_min_size(r.min, Vec2::new(r.width() * ratio.clamp(0.0, 1.0), r.height())),
            Rounding::same(p.radius),
            p.accent,
        );
        y += 24.0;
    }

    let hover_telemetry = hover_pos.filter(|hp| area.contains(*hp)).map(|_| {
        format!(
            "DISK R:{} W:{}  ·  NET ↓{} ↑{}",
            format_rate_kbs(snap.disk_read_kbs),
            format_rate_kbs(snap.disk_write_kbs),
            format_rate_kbs(snap.net_rx_kbs),
            format_rate_kbs(snap.net_tx_kbs)
        )
    });

    PerfInteraction {
        hover_telemetry,
        clicked_pid: None,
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
        let fill = if p.is_fluent { p.accent_soft } else { with_alpha(p.ink, 18) };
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
        ui.label(egui::RichText::new(label).monospace().size(9.5).color(p.ink_dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new(current_val).monospace().size(10.0).color(p.ink));
        });
    });
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect(rect, Rounding::same(p.radius), p.well, Stroke::new(1.0_f32, p.hairline));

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
        let fill = if p.is_fluent { p.accent_soft } else { with_alpha(p.ink, 22) };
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
