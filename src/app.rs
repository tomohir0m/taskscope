use crate::monitor::{
    format_duration, format_rate_kbs, get_process_priority, kill_process_tree, kill_single_process,
    mask_path, open_file_location, resume_process, set_process_priority, spawn_monitor_worker,
    suspend_process, MonitorShared, MonitorSnapshot, ProcessEntry, ProcessPriority,
};
use crate::store::{PerfVizMode, PersistedStore, RefreshRate};
use crate::theme::{
    action_btn, adaptive_section_frame, apply_fonts, apply_theme, catalog_row, danger_btn,
    paint_stage_backdrop, rule, typo_switch, with_alpha, FontPreset, Palette, ThemeKind,
};
use crate::visuals::{draw_mini_sparkline, draw_perf_plate, generate_perf_svg};
use egui::{
    Align, Align2, Color32, FontId, Key, Layout, Pos2, Rect, RichText, Rounding, ScrollArea, Sense,
    Stroke, TextEdit, Vec2, ViewportCommand, WindowLevel,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Processes,
    Performance,
    Network,
    Startup,
    Alerts,
}

impl ActiveTab {
    fn label(&self) -> &'static str {
        match self {
            Self::Processes => "PROCESSES",
            Self::Performance => "PERFORMANCE",
            Self::Network => "NETWORK",
            Self::Startup => "STARTUP",
            Self::Alerts => "ALERTS",
        }
    }

    fn all() -> &'static [ActiveTab] {
        &[
            Self::Processes,
            Self::Performance,
            Self::Network,
            Self::Startup,
            Self::Alerts,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcViewMode {
    Flat,
    Tree,
    Grouped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcFilter {
    All,
    ActiveCpu,
    HighMem,
    Pinned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortCol {
    Name,
    Pid,
    Cpu,
    Memory,
    Disk,
}

struct DisplayRow {
    pid: u32,
    name: String,
    prefix: String,
    group_count: usize,
    cpu_pct: f32,
    memory_mb: f64,
    disk_kbs: f64,
    is_pinned: bool,
    is_suspended: bool,
    is_group_header: bool,
}

pub struct TaskscopeApp {
    store: PersistedStore,
    shared: Arc<Mutex<MonitorShared>>,
    tab: ActiveTab,
    settings_open: bool,

    // Process View State
    proc_view: ProcViewMode,
    proc_filter: ProcFilter,
    sort_col: SortCol,
    sort_desc: bool,
    search_query: String,
    selected_pid: Option<u32>,
    expanded_groups: HashSet<String>,
    armed_kill_pid: Option<(u32, bool, Instant)>, // (pid, is_tree, armed_at)

    // Startup & Network filters
    startup_query: String,
    net_query: String,

    // Telemetry & feedback
    hover_telemetry: Option<String>,
    toast: Option<(String, Instant)>,
}

impl TaskscopeApp {
    pub fn new(cc: &eframe::CreationContext<'_>, gl_renderer: Option<String>) -> Self {
        let store = PersistedStore::load();
        apply_fonts(&cc.egui_ctx, store.settings.font_preset);
        apply_theme(&cc.egui_ctx, store.settings.theme);
        if store.settings.always_on_top {
            cc.egui_ctx
                .send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
        }

        let shared = spawn_monitor_worker(
            cc.egui_ctx.clone(),
            gl_renderer,
            store.settings.refresh_rate.duration(),
            store.settings.cpu_alert_pct,
            store.settings.ram_alert_pct,
        );

        Self {
            store,
            shared,
            tab: ActiveTab::Processes,
            settings_open: false,
            proc_view: ProcViewMode::Flat,
            proc_filter: ProcFilter::All,
            sort_col: SortCol::Cpu,
            sort_desc: true,
            search_query: String::new(),
            selected_pid: None,
            expanded_groups: HashSet::new(),
            armed_kill_pid: None,
            startup_query: String::new(),
            net_query: String::new(),
            hover_telemetry: None,
            toast: None,
        }
    }

    fn notify(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn apply_theme_and_save(&mut self, ctx: &egui::Context, new_theme: ThemeKind) {
        self.store.settings.theme = new_theme;
        // Automatically pair Fluent font when switching into Win11, and IBM Plex when switching back to Mono
        if new_theme.is_win11() && self.store.settings.font_preset == FontPreset::IbmPlex {
            self.store.settings.font_preset = FontPreset::Fluent;
            apply_fonts(ctx, self.store.settings.font_preset);
        } else if !new_theme.is_win11() && self.store.settings.font_preset == FontPreset::Fluent {
            self.store.settings.font_preset = FontPreset::IbmPlex;
            apply_fonts(ctx, self.store.settings.font_preset);
        }
        apply_theme(ctx, new_theme);
        self.store.save();
    }

    fn sync_worker_settings(&self) {
        if let Ok(mut st) = self.shared.lock() {
            st.refresh_interval = self.store.settings.refresh_rate.duration();
            st.cpu_alert_pct = self.store.settings.cpu_alert_pct;
            st.ram_alert_pct = self.store.settings.ram_alert_pct;
        }
    }

    fn trigger_manual_refresh(&self) {
        if let Ok(mut st) = self.shared.lock() {
            st.force_refresh = true;
        }
    }

    fn export_json_snapshot(&mut self) {
        let snap = self.shared.lock().ok().and_then(|s| s.snapshot.clone());
        let Some(snap) = snap else {
            self.notify("NO SNAPSHOT READY");
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .set_file_name("taskscope-snapshot.json")
            .add_filter("JSON", &["json"])
            .save_file()
        else {
            return;
        };
        match serde_json::to_string_pretty(&snap)
            .map_err(|e| e.to_string())
            .and_then(|s| std::fs::write(&path, s).map_err(|e| e.to_string()))
        {
            Ok(_) => self.notify(format!("EXPORTED  ·  {}", path.display())),
            Err(e) => self.notify(format!("ERROR  ·  {}", e)),
        }
    }

    fn save_svg_chart(&mut self, p: &Palette) {
        let (snap_opt, hist) = {
            let st = self.shared.lock().unwrap();
            (st.snapshot.clone(), st.history.clone())
        };
        let Some(snap) = snap_opt else {
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .set_file_name("taskscope-perf.svg")
            .add_filter("SVG", &["svg"])
            .save_file()
        else {
            return;
        };
        let svg = generate_perf_svg(&snap, &hist, p, self.store.settings.font_preset.svg_stack());
        match std::fs::write(&path, svg) {
            Ok(_) => self.notify(format!("SAVED SVG  ·  {}", path.display())),
            Err(e) => self.notify(format!("ERROR  ·  {}", e)),
        }
    }

    fn handle_borderless_resize(ctx: &egui::Context) {
        let screen = ctx.screen_rect();
        let edge = 6.0_f32;
        if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
            let left = pos.x <= screen.min.x + edge;
            let right = pos.x >= screen.max.x - edge;
            let top = pos.y <= screen.min.y + edge;
            let bottom = pos.y >= screen.max.y - edge;

            let dir = match (left, right, top, bottom) {
                (true, _, true, _) => Some(egui::ResizeDirection::NorthWest),
                (_, true, true, _) => Some(egui::ResizeDirection::NorthEast),
                (true, _, _, true) => Some(egui::ResizeDirection::SouthWest),
                (_, true, _, true) => Some(egui::ResizeDirection::SouthEast),
                (true, _, _, _) => Some(egui::ResizeDirection::West),
                (_, true, _, _) => Some(egui::ResizeDirection::East),
                (_, _, true, _) => Some(egui::ResizeDirection::North),
                (_, _, _, true) => Some(egui::ResizeDirection::South),
                _ => None,
            };

            if let Some(d) = dir {
                let cursor = match d {
                    egui::ResizeDirection::North | egui::ResizeDirection::South => {
                        egui::CursorIcon::ResizeVertical
                    }
                    egui::ResizeDirection::East | egui::ResizeDirection::West => {
                        egui::CursorIcon::ResizeHorizontal
                    }
                    egui::ResizeDirection::NorthWest | egui::ResizeDirection::SouthEast => {
                        egui::CursorIcon::ResizeNwSe
                    }
                    egui::ResizeDirection::NorthEast | egui::ResizeDirection::SouthWest => {
                        egui::CursorIcon::ResizeNeSw
                    }
                };
                ctx.set_cursor_icon(cursor);
                if ctx.input(|i| i.pointer.primary_pressed()) {
                    ctx.send_viewport_cmd(ViewportCommand::BeginResize(d));
                }
            }
        }
    }

    fn build_display_rows(
        &self,
        procs: &[ProcessEntry],
        suspended: &HashMap<u32, bool>,
    ) -> Vec<DisplayRow> {
        let q = self.search_query.trim().to_lowercase();
        let filtered: Vec<&ProcessEntry> = procs
            .iter()
            .filter(|pr| {
                let pass_q = q.is_empty()
                    || pr.name.to_lowercase().contains(&q)
                    || pr.pid.to_string().contains(&q)
                    || pr.cmdline.to_lowercase().contains(&q);
                if !pass_q {
                    return false;
                }
                match self.proc_filter {
                    ProcFilter::All => true,
                    ProcFilter::ActiveCpu => pr.cpu_pct >= 0.3,
                    ProcFilter::HighMem => pr.memory_mb >= 100.0,
                    ProcFilter::Pinned => self.store.pinned_names.contains(&pr.name.to_lowercase()),
                }
            })
            .collect();

        match self.proc_view {
            ProcViewMode::Flat => {
                let mut list = filtered;
                self.sort_proc_refs(&mut list);
                list.into_iter()
                    .map(|pr| DisplayRow {
                        pid: pr.pid,
                        name: pr.name.clone(),
                        prefix: String::new(),
                        group_count: 1,
                        cpu_pct: pr.cpu_pct,
                        memory_mb: pr.memory_mb,
                        disk_kbs: pr.disk_read_kbs + pr.disk_write_kbs,
                        is_pinned: self.store.pinned_names.contains(&pr.name.to_lowercase()),
                        is_suspended: *suspended.get(&pr.pid).unwrap_or(&false),
                        is_group_header: false,
                    })
                    .collect()
            }
            ProcViewMode::Grouped => {
                let mut groups: HashMap<String, Vec<&ProcessEntry>> = HashMap::new();
                for pr in filtered {
                    groups.entry(pr.name.clone()).or_default().push(pr);
                }
                let mut gvec: Vec<(String, Vec<&ProcessEntry>, f32, f64, f64)> = groups
                    .into_iter()
                    .map(|(name, mut items)| {
                        self.sort_proc_refs(&mut items);
                        let cpu: f32 = items.iter().map(|i| i.cpu_pct).sum();
                        let mem: f64 = items.iter().map(|i| i.memory_mb).sum();
                        let disk: f64 = items.iter().map(|i| i.disk_read_kbs + i.disk_write_kbs).sum();
                        (name, items, cpu, mem, disk)
                    })
                    .collect();

                gvec.sort_by(|a, b| {
                    let pin_a = self.store.pinned_names.contains(&a.0.to_lowercase());
                    let pin_b = self.store.pinned_names.contains(&b.0.to_lowercase());
                    let ord = match self.sort_col {
                        SortCol::Name => a.0.to_lowercase().cmp(&b.0.to_lowercase()),
                        SortCol::Pid => a.1[0].pid.cmp(&b.1[0].pid),
                        SortCol::Cpu => a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal),
                        SortCol::Memory => a.3.partial_cmp(&b.3).unwrap_or(std::cmp::Ordering::Equal),
                        SortCol::Disk => a.4.partial_cmp(&b.4).unwrap_or(std::cmp::Ordering::Equal),
                    };
                    pin_b.cmp(&pin_a).then_with(|| if self.sort_desc { ord.reverse() } else { ord })
                });

                let mut rows = Vec::new();
                for (name, items, cpu, mem, disk) in gvec {
                    let count = items.len();
                    let rep_pid = items[0].pid;
                    let is_pinned = self.store.pinned_names.contains(&name.to_lowercase());
                    let expanded = self.expanded_groups.contains(&name);
                    rows.push(DisplayRow {
                        pid: rep_pid,
                        name: name.clone(),
                        prefix: if count > 1 {
                            if expanded { "▾ ".into() } else { "▸ ".into() }
                        } else {
                            "  ".into()
                        },
                        group_count: count,
                        cpu_pct: cpu,
                        memory_mb: mem,
                        disk_kbs: disk,
                        is_pinned,
                        is_suspended: count == 1 && *suspended.get(&rep_pid).unwrap_or(&false),
                        is_group_header: count > 1,
                    });
                    if count > 1 && expanded {
                        for child in items {
                            rows.push(DisplayRow {
                                pid: child.pid,
                                name: child.name.clone(),
                                prefix: "   └ ".into(),
                                group_count: 1,
                                cpu_pct: child.cpu_pct,
                                memory_mb: child.memory_mb,
                                disk_kbs: child.disk_read_kbs + child.disk_write_kbs,
                                is_pinned,
                                is_suspended: *suspended.get(&child.pid).unwrap_or(&false),
                                is_group_header: false,
                            });
                        }
                    }
                }
                rows
            }
            ProcViewMode::Tree => {
                let by_pid: HashMap<u32, &ProcessEntry> = filtered.iter().map(|p| (p.pid, *p)).collect();
                let mut children: HashMap<u32, Vec<&ProcessEntry>> = HashMap::new();
                let mut roots: Vec<&ProcessEntry> = Vec::new();
                for &pr in &filtered {
                    if let Some(pp) = pr.ppid {
                        if pp != pr.pid && by_pid.contains_key(&pp) {
                            children.entry(pp).or_default().push(pr);
                            continue;
                        }
                    }
                    roots.push(pr);
                }
                self.sort_proc_refs(&mut roots);
                let mut rows = Vec::with_capacity(filtered.len());
                let mut visited = HashSet::new();
                for root in roots {
                    self.push_tree_rows(root, 0, &children, suspended, &mut visited, &mut rows);
                }
                rows
            }
        }
    }

    fn push_tree_rows(
        &self,
        proc_: &ProcessEntry,
        depth: usize,
        children: &HashMap<u32, Vec<&ProcessEntry>>,
        suspended: &HashMap<u32, bool>,
        visited: &mut HashSet<u32>,
        out: &mut Vec<DisplayRow>,
    ) {
        if !visited.insert(proc_.pid) || depth > 10 {
            return;
        }
        let prefix = if depth == 0 {
            String::new()
        } else {
            format!("{}└ ", "  ".repeat(depth.saturating_sub(1)))
        };
        out.push(DisplayRow {
            pid: proc_.pid,
            name: proc_.name.clone(),
            prefix,
            group_count: 1,
            cpu_pct: proc_.cpu_pct,
            memory_mb: proc_.memory_mb,
            disk_kbs: proc_.disk_read_kbs + proc_.disk_write_kbs,
            is_pinned: self.store.pinned_names.contains(&proc_.name.to_lowercase()),
            is_suspended: *suspended.get(&proc_.pid).unwrap_or(&false),
            is_group_header: false,
        });
        if let Some(kids) = children.get(&proc_.pid) {
            let mut sorted = kids.clone();
            self.sort_proc_refs(&mut sorted);
            for k in sorted {
                self.push_tree_rows(k, depth + 1, children, suspended, visited, out);
            }
        }
    }

    fn sort_proc_refs(&self, list: &mut Vec<&ProcessEntry>) {
        list.sort_by(|a, b| {
            let pa = self.store.pinned_names.contains(&a.name.to_lowercase());
            let pb = self.store.pinned_names.contains(&b.name.to_lowercase());
            let ord = match self.sort_col {
                SortCol::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortCol::Pid => a.pid.cmp(&b.pid),
                SortCol::Cpu => a.cpu_pct.partial_cmp(&b.cpu_pct).unwrap_or(std::cmp::Ordering::Equal),
                SortCol::Memory => a.memory_mb.partial_cmp(&b.memory_mb).unwrap_or(std::cmp::Ordering::Equal),
                SortCol::Disk => (a.disk_read_kbs + a.disk_write_kbs)
                    .partial_cmp(&(b.disk_read_kbs + b.disk_write_kbs))
                    .unwrap_or(std::cmp::Ordering::Equal),
            };
            pb.cmp(&pa).then_with(|| if self.sort_desc { ord.reverse() } else { ord })
        });
    }
}

impl eframe::App for TaskscopeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        Self::handle_borderless_resize(ctx);

        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Comma)) {
            self.settings_open = !self.settings_open;
        }
        if self.settings_open && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.settings_open = false;
        }
        if ctx.input(|i| i.key_pressed(Key::F5)) {
            self.trigger_manual_refresh();
            self.notify("REFRESHED");
        }

        if let Some((_, at)) = &self.toast {
            if at.elapsed() > Duration::from_secs(3) {
                self.toast = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }
        if let Some((_, _, at)) = &self.armed_kill_pid {
            if at.elapsed() > Duration::from_secs(4) {
                self.armed_kill_pid = None;
            }
        }

        let p = self.store.settings.theme.palette();
        self.hover_telemetry = None;

        let (snap_opt, history, alerts_count) = {
            let st = self.shared.lock().unwrap();
            (st.snapshot.clone(), st.history.clone(), st.alerts.len())
        };

        // 1. Borderless 48px Titlebar
        egui::TopBottomPanel::top("taskscope_titlebar")
            .exact_height(48.0)
            .frame(
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.hairline))
                    .inner_margin(egui::Margin::symmetric(20.0, 0.0)),
            )
            .show(ctx, |ui| {
                self.render_titlebar(ui, ctx, alerts_count, &p);
            });

        // 2. Slim 28px Telemetry Rail
        egui::TopBottomPanel::bottom("taskscope_status_rail")
            .exact_height(28.0)
            .frame(
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.hairline))
                    .inner_margin(egui::Margin::symmetric(20.0, 0.0)),
            )
            .show(ctx, |ui| {
                self.render_status_rail(ui, snap_opt.as_ref(), &p);
            });

        // 3. Main Workspace
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(p.canvas))
            .show(ctx, |ui| {
                let full_rect = ui.available_rect_before_wrap();
                let split_x = (full_rect.min.x + full_rect.width() * 0.595).round();
                let left_rect = Rect::from_min_max(full_rect.min, Pos2::new(split_x, full_rect.max.y));
                let right_rect = Rect::from_min_max(Pos2::new(split_x + 1.0, full_rect.min.y), full_rect.max);

                paint_stage_backdrop(ui.painter(), left_rect, &p);
                ui.painter().rect_filled(right_rect, Rounding::ZERO, p.surface);
                ui.painter().line_segment(
                    [Pos2::new(split_x, full_rect.min.y), Pos2::new(split_x, full_rect.max.y)],
                    Stroke::new(1.0_f32, p.hairline),
                );

                let Some(snap) = snap_opt.as_ref() else {
                    ui.vertical_centered(|ui| {
                        ui.add_space(full_rect.height() * 0.42);
                        ui.label(RichText::new("INITIALIZING TELEMETRY...").monospace().size(12.0).color(p.ink_mid));
                    });
                    return;
                };

                match self.tab {
                    ActiveTab::Processes => {
                        let mut left_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(left_rect.shrink2(Vec2::new(22.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_processes_left(&mut left_ui, snap, &p);

                        let mut right_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(right_rect.shrink2(Vec2::new(22.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(&mut right_ui, |ui| {
                                self.render_process_inspector(ui, ctx, snap, &p);
                            });
                    }
                    ActiveTab::Performance => {
                        let mut left_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(left_rect.shrink2(Vec2::new(24.0, 18.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_performance_stage(&mut left_ui, snap, &history, &p);

                        let mut right_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(right_rect.shrink2(Vec2::new(22.0, 18.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(&mut right_ui, |ui| {
                                self.render_performance_inspector(ui, ctx, snap, &p);
                            });
                    }
                    ActiveTab::Network => {
                        let mut left_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(left_rect.shrink2(Vec2::new(22.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_network_left(&mut left_ui, snap, &p);

                        let mut right_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(right_rect.shrink2(Vec2::new(22.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(&mut right_ui, |ui| {
                                self.render_network_inspector(ui, snap, &p);
                            });
                    }
                    ActiveTab::Startup => {
                        let mut full_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(full_rect.shrink2(Vec2::new(26.0, 18.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_startup_view(&mut full_ui, ctx, &p);
                    }
                    ActiveTab::Alerts => {
                        let mut full_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(full_rect.shrink2(Vec2::new(26.0, 18.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_alerts_view(&mut full_ui, &p);
                    }
                }

                // 1px outer border around borderless window
                let screen = ctx.screen_rect();
                ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new("window_frame"),
                ))
                .rect_stroke(screen, Rounding::ZERO, Stroke::new(1.0_f32, p.hairline));
            });

        // 4. Settings Modal
        if self.settings_open {
            self.render_settings_modal(ctx, &p);
        }

        // 5. Minimal Toast
        if let Some((msg, _)) = &self.toast {
            let screen = ctx.screen_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("toast_layer"),
            ));
            let font = FontId::monospace(10.5);
            let galley = painter.layout_no_wrap(msg.clone(), font.clone(), p.accent_fg);
            let box_rect = Rect::from_min_size(
                Pos2::new(22.0, screen.max.y - 66.0),
                Vec2::new(galley.size().x + 24.0, 28.0),
            );
            painter.rect_filled(box_rect, Rounding::same(p.radius), p.accent);
            painter.text(box_rect.center(), Align2::CENTER_CENTER, msg, font, p.accent_fg);
        }
    }
}

impl TaskscopeApp {
    fn render_titlebar(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        alerts_count: usize,
        p: &Palette,
    ) {
        let bar_rect = ui.max_rect();
        let drag_resp = ui.interact(bar_rect, ui.id().with("title_drag"), Sense::click_and_drag());
        if drag_resp.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if drag_resp.double_clicked() {
            let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_max));
        }

        ui.horizontal_centered(|ui| {
            // Minimal Brand Mark (4 vertical pulse bars)
            let (mr, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            let mp = ui.painter_at(mr);
            mp.rect_stroke(
                mr,
                Rounding::same(if p.is_fluent { 3.0 } else { 0.0 }),
                Stroke::new(1.0_f32, p.rule_strong),
            );
            for (i, h) in [5.0_f32, 10.0, 7.0, 12.0].iter().enumerate() {
                let x = mr.min.x + 2.5 + i as f32 * 3.0;
                mp.rect_filled(
                    Rect::from_min_max(Pos2::new(x, mr.max.y - 2.0 - h), Pos2::new(x + 2.0, mr.max.y - 2.0)),
                    Rounding::ZERO,
                    p.accent,
                );
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new(if p.is_fluent { "Taskscope" } else { "T A S K S C O P E" })
                    .monospace()
                    .size(12.0)
                    .strong()
                    .color(p.ink),
            );

            ui.add_space(24.0);

            for &tab in ActiveTab::all() {
                let active = self.tab == tab;
                let text = if tab == ActiveTab::Alerts && alerts_count > 0 {
                    format!("ALERTS {:02}", alerts_count.min(99))
                } else {
                    tab.label().to_string()
                };
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(98.0, 44.0), Sense::click());
                if resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let tp = ui.painter_at(rect);
                if p.is_fluent && active {
                    tp.rect_filled(
                        rect.shrink2(Vec2::new(4.0, 9.0)),
                        Rounding::same(p.radius),
                        p.accent_soft,
                    );
                }
                tp.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    text,
                    if p.is_fluent { FontId::proportional(11.0) } else { FontId::monospace(10.0) },
                    if active {
                        if p.is_fluent { p.accent } else { p.ink }
                    } else if resp.hovered() {
                        p.ink_mid
                    } else {
                        p.ink_dim
                    },
                );
                if active {
                    let y = if p.is_fluent { rect.max.y - 8.0 } else { rect.max.y - 1.0 };
                    let inset = if p.is_fluent { 22.0 } else { 12.0 };
                    tp.line_segment(
                        [Pos2::new(rect.min.x + inset, y), Pos2::new(rect.max.x - inset, y)],
                        Stroke::new(2.0_f32, p.accent),
                    );
                }
                if resp.clicked() {
                    self.tab = tab;
                }
            }

            // Right Controls: Quick Theme Switcher (NOIR / PAPER / W11 DARK / W11 LIGHT) + SETTINGS + Chrome
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if window_ctrl_btn(ui, "×", true, p) {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                if window_ctrl_btn(ui, if is_max { "❐" } else { "□" }, false, p) {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_max));
                }
                if window_ctrl_btn(ui, "—", false, p) {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                }

                ui.add_space(10.0);
                let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, 16.0), Sense::hover());
                ui.painter().line_segment(
                    [sep.center_top(), sep.center_bottom()],
                    Stroke::new(1.0_f32, p.hairline),
                );
                ui.add_space(10.0);

                if typo_switch(ui, "SETTINGS", self.settings_open, p) {
                    self.settings_open = !self.settings_open;
                }
                ui.add_space(6.0);
                if typo_switch(ui, self.store.settings.theme.short_label(), false, p) {
                    let next = self.store.settings.theme.next();
                    self.apply_theme_and_save(ctx, next);
                    self.notify(format!("THEME  ·  {}", next.label()));
                }
                ui.add_space(6.0);
                let rate_lbl = self.store.settings.refresh_rate.label();
                if typo_switch(
                    ui,
                    rate_lbl,
                    self.store.settings.refresh_rate == RefreshRate::Paused,
                    p,
                ) {
                    let next = match self.store.settings.refresh_rate {
                        RefreshRate::Ms500 => RefreshRate::Sec1,
                        RefreshRate::Sec1 => RefreshRate::Sec2,
                        RefreshRate::Sec2 => RefreshRate::Sec5,
                        RefreshRate::Sec5 => RefreshRate::Paused,
                        RefreshRate::Paused => RefreshRate::Sec1,
                    };
                    self.store.settings.refresh_rate = next;
                    self.store.save();
                    self.sync_worker_settings();
                }
            });
        });
    }

    fn render_status_rail(&self, ui: &mut egui::Ui, snap: Option<&MonitorSnapshot>, p: &Palette) {
        ui.horizontal_centered(|ui| {
            let left = if let Some(s) = snap {
                let ram_pct = if s.ram_total_gb > 0.0 {
                    (s.ram_used_gb / s.ram_total_gb) * 100.0
                } else {
                    0.0
                };
                format!(
                    "CPU {:.1}%  ·  RAM {:.1}% ({:.1} GB)  ·  PROCS {}  ·  UP {}",
                    s.cpu_total_pct,
                    ram_pct,
                    s.ram_used_gb,
                    s.processes.len(),
                    format_duration(s.uptime_secs)
                )
            } else {
                "SAMPLING...".into()
            };
            ui.label(RichText::new(left).monospace().size(9.5).color(p.ink_dim));

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(t) = &self.hover_telemetry {
                    ui.label(RichText::new(t).monospace().size(9.5).color(p.ink));
                } else {
                    ui.label(
                        RichText::new(format!(
                            "{}  ·  F5 REFRESH  ·  CTRL+, SETTINGS",
                            self.store.settings.theme.label()
                        ))
                        .monospace()
                        .size(9.5)
                        .color(p.ink_dim),
                    );
                }
            });
        });
    }

    // -----------------------------------------------------------------------
    // TAB 1: PROCESSES (Left Virtualized Table + Right Deep Inspector)
    // -----------------------------------------------------------------------
    fn render_processes_left(&mut self, ui: &mut egui::Ui, snap: &MonitorSnapshot, p: &Palette) {
        // Top Compact KPI Strip (CPU / RAM / DISK / NET)
        let ram_pct = if snap.ram_total_gb > 0.0 {
            (snap.ram_used_gb / snap.ram_total_gb * 100.0) as f32
        } else {
            0.0
        };
        ui.columns(4, |cols| {
            kpi_metric(&mut cols[0], "CPU", &format!("{:.1}%", snap.cpu_total_pct), snap.cpu_total_pct / 100.0, p);
            kpi_metric(&mut cols[1], "MEMORY", &format!("{:.1} GB", snap.ram_used_gb), ram_pct / 100.0, p);
            kpi_metric(
                &mut cols[2],
                "DISK IO",
                &format_rate_kbs(snap.disk_read_kbs + snap.disk_write_kbs),
                ((snap.disk_read_kbs + snap.disk_write_kbs) / 20_480.0).min(1.0) as f32,
                p,
            );
            kpi_metric(
                &mut cols[3],
                "NETWORK",
                &format_rate_kbs(snap.net_rx_kbs + snap.net_tx_kbs),
                ((snap.net_rx_kbs + snap.net_tx_kbs) / 10_240.0).min(1.0) as f32,
                p,
            );
        });

        ui.add_space(10.0);

        // Search + View Mode (FLAT / TREE / GROUP) + Quick Filter Bar
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.search_query)
                    .font(FontId::monospace(11.0))
                    .desired_width(210.0)
                    .hint_text("FILTER NAME / PID / CMD..."),
            );
            ui.add_space(6.0);
            for (lbl, vm) in [
                ("FLAT", ProcViewMode::Flat),
                ("TREE", ProcViewMode::Tree),
                ("GROUP", ProcViewMode::Grouped),
            ] {
                if typo_switch(ui, lbl, self.proc_view == vm, p) {
                    self.proc_view = vm;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (lbl, pf) in [
                    ("PINNED", ProcFilter::Pinned),
                    ("MEM+", ProcFilter::HighMem),
                    ("ACTIVE", ProcFilter::ActiveCpu),
                    ("ALL", ProcFilter::All),
                ] {
                    if typo_switch(ui, lbl, self.proc_filter == pf, p) {
                        self.proc_filter = pf;
                    }
                }
            });
        });

        ui.add_space(8.0);
        rule(ui, p);

        // Clickable Column Sort Headers
        let avail_w = ui.available_width();
        let col_pid_w = 64.0_f32;
        let col_cpu_w = 66.0_f32;
        let col_mem_w = 84.0_f32;
        let col_disk_w = 80.0_f32;
        let col_name_w = (avail_w - col_pid_w - col_cpu_w - col_mem_w - col_disk_w - 24.0).max(120.0);

        ui.horizontal(|ui| {
            sort_header(ui, "PROCESS", col_name_w, SortCol::Name, &mut self.sort_col, &mut self.sort_desc, p);
            sort_header(ui, "PID", col_pid_w, SortCol::Pid, &mut self.sort_col, &mut self.sort_desc, p);
            sort_header(ui, "CPU %", col_cpu_w, SortCol::Cpu, &mut self.sort_col, &mut self.sort_desc, p);
            sort_header(ui, "MEMORY", col_mem_w, SortCol::Memory, &mut self.sort_col, &mut self.sort_desc, p);
            sort_header(ui, "DISK", col_disk_w, SortCol::Disk, &mut self.sort_col, &mut self.sort_desc, p);
        });
        rule(ui, p);

        let suspended = self
            .shared
            .lock()
            .map(|s| s.suspended_pids.clone())
            .unwrap_or_default();
        let rows = self.build_display_rows(&snap.processes, &suspended);

        // Select top process automatically if none selected
        if self.selected_pid.is_none() {
            if let Some(first) = rows.first() {
                self.selected_pid = Some(first.pid);
            }
        }

        // Virtualized 60fps Process Table (ScrollArea::show_rows)
        let row_h = 28.0_f32;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, row_h, rows.len(), |ui, row_range| {
                for idx in row_range {
                    let row = &rows[idx];
                    let selected = self.selected_pid == Some(row.pid) && !row.is_group_header;
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(avail_w, row_h), Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let painter = ui.painter_at(rect);

                    if selected {
                        painter.rect_filled(
                            rect,
                            Rounding::same(p.radius),
                            if p.is_fluent { p.accent_soft } else { p.accent },
                        );
                        if p.is_fluent {
                            painter.rect_filled(
                                Rect::from_min_size(Pos2::new(rect.min.x, rect.min.y + 5.0), Vec2::new(3.0, rect.height() - 10.0)),
                                Rounding::same(2.0),
                                p.accent,
                            );
                        }
                    } else if resp.hovered() {
                        painter.rect_filled(rect, Rounding::same(p.radius), p.hover);
                    }

                    let fg_main = if selected && !p.is_fluent { p.accent_fg } else { p.ink };
                    let fg_sub = if selected && !p.is_fluent {
                        with_alpha(p.accent_fg, 190)
                    } else {
                        p.ink_mid
                    };
                    let fg_dim = if selected && !p.is_fluent {
                        with_alpha(p.accent_fg, 150)
                    } else {
                        p.ink_dim
                    };

                    // Name + prefix + group count + pin/suspended tag
                    let mut disp_name = format!("{}{}", row.prefix, row.name);
                    if row.group_count > 1 {
                        disp_name.push_str(&format!(" ({})", row.group_count));
                    }
                    if row.is_suspended {
                        disp_name.push_str(" [PAUSED]");
                    } else if row.is_pinned {
                        disp_name.push_str(" ●");
                    }
                    let max_chars = (col_name_w / 6.8).floor().max(10.0) as usize;
                    let name_trunc = truncate_str(&disp_name, max_chars);

                    let mut x = rect.min.x + 8.0;
                    let cy = rect.center().y;
                    painter.text(
                        Pos2::new(x, cy),
                        Align2::LEFT_CENTER,
                        name_trunc,
                        FontId::proportional(11.5),
                        fg_main,
                    );
                    x += col_name_w;

                    painter.text(
                        Pos2::new(x, cy),
                        Align2::LEFT_CENTER,
                        if row.is_group_header { "—".into() } else { row.pid.to_string() },
                        FontId::monospace(10.5),
                        fg_dim,
                    );
                    x += col_pid_w;

                    let cpu_col = if row.cpu_pct >= 25.0 && !selected {
                        if p.is_fluent { p.warn } else { p.ink }
                    } else {
                        fg_sub
                    };
                    painter.text(
                        Pos2::new(x, cy),
                        Align2::LEFT_CENTER,
                        format!("{:.1}%", row.cpu_pct),
                        FontId::monospace(10.5),
                        cpu_col,
                    );
                    x += col_cpu_w;

                    painter.text(
                        Pos2::new(x, cy),
                        Align2::LEFT_CENTER,
                        format!("{:.1} MB", row.memory_mb),
                        FontId::monospace(10.5),
                        fg_sub,
                    );
                    x += col_mem_w;

                    painter.text(
                        Pos2::new(x, cy),
                        Align2::LEFT_CENTER,
                        format_rate_kbs(row.disk_kbs),
                        FontId::monospace(10.0),
                        fg_dim,
                    );

                    painter.line_segment(
                        [rect.left_bottom(), rect.right_bottom()],
                        Stroke::new(0.8_f32, with_alpha(p.hairline, 120)),
                    );

                    if resp.clicked() {
                        if row.is_group_header {
                            if !self.expanded_groups.remove(&row.name) {
                                self.expanded_groups.insert(row.name.clone());
                            }
                            self.selected_pid = Some(row.pid);
                        } else {
                            self.selected_pid = Some(row.pid);
                        }
                        self.armed_kill_pid = None;
                    }
                }
            });
    }

    fn render_process_inspector(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        snap: &MonitorSnapshot,
        p: &Palette,
    ) {
        let Some(pid) = self.selected_pid else {
            ui.label(RichText::new("SELECT A PROCESS TO INSPECT").monospace().size(11.0).color(p.ink_dim));
            return;
        };
        let Some(proc_) = snap.processes.iter().find(|pr| pr.pid == pid).cloned() else {
            ui.label(RichText::new(format!("PID {} EXITED", pid)).monospace().size(11.0).color(p.ink_dim));
            return;
        };

        let is_pinned = self.store.pinned_names.contains(&proc_.name.to_lowercase());
        let is_suspended = self
            .shared
            .lock()
            .ok()
            .and_then(|s| s.suspended_pids.get(&pid).copied())
            .unwrap_or(false);
        let cur_prio = get_process_priority(pid);

        // Header
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        RichText::new(format!(
                            "PID {}  ·  {}",
                            proc_.pid,
                            if is_suspended { "SUSPENDED" } else { &proc_.status }
                        ))
                        .monospace()
                        .size(9.5)
                        .color(p.ink_dim),
                    );
                    ui.label(RichText::new(&proc_.name).size(19.0).strong().color(p.ink));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_btn(ui, if is_pinned { "PINNED ●" } else { "+ PIN" }, is_pinned, p) {
                        let key = proc_.name.to_lowercase();
                        if !self.store.pinned_names.remove(&key) {
                            self.store.pinned_names.insert(key);
                            self.notify(format!("PINNED  ·  {}", proc_.name));
                        } else {
                            self.notify(format!("UNPINNED  ·  {}", proc_.name));
                        }
                        self.store.save();
                    }
                });
            });

            ui.add_space(12.0);

            // Process Control Action Strip (Suspend/Resume, Open Folder, End Task, Kill Tree)
            ui.horizontal_wrapped(|ui| {
                let susp_lbl = if is_suspended { "RESUME" } else { "SUSPEND" };
                if action_btn(ui, susp_lbl, is_suspended, p) {
                    let res = if is_suspended {
                        resume_process(pid)
                    } else {
                        suspend_process(pid)
                    };
                    match res {
                        Ok(_) => {
                            if let Ok(mut st) = self.shared.lock() {
                                st.suspended_pids.insert(pid, !is_suspended);
                                st.push_alert(
                                    if is_suspended { "RESUMED" } else { "SUSPENDED" },
                                    format!("{} [PID {}]", proc_.name, pid),
                                );
                            }
                            self.notify(format!("{}  ·  PID {}", susp_lbl, pid));
                        }
                        Err(e) => self.notify(e),
                    }
                }

                if action_btn(ui, "OPEN FOLDER", false, p) {
                    if let Err(e) = open_file_location(&proc_.exe_path) {
                        self.notify(e);
                    }
                }

                // 2-step safe END TASK
                let armed_single = self
                    .armed_kill_pid
                    .map(|(ap, tree, _)| ap == pid && !tree)
                    .unwrap_or(false);
                let end_lbl = if armed_single { "CONFIRM END" } else { "END TASK" };
                if danger_btn(ui, end_lbl, armed_single, p) {
                    if !self.store.settings.confirm_before_kill || armed_single {
                        self.armed_kill_pid = None;
                        match kill_single_process(pid) {
                            Ok(_) => {
                                if let Ok(mut st) = self.shared.lock() {
                                    st.push_alert("KILLED", format!("{} [PID {}]", proc_.name, pid));
                                    st.force_refresh = true;
                                }
                                self.notify(format!("TERMINATED  ·  {} ({})", proc_.name, pid));
                            }
                            Err(e) => self.notify(e),
                        }
                    } else {
                        self.armed_kill_pid = Some((pid, false, Instant::now()));
                    }
                }

                // 2-step safe KILL TREE
                let armed_tree = self
                    .armed_kill_pid
                    .map(|(ap, tree, _)| ap == pid && tree)
                    .unwrap_or(false);
                let tree_lbl = if armed_tree { "CONFIRM TREE" } else { "KILL TREE" };
                if danger_btn(ui, tree_lbl, armed_tree, p) {
                    if !self.store.settings.confirm_before_kill || armed_tree {
                        self.armed_kill_pid = None;
                        match kill_process_tree(pid, &snap.processes) {
                            Ok(n) => {
                                if let Ok(mut st) = self.shared.lock() {
                                    st.push_alert(
                                        "KILL TREE",
                                        format!("{} [PID {}] ({} procs)", proc_.name, pid, n),
                                    );
                                    st.force_refresh = true;
                                }
                                self.notify(format!("TERMINATED {} PROCESSES", n));
                            }
                            Err(e) => self.notify(e),
                        }
                    } else {
                        self.armed_kill_pid = Some((pid, true, Instant::now()));
                    }
                }
            });
        });

        ui.add_space(14.0);

        // Live Per-Process Sparklines
        let (cpu_vals, mem_vals): (Vec<f32>, Vec<f32>) = {
            let st = self.shared.lock().unwrap();
            if let Some(dq) = st.proc_history.get(&pid) {
                (
                    dq.iter().map(|&(c, _)| c).collect(),
                    dq.iter().map(|&(_, m)| m as f32).collect(),
                )
            } else {
                (vec![proc_.cpu_pct], vec![proc_.memory_mb as f32])
            }
        };
        let max_mem_v = mem_vals.iter().copied().fold(64.0_f32, f32::max);

        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            draw_mini_sparkline(ui, "CPU HISTORY", &format!("{:.1}%", proc_.cpu_pct), &cpu_vals, 100.0, p);
            ui.add_space(8.0);
            draw_mini_sparkline(
                ui,
                "MEMORY HISTORY",
                &format!("{:.1} MB", proc_.memory_mb),
                &mem_vals,
                max_mem_v * 1.15,
                p,
            );
        });

        ui.add_space(14.0);

        // Priority Control Strip
        ui.label(RichText::new("01 / PRIORITY CLASS").monospace().size(9.5).color(p.ink_dim));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for &prio in ProcessPriority::all() {
                let active = cur_prio == Some(prio);
                if action_btn(ui, prio.label(), active, p) && !active {
                    match set_process_priority(pid, prio) {
                        Ok(_) => self.notify(format!("PRIORITY  ·  PID {} → {}", pid, prio.label())),
                        Err(e) => self.notify(e),
                    }
                }
            }
        });

        ui.add_space(14.0);
        ui.label(RichText::new("02 / PROCESS SPECIFICATION").monospace().size(9.5).color(p.ink_dim));
        ui.add_space(6.0);
        rule(ui, p);

        let masked = self.store.settings.privacy_mask;
        let ppid_str = proc_
            .ppid
            .map(|pp| {
                let pname = snap
                    .processes
                    .iter()
                    .find(|x| x.pid == pp)
                    .map(|x| x.name.as_str())
                    .unwrap_or("—");
                format!("{} ({})", pp, pname)
            })
            .unwrap_or_else(|| "—".into());

        if catalog_row(ui, "PID", &proc_.pid.to_string(), true, p) {
            ctx.copy_text(proc_.pid.to_string());
            self.notify("COPIED PID");
        }
        catalog_row(ui, "PARENT", &ppid_str, false, p);
        catalog_row(ui, "MEMORY", &format!("{:.1} MB  (VIRT {:.0} MB)", proc_.memory_mb, proc_.virtual_mb), false, p);
        catalog_row(
            ui,
            "DISK IO",
            &format!(
                "R {}  ·  W {}",
                format_rate_kbs(proc_.disk_read_kbs),
                format_rate_kbs(proc_.disk_write_kbs)
            ),
            false,
            p,
        );
        catalog_row(ui, "RUN TIME", &format_duration(proc_.run_secs), false, p);

        let exe_disp = mask_path(&proc_.exe_path, masked);
        if catalog_row(ui, "EXECUTABLE", &exe_disp, true, p) {
            ctx.copy_text(proc_.exe_path.clone());
            self.notify("COPIED PATH");
        }
        let cmd_disp = mask_path(&proc_.cmdline, masked);
        if catalog_row(ui, "COMMAND", &cmd_disp, true, p) {
            ctx.copy_text(proc_.cmdline.clone());
            self.notify("COPIED CMDLINE");
        }
    }

    // -----------------------------------------------------------------------
    // TAB 2: PERFORMANCE (Left 4 Interactive Modes + Right System Specs)
    // -----------------------------------------------------------------------
    fn render_performance_stage(
        &mut self,
        ui: &mut egui::Ui,
        snap: &MonitorSnapshot,
        history: &std::collections::VecDeque<crate::monitor::SystemHistoryPoint>,
        p: &Palette,
    ) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    RichText::new(format!("{}  ·  {} CORES", snap.os_name, snap.logical_cores))
                        .monospace()
                        .size(9.5)
                        .color(p.ink_dim),
                );
                ui.label(RichText::new(&snap.host_name).size(21.0).strong().color(p.ink));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_btn(ui, "SVG", false, p) {
                    self.save_svg_chart(p);
                }
                if action_btn(ui, "JSON", false, p) {
                    self.export_json_snapshot();
                }
            });
        });

        ui.add_space(12.0);

        let mode = self.store.settings.perf_mode;
        let plate_h = (ui.available_height() - 42.0).max(280.0);
        let inter = draw_perf_plate(
            ui,
            snap,
            history,
            mode,
            Vec2::new(ui.available_width(), plate_h),
            p,
        );
        self.hover_telemetry = inter.hover_telemetry;
        if let Some(pid) = inter.clicked_pid {
            self.selected_pid = Some(pid);
            self.tab = ActiveTab::Processes;
            self.notify(format!("INSPECTING PID {}", pid));
        }

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            for &m in PerfVizMode::all() {
                if typo_switch(ui, m.label(), mode == m, p) && mode != m {
                    self.store.settings.perf_mode = m;
                    self.store.save();
                }
                ui.add_space(8.0);
            }
        });
    }

    fn render_performance_inspector(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        snap: &MonitorSnapshot,
        p: &Palette,
    ) {
        ui.label(RichText::new("01 / HARDWARE TELEMETRY").monospace().size(9.5).color(p.ink_dim));
        ui.add_space(6.0);
        rule(ui, p);

        catalog_row(ui, "PROCESSOR", &snap.cpu_brand, false, p);
        catalog_row(
            ui,
            "CORES / CLK",
            &format!("{}P / {}L  ·  {} MHz", snap.physical_cores, snap.logical_cores, snap.cpu_freq_mhz),
            false,
            p,
        );
        catalog_row(ui, "CPU LOAD", &format!("{:.1}%", snap.cpu_total_pct), false, p);
        catalog_row(ui, "MEMORY", &format!("{:.2} / {:.2} GB", snap.ram_used_gb, snap.ram_total_gb), false, p);
        catalog_row(ui, "SWAP", &format!("{:.2} / {:.2} GB", snap.swap_used_gb, snap.swap_total_gb), false, p);
        catalog_row(ui, "GPU", &snap.gpu.name, false, p);
        if snap.gpu.live_telemetry {
            catalog_row(
                ui,
                "GPU TELEMETRY",
                &format!(
                    "{:.0}%  ·  VRAM {:.0}/{:.0} MB",
                    snap.gpu.util_pct, snap.gpu.vram_used_mb, snap.gpu.vram_total_mb
                ),
                false,
                p,
            );
        }
        catalog_row(ui, "PROCESSES", &snap.processes.len().to_string(), false, p);
        catalog_row(ui, "UPTIME", &format_duration(snap.uptime_secs), false, p);

        ui.add_space(16.0);
        ui.label(RichText::new("02 / NETWORK ADAPTERS").monospace().size(9.5).color(p.ink_dim));
        ui.add_space(6.0);
        rule(ui, p);
        for n in snap.networks.iter().take(6) {
            catalog_row(
                ui,
                &truncate_str(&n.name, 14),
                &format!(
                    "↓ {}  ↑ {}  (Σ {:.0}/{:.0} MB)",
                    format_rate_kbs(n.rx_kbs),
                    format_rate_kbs(n.tx_kbs),
                    n.total_rx_mb,
                    n.total_tx_mb
                ),
                false,
                p,
            );
        }
        let _ = ctx;
    }

    // -----------------------------------------------------------------------
    // TAB 3: NETWORK (Active Sockets & Adapters)
    // -----------------------------------------------------------------------
    fn render_network_left(&mut self, ui: &mut egui::Ui, snap: &MonitorSnapshot, p: &Palette) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("ACTIVE SOCKETS").monospace().size(11.0).strong().color(p.ink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(
                    TextEdit::singleline(&mut self.net_query)
                        .font(FontId::monospace(11.0))
                        .desired_width(220.0)
                        .hint_text("FILTER PORT / PROC / STATE..."),
                );
            });
        });
        ui.add_space(8.0);
        rule(ui, p);

        let q = self.net_query.trim().to_lowercase();
        let filtered: Vec<_> = snap
            .sockets
            .iter()
            .filter(|s| {
                q.is_empty()
                    || s.local.to_lowercase().contains(&q)
                    || s.remote.to_lowercase().contains(&q)
                    || s.proc_name.to_lowercase().contains(&q)
                    || s.state.to_lowercase().contains(&q)
            })
            .collect();

        let row_h = 26.0_f32;
        let w = ui.available_width();
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, row_h, filtered.len(), |ui, range| {
                for idx in range {
                    let s = filtered[idx];
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        ui.painter().rect_filled(rect, Rounding::same(p.radius), p.hover);
                    }
                    let pt = ui.painter_at(rect);
                    let cy = rect.center().y;
                    pt.text(Pos2::new(rect.min.x + 6.0, cy), Align2::LEFT_CENTER, &s.proto, FontId::monospace(10.0), p.ink_dim);
                    pt.text(Pos2::new(rect.min.x + 52.0, cy), Align2::LEFT_CENTER, truncate_str(&s.local, 24), FontId::monospace(10.5), p.ink);
                    pt.text(Pos2::new(rect.min.x + 230.0, cy), Align2::LEFT_CENTER, truncate_str(&s.remote, 24), FontId::monospace(10.0), p.ink_mid);
                    pt.text(Pos2::new(rect.max.x - 165.0, cy), Align2::LEFT_CENTER, &s.state, FontId::monospace(9.5), p.ink_dim);
                    pt.text(Pos2::new(rect.max.x - 8.0, cy), Align2::RIGHT_CENTER, truncate_str(&s.proc_name, 18), FontId::proportional(11.0), p.ink);
                    pt.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(0.8_f32, with_alpha(p.hairline, 110)));

                    if resp.clicked() {
                        self.selected_pid = Some(s.pid);
                        self.tab = ActiveTab::Processes;
                        self.notify(format!("JUMPED TO {} (PID {})", s.proc_name, s.pid));
                    }
                }
            });
    }

    fn render_network_inspector(&self, ui: &mut egui::Ui, snap: &MonitorSnapshot, p: &Palette) {
        ui.label(RichText::new("01 / LIVE THROUGHPUT").monospace().size(9.5).color(p.ink_dim));
        ui.add_space(6.0);
        rule(ui, p);
        catalog_row(ui, "DOWNLOAD", &format_rate_kbs(snap.net_rx_kbs), false, p);
        catalog_row(ui, "UPLOAD", &format_rate_kbs(snap.net_tx_kbs), false, p);
        catalog_row(ui, "SOCKETS", &snap.sockets.len().to_string(), false, p);

        ui.add_space(16.0);
        ui.label(RichText::new("02 / ADAPTER TOTALS").monospace().size(9.5).color(p.ink_dim));
        ui.add_space(6.0);
        rule(ui, p);
        for n in &snap.networks {
            catalog_row(
                ui,
                &truncate_str(&n.name, 14),
                &format!("RX {:.1} MB  ·  TX {:.1} MB", n.total_rx_mb, n.total_tx_mb),
                false,
                p,
            );
        }
    }

    // -----------------------------------------------------------------------
    // TAB 4: STARTUP PROGRAMS
    // -----------------------------------------------------------------------
    fn render_startup_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("WINDOWS STARTUP PROGRAMS").monospace().size(11.5).strong().color(p.ink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(
                    TextEdit::singleline(&mut self.startup_query)
                        .font(FontId::monospace(11.0))
                        .desired_width(260.0)
                        .hint_text("FILTER STARTUP ENTRIES..."),
                );
            });
        });
        ui.add_space(10.0);
        rule(ui, p);

        let entries = self
            .shared
            .lock()
            .map(|s| s.startup_entries.clone())
            .unwrap_or_default();
        let q = self.startup_query.trim().to_lowercase();
        let masked = self.store.settings.privacy_mask;

        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for ent in entries {
                    if !q.is_empty()
                        && !ent.name.to_lowercase().contains(&q)
                        && !ent.command.to_lowercase().contains(&q)
                    {
                        continue;
                    }
                    let cmd_disp = mask_path(&ent.command, masked);
                    if catalog_row(
                        ui,
                        &format!("[{}] {}", ent.source, ent.name),
                        &cmd_disp,
                        true,
                        p,
                    ) {
                        ctx.copy_text(ent.command.clone());
                        self.notify(format!("COPIED  ·  {}", ent.name));
                    }
                }
            });
    }

    // -----------------------------------------------------------------------
    // TAB 5: ALERTS & ACTION LOG
    // -----------------------------------------------------------------------
    fn render_alerts_view(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "RESOURCE GUARD & ACTION LOG  (CPU >= {:.0}%  ·  RAM >= {:.0}%)",
                    self.store.settings.cpu_alert_pct, self.store.settings.ram_alert_pct
                ))
                .monospace()
                .size(11.0)
                .strong()
                .color(p.ink),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_btn(ui, "CLEAR LOG", false, p) {
                    if let Ok(mut st) = self.shared.lock() {
                        st.alerts.clear();
                    }
                }
            });
        });
        ui.add_space(10.0);
        rule(ui, p);

        let alerts = self
            .shared
            .lock()
            .map(|s| s.alerts.clone())
            .unwrap_or_default();

        if alerts.is_empty() {
            ui.add_space(32.0);
            ui.label(
                RichText::new("NO ALERTS RECORDED YET  ·  SPIKES & PROCESS ACTIONS APPEAR HERE")
                    .monospace()
                    .size(11.0)
                    .color(p.ink_dim),
            );
            return;
        }

        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for ev in alerts {
                    catalog_row(
                        ui,
                        &format!("{} {}", ev.timestamp.format("%H:%M:%S"), ev.kind),
                        &ev.message,
                        false,
                        p,
                    );
                }
            });
    }

    // -----------------------------------------------------------------------
    // SETTINGS MODAL (Dual Aesthetic Switcher: Swiss Mono <-> Calm Win11)
    // -----------------------------------------------------------------------
    fn render_settings_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let screen = ctx.screen_rect();

        egui::Area::new(egui::Id::new("settings_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, Rounding::ZERO, with_alpha(p.canvas, 195));
                if resp.clicked() {
                    self.settings_open = false;
                }
            });

        let modal_w = 580.0_f32.min(screen.width() - 48.0);
        egui::Area::new(egui::Id::new("settings_modal"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.2_f32, p.rule_strong))
                    .rounding(Rounding::same(p.card_radius))
                    .inner_margin(egui::Margin::same(26.0))
                    .show(ui, |ui| {
                        ui.set_width(modal_w);

                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.label(RichText::new("TASKSCOPE // PREFERENCES").monospace().size(9.5).color(p.ink_dim));
                                ui.label(RichText::new("Settings").size(20.0).strong().color(p.ink));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if window_ctrl_btn(ui, "×", true, p) {
                                    self.settings_open = false;
                                }
                            });
                        });

                        ui.add_space(12.0);
                        rule(ui, p);
                        ui.add_space(14.0);

                        // 01 / VISUAL STYLE & THEME
                        ui.label(RichText::new("01 / THEME & TYPOGRAPHY").monospace().size(9.5).color(p.ink_dim));
                        ui.add_space(8.0);

                        setting_row(ui, "THEME", p, |ui| {
                            for &tk in ThemeKind::all() {
                                if action_btn(ui, tk.label(), self.store.settings.theme == tk, p) {
                                    self.apply_theme_and_save(ctx, tk);
                                }
                            }
                        });

                        setting_row(ui, "TYPOGRAPHY", p, |ui| {
                            for &fp in FontPreset::all() {
                                if action_btn(ui, fp.label(), self.store.settings.font_preset == fp, p) {
                                    self.store.settings.font_preset = fp;
                                    apply_fonts(ctx, fp);
                                    self.store.save();
                                }
                            }
                        });

                        ui.add_space(10.0);
                        rule(ui, p);
                        ui.add_space(12.0);

                        // 02 / SAMPLING & BEHAVIOR
                        ui.label(RichText::new("02 / SAMPLING & SAFETY").monospace().size(9.5).color(p.ink_dim));
                        ui.add_space(8.0);

                        setting_row(ui, "REFRESH", p, |ui| {
                            for &rr in RefreshRate::all() {
                                if action_btn(ui, rr.label(), self.store.settings.refresh_rate == rr, p) {
                                    self.store.settings.refresh_rate = rr;
                                    self.store.save();
                                    self.sync_worker_settings();
                                }
                            }
                        });

                        setting_row(ui, "OPTIONS", p, |ui| {
                            if action_btn(
                                ui,
                                if self.store.settings.confirm_before_kill { "2-STEP KILL: ON" } else { "2-STEP KILL: OFF" },
                                self.store.settings.confirm_before_kill,
                                p,
                            ) {
                                self.store.settings.confirm_before_kill = !self.store.settings.confirm_before_kill;
                                self.store.save();
                            }
                            if action_btn(
                                ui,
                                if self.store.settings.always_on_top { "ALWAYS ON TOP: ON" } else { "ALWAYS ON TOP: OFF" },
                                self.store.settings.always_on_top,
                                p,
                            ) {
                                self.store.settings.always_on_top = !self.store.settings.always_on_top;
                                ctx.send_viewport_cmd(ViewportCommand::WindowLevel(
                                    if self.store.settings.always_on_top {
                                        WindowLevel::AlwaysOnTop
                                    } else {
                                        WindowLevel::Normal
                                    },
                                ));
                                self.store.save();
                            }
                            if action_btn(
                                ui,
                                if self.store.settings.privacy_mask { "MASK: ON" } else { "MASK: OFF" },
                                self.store.settings.privacy_mask,
                                p,
                            ) {
                                self.store.settings.privacy_mask = !self.store.settings.privacy_mask;
                                self.store.save();
                            }
                        });

                        ui.add_space(10.0);
                        rule(ui, p);
                        ui.add_space(12.0);

                        // 03 / RESOURCE GUARD THRESHOLDS
                        ui.label(RichText::new("03 / RESOURCE ALERTS").monospace().size(9.5).color(p.ink_dim));
                        ui.add_space(8.0);

                        setting_row(ui, "CPU ALERT", p, |ui| {
                            for v in [70.0_f32, 85.0, 95.0] {
                                if action_btn(
                                    ui,
                                    &format!("{:.0}%", v),
                                    (self.store.settings.cpu_alert_pct - v).abs() < 0.5,
                                    p,
                                ) {
                                    self.store.settings.cpu_alert_pct = v;
                                    self.store.save();
                                    self.sync_worker_settings();
                                }
                            }
                        });
                        setting_row(ui, "RAM ALERT", p, |ui| {
                            for v in [80.0_f32, 88.0, 95.0] {
                                if action_btn(
                                    ui,
                                    &format!("{:.0}%", v),
                                    (self.store.settings.ram_alert_pct - v).abs() < 0.5,
                                    p,
                                ) {
                                    self.store.settings.ram_alert_pct = v;
                                    self.store.save();
                                    self.sync_worker_settings();
                                }
                            }
                        });

                        ui.add_space(14.0);
                        rule(ui, p);
                        ui.add_space(12.0);

                        ui.horizontal(|ui| {
                            if action_btn(ui, "EXPORT JSON", false, p) {
                                self.export_json_snapshot();
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if action_btn(ui, "DONE", true, p) {
                                    self.settings_open = false;
                                }
                            });
                        });
                    });
            });
    }
}

fn kpi_metric(ui: &mut egui::Ui, label: &str, value: &str, ratio: f32, p: &Palette) {
    let frame = if p.is_fluent {
        egui::Frame::none()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.hairline))
            .rounding(Rounding::same(p.card_radius))
            .inner_margin(egui::Margin::symmetric(12.0, 9.0))
    } else {
        egui::Frame::none()
            .fill(p.surface)
            .stroke(Stroke::new(1.0_f32, p.hairline))
            .rounding(Rounding::same(p.radius))
            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
    };

    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).monospace().size(9.0).color(p.ink_dim));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(value).monospace().size(12.5).strong().color(p.ink));
            });
        });
        ui.add_space(4.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.5), Sense::hover());
        let pt = ui.painter_at(rect);
        pt.rect_filled(rect, Rounding::same(p.radius), p.hairline);
        pt.rect_filled(
            Rect::from_min_size(rect.min, Vec2::new(rect.width() * ratio.clamp(0.0, 1.0), rect.height())),
            Rounding::same(p.radius),
            p.accent,
        );
    });
}

fn sort_header(
    ui: &mut egui::Ui,
    label: &str,
    width: f32,
    col: SortCol,
    cur_col: &mut SortCol,
    cur_desc: &mut bool,
    p: &Palette,
) {
    let active = *cur_col == col;
    let txt = if active {
        format!("{} {}", label, if *cur_desc { "↓" } else { "↑" })
    } else {
        label.to_string()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.painter_at(rect).text(
        Pos2::new(rect.min.x + 6.0, rect.center().y),
        Align2::LEFT_CENTER,
        txt,
        FontId::monospace(9.5),
        if active { p.ink } else { p.ink_dim },
    );
    if resp.clicked() {
        if active {
            *cur_desc = !*cur_desc;
        } else {
            *cur_col = col;
            *cur_desc = col != SortCol::Name;
        }
    }
}

fn setting_row(
    ui: &mut egui::Ui,
    label: &str,
    p: &Palette,
    content: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [106.0, 27.0],
            egui::Label::new(RichText::new(label).monospace().size(9.5).color(p.ink_mid)),
        );
        ui.horizontal_wrapped(content);
    });
    ui.add_space(5.0);
}

fn window_ctrl_btn(ui: &mut egui::Ui, glyph: &str, is_close: bool, p: &Palette) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(28.0, 26.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter_at(rect);
    let (fill, fg) = if resp.hovered() {
        if is_close {
            (p.danger, p.accent_fg)
        } else {
            (p.hover, p.ink)
        }
    } else {
        (Color32::TRANSPARENT, p.ink_mid)
    };
    painter.rect_filled(rect, Rounding::same(p.radius), fill);
    painter.text(rect.center(), Align2::CENTER_CENTER, glyph, FontId::monospace(12.0), fg);
    resp.clicked()
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() > max_chars {
        format!("{}…", s.chars().take(max_chars.saturating_sub(1)).collect::<String>())
    } else {
        s.to_string()
    }
}
