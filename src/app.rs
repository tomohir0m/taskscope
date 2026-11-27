use crate::monitor::{
    format_duration, format_rate_kbs, kill_process_tree, kill_single_process, mask_path,
    open_file_location, query_process_extra, resume_process, set_process_affinity,
    set_process_priority, spawn_monitor_worker, suspend_process, MonitorShared, MonitorSnapshot,
    ProcessEntry, ProcessExtraDetails, ProcessPriority,
};
use crate::store::{PerfVizMode, PersistedStore, RefreshRate};
use crate::theme::{
    action_btn, adaptive_section_frame, apply_fonts, apply_theme, catalog_row, danger_btn,
    draw_nav_icon, heat_tint, paint_stage_backdrop, rule, typo_switch, with_alpha, FontPreset,
    Palette, ThemeKind,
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
    fn label(&self, fluent: bool) -> &'static str {
        if fluent {
            match self {
                Self::Processes => "Processes",
                Self::Performance => "Performance",
                Self::Network => "Network",
                Self::Startup => "Startup apps",
                Self::Alerts => "Alerts",
            }
        } else {
            match self {
                Self::Processes => "PROCESSES",
                Self::Performance => "PERFORMANCE",
                Self::Network => "NETWORK",
                Self::Startup => "STARTUP",
                Self::Alerts => "ALERTS",
            }
        }
    }

    fn icon_index(&self) -> usize {
        match self {
            Self::Processes => 0,
            Self::Performance => 1,
            Self::Network => 2,
            Self::Startup => 3,
            Self::Alerts => 4,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NetStateFilter {
    All,
    Listening,
    Established,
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

    // Process state
    proc_view: ProcViewMode,
    proc_filter: ProcFilter,
    sort_col: SortCol,
    sort_desc: bool,
    search_query: String,
    focus_search_requested: bool,
    selected_pid: Option<u32>,
    expanded_groups: HashSet<String>,
    armed_kill_pid: Option<(u32, bool, Instant)>,

    // Cached extra Windows process details (queried lazily every 1s for selected PID only!)
    cached_extra: Option<(u32, ProcessExtraDetails, Instant)>,
    show_affinity_panel: bool,

    // Network & Startup filters
    net_query: String,
    net_filter: NetStateFilter,
    startup_query: String,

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
            focus_search_requested: false,
            selected_pid: None,
            expanded_groups: HashSet::new(),
            armed_kill_pid: None,
            cached_extra: None,
            show_affinity_panel: false,
            net_query: String::new(),
            net_filter: NetStateFilter::All,
            startup_query: String::new(),
            hover_telemetry: None,
            toast: None,
        }
    }

    fn notify(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn get_cached_extra(&mut self, pid: u32) -> ProcessExtraDetails {
        let stale = match &self.cached_extra {
            Some((cpid, _, at)) => *cpid != pid || at.elapsed() >= Duration::from_secs(1),
            None => true,
        };
        if stale {
            let det = query_process_extra(pid);
            self.cached_extra = Some((pid, det, Instant::now()));
            det
        } else {
            self.cached_extra.as_ref().unwrap().1
        }
    }

    fn invalidate_extra_cache(&mut self) {
        self.cached_extra = None;
    }

    fn apply_theme_and_save(&mut self, ctx: &egui::Context, new_theme: ThemeKind) {
        self.store.settings.theme = new_theme;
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

    fn toggle_pause(&mut self) {
        let next = if self.store.settings.refresh_rate == RefreshRate::Paused {
            RefreshRate::Sec1
        } else {
            RefreshRate::Paused
        };
        self.store.settings.refresh_rate = next;
        self.store.save();
        self.sync_worker_settings();
        self.notify(if next == RefreshRate::Paused {
            "SAMPLING PAUSED"
        } else {
            "SAMPLING RESUMED (1S)"
        });
    }

    fn execute_end_task(&mut self, pid: u32, name: &str) {
        match kill_single_process(pid) {
            Ok(_) => {
                if let Ok(mut st) = self.shared.lock() {
                    st.push_alert("KILLED", format!("{} [PID {}]", name, pid));
                    st.force_refresh = true;
                }
                self.notify(format!("TERMINATED  ·  {} ({})", name, pid));
            }
            Err(e) => self.notify(e),
        }
    }

    fn execute_kill_tree(&mut self, pid: u32, name: &str, all_procs: &[ProcessEntry]) {
        match kill_process_tree(pid, all_procs) {
            Ok(n) => {
                if let Ok(mut st) = self.shared.lock() {
                    st.push_alert("KILL TREE", format!("{} [PID {}] ({} procs)", name, pid, n));
                    st.force_refresh = true;
                }
                self.notify(format!("TERMINATED {} PROCESSES", n));
            }
            Err(e) => self.notify(e),
        }
    }

    fn toggle_suspend(&mut self, pid: u32, name: &str, currently_suspended: bool) {
        let res = if currently_suspended {
            resume_process(pid)
        } else {
            suspend_process(pid)
        };
        match res {
            Ok(_) => {
                if let Ok(mut st) = self.shared.lock() {
                    st.suspended_pids.insert(pid, !currently_suspended);
                    st.push_alert(
                        if currently_suspended { "RESUMED" } else { "SUSPENDED" },
                        format!("{} [PID {}]", name, pid),
                    );
                }
                self.notify(format!(
                    "{}  ·  {} ({})",
                    if currently_suspended { "RESUMED" } else { "SUSPENDED" },
                    name,
                    pid
                ));
            }
            Err(e) => self.notify(e),
        }
    }

    fn toggle_pin(&mut self, name: &str) {
        let key = name.to_lowercase();
        if !self.store.pinned_names.remove(&key) {
            self.store.pinned_names.insert(key);
            self.notify(format!("PINNED  ·  {}", name));
        } else {
            self.notify(format!("UNPINNED  ·  {}", name));
        }
        self.store.save();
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

        let typing_in_text = ctx.wants_keyboard_input();

        // Global shortcuts
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Comma)) {
            self.settings_open = !self.settings_open;
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::F)) {
            self.tab = ActiveTab::Processes;
            self.focus_search_requested = true;
        }
        if self.settings_open && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.settings_open = false;
        }
        if ctx.input(|i| i.key_pressed(Key::F5)) {
            self.trigger_manual_refresh();
            self.notify("REFRESHED");
        }
        if !typing_in_text && !self.settings_open && ctx.input(|i| i.key_pressed(Key::Space)) {
            self.toggle_pause();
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

        let (snap_opt, history, core_history, alerts_count) = {
            let st = self.shared.lock().unwrap();
            (
                st.snapshot.clone(),
                st.history.clone(),
                st.core_history.clone(),
                st.alerts.len(),
            )
        };

        // 1. Borderless Titlebar (42px slim in Win11 mode, 48px nav-integrated in Mono mode)
        egui::TopBottomPanel::top("taskscope_titlebar")
            .exact_height(if p.is_fluent { 44.0 } else { 48.0 })
            .frame(
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.hairline))
                    .inner_margin(egui::Margin::symmetric(18.0, 0.0)),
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
                    .inner_margin(egui::Margin::symmetric(18.0, 0.0)),
            )
            .show(ctx, |ui| {
                self.render_status_rail(ui, snap_opt.as_ref(), &p);
            });

        // 3. Calm Windows 11 Left Navigation Sidebar (ONLY in Win11 themes!)
        if p.is_fluent {
            egui::SidePanel::left("win11_sidebar")
                .resizable(false)
                .exact_width(184.0)
                .frame(
                    egui::Frame::none()
                        .fill(p.surface)
                        .stroke(Stroke::new(1.0_f32, p.hairline))
                        .inner_margin(egui::Margin::symmetric(10.0, 14.0)),
                )
                .show(ctx, |ui| {
                    self.render_win11_sidebar(ui, ctx, alerts_count, &p);
                });
        }

        // 4. Main Workspace
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(p.canvas))
            .show(ctx, |ui| {
                let full_rect = ui.available_rect_before_wrap();
                let split_x = (full_rect.min.x + full_rect.width() * 0.60).round();
                let left_rect = Rect::from_min_max(full_rect.min, Pos2::new(split_x, full_rect.max.y));
                let right_rect = Rect::from_min_max(Pos2::new(split_x + 1.0, full_rect.min.y), full_rect.max);

                let Some(snap) = snap_opt.as_ref() else {
                    ui.vertical_centered(|ui| {
                        ui.add_space(full_rect.height() * 0.42);
                        ui.label(RichText::new("INITIALIZING TELEMETRY...").monospace().size(12.0).color(p.ink_mid));
                    });
                    return;
                };

                match self.tab {
                    ActiveTab::Processes => {
                        paint_stage_backdrop(ui.painter(), left_rect, &p);
                        if !p.is_fluent {
                            ui.painter().rect_filled(right_rect, Rounding::ZERO, p.surface);
                        }
                        ui.painter().line_segment(
                            [Pos2::new(split_x, full_rect.min.y), Pos2::new(split_x, full_rect.max.y)],
                            Stroke::new(1.0_f32, p.hairline),
                        );

                        let mut left_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(left_rect.shrink2(Vec2::new(20.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_processes_left(&mut left_ui, ctx, snap, !typing_in_text && !self.settings_open, &p);

                        let mut right_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(right_rect.shrink2(Vec2::new(20.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(&mut right_ui, |ui| {
                                self.render_process_inspector(ui, ctx, snap, &p);
                            });
                    }
                    ActiveTab::Performance => {
                        paint_stage_backdrop(ui.painter(), left_rect, &p);
                        if !p.is_fluent {
                            ui.painter().rect_filled(right_rect, Rounding::ZERO, p.surface);
                        }
                        ui.painter().line_segment(
                            [Pos2::new(split_x, full_rect.min.y), Pos2::new(split_x, full_rect.max.y)],
                            Stroke::new(1.0_f32, p.hairline),
                        );

                        let mut left_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(left_rect.shrink2(Vec2::new(22.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_performance_stage(&mut left_ui, snap, &history, &core_history, &p);

                        let mut right_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(right_rect.shrink2(Vec2::new(20.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(&mut right_ui, |ui| {
                                self.render_performance_inspector(ui, snap, &p);
                            });
                    }
                    ActiveTab::Network => {
                        paint_stage_backdrop(ui.painter(), left_rect, &p);
                        if !p.is_fluent {
                            ui.painter().rect_filled(right_rect, Rounding::ZERO, p.surface);
                        }
                        ui.painter().line_segment(
                            [Pos2::new(split_x, full_rect.min.y), Pos2::new(split_x, full_rect.max.y)],
                            Stroke::new(1.0_f32, p.hairline),
                        );

                        let mut left_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(left_rect.shrink2(Vec2::new(20.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_network_left(&mut left_ui, ctx, snap, &p);

                        let mut right_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(right_rect.shrink2(Vec2::new(20.0, 16.0)))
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
                                .max_rect(full_rect.shrink2(Vec2::new(24.0, 18.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_startup_view(&mut full_ui, ctx, &p);
                    }
                    ActiveTab::Alerts => {
                        let mut full_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(full_rect.shrink2(Vec2::new(24.0, 18.0)))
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

        // 5. Settings Modal
        if self.settings_open {
            self.render_settings_modal(ctx, &p);
        }

        // 6. Minimal Floating Toast
        if let Some((msg, _)) = &self.toast {
            let screen = ctx.screen_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("toast_layer"),
            ));
            let font = if p.is_fluent { FontId::proportional(11.0) } else { FontId::monospace(10.5) };
            let galley = painter.layout_no_wrap(msg.clone(), font.clone(), p.accent_fg);
            let toast_x = if p.is_fluent { 204.0 } else { 22.0 };
            let box_rect = Rect::from_min_size(
                Pos2::new(toast_x, screen.max.y - 66.0),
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
            // Minimal Brand Mark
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
            ui.add_space(5.0);
            if p.is_fluent {
                ui.label(RichText::new("Taskscope").size(13.0).strong().color(p.ink));
                ui.add_space(10.0);
                ui.label(
                    RichText::new(self.tab.label(true))
                        .size(12.0)
                        .color(p.ink_dim),
                );
            } else {
                ui.label(RichText::new("T A S K S C O P E").monospace().size(12.0).strong().color(p.ink));
                ui.add_space(24.0);
                // Swiss Monochrome top architectural tabs
                for &tab in ActiveTab::all() {
                    let active = self.tab == tab;
                    let text = if tab == ActiveTab::Alerts && alerts_count > 0 {
                        format!("ALERTS {:02}", alerts_count.min(99))
                    } else {
                        tab.label(false).to_string()
                    };
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(98.0, 46.0), Sense::click());
                    if resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let tp = ui.painter_at(rect);
                    tp.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        text,
                        FontId::monospace(10.0),
                        if active {
                            p.ink
                        } else if resp.hovered() {
                            p.ink_mid
                        } else {
                            p.ink_dim
                        },
                    );
                    if active {
                        tp.line_segment(
                            [Pos2::new(rect.min.x + 12.0, rect.max.y - 1.0), Pos2::new(rect.max.x - 12.0, rect.max.y - 1.0)],
                            Stroke::new(2.0_f32, p.accent),
                        );
                    }
                    if resp.clicked() {
                        self.tab = tab;
                    }
                }
            }

            // Right Controls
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

                if !p.is_fluent {
                    if typo_switch(ui, "SETTINGS", self.settings_open, p) {
                        self.settings_open = !self.settings_open;
                    }
                    ui.add_space(6.0);
                }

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

    /// Calm Windows 11 Left Navigation Rail with crisp vector icons & vertical accent pill
    fn render_win11_sidebar(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        alerts_count: usize,
        p: &Palette,
    ) {
        let w = ui.available_width();
        for &tab in ActiveTab::all() {
            let active = self.tab == tab;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 36.0), Sense::click());
            if resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let painter = ui.painter_at(rect);
            if active {
                painter.rect_filled(rect, Rounding::same(p.radius), p.hover);
                // Iconic calm Windows 11 3px vertical accent indicator pill
                painter.rect_filled(
                    Rect::from_min_size(Pos2::new(rect.min.x + 2.0, rect.min.y + 9.0), Vec2::new(3.0, 18.0)),
                    Rounding::same(1.5),
                    p.accent,
                );
            } else if resp.hovered() {
                painter.rect_filled(rect, Rounding::same(p.radius), with_alpha(p.hover, 150));
            }

            let icon_rect = Rect::from_center_size(
                Pos2::new(rect.min.x + 20.0, rect.center().y),
                Vec2::splat(14.0),
            );
            let fg = if active { p.ink } else { p.ink_mid };
            draw_nav_icon(&painter, icon_rect, tab.icon_index(), if active { p.accent } else { p.ink_mid });
            painter.text(
                Pos2::new(rect.min.x + 38.0, rect.center().y),
                Align2::LEFT_CENTER,
                tab.label(true),
                FontId::proportional(12.5),
                fg,
            );
            if tab == ActiveTab::Alerts && alerts_count > 0 {
                painter.text(
                    Pos2::new(rect.max.x - 10.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    format!("{}", alerts_count.min(99)),
                    FontId::monospace(10.0),
                    p.accent,
                );
            }
            if resp.clicked() {
                self.tab = tab;
            }
            ui.add_space(2.0);
        }

        // Bottom Settings button in sidebar (authentic Windows 11 Task Manager placement!)
        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
            if resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let painter = ui.painter_at(rect);
            if self.settings_open || resp.hovered() {
                painter.rect_filled(rect, Rounding::same(p.radius), p.hover);
            }
            painter.circle_stroke(
                Pos2::new(rect.min.x + 20.0, rect.center().y),
                5.0,
                Stroke::new(1.3_f32, if self.settings_open { p.accent } else { p.ink_mid }),
            );
            painter.circle_filled(
                Pos2::new(rect.min.x + 20.0, rect.center().y),
                1.6,
                if self.settings_open { p.accent } else { p.ink_mid },
            );
            painter.text(
                Pos2::new(rect.min.x + 38.0, rect.center().y),
                Align2::LEFT_CENTER,
                "Settings",
                FontId::proportional(12.5),
                if self.settings_open { p.ink } else { p.ink_mid },
            );
            if resp.clicked() {
                self.settings_open = !self.settings_open;
            }
            ui.add_space(6.0);
            rule(ui, p);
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
                        RichText::new("CTRL+F SEARCH  ·  SPACE PAUSE  ·  RIGHT-CLICK MENU")
                            .monospace()
                            .size(9.0)
                            .color(p.ink_dim),
                    );
                }
            });
        });
    }

    // -----------------------------------------------------------------------
    // TAB 1: PROCESSES (2-Row Zero-Collision Bar + Clipped Tabular Table + Context Menu)
    // -----------------------------------------------------------------------
    fn render_processes_left(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        snap: &MonitorSnapshot,
        allow_nav_keys: bool,
        p: &Palette,
    ) {
        let ram_pct = if snap.ram_total_gb > 0.0 {
            (snap.ram_used_gb / snap.ram_total_gb * 100.0) as f32
        } else {
            0.0
        };

        // Top 4-Card KPI Strip (exact calculated spacing, zero uneven columns!)
        let kpi_gap = 8.0_f32;
        let kpi_w = (ui.available_width() - kpi_gap * 3.0) / 4.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = kpi_gap;
            kpi_metric(ui, kpi_w, if p.is_fluent { "CPU" } else { "CPU" }, &format!("{:.1}%", snap.cpu_total_pct), snap.cpu_total_pct / 100.0, p);
            kpi_metric(ui, kpi_w, if p.is_fluent { "Memory" } else { "MEMORY" }, &format!("{:.1} GB", snap.ram_used_gb), ram_pct / 100.0, p);
            kpi_metric(
                ui,
                kpi_w,
                if p.is_fluent { "Disk I/O" } else { "DISK IO" },
                &format_rate_kbs(snap.disk_read_kbs + snap.disk_write_kbs),
                ((snap.disk_read_kbs + snap.disk_write_kbs) / 20_480.0).min(1.0) as f32,
                p,
            );
            kpi_metric(
                ui,
                kpi_w,
                if p.is_fluent { "Network" } else { "NETWORK" },
                &format_rate_kbs(snap.net_rx_kbs + snap.net_tx_kbs),
                ((snap.net_rx_kbs + snap.net_tx_kbs) / 10_240.0).min(1.0) as f32,
                p,
            );
        });

        ui.add_space(10.0);

        // Clean 2-Row Toolbar (Zero Collisions at Any Window Width!)
        ui.horizontal(|ui| {
            let search_w = (ui.available_width() - 205.0).max(150.0);
            let search_resp = ui.add(
                TextEdit::singleline(&mut self.search_query)
                    .font(if p.is_fluent { FontId::proportional(11.5) } else { FontId::monospace(11.0) })
                    .desired_width(search_w)
                    .hint_text("Search name, PID, or command (Ctrl+F)"),
            );
            if self.focus_search_requested {
                search_resp.request_focus();
                self.focus_search_requested = false;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (lbl, vm) in [
                    ("GROUP", ProcViewMode::Grouped),
                    ("TREE", ProcViewMode::Tree),
                    ("FLAT", ProcViewMode::Flat),
                ] {
                    if typo_switch(ui, lbl, self.proc_view == vm, p) {
                        self.proc_view = vm;
                    }
                }
            });
        });

        ui.add_space(6.0);

        let suspended = self
            .shared
            .lock()
            .map(|s| s.suspended_pids.clone())
            .unwrap_or_default();
        let rows = self.build_display_rows(&snap.processes, &suspended);

        ui.horizontal(|ui| {
            for (lbl, pf) in [
                ("ALL", ProcFilter::All),
                ("ACTIVE", ProcFilter::ActiveCpu),
                ("MEM+", ProcFilter::HighMem),
                ("PINNED", ProcFilter::Pinned),
            ] {
                if typo_switch(ui, lbl, self.proc_filter == pf, p) {
                    self.proc_filter = pf;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{} / {} procs", rows.len(), snap.processes.len()))
                        .monospace()
                        .size(9.5)
                        .color(p.ink_dim),
                );
            });
        });

        // Keyboard Up/Down & Delete navigation
        if allow_nav_keys && !rows.is_empty() {
            if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
                let cur = self.selected_pid.and_then(|sp| rows.iter().position(|r| r.pid == sp));
                let next = cur.map(|i| (i + 1).min(rows.len() - 1)).unwrap_or(0);
                self.selected_pid = Some(rows[next].pid);
                self.armed_kill_pid = None;
            } else if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
                let cur = self.selected_pid.and_then(|sp| rows.iter().position(|r| r.pid == sp));
                let prev = cur.map(|i| i.saturating_sub(1)).unwrap_or(0);
                self.selected_pid = Some(rows[prev].pid);
                self.armed_kill_pid = None;
            } else if ctx.input(|i| i.key_pressed(Key::Delete)) {
                if let Some(sp) = self.selected_pid {
                    if let Some(pr) = snap.processes.iter().find(|x| x.pid == sp) {
                        let armed = self.armed_kill_pid.map(|(ap, tr, _)| ap == sp && !tr).unwrap_or(false);
                        if !self.store.settings.confirm_before_kill || armed {
                            self.armed_kill_pid = None;
                            let nm = pr.name.clone();
                            self.execute_end_task(sp, &nm);
                        } else {
                            self.armed_kill_pid = Some((sp, false, Instant::now()));
                            self.notify(format!("PRESS DEL AGAIN TO END {} ({})", pr.name, sp));
                        }
                    }
                }
            }
        }

        ui.add_space(6.0);
        rule(ui, p);

        // Exact Tabular Column Geometry (right-aligned numbers, clipped process name!)
        let avail_w = ui.available_width();
        let col_disk_w = 78.0_f32;
        let col_mem_w = 88.0_f32;
        let col_cpu_w = 68.0_f32;
        let col_pid_w = 64.0_f32;
        let col_name_w = (avail_w - col_pid_w - col_cpu_w - col_mem_w - col_disk_w).max(110.0);

        // Column Headers
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            sort_header(ui, "PROCESS", col_name_w, false, SortCol::Name, &mut self.sort_col, &mut self.sort_desc, p);
            sort_header(ui, "PID", col_pid_w, true, SortCol::Pid, &mut self.sort_col, &mut self.sort_desc, p);
            sort_header(ui, "CPU", col_cpu_w, true, SortCol::Cpu, &mut self.sort_col, &mut self.sort_desc, p);
            sort_header(ui, "MEMORY", col_mem_w, true, SortCol::Memory, &mut self.sort_col, &mut self.sort_desc, p);
            sort_header(ui, "DISK", col_disk_w, true, SortCol::Disk, &mut self.sort_col, &mut self.sort_desc, p);
        });
        rule(ui, p);

        if self.selected_pid.is_none() {
            if let Some(first) = rows.first() {
                self.selected_pid = Some(first.pid);
            }
        }

        // Context Menu Deferred Action
        enum CtxAction {
            End(u32, String),
            KillTree(u32, String),
            ToggleSuspend(u32, String, bool),
            TogglePin(String),
            OpenFolder(u32),
            CopyPid(u32),
            CopyPath(u32),
            SetPrio(u32, ProcessPriority),
        }
        let mut pending_ctx: Option<CtxAction> = None;

        // Virtualized 60fps Process Table
        let row_h = 28.0_f32;
        let total_ram_mb = (snap.ram_total_gb * 1024.0).max(1024.0);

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

                    // Column X boundaries
                    let x_name = rect.min.x;
                    let x_pid = x_name + col_name_w;
                    let x_cpu = x_pid + col_pid_w;
                    let x_mem = x_cpu + col_cpu_w;
                    let x_disk = x_mem + col_mem_w;

                    // Subtle Heat Shading on CPU & Memory cells (when not selected)
                    if !selected {
                        let cpu_tint = heat_tint((row.cpu_pct / 50.0).min(1.0), p);
                        if cpu_tint != Color32::TRANSPARENT {
                            painter.rect_filled(
                                Rect::from_min_max(Pos2::new(x_cpu, rect.min.y + 1.0), Pos2::new(x_mem, rect.max.y - 1.0)),
                                Rounding::ZERO,
                                cpu_tint,
                            );
                        }
                        let mem_tint = heat_tint(((row.memory_mb / total_ram_mb) * 6.0).min(1.0) as f32, p);
                        if mem_tint != Color32::TRANSPARENT {
                            painter.rect_filled(
                                Rect::from_min_max(Pos2::new(x_mem, rect.min.y + 1.0), Pos2::new(x_disk, rect.max.y - 1.0)),
                                Rounding::ZERO,
                                mem_tint,
                            );
                        }
                    }

                    // Row Selection / Hover Highlight
                    if selected {
                        painter.rect_filled(
                            rect,
                            Rounding::same(p.radius),
                            if p.is_fluent { p.accent_soft } else { p.accent },
                        );
                        if p.is_fluent {
                            painter.rect_filled(
                                Rect::from_min_size(Pos2::new(rect.min.x, rect.min.y + 5.0), Vec2::new(3.0, rect.height() - 10.0)),
                                Rounding::same(1.5),
                                p.accent,
                            );
                        }
                    } else if resp.hovered() {
                        painter.rect_filled(rect, Rounding::same(p.radius), p.hover);
                    }

                    let fg_main = if selected && !p.is_fluent { p.accent_fg } else { p.ink };
                    let fg_sub = if selected && !p.is_fluent {
                        with_alpha(p.accent_fg, 195)
                    } else {
                        p.ink_mid
                    };
                    let fg_dim = if selected && !p.is_fluent {
                        with_alpha(p.accent_fg, 155)
                    } else {
                        p.ink_dim
                    };

                    // Name column (strictly clipped to col_name_w!)
                    let mut disp_name = format!("{}{}", row.prefix, row.name);
                    if row.group_count > 1 {
                        disp_name.push_str(&format!(" ({})", row.group_count));
                    }
                    if row.is_suspended {
                        disp_name.push_str(" [PAUSED]");
                    } else if row.is_pinned {
                        disp_name.push_str(" ●");
                    }
                    let name_clip = Rect::from_min_max(
                        Pos2::new(x_name + 8.0, rect.min.y),
                        Pos2::new(x_pid - 6.0, rect.max.y),
                    );
                    let cy = rect.center().y;
                    painter.with_clip_rect(name_clip).text(
                        Pos2::new(x_name + 8.0, cy),
                        Align2::LEFT_CENTER,
                        disp_name,
                        FontId::proportional(11.5),
                        fg_main,
                    );

                    // Right-aligned tabular numeric columns (razor-sharp vertical alignment!)
                    painter.text(
                        Pos2::new(x_cpu - 8.0, cy),
                        Align2::RIGHT_CENTER,
                        if row.is_group_header { "—".into() } else { row.pid.to_string() },
                        FontId::monospace(10.0),
                        fg_dim,
                    );
                    painter.text(
                        Pos2::new(x_mem - 8.0, cy),
                        Align2::RIGHT_CENTER,
                        format!("{:.1}%", row.cpu_pct),
                        FontId::monospace(10.5),
                        if row.cpu_pct >= 15.0 { fg_main } else { fg_sub },
                    );
                    painter.text(
                        Pos2::new(x_disk - 8.0, cy),
                        Align2::RIGHT_CENTER,
                        format!("{:.1} MB", row.memory_mb),
                        FontId::monospace(10.5),
                        if row.memory_mb >= 500.0 { fg_main } else { fg_sub },
                    );
                    painter.text(
                        Pos2::new(rect.max.x - 8.0, cy),
                        Align2::RIGHT_CENTER,
                        format_rate_kbs(row.disk_kbs),
                        FontId::monospace(10.0),
                        fg_dim,
                    );

                    painter.line_segment(
                        [rect.left_bottom(), rect.right_bottom()],
                        Stroke::new(0.7_f32, with_alpha(p.hairline, 110)),
                    );

                    if resp.clicked() {
                        if row.is_group_header {
                            if !self.expanded_groups.remove(&row.name) {
                                self.expanded_groups.insert(row.name.clone());
                            }
                        }
                        self.selected_pid = Some(row.pid);
                        self.armed_kill_pid = None;
                    }

                    // Right-Click Pro Context Menu!
                    let r_pid = row.pid;
                    let r_name = row.name.clone();
                    let r_susp = row.is_suspended;
                    let r_pin = row.is_pinned;
                    resp.context_menu(|ui| {
                        ui.set_min_width(170.0);
                        if ui.button(if r_susp { "Resume process" } else { "Suspend process" }).clicked() {
                            pending_ctx = Some(CtxAction::ToggleSuspend(r_pid, r_name.clone(), r_susp));
                            ui.close_menu();
                        }
                        if ui.button(if r_pin { "Unpin process" } else { "Pin process to top" }).clicked() {
                            pending_ctx = Some(CtxAction::TogglePin(r_name.clone()));
                            ui.close_menu();
                        }
                        ui.menu_button("Set priority", |ui| {
                            for &pr in ProcessPriority::all() {
                                if ui.button(pr.label()).clicked() {
                                    pending_ctx = Some(CtxAction::SetPrio(r_pid, pr));
                                    ui.close_menu();
                                }
                            }
                        });
                        ui.separator();
                        if ui.button("Open file location").clicked() {
                            pending_ctx = Some(CtxAction::OpenFolder(r_pid));
                            ui.close_menu();
                        }
                        if ui.button("Copy PID").clicked() {
                            pending_ctx = Some(CtxAction::CopyPid(r_pid));
                            ui.close_menu();
                        }
                        if ui.button("Copy executable path").clicked() {
                            pending_ctx = Some(CtxAction::CopyPath(r_pid));
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("End task").clicked() {
                            pending_ctx = Some(CtxAction::End(r_pid, r_name.clone()));
                            ui.close_menu();
                        }
                        if ui.button("Kill process tree").clicked() {
                            pending_ctx = Some(CtxAction::KillTree(r_pid, r_name.clone()));
                            ui.close_menu();
                        }
                    });
                }
            });

        // Execute any deferred context-menu action cleanly
        if let Some(act) = pending_ctx {
            match act {
                CtxAction::End(pid, nm) => self.execute_end_task(pid, &nm),
                CtxAction::KillTree(pid, nm) => self.execute_kill_tree(pid, &nm, &snap.processes),
                CtxAction::ToggleSuspend(pid, nm, s) => self.toggle_suspend(pid, &nm, s),
                CtxAction::TogglePin(nm) => self.toggle_pin(&nm),
                CtxAction::OpenFolder(pid) => {
                    if let Some(pr) = snap.processes.iter().find(|x| x.pid == pid) {
                        if let Err(e) = open_file_location(&pr.exe_path) {
                            self.notify(e);
                        }
                    }
                }
                CtxAction::CopyPid(pid) => {
                    ctx.copy_text(pid.to_string());
                    self.notify(format!("COPIED PID {}", pid));
                }
                CtxAction::CopyPath(pid) => {
                    if let Some(pr) = snap.processes.iter().find(|x| x.pid == pid) {
                        ctx.copy_text(pr.exe_path.clone());
                        self.notify("COPIED PATH");
                    }
                }
                CtxAction::SetPrio(pid, pr) => match set_process_priority(pid, pr) {
                    Ok(_) => {
                        self.invalidate_extra_cache();
                        self.notify(format!("PRIORITY  ·  PID {} → {}", pid, pr.label()));
                    }
                    Err(e) => self.notify(e),
                },
            }
        }
    }

    fn render_process_inspector(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        snap: &MonitorSnapshot,
        p: &Palette,
    ) {
        let Some(pid) = self.selected_pid else {
            ui.label(RichText::new("Select a process to inspect").size(12.0).color(p.ink_dim));
            return;
        };
        let Some(proc_) = snap.processes.iter().find(|pr| pr.pid == pid).cloned() else {
            ui.label(RichText::new(format!("PID {} exited", pid)).monospace().size(11.0).color(p.ink_dim));
            return;
        };

        let is_pinned = self.store.pinned_names.contains(&proc_.name.to_lowercase());
        let is_suspended = self
            .shared
            .lock()
            .ok()
            .and_then(|s| s.suspended_pids.get(&pid).copied())
            .unwrap_or(false);
        let extra = self.get_cached_extra(pid);

        // Header + Control Card
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let arch = match extra.is_wow64_x86 {
                        Some(true) => "x86",
                        Some(false) => "x64",
                        None => "—",
                    };
                    ui.label(
                        RichText::new(format!(
                            "PID {}  ·  {}  ·  {}",
                            proc_.pid,
                            arch,
                            if is_suspended { "SUSPENDED" } else { &proc_.status }
                        ))
                        .monospace()
                        .size(9.5)
                        .color(p.ink_dim),
                    );
                    ui.label(RichText::new(&proc_.name).size(18.5).strong().color(p.ink));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_btn(ui, if is_pinned { "PINNED ●" } else { "+ PIN" }, is_pinned, p) {
                        self.toggle_pin(&proc_.name);
                    }
                });
            });

            ui.add_space(10.0);

            ui.horizontal_wrapped(|ui| {
                let susp_lbl = if is_suspended { "RESUME" } else { "SUSPEND" };
                if action_btn(ui, susp_lbl, is_suspended, p) {
                    self.toggle_suspend(pid, &proc_.name, is_suspended);
                }
                if action_btn(ui, "FOLDER", false, p) {
                    if let Err(e) = open_file_location(&proc_.exe_path) {
                        self.notify(e);
                    }
                }
                let armed_single = self.armed_kill_pid.map(|(ap, tr, _)| ap == pid && !tr).unwrap_or(false);
                if danger_btn(ui, if armed_single { "CONFIRM END" } else { "END TASK" }, armed_single, p) {
                    if !self.store.settings.confirm_before_kill || armed_single {
                        self.armed_kill_pid = None;
                        self.execute_end_task(pid, &proc_.name);
                    } else {
                        self.armed_kill_pid = Some((pid, false, Instant::now()));
                    }
                }
                let armed_tree = self.armed_kill_pid.map(|(ap, tr, _)| ap == pid && tr).unwrap_or(false);
                if danger_btn(ui, if armed_tree { "CONFIRM TREE" } else { "KILL TREE" }, armed_tree, p) {
                    if !self.store.settings.confirm_before_kill || armed_tree {
                        self.armed_kill_pid = None;
                        self.execute_kill_tree(pid, &proc_.name, &snap.processes);
                    } else {
                        self.armed_kill_pid = Some((pid, true, Instant::now()));
                    }
                }
            });
        });

        ui.add_space(12.0);

        // Per-Process Live Sparklines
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
            draw_mini_sparkline(ui, "CPU", &format!("{:.1}%", proc_.cpu_pct), &cpu_vals, 100.0, p);
            ui.add_space(8.0);
            draw_mini_sparkline(ui, "MEMORY", &format!("{:.1} MB", proc_.memory_mb), &mem_vals, max_mem_v * 1.15, p);
        });

        ui.add_space(12.0);

        // Priority & CPU Affinity Controls
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                section_heading(ui, "01 / PRIORITY & AFFINITY", "Priority & CPU affinity", p);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if extra.affinity_mask.is_some()
                        && typo_switch(
                            ui,
                            if self.show_affinity_panel { "CORES ▾" } else { "CORES ▸" },
                            self.show_affinity_panel,
                            p,
                        )
                    {
                        self.show_affinity_panel = !self.show_affinity_panel;
                    }
                });
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for &prio in ProcessPriority::all() {
                    let active = extra.priority == Some(prio);
                    if action_btn(ui, prio.label(), active, p) && !active {
                        match set_process_priority(pid, prio) {
                            Ok(_) => {
                                self.invalidate_extra_cache();
                                self.notify(format!("PRIORITY  ·  PID {} → {}", pid, prio.label()));
                            }
                            Err(e) => self.notify(e),
                        }
                    }
                }
            });

            if self.show_affinity_panel {
                if let (Some(pmask), Some(smask)) = (extra.affinity_mask, extra.system_affinity_mask) {
                    ui.add_space(8.0);
                    rule(ui, p);
                    ui.add_space(6.0);
                    let max_cores = snap.logical_cores.min(usize::BITS as usize);
                    ui.horizontal_wrapped(|ui| {
                        for c in 0..max_cores {
                            let bit = 1usize << c;
                            if (smask & bit) == 0 {
                                continue;
                            }
                            let enabled = (pmask & bit) != 0;
                            if action_btn(ui, &format!("C{:02}", c), enabled, p) {
                                let new_mask = if enabled { pmask & !bit } else { pmask | bit };
                                match set_process_affinity(pid, new_mask) {
                                    Ok(_) => {
                                        self.invalidate_extra_cache();
                                        self.notify(format!("AFFINITY UPDATED (PID {})", pid));
                                    }
                                    Err(e) => self.notify(e),
                                }
                            }
                        }
                    });
                }
            }
        });

        ui.add_space(12.0);

        // Detailed Spec Sheet
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_heading(ui, "02 / DETAILS", "Process details", p);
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
            if let Some(hc) = extra.handle_count {
                catalog_row(ui, "HANDLES", &hc.to_string(), false, p);
            }
            catalog_row(
                ui,
                "MEMORY",
                &format!("{:.1} MB  (VIRT {:.0} MB)", proc_.memory_mb, proc_.virtual_mb),
                false,
                p,
            );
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
        });
    }

    // -----------------------------------------------------------------------
    // TAB 2: PERFORMANCE
    // -----------------------------------------------------------------------
    fn render_performance_stage(
        &mut self,
        ui: &mut egui::Ui,
        snap: &MonitorSnapshot,
        history: &std::collections::VecDeque<crate::monitor::SystemHistoryPoint>,
        core_history: &[std::collections::VecDeque<f32>],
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
                ui.label(RichText::new(&snap.host_name).size(20.0).strong().color(p.ink));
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

        ui.add_space(10.0);

        let mode = self.store.settings.perf_mode;
        let plate_h = (ui.available_height() - 40.0).max(280.0);
        let inter = draw_perf_plate(
            ui,
            snap,
            history,
            core_history,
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
                ui.add_space(6.0);
            }
        });
    }

    fn render_performance_inspector(&self, ui: &mut egui::Ui, snap: &MonitorSnapshot, p: &Palette) {
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_heading(ui, "01 / HARDWARE", "Hardware telemetry", p);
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
                    "GPU LOAD",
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
        });

        ui.add_space(12.0);

        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_heading(ui, "02 / ADAPTERS", "Network adapters", p);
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
        });
    }

    // -----------------------------------------------------------------------
    // TAB 3: NETWORK (Proportional Clipped Columns + State Filters)
    // -----------------------------------------------------------------------
    fn render_network_left(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        snap: &MonitorSnapshot,
        p: &Palette,
    ) {
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.net_query)
                    .font(FontId::monospace(11.0))
                    .desired_width((ui.available_width() - 220.0).max(140.0))
                    .hint_text("Filter port, address, process..."),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (lbl, nf) in [
                    ("ESTAB", NetStateFilter::Established),
                    ("LISTEN", NetStateFilter::Listening),
                    ("ALL", NetStateFilter::All),
                ] {
                    if typo_switch(ui, lbl, self.net_filter == nf, p) {
                        self.net_filter = nf;
                    }
                }
            });
        });

        ui.add_space(8.0);
        rule(ui, p);

        let w = ui.available_width();
        let c_proto = 44.0_f32;
        let c_state = 88.0_f32;
        let c_proc = (w * 0.22).clamp(100.0, 165.0);
        let c_addr = ((w - c_proto - c_state - c_proc) * 0.5).max(90.0);

        // Column header row
        let (hrect, _) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::hover());
        let hp = ui.painter_at(hrect);
        let hcy = hrect.center().y;
        hp.text(Pos2::new(hrect.min.x + 6.0, hcy), Align2::LEFT_CENTER, "PROTO", FontId::monospace(9.0), p.ink_dim);
        hp.text(Pos2::new(hrect.min.x + c_proto, hcy), Align2::LEFT_CENTER, "LOCAL", FontId::monospace(9.0), p.ink_dim);
        hp.text(Pos2::new(hrect.min.x + c_proto + c_addr, hcy), Align2::LEFT_CENTER, "REMOTE", FontId::monospace(9.0), p.ink_dim);
        hp.text(Pos2::new(hrect.min.x + c_proto + c_addr * 2.0, hcy), Align2::LEFT_CENTER, "STATE", FontId::monospace(9.0), p.ink_dim);
        hp.text(Pos2::new(hrect.max.x - 6.0, hcy), Align2::RIGHT_CENTER, "PROCESS", FontId::monospace(9.0), p.ink_dim);
        rule(ui, p);

        let q = self.net_query.trim().to_lowercase();
        let filtered: Vec<_> = snap
            .sockets
            .iter()
            .filter(|s| {
                let st_ok = match self.net_filter {
                    NetStateFilter::All => true,
                    NetStateFilter::Listening => s.state == "LISTENING" || s.state == "UDP",
                    NetStateFilter::Established => s.state == "ESTABLISHED",
                };
                if !st_ok {
                    return false;
                }
                q.is_empty()
                    || s.local.to_lowercase().contains(&q)
                    || s.remote.to_lowercase().contains(&q)
                    || s.proc_name.to_lowercase().contains(&q)
                    || s.state.to_lowercase().contains(&q)
            })
            .collect();

        let row_h = 26.0_f32;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, row_h, filtered.len(), |ui, range| {
                for idx in range {
                    let s = filtered[idx];
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::click());
                    if resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        ui.painter().rect_filled(rect, Rounding::same(p.radius), p.hover);
                    }
                    let pt = ui.painter_at(rect);
                    let cy = rect.center().y;
                    let x0 = rect.min.x;
                    let x1 = x0 + c_proto;
                    let x2 = x1 + c_addr;
                    let x3 = x2 + c_addr;
                    let x4 = x3 + c_state;

                    pt.text(Pos2::new(x0 + 6.0, cy), Align2::LEFT_CENTER, &s.proto, FontId::monospace(9.5), p.ink_dim);
                    pt.with_clip_rect(Rect::from_min_max(Pos2::new(x1, rect.min.y), Pos2::new(x2 - 6.0, rect.max.y)))
                        .text(Pos2::new(x1, cy), Align2::LEFT_CENTER, &s.local, FontId::monospace(10.0), p.ink);
                    pt.with_clip_rect(Rect::from_min_max(Pos2::new(x2, rect.min.y), Pos2::new(x3 - 6.0, rect.max.y)))
                        .text(Pos2::new(x2, cy), Align2::LEFT_CENTER, &s.remote, FontId::monospace(10.0), p.ink_mid);
                    pt.text(Pos2::new(x3, cy), Align2::LEFT_CENTER, &s.state, FontId::monospace(9.0), p.ink_dim);
                    pt.with_clip_rect(Rect::from_min_max(Pos2::new(x4, rect.min.y), Pos2::new(rect.max.x - 6.0, rect.max.y)))
                        .text(Pos2::new(rect.max.x - 6.0, cy), Align2::RIGHT_CENTER, &s.proc_name, FontId::proportional(11.0), p.ink);
                    pt.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(0.7_f32, with_alpha(p.hairline, 110)));

                    if resp.clicked() {
                        self.selected_pid = Some(s.pid);
                        self.tab = ActiveTab::Processes;
                        self.notify(format!("INSPECTING {} (PID {})", s.proc_name, s.pid));
                    }
                    let local_cp = s.local.clone();
                    resp.context_menu(|ui| {
                        if ui.button("Copy local endpoint").clicked() {
                            ctx.copy_text(local_cp.clone());
                            ui.close_menu();
                        }
                    });
                }
            });
    }

    fn render_network_inspector(&self, ui: &mut egui::Ui, snap: &MonitorSnapshot, p: &Palette) {
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_heading(ui, "01 / THROUGHPUT", "Live throughput", p);
            ui.add_space(6.0);
            rule(ui, p);
            catalog_row(ui, "DOWNLOAD", &format_rate_kbs(snap.net_rx_kbs), false, p);
            catalog_row(ui, "UPLOAD", &format_rate_kbs(snap.net_tx_kbs), false, p);
            catalog_row(ui, "SOCKETS", &snap.sockets.len().to_string(), false, p);
        });

        ui.add_space(12.0);

        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_heading(ui, "02 / ADAPTERS", "Adapter totals", p);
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
        });
    }

    // -----------------------------------------------------------------------
    // TAB 4: STARTUP APPS (Proper Multi-Column Table — Zero Truncation!)
    // -----------------------------------------------------------------------
    fn render_startup_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        ui.horizontal(|ui| {
            section_heading(ui, "STARTUP", "Windows startup apps", p);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(
                    TextEdit::singleline(&mut self.startup_query)
                        .font(FontId::monospace(11.0))
                        .desired_width(260.0)
                        .hint_text("Filter startup programs..."),
                );
            });
        });
        ui.add_space(10.0);
        rule(ui, p);

        let w = ui.available_width();
        let c_name = 220.0_f32;
        let c_src = 104.0_f32;
        let c_act = 136.0_f32;
        let c_cmd = (w - c_name - c_src - c_act).max(160.0);

        // Header
        let (hrect, _) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::hover());
        let hp = ui.painter_at(hrect);
        let hcy = hrect.center().y;
        hp.text(Pos2::new(hrect.min.x + 8.0, hcy), Align2::LEFT_CENTER, "NAME", FontId::monospace(9.0), p.ink_dim);
        hp.text(Pos2::new(hrect.min.x + c_name, hcy), Align2::LEFT_CENTER, "SOURCE", FontId::monospace(9.0), p.ink_dim);
        hp.text(Pos2::new(hrect.min.x + c_name + c_src, hcy), Align2::LEFT_CENTER, "COMMAND", FontId::monospace(9.0), p.ink_dim);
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
                    ui.horizontal(|ui| {
                        ui.set_min_height(32.0);
                        ui.add_sized(
                            [c_name - 8.0, 26.0],
                            egui::Label::new(RichText::new(&ent.name).size(12.0).color(p.ink)).truncate(),
                        );
                        ui.add_sized(
                            [c_src - 8.0, 26.0],
                            egui::Label::new(RichText::new(&ent.source).monospace().size(9.5).color(p.ink_dim)).truncate(),
                        );
                        ui.add_sized(
                            [c_cmd - 10.0, 26.0],
                            egui::Label::new(RichText::new(&cmd_disp).monospace().size(10.5).color(p.ink_mid)).truncate(),
                        );
                        if action_btn(ui, "COPY", false, p) {
                            ctx.copy_text(ent.command.clone());
                            self.notify(format!("COPIED  ·  {}", ent.name));
                        }
                        if action_btn(ui, "DIR", false, p) {
                            if let Err(e) = open_file_location(&ent.command) {
                                self.notify(e);
                            }
                        }
                    });
                    rule(ui, p);
                }
            });
    }

    // -----------------------------------------------------------------------
    // TAB 5: ALERTS
    // -----------------------------------------------------------------------
    fn render_alerts_view(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal(|ui| {
            section_heading(
                ui,
                &format!("ALERTS  ·  CPU >= {:.0}%  ·  RAM >= {:.0}%", self.store.settings.cpu_alert_pct, self.store.settings.ram_alert_pct),
                "Resource guard & action log",
                p,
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
            ui.add_space(36.0);
            ui.label(
                RichText::new("No alerts recorded yet. Resource spikes and process actions appear here.")
                    .size(12.0)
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
    // SETTINGS MODAL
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
                                if !p.is_fluent {
                                    ui.label(RichText::new("TASKSCOPE // PREFERENCES").monospace().size(9.5).color(p.ink_dim));
                                }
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

                        section_heading(ui, "01 / APPEARANCE", "Theme & typography", p);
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

                        section_heading(ui, "02 / SAMPLING & SAFETY", "Sampling & safety", p);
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

                        section_heading(ui, "03 / RESOURCE GUARD", "Resource alerts", p);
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

fn section_heading(ui: &mut egui::Ui, mono_text: &str, fluent_text: &str, p: &Palette) {
    if p.is_fluent {
        ui.label(RichText::new(fluent_text).size(13.0).strong().color(p.ink));
    } else {
        ui.label(RichText::new(mono_text).monospace().size(9.5).color(p.ink_dim));
    }
}

fn kpi_metric(ui: &mut egui::Ui, width: f32, label: &str, value: &str, ratio: f32, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 54.0), Sense::hover());
    let pt = ui.painter_at(rect);
    let fill = if p.is_fluent { p.card } else { p.surface };
    let rad = Rounding::same(if p.is_fluent { p.card_radius } else { p.radius });
    pt.rect(rect, rad, fill, Stroke::new(1.0_f32, p.hairline));

    pt.text(
        Pos2::new(rect.min.x + 12.0, rect.min.y + 16.0),
        Align2::LEFT_CENTER,
        label,
        if p.is_fluent { FontId::proportional(10.5) } else { FontId::monospace(9.0) },
        p.ink_dim,
    );
    pt.text(
        Pos2::new(rect.max.x - 12.0, rect.min.y + 18.0),
        Align2::RIGHT_CENTER,
        value,
        FontId::monospace(13.0),
        p.ink,
    );

    let bar = Rect::from_min_max(
        Pos2::new(rect.min.x + 12.0, rect.max.y - 12.0),
        Pos2::new(rect.max.x - 12.0, rect.max.y - 8.5),
    );
    pt.rect_filled(bar, Rounding::same(p.radius), p.hairline);
    pt.rect_filled(
        Rect::from_min_size(bar.min, Vec2::new(bar.width() * ratio.clamp(0.0, 1.0), bar.height())),
        Rounding::same(p.radius),
        p.accent,
    );
}

fn sort_header(
    ui: &mut egui::Ui,
    label: &str,
    width: f32,
    right_align: bool,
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
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let (pos, align) = if right_align {
        (Pos2::new(rect.max.x - 8.0, rect.center().y), Align2::RIGHT_CENTER)
    } else {
        (Pos2::new(rect.min.x + 8.0, rect.center().y), Align2::LEFT_CENTER)
    };
    ui.painter_at(rect).text(
        pos,
        align,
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
