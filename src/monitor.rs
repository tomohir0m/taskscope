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
    for (hive, label) in [
        (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "USER REG"),
        (r"HKLM\Software\Microsoft\Windows\CurrentVersion\Run", "SYSTEM REG"),
    ] {
        if let Ok(out) = Command::new("reg")
            .args(["query", hive])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                let trimmed = line.trim();
                if let Some(pos) = trimmed.find("REG_SZ") {
                    let name = trimmed[..pos].trim();
                    let cmd = trimmed[pos + 6..].trim();
                    if !name.is_empty() && !cmd.is_empty() {
                        entries.push(StartupEntry {
                            name: name.to_string(),
                            source: label.to_string(),
                            command: cmd.to_string(),
                        });
                    }
                } else if let Some(pos) = trimmed.find("REG_EXPAND_SZ") {
                    let name = trimmed[..pos].trim();
                    let cmd = trimmed[pos + 13..].trim();
                    if !name.is_empty() && !cmd.is_empty() {
                        entries.push(StartupEntry {
                            name: name.to_string(),
                            source: label.to_string(),
                            command: cmd.to_string(),
                        });
                    }
                }
            }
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
                    entries.push(StartupEntry {
                        name,
                        source: "STARTUP DIR".into(),
                        command: ent.path().display().to_string(),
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
