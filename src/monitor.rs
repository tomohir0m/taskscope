use crate::hardware::{
    build_thermal_power, detect_machine_profile, query_external_sensors, ExternalSensorDump,
    PdhGpuCollector, ThermalPowerMetrics,
};
use chrono::{DateTime, Local};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use sysinfo::{
    CpuRefreshKind, Disks, MemoryRefreshKind, Networks, Pid, ProcessRefreshKind, ProcessesToUpdate,
    RefreshKind, System, UpdateKind,
};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;
pub const MAX_HISTORY: usize = 120;
pub const MAX_CORE_HISTORY: usize = 40;
pub const MAX_PROC_HISTORY: usize = 48;

// ---------------------------------------------------------------------------
// Native Windows FFI (Priority, Suspend/Resume, Handles, Arch, CPU Affinity)
// ---------------------------------------------------------------------------
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ProcessPriority {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
}

impl ProcessPriority {
    pub fn label(&self, ja: bool) -> &'static str {
        if ja {
            match self {
                Self::Idle => "低",
                Self::BelowNormal => "通常以下",
                Self::Normal => "通常",
                Self::AboveNormal => "通常以上",
                Self::High => "高",
            }
        } else {
            match self {
                Self::Idle => "IDLE",
                Self::BelowNormal => "BELOW",
                Self::Normal => "NORMAL",
                Self::AboveNormal => "ABOVE",
                Self::High => "HIGH",
            }
        }
    }

    #[allow(dead_code)]
    pub fn win_class(&self) -> u32 {
        match self {
            Self::Idle => 0x0000_0040,
            Self::BelowNormal => 0x0000_4000,
            Self::Normal => 0x0000_0020,
            Self::AboveNormal => 0x0000_8000,
            Self::High => 0x0000_0080,
        }
    }

    #[allow(dead_code)]
    pub fn from_win_class(v: u32) -> Option<Self> {
        match v {
            0x0000_0040 => Some(Self::Idle),
            0x0000_4000 => Some(Self::BelowNormal),
            0x0000_0020 => Some(Self::Normal),
            0x0000_8000 => Some(Self::AboveNormal),
            0x0000_0080 | 0x0000_0100 => Some(Self::High),
            _ => None,
        }
    }

    pub fn all() -> &'static [ProcessPriority] {
        &[
            Self::Idle,
            Self::BelowNormal,
            Self::Normal,
            Self::AboveNormal,
            Self::High,
        ]
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessExtraDetails {
    pub priority: Option<ProcessPriority>,
    pub handle_count: Option<u32>,
    pub is_wow64_x86: Option<bool>,
    pub affinity_mask: Option<usize>,
    pub system_affinity_mask: Option<usize>,
}

#[cfg(windows)]
mod win_proc {
    use super::{ProcessExtraDetails, ProcessPriority};
    use std::ffi::c_void;

    const PROCESS_SET_QUOTA: u32 = 0x0100;
    const PROCESS_SET_INFORMATION: u32 = 0x0200;
    const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const PROCESS_SUSPEND_RESUME: u32 = 0x0800;

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(desired_access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn SetPriorityClass(handle: *mut c_void, priority_class: u32) -> i32;
        fn GetPriorityClass(handle: *mut c_void) -> u32;
        fn GetProcessHandleCount(handle: *mut c_void, out_count: *mut u32) -> i32;
        fn IsWow64Process(handle: *mut c_void, out_wow64: *mut i32) -> i32;
        fn GetProcessAffinityMask(
            handle: *mut c_void,
            proc_mask: *mut usize,
            sys_mask: *mut usize,
        ) -> i32;
        fn SetProcessAffinityMask(handle: *mut c_void, proc_mask: usize) -> i32;
        fn SetProcessWorkingSetSize(handle: *mut c_void, min_size: usize, max_size: usize) -> i32;
        fn QueryFullProcessImageNameW(
            handle: *mut c_void,
            flags: u32,
            exe_name: *mut u16,
            size: *mut u32,
        ) -> i32;
    }

    pub fn query_image_path(pid: u32) -> Option<String> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let mut buf = vec![0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(h);
            if ok != 0 && len > 0 {
                let s = String::from_utf16_lossy(&buf[..len as usize]);
                Some(s.strip_prefix(r"\\?\").unwrap_or(&s).to_string())
            } else {
                None
            }
        }
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtSuspendProcess(handle: *mut c_void) -> i32;
        fn NtResumeProcess(handle: *mut c_void) -> i32;
    }

    pub fn query_extra_details(pid: u32) -> ProcessExtraDetails {
        let mut out = ProcessExtraDetails::default();
        unsafe {
            // Try full query first for affinity + handles, fallback to limited
            let mut h = OpenProcess(PROCESS_QUERY_INFORMATION, 0, pid);
            if h.is_null() {
                h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            }
            if h.is_null() {
                return out;
            }
            let cls = GetPriorityClass(h);
            out.priority = ProcessPriority::from_win_class(cls);

            let mut hc = 0u32;
            if GetProcessHandleCount(h, &mut hc) != 0 {
                out.handle_count = Some(hc);
            }

            let mut wow = 0i32;
            if IsWow64Process(h, &mut wow) != 0 {
                out.is_wow64_x86 = Some(wow != 0);
            }

            let mut pm: usize = 0;
            let mut sm: usize = 0;
            if GetProcessAffinityMask(h, &mut pm, &mut sm) != 0 {
                out.affinity_mask = Some(pm);
                out.system_affinity_mask = Some(sm);
            }
            CloseHandle(h);
        }
        out
    }

    pub fn set_priority(pid: u32, prio: ProcessPriority) -> Result<(), String> {
        unsafe {
            let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
            if h.is_null() {
                return Err(format!("ACCESS DENIED (PID {})", pid));
            }
            let ok = SetPriorityClass(h, prio.win_class());
            CloseHandle(h);
            if ok != 0 {
                Ok(())
            } else {
                Err(format!("FAILED TO SET PRIORITY (PID {})", pid))
            }
        }
    }

    pub fn set_affinity(pid: u32, mask: usize) -> Result<(), String> {
        if mask == 0 {
            return Err("AT LEAST 1 CORE REQUIRED".into());
        }
        unsafe {
            let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
            if h.is_null() {
                return Err(format!("ACCESS DENIED (PID {})", pid));
            }
            let ok = SetProcessAffinityMask(h, mask);
            CloseHandle(h);
            if ok != 0 {
                Ok(())
            } else {
                Err(format!("FAILED TO SET AFFINITY (PID {})", pid))
            }
        }
    }

    pub fn suspend_process(pid: u32) -> Result<(), String> {
        unsafe {
            let h = OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid);
            if h.is_null() {
                return Err(format!("ACCESS DENIED (PID {})", pid));
            }
            let st = NtSuspendProcess(h);
            CloseHandle(h);
            if st == 0 {
                Ok(())
            } else {
                Err(format!("SUSPEND FAILED (0x{:08X})", st as u32))
            }
        }
    }

    pub fn resume_process(pid: u32) -> Result<(), String> {
        unsafe {
            let h = OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid);
            if h.is_null() {
                return Err(format!("ACCESS DENIED (PID {})", pid));
            }
            let st = NtResumeProcess(h);
            CloseHandle(h);
            if st == 0 {
                Ok(())
            } else {
                Err(format!("RESUME FAILED (0x{:08X})", st as u32))
            }
        }
    }

    pub fn trim_working_set(pid: u32) -> Result<(), String> {
        unsafe {
            let h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return Err(format!("ACCESS DENIED (PID {})", pid));
            }
            let ok = SetProcessWorkingSetSize(h, usize::MAX, usize::MAX);
            CloseHandle(h);
            if ok != 0 {
                Ok(())
            } else {
                Err(format!("TRIM FAILED (PID {})", pid))
            }
        }
    }
}

pub fn trim_process_working_set(pid: u32) -> Result<(), String> {
    win_proc::trim_working_set(pid)
}

#[cfg(not(windows))]
mod win_proc {
    use super::{ProcessExtraDetails, ProcessPriority};
    use std::process::Command;

    pub fn query_image_path(pid: u32) -> Option<String> {
        let out = Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "comm="])
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if s.is_empty() { None } else { Some(s) }
    }

    pub fn query_extra_details(_pid: u32) -> ProcessExtraDetails {
        ProcessExtraDetails::default()
    }

    pub fn set_priority(pid: u32, prio: ProcessPriority) -> Result<(), String> {
        let nice = match prio {
            ProcessPriority::Idle => "15",
            ProcessPriority::BelowNormal => "5",
            ProcessPriority::Normal => "0",
            ProcessPriority::AboveNormal => "-5",
            ProcessPriority::High => "-10",
        };
        let status = Command::new("renice")
            .args([nice, "-p", &pid.to_string()])
            .status()
            .map_err(|e| format!("renice failed: {}", e))?;
        if status.success() {
            Ok(())
        } else {
            Err("権限不足のため優先度を変更できませんでした".into())
        }
    }

    pub fn set_affinity(_pid: u32, _mask: usize) -> Result<(), String> {
        Err("macOS では OS スケジューラが自動で CPU コアを割り当てます".into())
    }

    pub fn suspend_process(pid: u32) -> Result<(), String> {
        let status = Command::new("kill")
            .args(["-STOP", &pid.to_string()])
            .status()
            .map_err(|e| format!("SIGSTOP failed: {}", e))?;
        if status.success() {
            Ok(())
        } else {
            Err("権限不足のため一時停止できませんでした".into())
        }
    }

    pub fn resume_process(pid: u32) -> Result<(), String> {
        let status = Command::new("kill")
            .args(["-CONT", &pid.to_string()])
            .status()
            .map_err(|e| format!("SIGCONT failed: {}", e))?;
        if status.success() {
            Ok(())
        } else {
            Err("権限不足のため再開できませんでした".into())
        }
    }

    pub fn trim_working_set(_pid: u32) -> Result<(), String> {
        Err("macOS は圧縮メモリを自動管理するため Trim 不要です".into())
    }
}

pub fn query_process_image_path(pid: u32) -> Option<String> {
    win_proc::query_image_path(pid)
}

// ---------------------------------------------------------------------------
// File Lock Finder (Windows Restart Manager API — rstrtmgr.dll)
// ---------------------------------------------------------------------------
#[derive(Debug, Clone)]
pub struct FileLockerInfo {
    pub pid: u32,
    pub app_name: String,
    pub proc_name: String,
    pub exe_path: String,
    pub service_name: String,
}

#[cfg(windows)]
mod win_lock {
    use super::{query_process_image_path, FileLockerInfo};
    use std::collections::{HashMap, VecDeque};
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};

    const ERROR_SUCCESS: u32 = 0;
    const ERROR_MORE_DATA: u32 = 234;
    const CCH_RM_SESSION_KEY: usize = 32;
    const CCH_RM_MAX_APP_NAME: usize = 255;
    const CCH_RM_MAX_SVC_NAME: usize = 63;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RmUniqueProcess {
        pid: u32,
        start_time: FileTime,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RmProcessInfo {
        process: RmUniqueProcess,
        str_app_name: [u16; CCH_RM_MAX_APP_NAME + 1],
        str_service_short_name: [u16; CCH_RM_MAX_SVC_NAME + 1],
        application_type: u32,
        app_status: u32,
        ts_session_id: u32,
        b_restartable: i32,
    }

    impl Default for RmProcessInfo {
        fn default() -> Self {
            Self {
                process: RmUniqueProcess::default(),
                str_app_name: [0; CCH_RM_MAX_APP_NAME + 1],
                str_service_short_name: [0; CCH_RM_MAX_SVC_NAME + 1],
                application_type: 0,
                app_status: 0,
                ts_session_id: 0,
                b_restartable: 0,
            }
        }
    }

    #[link(name = "rstrtmgr")]
    extern "system" {
        fn RmStartSession(
            session_handle: *mut u32,
            session_flags: u32,
            session_key: *mut u16,
        ) -> u32;
        fn RmRegisterResources(
            session_handle: u32,
            n_files: u32,
            file_names: *const *const u16,
            n_applications: u32,
            applications: *const c_void,
            n_services: u32,
            service_names: *const *const u16,
        ) -> u32;
        fn RmGetList(
            session_handle: u32,
            proc_info_needed: *mut u32,
            proc_info: *mut u32,
            affected_apps: *mut RmProcessInfo,
            reboot_reasons: *mut u32,
        ) -> u32;
        fn RmEndSession(session_handle: u32) -> u32;
    }

    fn utf16_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn from_utf16_z(slice: &[u16]) -> String {
        let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        String::from_utf16_lossy(&slice[..len])
    }

    fn collect_target_files(target: &Path) -> Vec<PathBuf> {
        if target.is_file() {
            return vec![target.to_path_buf()];
        }
        let mut out = Vec::new();
        let mut queue = VecDeque::new();
        queue.push_back(target.to_path_buf());
        while let Some(dir) = queue.pop_front() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_file() {
                    out.push(p);
                    if out.len() >= 240 {
                        return out;
                    }
                } else if p.is_dir() && queue.len() < 80 {
                    queue.push_back(p);
                }
            }
        }
        out
    }

    pub fn find_lockers(target_path: &str) -> Result<Vec<FileLockerInfo>, String> {
        let cleaned = super::normalize_win_path(&super::expand_env_vars(target_path));
        if cleaned.is_empty() {
            return Err("ファイルまたはフォルダのパスを指定してください".into());
        }
        let target = Path::new(&cleaned);
        if !target.exists() {
            return Err(format!("パスが見つかりません: {}", cleaned));
        }

        let files = collect_target_files(target);
        if files.is_empty() {
            return Ok(Vec::new());
        }

        let mut found: HashMap<u32, FileLockerInfo> = HashMap::new();

        for chunk in files.chunks(64) {
            let mut session: u32 = 0;
            let mut key = [0u16; CCH_RM_SESSION_KEY + 1];
            let rc = unsafe { RmStartSession(&mut session, 0, key.as_mut_ptr()) };
            if rc != ERROR_SUCCESS {
                return Err(format!("Restart Manager 開始失敗 (code {})", rc));
            }

            let wide_paths: Vec<Vec<u16>> = chunk
                .iter()
                .map(|p| utf16_z(&p.display().to_string()))
                .collect();
            let ptrs: Vec<*const u16> = wide_paths.iter().map(|v| v.as_ptr()).collect();

            let reg_rc = unsafe {
                RmRegisterResources(
                    session,
                    ptrs.len() as u32,
                    ptrs.as_ptr(),
                    0,
                    std::ptr::null(),
                    0,
                    std::ptr::null(),
                )
            };

            if reg_rc == ERROR_SUCCESS {
                let mut needed: u32 = 0;
                let mut count: u32 = 0;
                let mut reason: u32 = 0;
                let list_rc = unsafe {
                    RmGetList(
                        session,
                        &mut needed,
                        &mut count,
                        std::ptr::null_mut(),
                        &mut reason,
                    )
                };
                if list_rc == ERROR_MORE_DATA && needed > 0 {
                    let mut buf = vec![RmProcessInfo::default(); (needed as usize) + 8];
                    let mut cap = buf.len() as u32;
                    let list_rc2 = unsafe {
                        RmGetList(
                            session,
                            &mut needed,
                            &mut cap,
                            buf.as_mut_ptr(),
                            &mut reason,
                        )
                    };
                    if list_rc2 == ERROR_SUCCESS {
                        for item in buf.iter().take(cap as usize) {
                            let pid = item.process.pid;
                            let app_name = from_utf16_z(&item.str_app_name);
                            let service_name = from_utf16_z(&item.str_service_short_name);
                            let exe_path = query_process_image_path(pid).unwrap_or_else(|| "—".into());
                            let proc_name = Path::new(&exe_path)
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .filter(|s| !s.is_empty() && s != "—")
                                .unwrap_or_else(|| {
                                    if app_name.is_empty() {
                                        format!("PID {}", pid)
                                    } else {
                                        app_name.clone()
                                    }
                                });
                            found.entry(pid).or_insert(FileLockerInfo {
                                pid,
                                app_name,
                                proc_name,
                                exe_path,
                                service_name,
                            });
                        }
                    }
                }
            }

            unsafe {
                RmEndSession(session);
            }
        }

        let mut list: Vec<FileLockerInfo> = found.into_values().collect();
        list.sort_by(|a, b| a.proc_name.to_lowercase().cmp(&b.proc_name.to_lowercase()).then_with(|| a.pid.cmp(&b.pid)));
        Ok(list)
    }
}

pub fn find_file_lockers(target_path: &str) -> Result<Vec<FileLockerInfo>, String> {
    win_lock::find_lockers(target_path)
}

#[cfg(not(windows))]
mod win_lock {
    use super::FileLockerInfo;
    use std::collections::HashMap;
    use std::process::Command;

    pub fn find_lockers(target_path: &str) -> Result<Vec<FileLockerInfo>, String> {
        let trimmed = target_path.trim().trim_matches('"');
        if trimmed.is_empty() {
            return Err("ファイルまたはフォルダのパスを指定してください".into());
        }
        let out = Command::new("lsof")
            .args(["-F", "pcn", "--", trimmed])
            .output()
            .map_err(|e| format!("lsof の実行に失敗しました: {}", e))?;
        let text = String::from_utf8_lossy(&out.stdout);
        let mut found: HashMap<u32, FileLockerInfo> = HashMap::new();
        let mut cur_pid = 0u32;
        let mut cur_cmd = String::new();
        for line in text.lines() {
            if let Some(p) = line.strip_prefix('p') {
                cur_pid = p.parse::<u32>().unwrap_or(0);
            } else if let Some(c) = line.strip_prefix('c') {
                cur_cmd = c.to_string();
            } else if let Some(n) = line.strip_prefix('n') {
                if cur_pid > 0 {
                    let pname = if cur_cmd.is_empty() {
                        format!("PID {}", cur_pid)
                    } else {
                        cur_cmd.clone()
                    };
                    found.entry(cur_pid).or_insert_with(|| FileLockerInfo {
                        pid: cur_pid,
                        app_name: pname.clone(),
                        proc_name: pname,
                        exe_path: n.to_string(),
                        service_name: String::new(),
                    });
                }
            }
        }
        Ok(found.into_values().collect())
    }
}

// ---------------------------------------------------------------------------
// Native Windows Window Picker (user32.dll)
// ---------------------------------------------------------------------------
#[derive(Debug, Clone)]
pub struct PickedWindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub proc_name: String,
    pub exe_path: String,
    pub window_title: String,
}

#[cfg(windows)]
mod win_picker {
    use super::{query_process_image_path, PickedWindowInfo};
    use std::path::Path;

    const GA_ROOT: u32 = 2;
    const VK_LBUTTON: i32 = 0x01;
    const VK_RBUTTON: i32 = 0x02;
    const VK_ESCAPE: i32 = 0x1B;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetCursorPos(pt: *mut Point) -> i32;
        fn WindowFromPoint(pt: Point) -> isize;
        fn GetAncestor(hwnd: isize, flags: u32) -> isize;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetWindowTextW(hwnd: isize, out_str: *mut u16, max_count: i32) -> i32;
        fn GetAsyncKeyState(vkey: i32) -> i16;
    }

    pub fn is_left_down() -> bool {
        unsafe { ((GetAsyncKeyState(VK_LBUTTON) as u16) & 0x8000) != 0 }
    }

    pub fn is_cancel_down() -> bool {
        unsafe {
            (((GetAsyncKeyState(VK_RBUTTON) as u16) & 0x8000) != 0)
                || (((GetAsyncKeyState(VK_ESCAPE) as u16) & 0x8000) != 0)
        }
    }

    pub fn inspect_under_cursor() -> Option<PickedWindowInfo> {
        unsafe {
            let mut pt = Point::default();
            if GetCursorPos(&mut pt) == 0 {
                return None;
            }
            let hwnd = WindowFromPoint(pt);
            if hwnd == 0 {
                return None;
            }
            let root = GetAncestor(hwnd, GA_ROOT);
            let target = if root != 0 { root } else { hwnd };

            let mut pid: u32 = 0;
            GetWindowThreadProcessId(target, &mut pid);
            if pid == 0 {
                GetWindowThreadProcessId(hwnd, &mut pid);
            }
            if pid == 0 {
                return None;
            }

            let mut title_buf = vec![0u16; 256];
            let tlen = GetWindowTextW(target, title_buf.as_mut_ptr(), title_buf.len() as i32);
            let window_title = if tlen > 0 {
                String::from_utf16_lossy(&title_buf[..tlen as usize])
            } else {
                String::new()
            };

            let exe_path = query_process_image_path(pid).unwrap_or_else(|| "—".into());
            let proc_name = Path::new(&exe_path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .filter(|s| !s.is_empty() && s != "—")
                .unwrap_or_else(|| format!("PID {}", pid));

            Some(PickedWindowInfo {
                hwnd: target,
                pid,
                proc_name,
                exe_path,
                window_title,
            })
        }
    }
}

pub fn inspect_window_under_cursor() -> Option<PickedWindowInfo> {
    win_picker::inspect_under_cursor()
}

#[cfg(not(windows))]
mod win_picker {
    use super::PickedWindowInfo;
    pub fn is_left_down() -> bool { false }
    pub fn is_cancel_down() -> bool { false }
    pub fn inspect_under_cursor() -> Option<PickedWindowInfo> { None }
}

pub fn is_left_mouse_down() -> bool {
    win_picker::is_left_down()
}

pub fn is_picker_cancel_down() -> bool {
    win_picker::is_cancel_down()
}

// ---------------------------------------------------------------------------
// Native Windows Window Control (Topmost / Opacity / Click-through / Borderless)
// ---------------------------------------------------------------------------
#[derive(Debug, Clone, Copy)]
pub struct WindowControlState {
    pub topmost: bool,
    pub opacity_pct: u8,
    pub click_through: bool,
    pub borderless: bool,
    pub orig_style: i32,
    pub orig_ex_style: i32,
}

#[cfg(windows)]
mod win_ctrl {
    use super::WindowControlState;

    const GWL_STYLE: i32 = -16;
    const GWL_EXSTYLE: i32 = -20;
    const WS_CAPTION: i32 = 0x00C0_0000;
    const WS_THICKFRAME: i32 = 0x0004_0000;
    const WS_EX_TOPMOST: i32 = 0x0000_0008;
    const WS_EX_TRANSPARENT: i32 = 0x0000_0020;
    const WS_EX_LAYERED: i32 = 0x0008_0000;
    const HWND_TOPMOST: isize = -1;
    const HWND_NOTOPMOST: isize = -2;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;
    const LWA_ALPHA: u32 = 0x0002;

    #[link(name = "user32")]
    extern "system" {
        fn IsWindow(hwnd: isize) -> i32;
        fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
        fn SetWindowLongW(hwnd: isize, index: i32, new_long: i32) -> i32;
        fn SetWindowPos(
            hwnd: isize,
            insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn SetLayeredWindowAttributes(hwnd: isize, key: u32, alpha: u8, flags: u32) -> i32;
        fn GetLayeredWindowAttributes(
            hwnd: isize,
            key: *mut u32,
            alpha: *mut u8,
            flags: *mut u32,
        ) -> i32;
    }

    pub fn is_alive(hwnd: isize) -> bool {
        hwnd != 0 && unsafe { IsWindow(hwnd) != 0 }
    }

    pub fn query_state(hwnd: isize) -> Option<WindowControlState> {
        if !is_alive(hwnd) {
            return None;
        }
        unsafe {
            let style = GetWindowLongW(hwnd, GWL_STYLE);
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            let topmost = (ex & WS_EX_TOPMOST) != 0;
            let click_through = (ex & WS_EX_TRANSPARENT) != 0;
            let borderless = (style & WS_CAPTION) == 0;
            let mut alpha: u8 = 255;
            let mut flags: u32 = 0;
            let opacity_pct = if (ex & WS_EX_LAYERED) != 0
                && GetLayeredWindowAttributes(hwnd, std::ptr::null_mut(), &mut alpha, &mut flags) != 0
                && (flags & LWA_ALPHA) != 0
            {
                ((alpha as f32 / 255.0) * 100.0).round().clamp(20.0, 100.0) as u8
            } else {
                100
            };
            Some(WindowControlState {
                topmost,
                opacity_pct,
                click_through,
                borderless,
                orig_style: style,
                orig_ex_style: ex,
            })
        }
    }

    pub fn set_topmost(hwnd: isize, enabled: bool) -> Result<(), String> {
        if !is_alive(hwnd) {
            return Err("対象ウィンドウは既に閉じられています".into());
        }
        let ok = unsafe {
            SetWindowPos(
                hwnd,
                if enabled { HWND_TOPMOST } else { HWND_NOTOPMOST },
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
        if ok != 0 {
            Ok(())
        } else {
            Err("最前面の変更に失敗しました（管理者権限が必要な場合があります）".into())
        }
    }

    pub fn set_opacity(hwnd: isize, pct: u8) -> Result<(), String> {
        if !is_alive(hwnd) {
            return Err("対象ウィンドウは既に閉じられています".into());
        }
        let clamped = pct.clamp(25, 100);
        let alpha = ((clamped as f32 / 100.0) * 255.0).round() as u8;
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            if (ex & WS_EX_LAYERED) == 0 {
                SetWindowLongW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED);
            }
            let ok = SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
            if ok != 0 {
                Ok(())
            } else {
                Err("不透明度の変更に失敗しました".into())
            }
        }
    }

    pub fn set_click_through(hwnd: isize, enabled: bool) -> Result<(), String> {
        if !is_alive(hwnd) {
            return Err("対象ウィンドウは既に閉じられています".into());
        }
        unsafe {
            let mut ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            if enabled {
                ex |= WS_EX_LAYERED | WS_EX_TRANSPARENT;
            } else {
                ex &= !WS_EX_TRANSPARENT;
            }
            SetWindowLongW(hwnd, GWL_EXSTYLE, ex);
            SetWindowPos(
                hwnd,
                0,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        Ok(())
    }

    pub fn set_borderless(hwnd: isize, borderless: bool, orig_style: i32) -> Result<(), String> {
        if !is_alive(hwnd) {
            return Err("対象ウィンドウは既に閉じられています".into());
        }
        unsafe {
            let mut st = GetWindowLongW(hwnd, GWL_STYLE);
            if borderless {
                st &= !(WS_CAPTION | WS_THICKFRAME);
            } else {
                st |= orig_style & (WS_CAPTION | WS_THICKFRAME);
            }
            SetWindowLongW(hwnd, GWL_STYLE, st);
            SetWindowPos(
                hwnd,
                0,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        Ok(())
    }

    pub fn reset(hwnd: isize, orig_style: i32, orig_ex_style: i32) -> Result<(), String> {
        if !is_alive(hwnd) {
            return Err("対象ウィンドウは既に閉じられています".into());
        }
        unsafe {
            SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
            SetWindowLongW(hwnd, GWL_STYLE, orig_style);
            SetWindowLongW(hwnd, GWL_EXSTYLE, orig_ex_style);
            SetWindowPos(
                hwnd,
                if (orig_ex_style & WS_EX_TOPMOST) != 0 {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                },
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        Ok(())
    }
}

pub fn is_window_alive(hwnd: isize) -> bool {
    win_ctrl::is_alive(hwnd)
}

#[cfg(not(windows))]
mod win_ctrl {
    use super::WindowControlState;
    pub fn is_alive(_hwnd: isize) -> bool { false }
    pub fn query_state(_hwnd: isize) -> Option<WindowControlState> { None }
    pub fn set_topmost(_hwnd: isize, _enabled: bool) -> Result<(), String> {
        Err("ウィンドウ直接制御は Windows 専用機能です".into())
    }
    pub fn set_opacity(_hwnd: isize, _pct: u8) -> Result<(), String> {
        Err("ウィンドウ直接制御は Windows 専用機能です".into())
    }
    pub fn set_click_through(_hwnd: isize, _enabled: bool) -> Result<(), String> {
        Err("ウィンドウ直接制御は Windows 専用機能です".into())
    }
    pub fn set_borderless(_hwnd: isize, _borderless: bool, _orig_style: i32) -> Result<(), String> {
        Err("ウィンドウ直接制御は Windows 専用機能です".into())
    }
    pub fn reset(_hwnd: isize, _orig_style: i32, _orig_ex_style: i32) -> Result<(), String> {
        Err("ウィンドウ直接制御は Windows 専用機能です".into())
    }
}

pub fn get_window_control_state(hwnd: isize) -> Option<WindowControlState> {
    win_ctrl::query_state(hwnd)
}

pub fn set_window_topmost(hwnd: isize, enabled: bool) -> Result<(), String> {
    win_ctrl::set_topmost(hwnd, enabled)
}

pub fn set_window_opacity(hwnd: isize, pct: u8) -> Result<(), String> {
    win_ctrl::set_opacity(hwnd, pct)
}

pub fn set_window_click_through(hwnd: isize, enabled: bool) -> Result<(), String> {
    win_ctrl::set_click_through(hwnd, enabled)
}

pub fn set_window_borderless(hwnd: isize, borderless: bool, orig_style: i32) -> Result<(), String> {
    win_ctrl::set_borderless(hwnd, borderless, orig_style)
}

pub fn reset_window_control(hwnd: isize, orig_style: i32, orig_ex_style: i32) -> Result<(), String> {
    win_ctrl::reset(hwnd, orig_style, orig_ex_style)
}

// ---------------------------------------------------------------------------
// UAC Elevation Helper (ShellExecuteW "runas")
// ---------------------------------------------------------------------------
#[cfg(windows)]
pub fn relaunch_as_admin() -> Result<(), String> {
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            operation: *const u16,
            file: *const u16,
            params: *const u16,
            dir: *const u16,
            show_cmd: i32,
        ) -> isize;
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let op: Vec<u16> = "runas\0".encode_utf16().collect();
    let file: Vec<u16> = exe
        .display()
        .to_string()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let rc = unsafe {
        ShellExecuteW(
            0,
            op.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if rc > 32 {
        Ok(())
    } else {
        Err("管理者としての起動がキャンセルまたは拒否されました".into())
    }
}

#[cfg(not(windows))]
pub fn relaunch_as_admin() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let escaped = exe.display().to_string().replace('\'', "'\\''");
        let script = format!(
            "do shell script \"'{}' >/dev/null 2>&1 &\" with administrator privileges",
            escaped
        );
        let st = Command::new("osascript")
            .args(["-e", &script])
            .status()
            .map_err(|e| format!("osascript failed: {}", e))?;
        if st.success() {
            Ok(())
        } else {
            Err("管理者としての起動がキャンセルされました".into())
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("管理者権限での再起動はこの OS では未対応です".into())
    }
}

// ---------------------------------------------------------------------------
// Wake Locks / Sleep Blocker Diagnostics (powercfg /requests)
// ---------------------------------------------------------------------------
#[derive(Debug, Clone)]
pub struct WakeLockItem {
    pub category: String,
    pub kind: String,
    pub source: String,
    pub reason: String,
    pub pid: Option<u32>,
    pub exe_name: Option<String>,
}

#[allow(dead_code)]
fn extract_exe_basename(source: &str) -> Option<String> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Strip trailing "(service_name)" if present
    let base = trimmed.split(" (").next().unwrap_or(trimmed).trim();
    let file = base.rsplit(['\\', '/']).next().unwrap_or(base).trim();
    if file.is_empty() {
        None
    } else {
        Some(file.to_string())
    }
}

#[derive(Debug, Clone)]
pub struct WakeLockReport {
    pub checked_at: DateTime<Local>,
    pub requires_admin: bool,
    pub items: Vec<WakeLockItem>,
    pub raw_note: Option<String>,
}

#[cfg(windows)]
pub fn query_wake_locks() -> WakeLockReport {
    let checked_at = Local::now();
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; powercfg /requests",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .or_else(|_| {
            Command::new("powercfg")
                .arg("/requests")
                .creation_flags(CREATE_NO_WINDOW)
                .output()
        });

    let Ok(out) = out else {
        return WakeLockReport {
            checked_at,
            requires_admin: false,
            items: Vec::new(),
            raw_note: Some("powercfg の実行に失敗しました".into()),
        };
    };

    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let combined = format!("{}\n{}", stdout, stderr);

    if !out.status.success()
        || combined.contains("requires administrator")
        || combined.contains("管理者")
        || combined.contains("elevated")
    {
        return WakeLockReport {
            checked_at,
            requires_admin: true,
            items: Vec::new(),
            raw_note: None,
        };
    }

    let mut items = Vec::new();
    let mut cur_cat = String::new();
    let mut lines = stdout.lines().peekable();
    while let Some(raw_line) = lines.next() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.ends_with(':')
            && !line.starts_with('[')
            && line.chars().all(|c| c.is_ascii_uppercase() || c == ':' || c == ' ')
        {
            cur_cat = line.trim_end_matches(':').to_string();
            continue;
        }
        if line.eq_ignore_ascii_case("None.") || line == "なし。" || line == "なし" {
            continue;
        }
        if line.starts_with('[') && !cur_cat.is_empty() {
            let (kind, source) = if let Some(close) = line.find(']') {
                (
                    line[1..close].trim().to_string(),
                    line[close + 1..].trim().to_string(),
                )
            } else {
                ("ITEM".into(), line.to_string())
            };
            let mut reason = String::new();
            if let Some(&next_raw) = lines.peek() {
                let nt = next_raw.trim();
                if !nt.is_empty()
                    && !nt.starts_with('[')
                    && !(nt.ends_with(':')
                        && nt.chars().all(|c| c.is_ascii_uppercase() || c == ':' || c == ' '))
                {
                    reason = nt.to_string();
                    lines.next();
                }
            }
            let exe_name = extract_exe_basename(&source);
            items.push(WakeLockItem {
                category: cur_cat.clone(),
                kind,
                source,
                reason,
                pid: None,
                exe_name,
            });
        }
    }

    WakeLockReport {
        checked_at,
        requires_admin: false,
        items,
        raw_note: None,
    }
}

// ---------------------------------------------------------------------------
// Fast Diagnostics Watcher (Process Spawn/Exit, Focus History, Clipboard Watch)
// ---------------------------------------------------------------------------
#[derive(Debug, Clone)]
pub struct TopProcSample {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f32,
    pub gpu_pct: f32,
    pub memory_mb: f64,
    pub disk_kbs: f64,
    pub exe_path: String,
}

#[derive(Debug, Clone)]
pub struct SpikeFrame {
    pub seq: u64,
    pub timestamp: DateTime<Local>,
    pub total_cpu: f32,
    pub total_gpu: f32,
    pub total_ram_pct: f32,
    pub total_disk_kbs: f64,
    pub top_cpu: Vec<TopProcSample>,
    pub top_gpu: Vec<TopProcSample>,
    pub top_mem: Vec<TopProcSample>,
    pub top_disk: Vec<TopProcSample>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleKind {
    Spawn,
    Exit,
}

#[derive(Debug, Clone)]
pub struct ProcessLifecycleEvent {
    pub timestamp: DateTime<Local>,
    pub kind: LifecycleKind,
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub parent_name: String,
    pub exe_path: String,
    pub lived_ms: Option<u64>,
    pub is_brief: bool,
}

#[derive(Debug, Clone)]
pub struct FocusEvent {
    pub timestamp: DateTime<Local>,
    pub hwnd: isize,
    pub pid: u32,
    pub proc_name: String,
    pub window_title: String,
    pub exe_path: String,
}

#[derive(Debug, Clone)]
pub struct ClipboardEvent {
    pub timestamp: DateTime<Local>,
    pub pid: u32,
    pub proc_name: String,
    pub exe_path: String,
    pub format_kind: String,
    pub inferred: bool,
}

#[cfg(windows)]
mod win_diag {
    use super::query_process_image_path;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::path::Path;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: *mut c_void = (-1isize) as *mut c_void;
    const CF_BITMAP: u32 = 2;
    const CF_DIB: u32 = 8;
    const CF_UNICODETEXT: u32 = 13;
    const CF_HDROP: u32 = 15;

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
        fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> isize;
        fn GetClipboardSequenceNumber() -> u32;
        fn GetClipboardOwner() -> isize;
        fn IsClipboardFormatAvailable(format: u32) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetWindowTextW(hwnd: isize, out_str: *mut u16, max_count: i32) -> i32;
    }

    /// Ultra-fast (~0.2ms) snapshot of all active (pid -> (ppid, exe_name))
    pub fn fast_proc_map() -> HashMap<u32, (u32, String)> {
        let mut out = HashMap::with_capacity(256);
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() || snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut pe = ProcessEntry32W {
                dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
                cnt_usage: 0,
                th32_process_id: 0,
                th32_default_heap_id: 0,
                th32_module_id: 0,
                cnt_threads: 0,
                th32_parent_process_id: 0,
                pc_pri_class_base: 0,
                dw_flags: 0,
                sz_exe_file: [0; 260],
            };
            if Process32FirstW(snap, &mut pe) != 0 {
                loop {
                    let len = pe.sz_exe_file.iter().position(|&c| c == 0).unwrap_or(260);
                    let name = String::from_utf16_lossy(&pe.sz_exe_file[..len]);
                    out.insert(pe.th32_process_id, (pe.th32_parent_process_id, name));
                    if Process32NextW(snap, &mut pe) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        out
    }

    pub fn foreground_window_info() -> Option<(isize, u32, String, String, String)> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd == 0 {
                return None;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 {
                return None;
            }
            let mut buf = vec![0u16; 256];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            let title = if len > 0 {
                String::from_utf16_lossy(&buf[..len as usize])
            } else {
                String::new()
            };
            let exe = query_process_image_path(pid).unwrap_or_else(|| "—".into());
            let pname = Path::new(&exe)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .filter(|s| !s.is_empty() && s != "—")
                .unwrap_or_else(|| format!("PID {}", pid));
            Some((hwnd, pid, pname, title, exe))
        }
    }

    pub fn clipboard_seq() -> u32 {
        unsafe { GetClipboardSequenceNumber() }
    }

    pub fn clipboard_owner_and_format() -> (u32, String, String, String, bool) {
        unsafe {
            let mut inferred = false;
            let mut hwnd = GetClipboardOwner();
            if hwnd == 0 {
                hwnd = GetForegroundWindow();
                inferred = true;
            }
            let mut pid: u32 = 0;
            if hwnd != 0 {
                GetWindowThreadProcessId(hwnd, &mut pid);
            }
            let exe = if pid != 0 {
                query_process_image_path(pid).unwrap_or_else(|| "—".into())
            } else {
                "—".into()
            };
            let pname = Path::new(&exe)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .filter(|s| !s.is_empty() && s != "—")
                .unwrap_or_else(|| {
                    if pid != 0 {
                        format!("PID {}", pid)
                    } else {
                        "Unknown".into()
                    }
                });

            let fmt = if IsClipboardFormatAvailable(CF_HDROP) != 0 {
                "FILES"
            } else if IsClipboardFormatAvailable(CF_UNICODETEXT) != 0 {
                "TEXT"
            } else if IsClipboardFormatAvailable(CF_BITMAP) != 0
                || IsClipboardFormatAvailable(CF_DIB) != 0
            {
                "IMAGE"
            } else {
                "DATA"
            };

            (pid, pname, exe, fmt.to_string(), inferred)
        }
    }
}

#[cfg(not(windows))]
pub fn query_wake_locks() -> WakeLockReport {
    let checked_at = Local::now();
    let mut items = Vec::new();
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = Command::new("pmset").args(["-g", "assertions"]).output() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                let l = line.trim();
                if l.starts_with("pid ") && l.contains("]:") {
                    // Format: pid 123(WindowServer): [0x...] 00:12:34 PreventUserIdleDisplaySleep named: "..."
                    let source = l
                        .split("]:")
                        .next()
                        .unwrap_or(l)
                        .trim()
                        .to_string();
                    let rest = l.split("]:").nth(1).unwrap_or("").trim();
                    let kind = rest
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("Assertion")
                        .to_string();
                    let reason = rest
                        .split("named:")
                        .nth(1)
                        .unwrap_or(rest)
                        .trim()
                        .trim_matches('"')
                        .to_string();
                    let pid_val = source
                        .strip_prefix("pid ")
                        .and_then(|s| s.split('(').next())
                        .and_then(|s| s.trim().parse::<u32>().ok());
                    let exe_name = source
                        .split('(')
                        .nth(1)
                        .and_then(|s| s.split(')').next())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    items.push(WakeLockItem {
                        category: "PMSET".into(),
                        kind,
                        source,
                        reason,
                        pid: pid_val,
                        exe_name,
                    });
                }
            }
        }
    }
    WakeLockReport {
        checked_at,
        requires_admin: false,
        items,
        raw_note: None,
    }
}

#[cfg(not(windows))]
mod win_diag {
    use std::collections::HashMap;
    use std::process::Command;

    pub fn fast_proc_map() -> HashMap<u32, (u32, String)> {
        let mut map = HashMap::with_capacity(256);
        if let Ok(out) = Command::new("ps")
            .args(["-ax", "-o", "pid=,ppid=,comm="])
            .output()
        {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let mut parts = line.split_whitespace();
                let Some(p_s) = parts.next() else { continue };
                let Some(pp_s) = parts.next() else { continue };
                let Some(comm) = parts.next() else { continue };
                if let (Ok(pid), Ok(ppid)) = (p_s.parse::<u32>(), pp_s.parse::<u32>()) {
                    let name = std::path::Path::new(comm)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| comm.to_string());
                    map.insert(pid, (ppid, name));
                }
            }
        }
        map
    }

    pub fn foreground_window_info() -> Option<(isize, u32, String, String, String)> {
        #[cfg(target_os = "macos")]
        {
            if let Ok(out) = Command::new("lsappinfo")
                .args(["info", "-only", "name", "-only", "pid", "front"])
                .output()
            {
                let text = String::from_utf8_lossy(&out.stdout);
                let mut name = String::new();
                let mut pid = 0u32;
                for line in text.lines() {
                    let l = line.trim();
                    if let Some(rest) = l.strip_prefix("\"LSDisplayName\"=") {
                        name = rest.trim_matches('"').to_string();
                    } else if let Some(rest) = l.strip_prefix("\"pid\"=") {
                        pid = rest.trim().parse::<u32>().unwrap_or(0);
                    }
                }
                if pid > 0 && !name.is_empty() {
                    return Some((pid as isize, pid, name.clone(), name, String::new()));
                }
            }
        }
        None
    }

    pub fn clipboard_seq() -> u32 {
        0
    }

    pub fn clipboard_owner_and_format() -> (u32, String, String, String, bool) {
        (0, "Unknown".into(), String::new(), "DATA".into(), false)
    }
}

// ---------------------------------------------------------------------------
// Native Windows Startup Registry & StartupApproved Toggle (advapi32.dll)
// ---------------------------------------------------------------------------
#[cfg(windows)]
mod win_startup {
    use std::ffi::c_void;

    // Sign-extended 32-bit predefined HKEY handles on Win64
    pub const HKEY_CURRENT_USER: isize = (-2147483647i32) as isize;
    pub const HKEY_LOCAL_MACHINE: isize = (-2147483646i32) as isize;

    const KEY_READ: u32 = 0x20019;
    const KEY_SET_VALUE: u32 = 0x0002;
    const REG_SZ: u32 = 1;
    const REG_EXPAND_SZ: u32 = 2;
    const REG_BINARY: u32 = 3;
    const ERROR_SUCCESS: u32 = 0;
    const ERROR_ACCESS_DENIED: u32 = 5;
    const ERROR_NO_MORE_ITEMS: u32 = 259;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            hkey: isize,
            subkey: *const u16,
            options: u32,
            sam: u32,
            out_key: *mut isize,
        ) -> u32;
        fn RegCreateKeyExW(
            hkey: isize,
            subkey: *const u16,
            reserved: u32,
            class: *const u16,
            options: u32,
            sam: u32,
            sec_attr: *const c_void,
            out_key: *mut isize,
            disposition: *mut u32,
        ) -> u32;
        fn RegEnumValueW(
            hkey: isize,
            index: u32,
            value_name: *mut u16,
            value_name_len: *mut u32,
            reserved: *mut u32,
            val_type: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> u32;
        fn RegQueryValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: *mut u32,
            val_type: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> u32;
        fn RegSetValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: u32,
            val_type: u32,
            data: *const u8,
            data_len: u32,
        ) -> u32;
        fn RegCloseKey(hkey: isize) -> u32;
    }

    fn utf16_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn read_bios_post_ms() -> Option<u64> {
        let sub_w = utf16_z(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power");
        let val_w = utf16_z("FwPOSTTime");
        let mut hkey: isize = 0;
        let rc = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let mut ty: u32 = 0;
        let mut v: u32 = 0;
        let mut len: u32 = 4;
        let qrc = unsafe {
            RegQueryValueExW(
                hkey,
                val_w.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                (&mut v as *mut u32).cast::<u8>(),
                &mut len,
            )
        };
        unsafe {
            RegCloseKey(hkey);
        }
        if qrc == ERROR_SUCCESS && len >= 4 && v > 0 && v < 600_000 {
            Some(v as u64)
        } else {
            None
        }
    }

    pub fn enum_run_key(root: isize, subkey: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let sub_w = utf16_z(subkey);
        let mut hk: isize = 0;
        let rc = unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut hk) };
        if rc != ERROR_SUCCESS {
            return out;
        }
        let mut idx: u32 = 0;
        loop {
            let mut name_buf = vec![0u16; 512];
            let mut name_len = name_buf.len() as u32;
            let mut data_buf = vec![0u8; 4096];
            let mut data_len = data_buf.len() as u32;
            let mut vtype: u32 = 0;
            let erc = unsafe {
                RegEnumValueW(
                    hk,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    &mut vtype,
                    data_buf.as_mut_ptr(),
                    &mut data_len,
                )
            };
            if erc == ERROR_NO_MORE_ITEMS || erc != ERROR_SUCCESS {
                break;
            }
            if (vtype == REG_SZ || vtype == REG_EXPAND_SZ) && name_len > 0 && data_len >= 2 {
                let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                let u16_count = (data_len as usize) / 2;
                let mut u16s = Vec::with_capacity(u16_count);
                for c in data_buf[..(u16_count * 2)].chunks_exact(2) {
                    u16s.push(u16::from_le_bytes([c[0], c[1]]));
                }
                let trim_len = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
                let cmd = String::from_utf16_lossy(&u16s[..trim_len]).trim().to_string();
                if !name.is_empty() && !cmd.is_empty() {
                    out.push((name, cmd));
                }
            }
            idx += 1;
        }
        unsafe {
            RegCloseKey(hk);
        }
        out
    }

    fn approved_location(source: &str) -> Option<(isize, &'static str)> {
        match source {
            "USER REG" => Some((
                HKEY_CURRENT_USER,
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
            )),
            "SYSTEM REG" => Some((
                HKEY_LOCAL_MACHINE,
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
            )),
            "STARTUP DIR" => Some((
                HKEY_CURRENT_USER,
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder",
            )),
            _ => None,
        }
    }

    pub fn is_entry_enabled(name: &str, source: &str) -> bool {
        let Some((root, subkey)) = approved_location(source) else {
            return true;
        };
        let sub_w = utf16_z(subkey);
        let mut hk: isize = 0;
        let rc = unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut hk) };
        if rc != ERROR_SUCCESS {
            return true;
        }
        let val_w = utf16_z(name);
        let mut data = [0u8; 32];
        let mut data_len = data.len() as u32;
        let mut vtype: u32 = 0;
        let qrc = unsafe {
            RegQueryValueExW(
                hk,
                val_w.as_ptr(),
                std::ptr::null_mut(),
                &mut vtype,
                data.as_mut_ptr(),
                &mut data_len,
            )
        };
        unsafe {
            RegCloseKey(hk);
        }
        if qrc == ERROR_SUCCESS && vtype == REG_BINARY && data_len >= 1 {
            // Official Windows Task Manager convention: odd first byte (e.g. 0x03) = disabled, even (0x02/0x00) = enabled
            (data[0] & 1) == 0
        } else {
            true
        }
    }

    pub fn set_entry_enabled(name: &str, source: &str, enabled: bool) -> Result<(), String> {
        let Some((root, subkey)) = approved_location(source) else {
            return Err("未対応の登録元です".into());
        };
        let sub_w = utf16_z(subkey);
        let mut hk: isize = 0;
        let mut disp: u32 = 0;
        let rc = unsafe {
            RegCreateKeyExW(
                root,
                sub_w.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hk,
                &mut disp,
            )
        };
        if rc == ERROR_ACCESS_DENIED {
            return Err("システム項目を変更するには管理者権限で実行してください".into());
        }
        if rc != ERROR_SUCCESS {
            return Err(format!("レジストリを開けませんでした (code {})", rc));
        }

        let val_w = utf16_z(name);
        let mut bytes = [0u8; 12];
        bytes[0] = if enabled { 0x02 } else { 0x03 };
        let src = unsafe {
            RegSetValueExW(
                hk,
                val_w.as_ptr(),
                0,
                REG_BINARY,
                bytes.as_ptr(),
                bytes.len() as u32,
            )
        };
        unsafe {
            RegCloseKey(hk);
        }
        if src == ERROR_ACCESS_DENIED {
            Err("システム項目を変更するには管理者権限で実行してください".into())
        } else if src != ERROR_SUCCESS {
            Err(format!("状態の変更に失敗しました (code {})", src))
        } else {
            Ok(())
        }
    }
}

pub fn set_startup_enabled(name: &str, source: &str, enabled: bool) -> Result<(), String> {
    win_startup::set_entry_enabled(name, source, enabled)
}

#[cfg(not(windows))]
mod win_startup {
    pub fn set_entry_enabled(_name: &str, _source: &str, _enabled: bool) -> Result<(), String> {
        Err("macOS の LaunchAgents 有効/無効切替は「システム設定 → ログイン項目」または launchctl から操作してください".into())
    }
}

pub fn apply_boot_delays_to_startup(
    entries: &mut [StartupEntry],
    delays: &HashMap<String, u64>,
) {
    if delays.is_empty() {
        return;
    }
    for ent in entries.iter_mut() {
        let name_low = ent.name.to_lowercase();
        if let Some(&ms) = delays.get(&name_low) {
            ent.delay_ms = Some(ms);
            continue;
        }
        // Extract exe basename from command string (e.g. `"C:\...\Discord.exe" --arg`)
        let cmd_clean = ent.command.trim().trim_start_matches('"');
        let exe_part = cmd_clean
            .split('"')
            .next()
            .unwrap_or(cmd_clean)
            .split_whitespace()
            .next()
            .unwrap_or("");
        let exe_base = std::path::Path::new(exe_part)
            .file_name()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !exe_base.is_empty() {
            if let Some(&ms) = delays.get(&exe_base) {
                ent.delay_ms = Some(ms);
                continue;
            }
            let stem = exe_base.strip_suffix(".exe").unwrap_or(&exe_base);
            if let Some(&ms) = delays.get(stem) {
                ent.delay_ms = Some(ms);
            }
        }
    }
}

pub fn collect_boot_diagnostics() -> BootDiagnosticsInfo {
    let mut info = BootDiagnosticsInfo {
        boot_unix_secs: System::boot_time(),
        ..Default::default()
    };

    #[cfg(windows)]
    {
        info.bios_post_ms = win_startup::read_bios_post_ms();
        let ps = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'SilentlyContinue'
$b100 = Get-WinEvent -FilterHashtable @{LogName='Microsoft-Windows-Diagnostics-Performance/Operational'; Id=100} -MaxEvents 1
if ($b100) {
  $x = [xml]$b100.ToXml()
  $m = @{}
  foreach ($d in $x.Event.EventData.Data) { $m[$d.Name] = $d.'#text' }
  Write-Output "BOOT100|$($m['BootTime'])|$($m['MainPathBootTime'])|$($m['BootPostBootTime'])"
}
$b101 = Get-WinEvent -FilterHashtable @{LogName='Microsoft-Windows-Diagnostics-Performance/Operational'; Id=101} -MaxEvents 40
foreach ($ev in $b101) {
  $x = [xml]$ev.ToXml()
  $m = @{}
  foreach ($d in $x.Event.EventData.Data) { $m[$d.Name] = $d.'#text' }
  $n = ($m['Name'] -replace '[\r\n|]',' ').Trim()
  $fn = ($m['FriendlyName'] -replace '[\r\n|]',' ').Trim()
  $tt = $m['TotalTime']
  if ($tt -and ($n -or $fn)) { Write-Output "BOOT101|$n|$fn|$tt" }
}
"#;
        if let Ok(out) = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", ps])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                let parts: Vec<&str> = line.split('|').collect();
                match parts.first().copied() {
                    Some("BOOT100") if parts.len() >= 4 => {
                        info.total_boot_ms = parts[1].trim().parse::<u64>().ok();
                        info.main_path_ms = parts[2].trim().parse::<u64>().ok();
                        info.post_boot_ms = parts[3].trim().parse::<u64>().ok();
                    }
                    Some("BOOT101") if parts.len() >= 4 => {
                        if let Ok(ms) = parts[3].trim().parse::<u64>() {
                            let n = parts[1].trim().to_lowercase();
                            let fn_low = parts[2].trim().to_lowercase();
                            if !n.is_empty() {
                                info.app_delays_ms.entry(n.clone()).or_insert(ms);
                                if let Some(stem) = n.strip_suffix(".exe") {
                                    info.app_delays_ms.entry(stem.to_string()).or_insert(ms);
                                }
                            }
                            if !fn_low.is_empty() {
                                info.app_delays_ms.entry(fn_low).or_insert(ms);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    info
}

pub fn is_process_elevated() -> bool {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        const TOKEN_QUERY: u32 = 0x0008;
        const TOKEN_ELEVATION_CLASS: u32 = 20;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> *mut c_void;
            fn CloseHandle(h: *mut c_void) -> i32;
        }
        #[link(name = "advapi32")]
        extern "system" {
            fn OpenProcessToken(proc_h: *mut c_void, access: u32, tok: *mut *mut c_void) -> i32;
            fn GetTokenInformation(
                tok: *mut c_void,
                class: u32,
                info: *mut c_void,
                len: u32,
                ret_len: *mut u32,
            ) -> i32;
        }
        unsafe {
            let mut tok: *mut c_void = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 || tok.is_null() {
                return false;
            }
            let mut elev: u32 = 0;
            let mut ret: u32 = 0;
            let ok = GetTokenInformation(
                tok,
                TOKEN_ELEVATION_CLASS,
                (&mut elev as *mut u32).cast::<c_void>(),
                4,
                &mut ret,
            );
            CloseHandle(tok);
            ok != 0 && elev != 0
        }
    }
    #[cfg(not(windows))]
    {
        true
    }
}

pub fn refresh_startup_entries() -> Vec<StartupEntry> {
    collect_startup_entries()
}

pub fn run_new_task(cmd_line: &str) -> Result<(), String> {
    let trimmed = cmd_line.trim();
    if trimmed.is_empty() {
        return Err("コマンドを入力してください".into());
    }
    #[cfg(windows)]
    {
        Command::new("cmd.exe")
            .args(["/C", "start", "", trimmed])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("起動エラー: {}", e))?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("sh")
            .args(["-c", &format!("{} >/dev/null 2>&1 &", trimmed)])
            .spawn()
            .map_err(|e| format!("起動エラー: {}", e))?;
        return Ok(());
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Command::new("sh")
            .args(["-c", trimmed])
            .spawn()
            .map_err(|e| format!("起動エラー: {}", e))?;
        Ok(())
    }
}

pub fn query_process_extra(pid: u32) -> ProcessExtraDetails {
    win_proc::query_extra_details(pid)
}

pub fn set_process_priority(pid: u32, prio: ProcessPriority) -> Result<(), String> {
    win_proc::set_priority(pid, prio)
}

pub fn set_process_affinity(pid: u32, mask: usize) -> Result<(), String> {
    win_proc::set_affinity(pid, mask)
}

pub fn suspend_process(pid: u32) -> Result<(), String> {
    win_proc::suspend_process(pid)
}

pub fn resume_process(pid: u32) -> Result<(), String> {
    win_proc::resume_process(pid)
}

pub fn open_file_location(exe_path: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let cleaned = extract_exe_from_command(exe_path);
        if cleaned.is_empty() || cleaned == "—" {
            return Err("実行パスを取得できませんでした（権限不足）".into());
        }

        let normalized = normalize_win_path(&cleaned);
        let path = std::path::Path::new(&normalized);

        if path.is_dir() {
            Command::new("explorer.exe")
                .raw_arg(format!("\"{}\"", normalized))
                .spawn()
                .map_err(|e| format!("エクスプローラー起動失敗: {}", e))?;
            return Ok(());
        }

        if path.exists() {
            // Windows explorer.exe requires unquoted /select, followed by quoted path (raw_arg!)
            Command::new("explorer.exe")
                .raw_arg(format!("/select,\"{}\"", normalized))
                .spawn()
                .map_err(|e| format!("エクスプローラー起動失敗: {}", e))?;
            return Ok(());
        }

        if let Some(parent) = path.parent() {
            if parent.exists() {
                let pstr = normalize_win_path(&parent.display().to_string());
                Command::new("explorer.exe")
                    .raw_arg(format!("\"{}\"", pstr))
                    .spawn()
                    .map_err(|e| format!("エクスプローラー起動失敗: {}", e))?;
                return Ok(());
            }
        }

        Err(format!("ファイルが見つかりません: {}", normalized))
    }

    #[cfg(target_os = "macos")]
    {
        let cleaned = exe_path.trim().trim_matches('"');
        if cleaned.is_empty() || cleaned == "—" {
            return Err("実行パスを取得できませんでした".into());
        }
        let path = std::path::Path::new(cleaned);
        if path.exists() {
            Command::new("open")
                .args(["-R", cleaned])
                .spawn()
                .map_err(|e| format!("Finder 起動失敗: {}", e))?;
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            if parent.exists() {
                Command::new("open")
                    .arg(parent)
                    .spawn()
                    .map_err(|e| format!("Finder 起動失敗: {}", e))?;
                return Ok(());
            }
        }
        Err(format!("ファイルが見つかりません: {}", cleaned))
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err(format!("未対応の OS です: {}", exe_path))
    }
}

fn normalize_win_path(raw: &str) -> String {
    let s = raw.trim().trim_matches('"');
    #[cfg(windows)]
    {
        let s = s.strip_prefix(r"\\?\").unwrap_or(s);
        return s.replace('/', r"\");
    }
    #[cfg(not(windows))]
    {
        s.to_string()
    }
}

#[allow(dead_code)]
fn expand_env_vars(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '%') {
                let end = i + 1 + rel_end;
                let var_name: String = chars[i + 1..end].iter().collect();
                if !var_name.is_empty() {
                    if let Ok(val) = std::env::var(&var_name) {
                        out.push_str(&val);
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

pub fn extract_exe_from_command(cmd: &str) -> String {
    let t = cmd.trim();
    if t.is_empty() || t == "—" {
        return String::new();
    }

    // 1. Direct path check (handles unquoted paths with spaces like `C:\Program Files\...\app.exe`)
    let whole_expanded = normalize_win_path(&expand_env_vars(t));
    if std::path::Path::new(&whole_expanded).exists() {
        return whole_expanded;
    }

    // 2. Quoted executable at the start of a command line: `"C:\Program Files\app.exe" --arg`
    if let Some(rest) = t.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return normalize_win_path(&expand_env_vars(&rest[..end]));
        }
    }

    // 3. Unquoted command with spaces + arguments: scan for executable extensions followed by whitespace/EOF
    let expanded = expand_env_vars(t);
    let lower = expanded.to_lowercase();
    for ext in [".exe", ".lnk", ".bat", ".cmd", ".com", ".msc", ".vbs", ".ps1"] {
        let mut search_from = 0;
        while let Some(pos) = lower[search_from..].find(ext) {
            let end_idx = search_from + pos + ext.len();
            let boundary_ok = end_idx == expanded.len()
                || expanded[end_idx..]
                    .chars()
                    .next()
                    .map(|c| c.is_whitespace() || c == '"' || c == ',')
                    .unwrap_or(true);
            if boundary_ok {
                let cand = normalize_win_path(&expanded[..end_idx]);
                if std::path::Path::new(&cand).exists() {
                    return cand;
                }
            }
            search_from = end_idx;
        }
    }

    // 4. Fallback: first whitespace-delimited token
    normalize_win_path(expanded.split_whitespace().next().unwrap_or(""))
}

// ---------------------------------------------------------------------------
// Data Models
// ---------------------------------------------------------------------------
#[derive(Debug, Clone, Serialize)]
pub struct ProcessEntry {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub name: String,
    pub cpu_pct: f32,
    pub gpu_pct: f32,
    pub gpu_mem_mb: f64,
    pub memory_mb: f64,
    pub virtual_mb: f64,
    pub disk_read_kbs: f64,
    pub disk_write_kbs: f64,
    pub status: String,
    pub run_secs: u64,
    pub exe_path: String,
    pub cmdline: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiskVolumeInfo {
    pub mount: String,
    pub fs: String,
    pub total_gb: f64,
    pub used_gb: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct NetAdapterInfo {
    pub name: String,
    pub rx_kbs: f64,
    pub tx_kbs: f64,
    pub total_rx_mb: f64,
    pub total_tx_mb: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct GpuMetrics {
    pub name: String,
    pub util_pct: f32,
    pub mem_ctrl_pct: Option<f32>,
    pub vram_used_mb: f64,
    pub vram_total_mb: f64,
    pub temp_c: Option<f32>,
    pub fan_pct: Option<f32>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub clock_core_mhz: Option<u32>,
    pub clock_mem_mhz: Option<u32>,
    pub driver_version: Option<String>,
    pub pcie_gen: Option<u8>,
    pub pcie_width: Option<u8>,
    pub engine_3d_pct: f32,
    pub engine_copy_pct: f32,
    pub engine_decode_pct: f32,
    pub engine_encode_pct: f32,
    pub live_telemetry: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct SystemHistoryPoint {
    pub seq: u64,
    pub cpu_pct: f32,
    pub ram_pct: f32,
    pub disk_read_kbs: f64,
    pub disk_write_kbs: f64,
    pub net_rx_kbs: f64,
    pub net_tx_kbs: f64,
    pub gpu_pct: f32,
    pub gpu_vram_pct: f32,
    pub total_watts: f32,
    pub gpu_temp_c: f32,
    pub cpu_temp_c: f32,
}

impl SystemHistoryPoint {
    pub fn disk_total_kbs(&self) -> f64 {
        self.disk_read_kbs + self.disk_write_kbs
    }
    pub fn net_total_kbs(&self) -> f64 {
        self.net_rx_kbs + self.net_tx_kbs
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SocketBrief {
    pub proto: String,
    pub local: String,
    pub remote: String,
    pub state: String,
    pub pid: u32,
    pub proc_name: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BootDiagnosticsInfo {
    pub bios_post_ms: Option<u64>,
    pub total_boot_ms: Option<u64>,
    pub main_path_ms: Option<u64>,
    pub post_boot_ms: Option<u64>,
    pub boot_unix_secs: u64,
    pub app_delays_ms: HashMap<String, u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StartupEntry {
    pub name: String,
    pub source: String,
    pub command: String,
    pub enabled: bool,
    pub delay_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AlertEvent {
    pub timestamp: DateTime<Local>,
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MonitorSnapshot {
    pub updated_at: DateTime<Local>,
    pub host_name: String,
    pub os_name: String,
    pub detected_model: String,
    pub cpu_brand: String,
    pub cpu_freq_mhz: u64,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub uptime_secs: u64,

    pub cpu_total_pct: f32,
    pub cpu_per_core: Vec<f32>,

    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub swap_used_gb: f64,
    pub swap_total_gb: f64,

    pub disk_read_kbs: f64,
    pub disk_write_kbs: f64,
    pub net_rx_kbs: f64,
    pub net_tx_kbs: f64,

    pub gpu: GpuMetrics,
    pub thermal_power: ThermalPowerMetrics,
    pub disks: Vec<DiskVolumeInfo>,
    pub networks: Vec<NetAdapterInfo>,
    pub processes: Vec<ProcessEntry>,
    pub sockets: Vec<SocketBrief>,
}

pub struct MonitorShared {
    pub snapshot: Option<Arc<MonitorSnapshot>>,
    pub history: Arc<VecDeque<SystemHistoryPoint>>,
    pub spike_frames: Arc<VecDeque<SpikeFrame>>,
    pub lifecycle_events: VecDeque<ProcessLifecycleEvent>,
    pub focus_events: VecDeque<FocusEvent>,
    pub clipboard_events: VecDeque<ClipboardEvent>,
    pub core_history: Arc<Vec<VecDeque<f32>>>,
    pub proc_history: HashMap<u32, VecDeque<(f32, f64, f32)>>,
    pub suspended_pids: HashMap<u32, bool>,
    pub alerts: VecDeque<AlertEvent>,
    pub startup_entries: Vec<StartupEntry>,
    pub boot_diag: BootDiagnosticsInfo,
    pub refresh_interval: Option<Duration>,
    pub force_refresh: bool,
    pub cpu_alert_pct: f32,
    pub ram_alert_pct: f32,
    pub ui_diag_active: bool,
    pub ui_sockets_active: bool,
    pub ui_minimized: bool,
}

impl MonitorShared {
    pub fn push_alert(&mut self, kind: impl Into<String>, message: impl Into<String>) {
        self.alerts.push_front(AlertEvent {
            timestamp: Local::now(),
            kind: kind.into(),
            message: message.into(),
        });
        while self.alerts.len() > 100 {
            self.alerts.pop_back();
        }
    }
}

pub fn spawn_monitor_worker(
    repaint_ctx: egui::Context,
    gl_renderer: Option<String>,
    initial_interval: Option<Duration>,
    cpu_alert_pct: f32,
    ram_alert_pct: f32,
) -> Arc<Mutex<MonitorShared>> {
    let shared = Arc::new(Mutex::new(MonitorShared {
        snapshot: None,
        history: Arc::new(VecDeque::with_capacity(MAX_HISTORY + 1)),
        spike_frames: Arc::new(VecDeque::with_capacity(MAX_HISTORY + 1)),
        lifecycle_events: VecDeque::with_capacity(180),
        focus_events: VecDeque::with_capacity(150),
        clipboard_events: VecDeque::with_capacity(100),
        core_history: Arc::new(Vec::new()),
        proc_history: HashMap::new(),
        suspended_pids: HashMap::new(),
        alerts: VecDeque::new(),
        startup_entries: Vec::new(),
        boot_diag: BootDiagnosticsInfo::default(),
        refresh_interval: initial_interval,
        force_refresh: true,
        cpu_alert_pct,
        ram_alert_pct,
        ui_diag_active: false,
        ui_sockets_active: false,
        ui_minimized: false,
    }));

    // One-shot async boot diagnostics & startup latency collector (zero UI blocking)
    {
        let boot_shared = shared.clone();
        let boot_ctx = repaint_ctx.clone();
        thread::spawn(move || {
            let diag = collect_boot_diagnostics();
            if let Ok(mut st) = boot_shared.lock() {
                apply_boot_delays_to_startup(&mut st.startup_entries, &diag.app_delays_ms);
                st.boot_diag = diag;
            }
            boot_ctx.request_repaint();
        });
    }

    // Lightweight 300ms diagnostics watcher (Spawn/Exit brief flashes, Focus History, Clipboard Watch)
    {
        let diag_shared = shared.clone();
        let diag_ctx = repaint_ctx.clone();
        thread::spawn(move || {
            let mut known: HashMap<u32, (u32, String, String, Instant)> = HashMap::new();
            for (pid, (ppid, name)) in win_diag::fast_proc_map() {
                known.insert(pid, (ppid, name, String::new(), Instant::now() - Duration::from_secs(60)));
            }
            let mut last_fg_hwnd: isize = 0;
            let mut last_clip_seq: u32 = win_diag::clipboard_seq();

            loop {
                thread::sleep(Duration::from_millis(300));
                let mut should_repaint = false;

                // 1. Fast Process Lifecycle (catches brief flashes like 250ms cmd.exe!)
                let cur = win_diag::fast_proc_map();
                let mut new_events: Vec<ProcessLifecycleEvent> = Vec::new();

                for (&pid, (ppid, name)) in &cur {
                    if !known.contains_key(&pid) {
                        let exe = query_process_image_path(pid).unwrap_or_else(|| "—".into());
                        let parent_name = cur
                            .get(ppid)
                            .map(|x| x.1.clone())
                            .or_else(|| known.get(ppid).map(|x| x.1.clone()))
                            .unwrap_or_else(|| format!("PID {}", ppid));
                        known.insert(pid, (*ppid, name.clone(), exe.clone(), Instant::now()));
                        new_events.push(ProcessLifecycleEvent {
                            timestamp: Local::now(),
                            kind: LifecycleKind::Spawn,
                            pid,
                            ppid: *ppid,
                            name: name.clone(),
                            parent_name,
                            exe_path: exe,
                            lived_ms: None,
                            is_brief: false,
                        });
                    }
                }

                let exited: Vec<u32> = known
                    .keys()
                    .copied()
                    .filter(|pid| !cur.contains_key(pid))
                    .collect();
                for pid in exited {
                    if let Some((ppid, name, exe, born)) = known.remove(&pid) {
                        let lived = born.elapsed().as_millis() as u64;
                        let is_brief = lived < 5_000;
                        let parent_name = cur
                            .get(&ppid)
                            .map(|x| x.1.clone())
                            .unwrap_or_else(|| format!("PID {}", ppid));
                        new_events.push(ProcessLifecycleEvent {
                            timestamp: Local::now(),
                            kind: LifecycleKind::Exit,
                            pid,
                            ppid,
                            name,
                            parent_name,
                            exe_path: exe,
                            lived_ms: Some(lived),
                            is_brief,
                        });
                    }
                }

                // 2. Foreground Focus History
                let mut new_focus: Option<FocusEvent> = None;
                if let Some((hwnd, pid, pname, title, exe)) = win_diag::foreground_window_info() {
                    if hwnd != last_fg_hwnd {
                        last_fg_hwnd = hwnd;
                        new_focus = Some(FocusEvent {
                            timestamp: Local::now(),
                            hwnd,
                            pid,
                            proc_name: pname,
                            window_title: title,
                            exe_path: exe,
                        });
                    }
                }

                // 3. Clipboard Change Watch
                let mut new_clip: Option<ClipboardEvent> = None;
                let seq = win_diag::clipboard_seq();
                if seq != last_clip_seq {
                    last_clip_seq = seq;
                    let (pid, pname, exe, fmt, inferred) = win_diag::clipboard_owner_and_format();
                    new_clip = Some(ClipboardEvent {
                        timestamp: Local::now(),
                        pid,
                        proc_name: pname,
                        exe_path: exe,
                        format_kind: fmt,
                        inferred,
                    });
                }

                if !new_events.is_empty() || new_focus.is_some() || new_clip.is_some() {
                    if let Ok(mut st) = diag_shared.lock() {
                        for ev in new_events {
                            st.lifecycle_events.push_front(ev);
                            while st.lifecycle_events.len() > 200 {
                                st.lifecycle_events.pop_back();
                            }
                        }
                        if let Some(fe) = new_focus {
                            st.focus_events.push_front(fe);
                            while st.focus_events.len() > 150 {
                                st.focus_events.pop_back();
                            }
                        }
                        if let Some(ce) = new_clip {
                            st.clipboard_events.push_front(ce);
                            while st.clipboard_events.len() > 100 {
                                st.clipboard_events.pop_back();
                            }
                        }
                        should_repaint = st.ui_diag_active && !st.ui_minimized;
                    }
                }

                if should_repaint {
                    diag_ctx.request_repaint();
                }
            }
        });
    }

    let worker_shared = shared.clone();
    thread::spawn(move || {
        let proc_refresh = ProcessRefreshKind::new()
            .with_cpu()
            .with_memory()
            .with_disk_usage()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet);
        let mut sys = System::new_with_specifics(
            RefreshKind::new()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything())
                .with_processes(proc_refresh),
        );
        let mut disks = Disks::new_with_refreshed_list();
        let mut networks = Networks::new_with_refreshed_list();
        let fallback_gpu_name = gl_renderer.unwrap_or_else(|| "Integrated / OpenGL GPU".into());
        let host_name = System::host_name().unwrap_or_else(|| "HOST".into());
        let os_name = System::long_os_version()
            .or_else(System::name)
            .unwrap_or_else(|| "Windows".into());
        let detected_model = detect_machine_profile().model_label.clone();

        let mut startup = collect_startup_entries();
        if let Ok(mut st) = worker_shared.lock() {
            apply_boot_delays_to_startup(&mut startup, &st.boot_diag.app_delays_ms);
            st.startup_entries = startup;
        }

        thread::sleep(Duration::from_millis(200));

        let mut frame_seq: u64 = 0;
        let mut last_tick = Instant::now();
        let mut last_gpu_poll = Instant::now() - Duration::from_secs(10);
        let mut last_sock_poll = Instant::now() - Duration::from_secs(10);
        let mut last_disk_list_poll = Instant::now();
        let mut last_alert_at = Instant::now() - Duration::from_secs(30);
        let mut pdh_gpu = PdhGpuCollector::new();
        let ext_sensors: Arc<Mutex<ExternalSensorDump>> =
            Arc::new(Mutex::new(ExternalSensorDump::default()));
        {
            let ext_clone = ext_sensors.clone();
            let shared_min = worker_shared.clone();
            thread::spawn(move || loop {
                let minimized = shared_min.lock().map(|s| s.ui_minimized).unwrap_or(false);
                if minimized {
                    thread::sleep(Duration::from_secs(4));
                    continue;
                }
                let dump = query_external_sensors();
                let lhm = dump.lhm_connected;
                if let Ok(mut guard) = ext_clone.lock() {
                    *guard = dump;
                }
                // Adaptive cadence: 6s when LHM live sensors are active, 18s for slow WMI/SMART fallback
                thread::sleep(Duration::from_secs(if lhm { 6 } else { 18 }));
            });
        }
        let mut session_wh: f64 = 0.0;
        let mut cached_gpu = GpuMetrics {
            name: fallback_gpu_name,
            util_pct: 0.0,
            mem_ctrl_pct: None,
            vram_used_mb: 0.0,
            vram_total_mb: 0.0,
            temp_c: None,
            fan_pct: None,
            power_w: None,
            power_limit_w: None,
            clock_core_mhz: None,
            clock_mem_mhz: None,
            driver_version: None,
            pcie_gen: None,
            pcie_width: None,
            engine_3d_pct: 0.0,
            engine_copy_pct: 0.0,
            engine_decode_pct: 0.0,
            engine_encode_pct: 0.0,
            live_telemetry: false,
        };
        let mut cached_sockets: Vec<SocketBrief> = Vec::new();
        let mut nvidia_available = true;

        loop {
            let (interval_opt, forced, cpu_thr, ram_thr, sock_active, minimized) = {
                let mut st = worker_shared.lock().unwrap();
                let f = st.force_refresh;
                st.force_refresh = false;
                (
                    st.refresh_interval,
                    f,
                    st.cpu_alert_pct,
                    st.ram_alert_pct,
                    st.ui_sockets_active,
                    st.ui_minimized,
                )
            };

            let effective_interval = interval_opt.map(|iv| {
                if minimized {
                    iv.max(Duration::from_secs(3))
                } else {
                    iv
                }
            });
            let should_sample = forced
                || effective_interval
                    .map(|iv| last_tick.elapsed() >= iv)
                    .unwrap_or(false);

            if !should_sample {
                thread::sleep(Duration::from_millis(if minimized { 250 } else { 100 }));
                continue;
            }

            let dt_secs = last_tick.elapsed().as_secs_f64().max(0.25);
            last_tick = Instant::now();

            sys.refresh_cpu_all();
            sys.refresh_memory();
            sys.refresh_processes_specifics(ProcessesToUpdate::All, true, proc_refresh);
            networks.refresh();
            if last_disk_list_poll.elapsed() >= Duration::from_secs(10) || forced {
                last_disk_list_poll = Instant::now();
                disks.refresh_list();
            } else {
                disks.refresh();
            }

            let cpus = sys.cpus();
            let logical_cores = cpus.len().max(1);
            let physical_cores = sys.physical_core_count().unwrap_or(logical_cores);
            let cpu_brand = cpus
                .first()
                .map(|c| c.brand().trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "CPU".into());
            let cpu_freq_mhz = cpus.first().map(|c| c.frequency()).unwrap_or(0);
            let cpu_per_core: Vec<f32> = cpus.iter().map(|c| c.cpu_usage().clamp(0.0, 100.0)).collect();
            let cpu_total_pct = sys.global_cpu_usage().clamp(0.0, 100.0);

            let ram_total_gb = sys.total_memory() as f64 / 1_073_741_824.0;
            let ram_used_gb = sys.used_memory() as f64 / 1_073_741_824.0;
            let swap_total_gb = sys.total_swap() as f64 / 1_073_741_824.0;
            let swap_used_gb = sys.used_swap() as f64 / 1_073_741_824.0;

            let pdh_sample = pdh_gpu.as_mut().map(|c| c.sample()).unwrap_or_default();

            let mut total_disk_read_kbs = 0.0_f64;
            let mut total_disk_write_kbs = 0.0_f64;

            let mut pid_name_map: HashMap<u32, String> = HashMap::new();
            let mut processes: Vec<ProcessEntry> = Vec::with_capacity(sys.processes().len());

            for (pid, proc_) in sys.processes() {
                let pid_u32 = pid.as_u32();
                let name = proc_.name().to_string_lossy().to_string();
                pid_name_map.insert(pid_u32, name.clone());

                let cpu_pct = (proc_.cpu_usage() / logical_cores as f32).clamp(0.0, 100.0);
                let gpu_pct = pdh_sample.per_pid_gpu_pct.get(&pid_u32).copied().unwrap_or(0.0);
                let gpu_mem_mb = pdh_sample.per_pid_vram_mb.get(&pid_u32).copied().unwrap_or(0.0);
                let memory_mb = proc_.memory() as f64 / 1_048_576.0;
                let virtual_mb = proc_.virtual_memory() as f64 / 1_048_576.0;
                let du = proc_.disk_usage();
                let rd_kbs = (du.read_bytes as f64 / 1024.0) / dt_secs;
                let wr_kbs = (du.written_bytes as f64 / 1024.0) / dt_secs;
                total_disk_read_kbs += rd_kbs;
                total_disk_write_kbs += wr_kbs;

                let exe_path = proc_
                    .exe()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "—".into());
                let cmdline = proc_
                    .cmd()
                    .iter()
                    .map(|s| s.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" ");

                processes.push(ProcessEntry {
                    pid: pid_u32,
                    ppid: proc_.parent().map(|p| p.as_u32()),
                    name,
                    cpu_pct,
                    gpu_pct,
                    gpu_mem_mb,
                    memory_mb,
                    virtual_mb,
                    disk_read_kbs: rd_kbs,
                    disk_write_kbs: wr_kbs,
                    status: format!("{:?}", proc_.status()),
                    run_secs: proc_.run_time(),
                    exe_path,
                    cmdline: if cmdline.is_empty() { "—".into() } else { cmdline },
                });
            }

            let mut net_rx_kbs = 0.0_f64;
            let mut net_tx_kbs = 0.0_f64;
            let mut net_list: Vec<NetAdapterInfo> = Vec::new();
            for (name, data) in networks.iter() {
                let rx = (data.received() as f64 / 1024.0) / dt_secs;
                let tx = (data.transmitted() as f64 / 1024.0) / dt_secs;
                net_rx_kbs += rx;
                net_tx_kbs += tx;
                net_list.push(NetAdapterInfo {
                    name: name.clone(),
                    rx_kbs: rx,
                    tx_kbs: tx,
                    total_rx_mb: data.total_received() as f64 / 1_048_576.0,
                    total_tx_mb: data.total_transmitted() as f64 / 1_048_576.0,
                });
            }
            net_list.sort_by(|a, b| {
                (b.rx_kbs + b.tx_kbs)
                    .partial_cmp(&(a.rx_kbs + a.tx_kbs))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });

            let mut disk_list: Vec<DiskVolumeInfo> = disks
                .iter()
                .map(|d| {
                    let total = d.total_space() as f64 / 1_073_741_824.0;
                    let avail = d.available_space() as f64 / 1_073_741_824.0;
                    DiskVolumeInfo {
                        mount: d.mount_point().to_string_lossy().to_string(),
                        fs: d.file_system().to_string_lossy().to_string(),
                        total_gb: total,
                        used_gb: (total - avail).max(0.0),
                    }
                })
                .collect();
            disk_list.sort_by(|a, b| a.mount.cmp(&b.mount));

            let gpu_cadence = if minimized {
                Duration::from_secs(10)
            } else {
                Duration::from_secs(3)
            };
            if nvidia_available && last_gpu_poll.elapsed() >= gpu_cadence {
                last_gpu_poll = Instant::now();
                match query_nvidia_smi() {
                    Some(g) => cached_gpu = g,
                    None => nvidia_available = false,
                }
            }

            // Merge live PDH GPU engine & VRAM telemetry (works for NVIDIA, AMD & Intel!)
            cached_gpu.engine_3d_pct = pdh_sample.engine_3d_pct;
            cached_gpu.engine_copy_pct = pdh_sample.engine_copy_pct;
            cached_gpu.engine_decode_pct = pdh_sample.engine_decode_pct;
            cached_gpu.engine_encode_pct = pdh_sample.engine_encode_pct;
            if !nvidia_available && (pdh_sample.total_gpu_pct > 0.0 || pdh_sample.total_vram_mb > 0.0) {
                cached_gpu.util_pct = pdh_sample.total_gpu_pct;
                cached_gpu.vram_used_mb = pdh_sample.total_vram_mb;
                cached_gpu.live_telemetry = true;
            } else if nvidia_available && cached_gpu.util_pct < 0.5 && pdh_sample.total_gpu_pct > 0.5 {
                // Keep fresh 1s responsiveness between nvidia-smi polls
                cached_gpu.util_pct = pdh_sample.total_gpu_pct;
            }

            let sock_cadence = if minimized {
                Duration::from_secs(15)
            } else if sock_active {
                Duration::from_secs(3)
            } else {
                Duration::from_secs(8)
            };
            if last_sock_poll.elapsed() >= sock_cadence || forced {
                last_sock_poll = Instant::now();
                cached_sockets = collect_socket_briefs(&pid_name_map);
            }

            let mut ext_dump = ext_sensors
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            #[cfg(windows)]
            if let Some((pct, chg)) = crate::devices::query_windows_battery_native() {
                ext_dump.battery_pct = Some(pct);
                ext_dump.battery_charging = chg;
            }
            let thermal_power = build_thermal_power(
                cpu_total_pct,
                logical_cores,
                cached_gpu.util_pct,
                cached_gpu.temp_c,
                cached_gpu.fan_pct,
                cached_gpu.power_w,
                &ext_dump,
                session_wh,
                dt_secs,
            );
            session_wh = thermal_power.session_wh;

            let ram_pct = if ram_total_gb > 0.0 {
                ((ram_used_gb / ram_total_gb) * 100.0) as f32
            } else {
                0.0
            };
            let gpu_vram_pct = if cached_gpu.vram_total_mb > 0.0 {
                ((cached_gpu.vram_used_mb / cached_gpu.vram_total_mb) * 100.0).clamp(0.0, 100.0) as f32
            } else {
                0.0
            };

            frame_seq = frame_seq.wrapping_add(1);
            let hist_pt = SystemHistoryPoint {
                seq: frame_seq,
                cpu_pct: cpu_total_pct,
                ram_pct,
                disk_read_kbs: total_disk_read_kbs,
                disk_write_kbs: total_disk_write_kbs,
                net_rx_kbs,
                net_tx_kbs,
                gpu_pct: cached_gpu.util_pct,
                gpu_vram_pct,
                total_watts: thermal_power.total_watts,
                gpu_temp_c: thermal_power.gpu_temp_c.unwrap_or(0.0),
                cpu_temp_c: thermal_power.cpu_temp_c,
            };

            let snap = MonitorSnapshot {
                updated_at: Local::now(),
                host_name: host_name.clone(),
                os_name: os_name.clone(),
                detected_model: detected_model.clone(),
                cpu_brand,
                cpu_freq_mhz,
                physical_cores,
                logical_cores,
                uptime_secs: System::uptime(),
                cpu_total_pct,
                cpu_per_core: cpu_per_core.clone(),
                ram_used_gb,
                ram_total_gb,
                swap_used_gb,
                swap_total_gb,
                disk_read_kbs: total_disk_read_kbs,
                disk_write_kbs: total_disk_write_kbs,
                net_rx_kbs,
                net_tx_kbs,
                gpu: cached_gpu.clone(),
                thermal_power,
                disks: disk_list,
                networks: net_list,
                processes,
                sockets: cached_sockets.clone(),
            };

            // Compute Spike Replay Top-6 outside the mutex lock using partial selection (fast, zero UI lock contention!)
            let to_sample = |p: &ProcessEntry| TopProcSample {
                pid: p.pid,
                name: p.name.clone(),
                cpu_pct: p.cpu_pct,
                gpu_pct: p.gpu_pct,
                memory_mb: p.memory_mb,
                disk_kbs: p.disk_read_kbs + p.disk_write_kbs,
                exe_path: p.exe_path.clone(),
            };
            let take_top_n = |mut list: Vec<&ProcessEntry>,
                              cmp: fn(&&ProcessEntry, &&ProcessEntry) -> std::cmp::Ordering|
             -> Vec<TopProcSample> {
                let k = 6.min(list.len());
                if k > 0 && list.len() > k {
                    list.select_nth_unstable_by(k - 1, cmp);
                    list.truncate(k);
                }
                list.sort_by(cmp);
                list.into_iter().map(to_sample).collect()
            };
            let top_cpu = take_top_n(snap.processes.iter().collect(), |a, b| {
                b.cpu_pct
                    .partial_cmp(&a.cpu_pct)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let top_gpu = take_top_n(
                snap.processes
                    .iter()
                    .filter(|pr| pr.gpu_pct > 0.05 || pr.gpu_mem_mb >= 1.0)
                    .collect(),
                |a, b| {
                    b.gpu_pct
                        .partial_cmp(&a.gpu_pct)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| {
                            b.gpu_mem_mb
                                .partial_cmp(&a.gpu_mem_mb)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                },
            );
            let top_mem = take_top_n(snap.processes.iter().collect(), |a, b| {
                b.memory_mb
                    .partial_cmp(&a.memory_mb)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let top_disk = take_top_n(snap.processes.iter().collect(), |a, b| {
                (b.disk_read_kbs + b.disk_write_kbs)
                    .partial_cmp(&(a.disk_read_kbs + a.disk_write_kbs))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let spike_frame = SpikeFrame {
                seq: frame_seq,
                timestamp: snap.updated_at,
                total_cpu: cpu_total_pct,
                total_gpu: cached_gpu.util_pct,
                total_ram_pct: ram_pct,
                total_disk_kbs: total_disk_read_kbs + total_disk_write_kbs,
                top_cpu,
                top_gpu,
                top_mem,
                top_disk,
            };
            let snap_arc = Arc::new(snap);

            if let Ok(mut st) = worker_shared.lock() {
                // Per-core rolling sparklines
                {
                    let ch = Arc::make_mut(&mut st.core_history);
                    if ch.len() != cpu_per_core.len() {
                        *ch = vec![VecDeque::with_capacity(MAX_CORE_HISTORY + 1); cpu_per_core.len()];
                    }
                    for (i, &val) in cpu_per_core.iter().enumerate() {
                        let dq = &mut ch[i];
                        dq.push_back(val);
                        while dq.len() > MAX_CORE_HISTORY {
                            dq.pop_front();
                        }
                    }
                }

                // Per-process rolling sparklines (CPU %, RAM MB, GPU %)
                let mut alive_pids: std::collections::HashSet<u32> =
                    std::collections::HashSet::with_capacity(snap_arc.processes.len());
                for p in &snap_arc.processes {
                    alive_pids.insert(p.pid);
                    if p.cpu_pct >= 0.2
                        || p.gpu_pct >= 0.2
                        || p.memory_mb >= 40.0
                        || st.proc_history.contains_key(&p.pid)
                    {
                        let entry = st
                            .proc_history
                            .entry(p.pid)
                            .or_insert_with(|| VecDeque::with_capacity(MAX_PROC_HISTORY + 1));
                        entry.push_back((p.cpu_pct, p.memory_mb, p.gpu_pct));
                        while entry.len() > MAX_PROC_HISTORY {
                            entry.pop_front();
                        }
                    }
                }
                st.proc_history.retain(|pid, _| alive_pids.contains(pid));
                st.suspended_pids.retain(|pid, _| alive_pids.contains(pid));

                if last_alert_at.elapsed() >= Duration::from_secs(10) {
                    if cpu_total_pct >= cpu_thr {
                        let top = snap_arc
                            .processes
                            .iter()
                            .max_by(|a, b| a.cpu_pct.partial_cmp(&b.cpu_pct).unwrap_or(std::cmp::Ordering::Equal))
                            .map(|p| format!("{} ({:.1}%)", p.name, p.cpu_pct))
                            .unwrap_or_default();
                        st.push_alert(
                            "CPU SPIKE",
                            format!("TOTAL {:.1}% >= {:.0}%  ·  TOP {}", cpu_total_pct, cpu_thr, top),
                        );
                        last_alert_at = Instant::now();
                    } else if ram_pct >= ram_thr {
                        st.push_alert(
                            "RAM HIGH",
                            format!("{:.1} / {:.1} GB ({:.1}% >= {:.0}%)", ram_used_gb, ram_total_gb, ram_pct, ram_thr),
                        );
                        last_alert_at = Instant::now();
                    }
                }

                {
                    let sf = Arc::make_mut(&mut st.spike_frames);
                    sf.push_back(spike_frame);
                    while sf.len() > MAX_HISTORY {
                        sf.pop_front();
                    }
                }

                {
                    let hist = Arc::make_mut(&mut st.history);
                    hist.push_back(hist_pt);
                    while hist.len() > MAX_HISTORY {
                        hist.pop_front();
                    }
                }
                st.snapshot = Some(snap_arc);
            }

            if !minimized {
                repaint_ctx.request_repaint();
            }
        }
    });

    shared
}

pub fn kill_single_process(pid: u32) -> Result<(), String> {
    let mut sys = System::new();
    let target = Pid::from_u32(pid);
    sys.refresh_processes(ProcessesToUpdate::Some(&[target]), false);
    let Some(proc_) = sys.process(target) else {
        return Err(format!("PID {} NOT FOUND", pid));
    };
    if proc_.kill() {
        Ok(())
    } else {
        Err(format!("ACCESS DENIED (PID {})", pid))
    }
}

pub fn kill_process_tree(root_pid: u32, all_procs: &[ProcessEntry]) -> Result<usize, String> {
    let mut to_kill = vec![root_pid];
    let mut idx = 0;
    while idx < to_kill.len() {
        let cur = to_kill[idx];
        for p in all_procs {
            if p.ppid == Some(cur) && !to_kill.contains(&p.pid) {
                to_kill.push(p.pid);
            }
        }
        idx += 1;
    }
    to_kill.reverse();
    let mut killed = 0usize;
    let mut sys = System::new();
    let pids: Vec<Pid> = to_kill.iter().map(|&p| Pid::from_u32(p)).collect();
    sys.refresh_processes(ProcessesToUpdate::Some(&pids), false);
    for pid in pids {
        if let Some(proc_) = sys.process(pid) {
            if proc_.kill() {
                killed += 1;
            }
        }
    }
    if killed > 0 {
        Ok(killed)
    } else {
        Err(format!("ACCESS DENIED (PID {})", root_pid))
    }
}

#[cfg(windows)]
fn query_nvidia_smi() -> Option<GpuMetrics> {
    let out = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,utilization.gpu,utilization.memory,memory.used,memory.total,temperature.gpu,fan.speed,power.draw,power.limit,clocks.gr,clocks.mem,driver_version,pcie.link.gen.current,pcie.link.width.current",
            "--format=csv,noheader,nounits",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next()?.trim();
    let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
    if parts.len() < 14 {
        return None;
    }
    let driver = parts[11].trim();
    Some(GpuMetrics {
        name: parts[0].to_string(),
        util_pct: parts[1].parse::<f32>().unwrap_or(0.0).clamp(0.0, 100.0),
        mem_ctrl_pct: parts[2].parse::<f32>().ok().map(|v| v.clamp(0.0, 100.0)),
        vram_used_mb: parts[3].parse::<f64>().unwrap_or(0.0),
        vram_total_mb: parts[4].parse::<f64>().unwrap_or(0.0),
        temp_c: parts[5].parse::<f32>().ok(),
        fan_pct: parts[6].parse::<f32>().ok().map(|v| v.clamp(0.0, 100.0)),
        power_w: parts[7].parse::<f32>().ok(),
        power_limit_w: parts[8].parse::<f32>().ok(),
        clock_core_mhz: parts[9].parse::<u32>().ok(),
        clock_mem_mhz: parts[10].parse::<u32>().ok(),
        driver_version: if driver.is_empty() || driver.eq_ignore_ascii_case("[N/A]") {
            None
        } else {
            Some(driver.to_string())
        },
        pcie_gen: parts[12].parse::<u8>().ok(),
        pcie_width: parts[13].parse::<u8>().ok(),
        engine_3d_pct: 0.0,
        engine_copy_pct: 0.0,
        engine_decode_pct: 0.0,
        engine_encode_pct: 0.0,
        live_telemetry: true,
    })
}

#[cfg(not(windows))]
fn query_nvidia_smi() -> Option<GpuMetrics> {
    #[cfg(target_os = "macos")]
    {
        use std::sync::OnceLock;
        static MAC_GPU_INFO: OnceLock<(String, f64, Option<String>)> = OnceLock::new();
        let (gpu_name, vram_total_mb, metal_ver) = MAC_GPU_INFO.get_or_init(|| {
            let mut name = String::new();
            let mut cores = String::new();
            let mut vram_mb = 0.0_f64;
            let mut metal = None;
            if let Ok(out) = Command::new("system_profiler")
                .args(["SPDisplaysDataType"])
                .output()
            {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    let l = line.trim();
                    if name.is_empty() {
                        if let Some(v) = l.strip_prefix("Chipset Model:") {
                            name = v.trim().to_string();
                        }
                    }
                    if cores.is_empty() {
                        if let Some(v) = l.strip_prefix("Total Number of Cores:") {
                            cores = v.trim().to_string();
                        }
                    }
                    if vram_mb <= 0.0 {
                        if let Some(v) = l
                            .strip_prefix("VRAM (Total):")
                            .or_else(|| l.strip_prefix("VRAM (Dynamic, Max):"))
                        {
                            let num: String = v.chars().filter(|c| c.is_ascii_digit()).collect();
                            if let Ok(n) = num.parse::<f64>() {
                                vram_mb = if v.contains("GB") { n * 1024.0 } else { n };
                            }
                        }
                    }
                    if metal.is_none() {
                        if let Some(v) = l.strip_prefix("Metal Support:") {
                            metal = Some(v.trim().to_string());
                        }
                    }
                }
            }
            if !cores.is_empty() && !name.is_empty() {
                name = format!("{} ({}-core GPU)", name, cores);
            }
            if name.is_empty() {
                name = "Apple / Mac GPU".into();
            }
            // On Apple Silicon unified memory, system RAM is shared with GPU (~75% max Metal working set)
            if vram_mb <= 0.0 {
                if let Ok(out) = Command::new("sysctl").args(["-n", "hw.memsize"]).output() {
                    if let Ok(bytes) = String::from_utf8_lossy(&out.stdout).trim().parse::<u64>() {
                        vram_mb = (bytes as f64 / (1024.0 * 1024.0)) * 0.75;
                    }
                }
            }
            (name, vram_mb, metal)
        });

        return Some(GpuMetrics {
            name: gpu_name.clone(),
            util_pct: 0.0,
            mem_ctrl_pct: None,
            vram_used_mb: 0.0,
            vram_total_mb: *vram_total_mb,
            temp_c: None,
            fan_pct: None,
            power_w: None,
            power_limit_w: None,
            clock_core_mhz: None,
            clock_mem_mhz: None,
            driver_version: metal_ver.clone(),
            pcie_gen: None,
            pcie_width: None,
            engine_3d_pct: 0.0,
            engine_copy_pct: 0.0,
            engine_decode_pct: 0.0,
            engine_encode_pct: 0.0,
            live_telemetry: true,
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(windows)]
fn collect_socket_briefs(pid_names: &HashMap<u32, String>) -> Vec<SocketBrief> {
    let Ok(out) = Command::new("netstat")
        .arg("-ano")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut rows = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        let proto = cols[0];
        if proto != "TCP" && proto != "UDP" {
            continue;
        }
        let (local, remote, state, pid_str) = if proto == "TCP" && cols.len() >= 5 {
            (cols[1], cols[2], cols[3], cols[4])
        } else {
            (cols[1], cols[2], "UDP", cols[3])
        };
        if state != "LISTENING" && state != "ESTABLISHED" && state != "UDP" {
            continue;
        }
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        let proc_name = pid_names
            .get(&pid)
            .cloned()
            .unwrap_or_else(|| format!("PID {}", pid));
        rows.push(SocketBrief {
            proto: proto.to_string(),
            local: local.to_string(),
            remote: remote.to_string(),
            state: state.to_string(),
            pid,
            proc_name,
        });
        if rows.len() >= 180 {
            break;
        }
    }
    rows
}

#[cfg(windows)]
fn collect_startup_entries() -> Vec<StartupEntry> {
    let mut entries = Vec::new();
    for (root, subkey, label) in [
        (
            win_startup::HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Run",
            "USER REG",
        ),
        (
            win_startup::HKEY_LOCAL_MACHINE,
            r"Software\Microsoft\Windows\CurrentVersion\Run",
            "SYSTEM REG",
        ),
    ] {
        for (name, cmd) in win_startup::enum_run_key(root, subkey) {
            let enabled = win_startup::is_entry_enabled(&name, label);
            entries.push(StartupEntry {
                name,
                source: label.to_string(),
                command: cmd,
                enabled,
                delay_ms: None,
            });
        }
    }

    if let Some(appdata) = dirs::data_dir() {
        let startup_dir = appdata
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup");
        if let Ok(read) = std::fs::read_dir(&startup_dir) {
            for ent in read.flatten() {
                let name = ent.file_name().to_string_lossy().to_string();
                if !name.eq_ignore_ascii_case("desktop.ini") {
                    let enabled = win_startup::is_entry_enabled(&name, "STARTUP DIR");
                    entries.push(StartupEntry {
                        name,
                        source: "STARTUP DIR".into(),
                        command: ent.path().display().to_string(),
                        enabled,
                        delay_ms: None,
                    });
                }
            }
        }
    }

    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    entries
}

#[cfg(not(windows))]
fn collect_socket_briefs(pid_names: &HashMap<u32, String>) -> Vec<SocketBrief> {
    let Ok(out) = Command::new("lsof").args(["-i", "-n", "-P"]).output() else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut rows = Vec::new();
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 9 {
            continue;
        }
        let Ok(pid) = cols[1].parse::<u32>() else {
            continue;
        };
        let proto = cols[7];
        if proto != "TCP" && proto != "UDP" {
            continue;
        }
        let addr_field = cols[8];
        let state = if cols.len() >= 10 {
            let s = cols[9].trim_matches(['(', ')']);
            if s == "LISTEN" { "LISTENING" } else { s }
        } else if proto == "UDP" {
            "UDP"
        } else {
            "ESTABLISHED"
        };
        let (local, remote) = match addr_field.split_once("->") {
            Some((l, r)) => (l.to_string(), r.to_string()),
            None => (addr_field.to_string(), "*:*".to_string()),
        };
        let proc_name = pid_names
            .get(&pid)
            .cloned()
            .unwrap_or_else(|| cols[0].to_string());
        rows.push(SocketBrief {
            proto: proto.to_string(),
            local,
            remote,
            state: state.to_string(),
            pid,
            proc_name,
        });
        if rows.len() >= 180 {
            break;
        }
    }
    rows
}

#[cfg(not(windows))]
fn collect_startup_entries() -> Vec<StartupEntry> {
    let mut entries = Vec::new();
    let mut dirs_to_scan: Vec<(std::path::PathBuf, &str)> = Vec::new();
    if let Some(home) = dirs::home_dir() {
        dirs_to_scan.push((home.join("Library/LaunchAgents"), "USER AGENT"));
    }
    dirs_to_scan.push((std::path::PathBuf::from("/Library/LaunchAgents"), "SYS AGENT"));
    dirs_to_scan.push((std::path::PathBuf::from("/Library/LaunchDaemons"), "SYS DAEMON"));

    for (dir, label) in dirs_to_scan {
        if let Ok(read) = std::fs::read_dir(&dir) {
            for ent in read.flatten() {
                let path = ent.path();
                if path.extension().and_then(|e| e.to_str()) == Some("plist") {
                    let name = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default();
                    entries.push(StartupEntry {
                        name,
                        source: label.to_string(),
                        command: path.display().to_string(),
                        enabled: true,
                        delay_ms: None,
                    });
                }
            }
        }
    }
    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    entries
}

pub fn format_rate_kbs(kbs: f64) -> String {
    if kbs >= 1024.0 {
        format!("{:.1} MB/s", kbs / 1024.0)
    } else if kbs >= 10.0 {
        format!("{:.0} KB/s", kbs)
    } else if kbs >= 0.1 {
        format!("{:.1} KB/s", kbs)
    } else {
        "0 KB/s".into()
    }
}

pub fn format_duration(secs: u64) -> String {
    let d = secs / 86400;
    let h = (secs % 86400) / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if d > 0 {
        format!("{}d {:02}h {:02}m", d, h, m)
    } else if h > 0 {
        format!("{:02}h {:02}m {:02}s", h, m, s)
    } else {
        format!("{:02}m {:02}s", m, s)
    }
}

pub fn mask_path(val: &str, masked: bool) -> String {
    if !masked {
        return val.to_string();
    }
    if let Ok(user) = std::env::var("USERNAME") {
        if !user.is_empty() {
            return val.replace(&user, "••••");
        }
    }
    val.to_string()
}
