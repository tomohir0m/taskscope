use crate::devices::{
    flush_dns_cache, open_camera_privacy_settings, open_device_manager,
    open_os_settings_for_category, open_volume_mixer, play_stereo_test_tone, poll_xinput_gamepads,
    refresh_media_usage, rumble_xinput_gamepad, run_ping_test, trigger_device_scan,
    AudioTestChannel, DeviceCategory, DeviceEntry, DeviceInventoryShared, DeviceInventorySnapshot,
    GamepadLiveState, MediaDeviceKind, MonitorDisplayInfo,
};
use crate::monitor::{format_rate_kbs, MonitorSnapshot};
use crate::theme::{
    action_btn, adaptive_section_frame, catalog_row, compact_btn, rule, toggle_btn, typo_switch,
    with_alpha, Palette,
};
use crate::visuals::draw_mini_sparkline;
use egui::{
    Align, Align2, Color32, FontId, Key, Layout, Pos2, Rect, RichText, Rounding, ScrollArea, Sense,
    Shape, Stroke, TextEdit, Vec2,
};
use std::collections::{HashSet, VecDeque};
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
    pub toast: Option<String>,
}

pub struct DevicesWorkbenchState {
    pub category: DeviceCategory,
    pub selected_device_id: Option<String>,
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
            category: DeviceCategory::Network,
            selected_device_id: None,
            media_last_poll: Instant::now() - Duration::from_secs(10),
            ping_host: "1.1.1.1".into(),
            sock_query: String::new(),
            sock_filter: SocketFilter::All,
            usb_query: String::new(),
            usb_auto_watch: false,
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
    if p.is_fluent || title.chars().any(|c| !c.is_ascii()) {
        ui.label(RichText::new(title).size(13.0).strong().color(p.ink));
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

/// Sleek borderless underline sub-tab item (clean, modern, serious styling).
fn sub_tab_item(ui: &mut egui::Ui, label: &str, active: bool, ja: bool, p: &Palette) -> bool {
    let font = if ja {
        FontId::proportional(12.0)
    } else {
        FontId::monospace(10.5)
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), p.ink);
    let w = (galley.size().x + 20.0).max(52.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let pt = ui.painter();
    if resp.hovered() && !active {
        pt.rect_filled(
            rect.shrink2(Vec2::new(1.0, 3.0)),
            Rounding::same(5.0),
            with_alpha(p.ink, 10),
        );
    }
    let text_col = if active {
        p.ink
    } else if resp.hovered() {
        p.ink_mid
    } else {
        p.ink_dim
    };
    pt.text(rect.center(), Align2::CENTER_CENTER, label, font, text_col);
    if active {
        let bar = Rect::from_min_max(
            Pos2::new(rect.min.x + 8.0, rect.max.y - 2.0),
            Pos2::new(rect.max.x - 8.0, rect.max.y),
        );
        pt.rect_filled(bar, Rounding::same(1.0), p.accent);
    }
    resp.clicked()
}

fn signal_pill(ui: &mut egui::Ui, text: &str, col: Color32, p: &Palette) -> bool {
    let resp = egui::Frame::none()
        .fill(with_alpha(col, 24))
        .stroke(Stroke::new(1.0_f32, with_alpha(col, 130)))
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

/// Top-level entry for the「機器・アダプタ」tab (zero-copy Arc snapshot + clean underline sub-tabs).
pub fn render_devices_workbench(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    snap: &MonitorSnapshot,
    inv_shared: &Arc<Mutex<DeviceInventoryShared>>,
    state: &mut DevicesWorkbenchState,
    ja: bool,
    p: &Palette,
) -> DevicesAction {
    let mut act = DevicesAction::default();

    // Fast background refresh of live Microphone / Camera usage when on Audio or Camera tab
    if matches!(state.category, DeviceCategory::Audio | DeviceCategory::Camera)
        && state.media_last_poll.elapsed() >= Duration::from_millis(2500)
    {
        state.media_last_poll = Instant::now();
        refresh_media_usage(inv_shared.clone(), ctx.clone());
    }

    let (scanning, inv) = inv_shared
        .lock()
        .map(|s| (s.scanning, Arc::clone(&s.data)))
        .unwrap_or_else(|_| (false, Arc::new(DeviceInventorySnapshot::default())));

    // Clean, serious underline sub-tab rail + separated utility actions on the right
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(2.0, 0.0);
        for &cat in DeviceCategory::all() {
            if sub_tab_item(ui, cat.label(ja), state.category == cat, ja, p) {
                state.category = cat;
                state.selected_device_id = None;
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 0.0);
            if compact_btn(
                ui,
                if scanning {
                    if ja { "更新中..." } else { "SCANNING..." }
                } else if ja {
                    "再スキャン"
                } else {
                    "RESCAN"
                },
                p,
            ) && !scanning
            {
                trigger_device_scan(inv_shared.clone(), ctx.clone());
            }
            if compact_btn(ui, if ja { "OS 設定" } else { "OS SETTINGS" }, p) {
                open_os_settings_for_category(state.category);
            }
            if compact_btn(
                ui,
                if cfg!(windows) {
                    if ja { "デバイスマネージャー" } else { "DEV MGMT" }
                } else if ja {
                    "システム情報"
                } else {
                    "SYS INFO"
                },
                p,
            ) {
                open_device_manager();
            }
        });
    });
    rule(ui, p);
    ui.add_space(10.0);

    // Dispatch to each category's dedicated view
    match state.category {
        DeviceCategory::Network => {
            render_tab_network(ui, ctx, snap, &inv, inv_shared, state, ja, p, &mut act);
        }
        DeviceCategory::Usb => {
            render_tab_usb(ui, ctx, &inv, scanning, inv_shared, state, ja, p, &mut act);
        }
        DeviceCategory::Bluetooth => {
            render_tab_bluetooth(ui, ctx, &inv, state, ja, p, &mut act);
        }
        DeviceCategory::Audio => {
            render_tab_audio(ui, ctx, snap, &inv, state, ja, p, &mut act);
        }
        DeviceCategory::Camera => {
            render_tab_camera(ui, ctx, snap, &inv, state, ja, p, &mut act);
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
// 1. NETWORK WORKBENCH: Adapter Visual Cards + Ping Latency Graph + Live TCP/UDP Sockets
// ---------------------------------------------------------------------------
#[allow(clippy::too_many_arguments)]
fn render_tab_network(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    snap: &MonitorSnapshot,
    inv: &DeviceInventorySnapshot,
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
    inv: &DeviceInventorySnapshot,
    scanning: bool,
    inv_shared: &Arc<Mutex<DeviceInventoryShared>>,
    state: &mut DevicesWorkbenchState,
    ja: bool,
    p: &Palette,
    act: &mut DevicesAction,
) {
    // Auto hot-plug polling every 6s when explicitly enabled
    if state.usb_auto_watch && state.usb_last_poll.elapsed() >= Duration::from_secs(6) && !scanning {
        state.usb_last_poll = Instant::now();
        trigger_device_scan(inv_shared.clone(), ctx.clone());
    }
    if state.usb_auto_watch {
        ctx.request_repaint_after(Duration::from_secs(2));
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
                            section_head(ui, "CONNECTION LOG", if ja { "接続・切断ログ" } else { "Connection Log" }, p);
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
    inv: &DeviceInventorySnapshot,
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
    inv: &DeviceInventorySnapshot,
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
            section_head(ui, "STEREO OUTPUT", if ja { "ステレオ出力テスト" } else { "Stereo Output Test" }, p);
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
// 5. CAMERA: Active Camera Usage Monitor + Privacy Controls + Detected Cameras
// ---------------------------------------------------------------------------
#[allow(clippy::too_many_arguments)]
fn render_tab_camera(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    snap: &MonitorSnapshot,
    inv: &DeviceInventorySnapshot,
    state: &mut DevicesWorkbenchState,
    ja: bool,
    p: &Palette,
    act: &mut DevicesAction,
) {
    let cam_apps: Vec<_> = inv
        .media_usage
        .iter()
        .filter(|m| m.kind == MediaDeviceKind::Camera)
        .collect();

    // Top Camera Status & Privacy Controls
    adaptive_section_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section_head(ui, "CAMERA STATUS", if ja { "カメラ利用状況" } else { "Camera Status" }, p);
            ui.add_space(12.0);
            if cam_apps.is_empty() {
                ui.label(
                    RichText::new(if ja {
                        "待機中 · カメラを使用中のアプリはありません"
                    } else {
                        "Idle · No apps using camera"
                    })
                    .size(11.0)
                    .color(p.ink_dim),
                );
            } else {
                for m in &cam_apps {
                    let lbl = if ja {
                        format!("● 使用中: {}", trunc(&m.app_name, 22))
                    } else {
                        format!("● ACTIVE: {}", trunc(&m.app_name, 22))
                    };
                    if signal_pill(ui, &lbl, p.danger, p) {
                        if let Some(pid) = find_matching_pid(snap, &m.exe_hint, &m.app_name) {
                            act.jump_pid = Some(pid);
                        }
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_btn(ui, if ja { "プライバシー設定" } else { "PRIVACY" }, false, p) {
                    open_camera_privacy_settings();
                }
                if action_btn(ui, if ja { "カメラ設定" } else { "CAMERA SETTINGS" }, false, p) {
                    open_os_settings_for_category(DeviceCategory::Camera);
                }
            });
        });
    });

    ui.add_space(10.0);

    let cam_devs: Vec<&DeviceEntry> = inv
        .devices
        .iter()
        .filter(|d| d.category == DeviceCategory::Camera)
        .collect();

    if cam_devs.is_empty() {
        adaptive_section_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_space(28.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(if ja {
                        "カメラデバイスが検出されていません"
                    } else {
                        "No camera devices detected"
                    })
                    .size(12.5)
                    .color(p.ink_dim),
                );
            });
            ui.add_space(28.0);
        });
        return;
    }

    let total_w = ui.available_width();
    let has_sel = state.selected_device_id.is_some();
    let left_w = if has_sel {
        (total_w * 0.65).max(340.0)
    } else {
        total_w
    };
    let split_h = ui.available_height().max(240.0);

    ui.allocate_ui_with_layout(
        Vec2::new(total_w, split_h),
        Layout::left_to_right(Align::Min),
        |ui| {
            ui.vertical(|ui| {
                ui.set_width(left_w);
                ui.set_height(split_h);
                ScrollArea::vertical()
                    .id_salt("camera_cards_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let cols = if left_w > 640.0 { 2 } else { 1 };
                        let gap = 10.0_f32;
                        let cw = ((left_w - gap * (cols - 1) as f32) / cols as f32).max(220.0);
                        for chunk in cam_devs.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(gap, 10.0);
                                for dev in chunk {
                                    let is_sel = state.selected_device_id.as_deref() == Some(dev.id.as_str());
                                    let resp = egui::Frame::none()
                                        .fill(if is_sel { p.selected_row } else { p.card })
                                        .stroke(Stroke::new(
                                            if is_sel { 1.6_f32 } else { 1.0_f32 },
                                            if is_sel { p.accent } else { p.hairline },
                                        ))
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
                                            ui.horizontal(|ui| {
                                                ui.label(RichText::new(&dev.manufacturer).size(10.0).color(p.ink_dim));
                                                ui.label(RichText::new("·").size(10.0).color(p.ink_dim));
                                                ui.label(RichText::new(&dev.sub_kind).size(10.0).color(p.ink_dim));
                                            });
                                            if let Some(vp) = &dev.vid_pid {
                                                ui.add_space(4.0);
                                                ui.label(RichText::new(vp).monospace().size(9.5).color(p.ink_mid));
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
                if let Some(dev) = cam_devs.iter().find(|d| &d.id == sel_id) {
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
// 6. DISPLAY: Multi-Monitor Layout + Refresh Rate Test + Color Check
// ---------------------------------------------------------------------------
fn render_tab_display(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    inv: &DeviceInventorySnapshot,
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
            section_head(ui, "DISPLAY TEST", if ja { "画面テスト（リフレッシュレート / ドット抜け）" } else { "Display Test" }, p);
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
    inv: &DeviceInventorySnapshot,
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
            section_head(ui, "KEYBOARD INPUT", if ja { "キーボード入力テスト" } else { "Keyboard Input" }, p);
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
    inv: &DeviceInventorySnapshot,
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
            section_head(ui, "CONTROLLER INPUT", if ja { "コントローラ入力" } else { "Controller Input" }, p);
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
