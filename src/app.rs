use crate::chassis::{draw_chassis_stage, ChassisContext, ChassisPart};
use crate::devices::{
    flush_dns_cache, open_device_manager, open_os_settings_for_category, play_audio_test_tone,
    poll_xinput_gamepads, rumble_xinput_gamepad, run_ping_test, trigger_device_scan,
    DeviceCategory, DeviceEntry, DeviceInventoryShared, MonitorDisplayInfo,
};
use crate::freeze::{
    format_freeze_report, scan_driver_event_logs, spawn_freeze_watcher, FreezeEvent, FreezeShared,
};
use crate::monitor::{
    find_file_lockers, format_duration, format_rate_kbs, get_window_control_state,
    inspect_window_under_cursor, is_left_mouse_down, is_picker_cancel_down, is_window_alive,
    kill_process_tree, kill_single_process, mask_path, open_file_location, query_process_extra,
    query_wake_locks, refresh_startup_entries, relaunch_as_admin, reset_window_control,
    resume_process, run_new_task, set_process_affinity, set_process_priority, set_startup_enabled,
    set_window_borderless, set_window_click_through, set_window_opacity, set_window_topmost,
    spawn_monitor_worker, suspend_process, trim_process_working_set, FileLockerInfo, LifecycleKind,
    MonitorShared, MonitorSnapshot, PickedWindowInfo, ProcessEntry, ProcessExtraDetails,
    ProcessPriority, SystemHistoryPoint, WakeLockReport,
};
use crate::store::{ChassisFormFactor, Language, PerfVizMode, PersistedStore, RefreshRate};
use crate::theme::{
    action_btn, adaptive_section_frame, apply_fonts, apply_theme, catalog_row, compact_btn,
    danger_btn, draw_nav_icon, heat_tint, paint_stage_backdrop, rule, toggle_btn, typo_switch,
    with_alpha, FontPreset, Palette, ThemeKind,
};
use crate::updater::{
    check_for_updates, download_and_install, open_releases_page, open_url, UpdateStatus,
    UpdaterShared, CURRENT_VERSION,
};
use crate::visuals::{draw_mini_sparkline, draw_perf_plate, generate_perf_svg};
use egui::{
    Align, Align2, Color32, FontId, Key, Layout, Pos2, Rect, RichText, Rounding, ScrollArea, Sense,
    Stroke, TextEdit, Vec2, ViewportCommand, WindowLevel,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Processes,
    Performance,
    Hardware,
    Devices,
    Startup,
    Diagnostics,
    Alerts,
}

impl ActiveTab {
    fn label(&self, ja: bool, fluent: bool) -> &'static str {
        if ja {
            match self {
                Self::Processes => "プロセス",
                Self::Performance => "パフォーマンス",
                Self::Hardware => "ハードウェア",
                Self::Devices => "機器・アダプタ",
                Self::Startup => "スタートアップ",
                Self::Diagnostics => "診断",
                Self::Alerts => "アラート",
            }
        } else if fluent {
            match self {
                Self::Processes => "Processes",
                Self::Performance => "Performance",
                Self::Hardware => "Hardware",
                Self::Devices => "Devices",
                Self::Startup => "Startup apps",
                Self::Diagnostics => "Diagnostics",
                Self::Alerts => "Alerts",
            }
        } else {
            match self {
                Self::Processes => "PROCESSES",
                Self::Performance => "PERFORMANCE",
                Self::Hardware => "HARDWARE",
                Self::Devices => "DEVICES",
                Self::Startup => "STARTUP",
                Self::Diagnostics => "DIAGNOSTICS",
                Self::Alerts => "ALERTS",
            }
        }
    }

    fn icon_index(&self) -> usize {
        match self {
            Self::Processes => 0,
            Self::Performance => 1,
            Self::Hardware => 6,
            Self::Devices => 7,
            Self::Startup => 3,
            Self::Diagnostics => 4,
            Self::Alerts => 5,
        }
    }

    fn all() -> &'static [ActiveTab] {
        &[
            Self::Processes,
            Self::Performance,
            Self::Hardware,
            Self::Devices,
            Self::Startup,
            Self::Diagnostics,
            Self::Alerts,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiagSubTab {
    Freeze,
    SpikeReplay,
    Lifecycle,
    Focus,
    Clipboard,
    WakeLocks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpikeMetric {
    Cpu,
    Memory,
    Disk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LifecycleFilter {
    All,
    Brief,
    Spawn,
    Exit,
}

#[derive(Debug, Clone)]
struct ModifiedWindowEntry {
    hwnd: isize,
    proc_name: String,
    title: String,
    orig_style: i32,
    orig_ex_style: i32,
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
    ActiveGpu,
    HighMem,
    Pinned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortCol {
    Name,
    Pid,
    Cpu,
    Gpu,
    Memory,
    Disk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NetStateFilter {
    All,
    Listening,
    Established,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartupFilter {
    All,
    Enabled,
    Disabled,
}

#[derive(Debug, Clone)]
enum PickerStatus {
    Idle,
    Countdown {
        remaining_ms: u64,
        delay_secs: u64,
    },
    WaitingForClick {
        preview: Option<PickedWindowInfo>,
    },
    Captured(PickedWindowInfo),
    Cancelled,
}

struct PickerRuntime {
    generation: u64,
    status: PickerStatus,
    just_captured: bool,
}

struct DisplayRow {
    pid: u32,
    name: String,
    group_key: String,
    depth: usize,
    ancestor_continues: Vec<bool>,
    is_last_sibling: bool,
    has_children: bool,
    is_expanded: bool,
    child_count: usize,
    cpu_pct: f32,
    gpu_pct: f32,
    memory_mb: f64,
    disk_kbs: f64,
    is_pinned: bool,
    is_suspended: bool,
    is_group_header: bool,
    is_group_child: bool,
}

pub struct TaskscopeApp {
    store: PersistedStore,
    shared: Arc<Mutex<MonitorShared>>,
    freeze: Arc<Mutex<FreezeShared>>,
    updater: Arc<Mutex<UpdaterShared>>,
    tab: ActiveTab,
    settings_open: bool,
    update_modal_open: bool,

    // Run New Task modal (Ctrl+N)
    run_dialog_open: bool,
    run_cmd_input: String,
    focus_run_input: bool,

    // File Lock Finder modal (Ctrl+L / Drag & Drop)
    lock_finder_open: bool,
    lock_path_input: String,
    lock_results: Option<Result<Vec<FileLockerInfo>, String>>,
    focus_lock_input: bool,

    // Window Picker & Control modal (Ctrl+Shift+W)
    picker_open: bool,
    picker_delay_secs: u64,
    picker_runtime: Arc<Mutex<PickerRuntime>>,
    modified_windows: HashMap<isize, ModifiedWindowEntry>,

    // Diagnostics & Performance state
    diag_tab: DiagSubTab,
    selected_freeze_id: Option<u64>,
    selected_chassis_part: Option<ChassisPart>,
    spike_metric: SpikeMetric,
    selected_spike_idx: Option<usize>,
    lifecycle_filter: LifecycleFilter,
    diag_query: String,
    wake_report: Option<WakeLockReport>,

    // Process state
    proc_view: ProcViewMode,
    proc_filter: ProcFilter,
    sort_col: SortCol,
    sort_desc: bool,
    search_query: String,
    focus_search_requested: bool,
    selected_pid: Option<u32>,
    expanded_groups: HashSet<String>,
    collapsed_tree_pids: HashSet<u32>,
    armed_kill_pid: Option<(u32, bool, Instant)>,

    // Lazy extra Windows process details
    cached_extra: Option<(u32, ProcessExtraDetails, Instant)>,
    show_affinity_panel: bool,

    // Network, Devices & Startup state
    device_inv: Arc<Mutex<DeviceInventoryShared>>,
    device_cat: DeviceCategory,
    device_query: String,
    selected_device_id: Option<String>,
    ping_host_input: String,
    mouse_poll_times: VecDeque<Instant>,
    mouse_poll_hz: f32,
    mouse_last_pos: Option<Pos2>,
    last_key_pressed: String,
    net_query: String,
    net_filter: NetStateFilter,
    startup_query: String,
    startup_filter: StartupFilter,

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
        let freeze = spawn_freeze_watcher(
            shared.clone(),
            cc.egui_ctx.clone(),
            store.settings.freeze_threshold_ms,
        );
        let updater = UpdaterShared::new();
        if store.settings.auto_check_updates {
            check_for_updates(updater.clone(), cc.egui_ctx.clone(), true);
        }
        let device_inv = Arc::new(Mutex::new(DeviceInventoryShared::default()));
        trigger_device_scan(device_inv.clone(), cc.egui_ctx.clone());

        Self {
            store,
            shared,
            freeze,
            updater,
            tab: ActiveTab::Processes,
            settings_open: false,
            update_modal_open: false,
            run_dialog_open: false,
            run_cmd_input: String::new(),
            focus_run_input: false,
            lock_finder_open: false,
            lock_path_input: String::new(),
            lock_results: None,
            focus_lock_input: false,
            picker_open: false,
            picker_delay_secs: 3,
            picker_runtime: Arc::new(Mutex::new(PickerRuntime {
                generation: 0,
                status: PickerStatus::Idle,
                just_captured: false,
            })),
            modified_windows: HashMap::new(),
            diag_tab: DiagSubTab::Freeze,
            selected_freeze_id: None,
            selected_chassis_part: None,
            spike_metric: SpikeMetric::Cpu,
            selected_spike_idx: None,
            lifecycle_filter: LifecycleFilter::All,
            diag_query: String::new(),
            wake_report: None,
            proc_view: ProcViewMode::Flat,
            proc_filter: ProcFilter::All,
            sort_col: SortCol::Cpu,
            sort_desc: true,
            search_query: String::new(),
            focus_search_requested: false,
            selected_pid: None,
            expanded_groups: HashSet::new(),
            collapsed_tree_pids: HashSet::new(),
            armed_kill_pid: None,
            cached_extra: None,
            show_affinity_panel: false,
            device_inv,
            device_cat: DeviceCategory::All,
            device_query: String::new(),
            selected_device_id: None,
            ping_host_input: "1.1.1.1".into(),
            mouse_poll_times: VecDeque::with_capacity(64),
            mouse_poll_hz: 0.0,
            mouse_last_pos: None,
            last_key_pressed: String::new(),
            net_query: String::new(),
            net_filter: NetStateFilter::All,
            startup_query: String::new(),
            startup_filter: StartupFilter::All,
            hover_telemetry: None,
            toast: None,
        }
    }

    fn open_window_control_direct(&mut self, info: PickedWindowInfo) {
        if let Ok(mut rt) = self.picker_runtime.lock() {
            rt.generation = rt.generation.wrapping_add(1);
            rt.just_captured = false;
            rt.status = PickerStatus::Captured(info);
        }
        self.picker_open = true;
        self.settings_open = false;
        self.run_dialog_open = false;
        self.lock_finder_open = false;
    }

    fn ensure_window_backup(&mut self, info: &PickedWindowInfo) {
        if !self.modified_windows.contains_key(&info.hwnd) {
            if let Some(st) = get_window_control_state(info.hwnd) {
                self.modified_windows.insert(
                    info.hwnd,
                    ModifiedWindowEntry {
                        hwnd: info.hwnd,
                        proc_name: info.proc_name.clone(),
                        title: if info.window_title.is_empty() {
                            info.proc_name.clone()
                        } else {
                            info.window_title.clone()
                        },
                        orig_style: st.orig_style,
                        orig_ex_style: st.orig_ex_style,
                    },
                );
            }
        }
    }

    fn cancel_window_picker(&mut self) {
        if let Ok(mut rt) = self.picker_runtime.lock() {
            rt.generation = rt.generation.wrapping_add(1);
            rt.status = PickerStatus::Idle;
            rt.just_captured = false;
        }
        self.picker_open = false;
    }

    fn start_window_picker(&mut self, ctx: &egui::Context, delay_secs: u64) {
        self.picker_delay_secs = delay_secs;
        self.picker_open = true;
        self.settings_open = false;
        self.run_dialog_open = false;
        self.lock_finder_open = false;

        let gen = {
            let mut rt = self.picker_runtime.lock().unwrap();
            rt.generation = rt.generation.wrapping_add(1);
            rt.just_captured = false;
            rt.status = if delay_secs > 0 {
                PickerStatus::Countdown {
                    remaining_ms: delay_secs * 1000,
                    delay_secs,
                }
            } else {
                PickerStatus::WaitingForClick { preview: None }
            };
            rt.generation
        };

        let runtime = Arc::clone(&self.picker_runtime);
        let repaint_ctx = ctx.clone();

        std::thread::spawn(move || {
            let start = Instant::now();
            let total_ms = delay_secs * 1000;

            // Phase 1: Countdown (lets user switch to target window or minimize Taskscope!)
            if total_ms > 0 {
                loop {
                    let elapsed = start.elapsed().as_millis() as u64;
                    if is_picker_cancel_down() {
                        if let Ok(mut rt) = runtime.lock() {
                            if rt.generation == gen {
                                rt.status = PickerStatus::Cancelled;
                            }
                        }
                        repaint_ctx.request_repaint();
                        return;
                    }
                    if elapsed >= total_ms {
                        break;
                    }
                    let rem = total_ms - elapsed;
                    {
                        let Ok(mut rt) = runtime.lock() else {
                            return;
                        };
                        if rt.generation != gen {
                            return;
                        }
                        rt.status = PickerStatus::Countdown {
                            remaining_ms: rem,
                            delay_secs,
                        };
                    }
                    repaint_ctx.request_repaint();
                    std::thread::sleep(Duration::from_millis(30));
                }
            }

            // Wait until mouse button is released if already held down
            while is_left_mouse_down() {
                if let Ok(rt) = runtime.lock() {
                    if rt.generation != gen {
                        return;
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }

            // Phase 2: Wait for next left click anywhere on Windows
            loop {
                {
                    let Ok(rt) = runtime.lock() else {
                        return;
                    };
                    if rt.generation != gen {
                        return;
                    }
                }

                if is_picker_cancel_down() {
                    if let Ok(mut rt) = runtime.lock() {
                        if rt.generation == gen {
                            rt.status = PickerStatus::Cancelled;
                        }
                    }
                    repaint_ctx.request_repaint();
                    return;
                }

                let under = inspect_window_under_cursor();
                if is_left_mouse_down() {
                    if let Some(info) = under {
                        if let Ok(mut rt) = runtime.lock() {
                            if rt.generation == gen {
                                rt.status = PickerStatus::Captured(info);
                                rt.just_captured = true;
                            }
                        }
                        repaint_ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                        repaint_ctx.send_viewport_cmd(ViewportCommand::Focus);
                        repaint_ctx.request_repaint();
                        return;
                    }
                } else {
                    if let Ok(mut rt) = runtime.lock() {
                        if rt.generation == gen {
                            rt.status = PickerStatus::WaitingForClick { preview: under };
                        }
                    }
                    repaint_ctx.request_repaint();
                }

                std::thread::sleep(Duration::from_millis(25));
            }
        });
    }

    fn run_lock_scan(&mut self) {
        let target = self.lock_path_input.trim().to_string();
        if target.is_empty() {
            self.lock_results = Some(Err(if self.ja() {
                "ファイルまたはフォルダを選択してください".into()
            } else {
                "Select a file or folder first".into()
            }));
            return;
        }
        self.lock_results = Some(find_file_lockers(&target));
    }

    fn ja(&self) -> bool {
        self.store.settings.language.is_ja()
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
        let ja = self.ja();
        let next = if self.store.settings.refresh_rate == RefreshRate::Paused {
            RefreshRate::Sec1
        } else {
            RefreshRate::Paused
        };
        self.store.settings.refresh_rate = next;
        self.store.save();
        self.sync_worker_settings();
        self.notify(if next == RefreshRate::Paused {
            if ja { "更新を一時停止しました" } else { "SAMPLING PAUSED" }
        } else if ja {
            "更新を再開しました (1秒)"
        } else {
            "SAMPLING RESUMED (1s)"
        });
    }

    fn execute_end_task(&mut self, pid: u32, name: &str) {
        let ja = self.ja();
        match kill_single_process(pid) {
            Ok(_) => {
                if let Ok(mut st) = self.shared.lock() {
                    st.push_alert(if ja { "終了" } else { "KILLED" }, format!("{} [PID {}]", name, pid));
                    st.force_refresh = true;
                }
                self.notify(if ja {
                    format!("終了しました · {} ({})", name, pid)
                } else {
                    format!("TERMINATED · {} ({})", name, pid)
                });
            }
            Err(e) => self.notify(e),
        }
    }

    fn execute_kill_tree(&mut self, pid: u32, name: &str, all_procs: &[ProcessEntry]) {
        let ja = self.ja();
        match kill_process_tree(pid, all_procs) {
            Ok(n) => {
                if let Ok(mut st) = self.shared.lock() {
                    st.push_alert(
                        if ja { "ツリー終了" } else { "KILL TREE" },
                        format!("{} [PID {}] ({}件)", name, pid, n),
                    );
                    st.force_refresh = true;
                }
                self.notify(if ja {
                    format!("{} 件のプロセスを終了しました", n)
                } else {
                    format!("TERMINATED {} PROCESSES", n)
                });
            }
            Err(e) => self.notify(e),
        }
    }

    fn toggle_suspend(&mut self, pid: u32, name: &str, currently_suspended: bool) {
        let ja = self.ja();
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
                        if currently_suspended {
                            if ja { "再開" } else { "RESUMED" }
                        } else if ja {
                            "一時停止"
                        } else {
                            "SUSPENDED"
                        },
                        format!("{} [PID {}]", name, pid),
                    );
                }
                self.notify(if currently_suspended {
                    if ja { format!("再開しました · {}", name) } else { format!("RESUMED · {}", name) }
                } else if ja {
                    format!("一時停止しました · {}", name)
                } else {
                    format!("SUSPENDED · {}", name)
                });
            }
            Err(e) => self.notify(e),
        }
    }

    fn toggle_pin(&mut self, name: &str) {
        let ja = self.ja();
        let key = name.to_lowercase();
        if !self.store.pinned_names.remove(&key) {
            self.store.pinned_names.insert(key);
            self.notify(if ja { format!("ピン留めしました · {}", name) } else { format!("PINNED · {}", name) });
        } else {
            self.notify(if ja { format!("ピン留め解除 · {}", name) } else { format!("UNPINNED · {}", name) });
        }
        self.store.save();
    }

    fn export_json_snapshot(&mut self) {
        let ja = self.ja();
        let snap = self.shared.lock().ok().and_then(|s| s.snapshot.clone());
        let Some(snap) = snap else {
            self.notify(if ja { "データ待機中です" } else { "NO SNAPSHOT READY" });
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
            Ok(_) => self.notify(format!("保存完了 · {}", path.display())),
            Err(e) => self.notify(format!("エラー · {}", e)),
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
            Ok(_) => self.notify(format!("SVG保存完了 · {}", path.display())),
            Err(e) => self.notify(format!("エラー · {}", e)),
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
                    ProcFilter::ActiveGpu => pr.gpu_pct >= 0.3 || pr.gpu_mem_mb >= 5.0,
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
                        group_key: pr.name.to_lowercase(),
                        depth: 0,
                        ancestor_continues: Vec::new(),
                        is_last_sibling: true,
                        has_children: false,
                        is_expanded: false,
                        child_count: 1,
                        cpu_pct: pr.cpu_pct,
                        gpu_pct: pr.gpu_pct,
                        memory_mb: pr.memory_mb,
                        disk_kbs: pr.disk_read_kbs + pr.disk_write_kbs,
                        is_pinned: self.store.pinned_names.contains(&pr.name.to_lowercase()),
                        is_suspended: *suspended.get(&pr.pid).unwrap_or(&false),
                        is_group_header: false,
                        is_group_child: false,
                    })
                    .collect()
            }
            ProcViewMode::Grouped => {
                // Group case-insensitively with deterministic ordering (zero refresh flicker!)
                let mut groups: HashMap<String, Vec<&ProcessEntry>> = HashMap::new();
                for pr in filtered {
                    groups.entry(pr.name.to_lowercase()).or_default().push(pr);
                }
                let mut gvec: Vec<(String, String, Vec<&ProcessEntry>, f32, f32, f64, f64)> = groups
                    .into_iter()
                    .map(|(key, mut items)| {
                        self.sort_proc_refs(&mut items);
                        let disp_name = items[0].name.clone();
                        let cpu: f32 = items.iter().map(|i| i.cpu_pct).sum();
                        let gpu: f32 = items.iter().map(|i| i.gpu_pct).sum::<f32>().min(100.0);
                        let mem: f64 = items.iter().map(|i| i.memory_mb).sum();
                        let disk: f64 = items.iter().map(|i| i.disk_read_kbs + i.disk_write_kbs).sum();
                        (key, disp_name, items, cpu, gpu, mem, disk)
                    })
                    .collect();

                gvec.sort_by(|a, b| {
                    let pin_a = self.store.pinned_names.contains(&a.0);
                    let pin_b = self.store.pinned_names.contains(&b.0);
                    let ord = match self.sort_col {
                        SortCol::Name => a.0.cmp(&b.0),
                        SortCol::Pid => a.2[0].pid.cmp(&b.2[0].pid),
                        SortCol::Cpu => a.3.partial_cmp(&b.3).unwrap_or(std::cmp::Ordering::Equal),
                        SortCol::Gpu => a.4.partial_cmp(&b.4).unwrap_or(std::cmp::Ordering::Equal),
                        SortCol::Memory => a.5.partial_cmp(&b.5).unwrap_or(std::cmp::Ordering::Equal),
                        SortCol::Disk => a.6.partial_cmp(&b.6).unwrap_or(std::cmp::Ordering::Equal),
                    };
                    pin_b
                        .cmp(&pin_a)
                        .then_with(|| if self.sort_desc { ord.reverse() } else { ord })
                        .then_with(|| a.0.cmp(&b.0))
                        .then_with(|| a.2[0].pid.cmp(&b.2[0].pid))
                });

                let mut rows = Vec::new();
                for (key, disp_name, items, cpu, gpu, mem, disk) in gvec {
                    let count = items.len();
                    let rep_pid = items[0].pid;
                    let is_pinned = self.store.pinned_names.contains(&key);
                    let expanded = count > 1 && self.expanded_groups.contains(&key);
                    rows.push(DisplayRow {
                        pid: rep_pid,
                        name: disp_name,
                        group_key: key.clone(),
                        depth: 0,
                        ancestor_continues: Vec::new(),
                        is_last_sibling: true,
                        has_children: count > 1,
                        is_expanded: expanded,
                        child_count: count,
                        cpu_pct: cpu,
                        gpu_pct: gpu,
                        memory_mb: mem,
                        disk_kbs: disk,
                        is_pinned,
                        is_suspended: count == 1 && *suspended.get(&rep_pid).unwrap_or(&false),
                        is_group_header: count > 1,
                        is_group_child: false,
                    });
                    if expanded {
                        let n_items = items.len();
                        for (ci, child) in items.into_iter().enumerate() {
                            rows.push(DisplayRow {
                                pid: child.pid,
                                name: child.name.clone(),
                                group_key: key.clone(),
                                depth: 1,
                                ancestor_continues: Vec::new(),
                                is_last_sibling: ci + 1 == n_items,
                                has_children: false,
                                is_expanded: false,
                                child_count: 1,
                                cpu_pct: child.cpu_pct,
                                gpu_pct: child.gpu_pct,
                                memory_mb: child.memory_mb,
                                disk_kbs: child.disk_read_kbs + child.disk_write_kbs,
                                is_pinned,
                                is_suspended: *suspended.get(&child.pid).unwrap_or(&false),
                                is_group_header: false,
                                is_group_child: true,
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

                // Sort roots by subtree aggregate so busy process trees float cleanly to the top
                let mut sub_cache: HashMap<u32, (f32, f32, f64, f64, usize)> = HashMap::new();
                for &r in &roots {
                    Self::compute_subtree_stats(r, &children, &mut sub_cache, &mut HashSet::new());
                }
                roots.sort_by(|a, b| {
                    let pa = self.store.pinned_names.contains(&a.name.to_lowercase());
                    let pb = self.store.pinned_names.contains(&b.name.to_lowercase());
                    let sa = sub_cache
                        .get(&a.pid)
                        .copied()
                        .unwrap_or((a.cpu_pct, a.gpu_pct, a.memory_mb, a.disk_read_kbs + a.disk_write_kbs, 0));
                    let sb = sub_cache
                        .get(&b.pid)
                        .copied()
                        .unwrap_or((b.cpu_pct, b.gpu_pct, b.memory_mb, b.disk_read_kbs + b.disk_write_kbs, 0));
                    let ord = match self.sort_col {
                        SortCol::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                        SortCol::Pid => a.pid.cmp(&b.pid),
                        SortCol::Cpu => sa.0.partial_cmp(&sb.0).unwrap_or(std::cmp::Ordering::Equal),
                        SortCol::Gpu => sa.1.partial_cmp(&sb.1).unwrap_or(std::cmp::Ordering::Equal),
                        SortCol::Memory => sa.2.partial_cmp(&sb.2).unwrap_or(std::cmp::Ordering::Equal),
                        SortCol::Disk => sa.3.partial_cmp(&sb.3).unwrap_or(std::cmp::Ordering::Equal),
                    };
                    pb.cmp(&pa)
                        .then_with(|| if self.sort_desc { ord.reverse() } else { ord })
                        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                        .then_with(|| a.pid.cmp(&b.pid))
                });

                let mut rows = Vec::with_capacity(filtered.len());
                let mut visited = HashSet::new();
                let mut ancestor_continues = Vec::new();
                let n_roots = roots.len();
                for (ri, root) in roots.into_iter().enumerate() {
                    self.push_tree_rows(
                        root,
                        0,
                        ri + 1 == n_roots,
                        &mut ancestor_continues,
                        &children,
                        &sub_cache,
                        suspended,
                        &mut visited,
                        &mut rows,
                    );
                }
                rows
            }
        }
    }

    fn compute_subtree_stats(
        proc_: &ProcessEntry,
        children: &HashMap<u32, Vec<&ProcessEntry>>,
        cache: &mut HashMap<u32, (f32, f32, f64, f64, usize)>,
        visiting: &mut HashSet<u32>,
    ) -> (f32, f32, f64, f64, usize) {
        if let Some(&v) = cache.get(&proc_.pid) {
            return v;
        }
        if !visiting.insert(proc_.pid) {
            return (
                proc_.cpu_pct,
                proc_.gpu_pct,
                proc_.memory_mb,
                proc_.disk_read_kbs + proc_.disk_write_kbs,
                0,
            );
        }
        let mut cpu = proc_.cpu_pct;
        let mut gpu = proc_.gpu_pct;
        let mut mem = proc_.memory_mb;
        let mut disk = proc_.disk_read_kbs + proc_.disk_write_kbs;
        let mut desc = 0usize;
        if let Some(kids) = children.get(&proc_.pid) {
            for &k in kids {
                let (kc, kg, km, kd, kdesc) = Self::compute_subtree_stats(k, children, cache, visiting);
                cpu += kc;
                gpu = (gpu + kg).min(100.0);
                mem += km;
                disk += kd;
                desc += 1 + kdesc;
            }
        }
        visiting.remove(&proc_.pid);
        let res = (cpu, gpu, mem, disk, desc);
        cache.insert(proc_.pid, res);
        res
    }

    #[allow(clippy::too_many_arguments)]
    fn push_tree_rows(
        &self,
        proc_: &ProcessEntry,
        depth: usize,
        is_last_sibling: bool,
        ancestor_continues: &mut Vec<bool>,
        children: &HashMap<u32, Vec<&ProcessEntry>>,
        sub_cache: &HashMap<u32, (f32, f32, f64, f64, usize)>,
        suspended: &HashMap<u32, bool>,
        visited: &mut HashSet<u32>,
        out: &mut Vec<DisplayRow>,
    ) {
        if !visited.insert(proc_.pid) || depth > 8 {
            return;
        }
        let kids_opt = children.get(&proc_.pid).filter(|v| !v.is_empty());
        let has_children = kids_opt.is_some();
        let is_expanded = has_children && !self.collapsed_tree_pids.contains(&proc_.pid);
        let desc_count = sub_cache.get(&proc_.pid).map(|x| x.4).unwrap_or(0);

        out.push(DisplayRow {
            pid: proc_.pid,
            name: proc_.name.clone(),
            group_key: proc_.name.to_lowercase(),
            depth,
            ancestor_continues: ancestor_continues.clone(),
            is_last_sibling,
            has_children,
            is_expanded,
            child_count: desc_count,
            cpu_pct: proc_.cpu_pct,
            gpu_pct: proc_.gpu_pct,
            memory_mb: proc_.memory_mb,
            disk_kbs: proc_.disk_read_kbs + proc_.disk_write_kbs,
            is_pinned: self.store.pinned_names.contains(&proc_.name.to_lowercase()),
            is_suspended: *suspended.get(&proc_.pid).unwrap_or(&false),
            is_group_header: false,
            is_group_child: false,
        });

        if is_expanded {
            if let Some(kids) = kids_opt {
                let mut sorted = kids.clone();
                self.sort_proc_refs(&mut sorted);
                if depth > 0 {
                    ancestor_continues.push(!is_last_sibling);
                }
                let n = sorted.len();
                for (ki, k) in sorted.into_iter().enumerate() {
                    self.push_tree_rows(
                        k,
                        depth + 1,
                        ki + 1 == n,
                        ancestor_continues,
                        children,
                        sub_cache,
                        suspended,
                        visited,
                        out,
                    );
                }
                if depth > 0 {
                    ancestor_continues.pop();
                }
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
                SortCol::Gpu => a.gpu_pct.partial_cmp(&b.gpu_pct).unwrap_or(std::cmp::Ordering::Equal),
                SortCol::Memory => a.memory_mb.partial_cmp(&b.memory_mb).unwrap_or(std::cmp::Ordering::Equal),
                SortCol::Disk => (a.disk_read_kbs + a.disk_write_kbs)
                    .partial_cmp(&(b.disk_read_kbs + b.disk_write_kbs))
                    .unwrap_or(std::cmp::Ordering::Equal),
            };
            pb.cmp(&pa)
                .then_with(|| if self.sort_desc { ord.reverse() } else { ord })
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.pid.cmp(&b.pid))
        });
    }
}

impl eframe::App for TaskscopeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        Self::handle_borderless_resize(ctx);

        if self.updater.lock().map(|u| u.should_exit).unwrap_or(false) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }

        let typing_in_text = ctx.wants_keyboard_input();
        let any_modal = self.settings_open
            || self.update_modal_open
            || self.run_dialog_open
            || self.lock_finder_open
            || self.picker_open;

        // Drag & Drop any file or folder onto Taskscope -> instant File Lock Finder scan!
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if let Some(first_path) = dropped.first() {
            self.lock_path_input = first_path.display().to_string();
            self.lock_finder_open = true;
            self.settings_open = false;
            self.run_dialog_open = false;
            self.picker_open = false;
            self.run_lock_scan();
        }

        // Poll Window Picker capture/cancel notifications from watcher thread
        let mut captured_notify: Option<(u32, String)> = None;
        let mut picker_cancelled = false;
        if let Ok(mut rt) = self.picker_runtime.lock() {
            if rt.just_captured {
                rt.just_captured = false;
                if let PickerStatus::Captured(ref info) = rt.status {
                    captured_notify = Some((info.pid, info.proc_name.clone()));
                }
            } else if matches!(rt.status, PickerStatus::Cancelled) {
                rt.status = PickerStatus::Idle;
                picker_cancelled = true;
            }
        }
        if let Some((cpid, cname)) = captured_notify {
            self.selected_pid = Some(cpid);
            self.picker_open = true;
            self.notify(if self.ja() {
                format!("ウィンドウ特定完了 · {} (PID {})", cname, cpid)
            } else {
                format!("CAPTURED · {} (PID {})", cname, cpid)
            });
        }
        if picker_cancelled {
            self.picker_open = false;
            self.notify(if self.ja() {
                "ウィンドウ特定をキャンセルしました"
            } else {
                "WINDOW PICKER CANCELLED"
            });
        }

        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Comma)) {
            self.settings_open = !self.settings_open;
            self.run_dialog_open = false;
            self.lock_finder_open = false;
            if self.settings_open {
                self.cancel_window_picker();
            }
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::N)) {
            self.run_dialog_open = true;
            self.settings_open = false;
            self.lock_finder_open = false;
            self.cancel_window_picker();
            self.focus_run_input = true;
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::L)) {
            self.lock_finder_open = true;
            self.settings_open = false;
            self.run_dialog_open = false;
            self.cancel_window_picker();
            self.focus_lock_input = true;
        }
        if ctx.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(Key::W)) {
            let d = self.picker_delay_secs;
            self.start_window_picker(ctx, d);
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::F)) {
            self.tab = ActiveTab::Processes;
            self.focus_search_requested = true;
        }
        if any_modal && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.settings_open = false;
            self.update_modal_open = false;
            self.run_dialog_open = false;
            self.lock_finder_open = false;
            self.cancel_window_picker();
        }
        if ctx.input(|i| i.key_pressed(Key::F5)) {
            self.trigger_manual_refresh();
            self.notify(if self.ja() { "最新の状態に更新しました" } else { "REFRESHED" });
        }
        if !typing_in_text && !any_modal && ctx.input(|i| i.key_pressed(Key::Space)) {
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
        let ja = self.ja();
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

        // 1. Borderless Titlebar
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

        // 3. Calm Windows 11 Left Navigation Sidebar
        if p.is_fluent {
            egui::SidePanel::left("win11_sidebar")
                .resizable(false)
                .exact_width(188.0)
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
                let split_x = (full_rect.min.x + full_rect.width() * 0.605).round();
                let left_rect = Rect::from_min_max(full_rect.min, Pos2::new(split_x, full_rect.max.y));
                let right_rect = Rect::from_min_max(Pos2::new(split_x + 1.0, full_rect.min.y), full_rect.max);

                let Some(snap) = snap_opt.as_ref() else {
                    ui.vertical_centered(|ui| {
                        ui.add_space(full_rect.height() * 0.42);
                        ui.label(
                            RichText::new(if ja { "システム情報を読み込んでいます..." } else { "INITIALIZING TELEMETRY..." })
                                .size(12.5)
                                .color(p.ink_mid),
                        );
                    });
                    return;
                };

                match self.tab {
                    ActiveTab::Processes => {
                        paint_stage_backdrop(ui.painter(), left_rect, &p);
                        if !p.is_fluent {
                            ui.painter().rect_filled(right_rect, Rounding::ZERO, p.surface);
                            ui.painter().line_segment(
                                [Pos2::new(split_x, full_rect.min.y), Pos2::new(split_x, full_rect.max.y)],
                                Stroke::new(1.0_f32, p.hairline),
                            );
                        }

                        let mut left_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(left_rect.shrink2(Vec2::new(18.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_processes_left(&mut left_ui, ctx, snap, !typing_in_text && !any_modal, &p);

                        let mut right_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(right_rect.shrink2(Vec2::new(18.0, 16.0)))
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
                            ui.painter().line_segment(
                                [Pos2::new(split_x, full_rect.min.y), Pos2::new(split_x, full_rect.max.y)],
                                Stroke::new(1.0_f32, p.hairline),
                            );
                        }

                        let mut left_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(left_rect.shrink2(Vec2::new(20.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_performance_stage(&mut left_ui, snap, &history, &core_history, &p);

                        let mut right_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(right_rect.shrink2(Vec2::new(18.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(&mut right_ui, |ui| {
                                self.render_performance_inspector(ui, snap, &p);
                            });
                    }
                    ActiveTab::Hardware => {
                        if !p.is_fluent {
                            ui.painter().rect_filled(right_rect, Rounding::ZERO, p.surface);
                            ui.painter().line_segment(
                                [Pos2::new(split_x, full_rect.min.y), Pos2::new(split_x, full_rect.max.y)],
                                Stroke::new(1.0_f32, p.hairline),
                            );
                        }

                        let mut left_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(left_rect.shrink2(Vec2::new(18.0, 14.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_hardware_stage(&mut left_ui, ctx, snap, &p);

                        let mut right_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(right_rect.shrink2(Vec2::new(18.0, 14.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(&mut right_ui, |ui| {
                                self.render_hardware_inspector(ui, ctx, snap, &history, &p);
                            });
                    }
                    ActiveTab::Devices => {
                        let mut full_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(full_rect.shrink2(Vec2::new(18.0, 14.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_devices_view(&mut full_ui, ctx, snap, &p);
                    }
                    ActiveTab::Startup => {
                        let mut full_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(full_rect.shrink2(Vec2::new(22.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_startup_view(&mut full_ui, ctx, &p);
                    }
                    ActiveTab::Diagnostics => {
                        let mut full_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(full_rect.shrink2(Vec2::new(22.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_diagnostics_view(&mut full_ui, ctx, &p);
                    }
                    ActiveTab::Alerts => {
                        let mut full_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(full_rect.shrink2(Vec2::new(22.0, 16.0)))
                                .layout(Layout::top_down(Align::LEFT)),
                        );
                        self.render_alerts_view(&mut full_ui, &p);
                    }
                }

                let screen = ctx.screen_rect();
                ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new("window_frame"),
                ))
                .rect_stroke(screen, Rounding::ZERO, Stroke::new(1.0_f32, p.hairline));
            });

        // 5. Modals
        if self.settings_open {
            self.render_settings_modal(ctx, &p);
        }
        if self.update_modal_open {
            self.render_update_modal(ctx, &p);
        }
        if self.run_dialog_open {
            self.render_run_task_modal(ctx, &p);
        }
        if self.lock_finder_open {
            self.render_lock_finder_modal(ctx, &p);
        }
        if self.picker_open {
            self.render_window_picker_modal(ctx, &p);
        }

        // 6. Crisp Floating Toast (neutral high-contrast card, never washed blue!)
        if let Some((msg, _)) = &self.toast {
            let screen = ctx.screen_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("toast_layer"),
            ));
            let font = if p.is_fluent || ja { FontId::proportional(11.5) } else { FontId::monospace(10.5) };
            let (bg, fg, border) = if p.is_fluent {
                (p.card, p.ink, p.rule_strong)
            } else {
                (p.accent, p.accent_fg, p.accent)
            };
            let galley = painter.layout_no_wrap(msg.clone(), font.clone(), fg);
            let toast_x = if p.is_fluent { 206.0 } else { 22.0 };
            let box_rect = Rect::from_min_size(
                Pos2::new(toast_x, screen.max.y - 66.0),
                Vec2::new(galley.size().x + 24.0, 30.0),
            );
            painter.rect(box_rect.shrink(0.5), Rounding::same(p.radius), bg, Stroke::new(1.0_f32, border));
            painter.text(box_rect.center(), Align2::CENTER_CENTER, msg, font, fg);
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
        let ja = self.ja();
        let any_modal = self.settings_open
            || self.update_modal_open
            || self.run_dialog_open
            || self.lock_finder_open
            || self.picker_open;
        let bar_rect = ui.max_rect().expand2(Vec2::new(18.0, 0.0));
        let drag_resp = ui.interact(bar_rect, ui.id().with("title_drag"), Sense::click_and_drag());
        if !any_modal {
            if drag_resp.double_clicked() {
                let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_max));
            } else {
                let wants_drag = drag_resp.drag_started_by(egui::PointerButton::Primary)
                    || (drag_resp.is_pointer_button_down_on()
                        && ctx.input(|i| {
                            i.pointer.primary_down() && i.pointer.delta().length_sq() > 0.25
                        }));
                if wants_drag {
                    let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    if is_max {
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
                    }
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
            }
        }

        ui.horizontal_centered(|ui| {
            let (_, mr) = ui.allocate_space(Vec2::splat(16.0));
            let mp = ui.painter();
            mp.rect_stroke(
                mr.shrink(0.5),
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
                ui.add(egui::Label::new(RichText::new("Taskscope").size(13.0).strong().color(p.ink)).selectable(false));
                ui.add_space(10.0);
                ui.add(egui::Label::new(RichText::new(self.tab.label(ja, true)).size(12.0).color(p.ink_dim)).selectable(false));
            } else {
                ui.add(egui::Label::new(RichText::new("T A S K S C O P E").monospace().size(12.0).strong().color(p.ink)).selectable(false));
                ui.add_space(14.0);
                for &tab in ActiveTab::all() {
                    let active = self.tab == tab;
                    let text = if tab == ActiveTab::Alerts && alerts_count > 0 {
                        format!("{} {}", tab.label(ja, false), alerts_count.min(99))
                    } else {
                        tab.label(ja, false).to_string()
                    };
                    let tab_w = if ja {
                        match tab {
                            ActiveTab::Performance | ActiveTab::Devices | ActiveTab::Startup => 88.0,
                            ActiveTab::Hardware => 78.0,
                            ActiveTab::Diagnostics => 48.0,
                            _ => 68.0,
                        }
                    } else {
                        match tab {
                            ActiveTab::Performance | ActiveTab::Diagnostics => 90.0,
                            _ => 76.0,
                        }
                    };
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(tab_w, 46.0), Sense::click());
                    if resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let tp = ui.painter_at(rect);
                    tp.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        text,
                        if ja { FontId::proportional(11.5) } else { FontId::monospace(10.0) },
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
                let (_, sep) = ui.allocate_space(Vec2::new(1.0, 16.0));
                ui.painter().line_segment(
                    [sep.center_top(), sep.center_bottom()],
                    Stroke::new(1.0_f32, p.hairline),
                );
                ui.add_space(8.0);

                if !p.is_fluent {
                    if typo_switch(ui, if ja { "設定" } else { "SETTINGS" }, self.settings_open, p) {
                        self.settings_open = !self.settings_open;
                    }
                    ui.add_space(4.0);
                }

                // Subtle Update Pill when a newer GitHub Release is available or downloading
                let upd_pill = self.updater.lock().ok().and_then(|u| match &u.status {
                    UpdateStatus::Available(info) => Some((format!("↑ {}", info.tag_name), true)),
                    UpdateStatus::Downloading { downloaded, total, .. } => {
                        let pct = if *total > 0 {
                            (*downloaded as f64 / *total as f64 * 100.0).min(100.0) as u32
                        } else {
                            0
                        };
                        Some((
                            if ja {
                                format!("更新中 {}%", pct)
                            } else {
                                format!("UPD {}%", pct)
                            },
                            true,
                        ))
                    }
                    UpdateStatus::Applying { .. } => Some((
                        if ja { "再起動中...".into() } else { "RESTARTING...".into() },
                        true,
                    )),
                    _ => None,
                });
                if let Some((label, active)) = upd_pill {
                    if typo_switch(ui, &label, active, p) {
                        self.update_modal_open = true;
                        self.settings_open = false;
                        self.run_dialog_open = false;
                        self.lock_finder_open = false;
                    }
                    ui.add_space(4.0);
                }

                if typo_switch(
                    ui,
                    self.store.settings.refresh_rate.short_label(),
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
                ui.add_space(4.0);
                if typo_switch(ui, if ja { "+ 新規実行" } else { "+ RUN" }, self.run_dialog_open, p) {
                    self.run_dialog_open = true;
                    self.settings_open = false;
                    self.lock_finder_open = false;
                    self.cancel_window_picker();
                    self.focus_run_input = true;
                }
                ui.add_space(4.0);
                if typo_switch(ui, if ja { "ロック検索" } else { "LOCK FINDER" }, self.lock_finder_open, p) {
                    self.lock_finder_open = true;
                    self.settings_open = false;
                    self.run_dialog_open = false;
                    self.cancel_window_picker();
                    self.focus_lock_input = true;
                }
                ui.add_space(4.0);
                if typo_switch(ui, if ja { "ウィンドウ特定" } else { "PICK WINDOW" }, self.picker_open, p) {
                    let delay = self.picker_delay_secs;
                    self.start_window_picker(ctx, delay);
                }
            });
        });
    }

    fn render_win11_sidebar(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        alerts_count: usize,
        p: &Palette,
    ) {
        let ja = self.ja();
        let w = ui.available_width();
        for &tab in ActiveTab::all() {
            let active = self.tab == tab;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 36.0), Sense::click());
            if resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let painter = ui.painter();
            if active {
                painter.rect_filled(rect, Rounding::same(p.radius), p.selected_row);
                painter.rect_filled(
                    Rect::from_min_size(Pos2::new(rect.min.x + 2.0, rect.min.y + 9.0), Vec2::new(3.0, 18.0)),
                    Rounding::same(1.5),
                    p.accent,
                );
            } else if resp.hovered() {
                painter.rect_filled(rect, Rounding::same(p.radius), p.hover);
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
                tab.label(ja, true),
                FontId::proportional(12.5),
                fg,
            );
            if tab == ActiveTab::Alerts && alerts_count > 0 {
                painter.text(
                    Pos2::new(rect.max.x - 10.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    format!("{}", alerts_count.min(99)),
                    FontId::monospace(10.0),
                    p.ink_mid,
                );
            }
            if resp.clicked() {
                self.tab = tab;
            }
            ui.add_space(2.0);
        }

        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
            if resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let painter = ui.painter();
            if self.settings_open {
                painter.rect_filled(rect, Rounding::same(p.radius), p.selected_row);
            } else if resp.hovered() {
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
                if ja { "設定" } else { "Settings" },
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
        let ja = self.ja();
        ui.horizontal_centered(|ui| {
            let left = if let Some(s) = snap {
                let ram_pct = if s.ram_total_gb > 0.0 {
                    (s.ram_used_gb / s.ram_total_gb) * 100.0
                } else {
                    0.0
                };
                if ja {
                    format!(
                        "CPU {:.1}%  ·  メモリ {:.1}% ({:.1} GB)  ·  プロセス {}  ·  稼働 {}",
                        s.cpu_total_pct,
                        ram_pct,
                        s.ram_used_gb,
                        s.processes.len(),
                        format_duration(s.uptime_secs)
                    )
                } else {
                    format!(
                        "CPU {:.1}%  ·  RAM {:.1}% ({:.1} GB)  ·  PROCS {}  ·  UP {}",
                        s.cpu_total_pct,
                        ram_pct,
                        s.ram_used_gb,
                        s.processes.len(),
                        format_duration(s.uptime_secs)
                    )
                }
            } else {
                "...".into()
            };
            ui.label(RichText::new(left).monospace().size(9.5).color(p.ink_dim));

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("v{}", CURRENT_VERSION))
                        .monospace()
                        .size(9.5)
                        .color(p.ink_dim),
                );
                ui.add_space(10.0);
                if let Some(t) = &self.hover_telemetry {
                    ui.label(RichText::new(t).monospace().size(9.5).color(p.ink));
                } else {
                    ui.label(
                        RichText::new(if ja {
                            "Ctrl+F 検索  ·  Ctrl+N 新規実行  ·  右クリック 操作"
                        } else {
                            "CTRL+F SEARCH  ·  CTRL+N RUN  ·  RIGHT-CLICK MENU"
                        })
                        .size(9.5)
                        .color(p.ink_dim),
                    );
                }
            });
        });
    }

    // -----------------------------------------------------------------------
    // TAB 1: PROCESSES (True Bordered DataGrid Table + Heat Shading + Context Menu)
    // -----------------------------------------------------------------------
    fn render_processes_left(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        snap: &MonitorSnapshot,
        allow_nav_keys: bool,
        p: &Palette,
    ) {
        let ja = self.ja();
        let ram_pct = if snap.ram_total_gb > 0.0 {
            (snap.ram_used_gb / snap.ram_total_gb * 100.0) as f32
        } else {
            0.0
        };

        let kpi_gap = 7.0_f32;
        let kpi_w = (ui.available_width() - kpi_gap * 4.0) / 5.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = kpi_gap;
            kpi_metric(ui, kpi_w, "CPU", &format!("{:.1}%", snap.cpu_total_pct), snap.cpu_total_pct / 100.0, p);
            kpi_metric(ui, kpi_w, if ja { "メモリ" } else { "MEMORY" }, &format!("{:.1} GB", snap.ram_used_gb), ram_pct / 100.0, p);
            kpi_metric(ui, kpi_w, "GPU", &format!("{:.0}%", snap.gpu.util_pct), snap.gpu.util_pct / 100.0, p);
            kpi_metric(
                ui,
                kpi_w,
                if ja { "ディスク" } else { "DISK IO" },
                &format_rate_kbs(snap.disk_read_kbs + snap.disk_write_kbs),
                ((snap.disk_read_kbs + snap.disk_write_kbs) / 20_480.0).min(1.0) as f32,
                p,
            );
            kpi_metric(
                ui,
                kpi_w,
                if ja { "通信" } else { "NETWORK" },
                &format_rate_kbs(snap.net_rx_kbs + snap.net_tx_kbs),
                ((snap.net_rx_kbs + snap.net_tx_kbs) / 10_240.0).min(1.0) as f32,
                p,
            );
        });

        ui.add_space(10.0);

        // Row 1: Search + View Mode (一覧 / ツリー / グループ)
        ui.horizontal(|ui| {
            let search_w = (ui.available_width() - 220.0).max(150.0);
            let search_resp = ui.add(
                TextEdit::singleline(&mut self.search_query)
                    .font(FontId::proportional(12.0))
                    .desired_width(search_w)
                    .hint_text(if ja {
                        "プロセス名・PID・コマンドで検索 (Ctrl+F)"
                    } else {
                        "Search name, PID, or command (Ctrl+F)"
                    }),
            );
            if self.focus_search_requested {
                search_resp.request_focus();
                self.focus_search_requested = false;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (lbl_ja, lbl_en, vm) in [
                    ("グループ", "GROUP", ProcViewMode::Grouped),
                    ("ツリー", "TREE", ProcViewMode::Tree),
                    ("一覧", "FLAT", ProcViewMode::Flat),
                ] {
                    if typo_switch(ui, if ja { lbl_ja } else { lbl_en }, self.proc_view == vm, p) {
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

        // Row 2: Quick Filters + Count
        ui.horizontal(|ui| {
            for (lbl_ja, lbl_en, pf) in [
                ("すべて", "ALL", ProcFilter::All),
                ("稼働中", "ACTIVE", ProcFilter::ActiveCpu),
                ("GPU稼働", "GPU+", ProcFilter::ActiveGpu),
                ("高メモリ", "MEM+", ProcFilter::HighMem),
                ("ピン留め", "PINNED", ProcFilter::Pinned),
            ] {
                if typo_switch(ui, if ja { lbl_ja } else { lbl_en }, self.proc_filter == pf, p) {
                    self.proc_filter = pf;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(if ja {
                        format!("{} / {} 件", rows.len(), snap.processes.len())
                    } else {
                        format!("{} / {} procs", rows.len(), snap.processes.len())
                    })
                    .monospace()
                    .size(9.5)
                    .color(p.ink_dim),
                );
                if self.proc_view == ProcViewMode::Tree {
                    ui.add_space(6.0);
                    let any_collapsed = !self.collapsed_tree_pids.is_empty();
                    if compact_btn(
                        ui,
                        if any_collapsed {
                            if ja { "全展開" } else { "EXPAND ALL" }
                        } else if ja {
                            "全折畳"
                        } else {
                            "COLLAPSE"
                        },
                        p,
                    ) {
                        if any_collapsed {
                            self.collapsed_tree_pids.clear();
                        } else {
                            for r in &rows {
                                if r.has_children {
                                    self.collapsed_tree_pids.insert(r.pid);
                                }
                            }
                        }
                    }
                } else if self.proc_view == ProcViewMode::Grouped {
                    ui.add_space(6.0);
                    let any_expanded = !self.expanded_groups.is_empty();
                    if compact_btn(
                        ui,
                        if any_expanded {
                            if ja { "全折畳" } else { "COLLAPSE" }
                        } else if ja {
                            "全展開"
                        } else {
                            "EXPAND ALL"
                        },
                        p,
                    ) {
                        if any_expanded {
                            self.expanded_groups.clear();
                        } else {
                            for r in &rows {
                                if r.is_group_header {
                                    self.expanded_groups.insert(r.group_key.clone());
                                }
                            }
                        }
                    }
                }
            });
        });

        // Keyboard Navigation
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
                            self.notify(if ja {
                                format!("もう一度 Delete を押すと {} ({}) を終了します", pr.name, sp)
                            } else {
                                format!("PRESS DEL AGAIN TO END {} ({})", pr.name, sp)
                            });
                        }
                    }
                }
            }
        }

        ui.add_space(8.0);

        if self.selected_pid.is_none() {
            if let Some(first) = rows.first() {
                self.selected_pid = Some(first.pid);
            }
        }

        enum CtxAction {
            End(u32, String),
            KillTree(u32, String),
            ToggleSuspend(u32, String, bool),
            TogglePin(String),
            TrimMem(u32, String),
            OpenFolder(u32),
            CopyPid(u32),
            CopyPath(u32),
            SetPrio(u32, ProcessPriority),
        }
        let mut pending_ctx: Option<CtxAction> = None;

        // --- TRUE BORDERED DATAGRID TABLE CONTAINER ---
        egui::Frame::none()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.hairline))
            .rounding(Rounding::same(p.card_radius))
            .inner_margin(egui::Margin::same(1.0))
            .show(ui, |ui| {
                let avail_w = ui.available_width();
                let col_disk_w = 76.0_f32;
                let col_mem_w = 84.0_f32;
                let col_gpu_w = 60.0_f32;
                let col_cpu_w = 62.0_f32;
                let col_pid_w = 58.0_f32;
                let col_name_w = (avail_w - col_pid_w - col_cpu_w - col_gpu_w - col_mem_w - col_disk_w).max(105.0);

                // Sticky Elevated Table Header Bar with Vertical Column Dividers
                let inner_r = (p.card_radius - 1.0).max(0.0);
                let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, 30.0), Sense::hover());
                let hp = ui.painter();
                hp.rect_filled(
                    hdr_rect,
                    Rounding {
                        nw: inner_r,
                        ne: inner_r,
                        sw: 0.0,
                        se: 0.0,
                    },
                    p.table_header,
                );
                hp.line_segment([hdr_rect.left_bottom(), hdr_rect.right_bottom()], Stroke::new(1.0_f32, p.rule_strong));

                // Vertical header dividers
                let col_xs = [
                    hdr_rect.min.x + col_name_w,
                    hdr_rect.min.x + col_name_w + col_pid_w,
                    hdr_rect.min.x + col_name_w + col_pid_w + col_cpu_w,
                    hdr_rect.min.x + col_name_w + col_pid_w + col_cpu_w + col_gpu_w,
                    hdr_rect.min.x + col_name_w + col_pid_w + col_cpu_w + col_gpu_w + col_mem_w,
                ];
                for &vx in &col_xs {
                    hp.line_segment(
                        [Pos2::new(vx, hdr_rect.min.y + 5.0), Pos2::new(vx, hdr_rect.max.y - 5.0)],
                        Stroke::new(1.0_f32, p.hairline),
                    );
                }

                // Interactive header click targets overlaid on hdr_rect
                let mut hdr_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(hdr_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                hdr_ui.spacing_mut().item_spacing.x = 0.0;
                sort_header(&mut hdr_ui, if ja { "プロセス名" } else { "PROCESS" }, col_name_w, 30.0, false, SortCol::Name, &mut self.sort_col, &mut self.sort_desc, p);
                sort_header(&mut hdr_ui, "PID", col_pid_w, 30.0, true, SortCol::Pid, &mut self.sort_col, &mut self.sort_desc, p);
                sort_header(&mut hdr_ui, "CPU", col_cpu_w, 30.0, true, SortCol::Cpu, &mut self.sort_col, &mut self.sort_desc, p);
                sort_header(&mut hdr_ui, "GPU", col_gpu_w, 30.0, true, SortCol::Gpu, &mut self.sort_col, &mut self.sort_desc, p);
                sort_header(&mut hdr_ui, if ja { "メモリ" } else { "MEMORY" }, col_mem_w, 30.0, true, SortCol::Memory, &mut self.sort_col, &mut self.sort_desc, p);
                sort_header(&mut hdr_ui, if ja { "ディスク" } else { "DISK" }, col_disk_w, 30.0, true, SortCol::Disk, &mut self.sort_col, &mut self.sort_desc, p);

                // Virtualized Table Rows with Zebra Striping + Column Hairlines + Warm Heat Shading
                let row_h = 28.0_f32;
                let total_ram_mb = (snap.ram_total_gb * 1024.0).max(1024.0);
                let vdiv_col = with_alpha(p.hairline, 110);

                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, rows.len(), |ui, row_range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for idx in row_range {
                            let row = &rows[idx];
                            let selected = self.selected_pid == Some(row.pid) && !row.is_group_header;
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(avail_w, row_h), Sense::click());
                            if resp.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            let painter = ui.painter_at(rect);

                            let x_name = rect.min.x;
                            let x_pid = x_name + col_name_w;
                            let x_cpu = x_pid + col_pid_w;
                            let x_gpu = x_cpu + col_cpu_w;
                            let x_mem = x_gpu + col_gpu_w;
                            let x_disk = x_mem + col_mem_w;

                            // Base row fill (zebra stripe / expanded group tint / hover / neutral selected)
                            if selected {
                                painter.rect_filled(rect, Rounding::ZERO, p.selected_row);
                                if p.is_fluent {
                                    painter.rect_filled(
                                        Rect::from_min_size(Pos2::new(rect.min.x, rect.min.y + 4.0), Vec2::new(3.0, rect.height() - 8.0)),
                                        Rounding::same(1.5),
                                        p.accent,
                                    );
                                }
                            } else if resp.hovered() {
                                painter.rect_filled(rect, Rounding::ZERO, p.hover);
                            } else if row.is_group_header && row.is_expanded {
                                painter.rect_filled(rect, Rounding::ZERO, with_alpha(p.table_header, 190));
                            } else if idx % 2 == 1 {
                                painter.rect_filled(rect, Rounding::ZERO, p.row_alt);
                            }

                            // Subtle Warm Amber (Win11) / Monochrome (Noir/Paper) Heat Cells
                            if !selected {
                                let cpu_tint = heat_tint((row.cpu_pct / 45.0).min(1.0), p);
                                if cpu_tint != Color32::TRANSPARENT {
                                    painter.rect_filled(
                                        Rect::from_min_max(Pos2::new(x_cpu + 1.0, rect.min.y), Pos2::new(x_gpu, rect.max.y - 1.0)),
                                        Rounding::ZERO,
                                        cpu_tint,
                                    );
                                }
                                let gpu_tint = heat_tint((row.gpu_pct / 50.0).min(1.0), p);
                                if gpu_tint != Color32::TRANSPARENT {
                                    painter.rect_filled(
                                        Rect::from_min_max(Pos2::new(x_gpu + 1.0, rect.min.y), Pos2::new(x_mem, rect.max.y - 1.0)),
                                        Rounding::ZERO,
                                        gpu_tint,
                                    );
                                }
                                let mem_tint = heat_tint(((row.memory_mb / total_ram_mb) * 5.5).min(1.0) as f32, p);
                                if mem_tint != Color32::TRANSPARENT {
                                    painter.rect_filled(
                                        Rect::from_min_max(Pos2::new(x_mem + 1.0, rect.min.y), Pos2::new(x_disk, rect.max.y - 1.0)),
                                        Rounding::ZERO,
                                        mem_tint,
                                    );
                                }
                            }

                            // Subtle vertical column dividers inside every table row
                            for &vx in &[x_pid, x_cpu, x_gpu, x_mem, x_disk] {
                                painter.line_segment(
                                    [Pos2::new(vx, rect.min.y), Pos2::new(vx, rect.max.y)],
                                    Stroke::new(0.8_f32, vdiv_col),
                                );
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

                            let cy = rect.center().y;
                            let name_clip = Rect::from_min_max(
                                Pos2::new(x_name + 4.0, rect.min.y),
                                Pos2::new(x_pid - 6.0, rect.max.y),
                            );
                            let name_pt = painter.with_clip_rect(name_clip);

                            // --- VECTOR TREE / GROUP HIERARCHY GUIDES & CHEVRONS ---
                            let is_hier = self.proc_view != ProcViewMode::Flat;
                            let step_w = 16.0_f32;
                            let base_x = x_name + 12.0;
                            let guide_col = if selected && !p.is_fluent {
                                with_alpha(p.accent_fg, 115)
                            } else {
                                with_alpha(p.rule_strong, 165)
                            };
                            let guide_stroke = Stroke::new(1.0_f32, guide_col);

                            // Draw continuous ancestor vertical guide rails
                            if is_hier && row.depth > 0 {
                                for (anc_idx, &continues) in row.ancestor_continues.iter().enumerate() {
                                    if continues {
                                        let gx = base_x + anc_idx as f32 * step_w + 5.0;
                                        name_pt.line_segment(
                                            [Pos2::new(gx, rect.min.y), Pos2::new(gx, rect.max.y)],
                                            guide_stroke,
                                        );
                                    }
                                }
                                // Current branch stem (T-junction or L-elbow)
                                let parent_col_idx = row.depth - 1;
                                let gx = base_x + parent_col_idx as f32 * step_w + 5.0;
                                let stem_end_y = if row.is_last_sibling { cy } else { rect.max.y };
                                name_pt.line_segment(
                                    [Pos2::new(gx, rect.min.y), Pos2::new(gx, stem_end_y)],
                                    guide_stroke,
                                );
                                let arm_end_x = gx + if row.has_children { 8.0 } else { 11.0 };
                                name_pt.line_segment(
                                    [Pos2::new(gx, cy), Pos2::new(arm_end_x, cy)],
                                    guide_stroke,
                                );
                            }

                            // Chevron (expandable parent / group header) or crisp node dot
                            let mut text_x = if is_hier {
                                base_x + row.depth as f32 * step_w
                            } else {
                                x_name + 10.0
                            };
                            let mut chevron_rect: Option<Rect> = None;

                            if is_hier {
                                if row.has_children {
                                    let ch_center = Pos2::new(text_x + 5.0, cy);
                                    chevron_rect = Some(Rect::from_center_size(ch_center, Vec2::new(18.0, row_h)));
                                    // Downward continuation line under expanded parent node
                                    if row.is_expanded {
                                        name_pt.line_segment(
                                            [Pos2::new(ch_center.x, cy + 6.0), Pos2::new(ch_center.x, rect.max.y)],
                                            guide_stroke,
                                        );
                                    }
                                    draw_chevron(&name_pt, ch_center, row.is_expanded, if row.is_expanded { fg_main } else { fg_sub });
                                    text_x += 16.0;
                                } else if row.depth > 0 {
                                    // Subtle precision node dot for child items
                                    let dot_col = if row.is_group_child {
                                        with_alpha(fg_dim, 160)
                                    } else {
                                        with_alpha(p.accent, 190)
                                    };
                                    name_pt.circle_filled(Pos2::new(text_x + 3.0, cy), 2.0, dot_col);
                                    text_x += 10.0;
                                } else {
                                    // Root single item aligns cleanly with parent names
                                    text_x += 16.0;
                                }
                            }

                            let mut disp_name = row.name.clone();
                            if row.is_suspended {
                                disp_name.push_str(if ja { " [停止中]" } else { " [PAUSED]" });
                            }
                            let name_font = FontId::proportional(11.5);
                            let name_col = if row.is_group_child && !selected { fg_sub } else { fg_main };
                            let name_galley = name_pt.layout_no_wrap(disp_name.clone(), name_font.clone(), name_col);
                            let name_w = name_galley.size().x;
                            name_pt.text(
                                Pos2::new(text_x, cy),
                                Align2::LEFT_CENTER,
                                disp_name,
                                name_font,
                                name_col,
                            );

                            // Crisp pill badge for Group member count (e.g. `12`) or collapsed Tree descendants (e.g. `+4`)
                            let mut badge_x = text_x + name_w + 6.0;
                            if row.is_group_header && row.child_count > 1 {
                                let badge_txt = format!("{}", row.child_count);
                                badge_x = draw_inline_badge(&name_pt, badge_x, cy, &badge_txt, selected && !p.is_fluent, p);
                            } else if self.proc_view == ProcViewMode::Tree && row.has_children && !row.is_expanded && row.child_count > 0 {
                                let badge_txt = format!("+{}", row.child_count);
                                badge_x = draw_inline_badge(&name_pt, badge_x, cy, &badge_txt, selected && !p.is_fluent, p);
                            }
                            if row.is_pinned && !row.is_group_child && badge_x + 8.0 < x_pid - 6.0 {
                                name_pt.circle_filled(Pos2::new(badge_x + 3.0, cy), 2.5, if selected && !p.is_fluent { p.accent_fg } else { p.accent });
                            }

                            painter.text(
                                Pos2::new(x_cpu - 8.0, cy),
                                Align2::RIGHT_CENTER,
                                if row.is_group_header { "—".into() } else { row.pid.to_string() },
                                FontId::monospace(10.0),
                                fg_dim,
                            );
                            painter.text(
                                Pos2::new(x_gpu - 8.0, cy),
                                Align2::RIGHT_CENTER,
                                format!("{:.1}%", row.cpu_pct),
                                FontId::monospace(10.5),
                                if row.cpu_pct >= 12.0 { fg_main } else { fg_sub },
                            );
                            painter.text(
                                Pos2::new(x_mem - 8.0, cy),
                                Align2::RIGHT_CENTER,
                                if row.gpu_pct >= 0.1 {
                                    format!("{:.1}%", row.gpu_pct)
                                } else {
                                    "0.0%".into()
                                },
                                FontId::monospace(10.5),
                                if row.gpu_pct >= 15.0 { fg_main } else if row.gpu_pct >= 0.5 { fg_sub } else { fg_dim },
                            );
                            painter.text(
                                Pos2::new(x_disk - 8.0, cy),
                                Align2::RIGHT_CENTER,
                                format!("{:.1} MB", row.memory_mb),
                                FontId::monospace(10.5),
                                if row.memory_mb >= 400.0 { fg_main } else { fg_sub },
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
                                Stroke::new(0.8_f32, with_alpha(p.hairline, 120)),
                            );

                            if resp.clicked() {
                                let click_pos = resp.interact_pointer_pos();
                                let hit_chevron = chevron_rect
                                    .zip(click_pos)
                                    .map(|(cr, cp)| cr.contains(cp))
                                    .unwrap_or(false);

                                if row.is_group_header {
                                    if !self.expanded_groups.remove(&row.group_key) {
                                        self.expanded_groups.insert(row.group_key.clone());
                                    }
                                    self.selected_pid = Some(row.pid);
                                    self.armed_kill_pid = None;
                                } else if self.proc_view == ProcViewMode::Tree && row.has_children && hit_chevron {
                                    if !self.collapsed_tree_pids.remove(&row.pid) {
                                        self.collapsed_tree_pids.insert(row.pid);
                                    }
                                } else {
                                    self.selected_pid = Some(row.pid);
                                    self.armed_kill_pid = None;
                                }
                            } else if resp.double_clicked() && self.proc_view == ProcViewMode::Tree && row.has_children {
                                if !self.collapsed_tree_pids.remove(&row.pid) {
                                    self.collapsed_tree_pids.insert(row.pid);
                                }
                            }

                            let r_pid = row.pid;
                            let r_name = row.name.clone();
                            let r_susp = row.is_suspended;
                            let r_pin = row.is_pinned;
                            resp.context_menu(|ui| {
                                ui.set_min_width(185.0);
                                if ui.button(if r_susp {
                                    if ja { "プロセスを再開" } else { "Resume process" }
                                } else if ja {
                                    "プロセスを一時停止"
                                } else {
                                    "Suspend process"
                                }).clicked() {
                                    pending_ctx = Some(CtxAction::ToggleSuspend(r_pid, r_name.clone(), r_susp));
                                    ui.close_menu();
                                }
                                if ui.button(if ja { "メモリを整理 (Trim)" } else { "Trim working set" }).clicked() {
                                    pending_ctx = Some(CtxAction::TrimMem(r_pid, r_name.clone()));
                                    ui.close_menu();
                                }
                                if ui.button(if r_pin {
                                    if ja { "ピン留めを解除" } else { "Unpin process" }
                                } else if ja {
                                    "先頭にピン留め"
                                } else {
                                    "Pin process to top"
                                }).clicked() {
                                    pending_ctx = Some(CtxAction::TogglePin(r_name.clone()));
                                    ui.close_menu();
                                }
                                ui.menu_button(if ja { "優先度の設定" } else { "Set priority" }, |ui| {
                                    for &pr in ProcessPriority::all() {
                                        if ui.button(pr.label(ja)).clicked() {
                                            pending_ctx = Some(CtxAction::SetPrio(r_pid, pr));
                                            ui.close_menu();
                                        }
                                    }
                                });
                                ui.separator();
                                if ui.button(if ja { "ファイルの場所を開く" } else { "Open file location" }).clicked() {
                                    pending_ctx = Some(CtxAction::OpenFolder(r_pid));
                                    ui.close_menu();
                                }
                                if ui.button(if ja { "PID をコピー" } else { "Copy PID" }).clicked() {
                                    pending_ctx = Some(CtxAction::CopyPid(r_pid));
                                    ui.close_menu();
                                }
                                if ui.button(if ja { "実行パスをコピー" } else { "Copy executable path" }).clicked() {
                                    pending_ctx = Some(CtxAction::CopyPath(r_pid));
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui.button(if ja { "タスクの終了" } else { "End task" }).clicked() {
                                    pending_ctx = Some(CtxAction::End(r_pid, r_name.clone()));
                                    ui.close_menu();
                                }
                                if ui.button(if ja { "プロセスツリーを終了" } else { "Kill process tree" }).clicked() {
                                    pending_ctx = Some(CtxAction::KillTree(r_pid, r_name.clone()));
                                    ui.close_menu();
                                }
                            });
                        }
                    });
            });

        if let Some(act) = pending_ctx {
            match act {
                CtxAction::End(pid, nm) => self.execute_end_task(pid, &nm),
                CtxAction::KillTree(pid, nm) => self.execute_kill_tree(pid, &nm, &snap.processes),
                CtxAction::ToggleSuspend(pid, nm, s) => self.toggle_suspend(pid, &nm, s),
                CtxAction::TogglePin(nm) => self.toggle_pin(&nm),
                CtxAction::TrimMem(pid, nm) => match trim_process_working_set(pid) {
                    Ok(_) => {
                        self.trigger_manual_refresh();
                        self.notify(if ja { format!("メモリ整理完了 · {}", nm) } else { format!("TRIMMED · {}", nm) });
                    }
                    Err(e) => self.notify(e),
                },
                CtxAction::OpenFolder(pid) => {
                    if let Some(pr) = snap.processes.iter().find(|x| x.pid == pid) {
                        if let Err(e) = open_file_location(&pr.exe_path) {
                            self.notify(e);
                        }
                    }
                }
                CtxAction::CopyPid(pid) => {
                    ctx.copy_text(pid.to_string());
                    self.notify(format!("PID {} をコピーしました", pid));
                }
                CtxAction::CopyPath(pid) => {
                    if let Some(pr) = snap.processes.iter().find(|x| x.pid == pid) {
                        ctx.copy_text(pr.exe_path.clone());
                        self.notify(if ja { "実行パスをコピーしました" } else { "COPIED PATH" });
                    }
                }
                CtxAction::SetPrio(pid, pr) => match set_process_priority(pid, pr) {
                    Ok(_) => {
                        self.invalidate_extra_cache();
                        self.notify(format!("優先度変更 · PID {} → {}", pid, pr.label(ja)));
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
        let ja = self.ja();
        let Some(pid) = self.selected_pid else {
            ui.label(RichText::new(if ja { "プロセスを選択してください" } else { "Select a process to inspect" }).size(12.0).color(p.ink_dim));
            return;
        };
        let Some(proc_) = snap.processes.iter().find(|pr| pr.pid == pid).cloned() else {
            ui.label(RichText::new(format!("PID {} は終了しました", pid)).size(11.5).color(p.ink_dim));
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

        // Header + Control Actions
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let arch = match extra.is_wow64_x86 {
                        Some(true) => "32-bit (x86)",
                        Some(false) => "64-bit (x64)",
                        None => "—",
                    };
                    let state_disp = if is_suspended {
                        if ja { "一時停止中" } else { "SUSPENDED" }
                    } else if ja {
                        "実行中"
                    } else {
                        &proc_.status
                    };
                    ui.label(
                        RichText::new(format!("PID {}  ·  {}  ·  {}", proc_.pid, arch, state_disp))
                            .monospace()
                            .size(9.5)
                            .color(p.ink_dim),
                    );
                    ui.label(RichText::new(&proc_.name).size(18.5).strong().color(p.ink));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if toggle_btn(
                        ui,
                        if is_pinned {
                            if ja { "ピン留め中 ●" } else { "PINNED ●" }
                        } else if ja {
                            "+ ピン留め"
                        } else {
                            "+ PIN"
                        },
                        is_pinned,
                        p,
                    ) {
                        self.toggle_pin(&proc_.name);
                    }
                });
            });

            ui.add_space(10.0);

            ui.horizontal_wrapped(|ui| {
                if toggle_btn(
                    ui,
                    if is_suspended {
                        if ja { "再開" } else { "RESUME" }
                    } else if ja {
                        "一時停止"
                    } else {
                        "SUSPEND"
                    },
                    is_suspended,
                    p,
                ) {
                    self.toggle_suspend(pid, &proc_.name, is_suspended);
                }
                if action_btn(ui, if ja { "メモリ整理" } else { "TRIM RAM" }, false, p) {
                    match trim_process_working_set(pid) {
                        Ok(_) => {
                            self.trigger_manual_refresh();
                            self.notify(if ja { "メモリを整理しました" } else { "WORKING SET TRIMMED" });
                        }
                        Err(e) => self.notify(e),
                    }
                }
                if action_btn(ui, if ja { "フォルダ" } else { "FOLDER" }, false, p) {
                    if let Err(e) = open_file_location(&proc_.exe_path) {
                        self.notify(e);
                    }
                }
                let armed_single = self.armed_kill_pid.map(|(ap, tr, _)| ap == pid && !tr).unwrap_or(false);
                if danger_btn(
                    ui,
                    if armed_single {
                        if ja { "確認: 終了" } else { "CONFIRM END" }
                    } else if ja {
                        "タスク終了"
                    } else {
                        "END TASK"
                    },
                    armed_single,
                    p,
                ) {
                    if !self.store.settings.confirm_before_kill || armed_single {
                        self.armed_kill_pid = None;
                        self.execute_end_task(pid, &proc_.name);
                    } else {
                        self.armed_kill_pid = Some((pid, false, Instant::now()));
                    }
                }
                let armed_tree = self.armed_kill_pid.map(|(ap, tr, _)| ap == pid && tr).unwrap_or(false);
                if danger_btn(
                    ui,
                    if armed_tree {
                        if ja { "確認: ツリー終了" } else { "CONFIRM TREE" }
                    } else if ja {
                        "ツリー終了"
                    } else {
                        "KILL TREE"
                    },
                    armed_tree,
                    p,
                ) {
                    if !self.store.settings.confirm_before_kill || armed_tree {
                        self.armed_kill_pid = None;
                        self.execute_kill_tree(pid, &proc_.name, &snap.processes);
                    } else {
                        self.armed_kill_pid = Some((pid, true, Instant::now()));
                    }
                }
            });
        });

        ui.add_space(10.0);

        // Live Per-Process Sparklines (CPU, Memory, GPU)
        let (cpu_vals, mem_vals, gpu_vals): (Vec<f32>, Vec<f32>, Vec<f32>) = {
            let st = self.shared.lock().unwrap();
            if let Some(dq) = st.proc_history.get(&pid) {
                (
                    dq.iter().map(|&(c, _, _)| c).collect(),
                    dq.iter().map(|&(_, m, _)| m as f32).collect(),
                    dq.iter().map(|&(_, _, g)| g).collect(),
                )
            } else {
                (vec![proc_.cpu_pct], vec![proc_.memory_mb as f32], vec![proc_.gpu_pct])
            }
        };
        let max_mem_v = mem_vals.iter().copied().fold(64.0_f32, f32::max);

        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            draw_mini_sparkline(ui, if ja { "CPU 推移" } else { "CPU" }, &format!("{:.1}%", proc_.cpu_pct), &cpu_vals, 100.0, p);
            ui.add_space(8.0);
            draw_mini_sparkline(
                ui,
                if ja { "GPU 推移" } else { "GPU" },
                &format!("{:.1}% · VRAM {:.0} MB", proc_.gpu_pct, proc_.gpu_mem_mb),
                &gpu_vals,
                100.0,
                p,
            );
            ui.add_space(8.0);
            draw_mini_sparkline(ui, if ja { "メモリ推移" } else { "MEMORY" }, &format!("{:.1} MB", proc_.memory_mb), &mem_vals, max_mem_v * 1.15, p);
        });

        ui.add_space(10.0);

        // Priority & CPU Core Affinity
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                section_heading(ui, "01 / PRIORITY & AFFINITY", if ja { "優先度・CPUコア割当" } else { "Priority & CPU affinity" }, p);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if extra.affinity_mask.is_some()
                        && typo_switch(
                            ui,
                            if self.show_affinity_panel {
                                if ja { "コア割当 ▾" } else { "CORES ▾" }
                            } else if ja {
                                "コア割当 ▸"
                            } else {
                                "CORES ▸"
                            },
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
                    if toggle_btn(ui, prio.label(ja), active, p) && !active {
                        match set_process_priority(pid, prio) {
                            Ok(_) => {
                                self.invalidate_extra_cache();
                                self.notify(format!("優先度変更 · PID {} → {}", pid, prio.label(ja)));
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
                            if toggle_btn(ui, &format!("C{:02}", c), enabled, p) {
                                let new_mask = if enabled { pmask & !bit } else { pmask | bit };
                                match set_process_affinity(pid, new_mask) {
                                    Ok(_) => {
                                        self.invalidate_extra_cache();
                                        self.notify(if ja {
                                            format!("CPU割当を更新しました (PID {})", pid)
                                        } else {
                                            format!("AFFINITY UPDATED (PID {})", pid)
                                        });
                                    }
                                    Err(e) => self.notify(e),
                                }
                            }
                        }
                    });
                }
            }
        });

        ui.add_space(10.0);

        // Detailed Spec Sheet
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_heading(ui, "02 / DETAILS", if ja { "プロセス詳細" } else { "Process details" }, p);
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
                self.notify("PID をコピーしました");
            }
            catalog_row(ui, if ja { "親プロセス" } else { "PARENT" }, &ppid_str, false, p);
            if let Some(hc) = extra.handle_count {
                catalog_row(ui, if ja { "ハンドル数" } else { "HANDLES" }, &hc.to_string(), false, p);
            }
            catalog_row(
                ui,
                "GPU",
                &format!("{:.1}%  (専用 VRAM {:.1} MB)", proc_.gpu_pct, proc_.gpu_mem_mb),
                false,
                p,
            );
            catalog_row(
                ui,
                if ja { "メモリ" } else { "MEMORY" },
                &format!("{:.1} MB  (仮想 {:.0} MB)", proc_.memory_mb, proc_.virtual_mb),
                false,
                p,
            );
            catalog_row(
                ui,
                if ja { "ディスク I/O" } else { "DISK IO" },
                &format!(
                    "読 {}  ·  書 {}",
                    format_rate_kbs(proc_.disk_read_kbs),
                    format_rate_kbs(proc_.disk_write_kbs)
                ),
                false,
                p,
            );
            catalog_row(ui, if ja { "稼働時間" } else { "RUN TIME" }, &format_duration(proc_.run_secs), false, p);

            let exe_disp = mask_path(&proc_.exe_path, masked);
            if catalog_row(ui, if ja { "実行ファイル" } else { "EXECUTABLE" }, &exe_disp, true, p) {
                ctx.copy_text(proc_.exe_path.clone());
                self.notify(if ja { "実行パスをコピーしました" } else { "COPIED PATH" });
            }
            let cmd_disp = mask_path(&proc_.cmdline, masked);
            if catalog_row(ui, if ja { "コマンド" } else { "COMMAND" }, &cmd_disp, true, p) {
                ctx.copy_text(proc_.cmdline.clone());
                self.notify(if ja { "コマンドをコピーしました" } else { "COPIED CMD" });
            }
        });

        // Live Child Processes & Active Sockets owned by THIS PID!
        let children: Vec<(u32, String, f64)> = snap
            .processes
            .iter()
            .filter(|x| x.ppid == Some(pid) && x.pid != pid)
            .take(8)
            .map(|x| (x.pid, x.name.clone(), x.memory_mb))
            .collect();
        let pid_sockets: Vec<_> = snap.sockets.iter().filter(|s| s.pid == pid).take(8).collect();

        if !children.is_empty() || !pid_sockets.is_empty() {
            ui.add_space(10.0);
            adaptive_section_frame(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if !children.is_empty() {
                    section_heading(
                        ui,
                        "03 / CHILDREN",
                        &if ja { format!("子プロセス ({})", children.len()) } else { format!("Child processes ({})", children.len()) },
                        p,
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for (cpid, cname, cmem) in &children {
                            if action_btn(ui, &format!("{} ({}) · {:.0}MB", cname, cpid, cmem), false, p) {
                                self.selected_pid = Some(*cpid);
                                self.armed_kill_pid = None;
                            }
                        }
                    });
                }
                if !pid_sockets.is_empty() {
                    if !children.is_empty() {
                        ui.add_space(10.0);
                    }
                    section_heading(
                        ui,
                        "SOCKETS",
                        &if ja { format!("使用中の通信ソケット ({})", pid_sockets.len()) } else { format!("Active sockets ({})", pid_sockets.len()) },
                        p,
                    );
                    ui.add_space(6.0);
                    rule(ui, p);
                    for s in pid_sockets {
                        if catalog_row(ui, &format!("{} {}", s.proto, s.state), &format!("{} → {}", s.local, s.remote), true, p) {
                            ctx.copy_text(s.local.clone());
                            self.notify(if ja { "エンドポイントをコピーしました" } else { "COPIED ENDPOINT" });
                        }
                    }
                }
            });
        }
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
        let ja = self.ja();
        let mode = self.store.settings.perf_mode;

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    RichText::new(format!("{}  ·  {} コア", snap.os_name, snap.logical_cores))
                        .size(10.5)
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
                if mode == PerfVizMode::ThermalsPower {
                    ui.add_space(6.0);
                    for rate in [40.0_f32, 36.0, 31.0, 27.0] {
                        let active = (self.store.settings.electricity_yen_per_kwh - rate).abs() < 0.5;
                        if toggle_btn(ui, &format!("{:.0}円", rate), active, p) {
                            self.store.settings.electricity_yen_per_kwh = rate;
                            self.store.save();
                        }
                    }
                    ui.label(
                        RichText::new(if ja { "電気代単価/kWh:" } else { "RATE/kWh:" })
                            .size(10.0)
                            .color(p.ink_dim),
                    );
                }
            });
        });

        ui.add_space(8.0);

        let plate_h = (ui.available_height() - 44.0).max(280.0);
        let inter = draw_perf_plate(
            ui,
            snap,
            history,
            core_history,
            mode,
            self.store.settings.electricity_yen_per_kwh,
            ja,
            Vec2::new(ui.available_width(), plate_h),
            p,
        );
        self.hover_telemetry = inter.hover_telemetry;
        if let Some(pid) = inter.clicked_pid {
            self.selected_pid = Some(pid);
            self.tab = ActiveTab::Processes;
            self.notify(format!("PID {} を表示しています", pid));
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            for &m in PerfVizMode::all() {
                if typo_switch(ui, m.label(ja), mode == m, p) && mode != m {
                    self.store.settings.perf_mode = m;
                    self.store.save();
                }
                ui.add_space(4.0);
            }
        });
    }

    fn render_performance_inspector(&mut self, ui: &mut egui::Ui, snap: &MonitorSnapshot, p: &Palette) {
        let ja = self.ja();
        let gpu = &snap.gpu;
        let tp = &snap.thermal_power;
        let rate = self.store.settings.electricity_yen_per_kwh;
        let yen_h = (tp.total_watts as f64 / 1000.0) * rate as f64;

        // Hardware & Detailed GPU Specs
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_heading(ui, "01 / HARDWARE", if ja { "ハードウェア・GPU 詳細" } else { "Hardware & GPU details" }, p);
            ui.add_space(6.0);
            rule(ui, p);

            if !snap.detected_model.is_empty() {
                catalog_row(ui, if ja { "機種" } else { "MODEL" }, &snap.detected_model, false, p);
            }
            catalog_row(ui, if ja { "プロセッサ" } else { "PROCESSOR" }, &snap.cpu_brand, false, p);
            catalog_row(
                ui,
                if ja { "コア / 周波数" } else { "CORES / CLK" },
                &format!("{}物理 / {}論理  ·  {} MHz", snap.physical_cores, snap.logical_cores, snap.cpu_freq_mhz),
                false,
                p,
            );
            catalog_row(ui, if ja { "物理メモリ" } else { "MEMORY" }, &format!("{:.2} / {:.2} GB", snap.ram_used_gb, snap.ram_total_gb), false, p);
            catalog_row(ui, "GPU", &gpu.name, false, p);
            if gpu.live_telemetry {
                catalog_row(
                    ui,
                    if ja { "GPU / VRAM" } else { "GPU / VRAM" },
                    &format!("{:.0}%  ·  {:.0} / {:.0} MB", gpu.util_pct, gpu.vram_used_mb, gpu.vram_total_mb),
                    false,
                    p,
                );
                if let (Some(c), Some(m)) = (gpu.clock_core_mhz, gpu.clock_mem_mhz) {
                    catalog_row(ui, if ja { "GPU クロック" } else { "GPU CLOCKS" }, &format!("Core {} MHz · Mem {} MHz", c, m), false, p);
                }
                if let Some(drv) = &gpu.driver_version {
                    let pcie = match (gpu.pcie_gen, gpu.pcie_width) {
                        (Some(g), Some(w)) => format!(" · PCIe {}.0 x{}", g, w),
                        _ => String::new(),
                    };
                    catalog_row(ui, if ja { "ドライバ" } else { "DRIVER" }, &format!("{}{}", drv, pcie), false, p);
                }
            }
            catalog_row(ui, if ja { "稼働時間" } else { "UPTIME" }, &format_duration(snap.uptime_secs), false, p);
        });

        ui.add_space(10.0);

        // Power, Thermals & Electricity Cost Card
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_heading(ui, "02 / POWER & COST", if ja { "消費電力・電気代・センサー" } else { "Power, cost & sensors" }, p);
            ui.add_space(6.0);
            rule(ui, p);

            catalog_row(
                ui,
                if ja { "消費電力" } else { "POWER" },
                &format!("{:.0} W  (GPU {:.0}W · CPU {:.0}W)", tp.total_watts, tp.gpu_watts, tp.cpu_watts),
                false,
                p,
            );
            catalog_row(
                ui,
                if ja { "電気代目安" } else { "COST EST" },
                &format!("¥{:.2}/h · ¥{:.0}/月(8h/日) @{:.0}円", yen_h, yen_h * 8.0 * 30.0, rate),
                false,
                p,
            );
            catalog_row(
                ui,
                if ja { "温度 (CPU/GPU)" } else { "TEMPS" },
                &format!(
                    "CPU {:.0}°C · GPU {}°C",
                    tp.cpu_temp_c,
                    tp.gpu_temp_c.map(|v| format!("{:.0}", v)).unwrap_or_else(|| "—".into())
                ),
                false,
                p,
            );
            catalog_row(
                ui,
                if ja { "ファン" } else { "FANS" },
                &format!(
                    "CPU {} RPM · GPU {}%",
                    tp.cpu_fan_rpm,
                    tp.gpu_fan_pct.map(|v| format!("{:.0}", v)).unwrap_or_else(|| "—".into())
                ),
                false,
                p,
            );
        });

        ui.add_space(10.0);

        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_heading(ui, "03 / ADAPTERS", if ja { "ネットワーク アダプタ" } else { "Network adapters" }, p);
            ui.add_space(6.0);
            rule(ui, p);
            for n in snap.networks.iter().take(5) {
                catalog_row(
                    ui,
                    &truncate_str(&n.name, 14),
                    &format!(
                        "↓ {}  ↑ {}  (累計 {:.0}/{:.0} MB)",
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
    // TAB 3: HARDWARE (Top-Level Interactive Visual Cutaway + Focused Part Inspector)
    // -----------------------------------------------------------------------
    fn render_hardware_stage(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        snap: &MonitorSnapshot,
        p: &Palette,
    ) {
        let ja = self.ja();
        let (drives, net_adapters) = self
            .device_inv
            .lock()
            .map(|d| (d.physical_drives.clone(), d.net_adapters.clone()))
            .unwrap_or_default();

        let size = ui.available_size();
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(size.x.max(260.0), size.y.max(260.0)),
            Sense::click(),
        );
        let painter = ui.painter_at(rect);
        let hover_pos = resp.hover_pos();
        let clicked_pos = if resp.clicked() {
            resp.interact_pointer_pos().or(hover_pos)
        } else {
            None
        };

        let anim_time = ui.input(|i| i.time);
        ctx.request_repaint_after(Duration::from_millis(33));

        let cctx = ChassisContext {
            snap,
            drives: &drives,
            net_adapters: &net_adapters,
            yen_per_kwh: self.store.settings.electricity_yen_per_kwh,
            anim_time,
            selected_part: self.selected_chassis_part,
            hover_pos,
            clicked_pos,
            ja,
            p,
        };
        let inter = draw_chassis_stage(&painter, rect, self.store.settings.chassis_form, &cctx);
        self.hover_telemetry = inter.hover_telemetry;
        if inter.hovered_part.is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if let Some(part) = inter.clicked_part {
            if self.selected_chassis_part == Some(part) {
                self.selected_chassis_part = None;
            } else {
                self.selected_chassis_part = Some(part);
            }
        }
    }

    fn render_hardware_inspector(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        snap: &MonitorSnapshot,
        history: &VecDeque<SystemHistoryPoint>,
        p: &Palette,
    ) {
        let ja = self.ja();
        let gpu = &snap.gpu;
        let tp = &snap.thermal_power;
        let rate = self.store.settings.electricity_yen_per_kwh;
        let yen_h = (tp.total_watts as f64 / 1000.0) * rate as f64;
        let (drives, net_adapters) = self
            .device_inv
            .lock()
            .map(|d| (d.physical_drives.clone(), d.net_adapters.clone()))
            .unwrap_or_default();

        // If a specific component is clicked, display ONLY that component's deep-dive!
        if let Some(part) = self.selected_chassis_part {
            adaptive_section_frame(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(part.label(ja))
                            .size(15.0)
                            .strong()
                            .color(p.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if compact_btn(ui, if ja { "× 閉じる" } else { "× CLOSE" }, p) {
                            self.selected_chassis_part = None;
                        }
                        if part == ChassisPart::Network {
                            if compact_btn(ui, if ja { "ネットワークへ →" } else { "NETWORK →" }, p) {
                                self.tab = ActiveTab::Devices;
                                self.device_cat = DeviceCategory::Network;
                            }
                        } else if let Some(target) = part.target_perf_mode() {
                            if compact_btn(ui, if ja { "グラフ詳細 →" } else { "DETAILS →" }, p) {
                                self.store.settings.perf_mode = target;
                                self.store.save();
                                self.tab = ActiveTab::Performance;
                            }
                        }
                    });
                });
                ui.add_space(6.0);
                rule(ui, p);
                ui.add_space(6.0);

                match part {
                    ChassisPart::Cpu => {
                        let cpu_vals: Vec<f32> = history.iter().map(|h| h.cpu_pct).collect();
                        draw_mini_sparkline(
                            ui,
                            if ja { "CPU 使用率推移" } else { "CPU LOAD" },
                            &format!("{:.1}%", snap.cpu_total_pct),
                            &cpu_vals,
                            100.0,
                            p,
                        );
                        ui.add_space(8.0);
                        catalog_row(ui, if ja { "モデル" } else { "MODEL" }, &snap.cpu_brand, true, p);
                        catalog_row(
                            ui,
                            if ja { "コア / スレッド" } else { "CORES" },
                            &format!("{} 物理 / {} 論理", snap.physical_cores, snap.logical_cores),
                            false,
                            p,
                        );
                        catalog_row(
                            ui,
                            if ja { "動作クロック" } else { "CLOCK" },
                            &format!("{} MHz ({:.2} GHz)", snap.cpu_freq_mhz, snap.cpu_freq_mhz as f64 / 1000.0),
                            false,
                            p,
                        );
                        catalog_row(
                            ui,
                            if ja { "温度" } else { "TEMP" },
                            &format!("{:.1} °C", tp.cpu_temp_c),
                            false,
                            p,
                        );
                        catalog_row(
                            ui,
                            if ja { "消費電力" } else { "POWER" },
                            &format!("{:.1} W", tp.cpu_watts),
                            false,
                            p,
                        );
                        if tp.cpu_fan_rpm > 0 {
                            catalog_row(
                                ui,
                                if ja { "冷却ファン" } else { "COOLER" },
                                &format!("{} RPM", tp.cpu_fan_rpm),
                                false,
                                p,
                            );
                        }

                        ui.add_space(10.0);
                        section_heading(ui, "TOP CPU PROCESSES", if ja { "CPU 上位プロセス" } else { "Top CPU Processes" }, p);
                        ui.add_space(4.0);
                        let mut by_cpu: Vec<_> = snap.processes.iter().collect();
                        by_cpu.sort_by(|a, b| b.cpu_pct.partial_cmp(&a.cpu_pct).unwrap_or(std::cmp::Ordering::Equal));
                        for pr in by_cpu.iter().take(5) {
                            if catalog_row(
                                ui,
                                &truncate_str(&pr.name, 14),
                                &format!("{:.1}%  ·  {:.0} MB  ·  PID {}", pr.cpu_pct, pr.memory_mb, pr.pid),
                                true,
                                p,
                            ) {
                                self.selected_pid = Some(pr.pid);
                                self.tab = ActiveTab::Processes;
                            }
                        }
                    }
                    ChassisPart::Gpu => {
                        let gpu_vals: Vec<f32> = history.iter().map(|h| h.gpu_pct).collect();
                        draw_mini_sparkline(
                            ui,
                            if ja { "GPU 使用率推移" } else { "GPU LOAD" },
                            &format!("{:.1}%", gpu.util_pct),
                            &gpu_vals,
                            100.0,
                            p,
                        );
                        ui.add_space(8.0);
                        if catalog_row(ui, if ja { "モデル" } else { "MODEL" }, &gpu.name, true, p) {
                            ctx.copy_text(gpu.name.clone());
                            self.notify(if ja { "GPU 名をコピーしました" } else { "COPIED GPU NAME" });
                        }
                        if gpu.vram_total_mb > 0.0 {
                            let vp = (gpu.vram_used_mb / gpu.vram_total_mb * 100.0).clamp(0.0, 100.0);
                            catalog_row(
                                ui,
                                "VRAM",
                                &format!("{:.0} / {:.0} MB ({:.1}%)", gpu.vram_used_mb, gpu.vram_total_mb, vp),
                                false,
                                p,
                            );
                        }
                        catalog_row(
                            ui,
                            if ja { "エンジン" } else { "ENGINES" },
                            &format!(
                                "3D {:.0}% · Copy {:.0}% · Dec {:.0}% · Enc {:.0}%",
                                gpu.engine_3d_pct, gpu.engine_copy_pct, gpu.engine_decode_pct, gpu.engine_encode_pct
                            ),
                            false,
                            p,
                        );
                        if let (Some(c), Some(m)) = (gpu.clock_core_mhz, gpu.clock_mem_mhz) {
                            catalog_row(ui, if ja { "クロック" } else { "CLOCKS" }, &format!("Core {} MHz · Mem {} MHz", c, m), false, p);
                        }
                        if let Some(t) = gpu.temp_c {
                            catalog_row(ui, if ja { "温度" } else { "TEMP" }, &format!("{:.0} °C", t), false, p);
                        }
                        if let Some(f) = gpu.fan_pct {
                            catalog_row(ui, if ja { "ファン" } else { "FAN" }, &format!("{:.0}%", f), false, p);
                        }
                        let pwr_s = match (gpu.power_w, gpu.power_limit_w) {
                            (Some(w), Some(l)) => format!("{:.1} W / 上限 {:.0} W", w, l),
                            (Some(w), None) => format!("{:.1} W", w),
                            _ => format!("{:.1} W", tp.gpu_watts),
                        };
                        catalog_row(ui, if ja { "消費電力" } else { "POWER" }, &pwr_s, false, p);
                        if let Some(drv) = &gpu.driver_version {
                            let pcie = match (gpu.pcie_gen, gpu.pcie_width) {
                                (Some(g), Some(w)) => format!("  ·  PCIe {}.0 x{}", g, w),
                                _ => String::new(),
                            };
                            catalog_row(ui, if ja { "ドライバ" } else { "DRIVER" }, &format!("{}{}", drv, pcie), false, p);
                        }

                        ui.add_space(10.0);
                        section_heading(ui, "TOP GPU PROCESSES", if ja { "GPU 上位プロセス" } else { "Top GPU Processes" }, p);
                        ui.add_space(4.0);
                        let mut by_gpu: Vec<_> = snap
                            .processes
                            .iter()
                            .filter(|pr| pr.gpu_pct > 0.05 || pr.gpu_mem_mb >= 1.0)
                            .collect();
                        by_gpu.sort_by(|a, b| {
                            b.gpu_pct
                                .partial_cmp(&a.gpu_pct)
                                .unwrap_or(std::cmp::Ordering::Equal)
                                .then_with(|| b.gpu_mem_mb.partial_cmp(&a.gpu_mem_mb).unwrap_or(std::cmp::Ordering::Equal))
                        });
                        if by_gpu.is_empty() {
                            ui.label(RichText::new(if ja { "稼働中の GPU プロセスなし" } else { "No active GPU processes" }).size(10.5).color(p.ink_dim));
                        } else {
                            for pr in by_gpu.iter().take(5) {
                                if catalog_row(
                                    ui,
                                    &truncate_str(&pr.name, 14),
                                    &format!("GPU {:.1}%  ·  VRAM {:.0} MB", pr.gpu_pct, pr.gpu_mem_mb),
                                    true,
                                    p,
                                ) {
                                    self.selected_pid = Some(pr.pid);
                                    self.tab = ActiveTab::Processes;
                                }
                            }
                        }
                    }
                    ChassisPart::Ram => {
                        let ram_vals: Vec<f32> = history.iter().map(|h| h.ram_pct).collect();
                        let ram_pct = if snap.ram_total_gb > 0.0 {
                            snap.ram_used_gb / snap.ram_total_gb * 100.0
                        } else {
                            0.0
                        };
                        draw_mini_sparkline(
                            ui,
                            if ja { "メモリ使用率推移" } else { "MEMORY LOAD" },
                            &format!("{:.1}%", ram_pct),
                            &ram_vals,
                            100.0,
                            p,
                        );
                        ui.add_space(8.0);
                        catalog_row(ui, if ja { "使用中 / 合計" } else { "USED / TOTAL" }, &format!("{:.2} / {:.2} GB ({:.1}%)", snap.ram_used_gb, snap.ram_total_gb, ram_pct), false, p);
                        catalog_row(ui, if ja { "空きメモリ" } else { "AVAILABLE" }, &format!("{:.2} GB", (snap.ram_total_gb - snap.ram_used_gb).max(0.0)), false, p);
                        catalog_row(ui, if ja { "スワップ" } else { "SWAP" }, &format!("{:.2} / {:.2} GB", snap.swap_used_gb, snap.swap_total_gb), false, p);

                        ui.add_space(10.0);
                        section_heading(ui, "TOP MEMORY PROCESSES", if ja { "メモリ上位プロセス" } else { "Top Memory Processes" }, p);
                        ui.add_space(4.0);
                        let mut by_mem: Vec<_> = snap.processes.iter().collect();
                        by_mem.sort_by(|a, b| b.memory_mb.partial_cmp(&a.memory_mb).unwrap_or(std::cmp::Ordering::Equal));
                        for pr in by_mem.iter().take(6) {
                            if catalog_row(
                                ui,
                                &truncate_str(&pr.name, 14),
                                &format!("{:.1} MB  ·  PID {}", pr.memory_mb, pr.pid),
                                true,
                                p,
                            ) {
                                self.selected_pid = Some(pr.pid);
                                self.tab = ActiveTab::Processes;
                            }
                        }
                    }
                    ChassisPart::Storage | ChassisPart::Hdd => {
                        catalog_row(
                            ui,
                            if ja { "読込 / 書込" } else { "READ / WRITE" },
                            &format!("R {}  ·  W {}", format_rate_kbs(snap.disk_read_kbs), format_rate_kbs(snap.disk_write_kbs)),
                            false,
                            p,
                        );
                        if !drives.is_empty() {
                            ui.add_space(8.0);
                            section_heading(ui, "PHYSICAL DRIVES", if ja { "搭載ドライブ" } else { "Physical Drives" }, p);
                            ui.add_space(4.0);
                            for d in &drives {
                                let t = d.temp_c.map(|v| format!(" · {:.0}°C", v)).unwrap_or_default();
                                let sz = if d.size_gb > 0.0 { format!(" · {:.0} GB", d.size_gb) } else { String::new() };
                                catalog_row(
                                    ui,
                                    d.media_type.label(),
                                    &format!("{}{}{} ({})", d.model, sz, t, d.health),
                                    false,
                                    p,
                                );
                            }
                        }
                        ui.add_space(8.0);
                        section_heading(ui, "VOLUMES", if ja { "パーティション容量" } else { "Volumes" }, p);
                        ui.add_space(4.0);
                        for v in &snap.disks {
                            let pct = if v.total_gb > 0.0 { v.used_gb / v.total_gb * 100.0 } else { 0.0 };
                            catalog_row(
                                ui,
                                &v.mount,
                                &format!("{:.0} / {:.0} GB ({:.0}%)  ·  {}", v.used_gb, v.total_gb, pct, v.fs),
                                false,
                                p,
                            );
                        }
                    }
                    ChassisPart::Psu | ChassisPart::Battery => {
                        let w_vals: Vec<f32> = history.iter().map(|h| h.total_watts).collect();
                        let w_max = w_vals.iter().copied().fold(250.0_f32, f32::max);
                        draw_mini_sparkline(
                            ui,
                            if ja { "消費電力推移" } else { "POWER DRAW" },
                            &format!("{:.0} W", tp.total_watts),
                            &w_vals,
                            w_max,
                            p,
                        );
                        ui.add_space(8.0);
                        catalog_row(ui, if ja { "総消費電力" } else { "TOTAL" }, &format!("{:.1} W", tp.total_watts), false, p);
                        catalog_row(ui, "GPU / CPU / 他", &format!("{:.0}W / {:.0}W / {:.0}W", tp.gpu_watts, tp.cpu_watts, tp.system_misc_watts), false, p);
                        catalog_row(ui, if ja { "電気代 (1時間)" } else { "HOURLY COST" }, &format!("¥{:.2} / h (@{:.0}円/kWh)", yen_h, rate), false, p);
                        catalog_row(ui, if ja { "電気代 (月8h/日)" } else { "MONTHLY (8H/D)" }, &format!("¥{:.0} / 月 (¥{:.1} / 日)", yen_h * 8.0 * 30.0, yen_h * 8.0), false, p);
                        catalog_row(ui, if ja { "セッション累計" } else { "SESSION" }, &format!("{:.2} Wh", tp.session_wh), false, p);
                        if let Some(bp) = tp.battery_pct {
                            catalog_row(ui, if ja { "バッテリー" } else { "BATTERY" }, &format!("{:.0}% ({})", bp, if tp.battery_charging { "充電中 / AC" } else { "バッテリー駆動" }), false, p);
                        }
                    }
                    ChassisPart::Network => {
                        catalog_row(
                            ui,
                            if ja { "現在速度" } else { "LIVE RATE" },
                            &format!("↓ {}  ·  ↑ {}", format_rate_kbs(snap.net_rx_kbs), format_rate_kbs(snap.net_tx_kbs)),
                            false,
                            p,
                        );
                        catalog_row(ui, if ja { "ソケット数" } else { "SOCKETS" }, &format!("{}", snap.sockets.len()), false, p);
                        for na in net_adapters.iter().filter(|a| a.connected).take(4) {
                            ui.add_space(6.0);
                            catalog_row(ui, if na.is_wifi { "Wi-Fi" } else { "有線LAN" }, &na.name, false, p);
                            if let Some(s) = &na.ssid {
                                let sig = na.signal_pct.map(|v| format!(" ({}%)", v)).unwrap_or_default();
                                catalog_row(ui, "SSID", &format!("{}{}", s, sig), false, p);
                            }
                            if !na.ipv4.is_empty() {
                                if catalog_row(ui, "IPv4", &na.ipv4, true, p) {
                                    ctx.copy_text(na.ipv4.clone());
                                    self.notify(if ja { "IPv4 をコピーしました" } else { "COPIED IPV4" });
                                }
                            }
                            if !na.link_speed.is_empty() {
                                catalog_row(ui, if ja { "リンク速度" } else { "LINK" }, &na.link_speed, false, p);
                            }
                            if !na.mac.is_empty() {
                                catalog_row(ui, "MAC", &na.mac, true, p);
                            }
                        }
                    }
                    ChassisPart::FrontFans | ChassisPart::RearFan => {
                        section_heading(ui, "COOLING FANS", if ja { "冷却ファン" } else { "Cooling Fans" }, p);
                        ui.add_space(4.0);
                        for f in &tp.fans {
                            let val = match (f.rpm, f.pct) {
                                (Some(r), Some(pct)) => format!("{} RPM ({:.0}%)", r, pct),
                                (Some(r), None) => format!("{} RPM", r),
                                (None, Some(pct)) => format!("{:.0}%", pct),
                                (None, None) => "—".into(),
                            };
                            catalog_row(ui, &truncate_str(&f.label, 14), &val, false, p);
                        }
                        ui.add_space(8.0);
                        section_heading(ui, "TEMPERATURES", if ja { "各部温度" } else { "Temperatures" }, p);
                        ui.add_space(4.0);
                        for t in &tp.temps {
                            catalog_row(ui, &truncate_str(&t.label, 14), &format!("{:.1} °C", t.temp_c), false, p);
                        }
                    }
                }
            });
            return;
        }

        // Default when NO part is selected: crisp, minimal machine summary (NO clutter!)
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_heading(
                ui,
                "SYSTEM SUMMARY",
                if ja { "システム概要" } else { "System Summary" },
                p,
            );
            ui.add_space(6.0);
            rule(ui, p);
            if !snap.detected_model.is_empty() {
                catalog_row(ui, if ja { "機種" } else { "MODEL" }, &snap.detected_model, false, p);
            }
            catalog_row(ui, if ja { "形状" } else { "FORM" }, self.store.settings.chassis_form.resolve().label(ja), false, p);
            catalog_row(ui, "CPU", &format!("{:.1}%  ·  {:.0}°C  ·  {} MHz", snap.cpu_total_pct, tp.cpu_temp_c, snap.cpu_freq_mhz), false, p);
            catalog_row(ui, "GPU", &format!("{:.1}%  ·  {}°C", gpu.util_pct, gpu.temp_c.map(|v| format!("{:.0}", v)).unwrap_or_else(|| "—".into())), false, p);
            catalog_row(ui, if ja { "メモリ" } else { "MEMORY" }, &format!("{:.1} / {:.1} GB", snap.ram_used_gb, snap.ram_total_gb), false, p);
            catalog_row(ui, if ja { "消費電力" } else { "POWER" }, &format!("{:.0} W  ·  ¥{:.2}/h", tp.total_watts, yen_h), false, p);
            catalog_row(ui, if ja { "稼働時間" } else { "UPTIME" }, &format_duration(snap.uptime_secs), false, p);
        });
    }

    // -----------------------------------------------------------------------
    // TAB 4: DEVICES & ADAPTERS (Interactive USB / Bluetooth / Audio / Display / Input / Gaming + Network)
    // -----------------------------------------------------------------------
    fn render_devices_view(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        snap: &MonitorSnapshot,
        p: &Palette,
    ) {
        let ja = self.ja();
        let inv = self
            .device_inv
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default();

        // 1. Top Toolbar: Category Filter Pills with Live Counts + Rescan + Device Manager
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(5.0, 4.0);
            for &cat in DeviceCategory::all() {
                let count = if cat == DeviceCategory::All {
                    inv.devices.len()
                } else {
                    inv.devices.iter().filter(|d| d.category == cat).count()
                };
                let lbl = if count > 0 {
                    format!("{} ({})", cat.label(ja), count)
                } else {
                    cat.label(ja).to_string()
                };
                if toggle_btn(ui, &lbl, self.device_cat == cat, p) {
                    self.device_cat = cat;
                    self.selected_device_id = None;
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_btn(
                    ui,
                    if inv.scanning {
                        if ja { "スキャン中..." } else { "SCANNING..." }
                    } else if ja {
                        "再スキャン"
                    } else {
                        "RESCAN"
                    },
                    inv.scanning,
                    p,
                ) && !inv.scanning
                {
                    trigger_device_scan(self.device_inv.clone(), ctx.clone());
                }
                if action_btn(
                    ui,
                    if ja { "OS 設定" } else { "OS SETTINGS" },
                    false,
                    p,
                ) {
                    open_os_settings_for_category(self.device_cat);
                }
                if action_btn(
                    ui,
                    if cfg!(windows) {
                        if ja { "デバイスマネージャー" } else { "DEV MGMT" }
                    } else if ja {
                        "システム情報"
                    } else {
                        "SYS INFO"
                    },
                    false,
                    p,
                ) {
                    open_device_manager();
                }
            });
        });

        ui.add_space(8.0);

        // 2. Category-Specific Interactive Stage Widgets!
        match self.device_cat {
            DeviceCategory::Network => {
                // Interactive Network Utility Strip (Ping Latency Test + DNS Flush + Active Adapters)
                adaptive_section_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Ping:").size(11.0).color(p.ink_dim));
                        ui.add(
                            TextEdit::singleline(&mut self.ping_host_input)
                                .font(FontId::monospace(11.0))
                                .desired_width(136.0)
                                .hint_text("1.1.1.1"),
                        );
                        if action_btn(
                            ui,
                            if inv.ping.running {
                                if ja { "測定中..." } else { "PINGING..." }
                            } else if ja {
                                "疎通テスト"
                            } else {
                                "PING"
                            },
                            inv.ping.running,
                            p,
                        ) && !inv.ping.running
                        {
                            run_ping_test(self.device_inv.clone(), self.ping_host_input.clone(), ctx.clone());
                        }
                        if !inv.ping.summary.is_empty() {
                            let col = if inv.ping.latency_ms.is_some() { p.accent } else if inv.ping.running { p.ink_mid } else { p.danger };
                            ui.label(RichText::new(&inv.ping.summary).monospace().size(11.0).strong().color(col));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if action_btn(ui, if ja { "DNS キャッシュクリア" } else { "FLUSH DNS" }, false, p) {
                                match flush_dns_cache() {
                                    Ok(m) => self.notify(m),
                                    Err(e) => self.notify(e),
                                }
                            }
                            ui.label(
                                RichText::new(format!(
                                    "↓ {}  ·  ↑ {}  ·  {} sockets",
                                    format_rate_kbs(snap.net_rx_kbs),
                                    format_rate_kbs(snap.net_tx_kbs),
                                    snap.sockets.len()
                                ))
                                .monospace()
                                .size(10.5)
                                .color(p.ink_mid),
                            );
                        });
                    });

                    // Active network adapters quick strip (clickable to inspect/copy IP)
                    if !inv.net_adapters.is_empty() {
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            for na in inv.net_adapters.iter().filter(|a| a.connected).take(4) {
                                let tag = if na.is_wifi {
                                    format!(
                                        "Wi-Fi {} · {}{}",
                                        na.ssid.as_deref().unwrap_or(&na.name),
                                        if na.ipv4.is_empty() { "—" } else { &na.ipv4 },
                                        na.signal_pct.map(|s| format!(" ({}%)", s)).unwrap_or_default()
                                    )
                                } else {
                                    format!(
                                        "LAN {} · {} · {}",
                                        na.name,
                                        if na.ipv4.is_empty() { "—" } else { &na.ipv4 },
                                        na.link_speed
                                    )
                                };
                                let id = format!("NET:{}", na.name);
                                let sel = self.selected_device_id.as_deref() == Some(id.as_str());
                                if toggle_btn(ui, &tag, sel, p) {
                                    self.selected_device_id = Some(id);
                                }
                            }
                        });
                    }
                });
                ui.add_space(8.0);

                // Split: Left = Full Live TCP/UDP Sockets DataGrid, Right = Selected Adapter / Throughput Inspector
                let split_h = ui.available_height().max(220.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), split_h),
                    Layout::left_to_right(Align::Min),
                    |ui| {
                        let total_w = ui.available_width();
                        let left_w = (total_w * 0.62).max(320.0);
                        let right_w = (total_w - left_w - 12.0).max(240.0);

                        ui.vertical(|ui| {
                            ui.set_width(left_w);
                            ui.set_height(split_h);
                            self.render_network_left(ui, ctx, snap, p);
                        });
                        ui.add_space(12.0);
                        ui.vertical(|ui| {
                            ui.set_width(right_w);
                            ui.set_height(split_h);
                            ScrollArea::vertical()
                                .id_salt("devices_net_insp_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    if let Some(sel_id) = &self.selected_device_id {
                                        if let Some(dev) = inv.devices.iter().find(|d| &d.id == sel_id) {
                                            self.render_device_detail_card(ui, ctx, dev, p);
                                            ui.add_space(10.0);
                                        }
                                    }
                                    self.render_network_inspector(ui, snap, p);
                                });
                        });
                    },
                );
                return;
            }
            DeviceCategory::Display if !inv.monitors.is_empty() => {
                // Interactive Multi-Monitor Spatial Layout Canvas!
                adaptive_section_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        section_heading(ui, "MULTI-DISPLAY LAYOUT", if ja { "ディスプレイ配置プレビュー" } else { "Display Arrangement" }, p);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{} 台接続中", inv.monitors.len()))
                                    .monospace()
                                    .size(10.0)
                                    .color(p.ink_dim),
                            );
                        });
                    });
                    ui.add_space(6.0);
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 126.0), Sense::click());
                    let pt = ui.painter_at(rect);
                    pt.rect(rect.shrink(0.5), Rounding::same(p.radius), p.well, Stroke::new(1.0_f32, p.hairline));
                    let hover = resp.hover_pos();
                    let clicked = if resp.clicked() { resp.interact_pointer_pos().or(hover) } else { None };
                    if let Some(id) = draw_monitor_arrangement(&pt, rect.shrink(12.0), &inv.monitors, self.selected_device_id.as_deref(), hover, clicked, p) {
                        self.selected_device_id = Some(id);
                    }
                });
                ui.add_space(8.0);
            }
            DeviceCategory::Input => {
                // Interactive Mouse Polling Rate (Hz) & Key Input Test Pad!
                adaptive_section_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        section_heading(ui, "INPUT TEST PAD", if ja { "マウス ポーリングレート (Hz) ＆ キーテスト" } else { "Mouse Polling Rate & Key Tester" }, p);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{:.0} Hz  ·  KEY: {}",
                                    self.mouse_poll_hz,
                                    if self.last_key_pressed.is_empty() { "—" } else { &self.last_key_pressed }
                                ))
                                .monospace()
                                .size(11.0)
                                .strong()
                                .color(p.accent),
                            );
                        });
                    });
                    ui.add_space(6.0);
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 88.0), Sense::hover());
                    let pt = ui.painter_at(rect);
                    pt.rect(rect.shrink(0.5), Rounding::same(p.radius), p.well, Stroke::new(1.0_f32, if resp.hovered() { p.accent } else { p.hairline }));
                    if let Some(pos) = resp.hover_pos() {
                        ctx.request_repaint();
                        if self.mouse_last_pos != Some(pos) {
                            self.mouse_last_pos = Some(pos);
                            let now = Instant::now();
                            self.mouse_poll_times.push_back(now);
                            while let Some(&front) = self.mouse_poll_times.front() {
                                if now.duration_since(front) > Duration::from_millis(500) {
                                    self.mouse_poll_times.pop_front();
                                } else {
                                    break;
                                }
                            }
                            if self.mouse_poll_times.len() >= 2 {
                                let span = now.duration_since(*self.mouse_poll_times.front().unwrap()).as_secs_f32().max(0.05);
                                self.mouse_poll_hz = ((self.mouse_poll_times.len() - 1) as f32 / span).min(8000.0);
                            }
                        }
                        pt.circle_stroke(pos, 10.0, Stroke::new(1.4_f32, p.accent));
                        pt.line_segment([Pos2::new(rect.min.x, pos.y), Pos2::new(rect.max.x, pos.y)], Stroke::new(0.7_f32, with_alpha(p.accent, 90)));
                        pt.line_segment([Pos2::new(pos.x, rect.min.y), Pos2::new(pos.x, rect.max.y)], Stroke::new(0.7_f32, with_alpha(p.accent, 90)));
                    }
                    ctx.input(|i| {
                        for ev in &i.events {
                            if let egui::Event::Key { key, pressed: true, .. } = ev {
                                self.last_key_pressed = format!("{:?}", key);
                            }
                        }
                    });
                    pt.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        if ja { "このエリア内でマウスを動かすとリアルタイム計測します" } else { "Move mouse here to measure live polling rate (Hz) & press any key" },
                        FontId::proportional(10.5),
                        p.ink_dim,
                    );
                });
                ui.add_space(8.0);
            }
            DeviceCategory::Gaming => {
                // Live XInput Gamepad Interactive Visualizer + Rumble Test!
                let pads = poll_xinput_gamepads();
                if !pads.is_empty() {
                    ctx.request_repaint_after(Duration::from_millis(16));
                }
                adaptive_section_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        section_heading(ui, "LIVE GAMEPAD TESTER", if ja { "コントローラ ライブテスター (XInput)" } else { "Live Gamepad Tester (XInput)" }, p);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{} 台アクティブ", pads.len()))
                                    .monospace()
                                    .size(10.5)
                                    .color(if pads.is_empty() { p.ink_dim } else { p.accent }),
                            );
                        });
                    });
                    ui.add_space(6.0);
                    if pads.is_empty() {
                        ui.label(
                            RichText::new(if ja {
                                "XInput 対応コントローラを接続すると、スティック・トリガー・ボタン入力とバイブレーションテストがここに表示されます。"
                            } else {
                                "Connect an XInput controller (Xbox / compatible) to test sticks, triggers, buttons, battery & rumble live."
                            })
                            .size(11.0)
                            .color(p.ink_dim),
                        );
                    } else {
                        for pad in &pads {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("CONTROLLER #{}  ·  {}", pad.slot + 1, pad.battery_label))
                                        .monospace()
                                        .size(11.0)
                                        .strong()
                                        .color(p.ink),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if action_btn(ui, if ja { "バイブレーションテスト" } else { "RUMBLE TEST" }, false, p) {
                                        rumble_xinput_gamepad(pad.slot);
                                        self.notify(if ja { "振動テストを送信しました" } else { "RUMBLE PULSE SENT" });
                                    }
                                });
                            });
                            ui.add_space(4.0);
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 92.0), Sense::hover());
                            draw_gamepad_telemetry(&ui.painter_at(rect), rect, pad, p);
                            ui.add_space(4.0);
                        }
                    }
                });
                ui.add_space(8.0);
            }
            DeviceCategory::Audio => {
                ui.horizontal(|ui| {
                    if action_btn(ui, if ja { "テスト音を再生" } else { "PLAY TEST CHIME" }, false, p) {
                        play_audio_test_tone();
                        self.notify(if ja { "システムテスト音を再生しました" } else { "PLAYED TEST TONE" });
                    }
                    if action_btn(ui, if ja { "サウンド設定を開く" } else { "SOUND SETTINGS" }, false, p) {
                        open_os_settings_for_category(DeviceCategory::Audio);
                    }
                });
                ui.add_space(6.0);
            }
            _ => {}
        }

        // 3. Master-Detail Split: Left = Searchable Device List, Right = Selected Device Inspector + Plug/Unplug Log
        let split_h = ui.available_height().max(220.0);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), split_h),
            Layout::left_to_right(Align::Min),
            |ui| {
                let total_w = ui.available_width();
                let left_w = (total_w * 0.58).max(300.0);
                let right_w = (total_w - left_w - 12.0).max(240.0);

                // Left: Search + Device Table
                ui.vertical(|ui| {
                    ui.set_width(left_w);
                    ui.set_height(split_h);
                    ui.horizontal(|ui| {
                        ui.add(
                            TextEdit::singleline(&mut self.device_query)
                                .font(FontId::proportional(11.5))
                                .desired_width((left_w - 110.0).max(120.0))
                                .hint_text(if ja { "機器名・メーカー・VID/PID で検索..." } else { "Search device, vendor, VID/PID..." }),
                        );
                        if !self.device_query.is_empty() && compact_btn(ui, "×", p) {
                            self.device_query.clear();
                        }
                    });
                    ui.add_space(6.0);

                    let q = self.device_query.trim().to_lowercase();
                    let filtered: Vec<&DeviceEntry> = inv
                        .devices
                        .iter()
                        .filter(|d| {
                            if self.device_cat != DeviceCategory::All && d.category != self.device_cat {
                                return false;
                            }
                            if q.is_empty() {
                                return true;
                            }
                            d.name.to_lowercase().contains(&q)
                                || d.manufacturer.to_lowercase().contains(&q)
                                || d.sub_kind.to_lowercase().contains(&q)
                                || d.vid_pid.as_deref().unwrap_or("").to_lowercase().contains(&q)
                        })
                        .collect();

                    egui::Frame::none()
                        .fill(p.card)
                        .stroke(Stroke::new(1.0_f32, p.hairline))
                        .rounding(Rounding::same(p.card_radius))
                        .inner_margin(egui::Margin::same(1.0))
                        .show(ui, |ui| {
                            let w = ui.available_width();
                            let row_h = 34.0_f32;
                            ScrollArea::vertical()
                                .id_salt("devices_list_scroll")
                                .auto_shrink([false, false])
                                .show_rows(ui, row_h, filtered.len().max(1), |ui, range| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    if filtered.is_empty() {
                                        ui.add_space(24.0);
                                        ui.vertical_centered(|ui| {
                                            ui.label(
                                                RichText::new(if inv.scanning {
                                                    if ja { "機器を検出中..." } else { "Scanning devices..." }
                                                } else if ja {
                                                    "該当する機器が見つかりませんでした"
                                                } else {
                                                    "No matching devices found"
                                                })
                                                .size(11.5)
                                                .color(p.ink_dim),
                                            );
                                        });
                                        return;
                                    }
                                    for idx in range {
                                        let Some(dev) = filtered.get(idx) else { continue };
                                        let is_sel = self.selected_device_id.as_deref() == Some(dev.id.as_str());
                                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::click());
                                        if resp.hovered() {
                                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        if resp.clicked() {
                                            self.selected_device_id = Some(dev.id.clone());
                                        }
                                        let pt = ui.painter_at(rect);
                                        if is_sel {
                                            pt.rect_filled(rect, Rounding::ZERO, p.selected_row);
                                        } else if resp.hovered() {
                                            pt.rect_filled(rect, Rounding::ZERO, p.hover);
                                        } else if idx % 2 == 1 {
                                            pt.rect_filled(rect, Rounding::ZERO, p.row_alt);
                                        }
                                        // Status indicator bar on left
                                        pt.rect_filled(
                                            Rect::from_min_size(Pos2::new(rect.min.x + 2.0, rect.min.y + 7.0), Vec2::new(3.0, row_h - 14.0)),
                                            Rounding::same(1.5),
                                            if dev.connected { p.accent } else { p.hairline },
                                        );
                                        pt.text(
                                            Pos2::new(rect.min.x + 12.0, rect.min.y + 11.5),
                                            Align2::LEFT_CENTER,
                                            truncate_str(&dev.name, 42),
                                            FontId::proportional(11.5),
                                            p.ink,
                                        );
                                        let sub = match (&dev.vid_pid, dev.battery_pct) {
                                            (Some(vp), Some(b)) => format!("{}  ·  {}  ·  BAT {}%", dev.sub_kind, vp, b),
                                            (Some(vp), None) => format!("{}  ·  {}  ·  {}", dev.sub_kind, dev.manufacturer, vp),
                                            (None, Some(b)) => format!("{}  ·  {}  ·  BAT {}%", dev.sub_kind, dev.manufacturer, b),
                                            (None, None) => format!("{}  ·  {}", dev.sub_kind, dev.manufacturer),
                                        };
                                        pt.text(
                                            Pos2::new(rect.min.x + 12.0, rect.max.y - 9.0),
                                            Align2::LEFT_CENTER,
                                            truncate_str(&sub, 50),
                                            FontId::monospace(8.5),
                                            p.ink_dim,
                                        );
                                        let badge = if let Some(b) = dev.battery_pct {
                                            format!("{}%", b)
                                        } else {
                                            dev.status.clone()
                                        };
                                        pt.text(
                                            Pos2::new(rect.max.x - 10.0, rect.center().y),
                                            Align2::RIGHT_CENTER,
                                            badge,
                                            FontId::monospace(9.5),
                                            if dev.connected { p.accent } else { p.ink_dim },
                                        );
                                        pt.line_segment(
                                            [rect.left_bottom(), rect.right_bottom()],
                                            Stroke::new(0.8_f32, with_alpha(p.hairline, 110)),
                                        );
                                    }
                                });
                        });
                });

                ui.add_space(12.0);

                // Right: Selected Device Inspector + Live Plug/Unplug History
                ui.vertical(|ui| {
                    ui.set_width(right_w);
                    ui.set_height(split_h);
                    ScrollArea::vertical()
                        .id_salt("devices_detail_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let selected = self
                                .selected_device_id
                                .as_deref()
                                .and_then(|id| inv.devices.iter().find(|d| d.id == id))
                                .or_else(|| {
                                    inv.devices
                                        .iter()
                                        .find(|d| self.device_cat == DeviceCategory::All || d.category == self.device_cat)
                                });
                            if let Some(dev) = selected {
                                self.render_device_detail_card(ui, ctx, dev, p);
                            } else {
                                adaptive_section_frame(p).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    section_heading(ui, "DEVICE INSPECTOR", if ja { "機器詳細" } else { "Device Inspector" }, p);
                                    ui.add_space(6.0);
                                    ui.label(RichText::new(if ja { "左の一覧から機器を選択してください" } else { "Select a device from the list" }).size(11.0).color(p.ink_dim));
                                });
                            }

                            if !inv.change_log.is_empty() {
                                ui.add_space(10.0);
                                adaptive_section_frame(p).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    section_heading(ui, "PLUG / UNPLUG LOG", if ja { "接続・切断ログ" } else { "Connect / Disconnect Log" }, p);
                                    ui.add_space(6.0);
                                    rule(ui, p);
                                    for ev in inv.change_log.iter().take(12) {
                                        let prefix = if ev.added { "+ 接続" } else { "- 切断" };
                                        catalog_row(
                                            ui,
                                            &format!("{} {}", ev.timestamp.format("%H:%M:%S"), prefix),
                                            &format!("{} ({})", ev.name, ev.category.label(ja)),
                                            false,
                                            p,
                                        );
                                    }
                                });
                            }
                        });
                });
            },
        );
    }

    fn render_device_detail_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        dev: &DeviceEntry,
        p: &Palette,
    ) {
        let ja = self.ja();
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&dev.name).size(13.5).strong().color(p.ink));
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if compact_btn(ui, if ja { "情報をコピー" } else { "COPY INFO" }, p) {
                    let mut text = format!("{}\n", dev.name);
                    for (k, v) in &dev.detail_lines {
                        text.push_str(&format!("{}: {}\n", k, v));
                    }
                    ctx.copy_text(text);
                    self.notify(if ja { "機器情報をコピーしました" } else { "COPIED DEVICE INFO" });
                }
                if compact_btn(ui, if ja { "OS 設定を開く" } else { "OPEN SETTINGS" }, p) {
                    open_os_settings_for_category(dev.category);
                }
            });
            ui.add_space(6.0);
            rule(ui, p);
            for (k, v) in &dev.detail_lines {
                if catalog_row(ui, k, v, true, p) {
                    ctx.copy_text(v.clone());
                    self.notify(format!("{} をコピーしました", k));
                }
            }
        });
    }

    // -----------------------------------------------------------------------
    // TAB 3: NETWORK (True Bordered DataGrid Table)
    // -----------------------------------------------------------------------
    fn render_network_left(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        snap: &MonitorSnapshot,
        p: &Palette,
    ) {
        let ja = self.ja();
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.net_query)
                    .font(FontId::proportional(11.5))
                    .desired_width((ui.available_width() - 220.0).max(140.0))
                    .hint_text(if ja { "ポート・アドレス・プロセス名で絞り込み..." } else { "Filter port, address, process..." }),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (lja, len, nf) in [
                    ("接続中", "ESTAB", NetStateFilter::Established),
                    ("待機中", "LISTEN", NetStateFilter::Listening),
                    ("すべて", "ALL", NetStateFilter::All),
                ] {
                    if typo_switch(ui, if ja { lja } else { len }, self.net_filter == nf, p) {
                        self.net_filter = nf;
                    }
                }
            });
        });

        ui.add_space(8.0);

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

        egui::Frame::none()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.hairline))
            .rounding(Rounding::same(p.card_radius))
            .inner_margin(egui::Margin::same(1.0))
            .show(ui, |ui| {
                let w = ui.available_width();
                let c_proto = 50.0_f32;
                let c_state = 92.0_f32;
                let c_proc = (w * 0.22).clamp(100.0, 165.0);
                let c_addr = ((w - c_proto - c_state - c_proc) * 0.5).max(90.0);

                let inner_r = (p.card_radius - 1.0).max(0.0);
                let (hrect, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
                let hp = ui.painter();
                hp.rect_filled(
                    hrect,
                    Rounding {
                        nw: inner_r,
                        ne: inner_r,
                        sw: 0.0,
                        se: 0.0,
                    },
                    p.table_header,
                );
                hp.line_segment([hrect.left_bottom(), hrect.right_bottom()], Stroke::new(1.0_f32, p.rule_strong));
                let hcy = hrect.center().y;
                let hf = if ja { FontId::proportional(10.5) } else { FontId::monospace(9.5) };
                hp.text(Pos2::new(hrect.min.x + 8.0, hcy), Align2::LEFT_CENTER, if ja { "種別" } else { "PROTO" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hrect.min.x + c_proto + 6.0, hcy), Align2::LEFT_CENTER, if ja { "ローカル" } else { "LOCAL" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hrect.min.x + c_proto + c_addr + 6.0, hcy), Align2::LEFT_CENTER, if ja { "リモート" } else { "REMOTE" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hrect.min.x + c_proto + c_addr * 2.0 + 6.0, hcy), Align2::LEFT_CENTER, if ja { "状態" } else { "STATE" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hrect.max.x - 8.0, hcy), Align2::RIGHT_CENTER, if ja { "プロセス" } else { "PROCESS" }, hf, p.ink_dim);

                let row_h = 27.0_f32;
                let vdiv = with_alpha(p.hairline, 110);
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, filtered.len(), |ui, range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for idx in range {
                            let s = filtered[idx];
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::click());
                            if resp.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                ui.painter().rect_filled(rect, Rounding::ZERO, p.hover);
                            } else if idx % 2 == 1 {
                                ui.painter().rect_filled(rect, Rounding::ZERO, p.row_alt);
                            }
                            let pt = ui.painter_at(rect);
                            let cy = rect.center().y;
                            let x0 = rect.min.x;
                            let x1 = x0 + c_proto;
                            let x2 = x1 + c_addr;
                            let x3 = x2 + c_addr;
                            let x4 = x3 + c_state;

                            for &vx in &[x1, x2, x3, x4] {
                                pt.line_segment([Pos2::new(vx, rect.min.y), Pos2::new(vx, rect.max.y)], Stroke::new(0.8_f32, vdiv));
                            }

                            pt.text(Pos2::new(x0 + 8.0, cy), Align2::LEFT_CENTER, &s.proto, FontId::monospace(9.5), p.ink_dim);
                            pt.with_clip_rect(Rect::from_min_max(Pos2::new(x1 + 6.0, rect.min.y), Pos2::new(x2 - 6.0, rect.max.y)))
                                .text(Pos2::new(x1 + 6.0, cy), Align2::LEFT_CENTER, &s.local, FontId::monospace(10.0), p.ink);
                            pt.with_clip_rect(Rect::from_min_max(Pos2::new(x2 + 6.0, rect.min.y), Pos2::new(x3 - 6.0, rect.max.y)))
                                .text(Pos2::new(x2 + 6.0, cy), Align2::LEFT_CENTER, &s.remote, FontId::monospace(10.0), p.ink_mid);
                            pt.text(Pos2::new(x3 + 6.0, cy), Align2::LEFT_CENTER, &s.state, FontId::monospace(9.0), p.ink_dim);
                            pt.with_clip_rect(Rect::from_min_max(Pos2::new(x4 + 4.0, rect.min.y), Pos2::new(rect.max.x - 8.0, rect.max.y)))
                                .text(Pos2::new(rect.max.x - 8.0, cy), Align2::RIGHT_CENTER, &s.proc_name, FontId::proportional(11.0), p.ink);
                            pt.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(0.8_f32, vdiv));

                            if resp.clicked() {
                                self.selected_pid = Some(s.pid);
                                self.tab = ActiveTab::Processes;
                                self.notify(format!("{} (PID {}) を開きました", s.proc_name, s.pid));
                            }
                            let local_cp = s.local.clone();
                            resp.context_menu(|ui| {
                                if ui.button(if ja { "ローカルアドレスをコピー" } else { "Copy local endpoint" }).clicked() {
                                    ctx.copy_text(local_cp.clone());
                                    ui.close_menu();
                                }
                            });
                        }
                    });
            });
    }

    fn render_network_inspector(&self, ui: &mut egui::Ui, snap: &MonitorSnapshot, p: &Palette) {
        let ja = self.ja();
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_heading(ui, "01 / THROUGHPUT", if ja { "リアルタイム通信量" } else { "Live throughput" }, p);
            ui.add_space(6.0);
            rule(ui, p);
            catalog_row(ui, if ja { "受信 (DL)" } else { "DOWNLOAD" }, &format_rate_kbs(snap.net_rx_kbs), false, p);
            catalog_row(ui, if ja { "送信 (UL)" } else { "UPLOAD" }, &format_rate_kbs(snap.net_tx_kbs), false, p);
            catalog_row(ui, if ja { "ソケット数" } else { "SOCKETS" }, &snap.sockets.len().to_string(), false, p);
        });

        ui.add_space(12.0);

        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_heading(ui, "02 / ADAPTERS", if ja { "アダプタ別 累計通信" } else { "Adapter totals" }, p);
            ui.add_space(6.0);
            rule(ui, p);
            for n in &snap.networks {
                catalog_row(
                    ui,
                    &truncate_str(&n.name, 14),
                    &format!("受信 {:.1} MB  ·  送信 {:.1} MB", n.total_rx_mb, n.total_tx_mb),
                    false,
                    p,
                );
            }
        });
    }

    // -----------------------------------------------------------------------
    // TAB 4: STARTUP APPS (Left-Aligned Bordered DataGrid + Enable/Disable Toggle)
    // -----------------------------------------------------------------------
    fn render_startup_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        let ja = self.ja();
        let entries = self
            .shared
            .lock()
            .map(|s| s.startup_entries.clone())
            .unwrap_or_default();
        let q = self.startup_query.trim().to_lowercase();
        let masked = self.store.settings.privacy_mask;

        let filtered: Vec<_> = entries
            .iter()
            .filter(|ent| {
                let st_ok = match self.startup_filter {
                    StartupFilter::All => true,
                    StartupFilter::Enabled => ent.enabled,
                    StartupFilter::Disabled => !ent.enabled,
                };
                if !st_ok {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                let src_loc = localize_startup_source(&ent.source, ja).to_lowercase();
                ent.name.to_lowercase().contains(&q)
                    || ent.command.to_lowercase().contains(&q)
                    || ent.source.to_lowercase().contains(&q)
                    || src_loc.contains(&q)
            })
            .collect();

        ui.horizontal(|ui| {
            section_heading(
                ui,
                "STARTUP",
                if ja { "スタートアップ アプリ一覧" } else { "Windows startup apps" },
                p,
            );
            ui.add_space(12.0);
            for (lja, len, sf) in [
                ("すべて", "ALL", StartupFilter::All),
                ("有効", "ENABLED", StartupFilter::Enabled),
                ("無効", "DISABLED", StartupFilter::Disabled),
            ] {
                if typo_switch(ui, if ja { lja } else { len }, self.startup_filter == sf, p) {
                    self.startup_filter = sf;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(
                    TextEdit::singleline(&mut self.startup_query)
                        .font(FontId::proportional(11.5))
                        .desired_width(240.0)
                        .hint_text(if ja {
                            "アプリ名・登録元・コマンドで検索..."
                        } else {
                            "Filter startup programs..."
                        }),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(if ja {
                        format!("{} / {} 件", filtered.len(), entries.len())
                    } else {
                        format!("{} / {} items", filtered.len(), entries.len())
                    })
                    .monospace()
                    .size(9.5)
                    .color(p.ink_dim),
                );
            });
        });
        ui.add_space(10.0);

        enum StartupAction {
            Toggle(String, String, bool),
            Copy(String, String),
            Open(String),
        }
        let mut pending_act: Option<StartupAction> = None;

        egui::Frame::none()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.hairline))
            .rounding(Rounding::same(p.card_radius))
            .inner_margin(egui::Margin::same(1.0))
            .show(ui, |ui| {
                let w = ui.available_width();
                let c_name = (w * 0.21).clamp(165.0, 240.0);
                let c_status = 84.0_f32;
                let c_src = 160.0_f32;
                let c_act = 128.0_f32;
                let c_cmd = (w - c_name - c_status - c_src - c_act).max(150.0);

                let inner_r = (p.card_radius - 1.0).max(0.0);
                let (hrect, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
                let hp = ui.painter();
                hp.rect_filled(
                    hrect,
                    Rounding {
                        nw: inner_r,
                        ne: inner_r,
                        sw: 0.0,
                        se: 0.0,
                    },
                    p.table_header,
                );
                hp.line_segment(
                    [hrect.left_bottom(), hrect.right_bottom()],
                    Stroke::new(1.0_f32, p.rule_strong),
                );

                let hx_status = hrect.min.x + c_name;
                let hx_src = hx_status + c_status;
                let hx_cmd = hx_src + c_src;
                let hx_act = hx_cmd + c_cmd;
                for &vx in &[hx_status, hx_src, hx_cmd, hx_act] {
                    hp.line_segment(
                        [Pos2::new(vx, hrect.min.y + 5.0), Pos2::new(vx, hrect.max.y - 5.0)],
                        Stroke::new(1.0_f32, p.hairline),
                    );
                }

                let hcy = hrect.center().y;
                let hf = if ja { FontId::proportional(10.5) } else { FontId::monospace(9.5) };
                hp.text(
                    Pos2::new(hrect.min.x + 12.0, hcy),
                    Align2::LEFT_CENTER,
                    if ja { "アプリ名" } else { "NAME" },
                    hf.clone(),
                    p.ink_dim,
                );
                hp.text(
                    Pos2::new(hx_status + 10.0, hcy),
                    Align2::LEFT_CENTER,
                    if ja { "状態" } else { "STATUS" },
                    hf.clone(),
                    p.ink_dim,
                );
                hp.text(
                    Pos2::new(hx_src + 10.0, hcy),
                    Align2::LEFT_CENTER,
                    if ja { "登録元" } else { "SOURCE" },
                    hf.clone(),
                    p.ink_dim,
                );
                hp.text(
                    Pos2::new(hx_cmd + 10.0, hcy),
                    Align2::LEFT_CENTER,
                    if ja { "実行コマンド" } else { "COMMAND" },
                    hf.clone(),
                    p.ink_dim,
                );
                hp.text(
                    Pos2::new(hx_act + 10.0, hcy),
                    Align2::LEFT_CENTER,
                    if ja { "操作" } else { "ACTIONS" },
                    hf,
                    p.ink_dim,
                );

                let row_h = 34.0_f32;
                let vdiv = with_alpha(p.hairline, 110);

                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, filtered.len(), |ui, range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for idx in range {
                            let ent = filtered[idx];
                            let cmd_disp = mask_path(&ent.command, masked);
                            let src_disp = localize_startup_source(&ent.source, ja);

                            let (rect, _) =
                                ui.allocate_exact_size(Vec2::new(w, row_h), Sense::hover());

                            let x0 = rect.min.x;
                            let x_st = x0 + c_name;
                            let x1 = x_st + c_status;
                            let x2 = x1 + c_src;
                            let x3 = x2 + c_cmd;
                            let cy = rect.center().y;

                            // Interactive area excludes Status button & Action buttons so clicks never collide
                            let name_info_rect = Rect::from_min_max(rect.min, Pos2::new(x_st, rect.max.y));
                            let cmd_info_rect = Rect::from_min_max(Pos2::new(x1, rect.min.y), Pos2::new(x3, rect.max.y));
                            let row_resp = ui.interact(
                                cmd_info_rect,
                                ui.id().with(("startup_row", idx)),
                                Sense::click(),
                            );
                            let name_resp = ui.interact(
                                name_info_rect,
                                ui.id().with(("startup_name", idx)),
                                Sense::click(),
                            );

                            let pt = ui.painter();
                            if row_resp.hovered() || name_resp.hovered() || ui.rect_contains_pointer(rect) {
                                pt.rect_filled(rect, Rounding::ZERO, p.hover);
                            } else if idx % 2 == 1 {
                                pt.rect_filled(rect, Rounding::ZERO, p.row_alt);
                            }

                            for &vx in &[x_st, x1, x2, x3] {
                                pt.line_segment(
                                    [Pos2::new(vx, rect.min.y), Pos2::new(vx, rect.max.y)],
                                    Stroke::new(0.8_f32, vdiv),
                                );
                            }

                            let name_col = if ent.enabled { p.ink } else { p.ink_dim };
                            pt.with_clip_rect(Rect::from_min_max(
                                Pos2::new(x0 + 12.0, rect.min.y),
                                Pos2::new(x_st - 8.0, rect.max.y),
                            ))
                            .text(
                                Pos2::new(x0 + 12.0, cy),
                                Align2::LEFT_CENTER,
                                &ent.name,
                                FontId::proportional(12.0),
                                name_col,
                            );

                            pt.with_clip_rect(Rect::from_min_max(
                                Pos2::new(x1 + 10.0, rect.min.y),
                                Pos2::new(x2 - 8.0, rect.max.y),
                            ))
                            .text(
                                Pos2::new(x1 + 10.0, cy),
                                Align2::LEFT_CENTER,
                                src_disp,
                                if ja { FontId::proportional(11.0) } else { FontId::monospace(10.0) },
                                if ent.enabled { p.ink_mid } else { p.ink_dim },
                            );

                            pt.with_clip_rect(Rect::from_min_max(
                                Pos2::new(x2 + 10.0, rect.min.y),
                                Pos2::new(x3 - 8.0, rect.max.y),
                            ))
                            .text(
                                Pos2::new(x2 + 10.0, cy),
                                Align2::LEFT_CENTER,
                                &cmd_disp,
                                FontId::monospace(10.5),
                                if ent.enabled { p.ink_mid } else { p.ink_dim },
                            );

                            pt.line_segment(
                                [rect.left_bottom(), rect.right_bottom()],
                                Stroke::new(0.8_f32, with_alpha(p.hairline, 120)),
                            );

                            // Interactive Enable/Disable toggle pill inside Status column
                            let st_rect = Rect::from_min_max(
                                Pos2::new(x_st + 8.0, rect.min.y),
                                Pos2::new(x1 - 8.0, rect.max.y),
                            );
                            let mut st_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(st_rect)
                                    .layout(Layout::left_to_right(Align::Center)),
                            );
                            if startup_status_pill(&mut st_ui, ent.enabled, ja, p) {
                                pending_act = Some(StartupAction::Toggle(
                                    ent.name.clone(),
                                    ent.source.clone(),
                                    !ent.enabled,
                                ));
                            }

                            // Compact inline action buttons cleanly centered vertically
                            let act_rect = Rect::from_min_max(
                                Pos2::new(x3 + 8.0, rect.min.y),
                                Pos2::new(rect.max.x - 8.0, rect.max.y),
                            );
                            let mut act_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(act_rect)
                                    .layout(Layout::left_to_right(Align::Center)),
                            );
                            act_ui.spacing_mut().item_spacing.x = 6.0;
                            if compact_btn(&mut act_ui, if ja { "コピー" } else { "COPY" }, p) {
                                pending_act = Some(StartupAction::Copy(ent.name.clone(), ent.command.clone()));
                            }
                            if compact_btn(&mut act_ui, if ja { "開く" } else { "DIR" }, p) {
                                pending_act = Some(StartupAction::Open(ent.command.clone()));
                            }

                            let cp_name = ent.name.clone();
                            let cp_src = ent.source.clone();
                            let cp_cmd = ent.command.clone();
                            let cp_en = ent.enabled;
                            let ctx_fn = |ui: &mut egui::Ui, act: &mut Option<StartupAction>| {
                                if ui.button(if cp_en {
                                    if ja { "スタートアップを無効にする" } else { "Disable startup item" }
                                } else if ja {
                                    "スタートアップを有効にする"
                                } else {
                                    "Enable startup item"
                                }).clicked() {
                                    *act = Some(StartupAction::Toggle(cp_name.clone(), cp_src.clone(), !cp_en));
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui.button(if ja { "コマンドをコピー" } else { "Copy command" }).clicked() {
                                    *act = Some(StartupAction::Copy(cp_name.clone(), cp_cmd.clone()));
                                    ui.close_menu();
                                }
                                if ui.button(if ja { "ファイルの場所を開く" } else { "Open file location" }).clicked() {
                                    *act = Some(StartupAction::Open(cp_cmd.clone()));
                                    ui.close_menu();
                                }
                            };
                            row_resp.on_hover_text(&cmd_disp).context_menu(|ui| ctx_fn(ui, &mut pending_act));
                            name_resp.context_menu(|ui| ctx_fn(ui, &mut pending_act));
                        }
                    });
            });

        if let Some(act) = pending_act {
            match act {
                StartupAction::Toggle(name, src, next_en) => {
                    match set_startup_enabled(&name, &src, next_en) {
                        Ok(()) => {
                            let updated = refresh_startup_entries();
                            if let Ok(mut st) = self.shared.lock() {
                                st.startup_entries = updated;
                                st.push_alert(
                                    "STARTUP",
                                    format!(
                                        "{} → {}",
                                        name,
                                        if next_en { "ENABLED" } else { "DISABLED" }
                                    ),
                                );
                            }
                            self.notify(if ja {
                                format!(
                                    "{} を{}にしました",
                                    name,
                                    if next_en { "有効" } else { "無効" }
                                )
                            } else {
                                format!(
                                    "{} · {}",
                                    if next_en { "ENABLED" } else { "DISABLED" },
                                    name
                                )
                            });
                        }
                        Err(e) => self.notify(e),
                    }
                }
                StartupAction::Copy(name, cmd) => {
                    ctx.copy_text(cmd);
                    self.notify(if ja {
                        format!("コピー完了 · {}", name)
                    } else {
                        format!("COPIED · {}", name)
                    });
                }
                StartupAction::Open(cmd) => {
                    if let Err(e) = open_file_location(&cmd) {
                        self.notify(e);
                    }
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // TAB 5: DIAGNOSTICS (Micro-Freeze, Spike Replay, Lifecycle, Focus, Clipboard, Wake Locks)
    // -----------------------------------------------------------------------
    fn render_diagnostics_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        let ja = self.ja();

        // Top Segmented Switcher for the 6 diagnostic engines
        ui.horizontal(|ui| {
            for (lja, len, dt) in [
                ("一瞬フリーズ", "FREEZE", DiagSubTab::Freeze),
                ("負荷リプレイ", "SPIKE REPLAY", DiagSubTab::SpikeReplay),
                ("起動・終了ログ", "LIFECYCLE", DiagSubTab::Lifecycle),
                ("フォーカス履歴", "FOCUS", DiagSubTab::Focus),
                ("クリップボード", "CLIPBOARD", DiagSubTab::Clipboard),
                ("スリープ阻害", "WAKE LOCKS", DiagSubTab::WakeLocks),
            ] {
                if typo_switch(ui, if ja { lja } else { len }, self.diag_tab == dt, p) {
                    self.diag_tab = dt;
                    if dt == DiagSubTab::WakeLocks && self.wake_report.is_none() {
                        self.wake_report = Some(query_wake_locks());
                    }
                }
                ui.add_space(4.0);
            }
        });
        ui.add_space(10.0);

        match self.diag_tab {
            DiagSubTab::Freeze => self.render_diag_freeze(ui, ctx, p),
            DiagSubTab::SpikeReplay => self.render_diag_spike_replay(ui, p),
            DiagSubTab::Lifecycle => self.render_diag_lifecycle(ui, p),
            DiagSubTab::Focus => self.render_diag_focus(ui, p),
            DiagSubTab::Clipboard => self.render_diag_clipboard(ui, p),
            DiagSubTab::WakeLocks => self.render_diag_wake_locks(ui, ctx, p),
        }
    }

    fn render_diag_freeze(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        let ja = self.ja();

        let (
            enabled,
            threshold_ms,
            current_jitter,
            max_stall_ms,
            fg_resp_ms,
            fg_hung_now,
            fg_name_now,
            jitter_hist,
            events,
            driver_logs,
            driver_scanning,
            driver_checked_at,
        ) = self
            .freeze
            .lock()
            .map(|st| {
                (
                    st.enabled,
                    st.threshold_ms,
                    st.current_jitter_ms,
                    st.max_stall_ms,
                    st.fg_response_ms,
                    st.fg_hung_now,
                    st.fg_name_now.clone(),
                    st.jitter_history.iter().copied().collect::<Vec<f32>>(),
                    st.events.iter().cloned().collect::<Vec<FreezeEvent>>(),
                    st.driver_logs.clone(),
                    st.driver_log_scanning,
                    st.driver_log_checked_at,
                )
            })
            .unwrap_or_default();

        // 1. Header + Instant Action Bar
        ui.horizontal(|ui| {
            section_heading(
                ui,
                "MICRO-FREEZE PROBE",
                if ja {
                    "一瞬フリーズ（プチフリ）のリアルタイム検出・原因特定"
                } else {
                    "Real-time micro-freeze / hitch detection & root-cause forensics"
                },
                p,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_btn(ui, if ja { "クリア" } else { "CLEAR" }, false, p) {
                    if let Ok(mut st) = self.freeze.lock() {
                        st.events.clear();
                        st.max_stall_ms = 0;
                    }
                    self.selected_freeze_id = None;
                }
                if action_btn(ui, if ja { "レポートコピー" } else { "COPY REPORT" }, false, p) {
                    if let Ok(st) = self.freeze.lock() {
                        let rep = format_freeze_report(&st, ja);
                        ctx.copy_text(rep);
                    }
                    self.notify(if ja {
                        "フリーズ診断レポートをコピーしました"
                    } else {
                        "COPIED FREEZE REPORT"
                    });
                }
                if action_btn(
                    ui,
                    if driver_scanning {
                        if ja { "ログ解析中..." } else { "SCANNING..." }
                    } else if ja {
                        "ドライバ/イベントログ診断"
                    } else {
                        "SCAN EVENT LOG"
                    },
                    driver_scanning,
                    p,
                ) && !driver_scanning
                {
                    scan_driver_event_logs(self.freeze.clone(), ctx.clone());
                }
                if action_btn(
                    ui,
                    if ja { "フリーズをメモ" } else { "MARK FREEZE NOW" },
                    true,
                    p,
                ) {
                    if let Ok(mut st) = self.freeze.lock() {
                        st.manual_trigger = true;
                    }
                    self.selected_freeze_id = None;
                    self.notify(if ja {
                        "現在の瞬間スナップショットを記録しました"
                    } else {
                        "CAPTURED MANUAL FREEZE SNAPSHOT"
                    });
                }
                if toggle_btn(
                    ui,
                    if enabled {
                        if ja { "監視 ON" } else { "WATCH ON" }
                    } else if ja {
                        "監視 OFF"
                    } else {
                        "WATCH OFF"
                    },
                    enabled,
                    p,
                ) {
                    if let Ok(mut st) = self.freeze.lock() {
                        st.enabled = !st.enabled;
                    }
                }
            });
        });
        ui.add_space(8.0);

        // 2. Live Scheduler Jitter Oscilloscope + Sensitivity Strip
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let jitter_col = if current_jitter >= threshold_ms as f32 {
                    p.danger
                } else if current_jitter >= threshold_ms as f32 * 0.6 {
                    p.warn
                } else {
                    p.accent
                };
                ui.label(
                    RichText::new(if ja { "遅延ジッター" } else { "JITTER" })
                        .size(10.5)
                        .color(p.ink_dim),
                );
                ui.label(
                    RichText::new(format!("{:.0} ms", current_jitter))
                        .monospace()
                        .size(13.0)
                        .strong()
                        .color(jitter_col),
                );
                ui.add_space(14.0);

                ui.label(
                    RichText::new(if ja { "最大停止" } else { "MAX STALL" })
                        .size(10.5)
                        .color(p.ink_dim),
                );
                ui.label(
                    RichText::new(format!("{} ms", max_stall_ms))
                        .monospace()
                        .size(13.0)
                        .strong()
                        .color(if max_stall_ms >= threshold_ms { p.danger } else { p.ink }),
                );
                ui.add_space(14.0);

                ui.label(
                    RichText::new(if ja { "検出回数" } else { "EVENTS" })
                        .size(10.5)
                        .color(p.ink_dim),
                );
                ui.label(
                    RichText::new(format!("{}", events.len()))
                        .monospace()
                        .size(13.0)
                        .strong()
                        .color(p.ink),
                );
                ui.add_space(14.0);

                ui.label(
                    RichText::new(if ja { "UI応答" } else { "FG UI" })
                        .size(10.5)
                        .color(p.ink_dim),
                );
                let fg_txt = if fg_hung_now {
                    format!("{} (HUNG)", fg_name_now)
                } else {
                    format!("{} ms", fg_resp_ms)
                };
                ui.label(
                    RichText::new(fg_txt)
                        .monospace()
                        .size(12.0)
                        .color(if fg_hung_now { p.danger } else { p.ink_mid }),
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for &(ms, lja, len) in &[
                        (300u64, "300ms 低感度", "300ms"),
                        (150u64, "150ms 中", "150ms"),
                        (80u64, "80ms 標準", "80ms"),
                        (50u64, "50ms 高感度", "50ms"),
                    ] {
                        if toggle_btn(ui, if ja { lja } else { len }, threshold_ms == ms, p) {
                            if let Ok(mut st) = self.freeze.lock() {
                                st.threshold_ms = ms;
                            }
                            self.store.settings.freeze_threshold_ms = ms;
                            self.store.save();
                        }
                    }
                    ui.label(
                        RichText::new(if ja { "検出しきい値:" } else { "THRESHOLD:" })
                            .size(10.5)
                            .color(p.ink_dim),
                    );
                });
            });

            ui.add_space(6.0);
            let chart_w = ui.available_width();
            let chart_h = 54.0_f32;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(chart_w, chart_h), Sense::hover());
            let pt = ui.painter();
            pt.rect(
                rect.shrink(0.5),
                Rounding::same(p.radius),
                p.well,
                Stroke::new(1.0_f32, p.hairline),
            );
            let max_y = (threshold_ms as f32 * 2.0).max(
                jitter_hist.iter().copied().fold(0.0_f32, f32::max) * 1.15,
            );
            let thr_y = rect.max.y - ((threshold_ms as f32 / max_y).clamp(0.05, 0.92)) * (rect.height() - 8.0) - 4.0;
            pt.line_segment(
                [Pos2::new(rect.min.x + 2.0, thr_y), Pos2::new(rect.max.x - 2.0, thr_y)],
                Stroke::new(1.0_f32, with_alpha(p.warn, 160)),
            );
            pt.text(
                Pos2::new(rect.max.x - 6.0, thr_y - 2.0),
                Align2::RIGHT_BOTTOM,
                format!("{}ms", threshold_ms),
                FontId::monospace(9.0),
                p.warn,
            );
            if !jitter_hist.is_empty() {
                let inner_l = rect.min.x + 4.0;
                let inner_w = (rect.width() - 8.0).max(10.0);
                let step = inner_w / jitter_hist.len().max(1) as f32;
                let bw = (step - 1.0).max(1.5);
                for (i, &v) in jitter_hist.iter().enumerate() {
                    let h = ((v / max_y).clamp(0.03, 1.0)) * (rect.height() - 8.0);
                    let x = inner_l + i as f32 * step;
                    let col = if v >= threshold_ms as f32 {
                        p.danger
                    } else if v >= threshold_ms as f32 * 0.6 {
                        p.warn
                    } else {
                        with_alpha(p.accent, 175)
                    };
                    pt.rect_filled(
                        Rect::from_min_max(
                            Pos2::new(x, rect.max.y - 3.0 - h),
                            Pos2::new((x + bw).min(rect.max.x - 3.0), rect.max.y - 3.0),
                        ),
                        Rounding::ZERO,
                        col,
                    );
                }
            }
        });

        ui.add_space(8.0);

        // 3. Split Forensic View (Left: Captured Events / Right: Root-Cause Details)
        let mut jump_to_pid: Option<u32> = None;
        let driver_panel_h = if !driver_logs.is_empty() || driver_checked_at.is_some() {
            138.0
        } else {
            0.0
        };
        let split_h = (ui.available_height() - driver_panel_h - 10.0).max(200.0);

        let selected_ev = self
            .selected_freeze_id
            .and_then(|id| events.iter().find(|e| e.id == id))
            .or_else(|| events.first());

        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), split_h),
            Layout::left_to_right(Align::Min),
            |ui| {
                let total_w = ui.available_width();
                let left_w = (total_w * 0.42).clamp(280.0, 460.0);
                let right_w = (total_w - left_w - 10.0).max(260.0);

                // Left: Freeze Event Timeline
                ui.vertical(|ui| {
                    ui.set_width(left_w);
                    ui.set_height(split_h);
                    adaptive_section_frame(p).show(ui, |ui| {
                        ui.set_width(left_w - 28.0);
                        ui.set_height((split_h - 24.0).max(160.0));
                        section_heading(
                            ui,
                            "DETECTED FREEZES",
                            if ja { "検出されたフリーズ履歴" } else { "Captured Freeze Events" },
                            p,
                        );
                        ui.add_space(6.0);
                        if events.is_empty() {
                            ui.add_space(16.0);
                            ui.label(
                                RichText::new(if ja {
                                    "現在フリーズは検出されていません。"
                                } else {
                                    "No freezes detected yet."
                                })
                                .size(11.5)
                                .color(p.ink_dim),
                            );
                        } else {
                            let cur_id = selected_ev.map(|e| e.id);
                            ScrollArea::vertical()
                                .id_salt("freeze_events_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for ev in &events {
                                        let is_sel = cur_id == Some(ev.id);
                                        let row_w = ui.available_width();
                                        let (rect, resp) = ui.allocate_exact_size(
                                            Vec2::new(row_w, 46.0),
                                            Sense::click(),
                                        );
                                        if resp.hovered() {
                                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        if resp.clicked() {
                                            self.selected_freeze_id = Some(ev.id);
                                        }
                                        let pt = ui.painter();
                                        let bg = if is_sel {
                                            p.selected_row
                                        } else if resp.hovered() {
                                            p.hover
                                        } else {
                                            Color32::TRANSPARENT
                                        };
                                        if bg != Color32::TRANSPARENT {
                                            pt.rect_filled(rect, Rounding::same(p.radius), bg);
                                        }
                                        let dur_col = if ev.duration_ms >= 250 || ev.cause.is_severe() {
                                            p.danger
                                        } else if ev.duration_ms >= threshold_ms {
                                            p.warn
                                        } else {
                                            p.accent
                                        };
                                        pt.text(
                                            Pos2::new(rect.min.x + 8.0, rect.min.y + 14.0),
                                            Align2::LEFT_CENTER,
                                            ev.timestamp.format("%H:%M:%S").to_string(),
                                            FontId::monospace(10.0),
                                            p.ink_dim,
                                        );
                                        pt.text(
                                            Pos2::new(rect.min.x + 76.0, rect.min.y + 14.0),
                                            Align2::LEFT_CENTER,
                                            format!("{} ms", ev.duration_ms),
                                            FontId::monospace(11.0),
                                            dur_col,
                                        );
                                        pt.text(
                                            Pos2::new(rect.max.x - 8.0, rect.min.y + 14.0),
                                            Align2::RIGHT_CENTER,
                                            ev.cause.label(ja),
                                            FontId::proportional(10.5),
                                            dur_col,
                                        );
                                        let sub_txt = ev
                                            .suspects
                                            .first()
                                            .map(|s| format!("{} (PID {}) · FG: {}", s.name, s.pid, ev.fg_name))
                                            .unwrap_or_else(|| format!("FG: {}", ev.fg_name));
                                        pt.with_clip_rect(rect.shrink2(Vec2::new(8.0, 2.0))).text(
                                            Pos2::new(rect.min.x + 8.0, rect.min.y + 33.0),
                                            Align2::LEFT_CENTER,
                                            sub_txt,
                                            FontId::proportional(10.5),
                                            p.ink_mid,
                                        );
                                        pt.line_segment(
                                            [rect.left_bottom(), rect.right_bottom()],
                                            Stroke::new(0.8_f32, with_alpha(p.hairline, 110)),
                                        );
                                    }
                                });
                        }
                    });
                });

                ui.add_space(10.0);

                // Right: Selected Freeze Forensic Detail
                ui.vertical(|ui| {
                    ui.set_width(right_w);
                    ui.set_height(split_h);
                    adaptive_section_frame(p).show(ui, |ui| {
                        ui.set_width(right_w - 28.0);
                        ui.set_height((split_h - 24.0).max(160.0));
                        let Some(ev) = selected_ev else {
                            section_heading(
                                ui,
                                "FORENSIC INSPECTOR",
                                if ja { "原因の詳細分析" } else { "Forensic Details" },
                                p,
                            );
                            return;
                        };

                        ScrollArea::vertical()
                            .id_salt("freeze_detail_scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let badge_col = if ev.cause.is_severe() { p.danger } else { p.warn };
                                    ui.label(
                                        RichText::new(format!("{}  ·  {} ms", ev.cause.label(ja), ev.duration_ms))
                                            .size(14.0)
                                            .strong()
                                            .color(badge_col),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(ev.timestamp.format("%Y-%m-%d %H:%M:%S").to_string())
                                                .monospace()
                                                .size(10.0)
                                                .color(p.ink_dim),
                                        );
                                    });
                                });
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(if ja { &ev.summary_ja } else { &ev.summary_en })
                                        .size(12.0)
                                        .color(p.ink),
                                );
                                ui.add_space(6.0);

                                // Actionable Tip Box
                                egui::Frame::none()
                                    .fill(p.well)
                                    .stroke(Stroke::new(1.0_f32, p.hairline))
                                    .rounding(Rounding::same(p.radius))
                                    .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            RichText::new(if ja { "対処ヒント" } else { "REMEDIATION TIP" })
                                                .size(10.0)
                                                .strong()
                                                .color(p.accent),
                                        );
                                        ui.label(
                                            RichText::new(if ja { &ev.tip_ja } else { &ev.tip_en })
                                                .size(11.0)
                                                .color(p.ink_mid),
                                        );
                                    });

                                ui.add_space(8.0);
                                // System Telemetry Row at Freeze Instant
                                ui.horizontal_wrapped(|ui| {
                                    for (k, v, hot) in [
                                        ("CPU", format!("{:.0}%", ev.sys_cpu_pct), ev.sys_cpu_pct >= 80.0),
                                        (
                                            if ja { "カーネル/DPC" } else { "KERNEL" },
                                            format!("{:.0}%", ev.sys_kernel_pct),
                                            ev.sys_kernel_pct >= 30.0,
                                        ),
                                        (
                                            "RAM",
                                            format!("{:.0}% ({} MB free)", ev.ram_pct, ev.avail_ram_mb),
                                            ev.ram_pct >= 88.0,
                                        ),
                                        (
                                            if ja { "操作中" } else { "FG APP" },
                                            format!("{} ({}ms)", ev.fg_name, ev.fg_response_ms),
                                            ev.fg_hung,
                                        ),
                                    ] {
                                        ui.label(RichText::new(format!("{}:", k)).size(10.5).color(p.ink_dim));
                                        ui.label(
                                            RichText::new(v)
                                                .monospace()
                                                .size(10.5)
                                                .strong()
                                                .color(if hot { p.danger } else { p.ink }),
                                        );
                                        ui.add_space(10.0);
                                    }
                                });

                                ui.add_space(8.0);
                                section_heading(
                                    ui,
                                    "TOP SUSPECTS IN FREEZE WINDOW",
                                    if ja { "フリーズ瞬間の負荷上位プロセス" } else { "Top Suspect Processes" },
                                    p,
                                );
                                ui.add_space(4.0);
                                if ev.suspects.is_empty() {
                                    ui.label(
                                        RichText::new(if ja {
                                            "ユーザープロセスに目立った負荷なし（カーネルドライバ / GPU / ストレージ割り込みの可能性大）"
                                        } else {
                                            "No high user-mode process delta (points to kernel driver, GPU TDR, or hardware interrupt)"
                                        })
                                        .size(11.0)
                                        .color(p.ink_dim),
                                    );
                                } else {
                                    for s in &ev.suspects {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(format!("{} (PID {})", s.name, s.pid))
                                                    .monospace()
                                                    .size(11.0)
                                                    .strong()
                                                    .color(p.ink),
                                            );
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                if compact_btn(ui, if ja { "開く" } else { "INSPECT" }, p) {
                                                    jump_to_pid = Some(s.pid);
                                                }
                                                let disk_str = if s.disk_kb >= 1024.0 {
                                                    format!("{:.1} MB", s.disk_kb / 1024.0)
                                                } else {
                                                    format!("{:.0} KB", s.disk_kb)
                                                };
                                                ui.label(
                                                    RichText::new(format!(
                                                        "CPU {:.0}ms (K {:.0}ms) · I/O {} · PF {}",
                                                        s.cpu_ms, s.kernel_ms, disk_str, s.page_faults
                                                    ))
                                                    .monospace()
                                                    .size(10.0)
                                                    .color(p.ink_mid),
                                                );
                                            });
                                        });
                                        ui.add_space(2.0);
                                    }
                                }

                                if !ev.nearby_spawns.is_empty() {
                                    ui.add_space(8.0);
                                    section_heading(
                                        ui,
                                        "NEARBY SPAWNS (±2.5s)",
                                        if ja { "直前・直後に起動したプロセス (±2.5秒)" } else { "Nearby Spawned Processes (±2.5s)" },
                                        p,
                                    );
                                    for sp in &ev.nearby_spawns {
                                        ui.label(RichText::new(format!("• {}", sp)).monospace().size(10.5).color(p.warn));
                                    }
                                }
                            });
                    });
                });
            },
        );

        // 4. Optional Bottom Panel: Windows Event Log Driver / Hardware Findings
        if !driver_logs.is_empty() || driver_checked_at.is_some() {
            ui.add_space(8.0);
            adaptive_section_frame(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    section_heading(
                        ui,
                        if cfg!(target_os = "macos") {
                            "MACOS SYSTEM LOG (24H)"
                        } else {
                            "WINDOWS SYSTEM EVENT LOG (24H)"
                        },
                        if ja {
                            "ドライバ・ハードウェア関連ログ (過去24時間)"
                        } else {
                            "Driver & Hardware System Log (Last 24h)"
                        },
                        p,
                    );
                    if let Some(ts) = driver_checked_at {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{} · {} 件", ts.format("%H:%M:%S"), driver_logs.len()))
                                    .monospace()
                                    .size(10.0)
                                    .color(p.ink_dim),
                            );
                        });
                    }
                });
                ui.add_space(4.0);
                if driver_logs.is_empty() {
                    ui.label(
                        RichText::new(if ja {
                            "過去24時間に GPU ドライバ再起動 (ID 4101)・NVMe/SSD 遅延 (ID 129/153)・CPU 電力制限 (ID 37)・メモリ枯渇 (ID 2004) は検出されませんでした。"
                        } else {
                            "No GPU TDR (4101), NVMe/Disk stalls (129/153), CPU throttle (37), or RAM exhaustion (2004) found in the last 24h."
                        })
                        .size(11.0)
                        .color(p.ink_mid),
                    );
                } else {
                    ScrollArea::vertical()
                        .id_salt("freeze_driver_logs_scroll")
                        .max_height(88.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for log in &driver_logs {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&log.timestamp).monospace().size(10.0).color(p.ink_dim));
                                    ui.label(
                                        RichText::new(format!("ID {} [{}]", log.event_id, if ja { &log.category_ja } else { &log.category_en }))
                                            .monospace()
                                            .size(10.5)
                                            .strong()
                                            .color(p.danger),
                                    );
                                    ui.label(RichText::new(&log.provider).monospace().size(10.0).color(p.warn));
                                    ui.label(RichText::new(&log.message).size(10.5).color(p.ink_mid));
                                });
                            }
                        });
                }
            });
        }

        if let Some(pid) = jump_to_pid {
            self.selected_pid = Some(pid);
            self.tab = ActiveTab::Processes;
        }
    }

    fn render_diag_spike_replay(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let ja = self.ja();
        let frames: Vec<_> = self
            .shared
            .lock()
            .map(|s| s.spike_frames.iter().cloned().collect())
            .unwrap_or_default();

        if frames.is_empty() {
            adaptive_section_frame(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(if ja {
                        "履歴データを収集中です... 数秒お待ちください。"
                    } else {
                        "Collecting timeline frames..."
                    })
                    .size(12.0)
                    .color(p.ink_dim),
                );
            });
            return;
        }

        let peak_idx = frames
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| {
                a.total_cpu
                    .partial_cmp(&b.total_cpu)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(i, _)| i)
            .unwrap_or(frames.len() - 1);

        let sel_idx = self
            .selected_spike_idx
            .map(|i| i.min(frames.len() - 1))
            .unwrap_or(frames.len() - 1);

        ui.horizontal(|ui| {
            section_heading(
                ui,
                "SPIKE REPLAY",
                if ja {
                    "過去タイムラインから負荷スパイク時の上位プロセスを再生"
                } else {
                    "Scrub timeline to inspect top processes at any spike"
                },
                p,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_btn(ui, if ja { "最新へ" } else { "LIVE" }, self.selected_spike_idx.is_none(), p) {
                    self.selected_spike_idx = None;
                }
                if action_btn(
                    ui,
                    &if ja {
                        format!("最大ピークへ ({:.1}%)", frames[peak_idx].total_cpu)
                    } else {
                        format!("JUMP PEAK ({:.1}%)", frames[peak_idx].total_cpu)
                    },
                    false,
                    p,
                ) {
                    self.selected_spike_idx = Some(peak_idx);
                }
            });
        });
        ui.add_space(8.0);

        // Interactive Timeline Scrubber Card
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let chart_w = ui.available_width();
            let chart_h = 112.0_f32;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(chart_w, chart_h), Sense::click_and_drag());
            let pt = ui.painter();
            pt.rect(
                rect.shrink(0.5),
                Rounding::same(p.radius),
                p.well,
                Stroke::new(1.0_f32, p.hairline),
            );

            // Grid lines (25% / 50% / 75%)
            for frac in [0.25_f32, 0.5, 0.75] {
                let y = rect.max.y - rect.height() * frac;
                pt.line_segment(
                    [Pos2::new(rect.min.x + 1.0, y), Pos2::new(rect.max.x - 1.0, y)],
                    Stroke::new(0.7_f32, with_alpha(p.hairline, 110)),
                );
            }

            let n = frames.len();
            let inner_l = rect.min.x + 6.0;
            let inner_w = (rect.width() - 12.0).max(20.0);
            let bar_step = inner_w / n.max(1) as f32;
            let bar_w = (bar_step - 1.5).max(2.0);

            if resp.clicked() || resp.dragged() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let rel = ((pos.x - inner_l) / inner_w).clamp(0.0, 0.9999);
                    let idx = (rel * n as f32) as usize;
                    self.selected_spike_idx = Some(idx.min(n - 1));
                }
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }

            let cur_sel = self
                .selected_spike_idx
                .map(|i| i.min(n - 1))
                .unwrap_or(n - 1);

            for (i, fr) in frames.iter().enumerate() {
                let x = inner_l + i as f32 * bar_step;
                let h = ((fr.total_cpu / 100.0).clamp(0.02, 1.0)) * (rect.height() - 16.0);
                let brect = Rect::from_min_max(
                    Pos2::new(x, rect.max.y - 4.0 - h),
                    Pos2::new((x + bar_w).min(rect.max.x - 4.0), rect.max.y - 4.0),
                );
                let col = if i == cur_sel {
                    p.accent
                } else if i == peak_idx {
                    p.warn
                } else if fr.total_cpu >= 60.0 {
                    with_alpha(p.danger, 190)
                } else {
                    with_alpha(p.ink_mid, 145)
                };
                pt.rect_filled(brect, Rounding::same(if p.is_fluent { 1.5 } else { 0.0 }), col);
            }

            // Selected time cursor marker
            let sel_x = inner_l + (cur_sel as f32 + 0.5) * bar_step;
            pt.line_segment(
                [Pos2::new(sel_x, rect.min.y + 2.0), Pos2::new(sel_x, rect.max.y - 2.0)],
                Stroke::new(1.2_f32, p.accent),
            );

            ui.add_space(6.0);
            let f = &frames[cur_sel];
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if ja {
                        format!(
                            "選択時刻 {}  ·  CPU {:.1}%  ·  メモリ {:.1}%  ·  ディスク {}",
                            f.timestamp.format("%H:%M:%S"),
                            f.total_cpu,
                            f.total_ram_pct,
                            format_rate_kbs(f.total_disk_kbs)
                        )
                    } else {
                        format!(
                            "FRAME {}  ·  CPU {:.1}%  ·  RAM {:.1}%  ·  DISK {}",
                            f.timestamp.format("%H:%M:%S"),
                            f.total_cpu,
                            f.total_ram_pct,
                            format_rate_kbs(f.total_disk_kbs)
                        )
                    })
                    .monospace()
                    .size(11.0)
                    .color(p.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for (lja, len, sm) in [
                        ("ディスク上位", "TOP DISK", SpikeMetric::Disk),
                        ("メモリ上位", "TOP RAM", SpikeMetric::Memory),
                        ("CPU 上位", "TOP CPU", SpikeMetric::Cpu),
                    ] {
                        if typo_switch(ui, if ja { lja } else { len }, self.spike_metric == sm, p) {
                            self.spike_metric = sm;
                        }
                    }
                });
            });
        });

        ui.add_space(10.0);

        let f = &frames[sel_idx];
        let samples = match self.spike_metric {
            SpikeMetric::Cpu => &f.top_cpu,
            SpikeMetric::Memory => &f.top_mem,
            SpikeMetric::Disk => &f.top_disk,
        };

        let mut jump_pid: Option<u32> = None;
        let mut open_path: Option<String> = None;

        egui::Frame::none()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.hairline))
            .rounding(Rounding::same(p.card_radius))
            .inner_margin(egui::Margin::same(1.0))
            .show(ui, |ui| {
                let w = ui.available_width();
                let c_rank = 42.0_f32;
                let c_pid = 72.0_f32;
                let c_cpu = 78.0_f32;
                let c_mem = 96.0_f32;
                let c_disk = 96.0_f32;
                let c_act = 128.0_f32;
                let c_name = (w - c_rank - c_pid - c_cpu - c_mem - c_disk - c_act).max(140.0);

                let inner_r = (p.card_radius - 1.0).max(0.0);
                let (hrect, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
                let hp = ui.painter();
                hp.rect_filled(
                    hrect,
                    Rounding { nw: inner_r, ne: inner_r, sw: 0.0, se: 0.0 },
                    p.table_header,
                );
                hp.line_segment([hrect.left_bottom(), hrect.right_bottom()], Stroke::new(1.0_f32, p.rule_strong));
                let hcy = hrect.center().y;
                let hf = FontId::proportional(10.5);
                let hx1 = hrect.min.x + c_rank;
                let hx2 = hx1 + c_name;
                let hx3 = hx2 + c_pid;
                let hx4 = hx3 + c_cpu;
                let hx5 = hx4 + c_mem;
                let hx6 = hx5 + c_disk;
                for &vx in &[hx1, hx2, hx3, hx4, hx5, hx6] {
                    hp.line_segment([Pos2::new(vx, hrect.min.y + 5.0), Pos2::new(vx, hrect.max.y - 5.0)], Stroke::new(1.0_f32, p.hairline));
                }
                hp.text(Pos2::new(hrect.min.x + 12.0, hcy), Align2::LEFT_CENTER, "#", hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx1 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "プロセス名" } else { "PROCESS" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx3 - 8.0, hcy), Align2::RIGHT_CENTER, "PID", hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx4 - 8.0, hcy), Align2::RIGHT_CENTER, "CPU", hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx5 - 8.0, hcy), Align2::RIGHT_CENTER, if ja { "メモリ" } else { "MEMORY" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx6 - 8.0, hcy), Align2::RIGHT_CENTER, if ja { "ディスク" } else { "DISK" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx6 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "操作" } else { "ACTIONS" }, hf, p.ink_dim);

                let row_h = 34.0_f32;
                let vdiv = with_alpha(p.hairline, 110);
                ui.spacing_mut().item_spacing.y = 0.0;
                for (idx, s) in samples.iter().enumerate() {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::hover());
                    let x0 = rect.min.x;
                    let x1 = x0 + c_rank;
                    let x2 = x1 + c_name;
                    let x3 = x2 + c_pid;
                    let x4 = x3 + c_cpu;
                    let x5 = x4 + c_mem;
                    let x6 = x5 + c_disk;
                    let cy = rect.center().y;

                    let pt = ui.painter();
                    if idx % 2 == 1 {
                        pt.rect_filled(rect, Rounding::ZERO, p.row_alt);
                    }
                    for &vx in &[x1, x2, x3, x4, x5, x6] {
                        pt.line_segment([Pos2::new(vx, rect.min.y), Pos2::new(vx, rect.max.y)], Stroke::new(0.8_f32, vdiv));
                    }
                    pt.text(Pos2::new(x0 + 12.0, cy), Align2::LEFT_CENTER, format!("{}", idx + 1), FontId::monospace(10.5), if idx == 0 { p.accent } else { p.ink_dim });
                    pt.with_clip_rect(Rect::from_min_max(Pos2::new(x1 + 10.0, rect.min.y), Pos2::new(x2 - 8.0, rect.max.y)))
                        .text(Pos2::new(x1 + 10.0, cy), Align2::LEFT_CENTER, &s.name, FontId::proportional(12.0), p.ink);
                    pt.text(Pos2::new(x3 - 8.0, cy), Align2::RIGHT_CENTER, s.pid.to_string(), FontId::monospace(10.0), p.ink_dim);
                    pt.text(Pos2::new(x4 - 8.0, cy), Align2::RIGHT_CENTER, format!("{:.1}%", s.cpu_pct), FontId::monospace(10.5), if s.cpu_pct >= 12.0 { p.ink } else { p.ink_mid });
                    pt.text(Pos2::new(x5 - 8.0, cy), Align2::RIGHT_CENTER, format!("{:.1} MB", s.memory_mb), FontId::monospace(10.5), p.ink_mid);
                    pt.text(Pos2::new(x6 - 8.0, cy), Align2::RIGHT_CENTER, format_rate_kbs(s.disk_kbs), FontId::monospace(10.0), p.ink_dim);
                    pt.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(0.8_f32, vdiv));

                    let act_rect = Rect::from_min_max(Pos2::new(x6 + 8.0, rect.min.y), Pos2::new(rect.max.x - 8.0, rect.max.y));
                    let mut act_ui = ui.new_child(egui::UiBuilder::new().max_rect(act_rect).layout(Layout::left_to_right(Align::Center)));
                    act_ui.spacing_mut().item_spacing.x = 6.0;
                    if compact_btn(&mut act_ui, if ja { "表示" } else { "VIEW" }, p) {
                        jump_pid = Some(s.pid);
                    }
                    if compact_btn(&mut act_ui, if ja { "場所" } else { "DIR" }, p) {
                        open_path = Some(s.exe_path.clone());
                    }
                }
            });

        if let Some(pid) = jump_pid {
            self.selected_pid = Some(pid);
            self.tab = ActiveTab::Processes;
        }
        if let Some(path) = open_path {
            if let Err(e) = open_file_location(&path) {
                self.notify(e);
            }
        }
    }

    fn render_diag_lifecycle(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let ja = self.ja();
        let events: Vec<_> = self
            .shared
            .lock()
            .map(|s| s.lifecycle_events.iter().cloned().collect())
            .unwrap_or_default();

        let q = self.diag_query.trim().to_lowercase();
        let filtered: Vec<_> = events
            .iter()
            .filter(|ev| {
                let ok_f = match self.lifecycle_filter {
                    LifecycleFilter::All => true,
                    LifecycleFilter::Brief => ev.is_brief,
                    LifecycleFilter::Spawn => ev.kind == LifecycleKind::Spawn,
                    LifecycleFilter::Exit => ev.kind == LifecycleKind::Exit,
                };
                if !ok_f {
                    return false;
                }
                q.is_empty()
                    || ev.name.to_lowercase().contains(&q)
                    || ev.parent_name.to_lowercase().contains(&q)
                    || ev.exe_path.to_lowercase().contains(&q)
            })
            .collect();

        ui.horizontal(|ui| {
            for (lja, len, lf) in [
                ("すべて", "ALL", LifecycleFilter::All),
                ("短命 (<5秒)", "BRIEF", LifecycleFilter::Brief),
                ("起動", "SPAWN", LifecycleFilter::Spawn),
                ("終了", "EXIT", LifecycleFilter::Exit),
            ] {
                if typo_switch(ui, if ja { lja } else { len }, self.lifecycle_filter == lf, p) {
                    self.lifecycle_filter = lf;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_btn(ui, if ja { "ログ消去" } else { "CLEAR" }, false, p) {
                    if let Ok(mut st) = self.shared.lock() {
                        st.lifecycle_events.clear();
                    }
                }
                ui.add(
                    TextEdit::singleline(&mut self.diag_query)
                        .font(FontId::proportional(11.5))
                        .desired_width(210.0)
                        .hint_text(if ja { "プロセス・親名で検索..." } else { "Filter process or parent..." }),
                );
                ui.label(
                    RichText::new(format!("{} 件", filtered.len()))
                        .monospace()
                        .size(9.5)
                        .color(p.ink_dim),
                );
            });
        });
        ui.add_space(8.0);

        let mut jump_pid: Option<u32> = None;
        let mut open_path: Option<String> = None;

        egui::Frame::none()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.hairline))
            .rounding(Rounding::same(p.card_radius))
            .inner_margin(egui::Margin::same(1.0))
            .show(ui, |ui| {
                let w = ui.available_width();
                let c_time = 74.0_f32;
                let c_kind = 86.0_f32;
                let c_pid = 64.0_f32;
                let c_parent = 156.0_f32;
                let c_lived = 84.0_f32;
                let c_act = 122.0_f32;
                let c_name = (w - c_time - c_kind - c_pid - c_parent - c_lived - c_act).max(140.0);

                let inner_r = (p.card_radius - 1.0).max(0.0);
                let (hrect, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
                let hp = ui.painter();
                hp.rect_filled(hrect, Rounding { nw: inner_r, ne: inner_r, sw: 0.0, se: 0.0 }, p.table_header);
                hp.line_segment([hrect.left_bottom(), hrect.right_bottom()], Stroke::new(1.0_f32, p.rule_strong));
                let hcy = hrect.center().y;
                let hf = FontId::proportional(10.5);
                let hx1 = hrect.min.x + c_time;
                let hx2 = hx1 + c_kind;
                let hx3 = hx2 + c_name;
                let hx4 = hx3 + c_pid;
                let hx5 = hx4 + c_parent;
                let hx6 = hx5 + c_lived;
                for &vx in &[hx1, hx2, hx3, hx4, hx5, hx6] {
                    hp.line_segment([Pos2::new(vx, hrect.min.y + 5.0), Pos2::new(vx, hrect.max.y - 5.0)], Stroke::new(1.0_f32, p.hairline));
                }
                hp.text(Pos2::new(hrect.min.x + 10.0, hcy), Align2::LEFT_CENTER, if ja { "時刻" } else { "TIME" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx1 + 8.0, hcy), Align2::LEFT_CENTER, if ja { "種別" } else { "EVENT" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx2 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "プロセス名" } else { "PROCESS" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx4 - 8.0, hcy), Align2::RIGHT_CENTER, "PID", hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx4 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "親プロセス" } else { "PARENT" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx6 - 8.0, hcy), Align2::RIGHT_CENTER, if ja { "生存時間" } else { "LIVED" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx6 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "操作" } else { "ACTIONS" }, hf, p.ink_dim);

                if filtered.is_empty() {
                    ui.add_space(24.0);
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new(if ja {
                                "プロセスの起動・終了イベントをリアルタイム監視しています（一瞬だけ出て消える cmd 等も自動記録されます）。"
                            } else {
                                "Watching process spawns and exits in real time (brief flashes are automatically tagged)."
                            })
                            .size(11.5)
                            .color(p.ink_dim),
                        );
                    });
                    ui.add_space(24.0);
                    return;
                }

                let row_h = 32.0_f32;
                let vdiv = with_alpha(p.hairline, 110);
                let masked = self.store.settings.privacy_mask;
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, filtered.len(), |ui, range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for idx in range {
                            let ev = filtered[idx];
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::hover());
                            let x0 = rect.min.x;
                            let x1 = x0 + c_time;
                            let x2 = x1 + c_kind;
                            let x3 = x2 + c_name;
                            let x4 = x3 + c_pid;
                            let x5 = x4 + c_parent;
                            let x6 = x5 + c_lived;
                            let cy = rect.center().y;

                            let info_resp = ui.interact(
                                Rect::from_min_max(rect.min, Pos2::new(x6, rect.max.y)),
                                ui.id().with(("lc_row", idx)),
                                Sense::hover(),
                            );

                            let pt = ui.painter();
                            if info_resp.hovered() {
                                pt.rect_filled(rect, Rounding::ZERO, p.hover);
                            } else if idx % 2 == 1 {
                                pt.rect_filled(rect, Rounding::ZERO, p.row_alt);
                            }
                            for &vx in &[x1, x2, x3, x4, x5, x6] {
                                pt.line_segment([Pos2::new(vx, rect.min.y), Pos2::new(vx, rect.max.y)], Stroke::new(0.8_f32, vdiv));
                            }

                            let (kind_lbl, kind_col) = match (ev.kind, ev.is_brief) {
                                (LifecycleKind::Spawn, _) => (if ja { "● 起動" } else { "● SPAWN" }, p.accent),
                                (LifecycleKind::Exit, true) => (if ja { "◆ 短命終了" } else { "◆ BRIEF" }, p.warn),
                                (LifecycleKind::Exit, false) => (if ja { "○ 終了" } else { "○ EXIT" }, p.ink_dim),
                            };
                            pt.text(Pos2::new(x0 + 10.0, cy), Align2::LEFT_CENTER, ev.timestamp.format("%H:%M:%S").to_string(), FontId::monospace(10.0), p.ink_dim);
                            pt.text(Pos2::new(x1 + 8.0, cy), Align2::LEFT_CENTER, kind_lbl, FontId::proportional(10.5), kind_col);
                            pt.with_clip_rect(Rect::from_min_max(Pos2::new(x2 + 10.0, rect.min.y), Pos2::new(x3 - 6.0, rect.max.y)))
                                .text(Pos2::new(x2 + 10.0, cy), Align2::LEFT_CENTER, &ev.name, FontId::proportional(11.5), p.ink);
                            pt.text(Pos2::new(x4 - 8.0, cy), Align2::RIGHT_CENTER, ev.pid.to_string(), FontId::monospace(10.0), p.ink_dim);
                            pt.with_clip_rect(Rect::from_min_max(Pos2::new(x4 + 10.0, rect.min.y), Pos2::new(x5 - 6.0, rect.max.y)))
                                .text(Pos2::new(x4 + 10.0, cy), Align2::LEFT_CENTER, &ev.parent_name, FontId::proportional(11.0), p.ink_mid);
                            let lived_str = match ev.lived_ms {
                                Some(ms) if ms < 1000 => format!("{} ms", ms),
                                Some(ms) => format!("{:.1} s", ms as f64 / 1000.0),
                                None => "—".into(),
                            };
                            pt.text(Pos2::new(x6 - 8.0, cy), Align2::RIGHT_CENTER, lived_str, FontId::monospace(10.0), if ev.is_brief { p.warn } else { p.ink_dim });
                            pt.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(0.8_f32, vdiv));

                            let act_rect = Rect::from_min_max(Pos2::new(x6 + 6.0, rect.min.y), Pos2::new(rect.max.x - 6.0, rect.max.y));
                            let mut act_ui = ui.new_child(egui::UiBuilder::new().max_rect(act_rect).layout(Layout::left_to_right(Align::Center)));
                            act_ui.spacing_mut().item_spacing.x = 5.0;
                            if compact_btn(&mut act_ui, if ja { "表示" } else { "VIEW" }, p) {
                                jump_pid = Some(ev.pid);
                            }
                            if compact_btn(&mut act_ui, if ja { "場所" } else { "DIR" }, p) {
                                open_path = Some(ev.exe_path.clone());
                            }

                            let tip = format!("{} (PPID {})\n{}", ev.name, ev.ppid, mask_path(&ev.exe_path, masked));
                            info_resp.on_hover_text(tip);
                        }
                    });
            });

        if let Some(pid) = jump_pid {
            self.selected_pid = Some(pid);
            self.tab = ActiveTab::Processes;
        }
        if let Some(path) = open_path {
            if let Err(e) = open_file_location(&path) {
                self.notify(e);
            }
        }
    }

    fn render_diag_focus(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let ja = self.ja();
        let events: Vec<_> = self
            .shared
            .lock()
            .map(|s| s.focus_events.iter().cloned().collect())
            .unwrap_or_default();

        ui.horizontal(|ui| {
            section_heading(
                ui,
                "FOCUS HISTORY",
                if ja {
                    "アクティブウィンドウ（フォーカス）切り替わり履歴"
                } else {
                    "Foreground window focus change timeline"
                },
                p,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_btn(ui, if ja { "ログ消去" } else { "CLEAR" }, false, p) {
                    if let Ok(mut st) = self.shared.lock() {
                        st.focus_events.clear();
                    }
                }
                ui.label(
                    RichText::new(format!("{} 件", events.len()))
                        .monospace()
                        .size(9.5)
                        .color(p.ink_dim),
                );
            });
        });
        ui.add_space(8.0);

        let mut jump_pid: Option<u32> = None;
        let mut open_path: Option<String> = None;
        let mut open_ctrl: Option<PickedWindowInfo> = None;

        egui::Frame::none()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.hairline))
            .rounding(Rounding::same(p.card_radius))
            .inner_margin(egui::Margin::same(1.0))
            .show(ui, |ui| {
                let w = ui.available_width();
                let c_time = 74.0_f32;
                let c_proc = 172.0_f32;
                let c_pid = 64.0_f32;
                let c_act = 172.0_f32;
                let c_title = (w - c_time - c_proc - c_pid - c_act).max(160.0);

                let inner_r = (p.card_radius - 1.0).max(0.0);
                let (hrect, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
                let hp = ui.painter();
                hp.rect_filled(hrect, Rounding { nw: inner_r, ne: inner_r, sw: 0.0, se: 0.0 }, p.table_header);
                hp.line_segment([hrect.left_bottom(), hrect.right_bottom()], Stroke::new(1.0_f32, p.rule_strong));
                let hcy = hrect.center().y;
                let hf = FontId::proportional(10.5);
                let hx1 = hrect.min.x + c_time;
                let hx2 = hx1 + c_proc;
                let hx3 = hx2 + c_pid;
                let hx4 = hx3 + c_title;
                for &vx in &[hx1, hx2, hx3, hx4] {
                    hp.line_segment([Pos2::new(vx, hrect.min.y + 5.0), Pos2::new(vx, hrect.max.y - 5.0)], Stroke::new(1.0_f32, p.hairline));
                }
                hp.text(Pos2::new(hrect.min.x + 10.0, hcy), Align2::LEFT_CENTER, if ja { "時刻" } else { "TIME" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx1 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "プロセス名" } else { "PROCESS" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx3 - 8.0, hcy), Align2::RIGHT_CENTER, "PID", hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx3 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "ウィンドウタイトル" } else { "WINDOW TITLE" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx4 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "操作" } else { "ACTIONS" }, hf, p.ink_dim);

                let row_h = 32.0_f32;
                let vdiv = with_alpha(p.hairline, 110);
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, events.len(), |ui, range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for idx in range {
                            let ev = &events[idx];
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::hover());
                            let x0 = rect.min.x;
                            let x1 = x0 + c_time;
                            let x2 = x1 + c_proc;
                            let x3 = x2 + c_pid;
                            let x4 = x3 + c_title;
                            let cy = rect.center().y;

                            let pt = ui.painter();
                            if idx % 2 == 1 {
                                pt.rect_filled(rect, Rounding::ZERO, p.row_alt);
                            }
                            for &vx in &[x1, x2, x3, x4] {
                                pt.line_segment([Pos2::new(vx, rect.min.y), Pos2::new(vx, rect.max.y)], Stroke::new(0.8_f32, vdiv));
                            }
                            pt.text(Pos2::new(x0 + 10.0, cy), Align2::LEFT_CENTER, ev.timestamp.format("%H:%M:%S").to_string(), FontId::monospace(10.0), p.ink_dim);
                            pt.with_clip_rect(Rect::from_min_max(Pos2::new(x1 + 10.0, rect.min.y), Pos2::new(x2 - 6.0, rect.max.y)))
                                .text(Pos2::new(x1 + 10.0, cy), Align2::LEFT_CENTER, &ev.proc_name, FontId::proportional(11.5), p.ink);
                            pt.text(Pos2::new(x3 - 8.0, cy), Align2::RIGHT_CENTER, ev.pid.to_string(), FontId::monospace(10.0), p.ink_dim);
                            let ttl = if ev.window_title.is_empty() { "—" } else { &ev.window_title };
                            pt.with_clip_rect(Rect::from_min_max(Pos2::new(x3 + 10.0, rect.min.y), Pos2::new(x4 - 6.0, rect.max.y)))
                                .text(Pos2::new(x3 + 10.0, cy), Align2::LEFT_CENTER, ttl, FontId::proportional(11.0), p.ink_mid);
                            pt.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(0.8_f32, vdiv));

                            let act_rect = Rect::from_min_max(Pos2::new(x4 + 6.0, rect.min.y), Pos2::new(rect.max.x - 6.0, rect.max.y));
                            let mut act_ui = ui.new_child(egui::UiBuilder::new().max_rect(act_rect).layout(Layout::left_to_right(Align::Center)));
                            act_ui.spacing_mut().item_spacing.x = 5.0;
                            if compact_btn(&mut act_ui, if ja { "表示" } else { "VIEW" }, p) {
                                jump_pid = Some(ev.pid);
                            }
                            if compact_btn(&mut act_ui, if ja { "制御" } else { "CTRL" }, p) {
                                open_ctrl = Some(PickedWindowInfo {
                                    hwnd: ev.hwnd,
                                    pid: ev.pid,
                                    proc_name: ev.proc_name.clone(),
                                    exe_path: ev.exe_path.clone(),
                                    window_title: ev.window_title.clone(),
                                });
                            }
                            if compact_btn(&mut act_ui, if ja { "場所" } else { "DIR" }, p) {
                                open_path = Some(ev.exe_path.clone());
                            }
                        }
                    });
            });

        if let Some(pid) = jump_pid {
            self.selected_pid = Some(pid);
            self.tab = ActiveTab::Processes;
        }
        if let Some(info) = open_ctrl {
            self.open_window_control_direct(info);
        }
        if let Some(path) = open_path {
            if let Err(e) = open_file_location(&path) {
                self.notify(e);
            }
        }
    }

    fn render_diag_clipboard(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let ja = self.ja();
        let events: Vec<_> = self
            .shared
            .lock()
            .map(|s| s.clipboard_events.iter().cloned().collect())
            .unwrap_or_default();

        ui.horizontal(|ui| {
            section_heading(
                ui,
                "CLIPBOARD WATCH",
                if ja {
                    "クリップボード更新元の監視ログ（中身は保存せずプロセスのみ記録）"
                } else {
                    "Clipboard owner audit log (tracks writing process only)"
                },
                p,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_btn(ui, if ja { "ログ消去" } else { "CLEAR" }, false, p) {
                    if let Ok(mut st) = self.shared.lock() {
                        st.clipboard_events.clear();
                    }
                }
                ui.label(
                    RichText::new(format!("{} 件", events.len()))
                        .monospace()
                        .size(9.5)
                        .color(p.ink_dim),
                );
            });
        });
        ui.add_space(8.0);

        let mut jump_pid: Option<u32> = None;
        let mut open_path: Option<String> = None;
        let masked = self.store.settings.privacy_mask;

        egui::Frame::none()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.hairline))
            .rounding(Rounding::same(p.card_radius))
            .inner_margin(egui::Margin::same(1.0))
            .show(ui, |ui| {
                let w = ui.available_width();
                let c_time = 74.0_f32;
                let c_fmt = 84.0_f32;
                let c_proc = 164.0_f32;
                let c_pid = 64.0_f32;
                let c_src = 84.0_f32;
                let c_act = 122.0_f32;
                let c_path = (w - c_time - c_fmt - c_proc - c_pid - c_src - c_act).max(140.0);

                let inner_r = (p.card_radius - 1.0).max(0.0);
                let (hrect, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
                let hp = ui.painter();
                hp.rect_filled(hrect, Rounding { nw: inner_r, ne: inner_r, sw: 0.0, se: 0.0 }, p.table_header);
                hp.line_segment([hrect.left_bottom(), hrect.right_bottom()], Stroke::new(1.0_f32, p.rule_strong));
                let hcy = hrect.center().y;
                let hf = FontId::proportional(10.5);
                let hx1 = hrect.min.x + c_time;
                let hx2 = hx1 + c_fmt;
                let hx3 = hx2 + c_proc;
                let hx4 = hx3 + c_pid;
                let hx5 = hx4 + c_src;
                let hx6 = hx5 + c_path;
                for &vx in &[hx1, hx2, hx3, hx4, hx5, hx6] {
                    hp.line_segment([Pos2::new(vx, hrect.min.y + 5.0), Pos2::new(vx, hrect.max.y - 5.0)], Stroke::new(1.0_f32, p.hairline));
                }
                hp.text(Pos2::new(hrect.min.x + 10.0, hcy), Align2::LEFT_CENTER, if ja { "時刻" } else { "TIME" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx1 + 8.0, hcy), Align2::LEFT_CENTER, if ja { "形式" } else { "FORMAT" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx2 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "プロセス名" } else { "PROCESS" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx4 - 8.0, hcy), Align2::RIGHT_CENTER, "PID", hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx4 + 8.0, hcy), Align2::LEFT_CENTER, if ja { "判定" } else { "DETECT" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx5 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "実行ファイル" } else { "EXECUTABLE" }, hf.clone(), p.ink_dim);
                hp.text(Pos2::new(hx6 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "操作" } else { "ACTIONS" }, hf, p.ink_dim);

                if events.is_empty() {
                    ui.add_space(24.0);
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new(if ja {
                                "クリップボードの変更を待機しています。別アプリでコピーすると、書き換えたプロセスがここに記録されます。"
                            } else {
                                "Waiting for clipboard updates. Copy anything in any app to see its owning process here."
                            })
                            .size(11.5)
                            .color(p.ink_dim),
                        );
                    });
                    ui.add_space(24.0);
                    return;
                }

                let row_h = 32.0_f32;
                let vdiv = with_alpha(p.hairline, 110);
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, events.len(), |ui, range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for idx in range {
                            let ev = &events[idx];
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::hover());
                            let x0 = rect.min.x;
                            let x1 = x0 + c_time;
                            let x2 = x1 + c_fmt;
                            let x3 = x2 + c_proc;
                            let x4 = x3 + c_pid;
                            let x5 = x4 + c_src;
                            let x6 = x5 + c_path;
                            let cy = rect.center().y;

                            let pt = ui.painter();
                            if idx % 2 == 1 {
                                pt.rect_filled(rect, Rounding::ZERO, p.row_alt);
                            }
                            for &vx in &[x1, x2, x3, x4, x5, x6] {
                                pt.line_segment([Pos2::new(vx, rect.min.y), Pos2::new(vx, rect.max.y)], Stroke::new(0.8_f32, vdiv));
                            }
                            let fmt_disp = match ev.format_kind.as_str() {
                                "TEXT" => if ja { "テキスト" } else { "TEXT" },
                                "IMAGE" => if ja { "画像" } else { "IMAGE" },
                                "FILES" => if ja { "ファイル" } else { "FILES" },
                                _ => if ja { "データ" } else { "DATA" },
                            };
                            let det_disp = if ev.inferred {
                                if ja { "前面推定" } else { "Inferred" }
                            } else if ja {
                                "直接取得"
                            } else {
                                "Direct"
                            };
                            pt.text(Pos2::new(x0 + 10.0, cy), Align2::LEFT_CENTER, ev.timestamp.format("%H:%M:%S").to_string(), FontId::monospace(10.0), p.ink_dim);
                            pt.text(Pos2::new(x1 + 8.0, cy), Align2::LEFT_CENTER, fmt_disp, FontId::proportional(10.5), p.accent);
                            pt.with_clip_rect(Rect::from_min_max(Pos2::new(x2 + 10.0, rect.min.y), Pos2::new(x3 - 6.0, rect.max.y)))
                                .text(Pos2::new(x2 + 10.0, cy), Align2::LEFT_CENTER, &ev.proc_name, FontId::proportional(11.5), p.ink);
                            pt.text(Pos2::new(x4 - 8.0, cy), Align2::RIGHT_CENTER, if ev.pid == 0 { "—".into() } else { ev.pid.to_string() }, FontId::monospace(10.0), p.ink_dim);
                            pt.text(Pos2::new(x4 + 8.0, cy), Align2::LEFT_CENTER, det_disp, FontId::proportional(10.0), p.ink_dim);
                            let exe_disp = mask_path(&ev.exe_path, masked);
                            pt.with_clip_rect(Rect::from_min_max(Pos2::new(x5 + 10.0, rect.min.y), Pos2::new(x6 - 6.0, rect.max.y)))
                                .text(Pos2::new(x5 + 10.0, cy), Align2::LEFT_CENTER, &exe_disp, FontId::monospace(10.0), p.ink_mid);
                            pt.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(0.8_f32, vdiv));

                            let act_rect = Rect::from_min_max(Pos2::new(x6 + 6.0, rect.min.y), Pos2::new(rect.max.x - 6.0, rect.max.y));
                            let mut act_ui = ui.new_child(egui::UiBuilder::new().max_rect(act_rect).layout(Layout::left_to_right(Align::Center)));
                            act_ui.spacing_mut().item_spacing.x = 5.0;
                            if ev.pid != 0 && compact_btn(&mut act_ui, if ja { "表示" } else { "VIEW" }, p) {
                                jump_pid = Some(ev.pid);
                            }
                            if compact_btn(&mut act_ui, if ja { "場所" } else { "DIR" }, p) {
                                open_path = Some(ev.exe_path.clone());
                            }
                        }
                    });
            });

        if let Some(pid) = jump_pid {
            self.selected_pid = Some(pid);
            self.tab = ActiveTab::Processes;
        }
        if let Some(path) = open_path {
            if let Err(e) = open_file_location(&path) {
                self.notify(e);
            }
        }
    }

    fn render_diag_wake_locks(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        let ja = self.ja();
        if self.wake_report.is_none() {
            self.wake_report = Some(query_wake_locks());
        }

        let mut do_rescan = false;
        let mut do_elevate = false;
        let mut jump_pid: Option<u32> = None;
        let mut copy_text: Option<(String, String)> = None;

        // Snapshot live processes to match wake-lock sources back to running PIDs
        let live_procs: Vec<(u32, String, String)> = self
            .shared
            .lock()
            .ok()
            .and_then(|s| s.snapshot.as_ref().map(|sn| {
                sn.processes
                    .iter()
                    .map(|pr| (pr.pid, pr.name.clone(), pr.exe_path.clone()))
                    .collect()
            }))
            .unwrap_or_default();

        ui.horizontal(|ui| {
            section_heading(
                ui,
                "WAKE LOCKS",
                if ja {
                    "スリープ・画面消灯を阻害している電源リクエスト診断"
                } else {
                    "Active power requests preventing sleep or display off"
                },
                p,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_btn(ui, if ja { "再診断" } else { "RESCAN" }, true, p) {
                    do_rescan = true;
                }
                if let Some(rep) = &self.wake_report {
                    if !rep.items.is_empty()
                        && action_btn(ui, if ja { "すべてコピー" } else { "COPY ALL" }, false, p)
                    {
                        let mut buf = String::new();
                        for it in &rep.items {
                            buf.push_str(&format!(
                                "[{}] [{}] {} | {}\n",
                                it.category, it.kind, it.source, it.reason
                            ));
                        }
                        copy_text = Some((
                            buf,
                            if ja { "一覧をコピーしました".into() } else { "COPIED ALL".into() },
                        ));
                    }
                    ui.label(
                        RichText::new(format!("{}", rep.checked_at.format("%H:%M:%S")))
                            .monospace()
                            .size(9.5)
                            .color(p.ink_dim),
                    );
                }
            });
        });
        ui.add_space(10.0);

        if let Some(rep) = &self.wake_report {
            if rep.requires_admin {
                adaptive_section_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(if ja {
                            "Windows の電源リクエスト一覧（powercfg /requests）を取得するには管理者権限が必要です。"
                        } else {
                            "Administrator privileges are required to query Windows power requests (powercfg /requests)."
                        })
                        .size(12.5)
                        .color(p.ink),
                    );
                    ui.add_space(10.0);
                    if action_btn(ui, if ja { "管理者として再起動 (UAC)" } else { "RELAUNCH AS ADMIN (UAC)" }, true, p) {
                        do_elevate = true;
                    }
                });
            } else if let Some(note) = &rep.raw_note {
                adaptive_section_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(note).size(12.0).color(p.danger));
                });
            } else if rep.items.is_empty() {
                adaptive_section_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add_space(18.0);
                    ui.label(
                        RichText::new(if ja {
                            "現在、スリープや画面消灯を妨げているプロセス・ドライバはありません。"
                        } else {
                            "No processes or drivers are currently blocking sleep or display timeout."
                        })
                        .size(12.5)
                        .color(p.ink),
                    );
                    ui.add_space(18.0);
                });
            } else {
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.hairline))
                    .rounding(Rounding::same(p.card_radius))
                    .inner_margin(egui::Margin::same(1.0))
                    .show(ui, |ui| {
                        let w = ui.available_width();
                        let c_cat = 112.0_f32;
                        let c_kind = 86.0_f32;
                        let c_act = 128.0_f32;
                        let rem = (w - c_cat - c_kind - c_act).max(240.0);
                        let c_src = (rem * 0.54).max(140.0);
                        let c_reason = (rem - c_src).max(100.0);

                        let inner_r = (p.card_radius - 1.0).max(0.0);
                        let (hrect, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
                        let hp = ui.painter();
                        hp.rect_filled(hrect, Rounding { nw: inner_r, ne: inner_r, sw: 0.0, se: 0.0 }, p.table_header);
                        hp.line_segment([hrect.left_bottom(), hrect.right_bottom()], Stroke::new(1.0_f32, p.rule_strong));
                        let hcy = hrect.center().y;
                        let hf = FontId::proportional(10.5);
                        let hx1 = hrect.min.x + c_cat;
                        let hx2 = hx1 + c_kind;
                        let hx3 = hx2 + c_src;
                        let hx4 = hx3 + c_reason;
                        for &vx in &[hx1, hx2, hx3, hx4] {
                            hp.line_segment([Pos2::new(vx, hrect.min.y + 5.0), Pos2::new(vx, hrect.max.y - 5.0)], Stroke::new(1.0_f32, p.hairline));
                        }
                        hp.text(Pos2::new(hrect.min.x + 10.0, hcy), Align2::LEFT_CENTER, if ja { "カテゴリ" } else { "CATEGORY" }, hf.clone(), p.ink_dim);
                        hp.text(Pos2::new(hx1 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "種別" } else { "TYPE" }, hf.clone(), p.ink_dim);
                        hp.text(Pos2::new(hx2 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "プロセス / 発生元" } else { "PROCESS / SOURCE" }, hf.clone(), p.ink_dim);
                        hp.text(Pos2::new(hx3 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "理由" } else { "REASON" }, hf.clone(), p.ink_dim);
                        hp.text(Pos2::new(hx4 + 10.0, hcy), Align2::LEFT_CENTER, if ja { "操作" } else { "ACTIONS" }, hf, p.ink_dim);

                        let row_h = 38.0_f32;
                        let vdiv = with_alpha(p.hairline, 110);
                        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for (idx, it) in rep.items.iter().enumerate() {
                                // Match live PID from WakeLockItem (direct PID, path suffix, or exe filename)
                                let matched_proc = it
                                    .pid
                                    .and_then(|pid| live_procs.iter().find(|(p0, _, _)| *p0 == pid))
                                    .or_else(|| {
                                        let src_low = it.source.to_lowercase();
                                        let suffix = src_low
                                            .split('\\')
                                            .skip(3)
                                            .collect::<Vec<_>>()
                                            .join("\\");
                                        if suffix.len() > 4 {
                                            live_procs.iter().find(|(_, _, exe)| {
                                                !exe.is_empty() && exe.to_lowercase().ends_with(&suffix)
                                            })
                                        } else {
                                            None
                                        }
                                    })
                                    .or_else(|| {
                                        let exe_low = it.exe_name.as_deref()?.to_lowercase();
                                        live_procs.iter().find(|(_, name, exe)| {
                                            name.to_lowercase() == exe_low
                                                || exe.to_lowercase().ends_with(&format!("\\{}", exe_low))
                                                || exe.to_lowercase().ends_with(&format!("/{}", exe_low))
                                        })
                                    });

                                let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::click());
                                let x0 = rect.min.x;
                                let x1 = x0 + c_cat;
                                let x2 = x1 + c_kind;
                                let x3 = x2 + c_src;
                                let x4 = x3 + c_reason;
                                let cy = rect.center().y;
                                {
                                    let pt = ui.painter();
                                    if resp.hovered() {
                                        pt.rect_filled(rect, Rounding::ZERO, p.hover);
                                    } else if idx % 2 == 1 {
                                        pt.rect_filled(rect, Rounding::ZERO, p.row_alt);
                                    }
                                    for &vx in &[x1, x2, x3, x4] {
                                        pt.line_segment([Pos2::new(vx, rect.min.y), Pos2::new(vx, rect.max.y)], Stroke::new(0.8_f32, vdiv));
                                    }
                                    let cat_loc = localize_wake_category(&it.category, ja);
                                    pt.text(Pos2::new(x0 + 10.0, cy), Align2::LEFT_CENTER, cat_loc, FontId::proportional(11.0), p.warn);
                                    pt.text(Pos2::new(x1 + 10.0, cy), Align2::LEFT_CENTER, &it.kind, FontId::monospace(9.5), p.ink_dim);

                                    let src_clip = Rect::from_min_max(Pos2::new(x2 + 10.0, rect.min.y), Pos2::new(x3 - 6.0, rect.max.y));
                                    if let Some((pid, pname, _)) = matched_proc {
                                        pt.with_clip_rect(src_clip).text(
                                            Pos2::new(x2 + 10.0, rect.min.y + 12.0),
                                            Align2::LEFT_CENTER,
                                            format!("{}  (PID {})", pname, pid),
                                            FontId::proportional(11.0),
                                            p.accent,
                                        );
                                        pt.with_clip_rect(src_clip).text(
                                            Pos2::new(x2 + 10.0, rect.max.y - 10.0),
                                            Align2::LEFT_CENTER,
                                            &it.source,
                                            FontId::monospace(8.5),
                                            p.ink_dim,
                                        );
                                    } else {
                                        pt.with_clip_rect(src_clip).text(
                                            Pos2::new(x2 + 10.0, cy),
                                            Align2::LEFT_CENTER,
                                            &it.source,
                                            FontId::monospace(10.0),
                                            p.ink,
                                        );
                                    }
                                    let rsn = if it.reason.is_empty() { "—" } else { &it.reason };
                                    pt.with_clip_rect(Rect::from_min_max(Pos2::new(x3 + 10.0, rect.min.y), Pos2::new(x4 - 6.0, rect.max.y)))
                                        .text(Pos2::new(x3 + 10.0, cy), Align2::LEFT_CENTER, rsn, FontId::proportional(10.5), p.ink_mid);
                                    pt.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(0.8_f32, vdiv));
                                }

                                // Interactive Action Buttons inside the right column
                                let act_rect = Rect::from_min_max(Pos2::new(x4 + 6.0, rect.min.y + 6.0), Pos2::new(rect.max.x - 6.0, rect.max.y - 6.0));
                                let mut act_ui = ui.new_child(
                                    egui::UiBuilder::new()
                                        .max_rect(act_rect)
                                        .layout(Layout::left_to_right(Align::Center)),
                                );
                                if let Some((pid, _, _)) = matched_proc {
                                    if compact_btn(&mut act_ui, if ja { "開く" } else { "OPEN" }, p) {
                                        jump_pid = Some(*pid);
                                    }
                                }
                                if compact_btn(&mut act_ui, if ja { "コピー" } else { "COPY" }, p) {
                                    let full = format!("[{}] {} | {}", it.kind, it.source, it.reason);
                                    copy_text = Some((
                                        full,
                                        if ja { "コピーしました".into() } else { "COPIED".into() },
                                    ));
                                }

                                // Right-click context menu on row
                                let src_cp = it.source.clone();
                                let full_cp = format!("[{}] [{}] {} | {}", it.category, it.kind, it.source, it.reason);
                                let matched_pid_cp = matched_proc.map(|(pid, _, _)| *pid);
                                resp.context_menu(|ui| {
                                    if let Some(pid) = matched_pid_cp {
                                        if ui.button(if ja { "プロセスを開く" } else { "Inspect process" }).clicked() {
                                            jump_pid = Some(pid);
                                            ui.close_menu();
                                        }
                                    }
                                    if ui.button(if ja { "発生元をコピー" } else { "Copy source" }).clicked() {
                                        copy_text = Some((src_cp.clone(), if ja { "発生元をコピーしました".into() } else { "COPIED SOURCE".into() }));
                                        ui.close_menu();
                                    }
                                    if ui.button(if ja { "行全体をコピー" } else { "Copy full row" }).clicked() {
                                        copy_text = Some((full_cp.clone(), if ja { "コピーしました".into() } else { "COPIED".into() }));
                                        ui.close_menu();
                                    }
                                });
                            }
                        });
                    });
            }
        }

        if let Some((txt, msg)) = copy_text {
            ctx.copy_text(txt);
            self.notify(msg);
        }
        if let Some(pid) = jump_pid {
            self.selected_pid = Some(pid);
            self.tab = ActiveTab::Processes;
            self.notify(format!("PID {} を開きました", pid));
        }
        if do_rescan {
            self.wake_report = Some(query_wake_locks());
            self.notify(if ja { "スリープ阻害を再診断しました" } else { "WAKE LOCKS UPDATED" });
        }
        if do_elevate {
            match relaunch_as_admin() {
                Ok(()) => ctx.send_viewport_cmd(ViewportCommand::Close),
                Err(e) => self.notify(e),
            }
        }
    }

    // -----------------------------------------------------------------------
    // TAB 6: ALERTS
    // -----------------------------------------------------------------------
    fn render_alerts_view(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let ja = self.ja();
        ui.horizontal(|ui| {
            section_heading(
                ui,
                &format!("ALERTS  ·  CPU >= {:.0}%  ·  RAM >= {:.0}%", self.store.settings.cpu_alert_pct, self.store.settings.ram_alert_pct),
                &if ja {
                    format!("リソース監視・操作ログ (CPU {:.0}% / メモリ {:.0}% 以上)", self.store.settings.cpu_alert_pct, self.store.settings.ram_alert_pct)
                } else {
                    "Resource guard & action log".into()
                },
                p,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_btn(ui, if ja { "ログ消去" } else { "CLEAR LOG" }, false, p) {
                    if let Ok(mut st) = self.shared.lock() {
                        st.alerts.clear();
                    }
                }
            });
        });
        ui.add_space(10.0);

        let alerts = self
            .shared
            .lock()
            .map(|s| s.alerts.clone())
            .unwrap_or_default();

        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if alerts.is_empty() {
                ui.add_space(28.0);
                ui.label(
                    RichText::new(if ja {
                        "アラートはまだありません。CPU・メモリの高負荷やプロセス操作の履歴がここに記録されます。"
                    } else {
                        "No alerts recorded yet. Resource spikes and process actions appear here."
                    })
                    .size(12.0)
                    .color(p.ink_dim),
                );
                ui.add_space(28.0);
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
        });
    }

    // -----------------------------------------------------------------------
    // RUN NEW TASK MODAL (Ctrl+N)
    // -----------------------------------------------------------------------
    fn render_run_task_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let ja = self.ja();
        let screen = ctx.screen_rect();

        egui::Area::new(egui::Id::new("run_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, Rounding::ZERO, with_alpha(p.canvas, 185));
                if resp.clicked() {
                    self.run_dialog_open = false;
                }
            });

        let modal_w = 460.0_f32.min(screen.width() - 48.0);
        egui::Area::new(egui::Id::new("run_modal"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.rule_strong))
                    .rounding(Rounding::same(p.card_radius))
                    .inner_margin(egui::Margin::same(24.0))
                    .show(ui, |ui| {
                        ui.set_width(modal_w);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(if ja { "新しいタスクの実行" } else { "Run new task" })
                                    .size(17.0)
                                    .strong()
                                    .color(p.ink),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if window_ctrl_btn(ui, "×", true, p) {
                                    self.run_dialog_open = false;
                                }
                            });
                        });
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(if ja {
                                "プログラム名・コマンド・フォルダパスを入力して起動します。"
                            } else {
                                "Enter a program name, command, or folder path to launch."
                            })
                            .size(11.5)
                            .color(p.ink_mid),
                        );
                        ui.add_space(12.0);
                        let resp = ui.add(
                            TextEdit::singleline(&mut self.run_cmd_input)
                                .font(FontId::monospace(12.0))
                                .desired_width(ui.available_width())
                                .hint_text("cmd / powershell / notepad / explorer ..."),
                        );
                        if self.focus_run_input {
                            resp.request_focus();
                            self.focus_run_input = false;
                        }
                        let enter_hit = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            let presets: &[&str] = if cfg!(target_os = "macos") {
                                &["open -a Terminal", "open -a Finder", "open -a Activity\\ Monitor", "open ~"]
                            } else {
                                &["powershell", "cmd", "notepad", "explorer"]
                            };
                            for &preset in presets {
                                if action_btn(ui, preset, false, p) {
                                    self.run_cmd_input = preset.into();
                                }
                            }
                        });
                        ui.add_space(14.0);
                        rule(ui, p);
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if action_btn(ui, if ja { "実行" } else { "RUN" }, true, p) || enter_hit {
                                    let cmd = self.run_cmd_input.clone();
                                    match run_new_task(&cmd) {
                                        Ok(_) => {
                                            self.run_dialog_open = false;
                                            self.run_cmd_input.clear();
                                            self.notify(if ja { format!("起動しました · {}", cmd) } else { format!("LAUNCHED · {}", cmd) });
                                        }
                                        Err(e) => self.notify(e),
                                    }
                                }
                                if action_btn(ui, if ja { "キャンセル" } else { "CANCEL" }, false, p) {
                                    self.run_dialog_open = false;
                                }
                            });
                        });
                    });
            });
    }

    // -----------------------------------------------------------------------
    // FILE LOCK FINDER MODAL (Ctrl+L or Drag & Drop)
    // -----------------------------------------------------------------------
    fn render_lock_finder_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let ja = self.ja();
        let screen = ctx.screen_rect();

        egui::Area::new(egui::Id::new("lock_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, Rounding::ZERO, with_alpha(p.canvas, 185));
                if resp.clicked() {
                    self.lock_finder_open = false;
                }
            });

        let modal_w = 640.0_f32.min(screen.width() - 48.0);
        let mut pending_jump: Option<u32> = None;
        let mut pending_open: Option<String> = None;
        let mut pending_kill: Option<(u32, String)> = None;
        let mut trigger_scan = false;

        egui::Area::new(egui::Id::new("lock_modal"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.rule_strong))
                    .rounding(Rounding::same(p.card_radius))
                    .inner_margin(egui::Margin::same(22.0))
                    .show(ui, |ui| {
                        ui.set_width(modal_w);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(if ja {
                                    "ファイルロック犯人検索"
                                } else {
                                    "File lock finder"
                                })
                                .size(17.5)
                                .strong()
                                .color(p.ink),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if window_ctrl_btn(ui, "×", true, p) {
                                    self.lock_finder_open = false;
                                }
                            });
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(if ja {
                                "削除・移動できないファイルやフォルダを使用中のプロセスを特定します（ウィンドウへ直接ドラッグ＆ドロップも可）。"
                            } else {
                                "Find processes locking a file or folder (you can also drag & drop onto the window)."
                            })
                            .size(11.0)
                            .color(p.ink_mid),
                        );

                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            let input_w = (modal_w - 220.0).max(200.0);
                            let resp = ui.add(
                                TextEdit::singleline(&mut self.lock_path_input)
                                    .font(FontId::monospace(11.5))
                                    .desired_width(input_w)
                                    .hint_text(if ja {
                                        "ファイルまたはフォルダのパス..."
                                    } else {
                                        "File or folder path..."
                                    }),
                            );
                            if self.focus_lock_input {
                                resp.request_focus();
                                self.focus_lock_input = false;
                            }
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                trigger_scan = true;
                            }
                            if action_btn(ui, if ja { "ファイル" } else { "FILE" }, false, p) {
                                if let Some(path) = rfd::FileDialog::new().pick_file() {
                                    self.lock_path_input = path.display().to_string();
                                    trigger_scan = true;
                                }
                            }
                            if action_btn(ui, if ja { "フォルダ" } else { "FOLDER" }, false, p) {
                                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                                    self.lock_path_input = path.display().to_string();
                                    trigger_scan = true;
                                }
                            }
                            if action_btn(ui, if ja { "検索" } else { "SCAN" }, true, p) {
                                trigger_scan = true;
                            }
                        });

                        ui.add_space(14.0);
                        rule(ui, p);
                        ui.add_space(10.0);

                        match &self.lock_results {
                            None => {
                                ui.label(
                                    RichText::new(if ja {
                                        "対象を選択して「検索」を押してください。"
                                    } else {
                                        "Choose a file or folder and click SCAN."
                                    })
                                    .size(11.5)
                                    .color(p.ink_dim),
                                );
                            }
                            Some(Err(err)) => {
                                ui.label(RichText::new(err).size(11.5).color(p.danger));
                            }
                            Some(Ok(list)) if list.is_empty() => {
                                ui.label(
                                    RichText::new(if ja {
                                        "このファイル/フォルダをロックしているプロセスは見つかりませんでした。"
                                    } else {
                                        "No processes are currently locking this file or folder."
                                    })
                                    .size(12.0)
                                    .color(p.ink),
                                );
                            }
                            Some(Ok(list)) => {
                                ui.label(
                                    RichText::new(if ja {
                                        format!("{} 件のプロセスがロックしています", list.len())
                                    } else {
                                        format!("{} locking process(es) found", list.len())
                                    })
                                    .size(11.5)
                                    .strong()
                                    .color(p.ink),
                                );
                                ui.add_space(8.0);

                                egui::Frame::none()
                                    .fill(p.card)
                                    .stroke(Stroke::new(1.0_f32, p.hairline))
                                    .rounding(Rounding::same(p.card_radius))
                                    .inner_margin(egui::Margin::same(1.0))
                                    .show(ui, |ui| {
                                        let w = ui.available_width();
                                        let c_proc = 155.0_f32;
                                        let c_pid = 62.0_f32;
                                        let c_act = 166.0_f32;
                                        let c_path = (w - c_proc - c_pid - c_act).max(120.0);

                                        let inner_r = (p.card_radius - 1.0).max(0.0);
                                        let (hrect, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
                                        let hp = ui.painter();
                                        hp.rect_filled(
                                            hrect,
                                            Rounding {
                                                nw: inner_r,
                                                ne: inner_r,
                                                sw: 0.0,
                                                se: 0.0,
                                            },
                                            p.table_header,
                                        );
                                        hp.line_segment(
                                            [hrect.left_bottom(), hrect.right_bottom()],
                                            Stroke::new(1.0_f32, p.rule_strong),
                                        );
                                        let hcy = hrect.center().y;
                                        let hf = FontId::proportional(10.5);
                                        hp.text(Pos2::new(hrect.min.x + 10.0, hcy), Align2::LEFT_CENTER, if ja { "プロセス名" } else { "PROCESS" }, hf.clone(), p.ink_dim);
                                        hp.text(Pos2::new(hrect.min.x + c_proc + c_pid - 8.0, hcy), Align2::RIGHT_CENTER, "PID", hf.clone(), p.ink_dim);
                                        hp.text(Pos2::new(hrect.min.x + c_proc + c_pid + 8.0, hcy), Align2::LEFT_CENTER, if ja { "実行ファイル" } else { "EXECUTABLE" }, hf.clone(), p.ink_dim);
                                        hp.text(Pos2::new(hrect.min.x + c_proc + c_pid + c_path + 8.0, hcy), Align2::LEFT_CENTER, if ja { "操作" } else { "ACTIONS" }, hf, p.ink_dim);

                                        let row_h = 32.0_f32;
                                        let vdiv = with_alpha(p.hairline, 110);
                                        ScrollArea::vertical()
                                            .max_height(240.0)
                                            .auto_shrink([false, true])
                                            .show(ui, |ui| {
                                                ui.spacing_mut().item_spacing.y = 0.0;
                                                for (idx, item) in list.iter().enumerate() {
                                                    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::hover());
                                                    let x0 = rect.min.x;
                                                    let x1 = x0 + c_proc;
                                                    let x2 = x1 + c_pid;
                                                    let x3 = x2 + c_path;
                                                    let cy = rect.center().y;

                                                    let pt = ui.painter();
                                                    if idx % 2 == 1 {
                                                        pt.rect_filled(rect, Rounding::ZERO, p.row_alt);
                                                    }
                                                    for &vx in &[x1, x2, x3] {
                                                        pt.line_segment([Pos2::new(vx, rect.min.y), Pos2::new(vx, rect.max.y)], Stroke::new(0.8_f32, vdiv));
                                                    }
                                                    let label_txt = if !item.service_name.is_empty() {
                                                        format!("{} [{}]", item.proc_name, item.service_name)
                                                    } else if !item.app_name.is_empty()
                                                        && !item.app_name.eq_ignore_ascii_case(&item.proc_name)
                                                    {
                                                        format!("{} ({})", item.proc_name, item.app_name)
                                                    } else {
                                                        item.proc_name.clone()
                                                    };
                                                    pt.with_clip_rect(Rect::from_min_max(Pos2::new(x0 + 10.0, rect.min.y), Pos2::new(x1 - 6.0, rect.max.y)))
                                                        .text(Pos2::new(x0 + 10.0, cy), Align2::LEFT_CENTER, label_txt, FontId::proportional(11.5), p.ink);
                                                    pt.text(Pos2::new(x2 - 8.0, cy), Align2::RIGHT_CENTER, item.pid.to_string(), FontId::monospace(10.0), p.ink_dim);
                                                    pt.with_clip_rect(Rect::from_min_max(Pos2::new(x2 + 8.0, rect.min.y), Pos2::new(x3 - 6.0, rect.max.y)))
                                                        .text(Pos2::new(x2 + 8.0, cy), Align2::LEFT_CENTER, &item.exe_path, FontId::monospace(10.0), p.ink_mid);
                                                    pt.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(0.8_f32, vdiv));

                                                    let act_rect = Rect::from_min_max(Pos2::new(x3 + 6.0, rect.min.y), Pos2::new(rect.max.x - 6.0, rect.max.y));
                                                    let mut act_ui = ui.new_child(
                                                        egui::UiBuilder::new()
                                                            .max_rect(act_rect)
                                                            .layout(Layout::left_to_right(Align::Center)),
                                                    );
                                                    act_ui.spacing_mut().item_spacing.x = 5.0;
                                                    if compact_btn(&mut act_ui, if ja { "表示" } else { "VIEW" }, p) {
                                                        pending_jump = Some(item.pid);
                                                    }
                                                    if compact_btn(&mut act_ui, if ja { "場所" } else { "DIR" }, p) {
                                                        pending_open = Some(item.exe_path.clone());
                                                    }
                                                    if compact_btn(&mut act_ui, if ja { "終了" } else { "END" }, p) {
                                                        pending_kill = Some((item.pid, item.proc_name.clone()));
                                                    }
                                                }
                                            });
                                    });
                            }
                        }

                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if action_btn(ui, if ja { "閉じる" } else { "CLOSE" }, false, p) {
                                    self.lock_finder_open = false;
                                }
                            });
                        });
                    });
            });

        if trigger_scan {
            self.run_lock_scan();
        }
        if let Some(pid) = pending_jump {
            self.selected_pid = Some(pid);
            self.tab = ActiveTab::Processes;
            self.lock_finder_open = false;
            self.notify(format!("PID {} を表示しました", pid));
        }
        if let Some(path) = pending_open {
            if let Err(e) = open_file_location(&path) {
                self.notify(e);
            }
        }
        if let Some((pid, name)) = pending_kill {
            self.execute_end_task(pid, &name);
            std::thread::sleep(Duration::from_millis(120));
            self.run_lock_scan();
        }
    }

    // -----------------------------------------------------------------------
    // WINDOW PICKER MODAL (Countdown -> Click Any Window -> Source File)
    // -----------------------------------------------------------------------
    fn render_window_picker_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let ja = self.ja();
        let screen = ctx.screen_rect();
        let status = self
            .picker_runtime
            .lock()
            .map(|r| r.status.clone())
            .unwrap_or(PickerStatus::Idle);

        egui::Area::new(egui::Id::new("picker_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, Rounding::ZERO, with_alpha(p.canvas, 175));
                if resp.clicked() && matches!(status, PickerStatus::Captured(_) | PickerStatus::Idle) {
                    self.cancel_window_picker();
                }
            });

        let modal_w = 570.0_f32.min(screen.width() - 48.0);
        let mut restart_delay: Option<u64> = None;
        let mut do_cancel = false;
        let mut do_open_path: Option<String> = None;
        let mut do_copy_path: Option<String> = None;
        let mut do_jump_pid: Option<u32> = None;
        let mut do_kill: Option<(u32, String)> = None;
        let mut do_win_topmost: Option<(PickedWindowInfo, bool)> = None;
        let mut do_win_opacity: Option<(PickedWindowInfo, u8)> = None;
        let mut do_win_click_through: Option<(PickedWindowInfo, bool)> = None;
        let mut do_win_borderless: Option<(PickedWindowInfo, bool)> = None;
        let mut do_win_reset: Option<isize> = None;
        let mut do_win_reset_all = false;

        // Clean out any closed windows from modified tracker
        self.modified_windows.retain(|&h, _| is_window_alive(h));
        let mod_list: Vec<ModifiedWindowEntry> = self.modified_windows.values().cloned().collect();

        egui::Area::new(egui::Id::new("picker_modal"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.rule_strong))
                    .rounding(Rounding::same(p.card_radius))
                    .inner_margin(egui::Margin::same(22.0))
                    .show(ui, |ui| {
                        ui.set_width(modal_w);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(if ja {
                                    "ウィンドウ特定・制御"
                                } else {
                                    "Window inspector & control"
                                })
                                .size(17.0)
                                .strong()
                                .color(p.ink),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if window_ctrl_btn(ui, "×", true, p) {
                                    do_cancel = true;
                                }
                            });
                        });

                        ui.add_space(10.0);
                        rule(ui, p);
                        ui.add_space(14.0);

                        match &status {
                            PickerStatus::Countdown {
                                remaining_ms,
                                delay_secs,
                            } => {
                                let rem_secs = (*remaining_ms as f32) / 1000.0;
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new(format!("{:.1} s", rem_secs))
                                            .monospace()
                                            .size(34.0)
                                            .strong()
                                            .color(p.accent),
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(if ja {
                                            "カウント後にクリック待機へ切り替わります。対象ウィンドウを前面に出してお待ちください。"
                                        } else {
                                            "Switch to your target window now. Click capture arms when countdown ends."
                                        })
                                        .size(11.5)
                                        .color(p.ink),
                                    );
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(if ja {
                                            "（このアプリを最小化しても自動で検知して復帰します / Esc でキャンセル）"
                                        } else {
                                            "(Works even if Taskscope is minimized · Press Esc to cancel)"
                                        })
                                        .size(10.5)
                                        .color(p.ink_dim),
                                    );
                                });
                                ui.add_space(12.0);
                                let total = (*delay_secs as f32 * 1000.0).max(1.0);
                                let prog = (1.0 - (*remaining_ms as f32 / total)).clamp(0.0, 1.0);
                                let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 5.0), Sense::hover());
                                let brad = Rounding::same(if p.is_fluent { 2.5 } else { 0.0 });
                                ui.painter().rect_filled(bar_rect, brad, p.hairline);
                                ui.painter().rect_filled(
                                    Rect::from_min_size(bar_rect.min, Vec2::new(bar_rect.width() * prog, bar_rect.height())),
                                    brad,
                                    p.accent,
                                );
                                ui.add_space(14.0);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(if ja { "待機秒数:" } else { "Delay:" }).size(11.0).color(p.ink_dim));
                                    for (lbl, d) in [(if ja { "すぐ" } else { "Now" }, 0u64), ("3s", 3), ("5s", 5)] {
                                        if toggle_btn(ui, lbl, self.picker_delay_secs == d, p) {
                                            restart_delay = Some(d);
                                        }
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if action_btn(ui, if ja { "キャンセル" } else { "CANCEL" }, false, p) {
                                            do_cancel = true;
                                        }
                                    });
                                });
                            }
                            PickerStatus::WaitingForClick { preview } => {
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new(if ja {
                                            "クリック待機中 — 調べたいウィンドウをクリックしてください"
                                        } else {
                                            "ARMED — Click any window on screen to inspect & control"
                                        })
                                        .size(13.5)
                                        .strong()
                                        .color(p.accent),
                                    );
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(if ja {
                                            "右クリック または Esc キーで中止できます"
                                        } else {
                                            "Right-click or press Esc to cancel"
                                        })
                                        .size(10.5)
                                        .color(p.ink_dim),
                                    );
                                });
                                ui.add_space(12.0);
                                adaptive_section_frame(p).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    if let Some(prev) = preview {
                                        catalog_row(ui, if ja { "カーソル下" } else { "HOVER" }, &format!("{} (PID {})", prev.proc_name, prev.pid), false, p);
                                        let ttl = if prev.window_title.is_empty() { "—" } else { &prev.window_title };
                                        catalog_row(ui, if ja { "タイトル" } else { "TITLE" }, ttl, false, p);
                                        catalog_row(ui, if ja { "元ファイル" } else { "FILE" }, &prev.exe_path, false, p);
                                    } else {
                                        ui.label(RichText::new("...").size(11.0).color(p.ink_dim));
                                    }
                                });
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if action_btn(ui, if ja { "キャンセル" } else { "CANCEL" }, false, p) {
                                            do_cancel = true;
                                        }
                                    });
                                });
                            }
                            PickerStatus::Captured(info) => {
                                let masked = self.store.settings.privacy_mask;
                                let exe_disp = mask_path(&info.exe_path, masked);
                                let title_disp = if info.window_title.is_empty() {
                                    "—".to_string()
                                } else {
                                    info.window_title.clone()
                                };

                                adaptive_section_frame(p).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    catalog_row(ui, if ja { "プロセス名" } else { "PROCESS" }, &info.proc_name, false, p);
                                    catalog_row(ui, "PID", &info.pid.to_string(), false, p);
                                    catalog_row(ui, if ja { "ウィンドウ" } else { "WINDOW" }, &title_disp, false, p);
                                    if catalog_row(ui, if ja { "元ファイル" } else { "SOURCE FILE" }, &exe_disp, true, p) {
                                        do_copy_path = Some(info.exe_path.clone());
                                    }
                                });

                                // Integrated Window Control Panel
                                if let Some(wstate) = get_window_control_state(info.hwnd) {
                                    ui.add_space(10.0);
                                    adaptive_section_frame(p).show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        section_heading(ui, "WINDOW CONTROL", if ja { "ウィンドウ制御" } else { "Window control" }, p);
                                        ui.add_space(8.0);
                                        ui.horizontal_wrapped(|ui| {
                                            if toggle_btn(ui, if ja { "常に最前面" } else { "Topmost" }, wstate.topmost, p) {
                                                do_win_topmost = Some((info.clone(), !wstate.topmost));
                                            }
                                            if toggle_btn(ui, if ja { "クリックスルー" } else { "Click-through" }, wstate.click_through, p) {
                                                do_win_click_through = Some((info.clone(), !wstate.click_through));
                                            }
                                            if toggle_btn(ui, if ja { "枠なし表示" } else { "Borderless" }, wstate.borderless, p) {
                                                do_win_borderless = Some((info.clone(), !wstate.borderless));
                                            }
                                            if self.modified_windows.contains_key(&info.hwnd)
                                                && action_btn(ui, if ja { "元に戻す" } else { "RESET" }, false, p)
                                            {
                                                do_win_reset = Some(info.hwnd);
                                            }
                                        });
                                        ui.add_space(8.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(if ja {
                                                    format!("不透明度 {}%", wstate.opacity_pct)
                                                } else {
                                                    format!("Opacity {}%", wstate.opacity_pct)
                                                })
                                                .monospace()
                                                .size(10.5)
                                                .color(p.ink_mid),
                                            );
                                            let mut op_val = wstate.opacity_pct;
                                            let sl = ui.add(
                                                egui::Slider::new(&mut op_val, 25..=100)
                                                    .show_value(false),
                                            );
                                            if sl.changed() {
                                                do_win_opacity = Some((info.clone(), op_val));
                                            }
                                            for pct in [100u8, 85, 65, 45] {
                                                if compact_btn(ui, &format!("{}%", pct), p) {
                                                    do_win_opacity = Some((info.clone(), pct));
                                                }
                                            }
                                        });
                                    });
                                }

                                ui.add_space(12.0);
                                ui.horizontal_wrapped(|ui| {
                                    if action_btn(ui, if ja { "ファイルの場所を開く" } else { "OPEN LOCATION" }, true, p) {
                                        do_open_path = Some(info.exe_path.clone());
                                    }
                                    if action_btn(ui, if ja { "パスをコピー" } else { "COPY PATH" }, false, p) {
                                        do_copy_path = Some(info.exe_path.clone());
                                    }
                                    if action_btn(ui, if ja { "プロセスを表示" } else { "INSPECT" }, false, p) {
                                        do_jump_pid = Some(info.pid);
                                    }
                                    if action_btn(ui, if ja { "もう一度 (3秒後)" } else { "PICK AGAIN (3s)" }, false, p) {
                                        restart_delay = Some(3);
                                    }
                                    if danger_btn(ui, if ja { "タスク終了" } else { "END TASK" }, false, p) {
                                        do_kill = Some((info.pid, info.proc_name.clone()));
                                    }
                                });
                            }
                            PickerStatus::Idle | PickerStatus::Cancelled => {
                                ui.horizontal(|ui| {
                                    if action_btn(ui, if ja { "3秒後に開始" } else { "START (3s)" }, true, p) {
                                        restart_delay = Some(3);
                                    }
                                    if action_btn(ui, if ja { "閉じる" } else { "CLOSE" }, false, p) {
                                        do_cancel = true;
                                    }
                                });
                            }
                        }

                        // Safety tracker: always allow restoring any modified window (prevents click-through lockout!)
                        if !mod_list.is_empty() {
                            ui.add_space(12.0);
                            rule(ui, p);
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(if ja {
                                        format!("制御中のウィンドウ ({} 件)", mod_list.len())
                                    } else {
                                        format!("Modified windows ({})", mod_list.len())
                                    })
                                    .size(10.5)
                                    .color(p.ink_dim),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if compact_btn(ui, if ja { "すべて元に戻す" } else { "RESET ALL" }, p) {
                                        do_win_reset_all = true;
                                    }
                                });
                            });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                for m in &mod_list {
                                    if compact_btn(ui, &format!("↺ {}", truncate_str(&m.title, 18)), p) {
                                        do_win_reset = Some(m.hwnd);
                                    }
                                }
                            });
                        }
                    });
            });

        if let Some((info, next)) = do_win_topmost {
            self.ensure_window_backup(&info);
            match set_window_topmost(info.hwnd, next) {
                Ok(()) => self.notify(if ja {
                    if next { "常に最前面に設定しました" } else { "最前面を解除しました" }
                } else if next { "TOPMOST ON" } else { "TOPMOST OFF" }),
                Err(e) => self.notify(e),
            }
        }
        if let Some((info, pct)) = do_win_opacity {
            self.ensure_window_backup(&info);
            if let Err(e) = set_window_opacity(info.hwnd, pct) {
                self.notify(e);
            }
        }
        if let Some((info, next)) = do_win_click_through {
            self.ensure_window_backup(&info);
            match set_window_click_through(info.hwnd, next) {
                Ok(()) => self.notify(if ja {
                    if next { "クリックスルーを有効にしました（この画面から復元できます）" } else { "クリックスルーを解除しました" }
                } else if next { "CLICK-THROUGH ON" } else { "CLICK-THROUGH OFF" }),
                Err(e) => self.notify(e),
            }
        }
        if let Some((info, next)) = do_win_borderless {
            self.ensure_window_backup(&info);
            let orig = self
                .modified_windows
                .get(&info.hwnd)
                .map(|m| m.orig_style)
                .unwrap_or(0);
            if let Err(e) = set_window_borderless(info.hwnd, next, orig) {
                self.notify(e);
            }
        }
        if let Some(hwnd) = do_win_reset {
            if let Some(entry) = self.modified_windows.remove(&hwnd) {
                match reset_window_control(entry.hwnd, entry.orig_style, entry.orig_ex_style) {
                    Ok(()) => self.notify(if ja {
                        format!("ウィンドウを元に戻しました · {}", entry.proc_name)
                    } else {
                        format!("WINDOW RESTORED · {}", entry.proc_name)
                    }),
                    Err(e) => self.notify(e),
                }
            }
        }
        if do_win_reset_all {
            let all: Vec<ModifiedWindowEntry> = self.modified_windows.drain().map(|(_, v)| v).collect();
            for entry in all {
                let _ = reset_window_control(entry.hwnd, entry.orig_style, entry.orig_ex_style);
            }
            self.notify(if ja { "すべてのウィンドウを元に戻しました" } else { "ALL WINDOWS RESTORED" });
        }

        if do_cancel {
            self.cancel_window_picker();
        } else if let Some(d) = restart_delay {
            self.start_window_picker(ctx, d);
        }
        if let Some(path) = do_open_path {
            if let Err(e) = open_file_location(&path) {
                self.notify(e);
            }
        }
        if let Some(path) = do_copy_path {
            ctx.copy_text(path);
            self.notify(if ja { "実行パスをコピーしました" } else { "COPIED PATH" });
        }
        if let Some(pid) = do_jump_pid {
            self.selected_pid = Some(pid);
            self.tab = ActiveTab::Processes;
            self.cancel_window_picker();
        }
        if let Some((pid, name)) = do_kill {
            self.execute_end_task(pid, &name);
            self.cancel_window_picker();
        }
    }

    // -----------------------------------------------------------------------
    // SETTINGS MODAL (Clean Neutral Toggles, Full Japanese Localization)
    // -----------------------------------------------------------------------
    fn render_settings_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let ja = self.ja();
        let screen = ctx.screen_rect();

        egui::Area::new(egui::Id::new("settings_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, Rounding::ZERO, with_alpha(p.canvas, 185));
                if resp.clicked() {
                    self.settings_open = false;
                }
            });

        let modal_w = 640.0_f32.min(screen.width() - 48.0);
        egui::Area::new(egui::Id::new("settings_modal"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.rule_strong))
                    .rounding(Rounding::same(p.card_radius))
                    .inner_margin(egui::Margin::same(22.0))
                    .show(ui, |ui| {
                        ui.set_width(modal_w);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(if ja { "設定" } else { "Settings" })
                                    .size(18.0)
                                    .strong()
                                    .color(p.ink),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if window_ctrl_btn(ui, "×", true, p) {
                                    self.settings_open = false;
                                }
                            });
                        });

                        ui.add_space(10.0);

                        ScrollArea::vertical()
                            .id_salt("settings_body_scroll")
                            .max_height((screen.height() - 180.0).max(380.0))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                // Section 01: Appearance
                                adaptive_section_frame(p).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    section_heading(ui, "01 / APPEARANCE", if ja { "外観・表示" } else { "Appearance" }, p);
                                    ui.add_space(8.0);
                                    rule(ui, p);

                                    setting_row(ui, if ja { "言語" } else { "LANGUAGE" }, p, |ui| {
                                        for &lang in Language::all() {
                                            if toggle_btn(ui, lang.label(), self.store.settings.language == lang, p) {
                                                self.store.settings.language = lang;
                                                self.store.save();
                                            }
                                        }
                                    });

                                    setting_row(ui, if ja { "テーマ" } else { "THEME" }, p, |ui| {
                                        for &tk in ThemeKind::all() {
                                            if toggle_btn(ui, tk.label(ja), self.store.settings.theme == tk, p) {
                                                self.apply_theme_and_save(ctx, tk);
                                            }
                                        }
                                    });

                                    setting_row(ui, if ja { "フォント" } else { "FONT" }, p, |ui| {
                                        for &fp in FontPreset::all() {
                                            if toggle_btn(ui, fp.label(), self.store.settings.font_preset == fp, p) {
                                                self.store.settings.font_preset = fp;
                                                apply_fonts(ctx, fp);
                                                self.store.save();
                                            }
                                        }
                                    });

                                    setting_row(ui, if ja { "ウィンドウ" } else { "WINDOW" }, p, |ui| {
                                        if toggle_btn(
                                            ui,
                                            if ja { "常に最前面" } else { "Always on top" },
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
                                        if toggle_btn(
                                            ui,
                                            if ja { "プライバシーマスク" } else { "Privacy mask" },
                                            self.store.settings.privacy_mask,
                                            p,
                                        ) {
                                            self.store.settings.privacy_mask = !self.store.settings.privacy_mask;
                                            self.store.save();
                                        }
                                    });
                                });

                                ui.add_space(10.0);

                                // Section 02: Monitoring & Hardware
                                adaptive_section_frame(p).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    section_heading(ui, "02 / HARDWARE & MONITORING", if ja { "モニタリング・ハードウェア" } else { "Hardware & Monitoring" }, p);
                                    ui.add_space(8.0);
                                    rule(ui, p);

                                    setting_row(ui, if ja { "PC 形状 (ハードウェア図)" } else { "CHASSIS TYPE" }, p, |ui| {
                                        for &ff in ChassisFormFactor::all() {
                                            if toggle_btn(ui, ff.label(ja), self.store.settings.chassis_form == ff, p) {
                                                self.store.settings.chassis_form = ff;
                                                self.selected_chassis_part = None;
                                                self.store.save();
                                            }
                                        }
                                    });

                                    setting_row(ui, if ja { "更新間隔" } else { "REFRESH RATE" }, p, |ui| {
                                        for &rr in RefreshRate::all() {
                                            if toggle_btn(ui, rr.label(ja), self.store.settings.refresh_rate == rr, p) {
                                                self.store.settings.refresh_rate = rr;
                                                self.store.save();
                                                self.sync_worker_settings();
                                            }
                                        }
                                    });

                                    setting_row(ui, if ja { "電気代単価 (/kWh)" } else { "POWER RATE" }, p, |ui| {
                                        for rate in [27.0_f32, 31.0, 36.0, 40.0] {
                                            let active = (self.store.settings.electricity_yen_per_kwh - rate).abs() < 0.5;
                                            if toggle_btn(ui, &format!("{:.0}円", rate), active, p) {
                                                self.store.settings.electricity_yen_per_kwh = rate;
                                                self.store.save();
                                            }
                                        }
                                    });

                                    setting_row(ui, if ja { "CPU 警告しきい値" } else { "CPU ALERT" }, p, |ui| {
                                        for v in [70.0_f32, 85.0, 95.0] {
                                            if toggle_btn(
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

                                    setting_row(ui, if ja { "メモリ警告しきい値" } else { "RAM ALERT" }, p, |ui| {
                                        for v in [80.0_f32, 88.0, 95.0] {
                                            if toggle_btn(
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

                                    setting_row(ui, if ja { "安全確認" } else { "SAFETY" }, p, |ui| {
                                        if toggle_btn(
                                            ui,
                                            if ja { "終了前に2段階確認" } else { "2-step kill confirm" },
                                            self.store.settings.confirm_before_kill,
                                            p,
                                        ) {
                                            self.store.settings.confirm_before_kill = !self.store.settings.confirm_before_kill;
                                            self.store.save();
                                        }
                                    });
                                });

                                ui.add_space(10.0);

                                // Section 03: Version & Update
                                adaptive_section_frame(p).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    section_heading(
                                        ui,
                                        "03 / VERSION & UPDATE",
                                        if ja { "バージョン情報・アップデート" } else { "Version & Updates" },
                                        p,
                                    );
                                    ui.add_space(8.0);
                                    rule(ui, p);

                                    let upd_status = self
                                        .updater
                                        .lock()
                                        .map(|u| u.status.clone())
                                        .unwrap_or(UpdateStatus::Idle);

                                    setting_row(ui, if ja { "現在のバージョン" } else { "VERSION" }, p, |ui| {
                                        ui.label(
                                            RichText::new(format!("TASKSCOPE v{}", CURRENT_VERSION))
                                                .monospace()
                                                .size(11.5)
                                                .strong()
                                                .color(p.ink),
                                        );
                                        ui.add_space(8.0);
                                        match &upd_status {
                                            UpdateStatus::Idle => {
                                                ui.label(RichText::new(if ja { "未確認" } else { "Not checked" }).size(10.5).color(p.ink_dim));
                                            }
                                            UpdateStatus::Checking => {
                                                ui.label(RichText::new(if ja { "確認中..." } else { "Checking..." }).size(10.5).color(p.ink_dim));
                                            }
                                            UpdateStatus::UpToDate { checked_at } => {
                                                ui.label(
                                                    RichText::new(if ja {
                                                        format!("最新です ({})", checked_at.format("%H:%M"))
                                                    } else {
                                                        format!("Up to date ({})", checked_at.format("%H:%M"))
                                                    })
                                                    .size(10.5)
                                                    .color(p.ink_mid),
                                                );
                                            }
                                            UpdateStatus::Available(info) => {
                                                ui.label(RichText::new(format!("{} 利用可能", info.tag_name)).size(11.0).strong().color(p.accent));
                                            }
                                            UpdateStatus::Downloading { downloaded, total, .. } => {
                                                let pct = if *total > 0 { (*downloaded as f64 / *total as f64 * 100.0).min(100.0) } else { 0.0 };
                                                ui.label(RichText::new(format!("{:.0}%", pct)).monospace().size(11.0).color(p.accent));
                                            }
                                            UpdateStatus::Applying { version } => {
                                                ui.label(RichText::new(format!("v{} 適用中...", version)).size(10.5).color(p.accent));
                                            }
                                            UpdateStatus::Error(err) => {
                                                ui.label(RichText::new(err).size(10.0).color(p.danger));
                                            }
                                        }
                                    });

                                    setting_row(ui, if ja { "操作" } else { "ACTIONS" }, p, |ui| {
                                        let is_busy = matches!(
                                            upd_status,
                                            UpdateStatus::Checking
                                                | UpdateStatus::Downloading { .. }
                                                | UpdateStatus::Applying { .. }
                                        );
                                        if !is_busy && action_btn(ui, if ja { "アプデ確認" } else { "CHECK UPDATE" }, false, p) {
                                            check_for_updates(self.updater.clone(), ctx.clone(), false);
                                        }
                                        if let UpdateStatus::Available(info) = upd_status.clone() {
                                            if action_btn(ui, if ja { "今すぐアプデ" } else { "UPDATE NOW" }, true, p) {
                                                self.settings_open = false;
                                                self.update_modal_open = true;
                                                download_and_install(self.updater.clone(), info, ctx.clone());
                                            }
                                        }
                                        if action_btn(ui, "GitHub Release", false, p) {
                                            open_releases_page();
                                        }
                                    });

                                    setting_row(ui, if ja { "起動時チェック" } else { "AUTO CHECK" }, p, |ui| {
                                        if toggle_btn(
                                            ui,
                                            if ja { "起動時にアプデを確認" } else { "Check on startup" },
                                            self.store.settings.auto_check_updates,
                                            p,
                                        ) {
                                            self.store.settings.auto_check_updates = !self.store.settings.auto_check_updates;
                                            self.store.save();
                                        }
                                    });
                                });
                            });

                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if action_btn(ui, if ja { "JSON 書き出し" } else { "EXPORT JSON" }, false, p) {
                                self.export_json_snapshot();
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if action_btn(ui, if ja { "閉じる" } else { "DONE" }, true, p) {
                                    self.settings_open = false;
                                }
                            });
                        });
                    });
            });
    }

    fn render_update_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let ja = self.ja();
        let screen = ctx.screen_rect();
        let status = self
            .updater
            .lock()
            .map(|u| u.status.clone())
            .unwrap_or(UpdateStatus::Idle);

        egui::Area::new(egui::Id::new("update_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, Rounding::ZERO, with_alpha(p.canvas, 185));
                if resp.clicked()
                    && !matches!(status, UpdateStatus::Downloading { .. } | UpdateStatus::Applying { .. })
                {
                    self.update_modal_open = false;
                }
            });

        let modal_w = 540.0_f32.min(screen.width() - 48.0);
        egui::Area::new(egui::Id::new("update_modal"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.rule_strong))
                    .rounding(Rounding::same(p.card_radius))
                    .inner_margin(egui::Margin::same(24.0))
                    .show(ui, |ui| {
                        ui.set_width(modal_w);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(if ja { "アップデート" } else { "Software Update" })
                                    .size(18.0)
                                    .strong()
                                    .color(p.ink),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if !matches!(status, UpdateStatus::Downloading { .. } | UpdateStatus::Applying { .. })
                                    && window_ctrl_btn(ui, "×", true, p)
                                {
                                    self.update_modal_open = false;
                                }
                            });
                        });

                        ui.add_space(10.0);
                        rule(ui, p);
                        ui.add_space(12.0);

                        match status {
                            UpdateStatus::Available(info) => {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("v{}  →  {}", CURRENT_VERSION, info.tag_name))
                                            .monospace()
                                            .size(14.0)
                                            .strong()
                                            .color(p.accent),
                                    );
                                    if info.asset_size > 0 {
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} · {:.1} MB",
                                                    info.asset_name,
                                                    info.asset_size as f64 / (1024.0 * 1024.0)
                                                ))
                                                .monospace()
                                                .size(10.5)
                                                .color(p.ink_dim),
                                            );
                                        });
                                    }
                                });
                                ui.add_space(8.0);

                                if !info.body.trim().is_empty() {
                                    egui::Frame::none()
                                        .fill(p.well)
                                        .stroke(Stroke::new(1.0_f32, p.hairline))
                                        .rounding(Rounding::same(p.radius))
                                        .inner_margin(egui::Margin::same(12.0))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ScrollArea::vertical()
                                                .id_salt("update_notes_scroll")
                                                .max_height(210.0)
                                                .auto_shrink([false, false])
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(&info.body)
                                                            .size(11.5)
                                                            .color(p.ink_mid),
                                                    );
                                                });
                                        });
                                    ui.add_space(12.0);
                                }

                                ui.horizontal(|ui| {
                                    if action_btn(ui, if ja { "GitHub で見る" } else { "OPEN GITHUB" }, false, p) {
                                        open_url(&info.html_url);
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if action_btn(
                                            ui,
                                            if ja { "今すぐ更新して再起動" } else { "UPDATE & RESTART" },
                                            true,
                                            p,
                                        ) {
                                            download_and_install(self.updater.clone(), info.clone(), ctx.clone());
                                        }
                                        if action_btn(ui, if ja { "あとで" } else { "LATER" }, false, p) {
                                            self.update_modal_open = false;
                                        }
                                    });
                                });
                            }
                            UpdateStatus::Downloading { info, downloaded, total } => {
                                let ratio = if total > 0 {
                                    (downloaded as f32 / total as f32).clamp(0.0, 1.0)
                                } else {
                                    0.0
                                };
                                ui.label(
                                    RichText::new(if ja {
                                        format!("{} をダウンロードしています...", info.tag_name)
                                    } else {
                                        format!("Downloading {}...", info.tag_name)
                                    })
                                    .size(13.0)
                                    .color(p.ink),
                                );
                                ui.add_space(8.0);
                                let (bar_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 10.0),
                                    Sense::hover(),
                                );
                                let pt = ui.painter();
                                pt.rect_filled(bar_rect, Rounding::same(p.radius), p.well);
                                pt.rect_filled(
                                    Rect::from_min_size(
                                        bar_rect.min,
                                        Vec2::new(bar_rect.width() * ratio, bar_rect.height()),
                                    ),
                                    Rounding::same(p.radius),
                                    p.accent,
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(format!(
                                        "{:.1} MB / {:.1} MB ({:.0}%)",
                                        downloaded as f64 / (1024.0 * 1024.0),
                                        total as f64 / (1024.0 * 1024.0),
                                        ratio * 100.0
                                    ))
                                    .monospace()
                                    .size(11.0)
                                    .color(p.ink_mid),
                                );
                            }
                            UpdateStatus::Applying { version } => {
                                ui.label(
                                    RichText::new(if ja {
                                        format!("v{} をインストールして再起動しています...", version)
                                    } else {
                                        format!("Installing v{} and restarting...", version)
                                    })
                                    .size(13.0)
                                    .color(p.accent),
                                );
                            }
                            UpdateStatus::Error(err) => {
                                ui.label(RichText::new(err).size(12.0).color(p.danger));
                                ui.add_space(12.0);
                                ui.horizontal(|ui| {
                                    if action_btn(ui, if ja { "GitHub から手動DL" } else { "OPEN GITHUB" }, false, p) {
                                        open_releases_page();
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if action_btn(ui, if ja { "閉じる" } else { "CLOSE" }, true, p) {
                                            self.update_modal_open = false;
                                        }
                                    });
                                });
                            }
                            _ => {
                                ui.label(
                                    RichText::new(if ja {
                                        format!("現在のバージョン v{} は最新です。", CURRENT_VERSION)
                                    } else {
                                        format!("Taskscope v{} is up to date.", CURRENT_VERSION)
                                    })
                                    .size(12.5)
                                    .color(p.ink),
                                );
                                ui.add_space(12.0);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if action_btn(ui, if ja { "閉じる" } else { "CLOSE" }, true, p) {
                                        self.update_modal_open = false;
                                    }
                                });
                            }
                        }
                    });
            });
    }
}

fn section_heading(ui: &mut egui::Ui, mono_text: &str, fluent_text: &str, p: &Palette) {
    if p.is_fluent {
        ui.label(RichText::new(fluent_text).size(13.5).strong().color(p.ink));
    } else {
        ui.label(RichText::new(mono_text).monospace().size(11.5).strong().color(p.ink));
    }
}

fn kpi_metric(ui: &mut egui::Ui, width: f32, label: &str, value: &str, ratio: f32, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 54.0), Sense::hover());
    let pt = ui.painter();
    let draw_rect = rect.shrink(0.5);
    let fill = if p.is_fluent { p.card } else { p.surface };
    let rad = Rounding::same(if p.is_fluent { p.card_radius } else { p.radius });
    pt.rect(draw_rect, rad, fill, Stroke::new(1.0_f32, p.hairline));

    pt.text(
        Pos2::new(rect.min.x + 12.0, rect.min.y + 16.0),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(11.0),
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
        Pos2::new(rect.min.x + 12.0, rect.max.y - 11.0),
        Pos2::new(rect.max.x - 12.0, rect.max.y - 7.5),
    );
    let brad = Rounding::same(if p.is_fluent { bar.height() * 0.5 } else { 0.0 });
    pt.rect_filled(bar, brad, p.hairline);
    let clamped = ratio.clamp(0.0, 1.0);
    if clamped > 0.002 {
        let fill_w = (bar.width() * clamped).max(if p.is_fluent { bar.height() } else { 1.0 });
        pt.rect_filled(
            Rect::from_min_size(bar.min, Vec2::new(fill_w.min(bar.width()), bar.height())),
            brad,
            p.accent,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn sort_header(
    ui: &mut egui::Ui,
    label: &str,
    width: f32,
    height: f32,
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
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let (pos, align) = if right_align {
        (Pos2::new(rect.max.x - 8.0, rect.center().y), Align2::RIGHT_CENTER)
    } else {
        (Pos2::new(rect.min.x + 10.0, rect.center().y), Align2::LEFT_CENTER)
    };
    ui.painter_at(rect).text(
        pos,
        align,
        txt,
        FontId::proportional(10.5),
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
    let total_w = ui.available_width();
    let label_w = 138.0_f32;
    let ctrl_w = (total_w - label_w - 14.0).max(160.0);
    egui::Frame::none()
        .inner_margin(egui::Margin::symmetric(2.0, 6.0))
        .show(ui, |ui| {
            ui.set_width(total_w);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(label_w, 26.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_min_width(label_w);
                        ui.set_max_width(label_w);
                        ui.add(
                            egui::Label::new(RichText::new(label).size(11.0).color(p.ink_mid))
                                .truncate(),
                        );
                    },
                );
                ui.allocate_ui_with_layout(
                    Vec2::new(ctrl_w, 26.0),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        ui.set_min_width(ctrl_w);
                        ui.set_max_width(ctrl_w);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                            content(ui);
                        });
                    },
                );
            });
        });
    rule(ui, p);
}

fn draw_monitor_arrangement(
    painter: &egui::Painter,
    area: Rect,
    monitors: &[MonitorDisplayInfo],
    selected_id: Option<&str>,
    hover_pos: Option<Pos2>,
    clicked_pos: Option<Pos2>,
    p: &Palette,
) -> Option<String> {
    if monitors.is_empty() {
        return None;
    }
    let min_x = monitors.iter().map(|m| m.x).min().unwrap_or(0) as f32;
    let min_y = monitors.iter().map(|m| m.y).min().unwrap_or(0) as f32;
    let max_x = monitors.iter().map(|m| m.x + m.width as i32).max().unwrap_or(1920) as f32;
    let max_y = monitors.iter().map(|m| m.y + m.height as i32).max().unwrap_or(1080) as f32;
    let span_w = (max_x - min_x).max(1.0);
    let span_h = (max_y - min_y).max(1.0);
    let scale = (area.width() / span_w).min(area.height() / span_h) * 0.92;
    let draw_w = span_w * scale;
    let draw_h = span_h * scale;
    let ox = area.center().x - draw_w * 0.5;
    let oy = area.center().y - draw_h * 0.5;

    let mut clicked_out = None;
    for (idx, m) in monitors.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(ox + (m.x as f32 - min_x) * scale, oy + (m.y as f32 - min_y) * scale),
            Vec2::new((m.width as f32 * scale).max(60.0), (m.height as f32 * scale).max(40.0)),
        )
        .shrink(2.0);
        let id = format!("MON:{}", m.name);
        let sel = selected_id == Some(id.as_str());
        let hov = hover_pos.map(|hp| r.contains(hp)).unwrap_or(false);
        if clicked_pos.map(|cp| r.contains(cp)).unwrap_or(false) {
            clicked_out = Some(id);
        }
        painter.rect(
            r,
            Rounding::same(4.0),
            if sel { p.selected_row } else if hov { p.hover } else { p.card },
            Stroke::new(if sel || hov { 1.8_f32 } else { 1.1_f32 }, if sel || m.is_primary { p.accent } else { p.rule_strong }),
        );
        painter.text(
            Pos2::new(r.center().x, r.center().y - 10.0),
            Align2::CENTER_CENTER,
            format!("{}{}", idx + 1, if m.is_primary { " ★" } else { "" }),
            FontId::monospace(12.0),
            if m.is_primary { p.accent } else { p.ink },
        );
        painter.text(
            Pos2::new(r.center().x, r.center().y + 7.0),
            Align2::CENTER_CENTER,
            format!("{}×{} {}Hz", m.width, m.height, m.refresh_hz),
            FontId::monospace(8.5),
            p.ink_mid,
        );
    }
    clicked_out
}

fn draw_gamepad_telemetry(
    painter: &egui::Painter,
    rect: Rect,
    pad: &crate::devices::GamepadLiveState,
    p: &Palette,
) {
    painter.rect(rect.shrink(0.5), Rounding::same(p.radius), p.well, Stroke::new(1.0_f32, p.hairline));
    let cy = rect.center().y;
    let sr = 28.0_f32;

    // Left & Right Analog Stick Crosshairs
    for (i, (label, sx, sy)) in [("L", pad.lx, pad.ly), ("R", pad.rx, pad.ry)].iter().enumerate() {
        let c = Pos2::new(rect.min.x + 52.0 + i as f32 * 82.0, cy);
        painter.circle(c, sr, p.card, Stroke::new(1.0_f32, p.rule_strong));
        painter.line_segment([Pos2::new(c.x - sr, c.y), Pos2::new(c.x + sr, c.y)], Stroke::new(0.6_f32, p.hairline));
        painter.line_segment([Pos2::new(c.x, c.y - sr), Pos2::new(c.x, c.y + sr)], Stroke::new(0.6_f32, p.hairline));
        let dot = Pos2::new(c.x + sx * (sr - 5.0), c.y - sy * (sr - 5.0));
        painter.circle_filled(dot, 5.0, p.accent);
        painter.text(Pos2::new(c.x, rect.max.y - 9.0), Align2::CENTER_CENTER, *label, FontId::monospace(8.5), p.ink_dim);
    }

    // LT & RT Trigger Bars
    for (i, (lbl, val)) in [("LT", pad.lt), ("RT", pad.rt)].iter().enumerate() {
        let bx = rect.min.x + 196.0 + i as f32 * 30.0;
        let bar = Rect::from_min_size(Pos2::new(bx, rect.min.y + 12.0), Vec2::new(16.0, rect.height() - 32.0));
        painter.rect(bar, Rounding::same(2.0), p.card, Stroke::new(0.9_f32, p.hairline));
        let fh = (bar.height() - 2.0) * val.clamp(0.0, 1.0);
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(bar.min.x + 1.0, bar.max.y - 1.0 - fh), Pos2::new(bar.max.x - 1.0, bar.max.y - 1.0)),
            Rounding::same(1.0),
            p.accent,
        );
        painter.text(Pos2::new(bar.center().x, rect.max.y - 9.0), Align2::CENTER_CENTER, *lbl, FontId::monospace(8.5), p.ink_dim);
    }

    // Buttons Grid (A B X Y LB RB START BACK D-PAD)
    let btns: [(&str, u16); 12] = [
        ("A", 0x1000), ("B", 0x2000), ("X", 0x4000), ("Y", 0x8000),
        ("LB", 0x0100), ("RB", 0x0200), ("START", 0x0010), ("BACK", 0x0020),
        ("↑", 0x0001), ("↓", 0x0002), ("←", 0x0004), ("→", 0x0008),
    ];
    let bx0 = rect.min.x + 266.0;
    for (idx, (lbl, mask)) in btns.iter().enumerate() {
        let col = idx % 6;
        let row = idx / 6;
        let br = Rect::from_min_size(
            Pos2::new(bx0 + col as f32 * 52.0, rect.min.y + 16.0 + row as f32 * 32.0),
            Vec2::new(46.0, 24.0),
        );
        if br.max.x > rect.max.x - 6.0 {
            continue;
        }
        let pressed = (pad.buttons & mask) != 0;
        painter.rect(
            br,
            Rounding::same(4.0),
            if pressed { p.accent } else { p.card },
            Stroke::new(1.0_f32, if pressed { p.accent } else { p.hairline }),
        );
        painter.text(
            br.center(),
            Align2::CENTER_CENTER,
            *lbl,
            FontId::monospace(9.5),
            if pressed { p.accent_fg } else { p.ink_mid },
        );
    }
}

fn window_ctrl_btn(ui: &mut egui::Ui, glyph: &str, is_close: bool, p: &Palette) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(28.0, 26.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    let (fill, fg) = if resp.hovered() {
        if is_close {
            (p.danger, p.accent_fg)
        } else {
            (p.hover, p.ink)
        }
    } else {
        (Color32::TRANSPARENT, p.ink_mid)
    };
    painter.rect_filled(rect.shrink(0.5), Rounding::same(p.radius), fill);
    painter.text(rect.center(), Align2::CENTER_CENTER, glyph, FontId::monospace(12.0), fg);
    resp.clicked()
}

fn draw_chevron(painter: &egui::Painter, center: Pos2, expanded: bool, color: Color32) {
    let s = Stroke::new(1.35_f32, color);
    let pts = if expanded {
        vec![
            Pos2::new(center.x - 3.5, center.y - 1.5),
            Pos2::new(center.x, center.y + 2.2),
            Pos2::new(center.x + 3.5, center.y - 1.5),
        ]
    } else {
        vec![
            Pos2::new(center.x - 1.5, center.y - 3.5),
            Pos2::new(center.x + 2.2, center.y),
            Pos2::new(center.x - 1.5, center.y + 3.5),
        ]
    };
    painter.add(egui::Shape::line(pts, s));
}

fn draw_inline_badge(
    painter: &egui::Painter,
    x: f32,
    cy: f32,
    text: &str,
    inverted: bool,
    p: &Palette,
) -> f32 {
    let font = FontId::monospace(9.0);
    let fg = if inverted { p.accent_fg } else { p.ink_mid };
    let galley = painter.layout_no_wrap(text.to_string(), font.clone(), fg);
    let bw = (galley.size().x + 9.0).max(18.0);
    let bh = 15.0_f32;
    let brect = Rect::from_min_size(Pos2::new(x, cy - bh * 0.5), Vec2::new(bw, bh));
    let (bg, border) = if inverted {
        (with_alpha(p.accent_fg, 32), with_alpha(p.accent_fg, 110))
    } else {
        (p.control_bg, p.hairline)
    };
    painter.rect(
        brect.shrink(0.5),
        Rounding::same(if p.is_fluent { 3.0 } else { 2.0 }),
        bg,
        Stroke::new(1.0_f32, border),
    );
    painter.text(brect.center(), Align2::CENTER_CENTER, text, font, fg);
    brect.max.x + 4.0
}

fn startup_status_pill(ui: &mut egui::Ui, enabled: bool, ja: bool, p: &Palette) -> bool {
    let label = if enabled {
        if ja { "● 有効" } else { "● ON" }
    } else if ja {
        "○ 無効"
    } else {
        "○ OFF"
    };
    let font = if p.is_fluent {
        FontId::proportional(10.5)
    } else {
        FontId::monospace(9.5)
    };
    let desired = Vec2::new(66.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    let draw_rect = rect.shrink(0.5);
    let (fill, border, fg) = if enabled {
        if p.is_fluent {
            (
                if resp.hovered() { p.control_hover } else { p.selected_row },
                p.accent,
                p.ink,
            )
        } else {
            (
                if resp.hovered() { p.control_hover } else { p.control_bg },
                p.ink,
                p.ink,
            )
        }
    } else {
        (
            if resp.hovered() { p.control_hover } else { Color32::TRANSPARENT },
            p.hairline,
            p.ink_dim,
        )
    };
    painter.rect(draw_rect, Rounding::same(p.radius), fill, Stroke::new(1.0_f32, border));
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    resp.clicked()
}

fn localize_wake_category(cat: &str, ja: bool) -> &'static str {
    match cat.to_uppercase().as_str() {
        "DISPLAY" => if ja { "画面消灯の阻害" } else { "DISPLAY" },
        "SYSTEM" => if ja { "スリープ阻害" } else { "SYSTEM" },
        "AWAYMODE" => if ja { "退席モード" } else { "AWAYMODE" },
        "EXECUTION" => if ja { "実行維持" } else { "EXECUTION" },
        "PERFBOOST" => if ja { "性能ブースト" } else { "PERFBOOST" },
        "ACTIVELOCKSCREEN" => if ja { "ロック画面維持" } else { "LOCKSCREEN" },
        _ => if ja { "電源要求" } else { "POWER" },
    }
}

fn localize_startup_source(source: &str, ja: bool) -> &'static str {
    match source {
        "USER REG" => if ja { "ユーザー (レジストリ)" } else { "User Registry" },
        "SYSTEM REG" => if ja { "システム (レジストリ)" } else { "System Registry" },
        "STARTUP DIR" => if ja { "スタートアップ フォルダ" } else { "Startup Folder" },
        _ => if ja { "その他" } else { "Other" },
    }
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() > max_chars {
        format!("{}…", s.chars().take(max_chars.saturating_sub(1)).collect::<String>())
    } else {
        s.to_string()
    }
}
