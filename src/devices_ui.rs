use crate::chassis::{draw_chassis_stage, ChassisContext, ChassisPart};
use crate::devices::{
    flush_dns_cache, open_device_manager, open_os_settings_for_category, open_volume_mixer,
    play_stereo_test_tone, poll_xinput_gamepads, refresh_media_usage, rumble_xinput_gamepad,
    run_ping_test, trigger_device_scan, AudioTestChannel, DeviceCategory, DeviceEntry,
    DeviceInventoryShared, GamepadLiveState, MediaDeviceKind, MonitorDisplayInfo,
};
use crate::monitor::{format_duration, format_rate_kbs, MonitorSnapshot, SystemHistoryPoint};
use crate::store::{ChassisFormFactor, PerfVizMode};
use crate::theme::{
    action_btn, adaptive_section_frame, catalog_row, compact_btn, rule, toggle_btn, typo_switch,
    with_alpha, Palette,
};
use crate::visuals::draw_mini_sparkline;
use chrono::Local;
use egui::{
    Align, Align2, Color32, FontId, Key, Layout, Pos2, Rect, RichText, Rounding, ScrollArea, Sense,
    Shape, Stroke, TextEdit, Vec2,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketFilter {
    All,
    Listening,
    Established,
}

#[derive(Debug, Default)]
pub struct DevicesAction {
    pub jump_pid: Option<u32>,
    pub jump_perf_mode: Option<PerfVizMode>,
    pub hover_telemetry: Option<String>,
    pub toast: Option<String>,
}

pub struct DevicesWorkbenchState {
    pub category: DeviceCategory,
    pub selected_device_id: Option<String>,

    // System (PC本体) hub state
    pub selected_chassis_part: Option<ChassisPart>,
    pub wake_armed_expanded: bool,
    pub media_last_poll: Instant,

    // Network tab state
    pub ping_host: String,
    pub sock_query: String,
    pub sock_filter: SocketFilter,

    // USB tab state
    pub usb_query: String,
    pub usb_auto_watch: bool,
    pub usb_last_poll: Instant,

    // Audio tab state
    pub audio_last_chan: Option<(AudioTestChannel, Instant)>,

    // Display tab state
    pub display_test_color_idx: Option<usize>,
    pub display_frame_times: VecDeque<Instant>,
    pub display_live_fps: f32,

    // Input tab state (Mouse Hz + Chattering Detector + Visual Keyboard)
    pub mouse_poll_times: VecDeque<Instant>,
    pub mouse_hz_history: VecDeque<f32>,
    pub mouse_hz_now: f32,
    pub mouse_hz_peak: f32,
    pub mouse_last_pos: Option<Pos2>,
    pub click_count_l: u32,
    pub click_count_r: u32,
    pub click_count_m: u32,
    pub last_lclick_at: Option<Instant>,
    pub min_click_gap_ms: Option<u64>,
    pub chatter_warnings: u32,
    pub scroll_delta_acc: f32,
    pub tested_keys: HashSet<Key>,
    pub held_keys: HashSet<Key>,

    // Gaming tab state (Stick circularity trail + active slot)
    pub gaming_slot: usize,
    pub stick_l_trail: VecDeque<(f32, f32)>,
    pub stick_r_trail: VecDeque<(f32, f32)>,
}

impl Default for DevicesWorkbenchState {
    fn default() -> Self {
        Self {
            category: DeviceCategory::System,
            selected_device_id: None,
            selected_chassis_part: None,
            wake_armed_expanded: false,
            media_last_poll: Instant::now() - Duration::from_secs(10),
            ping_host: "1.1.1.1".into(),
            sock_query: String::new(),
            sock_filter: SocketFilter::All,
            usb_query: String::new(),
            usb_auto_watch: true,
            usb_last_poll: Instant::now(),
            audio_last_chan: None,
            display_test_color_idx: None,
            display_frame_times: VecDeque::with_capacity(96),
            display_live_fps: 0.0,
            mouse_poll_times: VecDeque::with_capacity(96),
            mouse_hz_history: VecDeque::with_capacity(64),
            mouse_hz_now: 0.0,
            mouse_hz_peak: 0.0,
            mouse_last_pos: None,
            click_count_l: 0,
            click_count_r: 0,
            click_count_m: 0,
            last_lclick_at: None,
            min_click_gap_ms: None,
            chatter_warnings: 0,
            scroll_delta_acc: 0.0,
            tested_keys: HashSet::new(),
            held_keys: HashSet::new(),
            gaming_slot: 0,
            stick_l_trail: VecDeque::with_capacity(120),
            stick_r_trail: VecDeque::with_capacity(120),
        }
    }
}

fn section_head(ui: &mut egui::Ui, mono: &str, title: &str, p: &Palette) {
    if p.is_fluent {
        ui.label(RichText::new(title).size(13.5).strong().color(p.ink));
    } else {
        ui.label(RichText::new(mono).monospace().size(11.5).strong().color(p.ink));
    }
}

fn trunc(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Renders fullscreen dead-pixel / uniformity color overlay when active from Display tab.
pub fn render_dead_pixel_overlay(
    ctx: &egui::Context,
    state: &mut DevicesWorkbenchState,
    ja: bool,
) {
    let Some(idx) = state.display_test_color_idx else {
        return;
    };
    let palette: [(&str, Color32, Color32); 6] = [
        ("WHITE / 白", Color32::WHITE, Color32::BLACK),
        ("BLACK / 黒", Color32::BLACK, Color32::WHITE),
        ("RED / 赤", Color32::from_rgb(255, 0, 0), Color32::WHITE),
        ("GREEN / 緑", Color32::from_rgb(0, 255, 0), Color32::BLACK),
        ("BLUE / 青", Color32::from_rgb(0, 0, 255), Color32::WHITE),
        ("GRAY 50% / 均一性", Color32::from_rgb(128, 128, 128), Color32::WHITE),
    ];
    let (name, bg, fg) = palette[idx % palette.len()];

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.display_test_color_idx = None;
        return;
    }

    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new("dead_pixel_fullscreen_overlay"))
        .order(egui::Order::Tooltip)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            let pt = ui.painter();
            pt.rect_filled(rect, Rounding::ZERO, bg);
            pt.text(
                Pos2::new(rect.center().x, rect.min.y + 34.0),
                Align2::CENTER_CENTER,
                if ja {
                    format!("{}  ·  クリックで次の色  ·  ESC で終了", name)
                } else {
                    format!("{}  ·  CLICK FOR NEXT COLOR  ·  ESC TO EXIT", name)
                },
                FontId::monospace(12.0),
                with_alpha(fg, 165),
            );
            if resp.clicked() {
                state.display_test_color_idx = Some((idx + 1) % palette.len());
            }
            if resp.secondary_clicked() {
                state.display_test_color_idx = None;
            }
        });
}

/// Top-level entry for the integrated「機器・アダプタ」tab (PC本体 + 7 interactive workbenches).
#[allow(clippy::too_many_arguments)]
pub fn render_devices_workbench(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    snap: &MonitorSnapshot,
    history: &VecDeque<SystemHistoryPoint>,
    chassis_form: ChassisFormFactor,
    yen_per_kwh: f32,
    inv_shared: &Arc<Mutex<DeviceInventoryShared>>,
    state: &mut DevicesWorkbenchState,
    ja: bool,
    p: &Palette,
) -> DevicesAction {
    let mut act = DevicesAction::default();

    // Fast background refresh of live Microphone / Camera usage when on System or Audio tab
    if matches!(state.category, DeviceCategory::System | DeviceCategory::Audio)
        && state.media_last_poll.elapsed() >= Duration::from_millis(2500)
    {
        state.media_last_poll = Instant::now();
        refresh_media_usage(inv_shared.clone(), ctx.clone());
    }

    let inv = inv_shared
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();

    // Top Category Switcher Strip (PC本体 + 7 purpose-built domain tabs)
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(5.0, 4.0);
        for &cat in DeviceCategory::all() {
            if toggle_btn(ui, cat.label(ja), state.category == cat, p) {
                state.category = cat;
                state.selected_device_id = None;
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if action_btn(
                ui,
                if inv.scanning {
                    if ja { "更新中..." } else { "SCANNING..." }
                } else if ja {
                    "再スキャン"
                } else {
                    "RESCAN"
                },
                inv.scanning,
                p,
            ) && !inv.scanning
            {
                trigger_device_scan(inv_shared.clone(), ctx.clone());
            }
            if action_btn(ui, if ja { "OS 設定" } else { "OS SETTINGS" }, false, p) {
                open_os_settings_for_category(state.category);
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

    ui.add_space(10.0);

    // Dispatch to each category's completely bespoke interactive UI!
    match state.category {
        DeviceCategory::System => {
            render_tab_system(
                ui,
                ctx,
                snap,
                history,
                chassis_form,
                yen_per_kwh,
                &inv,
                state,
                ja,
                p,
                &mut act,
            );
        }
        DeviceCategory::Network => {
            render_tab_network(ui, ctx, snap, &inv, inv_shared, state, ja, p, &mut act);
        }
        DeviceCategory::Usb => {
            render_tab_usb(ui, ctx, &inv, inv_shared, state, ja, p, &mut act);
        }
        DeviceCategory::Bluetooth => {
            render_tab_bluetooth(ui, ctx, &inv, state, ja, p, &mut act);
        }
        DeviceCategory::Audio => {
            render_tab_audio(ui, ctx, snap, &inv, state, ja, p, &mut act);
        }
        DeviceCategory::Display => {
            render_tab_display(ui, ctx, &inv, state, ja, p, &mut act);
        }
        DeviceCategory::Input => {
            render_tab_input(ui, ctx, &inv, state, ja, p, &mut act);
        }
        DeviceCategory::Gaming => {
            render_tab_gaming(ui, ctx, &inv, state, ja, p, &mut act);
        }
    }

    act
}

fn find_matching_pid(snap: &MonitorSnapshot, exe_hint: &str, app_name: &str) -> Option<u32> {
    let hint_low = exe_hint.to_lowercase();
    let app_low = app_name.to_lowercase();
    if let Some(pr) = snap
        .processes
        .iter()
        .find(|pr| pr.name.to_lowercase() == hint_low || pr.exe_path.to_lowercase().ends_with(&hint_low))
    {
        return Some(pr.pid);
    }
    if !app_low.is_empty() {
        if let Some(pr) = snap
            .processes
            .iter()
            .find(|pr| pr.name.to_lowercase().contains(&app_low))
        {
            return Some(pr.pid);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 0. SYSTEM HUB (PC本体): Interactive Chassis Cutaway + Live Status/Alerts + Peripheral Hub
// ---------------------------------------------------------------------------
#[allow(clippy::too_many_arguments)]
fn render_tab_system(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    snap: &MonitorSnapshot,
    history: &VecDeque<SystemHistoryPoint>,
    chassis_form: ChassisFormFactor,
    yen_per_kwh: f32,
    inv: &DeviceInventoryShared,
    state: &mut DevicesWorkbenchState,
    ja: bool,
    p: &Palette,
    act: &mut DevicesAction,
) {
    let tp = &snap.thermal_power;
    let gpu = &snap.gpu;

    // 1. Compact Live Signal Strip — ONLY appears when something is actively in use or needs attention!
    let ram_pct = if snap.ram_total_gb > 0.0 {
        snap.ram_used_gb / snap.ram_total_gb * 100.0
    } else {
        0.0
    };
    let low_disk = snap.disks.iter().find(|d| {
        d.total_gb > 1.0 && ((d.total_gb - d.used_gb) / d.total_gb * 100.0) < 10.0
    });
    let low_bt = inv
        .devices
        .iter()
        .find(|d| d.category == DeviceCategory::Bluetooth && d.connected && d.battery_pct.is_some_and(|b| b <= 20));
    let cpu_hot = tp.cpu_temp_c >= 85.0;
    let gpu_hot = gpu.temp_c.is_some_and(|t| t >= 85.0);
    let ram_high = ram_pct >= 88.0;

    let has_signals = !inv.media_usage.is_empty()
        || !inv.problem_devices.is_empty()
        || cpu_hot
        || gpu_hot
        || ram_high
        || low_disk.is_some()
        || low_bt.is_some();

    if has_signals {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);
            // Active Mic / Camera apps
            for m in &inv.media_usage {
                let is_cam = m.kind == MediaDeviceKind::Camera;
                let col = if is_cam { p.danger } else { p.warn };
                let label = if ja {
                    format!(
                        "● {}使用中: {}",
                        if is_cam { "カメラ" } else { "マイク" },
                        trunc(&m.app_name, 18)
                    )
                } else {
                    format!(
                        "● {} ACTIVE: {}",
                        if is_cam { "CAM" } else { "MIC" },
                        trunc(&m.app_name, 18)
                    )
                };
                if signal_pill(ui, &label, col, p) {
                    if let Some(pid) = find_matching_pid(snap, &m.exe_hint, &m.app_name) {
                        act.jump_pid = Some(pid);
                    } else {
                        state.category = DeviceCategory::Audio;
                    }
                }
            }
            // Hardware / driver errors
            for err in inv.problem_devices.iter().take(2) {
                let label = format!("⚠ {} ({})", trunc(&err.name, 20), err.problem_label);
                if signal_pill(ui, &label, p.danger, p) {
                    if let Some(cat) = err.category {
                        state.category = cat;
                    } else {
                        open_device_manager();
                    }
                }
            }
            if cpu_hot {
                let label = format!("⚠ CPU {:.0}°C", tp.cpu_temp_c);
                if signal_pill(ui, &label, p.danger, p) {
                    state.selected_chassis_part = Some(ChassisPart::Cpu);
                }
            }
            if gpu_hot {
                let label = format!("⚠ GPU {:.0}°C", gpu.temp_c.unwrap_or(0.0));
                if signal_pill(ui, &label, p.danger, p) {
                    state.selected_chassis_part = Some(ChassisPart::Gpu);
                }
            }
            if ram_high {
                let label = if ja {
                    format!("⚠ メモリ圧迫 {:.0}%", ram_pct)
                } else {
                    format!("⚠ RAM {:.0}%", ram_pct)
                };
                if signal_pill(ui, &label, p.warn, p) {
                    state.selected_chassis_part = Some(ChassisPart::Ram);
                }
            }
            if let Some(dk) = low_disk {
                let free_pct = ((dk.total_gb - dk.used_gb) / dk.total_gb * 100.0).max(0.0);
                let label = if ja {
                    format!("⚠ {} 空き残少 {:.0}%", dk.mount, free_pct)
                } else {
                    format!("⚠ {} LOW SPACE {:.0}%", dk.mount, free_pct)
                };
                if signal_pill(ui, &label, p.warn, p) {
                    state.selected_chassis_part = Some(ChassisPart::Storage);
                }
            }
            if let Some(bt) = low_bt {
                let label = format!("⚠ {} {}%", trunc(&bt.name, 16), bt.battery_pct.unwrap_or(0));
                if signal_pill(ui, &label, p.warn, p) {
                    state.category = DeviceCategory::Bluetooth;
                }
            }
        });
        ui.add_space(8.0);
    }

    // 2. Main Split Stage: Left Interactive Chassis + Peripheral Hub Strip | Right Focused Inspector
    let total_w = ui.available_width();
    let total_h = ui.available_height().max(320.0);
    let left_w = (total_w * 0.62).max(340.0).min((total_w - 300.0).max(300.0));
    let right_w = (total_w - left_w - 14.0).max(260.0);

    ui.horizontal_top(|ui| {
        // --- LEFT COLUMN: Interactive PC / Mac Cutaway + Peripheral Quick-Jump Strip ---
        ui.vertical(|ui| {
            ui.set_width(left_w);
            let hub_strip_h = 64.0_f32;
            let stage_h = (total_h - hub_strip_h - 10.0).max(240.0);

            let (rect, resp) = ui.allocate_exact_size(Vec2::new(left_w, stage_h), Sense::click());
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
                drives: &inv.physical_drives,
                net_adapters: &inv.net_adapters,
                yen_per_kwh,
                anim_time,
                selected_part: state.selected_chassis_part,
                hover_pos,
                clicked_pos,
                ja,
                p,
            };
            let inter = draw_chassis_stage(&painter, rect, chassis_form, &cctx);
            act.hover_telemetry = inter.hover_telemetry;
            if inter.hovered_part.is_some() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if let Some(part) = inter.clicked_part {
                if state.selected_chassis_part == Some(part) {
                    state.selected_chassis_part = None;
                } else {
                    state.selected_chassis_part = Some(part);
                }
            }

            // Recent Hot-Plug Flash Overlay on Chassis Stage (within 8 seconds of connect/disconnect)
            if let Some(ev) = inv.change_log.front() {
                let age_secs = (Local::now() - ev.timestamp).num_seconds();
                if (0..=8).contains(&age_secs) {
                    let pulse = ((anim_time * 5.0).sin() as f32 * 0.5 + 0.5).clamp(0.0, 1.0);
                    let flash_col = if ev.added { p.accent } else { p.danger };
                    let tag_text = format!(
                        "{} {}: {}",
                        if ev.added { "+" } else { "-" },
                        if ev.added {
                            if ja { "接続" } else { "PLUGGED" }
                        } else if ja {
                            "切断"
                        } else {
                            "UNPLUGGED"
                        },
                        trunc(&ev.name, 26)
                    );
                    let pill_w = (tag_text.chars().count() as f32 * 7.5 + 26.0).clamp(150.0, left_w * 0.72);
                    let pill_rect = Rect::from_min_size(
                        Pos2::new(rect.max.x - pill_w - 10.0, rect.max.y - 34.0),
                        Vec2::new(pill_w, 26.0),
                    );
                    painter.rect(
                        pill_rect,
                        Rounding::same(6.0),
                        with_alpha(p.card, 235),
                        Stroke::new(1.5_f32, with_alpha(flash_col, (140.0 + pulse * 115.0) as u8)),
                    );
                    painter.text(
                        pill_rect.center(),
                        Align2::CENTER_CENTER,
                        tag_text,
                        FontId::monospace(10.5),
                        flash_col,
                    );
                    if clicked_pos.is_some_and(|pt| pill_rect.contains(pt)) {
                        state.category = ev.category;
                    }
                }
            }

            ui.add_space(8.0);

            // Interactive Connected Peripheral Hub Strip (1-click jump to any device tab!)
            let active_nets = inv.net_adapters.iter().filter(|n| n.connected).count();
            let usb_count = inv.devices.iter().filter(|d| d.category == DeviceCategory::Usb && d.connected).count();
            let bt_conn: Vec<_> = inv.devices.iter().filter(|d| d.category == DeviceCategory::Bluetooth && d.connected).collect();
            let bt_min_bat = bt_conn.iter().filter_map(|d| d.battery_pct).min();
            let audio_count = inv.devices.iter().filter(|d| d.category == DeviceCategory::Audio && d.connected).count();
            let mic_active = inv.media_usage.iter().any(|m| m.kind == MediaDeviceKind::Microphone);
            let mon_count = inv.monitors.len();
            let max_hz = inv.monitors.iter().map(|m| m.refresh_hz).max().unwrap_or(0);
            let input_count = inv.devices.iter().filter(|d| d.category == DeviceCategory::Input && d.connected).count();
            let game_count = inv.devices.iter().filter(|d| d.category == DeviceCategory::Gaming && d.connected).count();

            let tiles: [(DeviceCategory, String, String, bool); 7] = [
                (
                    DeviceCategory::Network,
                    if ja { "ネットワーク".into() } else { "NET".into() },
                    if active_nets > 0 {
                        format!("↓{}", format_rate_kbs(snap.net_rx_kbs))
                    } else if ja {
                        "未接続".into()
                    } else {
                        "OFFLINE".into()
                    },
                    active_nets > 0,
                ),
                (
                    DeviceCategory::Usb,
                    "USB".into(),
                    if ja { format!("{} 台", usb_count) } else { format!("{} DEV", usb_count) },
                    usb_count > 0,
                ),
                (
                    DeviceCategory::Bluetooth,
                    "BT".into(),
                    if let Some(b) = bt_min_bat {
                        format!("{} · {}%", bt_conn.len(), b)
                    } else if ja {
                        format!("{} 台", bt_conn.len())
                    } else {
                        format!("{} ON", bt_conn.len())
                    },
                    !bt_conn.is_empty(),
                ),
                (
                    DeviceCategory::Audio,
                    if ja { "オーディオ".into() } else { "AUDIO".into() },
                    if mic_active {
                        if ja { "● マイク使用中".into() } else { "● MIC ON".into() }
                    } else if ja {
                        format!("{} 機器", audio_count)
                    } else {
                        format!("{} ENDPT", audio_count)
                    },
                    mic_active,
                ),
                (
                    DeviceCategory::Display,
                    if ja { "モニタ".into() } else { "DISPLAY".into() },
                    if max_hz > 0 {
                        format!("{} · {}Hz", mon_count, max_hz)
                    } else {
                        format!("{}", mon_count)
                    },
                    mon_count > 0,
                ),
                (
                    DeviceCategory::Input,
                    if ja { "入力".into() } else { "INPUT".into() },
                    if ja { format!("{} 台", input_count) } else { format!("{} DEV", input_count) },
                    input_count > 0,
                ),
                (
                    DeviceCategory::Gaming,
                    if ja { "ゲーム".into() } else { "GAME".into() },
                    if game_count > 0 {
                        format!("{} PAD", game_count)
                    } else {
                        "—".into()
                    },
                    game_count > 0,
                ),
            ];

            let gap = 6.0_f32;
            let tile_w = ((left_w - gap * 6.0) / 7.0).max(66.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(gap, 4.0);
                for (cat, title, val, accent_on) in tiles {
                    let (tr, resp) = ui.allocate_exact_size(Vec2::new(tile_w, 50.0), Sense::click());
                    let hovered = resp.hovered();
                    if hovered {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let pt = ui.painter();
                    let stroke_col = if hovered {
                        p.accent
                    } else if cat == DeviceCategory::Audio && mic_active {
                        p.warn
                    } else {
                        p.hairline
                    };
                    pt.rect(
                        tr,
                        Rounding::same(p.card_radius.min(8.0)),
                        if hovered { p.selected_row } else { p.card },
                        Stroke::new(if hovered { 1.4_f32 } else { 1.0_f32 }, stroke_col),
                    );
                    pt.text(
                        Pos2::new(tr.center().x, tr.min.y + 15.0),
                        Align2::CENTER_CENTER,
                        &title,
                        FontId::proportional(10.0),
                        p.ink_dim,
                    );
                    let val_col = if cat == DeviceCategory::Audio && mic_active {
                        p.warn
                    } else if accent_on {
                        p.ink
                    } else {
                        p.ink_dim
                    };
                    pt.text(
                        Pos2::new(tr.center().x, tr.max.y - 16.0),
                        Align2::CENTER_CENTER,
                        trunc(&val, 11),
                        FontId::monospace(10.5),
                        val_col,
                    );
                    if resp.clicked() {
                        state.category = cat;
                        state.selected_device_id = None;
                    }
                }
            });
        });

        ui.add_space(12.0);

        // --- RIGHT COLUMN: Focused Part Inspector OR Live System Status / Media / Wake / Health ---
        ui.vertical(|ui| {
            ui.set_width(right_w);
            ScrollArea::vertical()
                .id_salt("system_hub_inspector_scroll")
                .max_height(total_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    render_system_inspector(
                        ui,
                        ctx,
                        snap,
                        history,
                        chassis_form,
                        yen_per_kwh,
                        inv,
                        state,
                        ja,
                        p,
                        act,
                    );
                });
        });
    });
}

fn signal_pill(ui: &mut egui::Ui, text: &str, col: Color32, p: &Palette) -> bool {
    let resp = egui::Frame::none()
        .fill(with_alpha(col, 24))
        .stroke(Stroke::new(1.0_f32, with_alpha(col, 140)))
        .rounding(Rounding::same(12.0))
        .inner_margin(egui::Margin::symmetric(10.0, 4.0))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text)
                    .size(10.5)
                    .strong()
                    .color(if p.is_dark { col } else { p.ink }),
            );
        })
        .response
        .interact(Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

#[allow(clippy::too_many_arguments)]
fn render_system_inspector(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    snap: &MonitorSnapshot,
    history: &VecDeque<SystemHistoryPoint>,
    chassis_form: ChassisFormFactor,
    yen_per_kwh: f32,
    inv: &DeviceInventoryShared,
    state: &mut DevicesWorkbenchState,
    ja: bool,
    p: &Palette,
    act: &mut DevicesAction,
) {
    let gpu = &snap.gpu;
    let tp = &snap.thermal_power;
    let yen_h = (tp.total_watts as f64 / 1000.0) * yen_per_kwh as f64;

    // A) When a chassis part is selected: Focused Part Telemetry + Top Consuming Processes
    if let Some(part) = state.selected_chassis_part {
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(part.label(ja))
                        .size(14.5)
                        .strong()
                        .color(p.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if compact_btn(ui, if ja { "× 閉じる" } else { "× CLOSE" }, p) {
                        state.selected_chassis_part = None;
                    }
                    if part == ChassisPart::Network {
                        if compact_btn(ui, if ja { "ネットワークへ →" } else { "NETWORK →" }, p) {
                            state.category = DeviceCategory::Network;
                        }
                    } else if let Some(target) = part.target_perf_mode() {
                        if compact_btn(ui, if ja { "グラフ詳細 →" } else { "DETAILS →" }, p) {
                            act.jump_perf_mode = Some(target);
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
                    catalog_row(ui, if ja { "温度" } else { "TEMP" }, &format!("{:.1} °C", tp.cpu_temp_c), false, p);
                    catalog_row(ui, if ja { "消費電力" } else { "POWER" }, &format!("{:.1} W", tp.cpu_watts), false, p);
                    if tp.cpu_fan_rpm > 0 {
                        catalog_row(ui, if ja { "冷却ファン" } else { "COOLER" }, &format!("{} RPM", tp.cpu_fan_rpm), false, p);
                    }

                    ui.add_space(10.0);
                    section_head(ui, "TOP CPU PROCESSES", if ja { "CPU 上位プロセス" } else { "Top CPU Processes" }, p);
                    ui.add_space(4.0);
                    let mut by_cpu: Vec<_> = snap.processes.iter().collect();
                    by_cpu.sort_by(|a, b| b.cpu_pct.partial_cmp(&a.cpu_pct).unwrap_or(std::cmp::Ordering::Equal));
                    for pr in by_cpu.iter().take(5) {
                        if catalog_row(
                            ui,
                            &trunc(&pr.name, 14),
                            &format!("{:.1}%  ·  {:.0} MB  ·  PID {}", pr.cpu_pct, pr.memory_mb, pr.pid),
                            true,
                            p,
                        ) {
                            act.jump_pid = Some(pr.pid);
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
                        act.toast = Some(if ja { "GPU 名をコピーしました" } else { "COPIED GPU NAME" }.into());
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
                    section_head(ui, "TOP GPU PROCESSES", if ja { "GPU 上位プロセス" } else { "Top GPU Processes" }, p);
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
                                &trunc(&pr.name, 14),
                                &format!("GPU {:.1}%  ·  VRAM {:.0} MB", pr.gpu_pct, pr.gpu_mem_mb),
                                true,
                                p,
                            ) {
                                act.jump_pid = Some(pr.pid);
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
                    section_head(ui, "TOP MEMORY PROCESSES", if ja { "メモリ上位プロセス" } else { "Top Memory Processes" }, p);
                    ui.add_space(4.0);
                    let mut by_mem: Vec<_> = snap.processes.iter().collect();
                    by_mem.sort_by(|a, b| b.memory_mb.partial_cmp(&a.memory_mb).unwrap_or(std::cmp::Ordering::Equal));
                    for pr in by_mem.iter().take(6) {
                        if catalog_row(
                            ui,
                            &trunc(&pr.name, 14),
                            &format!("{:.1} MB  ·  PID {}", pr.memory_mb, pr.pid),
                            true,
                            p,
                        ) {
                            act.jump_pid = Some(pr.pid);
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
                    if !inv.physical_drives.is_empty() {
                        ui.add_space(8.0);
                        section_head(ui, "PHYSICAL DRIVES", if ja { "搭載ドライブ" } else { "Physical Drives" }, p);
                        ui.add_space(4.0);
                        for d in &inv.physical_drives {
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
                    section_head(ui, "VOLUMES", if ja { "パーティション容量" } else { "Volumes" }, p);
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
                    // Top Disk I/O processes!
                    ui.add_space(8.0);
                    section_head(ui, "TOP DISK I/O PROCESSES", if ja { "ディスク I/O 上位プロセス" } else { "Top Disk I/O Processes" }, p);
                    ui.add_space(4.0);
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
                    if by_io.is_empty() {
                        ui.label(RichText::new(if ja { "高負荷なディスク I/O なし" } else { "No heavy disk I/O" }).size(10.5).color(p.ink_dim));
                    } else {
                        for pr in by_io.iter().take(4) {
                            if catalog_row(
                                ui,
                                &trunc(&pr.name, 14),
                                &format!("R {} · W {}", format_rate_kbs(pr.disk_read_kbs), format_rate_kbs(pr.disk_write_kbs)),
                                true,
                                p,
                            ) {
                                act.jump_pid = Some(pr.pid);
                            }
                        }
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
                    catalog_row(ui, if ja { "電気代 (1時間)" } else { "HOURLY COST" }, &format!("¥{:.2} / h (@{:.0}円/kWh)", yen_h, yen_per_kwh), false, p);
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
                    for na in inv.net_adapters.iter().filter(|a| a.connected).take(3) {
                        ui.add_space(4.0);
                        catalog_row(ui, if na.is_wifi { "Wi-Fi" } else { "有線LAN" }, &na.name, false, p);
                        if let Some(s) = &na.ssid {
                            let sig = na.signal_pct.map(|v| format!(" ({}%)", v)).unwrap_or_default();
                            catalog_row(ui, "SSID", &format!("{}{}", s, sig), false, p);
                        }
                        if !na.ipv4.is_empty() && catalog_row(ui, "IPv4", &na.ipv4, true, p) {
                            ctx.copy_text(na.ipv4.clone());
                            act.toast = Some(if ja { "IPv4 をコピーしました" } else { "COPIED IPV4" }.into());
                        }
                    }
                    // Top active socket processes!
                    let mut sock_counts: HashMap<u32, (String, usize)> = HashMap::new();
                    for sk in &snap.sockets {
                        if sk.pid > 0 {
                            let entry = sock_counts
                                .entry(sk.pid)
                                .or_insert_with(|| (sk.proc_name.clone(), 0));
                            entry.1 += 1;
                        }
                    }
                    let mut top_net: Vec<_> = sock_counts.into_iter().collect();
                    top_net.sort_by(|a, b| b.1 .1.cmp(&a.1 .1));
                    if !top_net.is_empty() {
                        ui.add_space(8.0);
                        section_head(ui, "TOP SOCKET PROCESSES", if ja { "通信ソケット上位プロセス" } else { "Top Socket Processes" }, p);
                        ui.add_space(4.0);
                        for (pid, (name, cnt)) in top_net.into_iter().take(4) {
                            if catalog_row(
                                ui,
                                &trunc(&name, 14),
                                &format!("{} sockets  ·  PID {}", cnt, pid),
                                true,
                                p,
                            ) {
                                act.jump_pid = Some(pid);
                            }
                        }
                    }
                }
                ChassisPart::FrontFans | ChassisPart::RearFan => {
                    section_head(ui, "COOLING FANS", if ja { "冷却ファン" } else { "Cooling Fans" }, p);
                    ui.add_space(4.0);
                    for f in &tp.fans {
                        let val = match (f.rpm, f.pct) {
                            (Some(r), Some(pct)) => format!("{} RPM ({:.0}%)", r, pct),
                            (Some(r), None) => format!("{} RPM", r),
                            (None, Some(pct)) => format!("{:.0}%", pct),
                            (None, None) => "—".into(),
                        };
                        catalog_row(ui, &trunc(&f.label, 14), &val, false, p);
                    }
                    ui.add_space(8.0);
                    section_head(ui, "TEMPERATURES", if ja { "各部温度" } else { "Temperatures" }, p);
                    ui.add_space(4.0);
                    for t in &tp.temps {
                        catalog_row(ui, &trunc(&t.label, 14), &format!("{:.1} °C", t.temp_c), false, p);
                    }
                }
            }
        });
        return;
    }

    // B) Default Overview when NO part is selected: System Summary + Active Media + Wake Source + Errors
    adaptive_section_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        section_head(ui, "SYSTEM SUMMARY", if ja { "システム概要" } else { "System Summary" }, p);
        ui.add_space(5.0);
        rule(ui, p);
        if !snap.detected_model.is_empty() {
            catalog_row(ui, if ja { "機種" } else { "MODEL" }, &snap.detected_model, false, p);
        }
        catalog_row(ui, if ja { "形状" } else { "FORM" }, chassis_form.resolve().label(ja), false, p);
        catalog_row(ui, "CPU", &format!("{:.1}%  ·  {:.0}°C  ·  {} MHz", snap.cpu_total_pct, tp.cpu_temp_c, snap.cpu_freq_mhz), false, p);
        catalog_row(ui, "GPU", &format!("{:.1}%  ·  {}°C", gpu.util_pct, gpu.temp_c.map(|v| format!("{:.0}", v)).unwrap_or_else(|| "—".into())), false, p);
        catalog_row(ui, if ja { "メモリ" } else { "MEMORY" }, &format!("{:.1} / {:.1} GB", snap.ram_used_gb, snap.ram_total_gb), false, p);
        catalog_row(ui, if ja { "消費電力" } else { "POWER" }, &format!("{:.0} W  ·  ¥{:.2}/h", tp.total_watts, yen_h), false, p);
        catalog_row(ui, if ja { "稼働時間" } else { "UPTIME" }, &format_duration(snap.uptime_secs), false, p);
    });

    ui.add_space(10.0);

    // Camera / Microphone Active Access Monitor
    adaptive_section_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            section_head(ui, "MEDIA ACCESS", if ja { "マイク・カメラ利用状況" } else { "Mic & Camera Access" }, p);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if compact_btn(ui, if ja { "オーディオ →" } else { "AUDIO →" }, p) {
                    state.category = DeviceCategory::Audio;
                }
            });
        });
        ui.add_space(5.0);
        rule(ui, p);
        ui.add_space(4.0);
        if inv.media_usage.is_empty() {
            ui.label(
                RichText::new(if ja { "現在マイク・カメラを使用中のアプリはありません" } else { "No apps currently using Mic or Camera" })
                    .size(10.5)
                    .color(p.ink_dim),
            );
        } else {
            for m in &inv.media_usage {
                let kind_lbl = match m.kind {
                    MediaDeviceKind::Microphone => if ja { "● マイク" } else { "● MIC" },
                    MediaDeviceKind::Camera => if ja { "● カメラ" } else { "● CAM" },
                };
                let pid = find_matching_pid(snap, &m.exe_hint, &m.app_name);
                let right_text = if let Some(pid_v) = pid {
                    format!("{}  ·  PID {}", m.app_name, pid_v)
                } else {
                    m.app_name.clone()
                };
                if catalog_row(ui, kind_lbl, &right_text, pid.is_some(), p) {
                    if let Some(pid_v) = pid {
                        act.jump_pid = Some(pid_v);
                    }
                }
            }
        }
    });

    ui.add_space(10.0);

    // Last Wake Source & Wake-Armed Devices
    adaptive_section_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            section_head(ui, "WAKE SOURCE", if ja { "スリープ解除" } else { "Wake Source" }, p);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !inv.wake_report.wake_armed_devices.is_empty() {
                    let toggle_lbl = if state.wake_armed_expanded {
                        if ja { "許可機器を隠す" } else { "HIDE ARMED" }
                    } else if ja {
                        "許可機器を表示"
                    } else {
                        "SHOW ARMED"
                    };
                    if compact_btn(ui, toggle_lbl, p) {
                        state.wake_armed_expanded = !state.wake_armed_expanded;
                    }
                }
            });
        });
        ui.add_space(5.0);
        rule(ui, p);
        let summary = if inv.wake_report.last_wake_summary.is_empty() {
            if ja { "取得中..." } else { "Scanning..." }.to_string()
        } else {
            inv.wake_report.last_wake_summary.clone()
        };
        if catalog_row(ui, if ja { "前回の解除" } else { "LAST WAKE" }, &summary, true, p) {
            ctx.copy_text(summary);
            act.toast = Some(if ja { "スリープ解除情報をコピーしました" } else { "COPIED WAKE INFO" }.into());
        }
        catalog_row(
            ui,
            if ja { "解除許可機器" } else { "WAKE ARMED" },
            &if ja {
                format!("{} 件", inv.wake_report.wake_armed_devices.len())
            } else {
                format!("{} devices", inv.wake_report.wake_armed_devices.len())
            },
            false,
            p,
        );
        if state.wake_armed_expanded && !inv.wake_report.wake_armed_devices.is_empty() {
            ui.add_space(4.0);
            for dev in inv.wake_report.wake_armed_devices.iter().take(12) {
                if catalog_row(ui, "·", &trunc(dev, 34), true, p) {
                    ctx.copy_text(dev.clone());
                    act.toast = Some(if ja { "機器名をコピーしました" } else { "COPIED DEVICE" }.into());
                }
            }
        }
    });

    // Hardware Problem Devices — ONLY shown when actual hardware errors exist!
    if !inv.problem_devices.is_empty() {
        ui.add_space(10.0);
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if ja {
                        format!("異常デバイス ({})", inv.problem_devices.len())
                    } else {
                        format!("DEVICE ERRORS ({})", inv.problem_devices.len())
                    })
                    .size(12.5)
                    .strong()
                    .color(p.danger),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if compact_btn(ui, if ja { "デバイスマネージャー" } else { "DEV MGMT" }, p) {
                        open_device_manager();
                    }
                });
            });
            ui.add_space(5.0);
            rule(ui, p);
            for err in inv.problem_devices.iter().take(6) {
                if catalog_row(
                    ui,
                    &trunc(&err.class_name, 12),
                    &format!("{}  ·  {}", trunc(&err.name, 22), err.problem_label),
                    true,
                    p,
                ) {
                    if let Some(cat) = err.category {
                        state.category = cat;
                    } else {
                        open_device_manager();
                    }
                }
            }
        });
    }
}

// ---------------------------------------------------------------------------
// 1. NETWORK WORKBENCH: Adapter Visual Cards + Ping Latency Graph + Live TCP/UDP Sockets
// ---------------------------------------------------------------------------
#[allow(clippy::too_many_arguments)]
fn render_tab_network(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    snap: &MonitorSnapshot,
    inv: &DeviceInventoryShared,
    inv_shared: &Arc<Mutex<DeviceInventoryShared>>,
    state: &mut DevicesWorkbenchState,
    ja: bool,
    p: &Palette,
    act: &mut DevicesAction,
) {
    // Top Row: Connected Physical/Active Adapter Cards (clickable to copy IPv4!)
    let active_adapters: Vec<_> = inv
        .net_adapters
        .iter()
        .filter(|a| a.connected)
        .collect();
    if !active_adapters.is_empty() {
        let cols = active_adapters.len().min(3).max(1);
        let gap = 10.0_f32;
        let card_w = ((ui.available_width() - gap * (cols - 1) as f32) / cols as f32).max(200.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(gap, 8.0);
            for na in active_adapters.iter().take(3) {
                adaptive_section_frame(p).show(ui, |ui| {
                    ui.set_width((card_w - 28.0).max(160.0));
                    ui.horizontal(|ui| {
                        let kind_lbl = if na.is_wifi { "Wi-Fi" } else { "有線 LAN" };
                        ui.label(RichText::new(kind_lbl).monospace().size(10.0).strong().color(p.accent));
                        ui.label(RichText::new(trunc(&na.name, 20)).size(12.0).strong().color(p.ink));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if !na.ipv4.is_empty() && compact_btn(ui, if ja { "IPコピー" } else { "COPY IP" }, p) {
                                ctx.copy_text(na.ipv4.clone());
                                act.toast = Some(format!("{} をコピーしました", na.ipv4));
                            }
                        });
                    });
                    ui.add_space(4.0);
                    let line1 = if let Some(ssid) = &na.ssid {
                        let sig = na.signal_pct.map(|s| format!(" · 電波 {}%", s)).unwrap_or_default();
                        format!("SSID: {}{}", ssid, sig)
                    } else if !na.link_speed.is_empty() {
                        format!("リンク速度: {}", na.link_speed)
                    } else {
                        trunc(&na.description, 32)
                    };
                    ui.label(RichText::new(line1).monospace().size(10.0).color(p.ink_mid));
                    ui.label(
                        RichText::new(format!(
                            "IPv4: {}  ·  GW: {}",
                            if na.ipv4.is_empty() { "—" } else { &na.ipv4 },
                            if na.gateway.is_empty() { "—" } else { &na.gateway }
                        ))
                        .monospace()
                        .size(9.5)
                        .color(p.ink_dim),
                    );
                    if let Some(sig) = na.signal_pct {
                        ui.add_space(4.0);
                        let (br, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 5.0), Sense::hover());
                        ui.painter().rect_filled(br, Rounding::same(2.5), p.hairline);
                        ui.painter().rect_filled(
                            Rect::from_min_size(br.min, Vec2::new(br.width() * (sig as f32 / 100.0).clamp(0.0, 1.0), br.height())),
                            Rounding::same(2.5),
                            if sig >= 60 { p.accent } else if sig >= 35 { p.warn } else { p.danger },
                        );
                    }
                });
            }
        });
        ui.add_space(8.0);
    }

    // Middle Row: Interactive Ping Latency Tester & Sparkline + DNS Flush
    adaptive_section_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("PING").monospace().size(10.5).strong().color(p.ink_dim));
            ui.add(
                TextEdit::singleline(&mut state.ping_host)
                    .font(FontId::monospace(11.0))
                    .desired_width(130.0)
                    .hint_text("1.1.1.1"),
            );
            for preset in ["1.1.1.1", "8.8.8.8"] {
                if compact_btn(ui, preset, p) {
                    state.ping_host = preset.into();
                    run_ping_test(inv_shared.clone(), state.ping_host.clone(), ctx.clone());
                }
            }
            if let Some(gw) = active_adapters.iter().find(|a| !a.gateway.is_empty()).map(|a| a.gateway.clone()) {
                if compact_btn(ui, "Gateway", p) {
                    state.ping_host = gw;
                    run_ping_test(inv_shared.clone(), state.ping_host.clone(), ctx.clone());
                }
            }
            if action_btn(
                ui,
                if inv.ping.running {
                    if ja { "測定中..." } else { "PINGING..." }
                } else if ja {
                    "Ping 実行"
                } else {
                    "RUN PING"
                },
                inv.ping.running,
                p,
            ) && !inv.ping.running
            {
                run_ping_test(inv_shared.clone(), state.ping_host.clone(), ctx.clone());
            }
            if !inv.ping.summary.is_empty() {
                let col = if inv.ping.latency_ms.is_some() { p.accent } else if inv.ping.running { p.ink_mid } else { p.danger };
                ui.label(RichText::new(&inv.ping.summary).monospace().size(11.0).strong().color(col));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_btn(ui, if ja { "DNS キャッシュクリア" } else { "FLUSH DNS" }, false, p) {
                    match flush_dns_cache() {
                        Ok(m) | Err(m) => act.toast = Some(m),
                    }
                }
                ui.label(
                    RichText::new(format!(
                        "↓ {}  ·  ↑ {}",
                        format_rate_kbs(snap.net_rx_kbs),
                        format_rate_kbs(snap.net_tx_kbs)
                    ))
                    .monospace()
                    .size(11.0)
                    .color(p.ink),
                );
            });
        });

        if inv.ping.history_ms.len() >= 2 {
            ui.add_space(6.0);
            let vals: Vec<f32> = inv.ping.history_ms.iter().copied().collect();
            let avg = vals.iter().sum::<f32>() / vals.len() as f32;
            let max_v = vals.iter().copied().fold(20.0_f32, f32::max) * 1.2;
            draw_mini_sparkline(
                ui,
                if ja { "Ping 応答推移" } else { "PING LATENCY" },
                &format!("平均 {:.1} ms ({}回)", avg, vals.len()),
                &vals,
                max_v,
                p,
            );
        }
    });

    ui.add_space(8.0);

    // Bottom: Live TCP/UDP Sockets Table (Click row -> open owning process)
    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(&mut state.sock_query)
                .font(FontId::proportional(11.5))
                .desired_width((ui.available_width() - 240.0).max(150.0))
                .hint_text(if ja { "ポート・IP・プロセス名で絞り込み..." } else { "Filter port, IP, process..." }),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for (lja, len, f) in [
                ("接続中", "ESTAB", SocketFilter::Established),
                ("待機中", "LISTEN", SocketFilter::Listening),
                ("すべて", "ALL", SocketFilter::All),
            ] {
                if typo_switch(ui, if ja { lja } else { len }, state.sock_filter == f, p) {
                    state.sock_filter = f;
                }
            }
        });
    });
    ui.add_space(6.0);

    let q = state.sock_query.trim().to_lowercase();
    let filtered: Vec<_> = snap
        .sockets
        .iter()
        .filter(|s| {
            let st_ok = match state.sock_filter {
                SocketFilter::All => true,
                SocketFilter::Listening => s.state == "LISTENING" || s.state == "UDP",
                SocketFilter::Established => s.state == "ESTABLISHED",
            };
            st_ok
                && (q.is_empty()
                    || s.local.to_lowercase().contains(&q)
                    || s.remote.to_lowercase().contains(&q)
                    || s.proc_name.to_lowercase().contains(&q))
        })
        .collect();

    egui::Frame::none()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.hairline))
        .rounding(Rounding::same(p.card_radius))
        .inner_margin(egui::Margin::same(1.0))
        .show(ui, |ui| {
            let w = ui.available_width();
            let c_proto = 54.0_f32;
            let c_state = 96.0_f32;
            let c_proc = (w * 0.22).clamp(110.0, 180.0);
            let c_addr = ((w - c_proto - c_state - c_proc) * 0.5).max(100.0);
            let (hrect, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
            let hp = ui.painter();
            hp.rect_filled(hrect, Rounding::ZERO, p.table_header);
            hp.line_segment([hrect.left_bottom(), hrect.right_bottom()], Stroke::new(1.0_f32, p.rule_strong));
            let hcy = hrect.center().y;
            let hf = FontId::proportional(10.5);
            hp.text(Pos2::new(hrect.min.x + 10.0, hcy), Align2::LEFT_CENTER, if ja { "種別" } else { "PROTO" }, hf.clone(), p.ink_dim);
            hp.text(Pos2::new(hrect.min.x + c_proto + 8.0, hcy), Align2::LEFT_CENTER, if ja { "ローカル" } else { "LOCAL" }, hf.clone(), p.ink_dim);
            hp.text(Pos2::new(hrect.min.x + c_proto + c_addr + 8.0, hcy), Align2::LEFT_CENTER, if ja { "リモート" } else { "REMOTE" }, hf.clone(), p.ink_dim);
            hp.text(Pos2::new(hrect.min.x + c_proto + c_addr * 2.0 + 8.0, hcy), Align2::LEFT_CENTER, if ja { "状態" } else { "STATE" }, hf.clone(), p.ink_dim);
            hp.text(Pos2::new(hrect.max.x - 10.0, hcy), Align2::RIGHT_CENTER, if ja { "プロセス" } else { "PROCESS" }, hf, p.ink_dim);

            let row_h = 27.0_f32;
            let vdiv = with_alpha(p.hairline, 110);
            ScrollArea::vertical()
                .id_salt("net_wb_sockets")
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
                        pt.text(Pos2::new(x0 + 10.0, cy), Align2::LEFT_CENTER, &s.proto, FontId::monospace(9.5), p.ink_dim);
                        pt.with_clip_rect(Rect::from_min_max(Pos2::new(x1 + 8.0, rect.min.y), Pos2::new(x2 - 6.0, rect.max.y)))
                            .text(Pos2::new(x1 + 8.0, cy), Align2::LEFT_CENTER, &s.local, FontId::monospace(10.0), p.ink);
                        pt.with_clip_rect(Rect::from_min_max(Pos2::new(x2 + 8.0, rect.min.y), Pos2::new(x3 - 6.0, rect.max.y)))
                            .text(Pos2::new(x2 + 8.0, cy), Align2::LEFT_CENTER, &s.remote, FontId::monospace(10.0), p.ink_mid);
                        pt.text(Pos2::new(x3 + 8.0, cy), Align2::LEFT_CENTER, &s.state, FontId::monospace(9.0), p.ink_dim);
                        pt.with_clip_rect(Rect::from_min_max(Pos2::new(x4 + 4.0, rect.min.y), Pos2::new(rect.max.x - 10.0, rect.max.y)))
                            .text(Pos2::new(rect.max.x - 10.0, cy), Align2::RIGHT_CENTER, &s.proc_name, FontId::proportional(11.0), p.accent);
                        pt.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(0.8_f32, vdiv));
                        if resp.clicked() {
                            act.jump_pid = Some(s.pid);
                        }
                        let loc_cp = s.local.clone();
                        resp.context_menu(|ui| {
                            if ui.button(if ja { "ローカルアドレスをコピー" } else { "Copy local" }).clicked() {
                                ctx.copy_text(loc_cp.clone());
                                act.toast = Some("コピーしました".into());
                                ui.close_menu();
                            }
                        });
                    }
                });
        });
}

// ---------------------------------------------------------------------------
// 2. USB WORKBENCH: Grouped Host/Peripheral Tree + Live Auto Hot-Plug Monitor
// ---------------------------------------------------------------------------
#[allow(clippy::too_many_arguments)]
fn render_tab_usb(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    inv: &DeviceInventoryShared,
    inv_shared: &Arc<Mutex<DeviceInventoryShared>>,
    state: &mut DevicesWorkbenchState,
    ja: bool,
    p: &Palette,
    act: &mut DevicesAction,
) {
    // Auto hot-plug polling every 4s while user is on the USB tab
    if state.usb_auto_watch && state.usb_last_poll.elapsed() >= Duration::from_secs(4) && !inv.scanning {
        state.usb_last_poll = Instant::now();
        trigger_device_scan(inv_shared.clone(), ctx.clone());
    }
    if state.usb_auto_watch {
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    let usb_devs: Vec<&DeviceEntry> = inv
        .devices
        .iter()
        .filter(|d| d.category == DeviceCategory::Usb)
        .collect();
    let q = state.usb_query.trim().to_lowercase();
    let hosts: Vec<&&DeviceEntry> = usb_devs
        .iter()
        .filter(|d| d.sub_kind.contains("ホスト") || d.name.to_lowercase().contains("controller") || d.name.to_lowercase().contains("hub"))
        .filter(|d| q.is_empty() || d.name.to_lowercase().contains(&q) || d.vid_pid.as_deref().unwrap_or("").to_lowercase().contains(&q))
        .collect();
    let periphs: Vec<&&DeviceEntry> = usb_devs
        .iter()
        .filter(|d| !(d.sub_kind.contains("ホスト") || d.name.to_lowercase().contains("controller") || d.name.to_lowercase().contains("hub")))
        .filter(|d| q.is_empty() || d.name.to_lowercase().contains(&q) || d.manufacturer.to_lowercase().contains(&q) || d.vid_pid.as_deref().unwrap_or("").to_lowercase().contains(&q))
        .collect();

    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(&mut state.usb_query)
                .font(FontId::proportional(11.5))
                .desired_width(260.0)
                .hint_text(if ja { "USB機器・VID/PID で検索..." } else { "Search USB / VID:PID..." }),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if toggle_btn(
                ui,
                if state.usb_auto_watch {
                    if ja { "着脱リアルタイム監視 ON" } else { "HOT-PLUG WATCH ON" }
                } else if ja {
                    "着脱監視 OFF"
                } else {
                    "WATCH OFF"
                },
                state.usb_auto_watch,
                p,
            ) {
                state.usb_auto_watch = !state.usb_auto_watch;
            }
            ui.label(
                RichText::new(format!("{} 機器 / {} コントローラ", periphs.len(), hosts.len()))
                    .monospace()
                    .size(10.0)
                    .color(p.ink_dim),
            );
        });
    });
    ui.add_space(8.0);

    let split_h = ui.available_height().max(240.0);
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), split_h),
        Layout::left_to_right(Align::Min),
        |ui| {
            let total_w = ui.available_width();
            let left_w = (total_w * 0.60).max(320.0);
            let right_w = (total_w - left_w - 12.0).max(240.0);

            // Left: Grouped Visual USB Port Tree
            ui.vertical(|ui| {
                ui.set_width(left_w);
                ui.set_height(split_h);
                ScrollArea::vertical()
                    .id_salt("usb_tree_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // Connected USB Peripherals
                        adaptive_section_frame(p).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            section_head(ui, "USB PERIPHERALS", if ja { "接続中の USB 周辺機器" } else { "Connected USB Devices" }, p);
                            ui.add_space(6.0);
                            rule(ui, p);
                            if periphs.is_empty() {
                                ui.add_space(8.0);
                                ui.label(RichText::new(if ja { "周辺機器は検出されていません" } else { "No USB peripherals detected" }).size(11.0).color(p.ink_dim));
                            } else {
                                for dev in &periphs {
                                    let is_sel = state.selected_device_id.as_deref() == Some(dev.id.as_str());
                                    ui.add_space(4.0);
                                    let resp = egui::Frame::none()
                                        .fill(if is_sel { p.selected_row } else { p.well })
                                        .stroke(Stroke::new(1.0_f32, if is_sel { p.accent } else { p.hairline }))
                                        .rounding(Rounding::same(p.radius))
                                        .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.label(RichText::new(&dev.name).size(11.5).strong().color(p.ink));
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    if let Some(vp) = &dev.vid_pid {
                                                        if compact_btn(ui, vp, p) {
                                                            ctx.copy_text(vp.clone());
                                                            act.toast = Some(format!("{} をコピーしました", vp));
                                                        }
                                                    }
                                                });
                                            });
                                            ui.label(
                                                RichText::new(format!("{}  ·  {}", dev.manufacturer, dev.status))
                                                    .monospace()
                                                    .size(9.5)
                                                    .color(if dev.connected { p.ink_mid } else { p.danger }),
                                            );
                                        })
                                        .response
                                        .interact(Sense::click());
                                    if resp.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    if resp.clicked() {
                                        state.selected_device_id = Some(dev.id.clone());
                                    }
                                }
                            }
                        });

                        ui.add_space(10.0);

                        // Host Controllers & Root Hubs
                        adaptive_section_frame(p).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            section_head(ui, "HOST CONTROLLERS & HUBS", if ja { "USB ホストコントローラ / ハブ" } else { "Host Controllers & Hubs" }, p);
                            ui.add_space(6.0);
                            rule(ui, p);
                            for dev in &hosts {
                                if catalog_row(
                                    ui,
                                    dev.vid_pid.as_deref().unwrap_or("BUS"),
                                    &dev.name,
                                    true,
                                    p,
                                ) {
                                    state.selected_device_id = Some(dev.id.clone());
                                }
                            }
                        });
                    });
            });

            ui.add_space(12.0);

            // Right: Live Hot-Plug Event Timeline + Selected USB Device Detail
            ui.vertical(|ui| {
                ui.set_width(right_w);
                ui.set_height(split_h);
                ScrollArea::vertical()
                    .id_salt("usb_right_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        adaptive_section_frame(p).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            section_head(ui, "LIVE HOT-PLUG TIMELINE", if ja { "着脱リアルタイム履歴" } else { "Live Plug / Unplug Log" }, p);
                            ui.add_space(6.0);
                            rule(ui, p);
                            if inv.change_log.is_empty() {
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(if ja {
                                        "USB 機器を抜き差しすると、ここに時刻つきで自動記録されます。"
                                    } else {
                                        "Plug or unplug any USB device to see live events here."
                                    })
                                    .size(10.5)
                                    .color(p.ink_dim),
                                );
                            } else {
                                for ev in inv.change_log.iter().take(15) {
                                    ui.add_space(3.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(if ev.added { "+ 接続" } else { "- 切断" })
                                                .monospace()
                                                .size(10.0)
                                                .strong()
                                                .color(if ev.added { p.accent } else { p.danger }),
                                        );
                                        ui.label(
                                            RichText::new(ev.timestamp.format("%H:%M:%S").to_string())
                                                .monospace()
                                                .size(9.5)
                                                .color(p.ink_dim),
                                        );
                                        ui.label(RichText::new(trunc(&ev.name, 26)).size(10.5).color(p.ink));
                                    });
                                }
                            }
                        });

                        if let Some(sel_id) = &state.selected_device_id {
                            if let Some(dev) = inv.devices.iter().find(|d| &d.id == sel_id) {
                                ui.add_space(10.0);
                                render_compact_detail_box(ui, ctx, dev, ja, p, act);
                            }
                        }
                    });
            });
        },
    );
}

// ---------------------------------------------------------------------------
// 3. BLUETOOTH WORKBENCH: Visual Battery Card Grid + Connection Status
// ---------------------------------------------------------------------------
fn render_tab_bluetooth(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    inv: &DeviceInventoryShared,
    state: &mut DevicesWorkbenchState,
    ja: bool,
    p: &Palette,
    act: &mut DevicesAction,
) {
    let bt_devs: Vec<&DeviceEntry> = inv
        .devices
        .iter()
        .filter(|d| d.category == DeviceCategory::Bluetooth)
        .collect();

    if bt_devs.is_empty() {
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_space(16.0);
            ui.label(RichText::new(if ja { "Bluetooth デバイスが検出されていません。" } else { "No Bluetooth devices detected." }).size(12.0).color(p.ink_mid));
            ui.add_space(10.0);
            if action_btn(ui, if ja { "Bluetooth 設定を開く" } else { "OPEN BLUETOOTH SETTINGS" }, true, p) {
                open_os_settings_for_category(DeviceCategory::Bluetooth);
            }
            ui.add_space(12.0);
        });
        return;
    }

    let split_h = ui.available_height().max(240.0);
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), split_h),
        Layout::left_to_right(Align::Min),
        |ui| {
            let total_w = ui.available_width();
            let has_sel = state
                .selected_device_id
                .as_deref()
                .and_then(|id| bt_devs.iter().find(|d| d.id == id))
                .is_some();
            let left_w = if has_sel { (total_w * 0.64).max(340.0) } else { total_w };

            // Visual 2-Column Bluetooth Battery Cards Grid
            ui.vertical(|ui| {
                ui.set_width(left_w);
                ui.set_height(split_h);
                ScrollArea::vertical()
                    .id_salt("bt_cards_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let gap = 10.0_f32;
                        let cols = if left_w >= 620.0 { 2 } else { 1 };
                        let cw = ((left_w - gap * (cols - 1) as f32) / cols as f32).max(220.0);
                        for chunk in bt_devs.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for dev in chunk {
                                    let is_sel = state.selected_device_id.as_deref() == Some(dev.id.as_str());
                                    let resp = egui::Frame::none()
                                        .fill(if is_sel { p.selected_row } else { p.card })
                                        .stroke(Stroke::new(if is_sel { 1.6_f32 } else { 1.0_f32 }, if is_sel { p.accent } else { p.hairline }))
                                        .rounding(Rounding::same(p.card_radius))
                                        .inner_margin(egui::Margin::same(14.0))
                                        .show(ui, |ui| {
                                            ui.set_width((cw - 30.0).max(180.0));
                                            ui.horizontal(|ui| {
                                                let dot_col = if dev.connected { p.accent } else { p.ink_dim };
                                                let (dr, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                                                ui.painter().circle_filled(dr.center(), 4.0, dot_col);
                                                ui.label(RichText::new(trunc(&dev.name, 28)).size(12.5).strong().color(p.ink));
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    ui.label(
                                                        RichText::new(&dev.status)
                                                            .monospace()
                                                            .size(9.5)
                                                            .color(dot_col),
                                                    );
                                                });
                                            });
                                            ui.add_space(4.0);
                                            ui.label(RichText::new(&dev.manufacturer).size(10.0).color(p.ink_dim));

                                            if let Some(bat) = dev.battery_pct {
                                                ui.add_space(8.0);
                                                let bcol = if bat <= 20 {
                                                    p.danger
                                                } else if bat <= 45 {
                                                    p.warn
                                                } else {
                                                    Color32::from_rgb(70, 200, 110)
                                                };
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(if ja { "バッテリー" } else { "BATTERY" }).size(9.5).color(p.ink_dim));
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        ui.label(RichText::new(format!("{}%", bat)).monospace().size(11.0).strong().color(bcol));
                                                    });
                                                });
                                                let (br, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
                                                ui.painter().rect_filled(br, Rounding::same(3.0), p.hairline);
                                                ui.painter().rect_filled(
                                                    Rect::from_min_size(br.min, Vec2::new(br.width() * (bat as f32 / 100.0).clamp(0.0, 1.0), br.height())),
                                                    Rounding::same(3.0),
                                                    bcol,
                                                );
                                            }
                                        })
                                        .response
                                        .interact(Sense::click());
                                    if resp.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    if resp.clicked() {
                                        state.selected_device_id = Some(dev.id.clone());
                                    }
                                }
                            });
                            ui.add_space(10.0);
                        }
                    });
            });

            if let Some(sel_id) = &state.selected_device_id {
                if let Some(dev) = bt_devs.iter().find(|d| &d.id == sel_id) {
                    ui.add_space(12.0);
                    let right_w = (total_w - left_w - 12.0).max(220.0);
                    ui.vertical(|ui| {
                        ui.set_width(right_w);
                        render_compact_detail_box(ui, ctx, dev, ja, p, act);
                    });
                }
            }
        },
    );
}

// ---------------------------------------------------------------------------
// 4. AUDIO WORKBENCH: L / R / Stereo Sine-Wave Channel Tester + Active Mic Apps + Split Decks
// ---------------------------------------------------------------------------
#[allow(clippy::too_many_arguments)]
fn render_tab_audio(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    snap: &MonitorSnapshot,
    inv: &DeviceInventoryShared,
    state: &mut DevicesWorkbenchState,
    ja: bool,
    p: &Palette,
    act: &mut DevicesAction,
) {
    // Active Microphone Usage Strip (only shown when an app is currently holding the microphone)
    let mic_apps: Vec<_> = inv
        .media_usage
        .iter()
        .filter(|m| m.kind == MediaDeviceKind::Microphone)
        .collect();
    if !mic_apps.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
            for m in mic_apps {
                let lbl = if ja {
                    format!("● マイク使用中: {}", trunc(&m.app_name, 22))
                } else {
                    format!("● MIC ACTIVE: {}", trunc(&m.app_name, 22))
                };
                if signal_pill(ui, &lbl, p.warn, p) {
                    if let Some(pid) = find_matching_pid(snap, &m.exe_hint, &m.app_name) {
                        act.jump_pid = Some(pid);
                    }
                }
            }
        });
        ui.add_space(8.0);
    }

    // Top Interactive Stereo L / R Channel Sound Test Bench
    adaptive_section_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section_head(ui, "STEREO CHANNEL TESTER", if ja { "ステレオ L / R チャンネル テスト" } else { "Stereo L / R Channel Test" }, p);
            ui.add_space(14.0);
            if action_btn(ui, if ja { "◀ 左 (L) テスト" } else { "◀ LEFT (440Hz)" }, false, p) {
                play_stereo_test_tone(AudioTestChannel::Left);
                state.audio_last_chan = Some((AudioTestChannel::Left, Instant::now()));
                act.toast = Some(if ja { "左チャンネル (L) を再生" } else { "PLAYED LEFT" }.into());
            }
            if action_btn(ui, if ja { "● 両方 (L+R)" } else { "● STEREO" }, true, p) {
                play_stereo_test_tone(AudioTestChannel::Stereo);
                state.audio_last_chan = Some((AudioTestChannel::Stereo, Instant::now()));
                act.toast = Some(if ja { "ステレオ (L+R) を再生" } else { "PLAYED STEREO" }.into());
            }
            if action_btn(ui, if ja { "右 (R) テスト ▶" } else { "RIGHT (554Hz) ▶" }, false, p) {
                play_stereo_test_tone(AudioTestChannel::Right);
                state.audio_last_chan = Some((AudioTestChannel::Right, Instant::now()));
                act.toast = Some(if ja { "右チャンネル (R) を再生" } else { "PLAYED RIGHT" }.into());
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_btn(ui, if ja { "音量ミキサー" } else { "VOLUME MIXER" }, false, p) {
                    open_volume_mixer();
                }
                if action_btn(ui, if ja { "サウンド設定" } else { "SOUND SETTINGS" }, false, p) {
                    open_os_settings_for_category(DeviceCategory::Audio);
                }
            });
        });

        // Visual L / R Pulse Meter responding to channel test!
        if let Some((ch, at)) = state.audio_last_chan {
            let elapsed = at.elapsed().as_secs_f32();
            if elapsed < 0.65 {
                ctx.request_repaint_after(Duration::from_millis(24));
                let fade = (1.0 - elapsed / 0.65).clamp(0.0, 1.0);
                ui.add_space(8.0);
                let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
                let pt = ui.painter();
                let hw = (r.width() - 12.0) * 0.5;
                let lr = Rect::from_min_size(r.min, Vec2::new(hw, r.height()));
                let rr = Rect::from_min_size(Pos2::new(lr.max.x + 12.0, r.min.y), Vec2::new(hw, r.height()));
                let l_on = matches!(ch, AudioTestChannel::Left | AudioTestChannel::Stereo);
                let r_on = matches!(ch, AudioTestChannel::Right | AudioTestChannel::Stereo);

                pt.rect(lr, Rounding::same(4.0), p.well, Stroke::new(1.0_f32, p.hairline));
                if l_on {
                    pt.rect_filled(lr.shrink(2.0), Rounding::same(3.0), with_alpha(p.accent, (fade * 140.0) as u8));
                }
                pt.text(lr.center(), Align2::CENTER_CENTER, "LEFT (L)", FontId::monospace(10.0), if l_on { p.ink } else { p.ink_dim });

                pt.rect(rr, Rounding::same(4.0), p.well, Stroke::new(1.0_f32, p.hairline));
                if r_on {
                    pt.rect_filled(rr.shrink(2.0), Rounding::same(3.0), with_alpha(p.accent, (fade * 140.0) as u8));
                }
                pt.text(rr.center(), Align2::CENTER_CENTER, "RIGHT (R)", FontId::monospace(10.0), if r_on { p.ink } else { p.ink_dim });
            }
        }
    });

    ui.add_space(10.0);

    // Split Visual Decks: Left = Playback Outputs, Right = Recording Inputs
    let outputs: Vec<&DeviceEntry> = inv
        .devices
        .iter()
        .filter(|d| d.category == DeviceCategory::Audio && !d.sub_kind.contains("入力"))
        .collect();
    let inputs: Vec<&DeviceEntry> = inv
        .devices
        .iter()
        .filter(|d| d.category == DeviceCategory::Audio && d.sub_kind.contains("入力"))
        .collect();

    let h = ui.available_height().max(220.0);
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), h),
        Layout::left_to_right(Align::Min),
        |ui| {
            let hw = (ui.available_width() - 12.0) * 0.5;
            for (salt, mono, title, list) in [
                ("audio_out_scroll", "OUTPUT / PLAYBACK", if ja { "出力デバイス（スピーカー・ヘッドホン）" } else { "Playback Outputs" }, outputs),
                ("audio_in_scroll", "INPUT / RECORDING", if ja { "入力デバイス（マイク・ライン）" } else { "Recording Inputs" }, inputs),
            ] {
                ui.vertical(|ui| {
                    ui.set_width(hw);
                    ui.set_height(h);
                    adaptive_section_frame(p).show(ui, |ui| {
                        ui.set_width(hw - 28.0);
                        ui.set_height((h - 24.0).max(160.0));
                        section_head(ui, mono, title, p);
                        ui.add_space(6.0);
                        rule(ui, p);
                        ScrollArea::vertical()
                            .id_salt(salt)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if list.is_empty() {
                                    ui.add_space(10.0);
                                    ui.label(RichText::new("—").color(p.ink_dim));
                                }
                                for dev in list {
                                    ui.add_space(5.0);
                                    let resp = egui::Frame::none()
                                        .fill(p.well)
                                        .stroke(Stroke::new(1.0_f32, p.hairline))
                                        .rounding(Rounding::same(p.radius))
                                        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.label(RichText::new(&dev.name).size(11.5).strong().color(p.ink));
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    ui.label(RichText::new(&dev.status).monospace().size(9.5).color(p.accent));
                                                });
                                            });
                                            ui.label(RichText::new(&dev.manufacturer).size(9.5).color(p.ink_dim));
                                        })
                                        .response
                                        .interact(Sense::click());
                                    if resp.clicked() {
                                        ctx.copy_text(dev.name.clone());
                                        act.toast = Some(format!("{} をコピーしました", dev.name));
                                    }
                                }
                            });
                    });
                });
                ui.add_space(12.0);
            }
        },
    );
}

// ---------------------------------------------------------------------------
// 5. DISPLAY WORKBENCH: Multi-Monitor Spatial Canvas + Motion/FPS Strip + Fullscreen Dead-Pixel Test
// ---------------------------------------------------------------------------
fn render_tab_display(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    inv: &DeviceInventoryShared,
    state: &mut DevicesWorkbenchState,
    ja: bool,
    p: &Palette,
    act: &mut DevicesAction,
) {
    // Measure actual live UI refresh FPS while on Display workbench
    let now = Instant::now();
    state.display_frame_times.push_back(now);
    while let Some(&front) = state.display_frame_times.front() {
        if now.duration_since(front) > Duration::from_secs(1) {
            state.display_frame_times.pop_front();
        } else {
            break;
        }
    }
    if state.display_frame_times.len() >= 2 {
        let span = now.duration_since(*state.display_frame_times.front().unwrap()).as_secs_f32().max(0.05);
        state.display_live_fps = (state.display_frame_times.len() - 1) as f32 / span;
    }
    ctx.request_repaint();

    // 1. Centerpiece: Interactive Multi-Monitor Spatial Arrangement Canvas
    adaptive_section_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            section_head(ui, "MULTI-DISPLAY ARRANGEMENT", if ja { "マルチディスプレイ空間配置" } else { "Display Spatial Arrangement" }, p);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{} 台接続中", inv.monitors.len()))
                        .monospace()
                        .size(10.5)
                        .color(p.accent),
                );
            });
        });
        ui.add_space(8.0);
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 190.0), Sense::click());
        let pt = ui.painter_at(rect);
        pt.rect(rect.shrink(0.5), Rounding::same(p.radius), p.well, Stroke::new(1.0_f32, p.hairline));
        let hov = resp.hover_pos();
        let clk = if resp.clicked() { resp.interact_pointer_pos().or(hov) } else { None };
        if let Some(id) = draw_spatial_monitors(&pt, rect.shrink(16.0), &inv.monitors, state.selected_device_id.as_deref(), hov, clk, p) {
            state.selected_device_id = Some(id);
        }
    });

    ui.add_space(10.0);

    // 2. Interactive Display Test Toolkit (Motion Smoothness Strip + Dead Pixel Fullscreen Checker)
    adaptive_section_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section_head(ui, "DISPLAY TEST TOOLKIT", if ja { "画面テスト（滑らかさ / ドット抜けチェック）" } else { "Display Test Toolkit" }, p);
            ui.add_space(14.0);
            for (idx, lbl) in [
                (0, if ja { "白" } else { "White" }),
                (1, if ja { "黒" } else { "Black" }),
                (2, if ja { "赤" } else { "Red" }),
                (3, if ja { "緑" } else { "Green" }),
                (4, if ja { "青" } else { "Blue" }),
                (5, if ja { "灰50%" } else { "Gray" }),
            ] {
                if compact_btn(ui, lbl, p) {
                    state.display_test_color_idx = Some(idx);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ft_ms = if state.display_live_fps > 1.0 { 1000.0 / state.display_live_fps } else { 0.0 };
                ui.label(
                    RichText::new(format!("LIVE {:.0} FPS  ·  {:.1} ms", state.display_live_fps, ft_ms))
                        .monospace()
                        .size(10.5)
                        .strong()
                        .color(p.accent),
                );
            });
        });

        ui.add_space(8.0);
        // Smooth UFO-style gliding refresh-rate motion test track
        let (track, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::hover());
        let pt = ui.painter_at(track);
        pt.rect(track.shrink(0.5), Rounding::same(4.0), p.well, Stroke::new(1.0_f32, p.hairline));
        let t = ui.input(|i| i.time);
        let phase = (t * 0.45) % 1.0;
        let bx = track.min.x + 8.0 + phase as f32 * (track.width() - 64.0).max(10.0);
        let glider = Rect::from_min_size(Pos2::new(bx, track.min.y + 7.0), Vec2::new(48.0, track.height() - 14.0));
        pt.rect_filled(glider, Rounding::same(4.0), p.accent);
        pt.text(glider.center(), Align2::CENTER_CENTER, "Hz", FontId::monospace(10.0), p.accent_fg);
    });

    ui.add_space(10.0);

    // 3. Selected Monitor Detailed Spec Sheet
    let sel_mon = state
        .selected_device_id
        .as_deref()
        .and_then(|id| inv.monitors.iter().find(|m| format!("MON:{}", m.name) == id))
        .or_else(|| inv.monitors.first());

    if let Some(m) = sel_mon {
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                section_head(ui, "MONITOR SPECIFICATIONS", &format!("{} ({})", m.name, if m.is_primary { "プライマリ" } else { "サブ" }), p);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if compact_btn(ui, if ja { "スペックをコピー" } else { "COPY SPEC" }, p) {
                        ctx.copy_text(format!("{} {}x{} @{}Hz {}-bit", m.name, m.width, m.height, m.refresh_hz, m.bits_per_pixel));
                        act.toast = Some("モニター情報をコピーしました".into());
                    }
                });
            });
            ui.add_space(6.0);
            rule(ui, p);
            let mp = (m.width as f64 * m.height as f64) / 1_000_000.0;
            let gcd = gcd_u32(m.width, m.height).max(1);
            catalog_row(ui, if ja { "解像度 / 画素数" } else { "RESOLUTION" }, &format!("{} × {}  ({:.2} MP · {}:{})", m.width, m.height, mp, m.width / gcd, m.height / gcd), false, p);
            catalog_row(ui, if ja { "リフレッシュレート" } else { "REFRESH RATE" }, &format!("{} Hz ({:.2} ms / frame)", m.refresh_hz, 1000.0 / m.refresh_hz.max(1) as f64), false, p);
            catalog_row(ui, if ja { "配置座標 / 色深度" } else { "POS / DEPTH" }, &format!("({}, {})  ·  {}-bit", m.x, m.y, m.bits_per_pixel), false, p);
        });
    }
}

fn gcd_u32(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn draw_spatial_monitors(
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
    let scale = (area.width() / span_w).min(area.height() / span_h) * 0.90;
    let ox = area.center().x - (span_w * scale) * 0.5;
    let oy = area.center().y - (span_h * scale) * 0.5;

    let mut out = None;
    for (idx, m) in monitors.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(ox + (m.x as f32 - min_x) * scale, oy + (m.y as f32 - min_y) * scale),
            Vec2::new((m.width as f32 * scale).max(90.0), (m.height as f32 * scale).max(60.0)),
        )
        .shrink(3.0);
        let id = format!("MON:{}", m.name);
        let sel = selected_id == Some(id.as_str()) || (selected_id.is_none() && idx == 0);
        let hov = hover_pos.map(|hp| r.contains(hp)).unwrap_or(false);
        if clicked_pos.map(|cp| r.contains(cp)).unwrap_or(false) {
            out = Some(id);
        }
        painter.rect(
            r,
            Rounding::same(6.0),
            if sel { p.selected_row } else if hov { p.hover } else { p.card },
            Stroke::new(if sel || hov { 2.0_f32 } else { 1.2_f32 }, if sel || m.is_primary { p.accent } else { p.rule_strong }),
        );
        painter.text(
            Pos2::new(r.center().x, r.center().y - 16.0),
            Align2::CENTER_CENTER,
            format!("DISPLAY {}{}", idx + 1, if m.is_primary { " ★" } else { "" }),
            FontId::monospace(12.0),
            if m.is_primary { p.accent } else { p.ink },
        );
        painter.text(
            Pos2::new(r.center().x, r.center().y + 2.0),
            Align2::CENTER_CENTER,
            format!("{} × {}", m.width, m.height),
            FontId::monospace(10.5),
            p.ink,
        );
        painter.text(
            Pos2::new(r.center().x, r.center().y + 18.0),
            Align2::CENTER_CENTER,
            format!("{} Hz", m.refresh_hz),
            FontId::monospace(10.0),
            p.ink_mid,
        );
    }
    out
}

// ---------------------------------------------------------------------------
// 6. INPUT WORKBENCH: Mouse Polling Rate (Hz) Lab + Chattering Detector + Live Visual Keyboard!
// ---------------------------------------------------------------------------
fn render_tab_input(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    inv: &DeviceInventoryShared,
    state: &mut DevicesWorkbenchState,
    ja: bool,
    p: &Palette,
    _act: &mut DevicesAction,
) {
    // Capture live keyboard presses / holds for Visual Keyboard Matrix
    ctx.input(|i| {
        for ev in &i.events {
            if let egui::Event::Key { key, pressed, .. } = ev {
                if *pressed {
                    state.held_keys.insert(*key);
                    state.tested_keys.insert(*key);
                } else {
                    state.held_keys.remove(key);
                }
            }
        }
    });

    // Connected Input Hardware Chips Strip
    let input_devs: Vec<&DeviceEntry> = inv
        .devices
        .iter()
        .filter(|d| d.category == DeviceCategory::Input)
        .collect();
    if !input_devs.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for dev in input_devs.iter().take(6) {
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.hairline))
                    .rounding(Rounding::same(p.radius))
                    .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("{} · {}", dev.sub_kind, trunc(&dev.name, 26)))
                                .size(10.0)
                                .color(p.ink_mid),
                        );
                    });
            }
        });
        ui.add_space(8.0);
    }

    // Top Split: Left = Mouse Polling Rate (Hz) Arena & Graph, Right = Click Chattering & Button Visualizer
    let top_h = 200.0_f32;
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), top_h),
        Layout::left_to_right(Align::Min),
        |ui| {
            let total_w = ui.available_width();
            let left_w = (total_w * 0.56).max(280.0);
            let right_w = (total_w - left_w - 12.0).max(220.0);

            // Left: Mouse Polling Rate (Hz) Arena
            ui.vertical(|ui| {
                ui.set_width(left_w);
                ui.set_height(top_h);
                adaptive_section_frame(p).show(ui, |ui| {
                    ui.set_width(left_w - 28.0);
                    ui.set_height(top_h - 24.0);
                    ui.horizontal(|ui| {
                        section_head(ui, "MOUSE POLLING RATE", if ja { "マウス ポーリングレート測定" } else { "Mouse Polling Rate" }, p);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if compact_btn(ui, if ja { "リセット" } else { "RESET" }, p) {
                                state.mouse_hz_now = 0.0;
                                state.mouse_hz_peak = 0.0;
                                state.mouse_hz_history.clear();
                                state.mouse_poll_times.clear();
                            }
                            ui.label(
                                RichText::new(format!("{:.0} Hz  (最大 {:.0} Hz)", state.mouse_hz_now, state.mouse_hz_peak))
                                    .monospace()
                                    .size(11.0)
                                    .strong()
                                    .color(p.accent),
                            );
                        });
                    });
                    ui.add_space(6.0);

                    let arena_h = 90.0_f32;
                    let (arena, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), arena_h), Sense::click_and_drag());
                    let pt = ui.painter_at(arena);
                    pt.rect(arena.shrink(0.5), Rounding::same(4.0), p.well, Stroke::new(1.0_f32, if resp.hovered() { p.accent } else { p.hairline }));
                    if let Some(pos) = resp.hover_pos() {
                        ctx.request_repaint();
                        if state.mouse_last_pos != Some(pos) {
                            state.mouse_last_pos = Some(pos);
                            let now = Instant::now();
                            state.mouse_poll_times.push_back(now);
                            while let Some(&front) = state.mouse_poll_times.front() {
                                if now.duration_since(front) > Duration::from_millis(400) {
                                    state.mouse_poll_times.pop_front();
                                } else {
                                    break;
                                }
                            }
                            if state.mouse_poll_times.len() >= 2 {
                                let span = now.duration_since(*state.mouse_poll_times.front().unwrap()).as_secs_f32().max(0.05);
                                let hz = ((state.mouse_poll_times.len() - 1) as f32 / span).min(8000.0);
                                state.mouse_hz_now = hz;
                                if hz > state.mouse_hz_peak {
                                    state.mouse_hz_peak = hz;
                                }
                                state.mouse_hz_history.push_back(hz);
                                while state.mouse_hz_history.len() > 60 {
                                    state.mouse_hz_history.pop_front();
                                }
                            }
                        }
                        pt.circle_stroke(pos, 10.0, Stroke::new(1.3_f32, p.accent));
                        pt.line_segment([Pos2::new(arena.min.x, pos.y), Pos2::new(arena.max.x, pos.y)], Stroke::new(0.6_f32, with_alpha(p.accent, 80)));
                        pt.line_segment([Pos2::new(pos.x, arena.min.y), Pos2::new(pos.x, arena.max.y)], Stroke::new(0.6_f32, with_alpha(p.accent, 80)));
                    }
                    pt.text(
                        arena.center(),
                        Align2::CENTER_CENTER,
                        if ja { "この枠内でマウスを素早く動かして計測" } else { "Move mouse rapidly inside to measure Hz" },
                        FontId::proportional(10.0),
                        p.ink_dim,
                    );

                    ui.add_space(6.0);
                    let vals: Vec<f32> = state.mouse_hz_history.iter().copied().collect();
                    let max_hz = state.mouse_hz_peak.max(250.0);
                    draw_mini_sparkline(ui, "Hz", &format!("{:.0} Hz", state.mouse_hz_now), &vals, max_hz, p);
                });
            });

            ui.add_space(12.0);

            // Right: Mouse Click / Scroll Visualizer & Switch Chattering Detector
            ui.vertical(|ui| {
                ui.set_width(right_w);
                ui.set_height(top_h);
                adaptive_section_frame(p).show(ui, |ui| {
                    ui.set_width(right_w - 28.0);
                    ui.set_height(top_h - 24.0);
                    ui.horizontal(|ui| {
                        section_head(ui, "CLICK & CHATTER TEST", if ja { "クリック・チャタリング診断" } else { "Click & Chatter Test" }, p);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if compact_btn(ui, if ja { "クリア" } else { "CLEAR" }, p) {
                                state.click_count_l = 0;
                                state.click_count_r = 0;
                                state.click_count_m = 0;
                                state.min_click_gap_ms = None;
                                state.chatter_warnings = 0;
                                state.last_lclick_at = None;
                            }
                        });
                    });
                    ui.add_space(6.0);

                    let (pad, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 92.0), Sense::click());
                    let l_down = resp.hovered() && ctx.input(|i| i.pointer.primary_down());
                    let r_down = resp.hovered() && ctx.input(|i| i.pointer.secondary_down());
                    let m_down = resp.hovered() && ctx.input(|i| i.pointer.middle_down());
                    if resp.hovered() {
                        let sd = ctx.input(|i| i.raw_scroll_delta.y);
                        if sd.abs() > 0.1 {
                            state.scroll_delta_acc += sd;
                        }
                        if ctx.input(|i| i.pointer.primary_pressed()) {
                            state.click_count_l += 1;
                            let now = Instant::now();
                            if let Some(prev) = state.last_lclick_at {
                                let gap = now.duration_since(prev).as_millis() as u64;
                                state.min_click_gap_ms = Some(state.min_click_gap_ms.map(|m| m.min(gap)).unwrap_or(gap));
                                if gap < 80 {
                                    state.chatter_warnings += 1;
                                }
                            }
                            state.last_lclick_at = Some(now);
                        }
                        if ctx.input(|i| i.pointer.secondary_pressed()) {
                            state.click_count_r += 1;
                        }
                        if ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Middle)) {
                            state.click_count_m += 1;
                        }
                    }

                    let pt = ui.painter_at(pad);
                    pt.rect(pad.shrink(0.5), Rounding::same(4.0), p.well, Stroke::new(1.0_f32, if resp.hovered() { p.accent } else { p.hairline }));
                    // Draw compact graphical mouse silhouette
                    let body = Rect::from_center_size(Pos2::new(pad.min.x + 56.0, pad.center().y), Vec2::new(56.0, 74.0));
                    pt.rect(body, Rounding::same(22.0), p.card, Stroke::new(1.2_f32, p.rule_strong));
                    let lbtn = Rect::from_min_max(body.min + Vec2::new(2.0, 2.0), Pos2::new(body.center().x - 1.0, body.center().y - 2.0));
                    let rbtn = Rect::from_min_max(Pos2::new(body.center().x + 1.0, body.min.y + 2.0), Pos2::new(body.max.x - 2.0, body.center().y - 2.0));
                    let wheel = Rect::from_center_size(Pos2::new(body.center().x, body.min.y + 18.0), Vec2::new(8.0, 16.0));
                    if l_down {
                        pt.rect_filled(lbtn, Rounding::same(10.0), p.accent);
                    }
                    if r_down {
                        pt.rect_filled(rbtn, Rounding::same(10.0), p.accent);
                    }
                    pt.rect(wheel, Rounding::same(3.0), if m_down { p.accent } else { p.surface }, Stroke::new(1.0_f32, p.rule_strong));

                    let tx = body.max.x + 14.0;
                    pt.text(Pos2::new(tx, pad.min.y + 24.0), Align2::LEFT_CENTER, format!("L: {}  ·  R: {}  ·  M: {}", state.click_count_l, state.click_count_r, state.click_count_m), FontId::monospace(10.5), p.ink);
                    let gap_str = state
                        .min_click_gap_ms
                        .map(|g| format!("最短クリック間隔: {} ms", g))
                        .unwrap_or_else(|| "左ボタンを連続クリックしてテスト".into());
                    pt.text(Pos2::new(tx, pad.min.y + 48.0), Align2::LEFT_CENTER, gap_str, FontId::proportional(10.5), p.ink_mid);
                    let chat_col = if state.chatter_warnings > 0 { p.danger } else { p.accent };
                    pt.text(
                        Pos2::new(tx, pad.min.y + 70.0),
                        Align2::LEFT_CENTER,
                        if state.chatter_warnings > 0 {
                            format!("チャタリング疑い (<80ms): {} 回", state.chatter_warnings)
                        } else {
                            "チャタリング検知なし (正常)".into()
                        },
                        FontId::proportional(10.5),
                        chat_col,
                    );
                });
            });
        },
    );

    ui.add_space(10.0);

    // Bottom: Interactive Live Visual Keyboard Matrix (N-Key Rollover / Key Tester!)
    adaptive_section_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            section_head(ui, "LIVE KEYBOARD TESTER", if ja { "ライブ キーボード テスト（同時押し対応）" } else { "Live Keyboard Matrix" }, p);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if compact_btn(ui, if ja { "テスト履歴リセット" } else { "RESET KEYS" }, p) {
                    state.tested_keys.clear();
                    state.held_keys.clear();
                }
                ui.label(
                    RichText::new(format!(
                        "同時押し: {}  ·  確認済み: {} キー",
                        state.held_keys.len(),
                        state.tested_keys.len()
                    ))
                    .monospace()
                    .size(10.5)
                    .color(p.accent),
                );
            });
        });
        ui.add_space(8.0);

        let rows: [&[(&str, Key, f32)]; 5] = [
            &[
                ("Esc", Key::Escape, 1.1), ("1", Key::Num1, 1.0), ("2", Key::Num2, 1.0), ("3", Key::Num3, 1.0),
                ("4", Key::Num4, 1.0), ("5", Key::Num5, 1.0), ("6", Key::Num6, 1.0), ("7", Key::Num7, 1.0),
                ("8", Key::Num8, 1.0), ("9", Key::Num9, 1.0), ("0", Key::Num0, 1.0), ("BS", Key::Backspace, 1.6),
            ],
            &[
                ("Tab", Key::Tab, 1.4), ("Q", Key::Q, 1.0), ("W", Key::W, 1.0), ("E", Key::E, 1.0),
                ("R", Key::R, 1.0), ("T", Key::T, 1.0), ("Y", Key::Y, 1.0), ("U", Key::U, 1.0),
                ("I", Key::I, 1.0), ("O", Key::O, 1.0), ("P", Key::P, 1.0), ("Enter", Key::Enter, 1.5),
            ],
            &[
                ("A", Key::A, 1.0), ("S", Key::S, 1.0), ("D", Key::D, 1.0), ("F", Key::F, 1.0),
                ("G", Key::G, 1.0), ("H", Key::H, 1.0), ("J", Key::J, 1.0), ("K", Key::K, 1.0),
                ("L", Key::L, 1.0), ("↑", Key::ArrowUp, 1.1),
            ],
            &[
                ("Z", Key::Z, 1.0), ("X", Key::X, 1.0), ("C", Key::C, 1.0), ("V", Key::V, 1.0),
                ("B", Key::B, 1.0), ("N", Key::N, 1.0), ("M", Key::M, 1.0),
                ("←", Key::ArrowLeft, 1.0), ("↓", Key::ArrowDown, 1.0), ("→", Key::ArrowRight, 1.0),
            ],
            &[
                ("Space", Key::Space, 5.0), ("Del", Key::Delete, 1.3), ("Home", Key::Home, 1.3), ("End", Key::End, 1.3),
            ],
        ];

        let kb_w = ui.available_width();
        let kb_h = 178.0_f32;
        let (kb_rect, _) = ui.allocate_exact_size(Vec2::new(kb_w, kb_h), Sense::hover());
        let pt = ui.painter_at(kb_rect);
        let row_h = 31.0_f32;
        let gap = 5.0_f32;
        let unit_w = ((kb_w - gap * 13.0) / 13.2).clamp(28.0, 62.0);

        for (ri, row) in rows.iter().enumerate() {
            let total_units: f32 = row.iter().map(|(_, _, u)| *u).sum();
            let row_w = total_units * unit_w + gap * (row.len().saturating_sub(1) as f32);
            let mut x = kb_rect.center().x - row_w * 0.5;
            let y = kb_rect.min.y + ri as f32 * (row_h + gap);
            for &(lbl, key, u) in *row {
                let kw = u * unit_w;
                let kr = Rect::from_min_size(Pos2::new(x, y), Vec2::new(kw, row_h));
                let held = state.held_keys.contains(&key);
                let tested = state.tested_keys.contains(&key);
                let fill = if held {
                    p.accent
                } else if tested {
                    with_alpha(p.accent, 42)
                } else {
                    p.well
                };
                let stroke = if held || tested { p.accent } else { p.hairline };
                let fg = if held { p.accent_fg } else if tested { p.ink } else { p.ink_mid };
                pt.rect(kr, Rounding::same(4.0), fill, Stroke::new(1.0_f32, stroke));
                pt.text(kr.center(), Align2::CENTER_CENTER, lbl, FontId::monospace(10.0), fg);
                x += kw + gap;
            }
        }
    });
}

// ---------------------------------------------------------------------------
// 7. GAMING WORKBENCH: Dual Stick Radar & Drift Analyzer + 60Hz Buttons + L/R Motor Rumble Lab
// ---------------------------------------------------------------------------
fn render_tab_gaming(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    inv: &DeviceInventoryShared,
    state: &mut DevicesWorkbenchState,
    ja: bool,
    p: &Palette,
    act: &mut DevicesAction,
) {
    let pads = poll_xinput_gamepads();
    if !pads.is_empty() {
        ctx.request_repaint_after(Duration::from_millis(16));
    }

    // Slot Selector Strip (P1..P4) + Independent Motor Vibration Buttons
    adaptive_section_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section_head(ui, "GAMEPAD TELEMETRY & DRIFT LAB", if ja { "コントローラ診断・ドリフト解析" } else { "Gamepad & Drift Lab" }, p);
            ui.add_space(12.0);
            for slot in 0..4usize {
                let conn = pads.iter().any(|g| g.slot as usize == slot);
                let lbl = format!("P{}{}", slot + 1, if conn { " ●" } else { "" });
                if toggle_btn(ui, &lbl, state.gaming_slot == slot, p) {
                    state.gaming_slot = slot;
                    state.stick_l_trail.clear();
                    state.stick_r_trail.clear();
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(pad) = pads.iter().find(|g| g.slot as usize == state.gaming_slot).or_else(|| pads.first()) {
                    if action_btn(ui, if ja { "両方振動" } else { "DUAL RUMBLE" }, true, p) {
                        rumble_xinput_gamepad(pad.slot, 48_000, 42_000);
                        act.toast = Some("両方モーター振動テスト送信".into());
                    }
                    if action_btn(ui, if ja { "右モーター (弱)" } else { "RIGHT MOTOR" }, false, p) {
                        rumble_xinput_gamepad(pad.slot, 0, 50_000);
                        act.toast = Some("右モーター振動テスト送信".into());
                    }
                    if action_btn(ui, if ja { "左モーター (強)" } else { "LEFT MOTOR" }, false, p) {
                        rumble_xinput_gamepad(pad.slot, 52_000, 0);
                        act.toast = Some("左モーター振動テスト送信".into());
                    }
                }
            });
        });

        ui.add_space(10.0);

        if let Some(pad) = pads.iter().find(|g| g.slot as usize == state.gaming_slot).or_else(|| pads.first()) {
            // Update circularity trail
            if pad.lx.abs() > 0.02 || pad.ly.abs() > 0.02 {
                state.stick_l_trail.push_back((pad.lx, pad.ly));
                while state.stick_l_trail.len() > 100 {
                    state.stick_l_trail.pop_front();
                }
            }
            if pad.rx.abs() > 0.02 || pad.ry.abs() > 0.02 {
                state.stick_r_trail.push_back((pad.rx, pad.ry));
                while state.stick_r_trail.len() > 100 {
                    state.stick_r_trail.pop_front();
                }
            }

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "SLOT P{}  ·  電源: {}  ·  L ({:+.2}, {:+.2})  ·  R ({:+.2}, {:+.2})",
                        pad.slot + 1,
                        pad.battery_label,
                        pad.lx,
                        pad.ly,
                        pad.rx,
                        pad.ry
                    ))
                    .monospace()
                    .size(10.5)
                    .color(p.ink_mid),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if compact_btn(ui, if ja { "軌跡クリア" } else { "CLEAR TRAIL" }, p) {
                        state.stick_l_trail.clear();
                        state.stick_r_trail.clear();
                    }
                });
            });
            ui.add_space(8.0);

            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 196.0), Sense::hover());
            draw_pro_gamepad_lab(&ui.painter_at(rect), rect, pad, &state.stick_l_trail, &state.stick_r_trail, p);
        } else {
            ui.add_space(22.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(if ja {
                        "XInput 対応コントローラを接続すると、スティック軌跡・ドリフト診断・ボタン/トリガー・左右モーター振動テストが自動で開始されます。"
                    } else {
                        "Connect an XInput controller to launch live stick drift analysis, button matrix, and motor rumble tests."
                    })
                    .size(11.5)
                    .color(p.ink_dim),
                );
            });
            ui.add_space(22.0);
        }
    });

    ui.add_space(10.0);

    // Connected Gaming Hardware Strip
    let game_devs: Vec<&DeviceEntry> = inv
        .devices
        .iter()
        .filter(|d| d.category == DeviceCategory::Gaming)
        .collect();
    if !game_devs.is_empty() {
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_head(ui, "DETECTED GAMING HARDWARE", if ja { "検出済みゲーム関連機器" } else { "Detected Gaming Devices" }, p);
            ui.add_space(6.0);
            rule(ui, p);
            for dev in game_devs {
                if catalog_row(
                    ui,
                    dev.vid_pid.as_deref().unwrap_or(&dev.sub_kind),
                    &format!("{} ({})", dev.name, dev.manufacturer),
                    true,
                    p,
                ) {
                    ctx.copy_text(dev.name.clone());
                    act.toast = Some(format!("{} をコピーしました", dev.name));
                }
            }
        });
    }
}

fn draw_pro_gamepad_lab(
    painter: &egui::Painter,
    rect: Rect,
    pad: &GamepadLiveState,
    l_trail: &VecDeque<(f32, f32)>,
    r_trail: &VecDeque<(f32, f32)>,
    p: &Palette,
) {
    painter.rect(rect.shrink(0.5), Rounding::same(6.0), p.well, Stroke::new(1.0_f32, p.hairline));
    let cy = rect.center().y - 4.0;
    let sr = 66.0_f32;

    for (i, (label, sx, sy, trail)) in [
        ("LEFT STICK", pad.lx, pad.ly, l_trail),
        ("RIGHT STICK", pad.rx, pad.ry, r_trail),
    ]
    .iter()
    .enumerate()
    {
        let c = Pos2::new(rect.min.x + 88.0 + i as f32 * 168.0, cy);
        painter.circle(c, sr, p.card, Stroke::new(1.2_f32, p.rule_strong));
        painter.circle_stroke(c, sr * 0.5, Stroke::new(0.7_f32, with_alpha(p.hairline, 140)));
        painter.line_segment([Pos2::new(c.x - sr, c.y), Pos2::new(c.x + sr, c.y)], Stroke::new(0.7_f32, p.hairline));
        painter.line_segment([Pos2::new(c.x, c.y - sr), Pos2::new(c.x, c.y + sr)], Stroke::new(0.7_f32, p.hairline));

        // Circularity / movement trail
        if trail.len() >= 2 {
            let pts: Vec<Pos2> = trail
                .iter()
                .map(|&(tx, ty)| Pos2::new(c.x + tx * (sr - 6.0), c.y - ty * (sr - 6.0)))
                .collect();
            painter.add(Shape::line(pts, Stroke::new(1.2_f32, with_alpha(p.accent, 110))));
        }

        let dot = Pos2::new(c.x + sx * (sr - 6.0), c.y - sy * (sr - 6.0));
        painter.line_segment([c, dot], Stroke::new(1.3_f32, p.accent));
        painter.circle_filled(dot, 6.0, p.accent);
        painter.text(Pos2::new(c.x, rect.max.y - 12.0), Align2::CENTER_CENTER, *label, FontId::monospace(9.0), p.ink_dim);
    }

    // LT / RT Analog Trigger Bars
    for (i, (lbl, val)) in [("LT", pad.lt), ("RT", pad.rt)].iter().enumerate() {
        let bx = rect.min.x + 360.0 + i as f32 * 38.0;
        let bar = Rect::from_min_size(Pos2::new(bx, rect.min.y + 18.0), Vec2::new(22.0, rect.height() - 52.0));
        painter.rect(bar, Rounding::same(3.0), p.card, Stroke::new(1.0_f32, p.hairline));
        let fh = (bar.height() - 2.0) * val.clamp(0.0, 1.0);
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(bar.min.x + 1.0, bar.max.y - 1.0 - fh), Pos2::new(bar.max.x - 1.0, bar.max.y - 1.0)),
            Rounding::same(2.0),
            p.accent,
        );
        painter.text(Pos2::new(bar.center().x, rect.max.y - 24.0), Align2::CENTER_CENTER, format!("{:.0}%", val * 100.0), FontId::monospace(8.5), p.ink);
        painter.text(Pos2::new(bar.center().x, rect.max.y - 11.0), Align2::CENTER_CENTER, *lbl, FontId::monospace(8.5), p.ink_dim);
    }

    // Full 14-Button Interactive Matrix
    let btns: [(&str, u16); 14] = [
        ("A", 0x1000), ("B", 0x2000), ("X", 0x4000), ("Y", 0x8000),
        ("LB", 0x0100), ("RB", 0x0200), ("L3", 0x0040), ("R3", 0x0080),
        ("START", 0x0010), ("BACK", 0x0020),
        ("↑", 0x0001), ("↓", 0x0002), ("←", 0x0004), ("→", 0x0008),
    ];
    let bx0 = rect.min.x + 452.0;
    let bw = 54.0_f32;
    let bh = 32.0_f32;
    for (idx, (lbl, mask)) in btns.iter().enumerate() {
        let col = idx % 4;
        let row = idx / 4;
        let br = Rect::from_min_size(
            Pos2::new(bx0 + col as f32 * (bw + 8.0), rect.min.y + 22.0 + row as f32 * (bh + 10.0)),
            Vec2::new(bw, bh),
        );
        if br.max.x > rect.max.x - 8.0 {
            continue;
        }
        let pressed = (pad.buttons & mask) != 0;
        painter.rect(
            br,
            Rounding::same(5.0),
            if pressed { p.accent } else { p.card },
            Stroke::new(1.1_f32, if pressed { p.accent } else { p.hairline }),
        );
        painter.text(
            br.center(),
            Align2::CENTER_CENTER,
            *lbl,
            FontId::monospace(10.0),
            if pressed { p.accent_fg } else { p.ink_mid },
        );
    }
}

fn render_compact_detail_box(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    dev: &DeviceEntry,
    ja: bool,
    p: &Palette,
    act: &mut DevicesAction,
) {
    adaptive_section_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(trunc(&dev.name, 26)).size(12.5).strong().color(p.ink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if compact_btn(ui, if ja { "コピー" } else { "COPY" }, p) {
                    let mut text = format!("{}\n", dev.name);
                    for (k, v) in &dev.detail_lines {
                        text.push_str(&format!("{}: {}\n", k, v));
                    }
                    ctx.copy_text(text);
                    act.toast = Some("コピーしました".into());
                }
            });
        });
        ui.add_space(4.0);
        rule(ui, p);
        for (k, v) in &dev.detail_lines {
            if catalog_row(ui, k, v, true, p) {
                ctx.copy_text(v.clone());
                act.toast = Some(format!("{} をコピーしました", k));
            }
        }
    });
}
