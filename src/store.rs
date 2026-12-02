use crate::theme::{FontPreset, ThemeKind};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    Ja,
    En,
}

impl Default for Language {
    fn default() -> Self {
        Self::Ja
    }
}

impl Language {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Ja => "日本語",
            Self::En => "English",
        }
    }

    pub fn is_ja(&self) -> bool {
        matches!(self, Self::Ja)
    }

    pub fn all() -> &'static [Language] {
        &[Self::Ja, Self::En]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChassisFormFactor {
    Auto,
    DesktopAtx,
    Laptop,
    MacMini,
    MacStudio,
    MacPro,
    IMac,
    MacBookPro,
    MacBookAir,
}

impl Default for ChassisFormFactor {
    fn default() -> Self {
        Self::Auto
    }
}

impl ChassisFormFactor {
    pub fn resolve(self) -> Self {
        #[cfg(not(target_os = "macos"))]
        {
            match self {
                Self::Auto => crate::hardware::detect_default_chassis_form(),
                Self::DesktopAtx | Self::Laptop => self,
                _ => crate::hardware::detect_default_chassis_form(),
            }
        }
        #[cfg(target_os = "macos")]
        {
            match self {
                Self::Auto => crate::hardware::detect_default_chassis_form(),
                other => other,
            }
        }
    }

    pub fn label(&self, ja: bool) -> &'static str {
        if ja {
            match self {
                Self::Auto => "自動判定",
                Self::DesktopAtx => "デスクトップ (ATX)",
                Self::Laptop => "ノート PC",
                Self::MacMini => "Mac mini",
                Self::MacStudio => "Mac Studio",
                Self::MacPro => "Mac Pro",
                Self::IMac => "iMac",
                Self::MacBookPro => "MacBook Pro",
                Self::MacBookAir => "MacBook Air",
            }
        } else {
            match self {
                Self::Auto => "AUTO",
                Self::DesktopAtx => "DESKTOP ATX",
                Self::Laptop => "LAPTOP",
                Self::MacMini => "MAC MINI",
                Self::MacStudio => "MAC STUDIO",
                Self::MacPro => "MAC PRO",
                Self::IMac => "IMAC",
                Self::MacBookPro => "MACBOOK PRO",
                Self::MacBookAir => "MACBOOK AIR",
            }
        }
    }

    pub fn all() -> &'static [ChassisFormFactor] {
        #[cfg(target_os = "macos")]
        {
            &[
                Self::Auto,
                Self::MacMini,
                Self::MacStudio,
                Self::MacPro,
                Self::IMac,
                Self::MacBookPro,
                Self::MacBookAir,
            ]
        }
        #[cfg(not(target_os = "macos"))]
        {
            &[Self::Auto, Self::DesktopAtx, Self::Laptop]
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PerfVizMode {
    #[serde(alias = "Chassis")]
    Overview,
    Cores,
    Memory,
    #[serde(alias = "GpuIo")]
    Gpu,
    Io,
    ThermalsPower,
}

impl PerfVizMode {
    pub fn label(&self, ja: bool) -> &'static str {
        if ja {
            match self {
                Self::Overview => "01 概要",
                Self::Cores => "02 コア別",
                Self::Memory => "03 メモリ",
                Self::Gpu => "04 GPU",
                Self::Io => "05 I/O",
                Self::ThermalsPower => "06 温度・電力",
            }
        } else {
            match self {
                Self::Overview => "01 OVERVIEW",
                Self::Cores => "02 CORES",
                Self::Memory => "03 MEMORY",
                Self::Gpu => "04 GPU",
                Self::Io => "05 I/O",
                Self::ThermalsPower => "06 THERMALS & PWR",
            }
        }
    }

    pub fn cutout(&self) -> &'static str {
        match self {
            Self::Overview => "OVERVIEW",
            Self::Cores => "CORES",
            Self::Memory => "MEMORY",
            Self::Gpu => "GPU",
            Self::Io => "I/O",
            Self::ThermalsPower => "THERMALS & POWER",
        }
    }

    pub fn all() -> &'static [PerfVizMode] {
        &[
            Self::Overview,
            Self::Cores,
            Self::Memory,
            Self::Gpu,
            Self::Io,
            Self::ThermalsPower,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RefreshRate {
    Ms500,
    Sec1,
    Sec2,
    Sec5,
    Paused,
}

impl RefreshRate {
    pub fn label(&self, ja: bool) -> &'static str {
        match self {
            Self::Ms500 => "0.5秒",
            Self::Sec1 => "1秒",
            Self::Sec2 => "2秒",
            Self::Sec5 => "5秒",
            Self::Paused => if ja { "一時停止" } else { "PAUSED" },
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            Self::Ms500 => "0.5s",
            Self::Sec1 => "1s",
            Self::Sec2 => "2s",
            Self::Sec5 => "5s",
            Self::Paused => "PAUSE",
        }
    }

    pub fn duration(&self) -> Option<Duration> {
        match self {
            Self::Ms500 => Some(Duration::from_millis(500)),
            Self::Sec1 => Some(Duration::from_secs(1)),
            Self::Sec2 => Some(Duration::from_secs(2)),
            Self::Sec5 => Some(Duration::from_secs(5)),
            Self::Paused => None,
        }
    }

    pub fn all() -> &'static [RefreshRate] {
        &[
            Self::Ms500,
            Self::Sec1,
            Self::Sec2,
            Self::Sec5,
            Self::Paused,
        ]
    }
}

fn default_true() -> bool {
    true
}

fn default_freeze_threshold_ms() -> u64 {
    80
}

fn default_electricity_yen_per_kwh() -> f32 {
    31.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub language: Language,
    pub theme: ThemeKind,
    pub font_preset: FontPreset,
    pub perf_mode: PerfVizMode,
    pub refresh_rate: RefreshRate,
    pub confirm_before_kill: bool,
    pub always_on_top: bool,
    pub privacy_mask: bool,
    pub cpu_alert_pct: f32,
    pub ram_alert_pct: f32,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default = "default_freeze_threshold_ms")]
    pub freeze_threshold_ms: u64,
    #[serde(default = "default_electricity_yen_per_kwh")]
    pub electricity_yen_per_kwh: f32,
    #[serde(default)]
    pub chassis_form: ChassisFormFactor,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: Language::Ja,
            theme: ThemeKind::Noir,
            font_preset: FontPreset::IbmPlex,
            perf_mode: PerfVizMode::Overview,
            refresh_rate: RefreshRate::Sec1,
            confirm_before_kill: true,
            always_on_top: false,
            privacy_mask: false,
            cpu_alert_pct: 85.0,
            ram_alert_pct: 88.0,
            auto_check_updates: true,
            freeze_threshold_ms: 80,
            electricity_yen_per_kwh: 31.0,
            chassis_form: ChassisFormFactor::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PersistedStore {
    pub settings: AppSettings,
    pub pinned_names: HashSet<String>,
}

impl PersistedStore {
    pub fn storage_path() -> PathBuf {
        let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        base.join("taskscope").join("state.json")
    }

    pub fn load() -> Self {
        let path = Self::storage_path();
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(parsed) = serde_json::from_str::<Self>(&text) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::storage_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(&path, json);
        }
    }
}
