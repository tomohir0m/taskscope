use chrono::{DateTime, Local};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use sysinfo::{Disks, Networks, Pid, ProcessesToUpdate, System};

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

    pub fn win_class(&self) -> u32 {
        match self {
            Self::Idle => 0x0000_0040,
            Self::BelowNormal => 0x0000_4000,
            Self::Normal => 0x0000_0020,
            Self::AboveNormal => 0x0000_8000,
            Self::High => 0x0000_0080,
        }
    }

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

// ---------------------------------------------------------------------------
// Native Windows Window Picker (user32.dll)
// ---------------------------------------------------------------------------
#[derive(Debug, Clone)]
pub struct PickedWindowInfo {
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

pub fn is_left_mouse_down() -> bool {
    win_picker::is_left_down()
}

pub fn is_picker_cancel_down() -> bool {
    win_picker::is_cancel_down()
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

pub fn refresh_startup_entries() -> Vec<StartupEntry> {
    collect_startup_entries()
}

pub fn run_new_task(cmd_line: &str) -> Result<(), String> {
    let trimmed = cmd_line.trim();
    if trimmed.is_empty() {
        return Err("コマンドを入力してください".into());
    }
    Command::new("cmd.exe")
        .args(["/C", "start", "", trimmed])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("起動エラー: {}", e))?;
    Ok(())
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

fn normalize_win_path(raw: &str) -> String {
    let s = raw.trim().trim_matches('"');
    let s = s.strip_prefix(r"\\?\").unwrap_or(s);
    s.replace('/', r"\")
}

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
    pub vram_used_mb: f64,
    pub vram_total_mb: f64,
    pub temp_c: Option<f32>,
    pub power_w: Option<f32>,
    pub live_telemetry: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct SystemHistoryPoint {
    pub cpu_pct: f32,
    pub ram_pct: f32,
    pub disk_read_kbs: f64,
    pub disk_write_kbs: f64,
    pub net_rx_kbs: f64,
    pub net_tx_kbs: f64,
    pub gpu_pct: f32,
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

#[derive(Debug, Clone, Serialize)]
pub struct StartupEntry {
    pub name: String,
    pub source: String,
    pub command: String,
    pub enabled: bool,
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
    pub disks: Vec<DiskVolumeInfo>,
    pub networks: Vec<NetAdapterInfo>,
    pub processes: Vec<ProcessEntry>,
    pub sockets: Vec<SocketBrief>,
}

pub struct MonitorShared {
    pub snapshot: Option<MonitorSnapshot>,
    pub history: VecDeque<SystemHistoryPoint>,
    pub core_history: Vec<VecDeque<f32>>,
    pub proc_history: HashMap<u32, VecDeque<(f32, f64)>>,
    pub suspended_pids: HashMap<u32, bool>,
    pub alerts: VecDeque<AlertEvent>,
    pub startup_entries: Vec<StartupEntry>,
    pub refresh_interval: Option<Duration>,
    pub force_refresh: bool,
    pub cpu_alert_pct: f32,
    pub ram_alert_pct: f32,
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
        history: VecDeque::with_capacity(MAX_HISTORY + 1),
        core_history: Vec::new(),
        proc_history: HashMap::new(),
        suspended_pids: HashMap::new(),
        alerts: VecDeque::new(),
        startup_entries: Vec::new(),
        refresh_interval: initial_interval,
        force_refresh: true,
        cpu_alert_pct,
        ram_alert_pct,
    }));

    let worker_shared = shared.clone();
    thread::spawn(move || {
        let mut sys = System::new_all();
        let mut disks = Disks::new_with_refreshed_list();
        let mut networks = Networks::new_with_refreshed_list();
        let fallback_gpu_name = gl_renderer.unwrap_or_else(|| "Integrated / OpenGL GPU".into());
        let host_name = System::host_name().unwrap_or_else(|| "HOST".into());
        let os_name = System::long_os_version()
            .or_else(System::name)
            .unwrap_or_else(|| "Windows".into());

        let startup = collect_startup_entries();
        if let Ok(mut st) = worker_shared.lock() {
            st.startup_entries = startup;
        }

        thread::sleep(Duration::from_millis(240));

        let mut last_tick = Instant::now();
        let mut last_gpu_poll = Instant::now() - Duration::from_secs(10);
        let mut last_sock_poll = Instant::now() - Duration::from_secs(10);
        let mut last_alert_at = Instant::now() - Duration::from_secs(30);
        let mut cached_gpu = GpuMetrics {
            name: fallback_gpu_name,
            util_pct: 0.0,
            vram_used_mb: 0.0,
            vram_total_mb: 0.0,
            temp_c: None,
            power_w: None,
            live_telemetry: false,
        };
        let mut cached_sockets: Vec<SocketBrief> = Vec::new();
        let mut nvidia_available = true;

        loop {
            let (interval_opt, forced, cpu_thr, ram_thr) = {
                let mut st = worker_shared.lock().unwrap();
                let f = st.force_refresh;
                st.force_refresh = false;
                (st.refresh_interval, f, st.cpu_alert_pct, st.ram_alert_pct)
            };

            let should_sample = forced
                || interval_opt
                    .map(|iv| last_tick.elapsed() >= iv)
                    .unwrap_or(false);

            if !should_sample {
                thread::sleep(Duration::from_millis(100));
                continue;
            }

            let dt_secs = last_tick.elapsed().as_secs_f64().max(0.25);
            last_tick = Instant::now();

            sys.refresh_cpu_all();
            sys.refresh_memory();
            sys.refresh_processes(ProcessesToUpdate::All, true);
            networks.refresh();
            disks.refresh_list();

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

            let mut total_disk_read_kbs = 0.0_f64;
            let mut total_disk_write_kbs = 0.0_f64;

            let mut pid_name_map: HashMap<u32, String> = HashMap::new();
            let mut processes: Vec<ProcessEntry> = Vec::with_capacity(sys.processes().len());

            for (pid, proc_) in sys.processes() {
                let pid_u32 = pid.as_u32();
                let name = proc_.name().to_string_lossy().to_string();
                pid_name_map.insert(pid_u32, name.clone());

                let cpu_pct = (proc_.cpu_usage() / logical_cores as f32).clamp(0.0, 100.0);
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

            if nvidia_available && last_gpu_poll.elapsed() >= Duration::from_secs(2) {
                last_gpu_poll = Instant::now();
                match query_nvidia_smi() {
                    Some(g) => cached_gpu = g,
                    None => nvidia_available = false,
                }
            }

            if last_sock_poll.elapsed() >= Duration::from_secs(3) || forced {
                last_sock_poll = Instant::now();
                cached_sockets = collect_socket_briefs(&pid_name_map);
            }

            let ram_pct = if ram_total_gb > 0.0 {
                ((ram_used_gb / ram_total_gb) * 100.0) as f32
            } else {
                0.0
            };

            let hist_pt = SystemHistoryPoint {
                cpu_pct: cpu_total_pct,
                ram_pct,
                disk_read_kbs: total_disk_read_kbs,
                disk_write_kbs: total_disk_write_kbs,
                net_rx_kbs,
                net_tx_kbs,
                gpu_pct: cached_gpu.util_pct,
            };

            let snap = MonitorSnapshot {
                updated_at: Local::now(),
                host_name: host_name.clone(),
                os_name: os_name.clone(),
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
                disks: disk_list,
                networks: net_list,
                processes,
                sockets: cached_sockets.clone(),
            };

            if let Ok(mut st) = worker_shared.lock() {
                // Per-core rolling sparklines
                if st.core_history.len() != cpu_per_core.len() {
                    st.core_history = vec![VecDeque::with_capacity(MAX_CORE_HISTORY + 1); cpu_per_core.len()];
                }
                for (i, &val) in cpu_per_core.iter().enumerate() {
                    let dq = &mut st.core_history[i];
                    dq.push_back(val);
                    while dq.len() > MAX_CORE_HISTORY {
                        dq.pop_front();
                    }
                }

                // Per-process rolling sparklines
                let mut alive_pids: HashMap<u32, ()> = HashMap::new();
                for p in &snap.processes {
                    alive_pids.insert(p.pid, ());
                    if p.cpu_pct >= 0.2 || p.memory_mb >= 40.0 || st.proc_history.contains_key(&p.pid) {
                        let entry = st
                            .proc_history
                            .entry(p.pid)
                            .or_insert_with(|| VecDeque::with_capacity(MAX_PROC_HISTORY + 1));
                        entry.push_back((p.cpu_pct, p.memory_mb));
                        while entry.len() > MAX_PROC_HISTORY {
                            entry.pop_front();
                        }
                    }
                }
                st.proc_history.retain(|pid, _| alive_pids.contains_key(pid));
                st.suspended_pids.retain(|pid, _| alive_pids.contains_key(pid));

                if last_alert_at.elapsed() >= Duration::from_secs(10) {
                    if cpu_total_pct >= cpu_thr {
                        let top = snap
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

                st.history.push_back(hist_pt);
                while st.history.len() > MAX_HISTORY {
                    st.history.pop_front();
                }
                st.snapshot = Some(snap);
            }

            repaint_ctx.request_repaint();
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

fn query_nvidia_smi() -> Option<GpuMetrics> {
    let out = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw",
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
    if parts.len() < 6 {
        return None;
    }
    Some(GpuMetrics {
        name: parts[0].to_string(),
        util_pct: parts[1].parse::<f32>().unwrap_or(0.0).clamp(0.0, 100.0),
        vram_used_mb: parts[2].parse::<f64>().unwrap_or(0.0),
        vram_total_mb: parts[3].parse::<f64>().unwrap_or(0.0),
        temp_c: parts[4].parse::<f32>().ok(),
        power_w: parts[5].parse::<f32>().ok(),
        live_telemetry: true,
    })
}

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
