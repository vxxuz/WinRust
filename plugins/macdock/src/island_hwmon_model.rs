//! Pure-Rust Hardware Monitor `2×2` state, drive cycling, byte formatting, GPU PDH aggregation,
//! and strict temperature sanitization for Dynamic Island `Tab #4 / HardwareMonitor = 3` (`R5`, `ADR-10`).
//!
//! Selective logic adaptation from `Rover1218/PixelPerch` 1.3.0 (`src/taskmgr/calc.rs`, MIT),
//! upgraded to match full 64-bit adapter LUIDs `(high, low)` and strict `1.0..=125.0 °C` bounds
//! so unavailable sensors always yield `None` (`"N/A"`), never a fake `0°C`.

use std::collections::HashMap;

/// Lowest temperature reading (°C) accepted as real (blocks fake `0°C` / `273.15 K`).
pub const MIN_VALID_TEMP_C: f32 = 1.0;
/// Highest temperature reading (°C) accepted as real.
pub const MAX_VALID_TEMP_C: f32 = 125.0;
/// NVML call latency (ms) above which an Optimus dGPU is treated as waking/asleep.
pub const GPU_SLOW_MS: u128 = 150;
/// Backoff duration (ms) applied after a slow NVML query.
pub const GPU_BACKOFF_MS: u64 = 30_000;
/// Delay (ms) before the first delta sample after worker prime.
pub const FIRST_SAMPLE_MS: u64 = 300;
/// Steady-state polling interval (ms) for CPU %, GPU %, and RAM while the tab is open.
pub const SAMPLE_MS: u64 = 1_000;
/// Sample CPU/GPU temperatures every N steady ticks (`2_000 ms`).
pub const TEMP_EVERY_TICKS: u32 = 2;
/// Re-enumerate fixed drives every N steady ticks (`5_000 ms`).
pub const DRIVE_EVERY_TICKS: u32 = 5;

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;
const TIB: u64 = 1 << 40;

/// Capacity reading for one fixed Windows drive (`DRIVE_FIXED`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriveInfo {
    /// Uppercase ASCII drive letter (`'A'..='Z'`).
    pub letter: char,
    pub used_bytes: u64,
    pub total_bytes: u64,
}

/// Complete telemetry snapshot pushed from `island-hwmon` to the UI thread.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HwMonSnapshot {
    pub cpu_pct: Option<f32>,
    /// `None` renders as `"N/A"` (never fake zero degrees).
    pub cpu_temp_c: Option<f32>,
    pub gpu_pct: Option<f32>,
    /// `None` renders as `"N/A"` (never fake zero degrees).
    pub gpu_temp_c: Option<f32>,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    /// Fixed drives sorted with `C:` pinned first, then `A..=Z`.
    pub drives: Vec<DriveInfo>,
}

/// Deterministic click-only selector for the bottom-right Disk quadrant.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DriveSelector {
    pub drives: Vec<DriveInfo>,
    pub active_letter: Option<char>,
}

impl DriveSelector {
    /// Creates a selector seeded with an optional persisted drive letter (`'A'..='Z'`).
    pub fn new(preferred: Option<char>) -> Self {
        Self {
            drives: Vec::new(),
            active_letter: preferred.filter(|c| c.is_ascii_uppercase()),
        }
    }

    /// Returns the currently active drive entry, if available.
    pub fn active(&self) -> Option<&DriveInfo> {
        let letter = self.active_letter?;
        self.drives.iter().find(|d| d.letter == letter)
    }

    /// Returns `true` when clicking the Disk card can switch to another drive.
    pub fn can_cycle(&self) -> bool {
        self.drives.len() >= 2
    }

    /// Advances to the next fixed drive (`C: -> D: -> ... -> C:`).
    /// Returns `true` only when the active selection changed.
    pub fn cycle_next(&mut self) -> bool {
        if self.drives.is_empty() {
            self.active_letter = None;
            return false;
        }
        if self.drives.len() == 1 {
            self.active_letter = Some(self.drives[0].letter);
            return false;
        }
        let cur = self
            .active_letter
            .and_then(|ch| self.drives.iter().position(|d| d.letter == ch))
            .unwrap_or(0);
        let next = (cur + 1) % self.drives.len();
        self.active_letter = Some(self.drives[next].letter);
        true
    }

    /// Updates the drive list while keeping the active letter when still present,
    /// otherwise falling back to `C:`, then the first sorted drive, then `None`.
    pub fn reconcile(&mut self, mut new_drives: Vec<DriveInfo>) {
        sort_drives(&mut new_drives);
        if new_drives.is_empty() {
            self.drives.clear();
            self.active_letter = None;
            return;
        }
        let keep = self
            .active_letter
            .filter(|&ch| new_drives.iter().any(|d| d.letter == ch));
        let fallback = new_drives
            .iter()
            .find(|d| d.letter == 'C')
            .or_else(|| new_drives.first())
            .map(|d| d.letter);
        self.active_letter = keep.or(fallback);
        self.drives = new_drives;
    }
}

/// Sorts drives deterministically with `'C'` pinned at index `0`, then `'A'..='Z'` ascending.
pub fn sort_drives(drives: &mut [DriveInfo]) {
    drives.sort_by_key(|d| (d.letter != 'C', d.letter));
}

fn format_one_decimal(val: f64, unit: &str) -> String {
    let raw = format!("{val:.1}");
    let trimmed = raw.strip_suffix(".0").unwrap_or(&raw);
    format!("{trimmed} {unit}")
}

/// Formats byte counts using Windows Explorer binary units (`1024` base), stripping trailing `.0`.
pub fn format_bytes(bytes: u64) -> String {
    if bytes < GIB {
        format!("{:.0} MB", bytes as f64 / MIB as f64)
    } else if bytes < 100 * GIB {
        format_one_decimal(bytes as f64 / GIB as f64, "GB")
    } else if bytes < TIB {
        format!("{:.0} GB", bytes as f64 / GIB as f64)
    } else {
        format_one_decimal(bytes as f64 / TIB as f64, "TB")
    }
}

/// Computes rounded RAM utilization percentage (`0..=100`, `0` when `total == 0`).
pub fn ram_pct(used: u64, total: u64) -> u8 {
    ratio_pct(used, total)
}

/// Computes rounded disk utilization percentage (`0..=100`, `0` when `total == 0`).
pub fn disk_pct(used: u64, total: u64) -> u8 {
    ratio_pct(used, total)
}

fn ratio_pct(used: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    ((used as f64 / total as f64) * 100.0).round().clamp(0.0, 100.0) as u8
}

/// Normalized utilization fraction in `[0.0, 1.0]` (`0.0` when `total == 0`).
pub fn usage_frac(used: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    (used as f64 / total as f64).clamp(0.0, 1.0) as f32
}

/// Computes CPU utilization `%` between two `GetSystemTimes` `(idle, kernel + user)` pairs.
pub fn system_cpu_pct(prev: (u64, u64), cur: (u64, u64)) -> Option<f32> {
    let idle = cur.0.saturating_sub(prev.0);
    let total = cur.1.saturating_sub(prev.1);
    if total == 0 {
        return None;
    }
    Some(((1.0 - idle as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32)
}

fn engine_type(instance: &str) -> Option<&str> {
    instance
        .rsplit_once("_engtype_")
        .map(|(_, t)| t)
        .filter(|t| !t.trim().is_empty())
}

/// Extracts the full `(high, low)` 64-bit adapter LUID from a PDH GPU Engine instance name.
pub fn parse_adapter_luid(name: &str) -> Option<(u32, u32)> {
    let hex = |s: &str| {
        let digits = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
        u32::from_str_radix(digits, 16).ok()
    };
    let mut fields = name.split_once("_luid_")?.1.split('_');
    Some((hex(fields.next()?)?, hex(fields.next()?)?))
}

/// Sums process utilization per `(adapter LUID, engine)` and returns the busiest engine (`0..=100`).
pub fn gpu_percent(instances: &[(String, f64)]) -> Option<f32> {
    let mut engines = HashMap::new();
    for (name, v) in instances {
        if !v.is_finite() || *v < 0.0 {
            continue;
        }
        if let Some(kind) = engine_type(name) {
            let engine = name.split_once("_phys_").map(|(_, tail)| tail);
            *engines.entry((parse_adapter_luid(name), engine.unwrap_or(kind))).or_insert(0.0) += v;
        }
    }
    let busiest = engines.values().copied().reduce(f64::max)?;
    Some(busiest.min(100.0) as f32)
}

/// Returns `true` when any GPU engine on the exact full LUID `(high, low)` has utilization `> 0`.
pub fn luid_busy(instances: &[(String, f64)], luid: (u32, u32)) -> bool {
    instances.iter().any(|(name, v)| {
        v.is_finite()
            && *v > 0.0
            && engine_type(name).is_some()
            && parse_adapter_luid(name) == Some(luid)
    })
}

/// Accepts only finite temperatures within `1.0..=125.0 °C`; rejects `NaN`, `Inf`, and fake `0°C`.
pub fn sanitize_temp_c(temp_c: f32) -> Option<f32> {
    (temp_c.is_finite() && (MIN_VALID_TEMP_C..=MAX_VALID_TEMP_C).contains(&temp_c)).then_some(temp_c)
}

/// Converts deci-Kelvin (`0.1 K`, PDH High Precision Temperature / WMI) to sanitized Celsius.
pub fn deci_kelvin_to_c(dk: f64) -> Option<f32> {
    if !dk.is_finite() || dk <= 0.0 {
        return None;
    }
    sanitize_temp_c((dk / 10.0 - 273.15) as f32)
}

/// Converts Kelvin (PDH Thermal Zone `\Temperature`) to sanitized Celsius.
pub fn kelvin_to_c(k: f64) -> Option<f32> {
    if !k.is_finite() || k <= 0.0 {
        return None;
    }
    sanitize_temp_c((k - 273.15) as f32)
}

/// Formats an optional sanitized temperature as `"{N}°C"` or `"N/A"`.
pub fn format_temp_c(temp_c: Option<f32>) -> String {
    match temp_c.and_then(sanitize_temp_c) {
        Some(t) => format!("{:.0}\u{00B0}C", t.round()),
        None => "N/A".to_string(),
    }
}

/// Color threshold tier for Hardware Monitor linear progress bars (`DSG4-M08`/`M09`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarColorTier {
    /// Unavailable metric (`w = 0`).
    Empty,
    /// `0%–79%`: per-metric accent color.
    Nominal,
    /// `80%–89%`: warning yellow (`#FFD60AFF`).
    Warn,
    /// `90%–100%`: danger red (`#FF453AFF`).
    Danger,
}

/// Maps an optional percentage to its progress-bar threshold tier (aligned to displayed integer `%`).
pub fn bar_color_tier(pct: Option<f32>) -> BarColorTier {
    let Some(p) = pct.filter(|v| v.is_finite()) else {
        return BarColorTier::Empty;
    };
    match p.clamp(0.0, 100.0).round() as u8 {
        0..=79 => BarColorTier::Nominal,
        80..=89 => BarColorTier::Warn,
        _ => BarColorTier::Danger,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drv(letter: char, used: u64, total: u64) -> DriveInfo {
        DriveInfo { letter, used_bytes: used, total_bytes: total }
    }

    #[test]
    fn drive_selector_sorts_cycles_and_reconciles() {
        let mut empty = DriveSelector::default();
        assert!(!empty.cycle_next());
        assert_eq!(empty.active_letter, None);

        let mut sel = DriveSelector::new(Some('D'));
        sel.reconcile(vec![drv('E', 1, 10), drv('C', 2, 10), drv('D', 3, 10), drv('A', 4, 10)]);
        let order: Vec<char> = sel.drives.iter().map(|d| d.letter).collect();
        assert_eq!(order, ['C', 'A', 'D', 'E']);
        assert_eq!(sel.active_letter, Some('D'));
        assert!(sel.can_cycle());

        assert!(sel.cycle_next());
        assert_eq!(sel.active_letter, Some('E'));
        assert!(sel.cycle_next());
        assert_eq!(sel.active_letter, Some('C'));

        // Removing active drive falls back to C:, then first, then None.
        sel.active_letter = Some('E');
        sel.reconcile(vec![drv('D', 3, 10), drv('C', 2, 10)]);
        assert_eq!(sel.active_letter, Some('C'));

        sel.reconcile(vec![drv('F', 1, 10), drv('D', 2, 10)]);
        assert_eq!(sel.active_letter, Some('D'));

        sel.reconcile(vec![drv('C', 1, 10)]);
        assert!(!sel.can_cycle());
        assert!(!sel.cycle_next());
        assert_eq!(sel.active_letter, Some('C'));

        sel.reconcile(Vec::new());
        assert_eq!(sel.active_letter, None);
        assert!(sel.active().is_none());
    }

    #[test]
    fn format_bytes_and_ratios_match_spec() {
        assert_eq!(format_bytes(0), "0 MB");
        assert_eq!(format_bytes((8.4 * GIB as f64).round() as u64), "8.4 GB");
        assert_eq!(format_bytes(16 * GIB), "16 GB");
        assert_eq!(format_bytes(100 * GIB), "100 GB");
        assert_eq!(format_bytes(TIB), "1 TB");
        assert_eq!(format_bytes((1.8 * TIB as f64).round() as u64), "1.8 TB");
        assert_eq!(ram_pct(0, 0), 0);
        assert_eq!(ram_pct(84, 160), 53);
        assert_eq!(disk_pct(10, 100), 10);
        assert_eq!(disk_pct(10, 0), 0);
        assert_eq!(usage_frac(50, 0), 0.0);
        assert_eq!(system_cpu_pct((100, 100), (100, 100)), None);
        assert_eq!(system_cpu_pct((0, 0), (75, 100)), Some(25.0));
    }

    #[test]
    fn gpu_percent_and_full_luid_busy() {
        let inst = [
            ("pid_1_luid_0x00000001_0x00000012_phys_0_eng_0_engtype_3D".into(), 20.0),
            ("pid_2_luid_0x00000001_0x00000012_phys_0_eng_0_engtype_3D".into(), 15.0),
            ("pid_3_luid_0x00000002_0x00000012_phys_0_eng_0_engtype_3D".into(), 0.0),
            ("pid_4_luid_0x00000001_0x00000012_phys_0_eng_0_engtype_3D".into(), f64::NAN),
        ];
        assert_eq!(gpu_percent(&inst), Some(35.0));
        assert!(luid_busy(&inst, (0x1, 0x12)));
        assert!(!luid_busy(&inst, (0x2, 0x12)));
        assert!(!luid_busy(&inst, (0x0, 0x12)));
        assert_eq!(gpu_percent(&[]), None);
    }

    #[test]
    fn sanitize_temp_blocks_zero_and_out_of_range() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0, 0.0, 0.9, 125.1] {
            assert_eq!(sanitize_temp_c(bad), None, "expected None for {bad}");
        }
        assert_eq!(sanitize_temp_c(1.0), Some(1.0));
        assert_eq!(sanitize_temp_c(58.0), Some(58.0));
        assert_eq!(sanitize_temp_c(125.0), Some(125.0));
        assert_eq!(deci_kelvin_to_c(2731.5), None);
        assert_eq!(deci_kelvin_to_c(0.0), None);
        assert!(deci_kelvin_to_c(3311.5).is_some_and(|t| (t - 58.0).abs() < 0.05));
        assert_eq!(kelvin_to_c(273.15), None);
        assert!(kelvin_to_c(319.15).is_some_and(|t| (t - 46.0).abs() < 0.05));
        assert_eq!(format_temp_c(None), "N/A");
        assert_eq!(format_temp_c(Some(0.0)), "N/A");
        assert_eq!(format_temp_c(Some(58.4)), "58\u{00B0}C");
    }

    #[test]
    fn bar_color_tier_thresholds() {
        assert_eq!(bar_color_tier(None), BarColorTier::Empty);
        assert_eq!(bar_color_tier(Some(f32::NAN)), BarColorTier::Empty);
        assert_eq!(bar_color_tier(Some(0.0)), BarColorTier::Nominal);
        assert_eq!(bar_color_tier(Some(79.4)), BarColorTier::Nominal);
        assert_eq!(bar_color_tier(Some(80.0)), BarColorTier::Warn);
        assert_eq!(bar_color_tier(Some(89.4)), BarColorTier::Warn);
        assert_eq!(bar_color_tier(Some(90.0)), BarColorTier::Danger);
        assert_eq!(bar_color_tier(Some(100.0)), BarColorTier::Danger);
    }
}
