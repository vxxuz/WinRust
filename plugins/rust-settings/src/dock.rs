//! MacDock settings integration inside WinRust Settings (`%APPDATA%\MacDock\config.json`).
//! Reads and writes MacDock's config atomically while preserving unknown keys (`Pinned`, `Widgets`,
//! `IconOverrides`, `Recent`), then notifies the running MacDock (`topbar.exe`) via the registered
//! `MacDockConfigChanged` Win32 message so changes apply live immediately.

use serde_json::{json, Map, Value};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, HWND_BROADCAST, PostMessageW, RegisterWindowMessageW,
};

pub const AUTO_HIDE_MODES: [&str; 3] = ["Always", "Smart", "Off"];
pub const TINTS: [&str; 5] = ["none", "auto", "dark", "light", "color"];
pub const TINT_COLORS: [&str; 5] = ["blue", "purple", "pink", "orange", "green"];
pub const TINT_STRENGTHS: [f64; 8] = [0.0, 0.15, 0.25, 0.35, 0.50, 0.65, 0.80, 1.0];
pub const ICON_SIZES: [f64; 9] = [32.0, 40.0, 48.0, 52.0, 56.0, 64.0, 72.0, 84.0, 96.0];
pub const MAGNIFIES: [f64; 8] = [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0];
pub const DOCK_GAPS: [f64; 8] = [0.0, 4.0, 6.0, 8.0, 12.0, 16.0, 20.0, 24.0];
pub const HIDE_DELAYS: [f64; 7] = [0.0, 150.0, 350.0, 500.0, 750.0, 1000.0, 1500.0];
pub const HIDE_SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.5, 2.0, 3.0];
pub const CLOCK_FORMATS: [&str; 3] = ["auto", "24h", "12h"];
pub const HOTKEY_MODES: [&str; 4] = ["auto", "alt_space", "ctrl_alt_space", "disabled"];
pub const LAUNCHPAD_STYLES: [&str; 2] = ["apps", "classic"];
pub const LANGUAGES: [(&str, &str); 4] = [
    ("auto", "Auto"),
    ("en", "English"),
    ("id", "Indonesia"),
    ("zh-CN", "简体中文"),
];

pub fn config_dir() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("MacDock")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

fn read_map() -> Map<String, Value> {
    std::fs::read_to_string(config_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

fn write_map(map: &Map<String, Value>) {
    let dir = config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = config_path();
    let tmp = dir.join("config.json.tmp");
    if let Ok(s) = serde_json::to_string_pretty(&Value::Object(map.clone())) {
        if std::fs::write(&tmp, &s).is_ok() && std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            let _ = std::fs::write(&path, &s);
        }
    }
    notify_macdock();
}

fn wm_config_changed() -> u32 {
    static MSG_ID: AtomicU32 = AtomicU32::new(0);
    let cur = MSG_ID.load(Ordering::Relaxed);
    if cur != 0 {
        return cur;
    }
    let name: Vec<u16> = "MacDockConfigChanged\0".encode_utf16().collect();
    let id = unsafe { RegisterWindowMessageW(name.as_ptr()) };
    MSG_ID.store(id, Ordering::Relaxed);
    id
}

pub fn notify_macdock() {
    let msg = wm_config_changed();
    if msg == 0 {
        return;
    }
    let cls: Vec<u16> = "topbar\0".encode_utf16().collect();
    unsafe {
        let hwnd = FindWindowW(cls.as_ptr(), std::ptr::null());
        if !hwnd.is_null() {
            PostMessageW(hwnd, msg, 0, 0);
        }
        PostMessageW(HWND_BROADCAST, msg, 0, 0);
    }
}

fn edit(f: impl FnOnce(&mut Map<String, Value>)) {
    let mut m = read_map();
    f(&mut m);
    write_map(&m);
}

pub fn get_bool(key: &str, default: bool) -> bool {
    read_map().get(key).and_then(Value::as_bool).unwrap_or(default)
}

pub fn set_bool(key: &str, val: bool) {
    edit(|m| {
        m.insert(key.into(), json!(val));
    });
}

pub fn get_str(key: &str, default: &str) -> String {
    read_map()
        .get(key)
        .and_then(Value::as_str)
        .map(String::from)
        .unwrap_or_else(|| default.to_string())
}

pub fn set_str(key: &str, val: &str) {
    edit(|m| {
        m.insert(key.into(), json!(val));
    });
}

pub fn get_f64(key: &str, default: f64) -> f64 {
    read_map()
        .get(key)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .unwrap_or(default)
}

pub fn set_f64(key: &str, val: f64) {
    edit(|m| {
        m.insert(key.into(), json!(val));
    });
}

/// Effective auto-hide mode string (`"Always"` | `"Smart"` | `"Off"`). Default is `"Always"`.
pub fn auto_hide_mode() -> String {
    let m = read_map();
    if let Some(raw) = m.get("AutoHideMode").and_then(Value::as_str) {
        return match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "0" | "false" => "Off".into(),
            "smart" | "2" => "Smart".into(),
            _ => "Always".into(),
        };
    }
    if let Some(b) = m.get("AutoHide").and_then(Value::as_bool) {
        return if b { "Always".into() } else { "Off".into() };
    }
    "Always".into()
}

pub fn set_auto_hide_mode(mode: &str) {
    let norm = match mode {
        "Off" => "Off",
        "Smart" => "Smart",
        _ => "Always",
    };
    let enabled = norm != "Off";
    edit(|m| {
        m.insert("AutoHideMode".into(), json!(norm));
        m.insert("AutoHide".into(), json!(enabled));
    });
}

pub fn light_mode() -> bool {
    get_bool("LightMode", false)
}

pub fn set_light_mode(on: bool) {
    set_bool("LightMode", on);
    let target = if on {
        winrust_common::style::Style::Win11Light
    } else {
        winrust_common::style::Style::Win11Dark
    };
    winrust_common::style::set_style(target);
}

pub fn clock_format() -> String {
    let v = get_str("ClockFormat", "auto");
    if CLOCK_FORMATS.contains(&v.as_str()) {
        v
    } else {
        "auto".into()
    }
}

pub fn set_clock_format(fmt: &str) {
    let norm = if CLOCK_FORMATS.contains(&fmt) { fmt } else { "auto" };
    set_str("ClockFormat", norm);
}

pub fn clock_seconds() -> bool {
    get_bool("ClockSeconds", false)
}

pub fn clock_show_date() -> bool {
    get_bool("ClockShowDate", true)
}

pub fn nearest_idx(list: &[f64], val: f64) -> usize {
    list.iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - val).abs().total_cmp(&(*b - val).abs()))
        .map(|(i, _)| i)
        .unwrap_or(0)
}

pub fn open_datetime_settings() {
    winrust_common::settings::open("ms-settings:dateandtime");
}

pub fn open_config_file() {
    let path = config_path();
    if !path.is_file() {
        let mut m = read_map();
        apply_defaults(&mut m);
        write_map(&m);
    }
    let _ = Command::new("notepad.exe")
        .arg(&path)
        .stdin(Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn();
}

pub fn restart_macdock() -> bool {
    let mut candidates = Vec::new();
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(pf).join("topbar").join("topbar.exe"));
    }
    if let Ok(me) = std::env::current_exe() {
        if let Some(dir) = me.parent() {
            candidates.push(dir.join("topbar.exe"));
        }
    }
    for exe in candidates {
        if exe.is_file() {
            if Command::new(&exe)
                .arg("--restart")
                .stdin(Stdio::null())
                .creation_flags(0x0800_0000)
                .spawn()
                .is_ok()
            {
                return true;
            }
        }
    }
    false
}

fn apply_defaults(m: &mut Map<String, Value>) {
    m.insert("AutoHide".into(), json!(true));
    m.insert("AutoHideMode".into(), json!("Always"));
    m.insert("LightMode".into(), json!(false));
    m.insert("ClockFormat".into(), json!("auto"));
    m.insert("ClockSeconds".into(), json!(false));
    m.insert("ClockShowDate".into(), json!(true));
    m.insert("IconSize".into(), json!(52.0));
    m.insert("Magnify".into(), json!(1.75));
    m.insert("DockGap".into(), json!(6.0));
    m.insert("HideTaskbar".into(), json!(true));
    m.insert("MenuBar".into(), json!(true));
    m.insert("MenuBarSolidWhenMaximized".into(), json!(false));
    m.insert("Genie".into(), json!(true));
    m.insert("IconTiles".into(), json!(true));
    m.insert("Badges".into(), json!(true));
    m.insert("TrayIcons".into(), json!(true));
    m.insert("ShowRecents".into(), json!(false));
    m.insert("WindowFan".into(), json!(true));
    m.insert("WinKeySpotlight".into(), json!(false));
    m.insert("DownloadsStack".into(), json!(false));
    m.insert("DockBatteries".into(), json!(false));
    m.insert("BatteryPercent".into(), json!(false));
    m.insert("SecondaryDocks".into(), json!(true));
    m.insert("AppSwitcher".into(), json!(true));
    m.insert("SwitcherThisScreen".into(), json!(false));
    m.insert("SwitcherPerWindow".into(), json!(false));
    m.insert("AutoHideDelay".into(), json!(350.0));
    m.insert("AutoHideSpeed".into(), json!(1.0));
    m.insert("ReduceMotion".into(), json!(false));
    m.insert("LiveGlass".into(), json!(true));
    m.insert("LaunchBounce".into(), json!(true));
    m.insert("DockTint".into(), json!("none"));
    m.insert("DockTintColor".into(), json!("blue"));
    m.insert("DockTintStrength".into(), json!(0.35));
    m.insert("Language".into(), json!("auto"));
    m.insert("LaunchpadStyle".into(), json!("apps"));
    m.insert("SpotlightHotkeyMode".into(), json!("auto"));
}

/// Resets MacDock appearance, behavior, and clock keys to defaults while preserving `Pinned`, `IconOverrides`, `Widgets`, and `Recent`.
pub fn reset_defaults() {
    edit(apply_defaults);
    winrust_common::style::set_style(winrust_common::style::Style::Win11Dark);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_preserve_extra_keys_and_enable_auto_hide() {
        let mut m = Map::new();
        m.insert("Pinned".into(), json!(["custom.exe"]));
        m.insert("Widgets".into(), json!({"Columns": 2}));
        apply_defaults(&mut m);
        assert_eq!(m.get("AutoHide"), Some(&json!(true)));
        assert_eq!(m.get("AutoHideMode"), Some(&json!("Always")));
        assert_eq!(m.get("LightMode"), Some(&json!(false)));
        assert_eq!(m.get("ClockFormat"), Some(&json!("auto")));
        assert_eq!(m.get("ClockSeconds"), Some(&json!(false)));
        assert_eq!(m.get("ClockShowDate"), Some(&json!(true)));
        assert_eq!(m.get("Pinned"), Some(&json!(["custom.exe"])));
        assert_eq!(m.get("Widgets"), Some(&json!({"Columns": 2})));
    }

    #[test]
    fn nearest_idx_picks_closest_step() {
        assert_eq!(nearest_idx(&ICON_SIZES, 52.0), 3);
        assert_eq!(nearest_idx(&ICON_SIZES, 50.0), 2);
        assert_eq!(nearest_idx(&MAGNIFIES, 1.75), 3);
        assert_eq!(nearest_idx(&HIDE_DELAYS, 350.0), 2);
    }
}
