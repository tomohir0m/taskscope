use chrono::{DateTime, Local};
use eframe::egui;
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum DeviceCategory {
    Network,
    Usb,
    Bluetooth,
    Audio,
    Camera,
    Display,
    Input,
    Gaming,
}

impl DeviceCategory {
    pub fn label(&self, ja: bool) -> &'static str {
        if ja {
            match self {
                Self::Network => "ネットワーク",
                Self::Usb => "USB",
                Self::Bluetooth => "Bluetooth",
                Self::Audio => "オーディオ",
                Self::Camera => "カメラ",
                Self::Display => "ディスプレイ",
                Self::Input => "入力デバイス",
                Self::Gaming => "ゲーム・コントローラ",
            }
        } else {
            match self {
                Self::Network => "NETWORK",
                Self::Usb => "USB",
                Self::Bluetooth => "BLUETOOTH",
                Self::Audio => "AUDIO",
                Self::Camera => "CAMERA",
                Self::Display => "DISPLAY",
                Self::Input => "INPUT",
                Self::Gaming => "GAMING",
            }
        }
    }

    pub fn all() -> &'static [DeviceCategory] {
        &[
            Self::Network,
            Self::Usb,
            Self::Bluetooth,
            Self::Audio,
            Self::Camera,
            Self::Display,
            Self::Input,
            Self::Gaming,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum MediaDeviceKind {
    Microphone,
    Camera,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaDeviceUsage {
    pub kind: MediaDeviceKind,
    pub app_name: String,
    pub exe_hint: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct WakeSourceReport {
    pub last_wake_summary: String,
    pub last_wake_device: Option<String>,
    pub last_wake_type: String,
    pub wake_armed_devices: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceProblemEntry {
    pub name: String,
    pub class_name: String,
    pub status: String,
    pub problem_label: String,
    pub category: Option<DeviceCategory>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioTestChannel {
    Left,
    Right,
    Stereo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DriveMediaType {
    Nvme,
    Ssd,
    Hdd,
    Unknown,
}

impl DriveMediaType {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Nvme => "NVMe SSD",
            Self::Ssd => "SATA SSD",
            Self::Hdd => "HDD",
            Self::Unknown => "DISK",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PhysicalDriveInfo {
    pub model: String,
    pub media_type: DriveMediaType,
    pub bus_type: String,
    pub firmware: String,
    pub size_gb: f64,
    pub temp_c: Option<f32>,
    pub health: String,
    pub wear_pct: Option<u8>,
    pub power_on_hours: Option<u64>,
    pub read_errors: Option<u64>,
    pub write_errors: Option<u64>,
    pub tbw_tb: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BatteryHealthInfo {
    pub present: bool,
    pub design_capacity_mwh: Option<u64>,
    pub full_charge_capacity_mwh: Option<u64>,
    pub health_pct: Option<f32>,
    pub cycle_count: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MonitorDisplayInfo {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub refresh_hz: u32,
    pub is_primary: bool,
    pub bits_per_pixel: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct NetworkAdapterDetail {
    pub name: String,
    pub description: String,
    pub is_wifi: bool,
    pub connected: bool,
    pub ipv4: String,
    pub ipv6: String,
    pub mac: String,
    pub link_speed: String,
    pub gateway: String,
    pub dns: String,
    pub ssid: Option<String>,
    pub signal_pct: Option<u8>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceEntry {
    pub id: String,
    pub category: DeviceCategory,
    pub name: String,
    pub manufacturer: String,
    pub status: String,
    pub connected: bool,
    pub is_default: bool,
    pub sub_kind: String,
    pub battery_pct: Option<u8>,
    pub vid_pid: Option<String>,
    pub detail_lines: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct DeviceChangeEvent {
    pub timestamp: DateTime<Local>,
    pub added: bool,
    pub name: String,
    pub category: DeviceCategory,
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct PingResult {
    pub host: String,
    pub running: bool,
    pub latency_ms: Option<f32>,
    pub history_ms: VecDeque<f32>,
    pub summary: String,
    pub checked_at: Option<DateTime<Local>>,
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct DeviceInventorySnapshot {
    pub last_updated: Option<DateTime<Local>>,
    pub devices: Vec<DeviceEntry>,
    pub physical_drives: Vec<PhysicalDriveInfo>,
    pub battery_health: BatteryHealthInfo,
    pub monitors: Vec<MonitorDisplayInfo>,
    pub net_adapters: Vec<NetworkAdapterDetail>,
    pub wake_report: WakeSourceReport,
    pub media_usage: Vec<MediaDeviceUsage>,
    pub problem_devices: Vec<DeviceProblemEntry>,
    pub change_log: VecDeque<DeviceChangeEvent>,
    pub ping: PingResult,
}

#[derive(Debug, Clone, Default)]
pub struct DeviceInventoryShared {
    pub scanning: bool,
    pub initialized: bool,
    pub data: Arc<DeviceInventorySnapshot>,
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct GamepadLiveState {
    pub slot: u32,
    pub connected: bool,
    pub buttons: u16,
    pub lt: f32,
    pub rt: f32,
    pub lx: f32,
    pub ly: f32,
    pub rx: f32,
    pub ry: f32,
    pub battery_label: String,
}

/// Fast native Windows battery query using `GetSystemPowerStatus` (0ms, no subprocess).
#[cfg(windows)]
pub fn query_windows_battery_native() -> Option<(f32, bool)> {
    #[repr(C)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
    }
    unsafe {
        let mut s = SystemPowerStatus {
            ac_line_status: 255,
            battery_flag: 255,
            battery_life_percent: 255,
            system_status_flag: 0,
            battery_life_time: 0,
            battery_full_life_time: 0,
        };
        if GetSystemPowerStatus(&mut s) != 0 && s.battery_flag != 128 && s.battery_flag != 255 {
            if s.battery_life_percent <= 100 {
                let charging = s.ac_line_status == 1 || (s.battery_flag & 8) != 0;
                return Some((s.battery_life_percent as f32, charging));
            }
        }
    }
    None
}

/// Fast native Windows laptop detection using `GetSystemPowerStatus` (0ms, no subprocess).
#[cfg(windows)]
pub fn detect_windows_has_battery() -> bool {
    query_windows_battery_native().is_some()
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn detect_windows_has_battery() -> bool {
    false
}

/// Native Windows multi-monitor enumeration (exact coordinates, resolution, refresh rate Hz).
#[cfg(windows)]
pub fn query_monitors_native() -> Vec<MonitorDisplayInfo> {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RectW {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct MonitorInfoExW {
        cb_size: u32,
        rc_monitor: RectW,
        rc_work: RectW,
        dw_flags: u32,
        sz_device: [u16; 32],
    }

    #[repr(C)]
    struct DevModeW {
        dm_device_name: [u16; 32],
        dm_spec_version: u16,
        dm_driver_version: u16,
        dm_size: u16,
        dm_driver_extra: u16,
        dm_fields: u32,
        dm_pos_x: i32,
        dm_pos_y: i32,
        dm_display_orientation: u32,
        dm_display_fixed_output: u32,
        dm_color: i16,
        dm_duplex: i16,
        dm_y_resolution: i16,
        dm_tt_option: i16,
        dm_collate: i16,
        dm_form_name: [u16; 32],
        dm_log_pixels: u16,
        dm_bits_per_pel: u32,
        dm_pels_width: u32,
        dm_pels_height: u32,
        dm_display_flags: u32,
        dm_display_frequency: u32,
        dm_icm_method: u32,
        dm_icm_intent: u32,
        dm_media_type: u32,
        dm_dither_type: u32,
        dm_reserved1: u32,
        dm_reserved2: u32,
        dm_panning_width: u32,
        dm_panning_height: u32,
    }

    const ENUM_CURRENT_SETTINGS: u32 = 0xFFFF_FFFF;
    const MONITORINFOF_PRIMARY: u32 = 1;

    #[link(name = "user32")]
    extern "system" {
        fn EnumDisplayMonitors(
            hdc: *mut c_void,
            clip: *const RectW,
            cb: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut RectW, isize) -> i32,
            data: isize,
        ) -> i32;
        fn GetMonitorInfoW(hmon: *mut c_void, info: *mut MonitorInfoExW) -> i32;
        fn EnumDisplaySettingsW(device: *const u16, mode_num: u32, dev_mode: *mut DevModeW) -> i32;
    }

    unsafe extern "system" fn mon_cb(
        hmon: *mut c_void,
        _hdc: *mut c_void,
        _rc: *mut RectW,
        data: isize,
    ) -> i32 {
        let list = &mut *(data as *mut Vec<MonitorDisplayInfo>);
        let mut mi: MonitorInfoExW = std::mem::zeroed();
        mi.cb_size = std::mem::size_of::<MonitorInfoExW>() as u32;
        if GetMonitorInfoW(hmon, &mut mi) != 0 {
            let end = mi
                .sz_device
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(mi.sz_device.len());
            let dev_name = String::from_utf16_lossy(&mi.sz_device[..end]);
            let mut dm: DevModeW = std::mem::zeroed();
            dm.dm_size = std::mem::size_of::<DevModeW>() as u16;
            let (w, h, hz, bpp, px, py) =
                if EnumDisplaySettingsW(mi.sz_device.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) != 0
                {
                    (
                        dm.dm_pels_width,
                        dm.dm_pels_height,
                        dm.dm_display_frequency,
                        dm.dm_bits_per_pel,
                        dm.dm_pos_x,
                        dm.dm_pos_y,
                    )
                } else {
                    (
                        (mi.rc_monitor.right - mi.rc_monitor.left).unsigned_abs(),
                        (mi.rc_monitor.bottom - mi.rc_monitor.top).unsigned_abs(),
                        60,
                        32,
                        mi.rc_monitor.left,
                        mi.rc_monitor.top,
                    )
                };
            let clean = dev_name.trim_start_matches(r"\\.\").to_string();
            list.push(MonitorDisplayInfo {
                name: clean,
                width: w,
                height: h,
                x: px,
                y: py,
                refresh_hz: hz,
                is_primary: (mi.dw_flags & MONITORINFOF_PRIMARY) != 0,
                bits_per_pixel: bpp,
            });
        }
        1
    }

    let mut out: Vec<MonitorDisplayInfo> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            mon_cb,
            (&mut out as *mut Vec<MonitorDisplayInfo>) as isize,
        );
    }
    out.sort_by_key(|m| (!m.is_primary, m.x, m.y));
    out
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn query_monitors_native() -> Vec<MonitorDisplayInfo> {
    Vec::new()
}

/// Live XInput Gamepad polling & vibration (dynamically loads `xinput1_4.dll` / `xinput9_1_0.dll`).
#[cfg(windows)]
mod win_xinput {
    use super::GamepadLiveState;
    use std::ffi::c_void;
    use std::sync::OnceLock;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct XInputGamepad {
        w_buttons: u16,
        b_left_trigger: u8,
        b_right_trigger: u8,
        s_thumb_lx: i16,
        s_thumb_ly: i16,
        s_thumb_rx: i16,
        s_thumb_ry: i16,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct XInputState {
        dw_packet_number: u32,
        gamepad: XInputGamepad,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct XInputVibration {
        w_left_motor_speed: u16,
        w_right_motor_speed: u16,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct XInputBatteryInfo {
        battery_type: u8,
        battery_level: u8,
    }

    type FnGetState = unsafe extern "system" fn(u32, *mut XInputState) -> u32;
    type FnSetState = unsafe extern "system" fn(u32, *const XInputVibration) -> u32;
    type FnGetBattery = unsafe extern "system" fn(u32, u8, *mut XInputBatteryInfo) -> u32;

    struct XInputApi {
        get_state: FnGetState,
        set_state: Option<FnSetState>,
        get_battery: Option<FnGetBattery>,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(name: *const u8) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }

    fn load_api() -> Option<&'static XInputApi> {
        static API: OnceLock<Option<XInputApi>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            for dll in [b"xinput1_4.dll\0".as_slice(), b"xinput9_1_0.dll\0".as_slice()] {
                let m = LoadLibraryA(dll.as_ptr());
                if m.is_null() {
                    continue;
                }
                let gs = GetProcAddress(m, b"XInputGetState\0".as_ptr());
                if gs.is_null() {
                    continue;
                }
                let ss = GetProcAddress(m, b"XInputSetState\0".as_ptr());
                let gb = GetProcAddress(m, b"XInputGetBatteryInformation\0".as_ptr());
                return Some(XInputApi {
                    get_state: std::mem::transmute::<*mut c_void, FnGetState>(gs),
                    set_state: if ss.is_null() {
                        None
                    } else {
                        Some(std::mem::transmute::<*mut c_void, FnSetState>(ss))
                    },
                    get_battery: if gb.is_null() {
                        None
                    } else {
                        Some(std::mem::transmute::<*mut c_void, FnGetBattery>(gb))
                    },
                });
            }
            None
        })
        .as_ref()
    }

    fn norm_axis(v: i16) -> f32 {
        let f = if v >= 0 {
            v as f32 / 32767.0
        } else {
            v as f32 / 32768.0
        };
        if f.abs() < 0.06 { 0.0 } else { f.clamp(-1.0, 1.0) }
    }

    pub fn poll_all() -> Vec<GamepadLiveState> {
        let Some(api) = load_api() else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(4);
        for slot in 0..4u32 {
            let mut st = XInputState::default();
            let rc = unsafe { (api.get_state)(slot, &mut st) };
            if rc == 0 {
                let bat_lbl = if let Some(gb) = api.get_battery {
                    let mut bi = XInputBatteryInfo::default();
                    if unsafe { gb(slot, 0, &mut bi) } == 0 {
                        match (bi.battery_type, bi.battery_level) {
                            (1, _) => "有線 (USB)".into(),
                            (0, _) => "—".into(),
                            (_, 0) => "空 (0%)".into(),
                            (_, 1) => "低 (~25%)".into(),
                            (_, 2) => "中 (~65%)".into(),
                            (_, 3) => "満充電 (~100%)".into(),
                            _ => "無線".into(),
                        }
                    } else {
                        "—".into()
                    }
                } else {
                    "—".into()
                };
                out.push(GamepadLiveState {
                    slot,
                    connected: true,
                    buttons: st.gamepad.w_buttons,
                    lt: st.gamepad.b_left_trigger as f32 / 255.0,
                    rt: st.gamepad.b_right_trigger as f32 / 255.0,
                    lx: norm_axis(st.gamepad.s_thumb_lx),
                    ly: norm_axis(st.gamepad.s_thumb_ly),
                    rx: norm_axis(st.gamepad.s_thumb_rx),
                    ry: norm_axis(st.gamepad.s_thumb_ry),
                    battery_label: bat_lbl,
                });
            }
        }
        out
    }

    pub fn rumble_pulse(slot: u32, left: u16, right: u16, ms: u64) {
        let Some(api) = load_api() else { return };
        let Some(ss) = api.set_state else { return };
        std::thread::spawn(move || unsafe {
            let on = XInputVibration {
                w_left_motor_speed: left,
                w_right_motor_speed: right,
            };
            let off = XInputVibration {
                w_left_motor_speed: 0,
                w_right_motor_speed: 0,
            };
            let _ = ss(slot, &on);
            std::thread::sleep(std::time::Duration::from_millis(ms));
            let _ = ss(slot, &off);
        });
    }
}

pub fn poll_xinput_gamepads() -> Vec<GamepadLiveState> {
    #[cfg(windows)]
    {
        win_xinput::poll_all()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

pub fn rumble_xinput_gamepad(slot: u32, left: u16, right: u16) {
    #[cfg(windows)]
    {
        win_xinput::rumble_pulse(slot, left, right, 320);
    }
    #[cfg(not(windows))]
    {
        let _ = (slot, left, right);
    }
}

#[allow(dead_code)]
fn extract_vid_pid(instance_id: &str) -> Option<String> {
    let up = instance_id.to_uppercase();
    let v_idx = up.find("VID_")?;
    let vid = up.get(v_idx + 4..v_idx + 8)?;
    let p_idx = up.find("PID_")?;
    let pid = up.get(p_idx + 4..p_idx + 8)?;
    Some(format!("VID:{} PID:{}", vid, pid))
}

struct PlatformScanResult {
    devices: Vec<DeviceEntry>,
    drives: Vec<PhysicalDriveInfo>,
    battery_health: BatteryHealthInfo,
    monitors: Vec<MonitorDisplayInfo>,
    net_adapters: Vec<NetworkAdapterDetail>,
    wake_report: WakeSourceReport,
    problem_devices: Vec<DeviceProblemEntry>,
}

/// Fast native check of applications currently holding the Microphone or Camera.
#[cfg(windows)]
pub fn query_active_media_usage() -> Vec<MediaDeviceUsage> {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            hkey: isize,
            subkey: *const u16,
            options: u32,
            sam: u32,
            result: *mut isize,
        ) -> u32;
        fn RegEnumKeyExW(
            hkey: isize,
            index: u32,
            name: *mut u16,
            name_len: *mut u32,
            reserved: *mut u32,
            class: *mut u16,
            class_len: *mut u32,
            last_write: *mut u8,
        ) -> u32;
        fn RegQueryValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: *mut u32,
            val_type: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> u32;
        fn RegCloseKey(hkey: isize) -> u32;
    }

    const KEY_READ: u32 = 0x20019;
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;

    fn wide_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn read_qword(hkey: isize, name: &str) -> Option<u64> {
        let wn = wide_z(name);
        let mut ty: u32 = 0;
        let mut buf: u64 = 0;
        let mut len: u32 = 8;
        let rc = RegQueryValueExW(
            hkey,
            wn.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            (&mut buf as *mut u64).cast::<u8>(),
            &mut len,
        );
        if rc == 0 && len == 8 {
            Some(buf)
        } else {
            None
        }
    }

    unsafe fn enum_subkeys(hkey: isize) -> Vec<String> {
        let mut out = Vec::new();
        let mut idx = 0u32;
        let mut buf = [0u16; 512];
        loop {
            let mut len = buf.len() as u32;
            let rc = RegEnumKeyExW(
                hkey,
                idx,
                buf.as_mut_ptr(),
                &mut len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if rc != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
            idx += 1;
            if idx > 512 {
                break;
            }
        }
        out
    }

    fn clean_consent_app(raw: &str, non_packaged: bool) -> (String, String) {
        if non_packaged {
            let path = raw.replace('#', "\\");
            let exe = path
                .rsplit('\\')
                .next()
                .unwrap_or(&path)
                .to_string();
            let display = exe
                .strip_suffix(".exe")
                .or_else(|| exe.strip_suffix(".EXE"))
                .unwrap_or(&exe)
                .to_string();
            (display, exe)
        } else {
            // Packaged UWP name like Microsoft.WindowsCamera_8wekyb3d8bbwe
            let base = raw.split('_').next().unwrap_or(raw);
            let display = base.rsplit('.').next().unwrap_or(base).to_string();
            (display, base.to_string())
        }
    }

    unsafe fn scan_consent_root(
        root: isize,
        path: &str,
        kind: MediaDeviceKind,
        non_packaged: bool,
        seen: &mut HashSet<(u8, String)>,
        out: &mut Vec<MediaDeviceUsage>,
    ) {
        let wp = wide_z(path);
        let mut hkey: isize = 0;
        if RegOpenKeyExW(root, wp.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return;
        }
        let subs = enum_subkeys(hkey);
        for sub in subs {
            if !non_packaged && sub.eq_ignore_ascii_case("NonPackaged") {
                continue;
            }
            let wsub = wide_z(&sub);
            let mut child: isize = 0;
            if RegOpenKeyExW(hkey, wsub.as_ptr(), 0, KEY_READ, &mut child) == 0 {
                let start = read_qword(child, "LastUsedTimeStart").unwrap_or(0);
                let stop = read_qword(child, "LastUsedTimeStop").unwrap_or(1);
                RegCloseKey(child);
                if start > 0 && stop == 0 {
                    let (app_name, exe_hint) = clean_consent_app(&sub, non_packaged);
                    let k = (if kind == MediaDeviceKind::Microphone { 0 } else { 1 }, exe_hint.to_lowercase());
                    if seen.insert(k) {
                        out.push(MediaDeviceUsage {
                            kind,
                            app_name,
                            exe_hint,
                        });
                    }
                }
            }
        }
        RegCloseKey(hkey);
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let targets = [
        (
            MediaDeviceKind::Microphone,
            r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone",
            r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone\NonPackaged",
        ),
        (
            MediaDeviceKind::Camera,
            r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam",
            r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam\NonPackaged",
        ),
    ];

    unsafe {
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for (kind, base, non_pkg) in targets {
                scan_consent_root(root, base, kind, false, &mut seen, &mut out);
                scan_consent_root(root, non_pkg, kind, true, &mut seen, &mut out);
            }
        }
    }
    out
}

#[cfg(not(windows))]
pub fn query_active_media_usage() -> Vec<MediaDeviceUsage> {
    let mut out = Vec::new();
    #[cfg(target_os = "macos")]
    {
        if let Ok(res) = Command::new("pmset").args(["-g", "assertions"]).output() {
            let text = String::from_utf8_lossy(&res.stdout);
            let mut seen = HashSet::new();
            for line in text.lines() {
                let low = line.to_lowercase();
                let kind = if low.contains("camera") || low.contains("vdcassistant") || low.contains("facetime") {
                    Some(MediaDeviceKind::Camera)
                } else if low.contains("audioin") || low.contains("microphone") || low.contains("coreaudiod") {
                    Some(MediaDeviceKind::Microphone)
                } else {
                    None
                };
                if let Some(k) = kind {
                    if let (Some(p1), Some(p2)) = (line.find('('), line.find(')')) {
                        if p2 > p1 + 1 {
                            let name = line[p1 + 1..p2].trim().to_string();
                            if !name.is_empty() && name != "coreaudiod" && seen.insert((k as u8, name.to_lowercase())) {
                                out.push(MediaDeviceUsage {
                                    kind: k,
                                    app_name: name.clone(),
                                    exe_hint: name,
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

pub fn refresh_media_usage(shared: Arc<Mutex<DeviceInventoryShared>>, repaint_ctx: egui::Context) {
    thread::spawn(move || {
        let list = query_active_media_usage();
        let mut changed = false;
        if let Ok(mut st) = shared.lock() {
            if st.data.media_usage.len() != list.len()
                || st
                    .data
                    .media_usage
                    .iter()
                    .zip(list.iter())
                    .any(|(a, b)| a.kind != b.kind || a.exe_hint != b.exe_hint)
            {
                Arc::make_mut(&mut st.data).media_usage = list;
                changed = true;
            }
        }
        if changed {
            repaint_ctx.request_repaint();
        }
    });
}

#[allow(dead_code)]
fn pnp_problem_label(raw: &str) -> String {
    let up = raw.trim().to_uppercase();
    match up.as_str() {
        "CM_PROB_FAILED_START" | "10" => "Code 10: 起動失敗".into(),
        "CM_PROB_NORMAL_CONFLICT" | "12" => "Code 12: リソース不足".into(),
        "CM_PROB_NEED_RESTART" | "14" => "Code 14: 再起動が必要".into(),
        "CM_PROB_REINSTALL" | "18" => "Code 18: ドライバ再導入".into(),
        "CM_PROB_DISABLED" | "22" => "Code 22: 無効化".into(),
        "CM_PROB_FAILED_INSTALL" | "28" => "Code 28: ドライバ未導入".into(),
        "CM_PROB_FAILED_ADD" | "31" => "Code 31: 正常に動作不可".into(),
        "CM_PROB_FAILED_DRIVER_ENTRY" | "37" => "Code 37: ドライバ初期化失敗".into(),
        "CM_PROB_DRIVER_FAILED_LOAD" | "39" => "Code 39: ドライバ破損".into(),
        "CM_PROB_DEVICE_REPORTED_FAILURE" | "43" => "Code 43: デバイス応答異常".into(),
        "CM_PROB_UNSIGNED_DRIVER" | "52" => "Code 52: 署名未検証".into(),
        "" | "CM_PROB_NONE" | "0" => "エラー".into(),
        other => other.trim_start_matches("CM_PROB_").replace('_', " "),
    }
}

#[cfg(windows)]
fn scan_all_devices_platform() -> PlatformScanResult {
    let monitors = query_monitors_native();
    let ps = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'SilentlyContinue'

# 1. Physical Drives (NVMe / SSD / HDD + Temperature + SMART Wear / PowerOnHours / Errors)
foreach ($d in (Get-PhysicalDisk)) {
  $rc = Get-StorageReliabilityCounter -PhysicalDisk $d
  $temp = if ($rc -and $rc.Temperature -gt 5 -and $rc.Temperature -lt 120) { $rc.Temperature } else { '' }
  $wear = if ($rc -and $null -ne $rc.Wear -and $rc.Wear -ge 0 -and $rc.Wear -le 100) { $rc.Wear } else { '' }
  $hrs  = if ($rc -and $null -ne $rc.PowerOnHours -and $rc.PowerOnHours -gt 0) { $rc.PowerOnHours } else { '' }
  $rerr = if ($rc -and $null -ne $rc.ReadErrorsTotal) { $rc.ReadErrorsTotal } else { '' }
  $werr = if ($rc -and $null -ne $rc.WriteErrorsTotal) { $rc.WriteErrorsTotal } else { '' }
  $gb = [math]::Round($d.Size / 1GB, 1)
  $fn = ($d.FriendlyName -replace '[\r\n|]',' ').Trim()
  $fw = ($d.FirmwareVersion -replace '[\r\n|]',' ').Trim()
  $mt = "$($d.MediaType)"
  $bt = "$($d.BusType)"
  $hs = "$($d.HealthStatus)"
  Write-Output "DRIVE|$fn|$mt|$bt|$gb|$temp|$hs|$fw|$wear|$hrs|$rerr|$werr"
}

# 1b. Laptop Battery Health (Design vs Full Charge Capacity + Cycle Count)
$bStat = Get-CimInstance -Namespace root\WMI -ClassName BatteryStaticData | Select-Object -First 1
if ($bStat -and $bStat.DesignedCapacity -gt 0) {
  $bFull = Get-CimInstance -Namespace root\WMI -ClassName BatteryFullChargedCapacity | Select-Object -First 1
  $bCyc  = Get-CimInstance -Namespace root\WMI -ClassName BatteryCycleCount | Select-Object -First 1
  $fc = if ($bFull -and $bFull.FullChargedCapacity -gt 0) { $bFull.FullChargedCapacity } else { '' }
  $cc = if ($bCyc -and $bCyc.CycleCount -gt 0) { $bCyc.CycleCount } else { '' }
  Write-Output "BATHEALTH|$($bStat.DesignedCapacity)|$fc|$cc"
}

# 2. Wi-Fi SSID / Signal via netsh
$wifiName = ''
$wifiSsid = ''
$wifiSig = ''
$wlan = (netsh wlan show interfaces) 2>$null
foreach ($ln in $wlan) {
  if ($ln -match '^\s*(Name|名前)\s*:\s*(.+)$') { $wifiName = $Matches[2].Trim() }
  elseif ($ln -match '^\s*SSID\s*:\s*(.+)$') { $wifiSsid = $Matches[1].Trim() }
  elseif ($ln -match '^\s*(Signal|シグナル)\s*:\s*(\d+)%') { $wifiSig = $Matches[2].Trim() }
}

# 3. Network Adapters + IP / MAC / DNS / Gateway (fast batch queries!)
$allIps = Get-NetIPAddress | Group-Object -Property InterfaceIndex -AsHashTable
$allGws = Get-NetRoute -DestinationPrefix '0.0.0.0/0' | Group-Object -Property InterfaceIndex -AsHashTable
$allDns = Get-DnsClientServerAddress -AddressFamily IPv4 | Group-Object -Property InterfaceIndex -AsHashTable
foreach ($na in (Get-NetAdapter)) {
  $idx = $na.ifIndex
  $ips = $allIps[$idx]
  $ip4 = ($ips | Where-Object { $_.AddressFamily -eq 'IPv4' } | Select-Object -First 1).IPAddress
  $ip6 = ($ips | Where-Object { $_.AddressFamily -eq 'IPv6' -and $_.IPAddress -notlike 'fe80*' } | Select-Object -First 1).IPAddress
  $gw  = ($allGws[$idx] | Select-Object -First 1).NextHop
  $dns = (($allDns[$idx] | Select-Object -First 1).ServerAddresses | Select-Object -First 2) -join ', '
  $isW = if ($na.InterfaceDescription -match 'Wi-?Fi|Wireless|802\.11|WLAN' -or $na.Name -match 'Wi-Fi|WLAN') { '1' } else { '0' }
  $conn = if ($na.Status -eq 'Up') { '1' } else { '0' }
  $ssid = if ($isW -eq '1' -and ($na.Name -eq $wifiName -or $wifiName -eq '')) { $wifiSsid } else { '' }
  $sig  = if ($isW -eq '1' -and ($na.Name -eq $wifiName -or $wifiName -eq '')) { $wifiSig } else { '' }
  $n = ($na.Name -replace '[\r\n|]',' ')
  $desc = ($na.InterfaceDescription -replace '[\r\n|]',' ')
  Write-Output "NET|$n|$desc|$isW|$conn|$ip4|$ip6|$($na.MacAddress)|$($na.LinkSpeed)|$gw|$dns|$ssid|$sig"
}

# 4. Single-pass Present PnP Devices (reused for category list + Bluetooth battery + hardware errors!)
$wanted = [System.Collections.Generic.HashSet[string]]::new([string[]]@('USB','Bluetooth','AudioEndpoint','MEDIA','Camera','Image','Monitor','Keyboard','Mouse','HIDClass','XboxComposite'))
$allPnp = Get-PnpDevice -PresentOnly
$pnp = @($allPnp | Where-Object { $wanted.Contains("$($_.Class)") })
$btMap = @{}
$btIds = @($pnp | Where-Object { $_.Class -eq 'Bluetooth' -and $_.Status -eq 'OK' } | Select-Object -ExpandProperty InstanceId)
if ($btIds.Count -gt 0) {
  foreach ($bp in (Get-PnpDeviceProperty -InstanceId $btIds -KeyName '{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2')) {
    if ($null -ne $bp.Data) { $btMap[$bp.InstanceId] = "$($bp.Data)" }
  }
}
foreach ($dev in $pnp) {
  $fn = ($dev.FriendlyName -replace '[\r\n|]',' ').Trim()
  if (-not $fn) { continue }
  $cls = "$($dev.Class)"
  $mfg = ($dev.Manufacturer -replace '[\r\n|]',' ').Trim()
  $st  = "$($dev.Status)"
  $id  = ($dev.InstanceId -replace '[\r\n|]',' ').Trim()
  $bat = if ($btMap.ContainsKey($dev.InstanceId)) { $btMap[$dev.InstanceId] } else { '' }
  Write-Output "PNP|$cls|$fn|$mfg|$st|$id|$bat"
}

# 5. Hardware Problem Devices (filtered in-memory from $allPnp — zero extra WMI query!)
foreach ($err in ($allPnp | Where-Object { $_.Class -ne 'SoftwareComponent' -and ($_.Status -eq 'Error' -or ($_.Problem -and "$($_.Problem)" -ne 'CM_PROB_NONE' -and "$($_.Problem)" -ne '0')) })) {
  $fn = ($err.FriendlyName -replace '[\r\n|]',' ').Trim()
  if (-not $fn) { continue }
  $cls = "$($err.Class)"
  $st  = "$($err.Status)"
  $prb = "$($err.Problem)"
  Write-Output "PROB|$cls|$fn|$st|$prb"
}

# 6. Last Wake Source & Wake-Armed Devices
foreach ($lw in (powercfg /lastwake 2>$null)) {
  $t = ($lw -replace '[\r\n|]',' ').Trim()
  if ($t) { Write-Output "LASTWAKE|$t" }
}
foreach ($wa in (powercfg /devicequery wake_armed 2>$null)) {
  $t = ($wa -replace '[\r\n|]',' ').Trim()
  if ($t -and $t -ne 'NONE' -and $t -ne 'なし') { Write-Output "WAKEARM|$t" }
}
"#;

    let mut devices = Vec::new();
    let mut drives = Vec::new();
    let mut battery_health = BatteryHealthInfo::default();
    let mut net_adapters = Vec::new();
    let mut problem_devices = Vec::new();
    let mut last_wake_lines: Vec<String> = Vec::new();
    let mut wake_armed_devices: Vec<String> = Vec::new();
    let mut seen_wake_armed: HashSet<String> = HashSet::new();
    let mut seen_ids: HashSet<String> = HashSet::new();

    // Add native monitors first (with exact Hz & Resolution!)
    for (idx, m) in monitors.iter().enumerate() {
        let id = format!("MON:{}", m.name);
        seen_ids.insert(id.clone());
        let mut details = vec![
            ("解像度".into(), format!("{} × {}", m.width, m.height)),
            ("リフレッシュレート".into(), format!("{} Hz", m.refresh_hz)),
            ("配置座標".into(), format!("({}, {})", m.x, m.y)),
            ("色深度".into(), format!("{}-bit", m.bits_per_pixel)),
            (
                "メイン設定".into(),
                if m.is_primary { "プライマリ".into() } else { "サブディスプレイ".into() },
            ),
        ];
        details.push(("デバイス名".into(), m.name.clone()));
        devices.push(DeviceEntry {
            id,
            category: DeviceCategory::Display,
            name: format!(
                "ディスプレイ {} ({}×{} @ {}Hz)",
                idx + 1,
                m.width,
                m.height,
                m.refresh_hz
            ),
            manufacturer: "Display Output".into(),
            status: "接続中".into(),
            connected: true,
            is_default: m.is_primary,
            sub_kind: if m.is_primary { "Primary".into() } else { "Extended".into() },
            battery_pct: None,
            vid_pid: None,
            detail_lines: details,
        });
    }

    if let Ok(out) = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            let parts: Vec<&str> = line.split('|').collect();
            if parts.is_empty() {
                continue;
            }
            match parts[0] {
                "DRIVE" if parts.len() >= 7 => {
                    let model = parts[1].trim().to_string();
                    let mt_str = parts[2].trim().to_lowercase();
                    let bt_str = parts[3].trim().to_string();
                    let bt_low = bt_str.to_lowercase();
                    let media_type = if bt_low.contains("nvme") {
                        DriveMediaType::Nvme
                    } else if mt_str.contains("hdd") || mt_str.contains("rotational") {
                        DriveMediaType::Hdd
                    } else if mt_str.contains("ssd") {
                        DriveMediaType::Ssd
                    } else {
                        DriveMediaType::Unknown
                    };
                    let size_gb = parts[4].trim().parse::<f64>().unwrap_or(0.0);
                    let temp_c = parts[5].trim().parse::<f32>().ok();
                    let health = parts[6].trim().to_string();
                    let firmware = parts.get(7).map(|s| s.trim().to_string()).unwrap_or_default();
                    let wear_pct = parts.get(8).and_then(|s| s.trim().parse::<u8>().ok());
                    let power_on_hours = parts.get(9).and_then(|s| s.trim().parse::<u64>().ok());
                    let read_errors = parts.get(10).and_then(|s| s.trim().parse::<u64>().ok());
                    let write_errors = parts.get(11).and_then(|s| s.trim().parse::<u64>().ok());
                    drives.push(PhysicalDriveInfo {
                        model,
                        media_type,
                        bus_type: bt_str,
                        firmware,
                        size_gb,
                        temp_c,
                        health,
                        wear_pct,
                        power_on_hours,
                        read_errors,
                        write_errors,
                        tbw_tb: None,
                    });
                }
                "BATHEALTH" if parts.len() >= 4 => {
                    let design = parts[1].trim().parse::<u64>().ok().filter(|&v| v > 0);
                    let full = parts[2].trim().parse::<u64>().ok().filter(|&v| v > 0);
                    let cyc = parts[3].trim().parse::<u32>().ok();
                    let hpct = match (design, full) {
                        (Some(d), Some(f)) if d > 0 => Some(((f as f64 / d as f64) * 100.0).clamp(0.0, 100.0) as f32),
                        _ => None,
                    };
                    battery_health = BatteryHealthInfo {
                        present: true,
                        design_capacity_mwh: design,
                        full_charge_capacity_mwh: full,
                        health_pct: hpct,
                        cycle_count: cyc,
                    };
                }
                "NET" if parts.len() >= 13 => {
                    let name = parts[1].trim().to_string();
                    let desc = parts[2].trim().to_string();
                    let is_wifi = parts[3].trim() == "1";
                    let connected = parts[4].trim() == "1";
                    let ipv4 = parts[5].trim().to_string();
                    let ipv6 = parts[6].trim().to_string();
                    let mac = parts[7].trim().to_string();
                    let link_speed = parts[8].trim().to_string();
                    let gateway = parts[9].trim().to_string();
                    let dns = parts[10].trim().to_string();
                    let ssid = if parts[11].trim().is_empty() {
                        None
                    } else {
                        Some(parts[11].trim().to_string())
                    };
                    let signal_pct = parts[12].trim().parse::<u8>().ok();

                    let mut details = vec![
                        ("インターフェース".into(), name.clone()),
                        ("アダプタ".into(), desc.clone()),
                        ("種別".into(), if is_wifi { "Wi-Fi (無線)".into() } else { "Ethernet (有線LAN)".into() }),
                        ("リンク速度".into(), if link_speed.is_empty() { "—".into() } else { link_speed.clone() }),
                        ("IPv4".into(), if ipv4.is_empty() { "—".into() } else { ipv4.clone() }),
                        ("IPv6".into(), if ipv6.is_empty() { "—".into() } else { ipv6.clone() }),
                        ("MAC アドレス".into(), if mac.is_empty() { "—".into() } else { mac.clone() }),
                        ("ゲートウェイ".into(), if gateway.is_empty() { "—".into() } else { gateway.clone() }),
                        ("DNS".into(), if dns.is_empty() { "—".into() } else { dns.clone() }),
                    ];
                    if let Some(s) = &ssid {
                        details.insert(3, ("Wi-Fi SSID".into(), s.clone()));
                    }
                    if let Some(sig) = signal_pct {
                        details.insert(4, ("電波強度".into(), format!("{}%", sig)));
                    }

                    let id = format!("NET:{}", name);
                    if seen_ids.insert(id.clone()) {
                        devices.push(DeviceEntry {
                            id,
                            category: DeviceCategory::Network,
                            name: if let Some(s) = &ssid {
                                format!("{} ({})", name, s)
                            } else {
                                name.clone()
                            },
                            manufacturer: desc.clone(),
                            status: if connected { "接続中".into() } else { "未接続".into() },
                            connected,
                            is_default: connected && !ipv4.is_empty(),
                            sub_kind: if is_wifi { "Wi-Fi".into() } else { "有線LAN".into() },
                            battery_pct: None,
                            vid_pid: None,
                            detail_lines: details,
                        });
                    }

                    net_adapters.push(NetworkAdapterDetail {
                        name,
                        description: desc,
                        is_wifi,
                        connected,
                        ipv4,
                        ipv6,
                        mac,
                        link_speed,
                        gateway,
                        dns,
                        ssid,
                        signal_pct,
                    });
                }
                "PNP" if parts.len() >= 7 => {
                    let cls = parts[1].trim();
                    let name = parts[2].trim().to_string();
                    let mfg = parts[3].trim().to_string();
                    let status = parts[4].trim().to_string();
                    let inst_id = parts[5].trim().to_string();
                    let bat = parts[6].trim().parse::<u8>().ok();
                    let name_low = name.to_lowercase();

                    // Skip low-level noise entries
                    if name_low == "hid-compliant consumer control device"
                        || name_low == "hid-compliant vendor-defined device"
                        || name_low == "hid-compliant system controller"
                        || name_low == "usb composite device"
                        || name_low == "generic usb hub"
                        || name_low.contains("enumerator")
                        || name_low.contains("protocol")
                    {
                        continue;
                    }

                    let (cat, sub_kind) = match cls {
                        "Bluetooth" => (DeviceCategory::Bluetooth, "Bluetooth"),
                        "AudioEndpoint" | "MEDIA" => {
                            let sk = if name_low.contains("mic")
                                || name_low.contains("マイク")
                                || name_low.contains("input")
                                || name_low.contains("line in")
                            {
                                "入力 (マイク)"
                            } else {
                                "出力 (再生)"
                            };
                            (DeviceCategory::Audio, sk)
                        }
                        "Camera" | "Image" => {
                            if name_low.contains("scanner") || name_low.contains("スキャナ") {
                                continue;
                            }
                            let sk = if name_low.contains("virtual") || name_low.contains("obs") {
                                "仮想カメラ"
                            } else {
                                "Webカメラ"
                            };
                            (DeviceCategory::Camera, sk)
                        }
                        "Monitor" => (DeviceCategory::Display, "PnP Monitor"),
                        "Keyboard" => (DeviceCategory::Input, "キーボード"),
                        "Mouse" => (DeviceCategory::Input, "マウス"),
                        "XboxComposite" => (DeviceCategory::Gaming, "Xbox / XInput"),
                        "HIDClass" => {
                            if name_low.contains("game")
                                || name_low.contains("controller")
                                || name_low.contains("xbox")
                                || name_low.contains("dualsense")
                                || name_low.contains("dualshock")
                                || name_low.contains("wireless controller")
                                || name_low.contains("joystick")
                                || name_low.contains("pro controller")
                            {
                                (DeviceCategory::Gaming, "ゲームコントローラ")
                            } else if name_low.contains("pen")
                                || name_low.contains("tablet")
                                || name_low.contains("touch")
                                || name_low.contains("wacom")
                            {
                                (DeviceCategory::Input, "ペン / タッチ")
                            } else {
                                continue;
                            }
                        }
                        "USB" => {
                            if name_low.contains("root hub") || name_low.contains("host controller") {
                                (DeviceCategory::Usb, "USB ホスト/ハブ")
                            } else {
                                (DeviceCategory::Usb, "USB デバイス")
                            }
                        }
                        _ => continue,
                    };

                    if !seen_ids.insert(inst_id.clone()) {
                        continue;
                    }
                    let vid_pid = extract_vid_pid(&inst_id);
                    let mut details = vec![
                        ("カテゴリ".into(), sub_kind.to_string()),
                        ("製造元".into(), if mfg.is_empty() { "—".into() } else { mfg.clone() }),
                        ("状態".into(), status.clone()),
                        ("PnP クラス".into(), cls.to_string()),
                    ];
                    if let Some(vp) = &vid_pid {
                        details.push(("ハードウェア ID".into(), vp.clone()));
                    }
                    if let Some(b) = bat {
                        details.push(("バッテリー残量".into(), format!("{}%", b)));
                    }
                    details.push(("インスタンス ID".into(), inst_id.clone()));

                    devices.push(DeviceEntry {
                        id: inst_id,
                        category: cat,
                        name,
                        manufacturer: if mfg.is_empty() { "—".into() } else { mfg },
                        status: if status.eq_ignore_ascii_case("OK") {
                            "正常".into()
                        } else {
                            status.clone()
                        },
                        connected: status.eq_ignore_ascii_case("OK"),
                        is_default: false,
                        sub_kind: sub_kind.to_string(),
                        battery_pct: bat,
                        vid_pid,
                        detail_lines: details,
                    });
                }
                "PROB" if parts.len() >= 5 => {
                    let cls = parts[1].trim().to_string();
                    let name = parts[2].trim().to_string();
                    let status = parts[3].trim().to_string();
                    let prb = parts[4].trim();
                    let cat = match cls.as_str() {
                        "Net" => Some(DeviceCategory::Network),
                        "USB" => Some(DeviceCategory::Usb),
                        "Bluetooth" => Some(DeviceCategory::Bluetooth),
                        "AudioEndpoint" | "MEDIA" => Some(DeviceCategory::Audio),
                        "Camera" | "Image" => Some(DeviceCategory::Camera),
                        "Monitor" | "Display" => Some(DeviceCategory::Display),
                        "Keyboard" | "Mouse" => Some(DeviceCategory::Input),
                        "XboxComposite" => Some(DeviceCategory::Gaming),
                        _ => None,
                    };
                    problem_devices.push(DeviceProblemEntry {
                        name,
                        class_name: cls,
                        status,
                        problem_label: pnp_problem_label(prb),
                        category: cat,
                    });
                }
                "LASTWAKE" if parts.len() >= 2 => {
                    let ln = parts[1].trim().to_string();
                    if !ln.is_empty() {
                        last_wake_lines.push(ln);
                    }
                }
                "WAKEARM" if parts.len() >= 2 => {
                    let dev = parts[1].trim().to_string();
                    if !dev.is_empty() && seen_wake_armed.insert(dev.clone()) {
                        wake_armed_devices.push(dev);
                    }
                }
                _ => {}
            }
        }
    }

    // Parse powercfg /lastwake lines (both Japanese & English Windows)
    let mut last_wake_type = String::new();
    let mut last_wake_device: Option<String> = None;
    let mut wake_count_zero = false;
    for ln in &last_wake_lines {
        if ln.contains("カウント - 0") || ln.contains("Count - 0") {
            wake_count_zero = true;
        }
        if let Some((_, val)) = ln.split_once(':') {
            let v = val.trim();
            if v.is_empty() {
                continue;
            }
            let key = ln.split(':').next().unwrap_or("").trim();
            if key.eq_ignore_ascii_case("Friendly Name") || key.contains("フレンドリ名") {
                last_wake_device = Some(v.to_string());
            } else if (key.eq_ignore_ascii_case("Description") || key.contains("説明"))
                && last_wake_device.is_none()
            {
                last_wake_device = Some(v.to_string());
            } else if key.eq_ignore_ascii_case("Type") || key.contains("種類") {
                last_wake_type = v.to_string();
            }
        }
    }
    let last_wake_summary = if let Some(dev) = &last_wake_device {
        if last_wake_type.is_empty() {
            dev.clone()
        } else {
            format!("{} ({})", dev, last_wake_type)
        }
    } else if !last_wake_type.is_empty() {
        last_wake_type.clone()
    } else if wake_count_zero {
        "解除履歴なし".into()
    } else {
        "情報なし".into()
    };

    // Sort: connected first, then category, then name
    devices.sort_by(|a, b| {
        (!a.connected)
            .cmp(&(!b.connected))
            .then_with(|| (!a.is_default).cmp(&(!b.is_default)))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    PlatformScanResult {
        devices,
        drives,
        battery_health,
        monitors,
        net_adapters,
        wake_report: WakeSourceReport {
            last_wake_summary,
            last_wake_device,
            last_wake_type,
            wake_armed_devices,
        },
        problem_devices,
    }
}

#[cfg(not(windows))]
fn scan_all_devices_platform() -> PlatformScanResult {
    let mut devices = Vec::new();
    let mut drives = Vec::new();
    let mut battery_health = BatteryHealthInfo::default();
    let mut monitors = Vec::new();
    let mut net_adapters = Vec::new();
    let mut wake_report = WakeSourceReport::default();
    let problem_devices = Vec::new();

    #[cfg(target_os = "macos")]
    {
        // 1. Displays
        if let Ok(out) = Command::new("system_profiler")
            .args(["SPDisplaysDataType"])
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut cur_name = String::new();
            for line in text.lines() {
                let l = line.trim();
                if l.ends_with(':') && !l.starts_with("Graphics") && !l.starts_with("Displays") {
                    cur_name = l.trim_end_matches(':').to_string();
                } else if let Some(res) = l.strip_prefix("Resolution:") {
                    let nums: Vec<u32> = res
                        .split(|c: char| !c.is_ascii_digit())
                        .filter_map(|s| s.parse::<u32>().ok())
                        .collect();
                    let (w, h) = if nums.len() >= 2 { (nums[0], nums[1]) } else { (1920, 1080) };
                    let name = if cur_name.is_empty() { "Mac Display".into() } else { cur_name.clone() };
                    monitors.push(MonitorDisplayInfo {
                        name: name.clone(),
                        width: w,
                        height: h,
                        x: (monitors.len() as i32) * (w as i32),
                        y: 0,
                        refresh_hz: 60,
                        is_primary: monitors.is_empty(),
                        bits_per_pixel: 32,
                    });
                    devices.push(DeviceEntry {
                        id: format!("MACMON:{}", monitors.len()),
                        category: DeviceCategory::Display,
                        name: format!("{} ({}×{})", name, w, h),
                        manufacturer: "Apple / Display".into(),
                        status: "接続中".into(),
                        connected: true,
                        is_default: monitors.len() == 1,
                        sub_kind: "Display".into(),
                        battery_pct: None,
                        vid_pid: None,
                        detail_lines: vec![
                            ("ディスプレイ".into(), name),
                            ("解像度".into(), res.trim().to_string()),
                        ],
                    });
                }
            }
        }

        // 2. USB & Bluetooth & Audio & Camera via system_profiler
        for (dtype, cat, sk) in [
            ("SPUSBDataType", DeviceCategory::Usb, "USB"),
            ("SPBluetoothDataType", DeviceCategory::Bluetooth, "Bluetooth"),
            ("SPAudioDataType", DeviceCategory::Audio, "Audio"),
            ("SPCameraDataType", DeviceCategory::Camera, "Camera"),
        ] {
            if let Ok(out) = Command::new("system_profiler").arg(dtype).output() {
                let text = String::from_utf8_lossy(&out.stdout);
                let mut idx = 0usize;
                for line in text.lines() {
                    let indent = line.len() - line.trim_start().len();
                    let t = line.trim();
                    if indent >= 8 && t.ends_with(':') && !t.starts_with("Devices") {
                        let name = t.trim_end_matches(':').to_string();
                        idx += 1;
                        devices.push(DeviceEntry {
                            id: format!("{}:{}", dtype, idx),
                            category: cat,
                            name: name.clone(),
                            manufacturer: "macOS Hardware".into(),
                            status: "接続中".into(),
                            connected: true,
                            is_default: false,
                            sub_kind: sk.into(),
                            battery_pct: None,
                            vid_pid: None,
                            detail_lines: vec![("名前".into(), name), ("種別".into(), sk.into())],
                        });
                    }
                }
            }
        }

        // 3. NVMe / Apple SSD + SMART Health
        if let Ok(out) = Command::new("system_profiler").arg("SPNVMeDataType").output() {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut smart_status = "Healthy".to_string();
            for line in text.lines() {
                let t = line.trim();
                if let Some(st) = t.strip_prefix("S.M.A.R.T. status:") {
                    smart_status = st.trim().to_string();
                } else if let Some(m) = t.strip_prefix("Model:") {
                    drives.push(PhysicalDriveInfo {
                        model: m.trim().to_string(),
                        media_type: DriveMediaType::Nvme,
                        bus_type: "Apple NVMe".into(),
                        firmware: String::new(),
                        size_gb: 0.0,
                        temp_c: None,
                        health: smart_status.clone(),
                        wear_pct: None,
                        power_on_hours: None,
                        read_errors: None,
                        write_errors: None,
                        tbw_tb: None,
                    });
                }
            }
        }

        // 3b. macOS AppleSmartBattery health (DesignCapacity / MaxCapacity / CycleCount)
        if let Ok(out) = Command::new("ioreg")
            .args(["-rn", "AppleSmartBattery"])
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut design: Option<u64> = None;
            let mut max_cap: Option<u64> = None;
            let mut cycles: Option<u32> = None;
            for line in text.lines() {
                let t = line.trim();
                if let Some((_, rhs)) = t.split_once('=') {
                    let val_str = rhs.trim();
                    if t.starts_with("\"DesignCapacity\"") {
                        design = val_str.parse::<u64>().ok();
                    } else if t.starts_with("\"AppleRawMaxCapacity\"")
                        || (t.starts_with("\"MaxCapacity\"") && max_cap.is_none())
                    {
                        max_cap = val_str.parse::<u64>().ok();
                    } else if t.starts_with("\"CycleCount\"") {
                        cycles = val_str.parse::<u32>().ok();
                    }
                }
            }
            if design.is_some() || cycles.is_some() {
                let hpct = match (design, max_cap) {
                    (Some(d), Some(f)) if d > 0 => Some(((f as f64 / d as f64) * 100.0).clamp(0.0, 100.0) as f32),
                    _ => None,
                };
                battery_health = BatteryHealthInfo {
                    present: true,
                    design_capacity_mwh: design,
                    full_charge_capacity_mwh: max_cap,
                    health_pct: hpct,
                    cycle_count: cycles,
                };
            }
        }

        // 4. Network interfaces via networksetup
        if let Ok(out) = Command::new("networksetup")
            .args(["-listallhardwareports"])
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut port_name = String::new();
            let mut dev_name = String::new();
            let mut mac = String::new();
            for line in text.lines() {
                let t = line.trim();
                if let Some(v) = t.strip_prefix("Hardware Port:") {
                    port_name = v.trim().to_string();
                } else if let Some(v) = t.strip_prefix("Device:") {
                    dev_name = v.trim().to_string();
                } else if let Some(v) = t.strip_prefix("Ethernet Address:") {
                    mac = v.trim().to_string();
                    let is_wifi = port_name.to_lowercase().contains("wi-fi");
                    let ip4 = Command::new("ipconfig")
                        .args(["getifaddr", &dev_name])
                        .output()
                        .ok()
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                        .unwrap_or_default();
                    let connected = !ip4.is_empty();
                    net_adapters.push(NetworkAdapterDetail {
                        name: port_name.clone(),
                        description: dev_name.clone(),
                        is_wifi,
                        connected,
                        ipv4: ip4.clone(),
                        ipv6: String::new(),
                        mac: mac.clone(),
                        link_speed: String::new(),
                        gateway: String::new(),
                        dns: String::new(),
                        ssid: None,
                        signal_pct: None,
                    });
                    devices.push(DeviceEntry {
                        id: format!("MACNET:{}", dev_name),
                        category: DeviceCategory::Network,
                        name: format!("{} ({})", port_name, dev_name),
                        manufacturer: "macOS Network".into(),
                        status: if connected { "接続中".into() } else { "未接続".into() },
                        connected,
                        is_default: connected,
                        sub_kind: if is_wifi { "Wi-Fi".into() } else { "有線LAN".into() },
                        battery_pct: None,
                        vid_pid: None,
                        detail_lines: vec![
                            ("ポート".into(), port_name.clone()),
                            ("デバイス".into(), dev_name.clone()),
                            ("IPv4".into(), if ip4.is_empty() { "—".into() } else { ip4 }),
                            ("MAC".into(), mac.clone()),
                        ],
                    });
                }
            }
        }
        // 5. macOS Last Wake Source via pmset
        if let Ok(out) = Command::new("sh")
            .args(["-c", "pmset -g log | grep -E 'Wake from|DarkWake from' | tail -n 1"])
            .output()
        {
            let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !line.is_empty() {
                if let Some(idx) = line.find("due to ") {
                    let reason = line[idx + 7..].split('/').next().unwrap_or("").trim().to_string();
                    wake_report.last_wake_device = Some(reason.clone());
                    wake_report.last_wake_summary = reason;
                } else {
                    wake_report.last_wake_summary = line;
                }
            }
        }
        if wake_report.last_wake_summary.is_empty() {
            wake_report.last_wake_summary = "解除履歴なし".into();
        }
    }

    PlatformScanResult {
        devices,
        drives,
        battery_health,
        monitors,
        net_adapters,
        wake_report,
        problem_devices,
    }
}

pub fn trigger_device_scan(shared: Arc<Mutex<DeviceInventoryShared>>, repaint_ctx: egui::Context) {
    if let Ok(mut st) = shared.lock() {
        if st.scanning {
            return;
        }
        st.scanning = true;
    }
    repaint_ctx.request_repaint();

    thread::spawn(move || {
        let res = scan_all_devices_platform();
        let media = query_active_media_usage();
        if let Ok(mut st) = shared.lock() {
            let was_init = st.initialized;
            let data = Arc::make_mut(&mut st.data);
            if was_init {
                let prev_map: HashMap<String, (String, DeviceCategory)> = data
                    .devices
                    .iter()
                    .map(|d| (d.id.clone(), (d.name.clone(), d.category)))
                    .collect();
                let next_map: HashMap<String, (String, DeviceCategory)> = res
                    .devices
                    .iter()
                    .map(|d| (d.id.clone(), (d.name.clone(), d.category)))
                    .collect();
                let now = Local::now();
                for (id, (name, cat)) in &next_map {
                    if !prev_map.contains_key(id) {
                        data.change_log.push_front(DeviceChangeEvent {
                            timestamp: now,
                            added: true,
                            name: name.clone(),
                            category: *cat,
                        });
                    }
                }
                for (id, (name, cat)) in &prev_map {
                    if !next_map.contains_key(id) {
                        data.change_log.push_front(DeviceChangeEvent {
                            timestamp: now,
                            added: false,
                            name: name.clone(),
                            category: *cat,
                        });
                    }
                }
                while data.change_log.len() > 40 {
                    data.change_log.pop_back();
                }
            }
            data.devices = res.devices;
            data.physical_drives = res.drives;
            data.battery_health = res.battery_health;
            data.monitors = res.monitors;
            data.net_adapters = res.net_adapters;
            data.wake_report = res.wake_report;
            data.problem_devices = res.problem_devices;
            data.media_usage = media;
            data.last_updated = Some(Local::now());
            st.scanning = false;
            st.initialized = true;
        }
        repaint_ctx.request_repaint();
    });
}

pub fn run_ping_test(
    shared: Arc<Mutex<DeviceInventoryShared>>,
    host: String,
    repaint_ctx: egui::Context,
) {
    let target = if host.trim().is_empty() {
        "1.1.1.1".to_string()
    } else {
        host.trim().to_string()
    };
    if let Ok(mut st) = shared.lock() {
        if st.data.ping.running {
            return;
        }
        let data = Arc::make_mut(&mut st.data);
        let mut hist = if data.ping.host == target {
            data.ping.history_ms.clone()
        } else {
            VecDeque::with_capacity(24)
        };
        while hist.len() > 20 {
            hist.pop_front();
        }
        data.ping = PingResult {
            host: target.clone(),
            running: true,
            latency_ms: data.ping.latency_ms,
            history_ms: hist,
            summary: format!("{} へ Ping 送信中...", target),
            checked_at: data.ping.checked_at,
        };
    }
    repaint_ctx.request_repaint();

    thread::spawn(move || {
        #[cfg(windows)]
        let out_res = Command::new("ping")
            .args(["-n", "2", "-w", "1500", &target])
            .creation_flags(CREATE_NO_WINDOW)
            .output();

        #[cfg(not(windows))]
        let out_res = Command::new("ping")
            .args(["-c", "2", "-W", "1500", &target])
            .output();

        let (lat, summary) = match out_res {
            Ok(out) if out.status.success() => {
                let text = String::from_utf8_lossy(&out.stdout);
                let mut found_ms: Option<f32> = None;
                for tok in text.split_whitespace() {
                    let lower = tok.to_lowercase();
                    if let Some(rest) = lower
                        .strip_prefix("time=")
                        .or_else(|| lower.strip_prefix("time<"))
                        .or_else(|| lower.strip_prefix("時間="))
                        .or_else(|| lower.strip_prefix("時間<"))
                    {
                        let num: String = rest
                            .chars()
                            .take_while(|c| c.is_ascii_digit() || *c == '.')
                            .collect();
                        if let Ok(v) = num.parse::<f32>() {
                            found_ms = Some(v);
                            break;
                        }
                    }
                }
                let msg = match found_ms {
                    Some(ms) => format!("疎通 OK ({:.1} ms)", ms),
                    None => "疎通 OK".into(),
                };
                (found_ms, msg)
            }
            Ok(_) => (None, "応答なし (タイムアウト / 到達不能)".into()),
            Err(e) => (None, format!("実行エラー: {}", e)),
        };

        if let Ok(mut st) = shared.lock() {
            let data = Arc::make_mut(&mut st.data);
            let mut hist = data.ping.history_ms.clone();
            if let Some(ms) = lat {
                hist.push_back(ms);
                while hist.len() > 24 {
                    hist.pop_front();
                }
            }
            data.ping = PingResult {
                host: target,
                running: false,
                latency_ms: lat,
                history_ms: hist,
                summary,
                checked_at: Some(Local::now()),
            };
        }
        repaint_ctx.request_repaint();
    });
}

/// Generates a clean 16-bit 44.1kHz stereo PCM WAV in memory and plays Left / Right / Stereo sine chime.
pub fn play_stereo_test_tone(channel: AudioTestChannel) {
    thread::spawn(move || {
        let sample_rate: u32 = 44_100;
        let duration_ms: u32 = 420;
        let num_samples = (sample_rate * duration_ms / 1000) as usize;
        let data_bytes = (num_samples * 4) as u32;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);

        // Standard RIFF/WAVE header (PCM 16-bit stereo)
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2u16.to_le_bytes()); // Stereo
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());

        let (l_freq, r_freq, l_gain, r_gain) = match channel {
            AudioTestChannel::Left => (440.0_f32, 0.0_f32, 0.32_f32, 0.0_f32),
            AudioTestChannel::Right => (0.0_f32, 554.37_f32, 0.0_f32, 0.32_f32),
            AudioTestChannel::Stereo => (440.0_f32, 554.37_f32, 0.28_f32, 0.28_f32),
        };

        for i in 0..num_samples {
            let t = i as f32 / sample_rate as f32;
            let env = if i < 800 {
                i as f32 / 800.0
            } else if i + 1800 > num_samples {
                (num_samples.saturating_sub(i)) as f32 / 1800.0
            } else {
                1.0
            };
            let lv = (t * l_freq * std::f32::consts::TAU).sin() * l_gain * env;
            let rv = (t * r_freq * std::f32::consts::TAU).sin() * r_gain * env;
            let ls = (lv * 32767.0).clamp(-32767.0, 32767.0) as i16;
            let rs = (rv * 32767.0).clamp(-32767.0, 32767.0) as i16;
            wav.extend_from_slice(&ls.to_le_bytes());
            wav.extend_from_slice(&rs.to_le_bytes());
        }

        #[cfg(windows)]
        {
            #[link(name = "winmm")]
            extern "system" {
                fn PlaySoundW(sound: *const u8, hmod: isize, flags: u32) -> i32;
            }
            const SND_MEMORY: u32 = 0x0004;
            const SND_SYNC: u32 = 0x0000;
            const SND_NODEFAULT: u32 = 0x0002;
            unsafe {
                PlaySoundW(wav.as_ptr(), 0, SND_MEMORY | SND_SYNC | SND_NODEFAULT);
            }
        }

        #[cfg(target_os = "macos")]
        {
            let tmp = std::env::temp_dir().join("taskscope_test_tone.wav");
            if std::fs::write(&tmp, &wav).is_ok() {
                let _ = Command::new("afplay").arg(&tmp).status();
                let _ = std::fs::remove_file(&tmp);
            }
        }
    });
}

#[cfg(windows)]
pub fn open_volume_mixer() {
    let _ = Command::new("cmd.exe")
        .args(["/C", "start", "", "ms-settings:apps-volume"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

#[cfg(not(windows))]
pub fn open_volume_mixer() {
    open_os_settings_for_category(DeviceCategory::Audio);
}

pub fn flush_dns_cache() -> Result<String, String> {
    #[cfg(windows)]
    {
        let st = Command::new("ipconfig")
            .arg("/flushdns")
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|e| format!("ipconfig 失敗: {}", e))?;
        if st.success() {
            Ok("DNS キャッシュをクリアしました".into())
        } else {
            Err("DNS キャッシュクリアに失敗しました".into())
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("dscacheutil").arg("-flushcache").status();
        Ok("DNS キャッシュをクリアしました".into())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err("この OS では未対応です".into())
    }
}

pub fn open_camera_privacy_settings() {
    #[cfg(windows)]
    {
        let _ = Command::new("cmd.exe")
            .args(["/C", "start", "", "ms-settings:privacy-webcam"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Camera")
            .spawn();
    }
}

pub fn open_os_settings_for_category(cat: DeviceCategory) {
    #[cfg(windows)]
    {
        let uri = match cat {
            DeviceCategory::Network => "ms-settings:network",
            DeviceCategory::Bluetooth => "ms-settings:bluetooth",
            DeviceCategory::Audio => "ms-settings:sound",
            DeviceCategory::Camera => "ms-settings:camera",
            DeviceCategory::Display => "ms-settings:display",
            DeviceCategory::Usb => "ms-settings:usb",
            DeviceCategory::Input => "ms-settings:mousetouchpad",
            DeviceCategory::Gaming => "ms-settings:gaming-gamemode",
        };
        let _ = Command::new("cmd.exe")
            .args(["/C", "start", "", uri])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let uri = match cat {
            DeviceCategory::Network => "x-apple.systempreferences:com.apple.Network-Settings.extension",
            DeviceCategory::Bluetooth => "x-apple.systempreferences:com.apple.BluetoothSettings",
            DeviceCategory::Audio => "x-apple.systempreferences:com.apple.Sound-Settings.extension",
            DeviceCategory::Camera => "x-apple.systempreferences:com.apple.preference.security?Privacy_Camera",
            DeviceCategory::Display => "x-apple.systempreferences:com.apple.Displays-Settings.extension",
            DeviceCategory::Input => "x-apple.systempreferences:com.apple.Trackpad-Settings.extension",
            _ => "x-apple.systempreferences:com.apple.SystemProfiler.AboutExtension",
        };
        let _ = Command::new("open").arg(uri).spawn();
    }
}

#[cfg(windows)]
pub fn open_device_manager() {
    let _ = Command::new("cmd.exe")
        .args(["/C", "start", "", "devmgmt.msc"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

#[cfg(not(windows))]
pub fn open_device_manager() {
    let _ = Command::new("open")
        .args(["-a", "System Information"])
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn test_live_device_scan_windows() {
        let res = scan_all_devices_platform();
        let media = query_active_media_usage();
        println!(
            "DEVICES={} DRIVES={} MONITORS={} NETS={} PROBLEMS={} WAKE_ARMED={} MEDIA={} HAS_BAT={}",
            res.devices.len(),
            res.drives.len(),
            res.monitors.len(),
            res.net_adapters.len(),
            res.problem_devices.len(),
            res.wake_report.wake_armed_devices.len(),
            media.len(),
            detect_windows_has_battery()
        );
        println!("  LAST_WAKE: {}", res.wake_report.last_wake_summary);
        for m in &media {
            println!("  MEDIA: {:?} {} ({})", m.kind, m.app_name, m.exe_hint);
        }
        assert!(!res.devices.is_empty());
    }
}
