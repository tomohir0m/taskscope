use serde::Serialize;
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SensorZone {
    Cpu,
    Gpu,
    Motherboard,
    Storage,
    Vrm,
    Case,
    Psu,
    Battery,
}

#[allow(dead_code)]
impl SensorZone {
    pub fn label(&self, ja: bool) -> &'static str {
        if ja {
            match self {
                Self::Cpu => "CPU",
                Self::Gpu => "GPU",
                Self::Motherboard => "マザーボード",
                Self::Storage => "ストレージ / SSD",
                Self::Vrm => "VRM / 電源回路",
                Self::Case => "ケース / 吸排気",
                Self::Psu => "電源 (PSU)",
                Self::Battery => "バッテリー",
            }
        } else {
            match self {
                Self::Cpu => "CPU",
                Self::Gpu => "GPU",
                Self::Motherboard => "MOTHERBOARD",
                Self::Storage => "STORAGE / SSD",
                Self::Vrm => "VRM",
                Self::Case => "CASE AIRFLOW",
                Self::Psu => "PSU",
                Self::Battery => "BATTERY",
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TempReading {
    pub label: String,
    pub zone: SensorZone,
    pub temp_c: f32,
    pub measured: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct FanReading {
    pub label: String,
    pub zone: SensorZone,
    pub rpm: Option<u32>,
    pub pct: Option<f32>,
    pub measured: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ThermalPowerMetrics {
    pub temps: Vec<TempReading>,
    pub fans: Vec<FanReading>,
    pub cpu_temp_c: f32,
    pub cpu_temp_measured: bool,
    pub gpu_temp_c: Option<f32>,
    pub mb_temp_c: Option<f32>,
    pub ssd_temp_c: Option<f32>,
    pub cpu_fan_rpm: u32,
    pub cpu_fan_measured: bool,
    pub gpu_fan_pct: Option<f32>,
    pub gpu_fan_rpm: Option<u32>,
    pub case_fan_rpm: u32,
    pub case_fan_measured: bool,
    pub gpu_watts: f32,
    pub gpu_watts_measured: bool,
    pub cpu_watts: f32,
    pub cpu_watts_measured: bool,
    pub system_misc_watts: f32,
    pub total_watts: f32,
    pub session_wh: f64,
    pub battery_pct: Option<f32>,
    pub battery_charging: bool,
    pub lhm_connected: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PdhGpuSample {
    pub per_pid_gpu_pct: HashMap<u32, f32>,
    pub per_pid_vram_mb: HashMap<u32, f64>,
    pub engine_3d_pct: f32,
    pub engine_copy_pct: f32,
    pub engine_decode_pct: f32,
    pub engine_encode_pct: f32,
    pub total_gpu_pct: f32,
    pub total_vram_mb: f64,
}

#[cfg(windows)]
mod win_pdh {
    use super::PdhGpuSample;
    use std::collections::HashMap;
    use std::ffi::c_void;

    const ERROR_SUCCESS: u32 = 0;
    const PDH_MORE_DATA: u32 = 0x8000_07D2;
    const PDH_FMT_DOUBLE: u32 = 0x0000_0200;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PdhFmtCounterValue {
        c_status: u32,
        _pad: u32,
        double_value: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PdhFmtCounterValueItemW {
        sz_name: *mut u16,
        fmt_value: PdhFmtCounterValue,
    }

    #[link(name = "pdh")]
    extern "system" {
        fn PdhOpenQueryW(data_source: *const u16, user_data: usize, query: *mut *mut c_void) -> u32;
        fn PdhAddEnglishCounterW(
            query: *mut c_void,
            full_counter_path: *const u16,
            user_data: usize,
            counter: *mut *mut c_void,
        ) -> u32;
        fn PdhCollectQueryData(query: *mut c_void) -> u32;
        fn PdhGetFormattedCounterArrayW(
            counter: *mut c_void,
            format: u32,
            buf_size: *mut u32,
            item_count: *mut u32,
            item_buf: *mut PdhFmtCounterValueItemW,
        ) -> u32;
        fn PdhCloseQuery(query: *mut c_void) -> u32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn wide_ptr_to_string(ptr: *const u16) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while len < 512 && *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }

    fn parse_pid_from_instance(name: &str) -> Option<u32> {
        let lower = name.to_lowercase();
        let rest = lower.strip_prefix("pid_")?;
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse::<u32>().ok()
    }

    fn parse_engtype(name: &str) -> &str {
        if let Some(idx) = name.to_lowercase().rfind("engtype_") {
            &name[idx + 8..]
        } else {
            ""
        }
    }

    pub struct PdhGpuCollector {
        query: *mut c_void,
        eng_counter: *mut c_void,
        mem_counter: *mut c_void,
    }

    unsafe impl Send for PdhGpuCollector {}

    impl PdhGpuCollector {
        pub fn new() -> Option<Self> {
            unsafe {
                let mut query: *mut c_void = std::ptr::null_mut();
                if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != ERROR_SUCCESS || query.is_null() {
                    return None;
                }
                let mut eng_counter: *mut c_void = std::ptr::null_mut();
                let eng_path = to_wide(r"\GPU Engine(*)\Utilization Percentage");
                let _ = PdhAddEnglishCounterW(query, eng_path.as_ptr(), 0, &mut eng_counter);

                let mut mem_counter: *mut c_void = std::ptr::null_mut();
                let mem_path = to_wide(r"\GPU Process Memory(*)\Dedicated Usage");
                let _ = PdhAddEnglishCounterW(query, mem_path.as_ptr(), 0, &mut mem_counter);

                if eng_counter.is_null() && mem_counter.is_null() {
                    PdhCloseQuery(query);
                    return None;
                }
                // Prime baseline sample for rate counters
                let _ = PdhCollectQueryData(query);
                Some(Self {
                    query,
                    eng_counter,
                    mem_counter,
                })
            }
        }

        pub fn sample(&mut self) -> PdhGpuSample {
            let mut out = PdhGpuSample::default();
            unsafe {
                if PdhCollectQueryData(self.query) != ERROR_SUCCESS {
                    return out;
                }

                // 1. Per-PID & per-engine GPU utilization
                if !self.eng_counter.is_null() {
                    let items = read_counter_array(self.eng_counter);
                    let mut per_pid_engines: HashMap<(u32, String), f32> = HashMap::new();
                    let mut eng_3d = 0.0_f32;
                    let mut eng_copy = 0.0_f32;
                    let mut eng_dec = 0.0_f32;
                    let mut eng_enc = 0.0_f32;

                    for (name, val) in items {
                        let v = (val as f32).clamp(0.0, 100.0);
                        if v < 0.01 {
                            continue;
                        }
                        let et_lower = parse_engtype(&name).to_lowercase();
                        if et_lower.starts_with("3d") {
                            eng_3d += v;
                        } else if et_lower.starts_with("copy") {
                            eng_copy += v;
                        } else if et_lower.contains("decode") {
                            eng_dec += v;
                        } else if et_lower.contains("encode") {
                            eng_enc += v;
                        }
                        if let Some(pid) = parse_pid_from_instance(&name) {
                            let entry = per_pid_engines.entry((pid, et_lower)).or_insert(0.0);
                            *entry = (*entry + v).min(100.0);
                        }
                    }

                    // Like Windows Task Manager: a process's GPU % is its highest active engine utilization
                    for ((pid, _), val) in per_pid_engines {
                        let entry = out.per_pid_gpu_pct.entry(pid).or_insert(0.0);
                        if val > *entry {
                            *entry = val;
                        }
                    }

                    out.engine_3d_pct = eng_3d.min(100.0);
                    out.engine_copy_pct = eng_copy.min(100.0);
                    out.engine_decode_pct = eng_dec.min(100.0);
                    out.engine_encode_pct = eng_enc.min(100.0);
                    out.total_gpu_pct = out
                        .engine_3d_pct
                        .max(out.engine_copy_pct)
                        .max(out.engine_decode_pct)
                        .max(out.engine_encode_pct);
                }

                // 2. Per-PID Dedicated VRAM usage (bytes -> MB)
                if !self.mem_counter.is_null() {
                    let items = read_counter_array(self.mem_counter);
                    for (name, val) in items {
                        if val <= 0.0 {
                            continue;
                        }
                        let mb = val / (1024.0 * 1024.0);
                        out.total_vram_mb += mb;
                        if let Some(pid) = parse_pid_from_instance(&name) {
                            *out.per_pid_vram_mb.entry(pid).or_insert(0.0) += mb;
                        }
                    }
                }
            }
            out
        }
    }

    impl Drop for PdhGpuCollector {
        fn drop(&mut self) {
            if !self.query.is_null() {
                unsafe {
                    PdhCloseQuery(self.query);
                }
            }
        }
    }

    unsafe fn read_counter_array(counter: *mut c_void) -> Vec<(String, f64)> {
        let mut buf_size: u32 = 0;
        let mut count: u32 = 0;
        let st = PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut buf_size,
            &mut count,
            std::ptr::null_mut(),
        );
        if st != PDH_MORE_DATA || buf_size == 0 {
            return Vec::new();
        }
        let mut raw = vec![0u8; buf_size as usize + 64];
        let ptr = raw.as_mut_ptr() as *mut PdhFmtCounterValueItemW;
        let mut bs2 = raw.len() as u32;
        let mut c2: u32 = 0;
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bs2, &mut c2, ptr) != ERROR_SUCCESS {
            return Vec::new();
        }
        let items = std::slice::from_raw_parts(ptr, c2 as usize);
        let mut out = Vec::with_capacity(c2 as usize);
        for it in items {
            if it.fmt_value.c_status == ERROR_SUCCESS {
                let name = wide_ptr_to_string(it.sz_name);
                out.push((name, it.fmt_value.double_value));
            }
        }
        out
    }
}

pub use win_pdh::PdhGpuCollector;

#[derive(Debug, Clone, Default)]
pub struct ExternalSensorDump {
    pub lhm_connected: bool,
    pub temps: Vec<TempReading>,
    pub fans: Vec<FanReading>,
    pub cpu_power_w: Option<f32>,
    pub gpu_power_w: Option<f32>,
    pub battery_pct: Option<f32>,
    pub battery_charging: bool,
}

/// Polls LibreHardwareMonitor/OpenHardwareMonitor WMI (if running), ACPI thermal zones,
/// NVMe/SSD StorageReliabilityCounter temperatures, and Laptop Battery in one hidden PowerShell call.
/// Called at a low cadence (~5s) on a background thread so UI/CPU impact stays near zero.
pub fn query_external_sensors() -> ExternalSensorDump {
    let ps = r#"
$ErrorActionPreference = 'SilentlyContinue'
$lhmFound = $false
foreach ($ns in @('root\LibreHardwareMonitor', 'root\OpenHardwareMonitor')) {
  $sensors = Get-CimInstance -Namespace $ns -ClassName Sensor
  if ($sensors) {
    $lhmFound = $true
    Write-Output "LHM|1"
    foreach ($s in $sensors) {
      if ($s.SensorType -in @('Temperature','Fan','Power') -and $null -ne $s.Value) {
        $n = ($s.Name -replace '[\r\n|]',' ')
        $p = ($s.Parent -replace '[\r\n|]',' ')
        Write-Output "SENS|$($s.SensorType)|$p|$n|$($s.Value)"
      }
    }
    break
  }
}
if (-not $lhmFound) {
  $tz = Get-CimInstance -Namespace root\WMI -ClassName MSAcpi_ThermalZoneTemperature
  foreach ($z in $tz) {
    if ($z.CurrentTemperature -gt 2732 -and $z.CurrentTemperature -lt 4200) {
      $c = [math]::Round(($z.CurrentTemperature / 10.0) - 273.15, 1)
      Write-Output "ACPI|$($z.InstanceName)|$c"
    }
  }
  $tzi = Get-CimInstance -Namespace root\CIMV2 -ClassName Win32_PerfFormattedData_Counters_ThermalZoneInformation
  foreach ($z in $tzi) {
    if ($z.Temperature -gt 273 -and $z.Temperature -lt 420) {
      $c = $z.Temperature - 273
      Write-Output "ACPI|$($z.Name)|$c"
    }
  }
  $fans = Get-CimInstance -Namespace root\CIMV2 -ClassName Win32_Fan
  foreach ($f in $fans) {
    if ($f.DesiredSpeed -gt 0) {
      Write-Output "WFAN|$($f.Name)|$($f.DesiredSpeed)"
    }
  }
}
$disks = Get-PhysicalDisk
foreach ($d in $disks) {
  $rc = Get-StorageReliabilityCounter -PhysicalDisk $d
  if ($rc -and $rc.Temperature -gt 5 -and $rc.Temperature -lt 120) {
    $dn = ($d.FriendlyName -replace '[\r\n|]',' ')
    Write-Output "DISK|$dn|$($rc.Temperature)"
  }
}
$bat = Get-CimInstance -ClassName Win32_Battery | Select-Object -First 1
if ($bat) {
  $chg = if ($bat.BatteryStatus -in @(2,6,7,8,9)) { 1 } else { 0 }
  Write-Output "BAT|$($bat.EstimatedChargeRemaining)|$chg"
}
"#;

    let mut dump = ExternalSensorDump::default();
    let Ok(out) = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return dump;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let parts: Vec<&str> = line.split('|').collect();
        if parts.is_empty() {
            continue;
        }
        match parts[0] {
            "LHM" => dump.lhm_connected = true,
            "SENS" if parts.len() >= 5 => {
                let stype = parts[1];
                let parent = parts[2].to_lowercase();
                let name = parts[3].trim().to_string();
                let Ok(val) = parts[4].trim().parse::<f32>() else {
                    continue;
                };
                let zone = classify_sensor_zone(&parent, &name);
                match stype {
                    "Temperature" if val > 5.0 && val < 130.0 => {
                        dump.temps.push(TempReading {
                            label: name,
                            zone,
                            temp_c: val,
                            measured: true,
                        });
                    }
                    "Fan" if val >= 0.0 && val < 15_000.0 => {
                        dump.fans.push(FanReading {
                            label: name,
                            zone,
                            rpm: Some(val.round() as u32),
                            pct: None,
                            measured: true,
                        });
                    }
                    "Power" if val > 0.0 && val < 1500.0 => {
                        let nl = name.to_lowercase();
                        if zone == SensorZone::Cpu && (nl.contains("package") || nl.contains("total") || dump.cpu_power_w.is_none()) {
                            dump.cpu_power_w = Some(val);
                        } else if zone == SensorZone::Gpu && (nl.contains("package") || nl.contains("board") || dump.gpu_power_w.is_none()) {
                            dump.gpu_power_w = Some(val);
                        }
                    }
                    _ => {}
                }
            }
            "ACPI" if parts.len() >= 3 => {
                if let Ok(c) = parts[2].trim().parse::<f32>() {
                    if c > 5.0 && c < 120.0 {
                        dump.temps.push(TempReading {
                            label: format!("ACPI {}", parts[1].trim()),
                            zone: SensorZone::Motherboard,
                            temp_c: c,
                            measured: true,
                        });
                    }
                }
            }
            "WFAN" if parts.len() >= 3 => {
                if let Ok(rpm) = parts[2].trim().parse::<u32>() {
                    dump.fans.push(FanReading {
                        label: parts[1].trim().to_string(),
                        zone: SensorZone::Case,
                        rpm: Some(rpm),
                        pct: None,
                        measured: true,
                    });
                }
            }
            "DISK" if parts.len() >= 3 => {
                if let Ok(c) = parts[2].trim().parse::<f32>() {
                    dump.temps.push(TempReading {
                        label: format!("SSD: {}", parts[1].trim()),
                        zone: SensorZone::Storage,
                        temp_c: c,
                        measured: true,
                    });
                }
            }
            "BAT" if parts.len() >= 3 => {
                dump.battery_pct = parts[1].trim().parse::<f32>().ok();
                dump.battery_charging = parts[2].trim() == "1";
            }
            _ => {}
        }
    }
    dump
}

fn classify_sensor_zone(parent: &str, name: &str) -> SensorZone {
    let s = format!("{} {}", parent, name.to_lowercase());
    if s.contains("gpu") || s.contains("nvidia") || s.contains("radeon") {
        SensorZone::Gpu
    } else if s.contains("cpu") || s.contains("core") || s.contains("package") {
        SensorZone::Cpu
    } else if s.contains("nvme") || s.contains("ssd") || s.contains("hdd") || s.contains("storage") {
        SensorZone::Storage
    } else if s.contains("vrm") || s.contains("mos") {
        SensorZone::Vrm
    } else if s.contains("psu") {
        SensorZone::Psu
    } else if s.contains("chassis") || s.contains("sys") || s.contains("case") || s.contains("aux") {
        SensorZone::Case
    } else {
        SensorZone::Motherboard
    }
}

/// Builds unified ThermalPowerMetrics combining real measured sensors (`nvidia-smi` + LHM/ACPI/SSD)
/// with clean, transparently-labeled estimates when motherboard drivers don't expose a sensor.
#[allow(clippy::too_many_arguments)]
pub fn build_thermal_power(
    cpu_pct: f32,
    logical_cores: usize,
    gpu_util_pct: f32,
    gpu_temp_c: Option<f32>,
    gpu_fan_pct: Option<f32>,
    gpu_power_w: Option<f32>,
    ext: &ExternalSensorDump,
    prev_session_wh: f64,
    dt_secs: f64,
) -> ThermalPowerMetrics {
    let mut temps: Vec<TempReading> = Vec::new();
    let mut fans: Vec<FanReading> = Vec::new();

    // 1. CPU Temperature (prefer LHM measured -> ACPI -> load-based thermal model)
    let measured_cpu_t = ext
        .temps
        .iter()
        .find(|t| t.zone == SensorZone::Cpu && t.label.to_lowercase().contains("package"))
        .or_else(|| ext.temps.iter().find(|t| t.zone == SensorZone::Cpu))
        .map(|t| t.temp_c);

    let (cpu_temp_c, cpu_temp_measured) = match measured_cpu_t {
        Some(t) => (t, true),
        None => {
            let est = (38.0 + cpu_pct * 0.44).clamp(35.0, 92.0);
            (est, false)
        }
    };
    if !ext.temps.iter().any(|t| t.zone == SensorZone::Cpu) {
        temps.push(TempReading {
            label: "CPU Package".into(),
            zone: SensorZone::Cpu,
            temp_c: cpu_temp_c,
            measured: false,
        });
    }

    // 2. GPU Temperature (nvidia-smi measured or LHM)
    let real_gpu_t = gpu_temp_c.or_else(|| ext.temps.iter().find(|t| t.zone == SensorZone::Gpu).map(|t| t.temp_c));
    if let Some(gt) = real_gpu_t {
        if !ext.temps.iter().any(|t| t.zone == SensorZone::Gpu) {
            temps.push(TempReading {
                label: "GPU Core".into(),
                zone: SensorZone::Gpu,
                temp_c: gt,
                measured: true,
            });
        }
    }

    // Append all measured external temps (LHM, ACPI, NVMe/SSD)
    for t in &ext.temps {
        temps.push(t.clone());
    }

    let mb_temp_c = temps
        .iter()
        .find(|t| t.zone == SensorZone::Motherboard)
        .map(|t| t.temp_c);
    let ssd_temp_c = temps
        .iter()
        .find(|t| t.zone == SensorZone::Storage)
        .map(|t| t.temp_c);

    if mb_temp_c.is_none() {
        temps.push(TempReading {
            label: "Motherboard / VRM".into(),
            zone: SensorZone::Motherboard,
            temp_c: (31.0 + (cpu_pct * 0.10) + (gpu_util_pct * 0.08)).clamp(28.0, 62.0),
            measured: false,
        });
    }

    // 3. Fans (GPU fan from nvidia-smi + LHM measured fans + estimated CPU/Case fans if unexposed)
    let mut gpu_fan_rpm: Option<u32> = ext
        .fans
        .iter()
        .find(|f| f.zone == SensorZone::Gpu)
        .and_then(|f| f.rpm);

    if let Some(fpct) = gpu_fan_pct {
        if gpu_fan_rpm.is_none() {
            gpu_fan_rpm = Some((fpct * 28.0).round() as u32);
        }
        fans.push(FanReading {
            label: "GPU Fan".into(),
            zone: SensorZone::Gpu,
            rpm: gpu_fan_rpm,
            pct: Some(fpct),
            measured: true,
        });
    }
    for f in &ext.fans {
        if !(f.zone == SensorZone::Gpu && gpu_fan_pct.is_some()) {
            fans.push(f.clone());
        }
    }

    let measured_cpu_fan = fans
        .iter()
        .find(|f| f.zone == SensorZone::Cpu)
        .and_then(|f| f.rpm);
    let (cpu_fan_rpm, cpu_fan_measured) = match measured_cpu_fan {
        Some(r) => (r, true),
        None => {
            let est = (750.0 + ((cpu_temp_c - 35.0).max(0.0) * 32.0)).clamp(650.0, 2600.0) as u32;
            fans.push(FanReading {
                label: "CPU Cooler Fan".into(),
                zone: SensorZone::Cpu,
                rpm: Some(est),
                pct: Some(((est as f32 / 2400.0) * 100.0).clamp(20.0, 100.0)),
                measured: false,
            });
            (est, false)
        }
    };

    let measured_case_fan = fans
        .iter()
        .find(|f| f.zone == SensorZone::Case || f.zone == SensorZone::Motherboard)
        .and_then(|f| f.rpm);
    let (case_fan_rpm, case_fan_measured) = match measured_case_fan {
        Some(r) => (r, true),
        None => {
            let load = (cpu_pct.max(gpu_util_pct)) / 100.0;
            let est = (680.0 + load * 920.0) as u32;
            fans.push(FanReading {
                label: "Case Intake / Exhaust".into(),
                zone: SensorZone::Case,
                rpm: Some(est),
                pct: Some(((est as f32 / 1800.0) * 100.0).clamp(25.0, 100.0)),
                measured: false,
            });
            (est, false)
        }
    };

    // 4. Power Draw (GPU real W + CPU real/estimated W + Motherboard/RAM/SSD/Fans base)
    let (gpu_watts, gpu_watts_measured) = match gpu_power_w.or(ext.gpu_power_w) {
        Some(w) => (w, true),
        None => ((8.0 + gpu_util_pct * 0.45), false),
    };

    let (cpu_watts, cpu_watts_measured) = match ext.cpu_power_w {
        Some(w) => (w, true),
        None => {
            // Scale idle/peak wattage gently by logical core count (e.g. 8c ~65W, 16c ~110W, 24c+ ~145W)
            let peak_tdp = (45.0 + (logical_cores as f32 * 4.2)).clamp(35.0, 180.0);
            let idle_w = (peak_tdp * 0.16).clamp(8.0, 28.0);
            let est = idle_w + (peak_tdp - idle_w) * (cpu_pct / 100.0).powf(0.85);
            (est, false)
        }
    };

    let system_misc_watts = if ext.battery_pct.is_some() { 10.0 } else { 26.0 };
    let total_watts = (gpu_watts + cpu_watts + system_misc_watts).max(5.0);
    let session_wh = prev_session_wh + (total_watts as f64) * (dt_secs.max(0.0) / 3600.0);

    let final_mb_temp = mb_temp_c
        .or_else(|| temps.iter().find(|t| t.zone == SensorZone::Motherboard).map(|t| t.temp_c));

    ThermalPowerMetrics {
        temps,
        fans,
        cpu_temp_c,
        cpu_temp_measured,
        gpu_temp_c: real_gpu_t,
        mb_temp_c: final_mb_temp,
        ssd_temp_c,
        cpu_fan_rpm,
        cpu_fan_measured,
        gpu_fan_pct,
        gpu_fan_rpm,
        case_fan_rpm,
        case_fan_measured,
        gpu_watts,
        gpu_watts_measured,
        cpu_watts,
        cpu_watts_measured,
        system_misc_watts,
        total_watts,
        session_wh,
        battery_pct: ext.battery_pct,
        battery_charging: ext.battery_charging,
        lhm_connected: ext.lhm_connected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_thermal_power_estimates_and_wh() {
        let ext = ExternalSensorDump::default();
        let tp = build_thermal_power(
            50.0,
            16,
            40.0,
            Some(62.0),
            Some(45.0),
            Some(120.0),
            &ext,
            3600.0,
            10.0,
        );
        assert!(tp.gpu_watts_measured);
        assert!((tp.gpu_watts - 120.0).abs() < 0.01);
        assert!(tp.total_watts > 150.0);
        assert!(tp.session_wh > 160.0);
        assert!(!tp.temps.is_empty());
        assert!(!tp.fans.is_empty());
    }

    #[test]
    #[ignore]
    fn test_live_pdh_gpu_collector_and_sensors() {
        let mut col = PdhGpuCollector::new().expect("PDH GPU collector init");
        std::thread::sleep(std::time::Duration::from_millis(400));
        let s = col.sample();
        println!(
            "PDH GPU: total={:.1}% (3D={:.1}% Copy={:.1}% Dec={:.1}% Enc={:.1}%) vram={:.1}MB pids_gpu={} pids_vram={}",
            s.total_gpu_pct,
            s.engine_3d_pct,
            s.engine_copy_pct,
            s.engine_decode_pct,
            s.engine_encode_pct,
            s.total_vram_mb,
            s.per_pid_gpu_pct.len(),
            s.per_pid_vram_mb.len(),
        );
        let ext = query_external_sensors();
        println!(
            "External sensors: lhm={} temps={} fans={} battery={:?}",
            ext.lhm_connected,
            ext.temps.len(),
            ext.fans.len(),
            ext.battery_pct,
        );
        for t in &ext.temps {
            println!("  TEMP: {} = {:.1}C", t.label, t.temp_c);
        }
        assert!(s.per_pid_vram_mb.len() > 0 || s.total_vram_mb >= 0.0);
    }
}
