#[cfg(windows)]
use crate::monitor::query_process_image_path;
use crate::monitor::MonitorShared;
use chrono::{DateTime, Local};
use eframe::egui;
use std::collections::{HashMap, VecDeque};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_JITTER_HISTORY: usize = 120;
const MAX_FREEZE_EVENTS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FreezeCause {
    UiHang,
    KernelDpc,
    DiskStall,
    MemoryThrash,
    CpuSaturation,
    BriefSpawn,
    SchedulerStall,
    ManualMark,
}

impl FreezeCause {
    pub fn label(&self, ja: bool) -> &'static str {
        if ja {
            match self {
                Self::UiHang => "UI ハング",
                Self::KernelDpc => "ドライバ / DPC 遅延",
                Self::DiskStall => "ディスク I/O 詰まり",
                Self::MemoryThrash => "メモリ / ページフォルト",
                Self::CpuSaturation => "CPU 瞬間飽和",
                Self::BriefSpawn => "瞬間プロセス起動",
                Self::SchedulerStall => "OS スケジューラ遅延",
                Self::ManualMark => "手動キャプチャ",
            }
        } else {
            match self {
                Self::UiHang => "UI HANG",
                Self::KernelDpc => "KERNEL / DPC",
                Self::DiskStall => "DISK I/O STALL",
                Self::MemoryThrash => "MEM / PAGE FAULT",
                Self::CpuSaturation => "CPU SATURATION",
                Self::BriefSpawn => "BRIEF SPAWN",
                Self::SchedulerStall => "SCHEDULER STALL",
                Self::ManualMark => "MANUAL MARK",
            }
        }
    }

    pub fn is_severe(&self) -> bool {
        matches!(self, Self::UiHang | Self::KernelDpc | Self::DiskStall | Self::MemoryThrash)
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct FreezeSuspect {
    pub pid: u32,
    pub name: String,
    pub exe_path: String,
    pub cpu_ms: f64,
    pub kernel_ms: f64,
    pub disk_kb: f64,
    pub page_faults: u32,
    pub mem_mb: f64,
    pub score: f64,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct FreezeEvent {
    pub id: u64,
    pub timestamp: DateTime<Local>,
    pub duration_ms: u64,
    pub cause: FreezeCause,
    pub fg_pid: u32,
    pub fg_name: String,
    pub fg_title: String,
    pub fg_hung: bool,
    pub fg_response_ms: u32,
    pub sys_cpu_pct: f32,
    pub sys_kernel_pct: f32,
    pub ram_pct: f32,
    pub avail_ram_mb: u64,
    pub suspects: Vec<FreezeSuspect>,
    pub nearby_spawns: Vec<String>,
    pub summary_ja: String,
    pub summary_en: String,
    pub tip_ja: String,
    pub tip_en: String,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct DriverLogEntry {
    pub timestamp: String,
    pub provider: String,
    pub event_id: u32,
    pub level: String,
    pub category_ja: String,
    pub category_en: String,
    pub message: String,
}

pub struct FreezeShared {
    pub enabled: bool,
    pub threshold_ms: u64,
    pub jitter_history: VecDeque<f32>,
    pub current_jitter_ms: f32,
    pub max_stall_ms: u64,
    pub fg_response_ms: u32,
    pub fg_hung_now: bool,
    pub fg_name_now: String,
    pub events: VecDeque<FreezeEvent>,
    pub driver_logs: Vec<DriverLogEntry>,
    pub driver_log_scanning: bool,
    pub driver_log_checked_at: Option<DateTime<Local>>,
    pub manual_trigger: bool,
    pub next_id: u64,
    pub ui_watching: bool,
}

#[derive(Debug, Clone)]
struct ProcSample {
    name: String,
    exe_path: String,
    user_100ns: u64,
    kernel_100ns: u64,
    io_bytes: u64,
    page_faults: u32,
    mem_bytes: usize,
}

#[cfg(windows)]
mod win_freeze {
    use super::{query_process_image_path, ProcSample};
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::path::Path;
    use std::time::Instant;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: *mut c_void = (-1isize) as *mut c_void;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const WM_NULL: u32 = 0x0000;
    const SMTO_BLOCK: u32 = 0x0001;
    const SMTO_ABORTIFHUNG: u32 = 0x0002;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    impl FileTime {
        #[inline]
        fn as_u64(self) -> u64 {
            ((self.high as u64) << 32) | (self.low as u64)
        }
    }

    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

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
        fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
        fn GlobalMemoryStatusEx(buf: *mut MemoryStatusEx) -> i32;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
        fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(desired_access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetProcessTimes(
            handle: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn GetProcessIoCounters(handle: *mut c_void, counters: *mut IoCounters) -> i32;
        fn K32GetProcessMemoryInfo(
            handle: *mut c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> isize;
        fn IsHungAppWindow(hwnd: isize) -> i32;
        fn SendMessageTimeoutW(
            hwnd: isize,
            msg: u32,
            wparam: usize,
            lparam: isize,
            flags: u32,
            timeout: u32,
            result: *mut usize,
        ) -> isize;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetWindowTextW(hwnd: isize, out_str: *mut u16, max_count: i32) -> i32;
    }

    /// Returns (idle_100ns, kernel_excl_idle_100ns, user_100ns)
    pub fn system_times() -> (u64, u64, u64) {
        unsafe {
            let mut idle = FileTime::default();
            let mut kernel = FileTime::default();
            let mut user = FileTime::default();
            if GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0 {
                let i = idle.as_u64();
                let k = kernel.as_u64().saturating_sub(i);
                let u = user.as_u64();
                (i, k, u)
            } else {
                (0, 0, 0)
            }
        }
    }

    /// Returns (ram_load_pct, avail_ram_mb)
    pub fn memory_pressure() -> (f32, u64) {
        unsafe {
            let mut ms = MemoryStatusEx {
                dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
                dw_memory_load: 0,
                ull_total_phys: 0,
                ull_avail_phys: 0,
                ull_total_page_file: 0,
                ull_avail_page_file: 0,
                ull_total_virtual: 0,
                ull_avail_virtual: 0,
                ull_avail_extended_virtual: 0,
            };
            if GlobalMemoryStatusEx(&mut ms) != 0 {
                let pct = if ms.ull_total_phys > 0 {
                    ((ms.ull_total_phys.saturating_sub(ms.ull_avail_phys)) as f64
                        / ms.ull_total_phys as f64
                        * 100.0) as f32
                } else {
                    ms.dw_memory_load as f32
                };
                (pct.clamp(0.0, 100.0), ms.ull_avail_phys / (1024 * 1024))
            } else {
                (0.0, 0)
            }
        }
    }

    /// Probes foreground window responsiveness. Returns (pid, proc_name, title, is_hung, response_ms).
    pub fn probe_foreground(self_pid: u32, timeout_ms: u32) -> Option<(u32, String, String, bool, u32)> {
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
            let mut buf = [0u16; 256];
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

            if pid == self_pid {
                return Some((pid, pname, title, false, 0));
            }

            let hung_flag = IsHungAppWindow(hwnd) != 0;
            let t0 = Instant::now();
            let mut res: usize = 0;
            let ok = SendMessageTimeoutW(
                hwnd,
                WM_NULL,
                0,
                0,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                timeout_ms,
                &mut res,
            );
            let resp_ms = t0.elapsed().as_millis() as u32;
            let is_hung = hung_flag || ok == 0;
            Some((pid, pname, title, is_hung, resp_ms))
        }
    }

    /// Fast per-process snapshot of CPU time, Disk I/O bytes, and Page Faults.
    pub fn sample_processes(
        path_cache: &mut HashMap<u32, String>,
        resolve_paths: bool,
    ) -> HashMap<u32, ProcSample> {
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
                    let pid = pe.th32_process_id;
                    if pid != 0 {
                        let len = pe.sz_exe_file.iter().position(|&c| c == 0).unwrap_or(260);
                        let name = String::from_utf16_lossy(&pe.sz_exe_file[..len]);
                        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                        if !h.is_null() {
                            let mut c_t = FileTime::default();
                            let mut e_t = FileTime::default();
                            let mut k_t = FileTime::default();
                            let mut u_t = FileTime::default();
                            let _ = GetProcessTimes(h, &mut c_t, &mut e_t, &mut k_t, &mut u_t);

                            let mut io = IoCounters::default();
                            let _ = GetProcessIoCounters(h, &mut io);

                            let mut pmc = ProcessMemoryCounters {
                                cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
                                ..Default::default()
                            };
                            let _ = K32GetProcessMemoryInfo(h, &mut pmc, pmc.cb);
                            CloseHandle(h);

                            let exe_path = if resolve_paths {
                                path_cache
                                    .entry(pid)
                                    .or_insert_with(|| query_process_image_path(pid).unwrap_or_else(|| "—".into()))
                                    .clone()
                            } else {
                                String::new()
                            };

                            out.insert(
                                pid,
                                ProcSample {
                                    name,
                                    exe_path,
                                    user_100ns: u_t.as_u64(),
                                    kernel_100ns: k_t.as_u64(),
                                    io_bytes: io.read_transfer_count.saturating_add(io.write_transfer_count),
                                    page_faults: pmc.page_fault_count,
                                    mem_bytes: pmc.working_set_size,
                                },
                            );
                        }
                    }
                    if Process32NextW(snap, &mut pe) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        // Prune dead PIDs from cache
        path_cache.retain(|pid, _| out.contains_key(pid));
        out
    }
}

#[cfg(not(windows))]
mod win_freeze {
    use super::ProcSample;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use sysinfo::{MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};

    static SYS_CELL: Mutex<Option<System>> = Mutex::new(None);

    pub fn system_times() -> (u64, u64, u64) {
        if let Ok(mut guard) = SYS_CELL.lock() {
            let sys = guard.get_or_insert_with(|| System::new_all());
            sys.refresh_cpu_usage();
            let pct = sys.global_cpu_usage().clamp(0.0, 100.0) as u64;
            let total = 10_000u64;
            let active = pct * 100;
            return (total.saturating_sub(active), active / 4, active - active / 4);
        }
        (10_000, 0, 0)
    }

    pub fn memory_pressure() -> (f32, u64) {
        if let Ok(mut guard) = SYS_CELL.lock() {
            let sys = guard.get_or_insert_with(|| {
                System::new_with_specifics(
                    RefreshKind::new().with_memory(MemoryRefreshKind::everything()),
                )
            });
            sys.refresh_memory();
            let total = sys.total_memory().max(1);
            let avail = sys.available_memory();
            let pct = ((total.saturating_sub(avail)) as f64 / total as f64 * 100.0) as f32;
            return (pct.clamp(0.0, 100.0), avail / (1024 * 1024));
        }
        (0.0, 0)
    }

    pub fn probe_foreground(_self_pid: u32, _timeout_ms: u32) -> Option<(u32, String, String, bool, u32)> {
        #[cfg(target_os = "macos")]
        {
            if let Ok(out) = std::process::Command::new("lsappinfo")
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
                    return Some((pid, name.clone(), name, false, 0));
                }
            }
        }
        None
    }

    pub fn sample_processes(
        path_cache: &mut HashMap<u32, String>,
        resolve_paths: bool,
    ) -> HashMap<u32, ProcSample> {
        let mut out = HashMap::with_capacity(256);
        if let Ok(mut guard) = SYS_CELL.lock() {
            let sys = guard.get_or_insert_with(|| System::new());
            sys.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::new().with_cpu().with_memory().with_disk_usage(),
            );
            for (pid_obj, pr) in sys.processes() {
                let pid = pid_obj.as_u32();
                let name = pr.name().to_string_lossy().to_string();
                let exe_path = if resolve_paths {
                    path_cache
                        .entry(pid)
                        .or_insert_with(|| {
                            pr.exe()
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or_default()
                        })
                        .clone()
                } else {
                    String::new()
                };
                let du = pr.disk_usage();
                let cpu_100ns = (pr.cpu_usage() as f64 * 100_000.0) as u64;
                out.insert(
                    pid,
                    ProcSample {
                        name,
                        exe_path,
                        user_100ns: cpu_100ns,
                        kernel_100ns: 0,
                        io_bytes: du.total_read_bytes + du.total_written_bytes,
                        page_faults: 0,
                        mem_bytes: pr.memory() as usize,
                    },
                );
            }
        }
        path_cache.retain(|pid, _| out.contains_key(pid));
        out
    }
}

pub fn spawn_freeze_watcher(
    monitor_shared: Arc<Mutex<MonitorShared>>,
    repaint_ctx: egui::Context,
    initial_threshold_ms: u64,
) -> Arc<Mutex<FreezeShared>> {
    let shared = Arc::new(Mutex::new(FreezeShared {
        enabled: true,
        threshold_ms: initial_threshold_ms.clamp(40, 1000),
        jitter_history: VecDeque::with_capacity(MAX_JITTER_HISTORY + 1),
        current_jitter_ms: 0.0,
        max_stall_ms: 0,
        fg_response_ms: 0,
        fg_hung_now: false,
        fg_name_now: String::new(),
        events: VecDeque::with_capacity(MAX_FREEZE_EVENTS + 1),
        driver_logs: Vec::new(),
        driver_log_scanning: false,
        driver_log_checked_at: None,
        manual_trigger: false,
        next_id: 1,
        ui_watching: false,
    }));

    let worker = shared.clone();
    thread::spawn(move || {
        let self_pid = std::process::id();
        let mut path_cache: HashMap<u32, String> = HashMap::with_capacity(256);
        let mut prev_procs = win_freeze::sample_processes(&mut path_cache, false);
        let mut prev_sys_times = win_freeze::system_times();
        let mut last_baseline = Instant::now();
        let mut last_auto_freeze = Instant::now() - Duration::from_secs(10);
        let mut bucket_peak_jitter: f32 = 0.0;

        loop {
            let (enabled, threshold_ms, manual_req, ui_watching) = worker
                .lock()
                .map(|mut s| {
                    let m = s.manual_trigger;
                    s.manual_trigger = false;
                    (s.enabled, s.threshold_ms, m, s.ui_watching)
                })
                .unwrap_or((true, 80, false, false));

            if !enabled && !manual_req {
                thread::sleep(Duration::from_millis(250));
                last_baseline = Instant::now();
                continue;
            }

            // 16ms scheduler jitter probe: detects DPC/driver/kernel stalls that 1s polling misses
            let t0 = Instant::now();
            thread::sleep(Duration::from_millis(16));
            let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            // On Windows default 15.6ms clock, a 16ms sleep typically completes in 16..32ms.
            let overshoot_ms = (elapsed_ms - 16.0).max(0.0);
            if overshoot_ms as f32 > bucket_peak_jitter {
                bucket_peak_jitter = overshoot_ms as f32;
            }

            let scheduler_stall = enabled && (overshoot_ms as u64) >= threshold_ms;
            let baseline_due = last_baseline.elapsed() >= Duration::from_millis(500);

            let mut fg_info: Option<(u32, String, String, bool, u32)> = None;
            let mut ui_hang_trigger = false;

            if baseline_due || scheduler_stall || manual_req {
                let probe_timeout = (threshold_ms as u32).clamp(150, 450);
                fg_info = win_freeze::probe_foreground(self_pid, probe_timeout);
                if let Some((_, _, _, is_hung, resp_ms)) = &fg_info {
                    if enabled && (*is_hung || *resp_ms as u64 >= threshold_ms.max(180)) {
                        ui_hang_trigger = true;
                    }
                }
            }

            let auto_cooldown_ok = last_auto_freeze.elapsed() >= Duration::from_millis(1200);
            let should_capture = manual_req || ((scheduler_stall || ui_hang_trigger) && auto_cooldown_ok);

            if should_capture {
                if !manual_req {
                    last_auto_freeze = Instant::now();
                }

                let cur_procs = win_freeze::sample_processes(&mut path_cache, true);
                let cur_sys_times = win_freeze::system_times();
                let (ram_pct, avail_ram_mb) = win_freeze::memory_pressure();

                let d_idle = cur_sys_times.0.saturating_sub(prev_sys_times.0);
                let d_kern = cur_sys_times.1.saturating_sub(prev_sys_times.1);
                let d_user = cur_sys_times.2.saturating_sub(prev_sys_times.2);
                let d_tot = (d_idle + d_kern + d_user).max(1) as f64;
                let sys_cpu_pct = (((d_kern + d_user) as f64 / d_tot) * 100.0).clamp(0.0, 100.0) as f32;
                let sys_kernel_pct = ((d_kern as f64 / d_tot) * 100.0).clamp(0.0, 100.0) as f32;

                // Compute exact per-process deltas across the freeze window
                let mut suspects: Vec<FreezeSuspect> = Vec::new();
                for (&pid, cur) in &cur_procs {
                    if pid == self_pid {
                        continue;
                    }
                    let (d_u, d_k, d_io, d_pf) = if let Some(prev) = prev_procs.get(&pid) {
                        (
                            cur.user_100ns.saturating_sub(prev.user_100ns),
                            cur.kernel_100ns.saturating_sub(prev.kernel_100ns),
                            cur.io_bytes.saturating_sub(prev.io_bytes),
                            cur.page_faults.saturating_sub(prev.page_faults),
                        )
                    } else {
                        (cur.user_100ns, cur.kernel_100ns, cur.io_bytes, cur.page_faults)
                    };
                    let cpu_ms = (d_u + d_k) as f64 / 10_000.0;
                    let kernel_ms = d_k as f64 / 10_000.0;
                    let disk_kb = d_io as f64 / 1024.0;
                    let score = cpu_ms * 1.4 + kernel_ms * 2.2 + disk_kb * 0.045 + d_pf as f64 * 0.03;
                    if score > 2.0 {
                        suspects.push(FreezeSuspect {
                            pid,
                            name: cur.name.clone(),
                            exe_path: cur.exe_path.clone(),
                            cpu_ms,
                            kernel_ms,
                            disk_kb,
                            page_faults: d_pf,
                            mem_mb: cur.mem_bytes as f64 / (1024.0 * 1024.0),
                            score,
                        });
                    }
                }
                suspects.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
                suspects.truncate(6);

                // Collect nearby spawned/exited processes within the last 2.5 seconds
                let now_ts = Local::now();
                let nearby_spawns: Vec<String> = monitor_shared
                    .lock()
                    .map(|ms| {
                        ms.lifecycle_events
                            .iter()
                            .filter(|ev| (now_ts - ev.timestamp).num_milliseconds().abs() <= 2500)
                            .take(5)
                            .map(|ev| format!("{} (PID {} <- {})", ev.name, ev.pid, ev.parent_name))
                            .collect()
                    })
                    .unwrap_or_default();

                let (fg_pid, fg_name, fg_title, fg_hung, fg_resp_ms) = fg_info
                    .clone()
                    .unwrap_or((0, "—".into(), String::new(), false, 0));

                let stall_ms = if manual_req {
                    (overshoot_ms as u64).max(fg_resp_ms as u64)
                } else if ui_hang_trigger && !scheduler_stall {
                    fg_resp_ms as u64
                } else {
                    (overshoot_ms as u64).max(fg_resp_ms as u64)
                };

                let top_disk = suspects.iter().max_by(|a, b| {
                    a.disk_kb.partial_cmp(&b.disk_kb).unwrap_or(std::cmp::Ordering::Equal)
                });
                let top_pf = suspects.iter().max_by_key(|s| s.page_faults);
                let top_cpu = suspects.first();

                let (cause, summary_ja, summary_en, tip_ja, tip_en) = classify_freeze(
                    manual_req,
                    scheduler_stall,
                    ui_hang_trigger,
                    stall_ms,
                    &fg_name,
                    fg_pid,
                    fg_hung,
                    fg_resp_ms,
                    sys_cpu_pct,
                    sys_kernel_pct,
                    ram_pct,
                    avail_ram_mb,
                    top_cpu,
                    top_disk,
                    top_pf,
                    &nearby_spawns,
                );

                if let Ok(mut st) = worker.lock() {
                    let id = st.next_id;
                    st.next_id += 1;
                    if stall_ms > st.max_stall_ms {
                        st.max_stall_ms = stall_ms;
                    }
                    st.events.push_front(FreezeEvent {
                        id,
                        timestamp: now_ts,
                        duration_ms: stall_ms,
                        cause,
                        fg_pid,
                        fg_name: fg_name.clone(),
                        fg_title,
                        fg_hung,
                        fg_response_ms: fg_resp_ms,
                        sys_cpu_pct,
                        sys_kernel_pct,
                        ram_pct,
                        avail_ram_mb,
                        suspects,
                        nearby_spawns,
                        summary_ja: summary_ja.clone(),
                        summary_en,
                        tip_ja,
                        tip_en,
                    });
                    while st.events.len() > MAX_FREEZE_EVENTS {
                        st.events.pop_back();
                    }
                }

                // Also surface significant stalls (>= 200ms) in the Alerts feed
                if !manual_req && stall_ms >= 200 {
                    if let Ok(mut ms) = monitor_shared.lock() {
                        ms.push_alert(
                            "MICRO-FREEZE",
                            format!("{}ms — {}", stall_ms, summary_ja),
                        );
                    }
                }

                prev_procs = cur_procs;
                prev_sys_times = cur_sys_times;
                last_baseline = Instant::now();
                repaint_ctx.request_repaint();
            } else if baseline_due {
                // Periodic lightweight rolling baseline + jitter telemetry update (no path lookups)
                prev_procs = win_freeze::sample_processes(&mut path_cache, false);
                prev_sys_times = win_freeze::system_times();
                last_baseline = Instant::now();

                if let Ok(mut st) = worker.lock() {
                    st.current_jitter_ms = bucket_peak_jitter;
                    st.jitter_history.push_back(bucket_peak_jitter);
                    while st.jitter_history.len() > MAX_JITTER_HISTORY {
                        st.jitter_history.pop_back();
                    }
                    if let Some((_, pname, _, is_hung, resp_ms)) = &fg_info {
                        st.fg_response_ms = *resp_ms;
                        st.fg_hung_now = *is_hung;
                        st.fg_name_now = pname.clone();
                    }
                }
                bucket_peak_jitter = 0.0;
                if ui_watching {
                    repaint_ctx.request_repaint();
                }
            }
        }
    });

    shared
}

#[allow(clippy::too_many_arguments)]
fn classify_freeze(
    manual: bool,
    scheduler_stall: bool,
    ui_hang: bool,
    stall_ms: u64,
    fg_name: &str,
    fg_pid: u32,
    fg_hung: bool,
    fg_resp_ms: u32,
    sys_cpu_pct: f32,
    sys_kernel_pct: f32,
    ram_pct: f32,
    avail_ram_mb: u64,
    top_cpu: Option<&FreezeSuspect>,
    top_disk: Option<&FreezeSuspect>,
    top_pf: Option<&FreezeSuspect>,
    nearby_spawns: &[String],
) -> (FreezeCause, String, String, String, String) {
    let disk_kb = top_disk.map(|s| s.disk_kb).unwrap_or(0.0);
    let pf_cnt = top_pf.map(|s| s.page_faults).unwrap_or(0);

    if ui_hang || fg_hung {
        return (
            FreezeCause::UiHang,
            format!(
                "操作中のアプリ {} (PID {}) が {}ms 応答停止しました",
                fg_name, fg_pid, fg_resp_ms
            ),
            format!(
                "Foreground app {} (PID {}) stopped responding for {}ms",
                fg_name, fg_pid, fg_resp_ms
            ),
            "対象アプリ単体の UI スレッド詰まりです。重い処理・拡張機能・GPU ハードウェアアクセラレーションを確認してください。".into(),
            "The foreground app's UI thread stalled. Check heavy workloads, plugins, or GPU acceleration in that app.".into(),
        );
    }

    if disk_kb >= 6_000.0 {
        let s = top_disk.unwrap();
        return (
            FreezeCause::DiskStall,
            format!(
                "{} が瞬時に {:.1} MB のディスク I/O を発生させました",
                s.name,
                s.disk_kb / 1024.0
            ),
            format!(
                "{} triggered a {:.1} MB disk I/O burst",
                s.name,
                s.disk_kb / 1024.0
            ),
            "SSD / HDD のアクセス詰まり（Defender スキャン・キャッシュ書き込み・NVMe 遅延）が原因の可能性があります。イベントログ診断も確認してください。".into(),
            "Storage queue saturation (AV scan, cache flush, or NVMe stall). Run Event Log Diagnostics to check for disk resets (ID 129/153).".into(),
        );
    }

    if ram_pct >= 88.0 || avail_ram_mb < 1024 || pf_cnt >= 6_000 {
        let who = top_pf.map(|s| s.name.as_str()).unwrap_or("System");
        return (
            FreezeCause::MemoryThrash,
            format!(
                "メモリ圧迫 (使用率 {:.0}% / 残り {} MB) ・ {} で {} 回のページフォルト",
                ram_pct, avail_ram_mb, who, pf_cnt
            ),
            format!(
                "Memory pressure ({:.0}% used, {} MB free) — {} had {} page faults",
                ram_pct, avail_ram_mb, who, pf_cnt
            ),
            "物理メモリ不足によるページファイル退避（スワップ）で一瞬固まっています。常駐タブやメモリ消費の大きいアプリを減らしてください。".into(),
            "Paging/swapping caused a hitch. Close memory-heavy tabs/apps or trim working sets.".into(),
        );
    }

    if scheduler_stall && sys_kernel_pct >= 30.0 {
        return (
            FreezeCause::KernelDpc,
            format!(
                "OS カーネル負荷 {:.0}% で {}ms のスケジューラ遅延（ドライバ / DPC 割り込み）",
                sys_kernel_pct, stall_ms
            ),
            format!(
                "{}ms scheduler stall with {:.0}% kernel time (likely driver / DPC latency)",
                stall_ms, sys_kernel_pct
            ),
            "GPU・オーディオ・Wi-Fi・NVMe ドライバや常駐セキュリティソフトのカーネル割り込み遅延が濃厚です。「ドライバ/イベントログ診断」を実行してください。".into(),
            "High kernel time during stall points to GPU, audio, Wi-Fi, NVMe driver, or AV DPC latency. Run Event Log Diagnostics.".into(),
        );
    }

    if sys_cpu_pct >= 82.0 || top_cpu.map(|s| s.cpu_ms >= 140.0).unwrap_or(false) {
        let who = top_cpu.map(|s| s.name.as_str()).unwrap_or("System");
        let ms = top_cpu.map(|s| s.cpu_ms).unwrap_or(0.0);
        return (
            FreezeCause::CpuSaturation,
            format!(
                "CPU 全体 {:.0}% — {} が瞬間的に {:.0}ms の CPU 時間を占有",
                sys_cpu_pct, who, ms
            ),
            format!(
                "CPU saturated at {:.0}% — {} consumed {:.0}ms CPU time",
                sys_cpu_pct, who, ms
            ),
            "特定プロセスの瞬間的な CPU スパイクです。バックグラウンド更新や常駐ツールなら優先度を「通常以下」に下げると軽減できます。".into(),
            "Short CPU burst starved other threads. Lower the suspect process priority to Below Normal if it runs in the background.".into(),
        );
    }

    if !nearby_spawns.is_empty() {
        return (
            FreezeCause::BriefSpawn,
            format!("フリーズ直前にプロセス起動を検出: {}", nearby_spawns[0]),
            format!("Process spawned right before hitch: {}", nearby_spawns[0]),
            "バックグラウンドの定期タスクやアップデーターの瞬間起動が引っかかりを起こしている可能性があります。起動・終了ログも確認してください。".into(),
            "A background updater or scheduled task spawned right around the hitch. Inspect the Lifecycle tab for repeating parents.".into(),
        );
    }

    if manual {
        return (
            FreezeCause::ManualMark,
            format!(
                "手動記録 (CPU {:.0}% / カーネル {:.0}% / RAM {:.0}% / 最前面: {})",
                sys_cpu_pct, sys_kernel_pct, ram_pct, fg_name
            ),
            format!(
                "Manual snapshot (CPU {:.0}%, Kernel {:.0}%, RAM {:.0}%, FG: {})",
                sys_cpu_pct, sys_kernel_pct, ram_pct, fg_name
            ),
            "OS 遅延として検出されない一瞬の映像カクつきは、GPU ドライバ TDR・モニターのリフレッシュレート・USB 機器の再接続が原因の場合があります。イベントログ診断もお試しください。".into(),
            "Visual micro-stutters without CPU/scheduler stalls often come from GPU TDR, MPO/VRR, or USB disconnects. Check Event Log Diagnostics.".into(),
        );
    }

    (
        FreezeCause::SchedulerStall,
        format!(
            "OS スケジューラが {}ms 停止 (CPU {:.0}% / カーネル {:.0}%)",
            stall_ms, sys_cpu_pct, sys_kernel_pct
        ),
        format!(
            "OS scheduler stalled for {}ms (CPU {:.0}%, Kernel {:.0}%)",
            stall_ms, sys_cpu_pct, sys_kernel_pct
        ),
        "ハードウェア割り込み・電源管理（C-State / USB セレクティブサスペンド）・GPU ドライバの一時停止が考えられます。「ドライバ/イベントログ診断」を確認してください。".into(),
        "Likely hardware interrupt, power-state transition, or GPU/storage driver stall. Run Event Log Diagnostics.".into(),
    )
}

/// Scans the last 24h of OS System Event Logs for classic micro-freeze hardware/driver events.
pub fn scan_driver_event_logs(freeze_shared: Arc<Mutex<FreezeShared>>, repaint_ctx: egui::Context) {
    if let Ok(mut st) = freeze_shared.lock() {
        if st.driver_log_scanning {
            return;
        }
        st.driver_log_scanning = true;
    }
    repaint_ctx.request_repaint();

    thread::spawn(move || {
        #[cfg(windows)]
        let results: Vec<DriverLogEntry> = {
            let ps_script = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8
$ids = @(4101, 129, 153, 51, 7, 14, 15, 37, 55, 2004, 17, 18, 19, 41, 6008)
$since = (Get-Date).AddHours(-24)
try {
  $evts = Get-WinEvent -FilterHashtable @{LogName='System'; Id=$ids; StartTime=$since} -MaxEvents 40 -ErrorAction SilentlyContinue
  foreach ($e in $evts) {
    $ts = $e.TimeCreated.ToString('MM/dd HH:mm:ss')
    $prov = ($e.ProviderName -replace '[\r\n\t|]', ' ')
    $lvl = ($e.LevelDisplayName -replace '[\r\n\t|]', ' ')
    $msg = (($e.Message -replace '[\r\n\t|]+', ' ').Trim())
    if ($msg.Length -gt 180) { $msg = $msg.Substring(0, 180) + '...' }
    Write-Output "$ts|$prov|$($e.Id)|$lvl|$msg"
  }
} catch {}
"#;
            let mut res = Vec::new();
            if let Ok(out) = Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", ps_script])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
            {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    let parts: Vec<&str> = line.splitn(5, '|').collect();
                    if parts.len() < 5 {
                        continue;
                    }
                    let event_id = parts[2].trim().parse::<u32>().unwrap_or(0);
                    let provider = parts[1].trim().to_string();
                    let (cat_ja, cat_en) = categorize_event_log(event_id, &provider);
                    res.push(DriverLogEntry {
                        timestamp: parts[0].trim().to_string(),
                        provider,
                        event_id,
                        level: parts[3].trim().to_string(),
                        category_ja: cat_ja.to_string(),
                        category_en: cat_en.to_string(),
                        message: parts[4].trim().to_string(),
                    });
                }
            }
            res
        };

        #[cfg(target_os = "macos")]
        let results: Vec<DriverLogEntry> = {
            let mut res = Vec::new();
            if let Ok(out) = Command::new("log")
                .args([
                    "show",
                    "--last",
                    "24h",
                    "--style",
                    "compact",
                    "--predicate",
                    "eventMessage CONTAINS[c] \"GPU\" OR eventMessage CONTAINS[c] \"thermal\" OR eventMessage CONTAINS[c] \"watchdog\" OR eventMessage CONTAINS[c] \"NVMe\" OR eventMessage CONTAINS[c] \"hang\"",
                ])
                .output()
            {
                let text = String::from_utf8_lossy(&out.stdout);
                let lines: Vec<&str> = text.lines().skip(1).collect();
                for line in lines.into_iter().rev().take(40) {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let lower = trimmed.to_lowercase();
                    let (cat_ja, cat_en) = if lower.contains("gpu") {
                        ("GPU / Metal 関連", "GPU / Metal Event")
                    } else if lower.contains("thermal") {
                        ("サーマル / 温度制御", "Thermal Event")
                    } else if lower.contains("nvme") {
                        ("SSD / NVMe 関連", "NVMe / Storage Event")
                    } else if lower.contains("watchdog") || lower.contains("hang") {
                        ("ハング / Watchdog", "Hang / Watchdog")
                    } else {
                        ("macOS システムログ", "macOS System Log")
                    };
                    let ts: String = trimmed.chars().take(19).collect();
                    let msg: String = trimmed.chars().skip(20).take(180).collect();
                    res.push(DriverLogEntry {
                        timestamp: ts,
                        provider: "macOS Unified Log".into(),
                        event_id: 0,
                        level: "Log".into(),
                        category_ja: cat_ja.into(),
                        category_en: cat_en.into(),
                        message: msg.trim().to_string(),
                    });
                }
            }
            res
        };

        #[cfg(not(any(windows, target_os = "macos")))]
        let results: Vec<DriverLogEntry> = Vec::new();

        if let Ok(mut st) = freeze_shared.lock() {
            st.driver_logs = results;
            st.driver_log_scanning = false;
            st.driver_log_checked_at = Some(Local::now());
        }
        repaint_ctx.request_repaint();
    });
}

#[cfg(windows)]
fn categorize_event_log(id: u32, provider: &str) -> (&'static str, &'static str) {
    let p = provider.to_lowercase();
    match id {
        4101 => ("GPU ドライバ再起動 (TDR)", "GPU Driver Reset (TDR)"),
        14 | 15 if p.contains("nvlddmkm") || p.contains("amd") || p.contains("igfx") => {
            ("GPU ドライバエラー", "GPU Driver Error")
        }
        129 | 153 | 51 | 7 => ("SSD / NVMe 応答遅延・リセット", "Storage / NVMe Stall"),
        37 | 55 => ("CPU 電力・温度スロットリング", "CPU Power / Thermal Throttle"),
        2004 => ("メモリ枯渇警告", "Memory Exhaustion"),
        17 | 18 | 19 => ("WHEA ハードウェアエラー", "WHEA Hardware Error"),
        41 | 6008 => ("予期しない電源断", "Unexpected Power Loss"),
        _ => ("システム警告", "System Warning"),
    }
}

pub fn format_freeze_report(st: &FreezeShared, ja: bool) -> String {
    let mut out = String::new();
    out.push_str(if ja {
        "# Taskscope 一瞬フリーズ診断レポート\n\n"
    } else {
        "# Taskscope Micro-Freeze Diagnostic Report\n\n"
    });
    out.push_str(&format!(
        "- Generated: {}\n- Threshold: {} ms | Max Stall: {} ms | Captured Events: {}\n\n",
        Local::now().format("%Y-%m-%d %H:%M:%S"),
        st.threshold_ms,
        st.max_stall_ms,
        st.events.len()
    ));

    for ev in st.events.iter().take(15) {
        out.push_str(&format!(
            "## [{}] {} ms — {}\n",
            ev.timestamp.format("%H:%M:%S"),
            ev.duration_ms,
            ev.cause.label(ja)
        ));
        out.push_str(&format!(
            "- {}\n- CPU: {:.1}% (Kernel {:.1}%) | RAM: {:.1}% (Free {} MB) | FG: {} ({} ms)\n",
            if ja { &ev.summary_ja } else { &ev.summary_en },
            ev.sys_cpu_pct,
            ev.sys_kernel_pct,
            ev.ram_pct,
            ev.avail_ram_mb,
            ev.fg_name,
            ev.fg_response_ms
        ));
        if !ev.suspects.is_empty() {
            out.push_str("- Top Suspects:\n");
            for s in ev.suspects.iter().take(4) {
                out.push_str(&format!(
                    "  - {} (PID {}) | CPU {:.0}ms (Kern {:.0}ms) | Disk {:.0} KB | PF {}\n",
                    s.name, s.pid, s.cpu_ms, s.kernel_ms, s.disk_kb, s.page_faults
                ));
            }
        }
        out.push('\n');
    }

    if !st.driver_logs.is_empty() {
        out.push_str(if ja {
            "## Windows システムイベントログ (過去24時間)\n"
        } else {
            "## Windows System Event Log (Last 24h)\n"
        });
        for log in st.driver_logs.iter().take(12) {
            out.push_str(&format!(
                "- [{}] ID {} ({}) [{}]: {}\n",
                log.timestamp,
                log.event_id,
                log.provider,
                if ja { &log.category_ja } else { &log.category_en },
                log.message
            ));
        }
    }
    out
}
