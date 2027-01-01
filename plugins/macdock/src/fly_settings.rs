//! MacDock Settings (`DSG4-M09`): 1:1 immediate-mode floating window (`868×648` DIP
//! inside `900×680` viewport, radius `18` DIP, sidebar `212` DIP, content cards `620` DIP).
//!
//! Live settings apply immediately via `Ev::Settings(Change::Set(..))` and persist atomically to
//! `%APPDATA%\MacDock\config.json`. Startup-only settings (`MenuBar`, `DesktopWidgets`,
//! `AppSwitcher`, `ClaudeOAuth`) surface the WCAG AA `#0A84FF` "Restart MacDock" banner wired to
//! `winrust_adapter::trigger_restart_handoff()`.

use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::config::{self, Config};
use crate::flyout::{white, Cmd, Content, Ui, ACCENT, MARGIN, WM_FLY_DATA};
use crate::i18n::{t, LANGUAGES};
use crate::visual_tokens::{
    motion_policy, MotionPolicy, SETTINGS_LANG_CARD_H_DIP, SETTINGS_MENUBAR_BAT_ROW_H_DIP,
    SETTINGS_MENUBAR_CARD_H_DIP,
};
use crate::winrust_adapter::{
    self, ActiveChord, AdapterTelemetry, HotkeyResolution, SpotlightHotkeyMode,
};
use crate::{push, Ev};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, PostMessageW, SetMenuInfo, TrackPopupMenu,
    MENUINFO, MF_CHECKED, MF_STRING, MIM_MAXHEIGHT, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    IconSize,
    Magnify,
    AutoHide,
    Recents,
    WindowFan,
    Downloads,
    Batteries,
    Tiles,
    Badges,
    HideTaskbar,
    MenuBar,
    Widgets,
    Switcher,
    ThisScreen,
    PerWindow,
    WinSpotlight,
    BatteryPct,
    SecondaryDocks,
    AiUsage,
    ClaudeOAuth,
    TrayIcons,
    Genie,
    GenieMs,
    MagnifySpeed,
    HideDelay,
    HideSpeed,
    ReduceMotion,
    LiveGlass,
    LaunchBounce,
    /// Index into `config::TINTS`.
    DockTint,
    /// Index into `config::TINT_COLORS` (or `CUSTOM_RGB + 0xRRGGBB`).
    DockTintColor,
    DockTintStrength,
    /// Gap between the dock and the bottom of the screen, in DIPs.
    DockGap,
    /// `0` auto, `1` English, `2` Indonesian, `3` Simplified Chinese.
    Language,
    InterfaceFont,
    /// `0` Apps window, `1` classic full-screen Launchpad.
    LaunchpadStyle,
    /// Menu bar turns solid while a maximized window sits beneath it.
    MenuBarSolid,
    /// WinRust Spotlight hotkey mode (`0` auto, `1` alt_space, `2` ctrl_alt_space, `3` disabled).
    SpotlightHotkeyMode,
    /// Bright Light Mode appearance for MacDock UI (Settings, Dock glass, Menu Bar).
    LightMode,
    /// Clock format (`0` auto, `1` 24-hour, `2` 12-hour).
    ClockFormat,
    /// Show seconds in the clock (`14:05:32`).
    ClockSeconds,
    /// Show date alongside the clock.
    ClockShowDate,
}

pub enum Change {
    /// A switch (0/1), slider value, or choice index; `done` is false while dragging a slider.
    Set(Key, f64, bool),
    ResetAnimations,
    /// Restores safe WinRust defaults while keeping pinned apps, overrides, and privacy OFF.
    ResetAll,
    Restart,
    OpenConfig,
    OpenDateTime,
    Open,
    /// Opens Edit Widgets with tile index (`usize::MAX` for none).
    EditWidgets(usize),
}

// Canonical geometry constants locked 1:1 to DSG4-M09 (868×648 DIP frame).
pub const FRAME_W: f32 = 868.0;
pub const FRAME_H: f32 = 648.0;
pub const TITLEBAR_H: f32 = 48.0;
pub const SIDEBAR_W: f32 = 212.0;
pub const CONTENT_X: f32 = 232.0;
pub const CARD_W: f32 = 620.0;
pub const CARD_R: f32 = 12.0;
pub const TOGGLE_W: f32 = 38.0;
pub const TOGGLE_H: f32 = 20.0;
pub const WIN10_TINT_FLOOR: f64 = 0.88;

// Exact WCAG 2.2 AA verified palette (dsg4_sa4-a11y-dpi-copy-matrix.md §2.1).
const COL_SIDEBAR_BG: (u8, u8, u8, u8) = (0x16, 0x16, 0x19, 0xEB);
const COL_TITLEBAR_BG: (u8, u8, u8, u8) = (0x26, 0x26, 0x2B, 0xFF);
const COL_CARD_BG: (u8, u8, u8, u8) = (0x24, 0x24, 0x29, 0xFF);
const COL_CARD_BORDER: (u8, u8, u8, u8) = (0x3A, 0x3A, 0x42, 0xFF);
const COL_SIDE_CARD_BG: (u8, u8, u8, u8) = (0x22, 0x22, 0x27, 0xFF);
const COL_SEG_BG: (u8, u8, u8, u8) = (0x18, 0x18, 0x1C, 0xFF);
const COL_INK_PRIMARY: (u8, u8, u8, u8) = (0xF5, 0xF5, 0xF7, 0xFF);
const COL_INK_SUBTITLE: (u8, u8, u8, u8) = (0xB2, 0xB2, 0xBC, 0xFF);
const COL_INK_SECONDARY: (u8, u8, u8, u8) = (0xA6, 0xA6, 0xB0, 0xFF);
const COL_INK_SIDE_HEADER: (u8, u8, u8, u8) = (0x9E, 0x9E, 0xA8, 0xFF);
const COL_INK_SIDE_TAB: (u8, u8, u8, u8) = (0xC4, 0xC4, 0xCC, 0xFF);
const COL_INK_SIDE_TAG: (u8, u8, u8, u8) = (0x8C, 0x8C, 0x96, 0xFF);
const COL_INK_SEG: (u8, u8, u8, u8) = (0xC8, 0xC8, 0xD2, 0xFF);
const COL_ACCENT_BLUE: (u8, u8, u8, u8) = (0x0A, 0x84, 0xFF, 0xFF);
const COL_INK_ON_BLUE: (u8, u8, u8, u8) = (0x05, 0x0C, 0x18, 0xFF);
const COL_GREEN: (u8, u8, u8, u8) = (0x30, 0xD1, 0x58, 0xFF);
const COL_GREEN_BG: (u8, u8, u8, u8) = (0x18, 0x30, 0x22, 0xFF);
const COL_GREEN_INK: (u8, u8, u8, u8) = (0x7B, 0xF0, 0x9B, 0xFF);
const COL_UPDATE_BG: (u8, u8, u8, u8) = (0x1A, 0x29, 0x20, 0xFF);
const COL_UPDATE_BODY: (u8, u8, u8, u8) = (0xD5, 0xF5, 0xDE, 0xFF);
const COL_UPDATE_MONO: (u8, u8, u8, u8) = (0x9B, 0xD6, 0xAC, 0xFF);
const COL_UPDATE_BADGE_INK: (u8, u8, u8, u8) = (0x05, 0x17, 0x0B, 0xFF);
const COL_UPDATE_OFF_BG: (u8, u8, u8, u8) = (0x23, 0x33, 0x2A, 0xFF);
const COL_UPDATE_OFF_INK: (u8, u8, u8, u8) = (0x8B, 0xF5, 0xA8, 0xFF);
const COL_WARN_BG: (u8, u8, u8, u8) = (0x36, 0x2B, 0x0C, 0xFF);
const COL_WARN_BORDER: (u8, u8, u8, u8) = (0xFF, 0xD6, 0x0A, 0xA0);
const COL_WARN_INK: (u8, u8, u8, u8) = (0xFF, 0xE6, 0x6D, 0xFF);
const COL_INFO_BG: (u8, u8, u8, u8) = (0x16, 0x26, 0x38, 0xFF);
const COL_INFO_INK: (u8, u8, u8, u8) = (0xE8, 0xF2, 0xFF, 0xFF);
const COL_READOUT_BG: (u8, u8, u8, u8) = (0x17, 0x2A, 0x40, 0xFF);
const COL_READOUT_INK: (u8, u8, u8, u8) = (0x8A, 0xC4, 0xFF, 0xFF);
const COL_CHIP_BG: (u8, u8, u8, u8) = (0x1C, 0x27, 0x36, 0xFF);
const COL_CHIP_INK: (u8, u8, u8, u8) = (0x9A, 0xCC, 0xFF, 0xFF);
const COL_DANGER_BG: (u8, u8, u8, u8) = (0x38, 0x1E, 0x21, 0xFF);
const COL_DANGER_BORDER: (u8, u8, u8, u8) = (0xFF, 0x45, 0x3A, 0xB3);
const COL_DANGER_INK: (u8, u8, u8, u8) = (0xFF, 0xB4, 0xAE, 0xFF);
const COL_ERR_RED: (u8, u8, u8, u8) = (0xFF, 0x45, 0x3A, 0xFF);
const COL_BTN_SEC_BG: (u8, u8, u8, u8) = (0x2E, 0x2E, 0x35, 0xFF);
const COL_BTN_SEC_HOV: (u8, u8, u8, u8) = (0x38, 0x38, 0x42, 0xFF);
const COL_BTN_SEC_BORDER: (u8, u8, u8, u8) = (0x50, 0x50, 0x5A, 0xFF);
const COL_TOGGLE_OFF: (u8, u8, u8, u8) = (0x46, 0x46, 0x4F, 0xFF);
const COL_TRACK_BG: (u8, u8, u8, u8) = (0x3D, 0x3D, 0x45, 0xFF);
const COL_FOCUS_RING: (u8, u8, u8, u8) = (0x8A, 0xC4, 0xFF, 0xFF);

const STYLES: [&str; 2] = ["apps", "classic"];
const STYLE_NAMES: [&str; 2] = ["Apps window", "Full screen"];
const TINT_NAMES: [&str; 5] = ["None", "Auto", "Dark", "Light", "Colour"];
const HOTKEY_MODE_NAMES: [&str; 4] = ["Auto", "Alt+Space", "Ctrl+Alt+Space", "Disabled"];
const CLOCK_FORMAT_NAMES: [&str; 3] = ["Auto", "24-hour", "12-hour"];
const CHOICES: [Key; 5] = [
    Key::LaunchpadStyle,
    Key::DockTint,
    Key::DockTintColor,
    Key::SpotlightHotkeyMode,
    Key::ClockFormat,
];
const TINT_CUSTOM: usize = 5;
const CUSTOM_RGB: f64 = 1000.0;

const fn rgba4(c: [u8; 4]) -> (u8, u8, u8, u8) {
    (c[0], c[1], c[2], c[3])
}

// Unified with `crate::visual_tokens` (`v3.1.0`, M-D8 Panel C)
pub const SETTINGS_DIAG_CARD_RECT_DIP: [f32; 4] = crate::visual_tokens::SETTINGS_DIAG_CARD_RECT_DIP;
const COL_DIAG_OK_BG: (u8, u8, u8, u8) = rgba4(crate::visual_tokens::COLOR_SETTINGS_DIAG_OK_BG);
const COL_DIAG_OK_BORDER: (u8, u8, u8, u8) = rgba4(crate::visual_tokens::COLOR_SETTINGS_DIAG_OK_BORDER);
const COL_DIAG_OK_INK: (u8, u8, u8, u8) = rgba4(crate::visual_tokens::COLOR_SETTINGS_DIAG_OK_INK);
const COL_DIAG_WARN_BG: (u8, u8, u8, u8) = rgba4(crate::visual_tokens::COLOR_SETTINGS_DIAG_WARN_BG);
const COL_DIAG_WARN_BORDER: (u8, u8, u8, u8) = rgba4(crate::visual_tokens::COLOR_SETTINGS_DIAG_WARN_BORDER);
const COL_DIAG_WARN_INK: (u8, u8, u8, u8) = rgba4(crate::visual_tokens::COLOR_SETTINGS_DIAG_WARN_INK);
const COL_DIAG_ERR_BG: (u8, u8, u8, u8) = rgba4(crate::visual_tokens::COLOR_SETTINGS_DIAG_ERR_BG);
const COL_DIAG_ERR_BORDER: (u8, u8, u8, u8) = rgba4(crate::visual_tokens::COLOR_SETTINGS_DIAG_ERR_BORDER);
const COL_DIAG_ERR_INK: (u8, u8, u8, u8) = rgba4(crate::visual_tokens::COLOR_SETTINGS_DIAG_ERR_INK);
const COL_DIAG_LOAD_BG: (u8, u8, u8, u8) = rgba4(crate::visual_tokens::COLOR_SETTINGS_DIAG_LOAD_BG);
const COL_DIAG_LOAD_BORDER: (u8, u8, u8, u8) = rgba4(crate::visual_tokens::COLOR_SETTINGS_DIAG_LOAD_BORDER);
const COL_DIAG_LOAD_INK: (u8, u8, u8, u8) = rgba4(crate::visual_tokens::COLOR_SETTINGS_DIAG_LOAD_INK);
const COL_DIAG_BTN_BORDER: (u8, u8, u8, u8) = rgba4(crate::visual_tokens::COLOR_SETTINGS_DIAG_BTN_BORDER);

const ID_RESTART: u32 = 100;
const ID_CONFIG: u32 = 101;
const ID_RESET: u32 = 102;
const ID_RESET_ALL: u32 = 103;
const ID_WIDGETS: u32 = 104;
const ID_RESET_CONFIRM: u32 = 105;
const ID_RESET_CANCEL: u32 = 106;
const ID_CUSTOM_HEX: u32 = 107;
const ID_DIAG_TOGGLE: u32 = 108;
const ID_DIAG_OPEN_LOG: u32 = 109;
const ID_CLOSE: u32 = 110;
const ID_MIN: u32 = 111;
const ID_ZOOM: u32 = 112;
const ID_LANGUAGE: u32 = 113;
const ID_FONT: u32 = 114;
const ID_DATETIME: u32 = 115;
const ID_PANE: u32 = 120; // 120..124
const ID_CHOICE: u32 = 200; // 200 + 10 * choice_row + option

/// 5 canonical sidebar tabs matching `DSG4-M09`.
const PANES: [(&str, char); 5] = [
    ("Appearance & Dock", '\u{E790}'),
    ("WinRust Integration", '\u{EA18}'),
    ("Menu Bar & Flyouts", '\u{E700}'),
    ("Hotkeys & Switcher", '\u{E765}'),
    ("Language & Font", '\u{E774}'),
];

const ALL: [Key; 42] = [
    Key::IconSize,
    Key::Magnify,
    Key::AutoHide,
    Key::Recents,
    Key::WindowFan,
    Key::Downloads,
    Key::Batteries,
    Key::Tiles,
    Key::Badges,
    Key::HideTaskbar,
    Key::MenuBar,
    Key::Widgets,
    Key::Switcher,
    Key::ThisScreen,
    Key::PerWindow,
    Key::WinSpotlight,
    Key::BatteryPct,
    Key::AiUsage,
    Key::ClaudeOAuth,
    Key::TrayIcons,
    Key::SecondaryDocks,
    Key::Genie,
    Key::GenieMs,
    Key::MagnifySpeed,
    Key::HideDelay,
    Key::HideSpeed,
    Key::ReduceMotion,
    Key::Language,
    Key::InterfaceFont,
    Key::LaunchpadStyle,
    Key::LiveGlass,
    Key::LaunchBounce,
    Key::DockTint,
    Key::DockTintColor,
    Key::DockTintStrength,
    Key::DockGap,
    Key::MenuBarSolid,
    Key::SpotlightHotkeyMode,
    Key::LightMode,
    Key::ClockFormat,
    Key::ClockSeconds,
    Key::ClockShowDate,
];

fn id_of(k: Key) -> u32 {
    ALL.iter().position(|&x| x == k).unwrap_or(0) as u32 + 1
}

fn choice_row_index(k: Key) -> u32 {
    CHOICES.iter().position(|&x| x == k).unwrap_or(0) as u32
}

/// Validates a custom tint colour strictly against `^#[0-9A-Fa-f]{6}$` (`DSG4-M09`).
pub fn validate_hex_color(input: &str) -> Result<String, &'static str> {
    let trimmed = input.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' {
        return Err("Invalid hex colour (#RRGGBB required)");
    }
    if !bytes[1..].iter().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid hex colour (#RRGGBB required)");
    }
    Ok(trimmed.to_ascii_uppercase())
}

/// Applies a validated custom `#RRGGBB` tint colour; rejects invalid input without mutating `c`.
pub fn apply_custom_hex(c: &mut Config, input: &str) -> Result<bool, &'static str> {
    let normalized = validate_hex_color(input)?;
    let changed = c.dock_tint_color != normalized || c.dock_tint != "color";
    c.dock_tint_color = normalized;
    c.dock_tint = "color".into();
    Ok(changed)
}

/// Effective dock tint opacity strength respecting the Windows 10 `0.88` contrast floor (`DSG4-M10`).
pub fn effective_tint_strength(strength: f64, win10_fallback: bool) -> f64 {
    let clamped = strength.clamp(0.0, 1.0);
    if win10_fallback {
        clamped.max(WIN10_TINT_FLOOR)
    } else {
        clamped
    }
}

/// Applies a change into `Config`, enforcing Win10 `LiveGlass` lock and WinRust bounds.
pub fn apply_with_win10(c: &mut Config, k: Key, v: f64, win10_fallback: bool) -> bool {
    let on = v >= 0.5;
    let before = (
        c.icon_size,
        c.magnify,
        c.genie_ms,
        c.magnify_speed,
        c.hide_delay_ms,
        c.hide_speed,
        c.dock_gap,
    );
    let flag = match k {
        Key::IconSize => {
            c.icon_size = v.round().clamp(config::ICON_SIZE.0, config::ICON_SIZE.1);
            None
        }
        Key::Magnify => {
            c.magnify = ((v * 20.0).round() / 20.0).clamp(config::MAGNIFY.0, config::MAGNIFY.1);
            None
        }
        Key::GenieMs => {
            c.genie_ms = ((v / 10.0).round() * 10.0).clamp(config::GENIE_MS.0, config::GENIE_MS.1);
            None
        }
        Key::MagnifySpeed => {
            c.magnify_speed = ((v * 20.0).round() / 20.0).clamp(config::SPEED.0, config::SPEED.1);
            None
        }
        Key::HideDelay => {
            c.hide_delay_ms =
                ((v / 10.0).round() * 10.0).clamp(config::HIDE_DELAY_MS.0, config::HIDE_DELAY_MS.1);
            None
        }
        Key::HideSpeed => {
            c.hide_speed = ((v * 20.0).round() / 20.0).clamp(config::SPEED.0, config::SPEED.1);
            None
        }
        Key::InterfaceFont => {
            let fonts = crate::gfx::interface_fonts();
            let idx = (v.round().max(0.0) as usize).min(fonts.len().saturating_sub(1));
            if let Some(face) = fonts.get(idx) {
                let changed = &c.interface_font != face;
                c.interface_font.clone_from(face);
                return changed;
            }
            return false;
        }
        Key::Language => {
            let idx = (v.round().max(0.0) as usize).min(LANGUAGES.len() - 1);
            let l = LANGUAGES[idx].0;
            let changed = c.language != l;
            c.language = l.into();
            return changed;
        }
        Key::LaunchpadStyle => {
            let idx = (v.round().max(0.0) as usize).min(STYLES.len() - 1);
            let l = STYLES[idx];
            let changed = c.launchpad_style != l;
            c.launchpad_style = l.into();
            return changed;
        }
        Key::DockTint => {
            let idx = (v.round().max(0.0) as usize).min(config::TINTS.len() - 1);
            let s = config::TINTS[idx];
            let changed = c.dock_tint != s;
            c.dock_tint = s.into();
            return changed;
        }
        Key::DockTintColor => {
            let s = if v >= CUSTOM_RGB {
                format!("#{:06X}", (v - CUSTOM_RGB).round() as u32 & 0xFF_FFFF)
            } else {
                let idx = v.round().max(0.0) as usize;
                if idx < config::TINT_COLORS.len() {
                    config::TINT_COLORS[idx].0.to_string()
                } else {
                    return false;
                }
            };
            let changed = c.dock_tint_color != s || c.dock_tint != "color";
            c.dock_tint_color = s;
            c.dock_tint = "color".into();
            return changed;
        }
        Key::DockGap => {
            c.dock_gap = v.round().clamp(config::DOCK_GAP.0, config::DOCK_GAP.1);
            None
        }
        Key::DockTintStrength => {
            let s = ((v * 20.0).round() / 20.0).clamp(0.0, 1.0);
            let changed = (c.dock_tint_strength - s).abs() > f64::EPSILON;
            c.dock_tint_strength = s;
            return changed;
        }
        Key::SpotlightHotkeyMode => {
            let mode = SpotlightHotkeyMode::from_index(v.round().max(0.0) as usize);
            let next = mode.as_str();
            let changed = c.spotlight_hotkey_mode != next;
            c.spotlight_hotkey_mode = next.into();
            return changed;
        }
        Key::ClockFormat => {
            let idx = (v.round().max(0.0) as usize).min(config::CLOCK_FORMATS.len() - 1);
            let next = config::CLOCK_FORMATS[idx];
            let changed = c.clock_format != next;
            c.clock_format = next.into();
            return changed;
        }
        Key::LightMode => Some(&mut c.light_mode),
        Key::ClockSeconds => Some(&mut c.clock_seconds),
        Key::ClockShowDate => Some(&mut c.clock_show_date),
        Key::LiveGlass => {
            if win10_fallback {
                let changed = c.live_glass;
                c.live_glass = false;
                return changed;
            }
            Some(&mut c.live_glass)
        }
        Key::AutoHide => Some(&mut c.auto_hide),
        Key::Recents => Some(&mut c.show_recents),
        Key::WindowFan => Some(&mut c.window_fan),
        Key::Downloads => Some(&mut c.downloads_stack),
        Key::Batteries => Some(&mut c.dock_batteries),
        Key::Tiles => Some(&mut c.icon_tiles),
        Key::Badges => Some(&mut c.badges),
        Key::HideTaskbar => Some(&mut c.hide_taskbar),
        Key::MenuBar => Some(&mut c.menu_bar),
        Key::Widgets => Some(&mut c.desktop_widgets),
        Key::Switcher => Some(&mut c.app_switcher),
        Key::ThisScreen => Some(&mut c.switcher_this_screen),
        Key::PerWindow => Some(&mut c.switcher_per_window),
        Key::WinSpotlight => Some(&mut c.win_spotlight),
        Key::BatteryPct => Some(&mut c.battery_percent),
        Key::SecondaryDocks => Some(&mut c.secondary_docks),
        Key::AiUsage => {
            let changed = c.ai_usage != on;
            c.ai_usage = on;
            if !on {
                c.claude_usage_oauth = false;
            }
            return changed;
        }
        Key::ClaudeOAuth => {
            let effective = on && c.ai_usage;
            let changed = c.claude_usage_oauth != effective;
            c.claude_usage_oauth = effective;
            return changed;
        }
        Key::TrayIcons => Some(&mut c.tray_icons),
        Key::MenuBarSolid => Some(&mut c.menu_bar_solid),
        Key::Genie => Some(&mut c.genie),
        Key::ReduceMotion => Some(&mut c.reduce_motion),
        Key::LaunchBounce => Some(&mut c.launch_bounce),
    };
    match flag {
        Some(f) => {
            let changed = *f != on;
            *f = on;
            changed
        }
        None => {
            before
                != (
                    c.icon_size,
                    c.magnify,
                    c.genie_ms,
                    c.magnify_speed,
                    c.hide_delay_ms,
                    c.hide_speed,
                    c.dock_gap,
                )
        }
    }
}

/// Write a change into a config. Returns `false` if nothing changed.
pub fn apply(c: &mut Config, k: Key, v: f64) -> bool {
    apply_with_win10(c, k, v, winrust_adapter::is_win10_fallback())
}

pub fn reset_animations(c: &mut Config) {
    let d = Config::default();
    c.genie_ms = d.genie_ms;
    c.magnify_speed = d.magnify_speed;
    c.hide_delay_ms = d.hide_delay_ms;
    c.hide_speed = d.hide_speed;
    c.reduce_motion = d.reduce_motion;
    c.launch_bounce = d.launch_bounce;
}

/// Restores all settings to safe WinRust defaults while keeping pinned apps, icon overrides, and privacy OFF.
pub fn reset_to_winrust_defaults(c: &mut Config) {
    c.reset_winrust_defaults();
}

/// Settings whose value differs from safe WinRust defaults, paired with their default value.
pub fn defaults_differing(c: &Config) -> Vec<(Key, f64)> {
    let d = Config::default();
    ALL.iter()
        .filter_map(|&k| {
            let v = value_of(&d, k);
            (value_of(c, k) != v).then_some((k, v))
        })
        .collect()
}

/// Startup-only keys whose change activates the `#0A84FF` "Restart MacDock" banner.
#[allow(dead_code)]
pub fn needs_restart(k: Key) -> bool {
    matches!(k, Key::MenuBar | Key::Widgets | Key::Switcher | Key::ClaudeOAuth)
}

/// The restart-only settings tuple tracked by `Settings::started`.
pub fn restart_state(c: &Config) -> [bool; 4] {
    [c.menu_bar, c.desktop_widgets, c.app_switcher, c.claude_usage_oauth]
}

/// Active motion policy honoring `ReduceMotion` (`panel_in = 0ms`, `glass_in = 150ms`, `genie = 150ms/134ms`, `launch_bounce = false`).
#[allow(dead_code)]
pub fn active_motion_policy(c: &Config) -> MotionPolicy {
    motion_policy(c.reduce_motion)
}

fn value_of(c: &Config, k: Key) -> f64 {
    let b = |x: bool| if x { 1.0 } else { 0.0 };
    match k {
        Key::IconSize => c.icon_size,
        Key::Magnify => c.magnify,
        Key::GenieMs => c.genie_ms,
        Key::MagnifySpeed => c.magnify_speed,
        Key::HideDelay => c.hide_delay_ms,
        Key::HideSpeed => c.hide_speed,
        Key::InterfaceFont => crate::gfx::interface_font_index(&c.interface_font) as f64,
        Key::Language => LANGUAGES
            .iter()
            .position(|&(code, _)| code == c.language)
            .unwrap_or(0) as f64,
        Key::LaunchpadStyle => STYLES
            .iter()
            .position(|l| *l == c.launchpad_style)
            .unwrap_or(0) as f64,
        Key::DockTint => config::TINTS
            .iter()
            .position(|l| *l == c.dock_tint)
            .unwrap_or(0) as f64,
        Key::DockTintColor => config::TINT_COLORS
            .iter()
            .position(|(n, _)| n.eq_ignore_ascii_case(&c.dock_tint_color))
            .map_or(TINT_CUSTOM as f64, |i| i as f64),
        Key::DockTintStrength => c.dock_tint_strength,
        Key::DockGap => c.dock_gap,
        Key::SpotlightHotkeyMode => {
            SpotlightHotkeyMode::parse(&c.spotlight_hotkey_mode).index() as f64
        }
        Key::ClockFormat => config::CLOCK_FORMATS
            .iter()
            .position(|&f| f == c.clock_format)
            .unwrap_or(0) as f64,
        Key::LightMode => b(c.light_mode),
        Key::ClockSeconds => b(c.clock_seconds),
        Key::ClockShowDate => b(c.clock_show_date),
        Key::AutoHide => b(c.auto_hide),
        Key::Recents => b(c.show_recents),
        Key::WindowFan => b(c.window_fan),
        Key::Downloads => b(c.downloads_stack),
        Key::Batteries => b(c.dock_batteries),
        Key::Tiles => b(c.icon_tiles),
        Key::Badges => b(c.badges),
        Key::HideTaskbar => b(c.hide_taskbar),
        Key::MenuBar => b(c.menu_bar),
        Key::Widgets => b(c.desktop_widgets),
        Key::Switcher => b(c.app_switcher),
        Key::ThisScreen => b(c.switcher_this_screen),
        Key::PerWindow => b(c.switcher_per_window),
        Key::WinSpotlight => b(c.win_spotlight),
        Key::BatteryPct => b(c.battery_percent),
        Key::SecondaryDocks => b(c.secondary_docks),
        Key::AiUsage => b(c.ai_usage),
        Key::ClaudeOAuth => b(c.claude_usage_oauth),
        Key::TrayIcons => b(c.tray_icons),
        Key::MenuBarSolid => b(c.menu_bar_solid),
        Key::Genie => b(c.genie),
        Key::ReduceMotion => b(c.reduce_motion),
        Key::LiveGlass => b(c.live_glass),
        Key::LaunchBounce => b(c.launch_bounce),
    }
}

fn slider_spec(k: Key) -> Option<(f64, f64, f64)> {
    match k {
        Key::IconSize => Some((config::ICON_SIZE.0, config::ICON_SIZE.1, 1.0)),
        Key::Magnify => Some((config::MAGNIFY.0, config::MAGNIFY.1, 0.05)),
        Key::DockGap => Some((config::DOCK_GAP.0, config::DOCK_GAP.1, 1.0)),
        Key::DockTintStrength => Some((0.0, 1.0, 0.05)),
        Key::GenieMs => Some((config::GENIE_MS.0, 1200.0, 10.0)),
        Key::MagnifySpeed | Key::HideSpeed => Some((config::SPEED.0, 3.0, 0.05)),
        Key::HideDelay => Some((0.0, 1500.0, 50.0)),
        _ => None,
    }
}

// Dimensions and coordinates are in screen pixels, including on monitors above the primary.
fn font_menu_layout(anchor_y: i32, top: i32, bottom: i32, dpi: u32) -> (i32, u32, bool) {
    let px = |dip: i32| (dip * dpi as i32 + 48) / 96;
    let field_top = anchor_y - px(26);
    let above = (field_top - top - px(8)).max(0);
    let below = (bottom - anchor_y - px(8)).max(0);
    let limit = px(280);
    if below < limit && above > below {
        (field_top, above.min(limit).max(1) as u32, true)
    } else {
        (anchor_y, below.min(limit).max(1) as u32, false)
    }
}

fn font_name(index: usize) -> &'static str {
    if index == 0 {
        t("Auto")
    } else {
        crate::gfx::interface_fonts()
            .get(index)
            .map(String::as_str)
            .unwrap_or_else(|| t("Auto"))
    }
}

/// Async load state for Settings Card 5 `DIAGNOSTICS & WATCHDOG` (`M-D8` Panel C).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DiagLoadState {
    Loading,
    Ready,
    Alert,
}

struct DiagSnapshot {
    telemetry: AdapterTelemetry,
    has_hang_log: bool,
    diag_enabled: bool,
    trace_status: u8,
}

/// Immediate-mode state for MacDock Settings (`DSG4-M09` + `M-D8` Panel C).
pub struct Settings {
    pub cfg: Config,
    started: [bool; 4],
    confirm_reset: bool,
    pane: usize,
    hwnd: isize,
    telemetry: AdapterTelemetry,
    diag_state: DiagLoadState,
    has_hang_log: bool,
    diag_enabled: bool,
    trace_status: u8,
    diag_slot: Arc<Mutex<Option<DiagSnapshot>>>,
    diag_fetching: Arc<AtomicBool>,
    focused: Option<u32>,
    editing_hex: bool,
    hex_buffer: String,
    hex_error: Option<&'static str>,
}

impl Settings {
    pub fn new(cfg: &Config) -> Settings {
        let mut copy = cfg.clone();
        copy.enforce_winrust_safety_invariants();
        let mode = SpotlightHotkeyMode::parse(&copy.spotlight_hotkey_mode);
        // Zero synchronous I/O or process enumeration on UI thread (`M-D8`, `telemetry_async_non_blocking`).
        let placeholder = winrust_adapter::telemetry_snapshot(
            false,
            false,
            false,
            false,
            true,
            22631,
            false,
            mode,
        );
        Settings {
            started: restart_state(&copy),
            cfg: copy,
            confirm_reset: false,
            pane: 0,
            hwnd: 0,
            telemetry: placeholder,
            diag_state: DiagLoadState::Loading,
            has_hang_log: false,
            diag_enabled: crate::diag_trace::is_enabled(),
            trace_status: crate::diag_trace::status() as u8,
            diag_slot: Arc::new(Mutex::new(None)),
            diag_fetching: Arc::new(AtomicBool::new(false)),
            focused: None,
            editing_hex: false,
            hex_buffer: String::new(),
            hex_error: None,
        }
    }

    /// Spawns a single coalesced background worker to refresh `winrust_adapter::telemetry()` and
    /// `hang.log` presence off the UI thread, posting `WM_FLY_DATA` on completion.
    fn request_async_telemetry(&self) {
        if self.diag_fetching.swap(true, Ordering::AcqRel) {
            return;
        }
        let slot = Arc::clone(&self.diag_slot);
        let fetching = Arc::clone(&self.diag_fetching);
        let hwnd = self.hwnd;
        winrust_adapter::spawn_guarded(
            "settings-telemetry",
            AssertUnwindSafe(move || {
                struct ResetFlag(Arc<AtomicBool>);
                impl Drop for ResetFlag {
                    fn drop(&mut self) {
                        self.0.store(false, Ordering::Release);
                    }
                }
                let _reset = ResetFlag(fetching);
                let telemetry = winrust_adapter::telemetry();
                let has_hang_log = crate::hang::has_hang_log();
                let diag_enabled = crate::diag_trace::is_enabled();
                let trace_status = crate::diag_trace::status() as u8;
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(DiagSnapshot {
                    telemetry,
                    has_hang_log,
                    diag_enabled,
                    trace_status,
                });
                if hwnd != 0 {
                    unsafe {
                        let _ = PostMessageW(HWND(hwnd as *mut _), WM_FLY_DATA, WPARAM(0), LPARAM(0));
                    }
                }
            }),
        );
    }

    /// Opens `%LOCALAPPDATA%\MacDock\hang.log`, falling back to `%LOCALAPPDATA%\WinRust\logs\winrust-error.log`
    /// (or its directory) off the UI thread (`M-D8` Panel C, `CEO-DIR-2026-12-18-ERROR-LOG`).
    fn open_crash_hang_log_async() {
        winrust_adapter::spawn_guarded("settings-open-log", || {
            let hang_log = crate::hang::hang_log_path();
            let err_log = winrust_adapter::unified_error_log_path();
            if hang_log.exists() {
                let _ = winrust_adapter::reveal_deelevated(&hang_log.to_string_lossy());
            } else if err_log.exists() {
                let _ = winrust_adapter::reveal_deelevated(&err_log.to_string_lossy());
            } else if let Some(dir) = err_log.parent() {
                let _ = std::fs::create_dir_all(dir);
                let dir_str = dir.to_string_lossy().into_owned();
                let _ = winrust_adapter::launch_deelevated(&dir_str, None);
            }
        });
    }

    pub fn set_started(&mut self, started: [bool; 4]) {
        self.started = started;
    }

    /// Selects a sidebar tab (`0` = Appearance & Dock, `1` = WinRust Integration, ...; `DSG4-M09`).
    #[allow(dead_code)]
    pub fn set_pane(&mut self, pane: usize) {
        self.pane = pane.min(PANES.len() - 1);
        self.focused = None;
    }

    /// Overrides cached telemetry (used by deterministic tests and `DSG4-M09` parity snapshots).
    #[allow(dead_code)]
    pub fn set_telemetry(&mut self, telemetry: AdapterTelemetry) {
        self.diag_state = if !telemetry.watchdog_ok || self.has_hang_log {
            DiagLoadState::Alert
        } else {
            DiagLoadState::Ready
        };
        self.telemetry = telemetry;
    }

    #[allow(dead_code)]
    pub fn diag_state(&self) -> DiagLoadState {
        self.diag_state
    }

    pub fn restart_due(&self) -> bool {
        restart_state(&self.cfg) != self.started
    }

    pub fn current_hotkey_resolution(&self) -> HotkeyResolution {
        let mode = SpotlightHotkeyMode::parse(&self.cfg.spotlight_hotkey_mode);
        let mut res =
            winrust_adapter::resolve_spotlight_hotkey(mode, self.telemetry.rust_search_detected);
        if let Some(err) = winrust_adapter::last_hotkey_conflict_error() {
            res.conflict_error = Some(err);
        }
        res
    }

    fn value(&self, k: Key) -> f64 {
        value_of(&self.cfg, k)
    }

    fn key_of(id: u32) -> Option<Key> {
        ALL.get(id.checked_sub(1)? as usize).copied()
    }

    fn range(k: Key) -> Option<(f64, f64)> {
        slider_spec(k).map(|(lo, hi, _)| (lo, hi))
    }

    fn slider_of(id: u32) -> Option<(Key, f64, f64)> {
        let k = Self::key_of(id)?;
        Self::range(k).map(|(lo, hi)| (k, lo, hi))
    }

    fn set(&mut self, k: Key, v: f64, done: bool) {
        let locked = self.telemetry.win10_fallback_locked;
        if apply_with_win10(&mut self.cfg, k, v, locked) || done {
            if k == Key::Language {
                crate::i18n::set(&self.cfg.language);
            }
            if k == Key::InterfaceFont {
                crate::gfx::set_interface_font(&self.cfg.interface_font);
            }
            push(Ev::Settings(Change::Set(k, v, done)));
        }
    }

    fn slide(&mut self, id: u32, fx: f32, done: bool) {
        let Some((k, lo, hi)) = Self::slider_of(id) else { return };
        self.set(k, lo + (hi - lo) * fx.clamp(0.0, 1.0) as f64, done);
    }

    /// Ordered keyboard-focusable control IDs for the active tab (`Tab` / `Shift+Tab`).
    pub fn focusable_ids(&self) -> Vec<u32> {
        if self.confirm_reset {
            return vec![ID_RESET_CANCEL, ID_RESET_CONFIRM];
        }
        let mut ids: Vec<u32> = (0..PANES.len()).map(|i| ID_PANE + i as u32).collect();
        match self.pane {
            0 => {
                ids.extend([
                    id_of(Key::IconSize),
                    id_of(Key::Magnify),
                    id_of(Key::DockGap),
                    ID_CHOICE + 10 * choice_row_index(Key::DockTint),
                    ID_CUSTOM_HEX,
                    id_of(Key::DockTintStrength),
                    id_of(Key::LiveGlass),
                    id_of(Key::Tiles),
                    id_of(Key::AutoHide),
                    id_of(Key::Genie),
                    id_of(Key::MenuBar),
                    id_of(Key::SecondaryDocks),
                    id_of(Key::ReduceMotion),
                    id_of(Key::LightMode),
                    ID_RESET_ALL,
                    ID_CONFIG,
                ]);
            }
            1 => {
                ids.extend([
                    ID_CHOICE + 10 * choice_row_index(Key::SpotlightHotkeyMode),
                    id_of(Key::AiUsage),
                    id_of(Key::ClaudeOAuth),
                    id_of(Key::Widgets),
                    ID_DIAG_TOGGLE,
                    ID_DIAG_OPEN_LOG,
                ]);
            }
            2 => {
                ids.extend([
                    id_of(Key::MenuBar),
                    id_of(Key::MenuBarSolid),
                    id_of(Key::BatteryPct),
                    id_of(Key::TrayIcons),
                    id_of(Key::HideTaskbar),
                    id_of(Key::Recents),
                    id_of(Key::WindowFan),
                    id_of(Key::Downloads),
                    id_of(Key::Batteries),
                    id_of(Key::Badges),
                    ID_WIDGETS,
                ]);
            }
            3 => {
                ids.extend([
                    id_of(Key::Switcher),
                    id_of(Key::ThisScreen),
                    id_of(Key::PerWindow),
                    id_of(Key::WinSpotlight),
                    id_of(Key::GenieMs),
                    id_of(Key::MagnifySpeed),
                    id_of(Key::HideSpeed),
                    id_of(Key::HideDelay),
                    id_of(Key::LaunchBounce),
                    ID_RESET,
                ]);
            }
            _ => {
                ids.extend([
                    ID_LANGUAGE,
                    ID_FONT,
                    ID_CHOICE + 10 * choice_row_index(Key::LaunchpadStyle),
                    ID_CHOICE + 10 * choice_row_index(Key::ClockFormat),
                    id_of(Key::ClockSeconds),
                    id_of(Key::ClockShowDate),
                    ID_DATETIME,
                    ID_RESET_ALL,
                    ID_CONFIG,
                ]);
            }
        }
        if self.restart_due() {
            ids.push(ID_RESTART);
        }
        ids
    }

    /// Cycles keyboard focus (`reverse = true` for `Shift+Tab`).
    pub fn advance_focus(&mut self, reverse: bool) -> Option<u32> {
        let ids = self.focusable_ids();
        if ids.is_empty() {
            self.focused = None;
            return None;
        }
        let next = match self.focused.and_then(|f| ids.iter().position(|&id| id == f)) {
            None => if reverse { ids.len() - 1 } else { 0 },
            Some(i) if reverse => (i + ids.len() - 1) % ids.len(),
            Some(i) => (i + 1) % ids.len(),
        };
        self.focused = Some(ids[next]);
        self.focused
    }

    /// Adjusts the focused slider or segmented control with `Arrow Left` / `Arrow Right` (`shift` = 5× step).
    pub fn nudge_focused(&mut self, delta: i32, shift: bool) -> bool {
        let Some(id) = self.focused else { return false };
        if let Some(k) = Self::key_of(id) {
            if let Some((lo, hi, step)) = slider_spec(k) {
                let mult = if shift { 5.0 } else { 1.0 };
                let next = (self.value(k) + delta as f64 * step * mult).clamp(lo, hi);
                self.set(k, next, true);
                return true;
            }
        }
        if id == ID_CHOICE + 10 * choice_row_index(Key::DockTint) {
            let cur = self.value(Key::DockTint).round() as i32;
            let next = (cur + delta).clamp(0, (config::TINTS.len() - 1) as i32) as f64;
            self.set(Key::DockTint, next, true);
            return true;
        }
        if id == ID_CHOICE + 10 * choice_row_index(Key::SpotlightHotkeyMode) {
            let cur = self.value(Key::SpotlightHotkeyMode).round() as i32;
            let next = (cur + delta).clamp(0, 3) as f64;
            self.set(Key::SpotlightHotkeyMode, next, true);
            return true;
        }
        if id == ID_CHOICE + 10 * choice_row_index(Key::LaunchpadStyle) {
            let cur = self.value(Key::LaunchpadStyle).round() as i32;
            let next = (cur + delta).clamp(0, (STYLES.len() - 1) as i32) as f64;
            self.set(Key::LaunchpadStyle, next, true);
            return true;
        }
        if id == ID_CHOICE + 10 * choice_row_index(Key::ClockFormat) {
            let cur = self.value(Key::ClockFormat).round() as i32;
            let next = (cur + delta).clamp(0, (config::CLOCK_FORMATS.len() - 1) as i32) as f64;
            self.set(Key::ClockFormat, next, true);
            return true;
        }
        false
    }

    fn draw_focus_ring(&self, ui: &mut Ui, id: u32, rect: [f32; 4], r: f32) {
        if self.focused == Some(id) {
            let [x, y, w, h] = rect;
            ui.outline(x - 2.0, y - 2.0, w + 4.0, h + 4.0, r + 2.0, 2.0, COL_FOCUS_RING);
        }
    }

    fn draw_toggle_pill(
        &self,
        ui: &mut Ui,
        id: u32,
        x: f32,
        y: f32,
        on: bool,
        disabled: bool,
    ) {
        if !disabled {
            ui.hit(id, x, y, TOGGLE_W, TOGGLE_H);
        }
        let mut track = if on { COL_GREEN } else { COL_TOGGLE_OFF };
        let mut knob = if on { white(0xFF) } else { COL_INK_PRIMARY };
        if disabled {
            track.3 = 140;
            knob.3 = 140;
        }
        ui.fill(x, y, TOGGLE_W, TOGGLE_H, 10.0, track);
        let kx = if on { x + TOGGLE_W - 10.0 } else { x + 10.0 };
        ui.circle(kx, y + 11.0, 8.0, (0, 0, 0, 0x38));
        ui.circle(kx, y + 10.0, 8.0, knob);
        self.draw_focus_ring(ui, id, [x, y, TOGGLE_W, TOGGLE_H], 10.0);
    }

    fn draw_titlebar(&self, ui: &mut Ui) {
        ui.fill(0.0, 0.0, FRAME_W, TITLEBAR_H, 0.0, COL_TITLEBAR_BG);
        ui.fill(0.0, TITLEBAR_H, FRAME_W, 1.0, 0.0, white(0x1F));
        traffic_lights_at(ui, 22.0, TITLEBAR_H / 2.0);
        // Draggable grip hint (4 subtle dots)
        for &(dx, dy) in &[(84.0, 20.0), (84.0, 26.0), (90.0, 20.0), (90.0, 26.0)] {
            ui.circle(dx, dy, 1.3, (0xB0, 0xB0, 0xBA, 0x73));
        }
        let title = t("MacDock Settings");
        let tw = ui.text_w(title, 13.5, 600);
        ui.text_mid((FRAME_W - tw) / 2.0, 17.0, title, 13.5, 600, COL_INK_PRIMARY, 260.0);
        let sub = if self.pane == 1 {
            "winrust_adapter.rs · sentinel \"topbar\" ACTIVE"
        } else {
            "fly_settings.rs · topbar.exe (v0.8.0-winrust)"
        };
        let sw = ui.text_w(sub, 10.0, 400);
        ui.text_mid((FRAME_W - sw) / 2.0, 34.0, sub, 10.0, 400, COL_INK_SECONDARY, 360.0);
        // Right status pill ("Live Apply" on M07, "WinRust Mode" on M08)
        let (pill_w, pill_text) = if self.pane == 1 {
            (116.0, t("WinRust Mode"))
        } else {
            (94.0, t("Live Apply"))
        };
        let px = FRAME_W - 16.0 - pill_w;
        ui.fill(px, 12.0, pill_w, 24.0, 12.0, COL_GREEN_BG);
        ui.outline(px, 12.0, pill_w, 24.0, 12.0, 1.0, (0x30, 0xD1, 0x58, 0x8C));
        ui.circle(px + 15.0, 24.0, 3.5, COL_GREEN);
        ui.text_mid(px + 25.0, 24.0, pill_text, 11.0, 600, COL_GREEN_INK, pill_w - 30.0);
    }

    fn draw_tab_icon(ui: &mut Ui, index: usize, x: f32, y: f32, col: (u8, u8, u8, u8)) {
        match index {
            0 => {
                ui.outline(x + 1.0, y + 2.0, 14.0, 12.0, 3.0, 1.6, col);
                ui.line(x + 4.0, y + 11.0, x + 12.0, y + 11.0, 1.6, col);
            }
            1 => {
                ui.line(x + 8.0, y + 1.0, x + 14.0, y + 3.5, 1.5, col);
                ui.line(x + 14.0, y + 3.5, x + 14.0, y + 8.5, 1.5, col);
                ui.line(x + 14.0, y + 8.5, x + 8.0, y + 14.5, 1.5, col);
                ui.line(x + 8.0, y + 14.5, x + 2.0, y + 8.5, 1.5, col);
                ui.line(x + 2.0, y + 8.5, x + 2.0, y + 3.5, 1.5, col);
                ui.line(x + 2.0, y + 3.5, x + 8.0, y + 1.0, 1.5, col);
                ui.line(x + 5.5, y + 8.0, x + 7.3, y + 9.8, 1.5, col);
                ui.line(x + 7.3, y + 9.8, x + 10.8, y + 6.2, 1.5, col);
            }
            2 => {
                ui.outline(x + 1.0, y + 2.0, 14.0, 12.0, 2.5, 1.5, col);
                ui.line(x + 1.5, y + 6.0, x + 14.5, y + 6.0, 1.4, col);
            }
            3 => {
                ui.outline(x + 1.0, y + 3.0, 14.0, 10.0, 2.0, 1.5, col);
                ui.line(x + 4.0, y + 7.0, x + 6.5, y + 7.0, 1.4, col);
                ui.line(x + 8.5, y + 7.0, x + 12.0, y + 7.0, 1.4, col);
                ui.line(x + 5.0, y + 10.0, x + 11.0, y + 10.0, 1.4, col);
            }
            _ => {
                ui.outline(x + 1.5, y + 1.5, 13.0, 13.0, 6.5, 1.5, col);
                ui.line(x + 2.0, y + 8.0, x + 14.0, y + 8.0, 1.2, col);
                ui.line(x + 8.0, y + 2.0, x + 8.0, y + 14.0, 1.2, col);
            }
        }
    }

    fn draw_refresh_icon(ui: &mut Ui, cx: f32, cy: f32, r: f32, w: f32, col: (u8, u8, u8, u8)) {
        ui.outline(cx - r, cy - r, r * 2.0, r * 2.0, r, w, col);
        ui.line(cx + r - 1.5, cy - r - 2.0, cx + r - 1.5, cy - r + 2.8, w, col);
        ui.line(cx + r - 5.5, cy - r + 2.8, cx + r - 1.5, cy - r + 2.8, w, col);
    }

    fn draw_sidebar(&self, ui: &mut Ui) {
        ui.fill(0.0, TITLEBAR_H, SIDEBAR_W, FRAME_H - TITLEBAR_H, 0.0, COL_SIDEBAR_BG);
        ui.fill(SIDEBAR_W, TITLEBAR_H, 1.0, FRAME_H - TITLEBAR_H, 0.0, white(0x1A));
        ui.text(16.0, 66.0, t("PREFERENCES"), 10.5, 700, COL_INK_SIDE_HEADER, 180.0);
        let mut sy = 84.0;
        for (i, &(label, _glyph)) in PANES.iter().enumerate() {
            let id = ID_PANE + i as u32;
            let hov = ui.hit(id, 10.0, sy, 192.0, 36.0);
            let active = i == self.pane;
            if active {
                ui.fill(10.0, sy, 192.0, 36.0, 9.0, COL_ACCENT_BLUE);
            } else if hov {
                ui.fill(10.0, sy, 192.0, 36.0, 9.0, (0x23, 0x23, 0x28, 0xB8));
            }
            let fg = if active { COL_INK_ON_BLUE } else { COL_INK_SIDE_TAB };
            Self::draw_tab_icon(ui, i, 21.0, sy + 10.0, fg);
            ui.text_mid(46.0, sy + 18.0, t(label), 12.5, if active { 700 } else { 500 }, fg, 152.0);
            self.draw_focus_ring(ui, id, [10.0, sy, 192.0, 36.0], 9.0);
            sy += 42.0;
        }
        if self.pane == 0 {
            self.draw_sidebar_preview(ui);
        } else {
            self.draw_sidebar_ecosystem(ui);
        }
        if self.restart_due() {
            let hov = ui.hit(ID_RESTART, 10.0, 582.0, 192.0, 28.0);
            ui.fill(10.0, 582.0, 192.0, 28.0, 8.0, if hov { (0x24, 0x94, 0xFF, 0xFF) } else { COL_ACCENT_BLUE });
            let label = t("Restart MacDock");
            let lw = ui.text_w(label, 11.5, 700);
            ui.text_mid(10.0 + (192.0 - lw) / 2.0, 596.0, label, 11.5, 700, COL_INK_ON_BLUE, 180.0);
            self.draw_focus_ring(ui, ID_RESTART, [10.0, 582.0, 192.0, 28.0], 8.0);
        }
        ui.text(16.0, 614.0, "DSG4-M09", 10.0, 400, COL_INK_SIDE_HEADER, 184.0);
        ui.text(16.0, 629.0, "868×648 DIP · 1:1 Parity", 9.5, 400, COL_INK_SIDE_TAG, 184.0);
    }

    fn draw_sidebar_preview(&self, ui: &mut Ui) {
        ui.fill(10.0, 440.0, 192.0, 136.0, 11.0, COL_SIDE_CARD_BG);
        ui.outline(10.0, 440.0, 192.0, 136.0, 11.0, 1.0, COL_CARD_BORDER);
        ui.text(22.0, 452.0, t("Live Dock Preview"), 11.0, 600, COL_INK_PRIMARY, 170.0);
        ui.text(22.0, 468.0, "RADIUS 24 · PAD 13 · PAD_X 8", 9.5, 400, COL_INK_SECONDARY, 170.0);
        ui.fill(22.0, 488.0, 168.0, 44.0, 12.0, (0x2A, 0x27, 0x26, 0xFF));
        ui.outline(22.0, 488.0, 168.0, 44.0, 12.0, 1.0, white(0x38));
        let colors = [
            (0x0A, 0x84, 0xFF, 0xFF),
            (0xBF, 0x5A, 0xF2, 0xFF),
            (0x30, 0xD1, 0x58, 0xFF),
            (0xFF, 0x9F, 0x0A, 0xFF),
            (0xFF, 0x37, 0x5F, 0xFF),
        ];
        for (i, c) in colors.iter().enumerate() {
            let (ix, iy, sz) = if i == 2 {
                (88.0, 493.0, 28.0)
            } else {
                let x = match i { 0 => 32.0, 1 => 60.0, 3 => 122.0, _ => 150.0 };
                (x, 497.0, 22.0)
            };
            ui.fill(ix, iy, sz, sz, 6.0, *c);
        }
        ui.circle(102.0, 526.0, 2.0, white(0xFF));
        let line1 = format!("Icon: {:.0} DIP · Mag: {:.2}x", self.cfg.icon_size, self.cfg.magnify);
        let eff = effective_tint_strength(self.cfg.dock_tint_strength, self.telemetry.win10_fallback_locked);
        let line2 = format!("Gap: {:.0} DIP · Tint: {} ({:.0}%)", self.cfg.dock_gap, self.cfg.dock_tint, eff * 100.0);
        ui.text(22.0, 540.0, &line1, 9.5, 400, COL_INK_SEG, 170.0);
        ui.text(22.0, 556.0, &line2, 9.5, 400, COL_INK_SECONDARY, 170.0);
    }

    fn draw_sidebar_ecosystem(&self, ui: &mut Ui) {
        ui.fill(10.0, 444.0, 192.0, 132.0, 11.0, COL_SIDE_CARD_BG);
        ui.outline(10.0, 444.0, 192.0, 132.0, 11.0, 1.0, COL_CARD_BORDER);
        ui.text(22.0, 456.0, t("Ecosystem Contracts"), 11.0, 700, COL_INK_PRIMARY, 170.0);
        let od_line = format!("topbar.cfg: hide_onedrive={}", u8::from(self.telemetry.hide_onedrive));
        let mutex_line = format!("Mutex: {}", self.telemetry.mutex_name);
        let win_line = format!("WinKeySpotlight: {}", if self.cfg.win_spotlight { "ON" } else { "OFF" });
        let wd_line = format!("ReShell Watchdog: {}", if self.telemetry.watchdog_ok { "OK" } else { "OFF" });
        let rows = [
            (od_line, COL_GREEN),
            (mutex_line, COL_GREEN),
            (win_line, if self.cfg.win_spotlight { COL_WARN_INK } else { COL_GREEN }),
            (wd_line, COL_GREEN),
        ];
        for (idx, (line, dot)) in rows.iter().enumerate() {
            let cy = 484.0 + idx as f32 * 20.0;
            ui.circle(26.0, cy, 3.0, *dot);
            ui.text_mid(35.0, cy, line, 9.5, 400, COL_INK_SEG, 160.0);
        }
        let autorun = format!("Autorun: {}", self.telemetry.autorun_source);
        ui.text(22.0, 558.0, &autorun, 9.0, 400, COL_INK_SIDE_HEADER, 172.0);
    }

    fn draw_slider_row(
        &self,
        ui: &mut Ui,
        key: Key,
        title: &str,
        meta: &str,
        lo_label: &str,
        hi_label: &str,
        readout: &str,
        y: f32,
        lo: f64,
        hi: f64,
    ) {
        let id = id_of(key);
        let inline_meta = key == Key::DockGap;
        if inline_meta {
            let lbl = t(title);
            let tw = ui.text_w(lbl, 13.0, 600);
            ui.text_mid(250.0, y + 11.0, lbl, 13.0, 600, COL_INK_PRIMARY, 110.0);
            ui.text_mid(258.0 + tw, y + 11.0, meta, 10.0, 400, COL_INK_SECONDARY, 90.0);
        } else {
            ui.text(250.0, y, t(title), 13.0, 600, COL_INK_PRIMARY, 160.0);
            ui.text(250.0, y + 16.0, meta, 10.0, 400, COL_INK_SECONDARY, 180.0);
        }
        let lw = ui.text_w(lo_label, 10.0, 400);
        ui.text_mid(442.0 - lw, y + 11.0, lo_label, 10.0, 400, COL_INK_SECONDARY, 40.0);
        let frac = ((self.value(key) - lo) / (hi - lo)).clamp(0.0, 1.0) as f32;
        ui.hit(id, 452.0, y - 2.0, 260.0, 24.0);
        ui.fill(452.0, y + 8.0, 260.0, 6.0, 3.0, COL_TRACK_BG);
        let fill_w = (260.0 * frac).max(6.0);
        ui.fill(452.0, y + 8.0, fill_w, 6.0, 3.0, COL_ACCENT_BLUE);
        let kx = (452.0 + 260.0 * frac).clamp(460.0, 704.0);
        ui.circle(kx, y + 11.0, 8.0, white(0xFF));
        ui.outline(kx - 8.0, y + 3.0, 16.0, 16.0, 8.0, 1.5, COL_ACCENT_BLUE);
        self.draw_focus_ring(ui, id, [452.0, y + 2.0, 260.0, 18.0], 6.0);
        ui.text_mid(722.0, y + 11.0, hi_label, 10.0, 400, COL_INK_SECONDARY, 34.0);
        ui.fill(766.0, y - 1.0, 70.0, 24.0, 6.0, COL_READOUT_BG);
        ui.outline(766.0, y - 1.0, 70.0, 24.0, 6.0, 1.0, (0x0A, 0x84, 0xFF, 0xBF));
        let rw = ui.text_w(readout, 11.5, 700);
        ui.text_mid(766.0 + (70.0 - rw) / 2.0, y + 11.0, readout, 11.5, 700, COL_READOUT_INK, 66.0);
    }

    fn draw_appearance_tab(&self, ui: &mut Ui) {
        ui.text(CONTENT_X, 66.0, t("Appearance, Dock & Behavior"), 18.0, 700, COL_INK_PRIMARY, 580.0);
        ui.text(
            CONTENT_X,
            88.0,
            t("Changes apply immediately via Ev::Settings and save atomically to %APPDATA%\\MacDock\\config.json"),
            11.5,
            400,
            COL_INK_SUBTITLE,
            612.0,
        );
        self.draw_dock_geometry_card(ui);
        self.draw_dock_tint_card(ui);
        self.draw_behavior_card(ui);
        self.draw_footer(ui);
    }

    fn draw_dock_geometry_card(&self, ui: &mut Ui) {
        // Card 1: Dock Geometry (y = 110..252)
        ui.fill(CONTENT_X, 110.0, CARD_W, 142.0, CARD_R, COL_CARD_BG);
        ui.outline(CONTENT_X, 110.0, CARD_W, 142.0, CARD_R, 1.0, COL_CARD_BORDER);
        ui.text(250.0, 122.0, t("DOCK GEOMETRY"), 11.0, 700, COL_INK_SECONDARY, 260.0);
        let icon_out = format!("{:.0} DIP", self.cfg.icon_size);
        self.draw_slider_row(ui, Key::IconSize, "Icon Size", "IconSize · 16–128 DIP", "16", "128", &icon_out, 146.0, config::ICON_SIZE.0, config::ICON_SIZE.1);
        ui.fill(250.0, 185.0, 586.0, 1.0, 0.0, white(0x12));
        let mag_meta = format!("Magnify · 1.0x–3.0x (max {:.0} DIP)", self.cfg.icon_size * self.cfg.magnify);
        let mag_out = format!("{:.2}x", self.cfg.magnify);
        self.draw_slider_row(ui, Key::Magnify, "Magnification", &mag_meta, "1.0x", "3.0x", &mag_out, 190.0, config::MAGNIFY.0, config::MAGNIFY.1);
        ui.fill(250.0, 223.0, 586.0, 1.0, 0.0, white(0x12));
        let gap_out = format!("{:.0} DIP", self.cfg.dock_gap);
        self.draw_slider_row(ui, Key::DockGap, "Dock Gap", "0–24 DIP", "0", "24", &gap_out, 228.0, config::DOCK_GAP.0, config::DOCK_GAP.1);
    }

    fn draw_dock_tint_card(&self, ui: &mut Ui) {
        // Card 2: Dock Tint & Surface Material (y = 264..378)
        ui.fill(CONTENT_X, 264.0, CARD_W, 114.0, CARD_R, COL_CARD_BG);
        ui.outline(CONTENT_X, 264.0, CARD_W, 114.0, CARD_R, 1.0, COL_CARD_BORDER);
        ui.text(250.0, 276.0, t("DOCK TINT & SURFACE MATERIAL"), 11.0, 700, COL_INK_SECONDARY, 340.0);
        ui.text_mid(250.0, 308.0, t("Dock Tint"), 13.0, 600, COL_INK_PRIMARY, 100.0);
        ui.fill(362.0, 293.0, 474.0, 30.0, 8.0, COL_SEG_BG);
        ui.outline(362.0, 293.0, 474.0, 30.0, 8.0, 1.0, COL_CARD_BORDER);
        let tint_row = choice_row_index(Key::DockTint);
        let cur_tint = self.value(Key::DockTint).round() as usize;
        let seg_w = 470.0 / TINT_NAMES.len() as f32;
        for (j, name) in TINT_NAMES.iter().enumerate() {
            let sx = 364.0 + j as f32 * seg_w;
            let id = ID_CHOICE + 10 * tint_row + j as u32;
            let hov = ui.hit(id, sx, 295.0, seg_w, 26.0);
            if j == cur_tint {
                ui.fill(sx, 295.0, seg_w, 26.0, 6.0, COL_ACCENT_BLUE);
            } else if hov {
                ui.fill(sx, 295.0, seg_w, 26.0, 6.0, white(0x14));
            }
            let lbl = t(name);
            let lw = ui.text_w(lbl, 12.0, if j == cur_tint { 700 } else { 500 });
            let fg = if j == cur_tint { COL_INK_ON_BLUE } else { COL_INK_SEG };
            ui.text_mid(sx + (seg_w - lw) / 2.0, 308.0, lbl, 12.0, if j == cur_tint { 700 } else { 500 }, fg, seg_w - 6.0);
        }
        self.draw_focus_ring(ui, ID_CHOICE + 10 * tint_row, [362.0, 293.0, 474.0, 30.0], 8.0);

        ui.text_mid(250.0, 349.0, t("Tint Palette"), 12.5, 500, COL_INK_PRIMARY, 104.0);
        let color_row = choice_row_index(Key::DockTintColor);
        let cur_color = self.value(Key::DockTintColor).round() as usize;
        for (j, &(_, (r, g, b))) in config::TINT_COLORS.iter().enumerate() {
            let cx = 374.0 + j as f32 * 32.0;
            let cy = 349.0;
            let id = ID_CHOICE + 10 * color_row + j as u32;
            let hov = ui.hit(id, cx - 12.0, cy - 12.0, 24.0, 24.0);
            if j == cur_color {
                ui.outline(cx - 12.0, cy - 12.0, 24.0, 24.0, 12.0, 2.0, white(0xFF));
            } else if hov {
                ui.outline(cx - 11.0, cy - 11.0, 22.0, 22.0, 11.0, 1.2, white(0x66));
            }
            ui.circle(cx, cy, 9.0, (r, g, b, 0xFF));
        }
        let custom_hov = ui.hit(ID_CUSTOM_HEX, 526.0, 337.0, 112.0, 24.0);
        let custom_border = if self.hex_error.is_some() {
            COL_ERR_RED
        } else if self.editing_hex {
            COL_ACCENT_BLUE
        } else {
            (0x4C, 0x4C, 0x56, 0xFF)
        };
        ui.fill(526.0, 337.0, 112.0, 24.0, 12.0, if custom_hov { COL_BTN_SEC_HOV } else { (0x2F, 0x2F, 0x36, 0xFF) });
        ui.outline(526.0, 337.0, 112.0, 24.0, 12.0, 1.0, custom_border);
        let custom_dot = config::tint_rgb(&self.cfg.dock_tint_color).unwrap_or((10, 132, 255));
        ui.circle(540.0, 349.0, 6.0, (custom_dot.0, custom_dot.1, custom_dot.2, 0xFF));
        let custom_lbl = if self.editing_hex {
            self.hex_buffer.as_str()
        } else if cur_color == TINT_CUSTOM {
            self.cfg.dock_tint_color.as_str()
        } else {
            t("Custom…")
        };
        ui.text_mid(552.0, 349.0, custom_lbl, 11.5, 600, COL_INK_PRIMARY, 82.0);
        self.draw_focus_ring(ui, ID_CUSTOM_HEX, [526.0, 337.0, 112.0, 24.0], 12.0);

        let eff = effective_tint_strength(self.cfg.dock_tint_strength, self.telemetry.win10_fallback_locked);
        ui.hit(id_of(Key::DockTintStrength), 654.0, 337.0, 182.0, 24.0);
        ui.fill(654.0, 337.0, 182.0, 24.0, 6.0, (0x1A, 0x1A, 0x1E, 0xFF));
        ui.outline(654.0, 337.0, 182.0, 24.0, 6.0, 1.0, (0x36, 0x36, 0x3E, 0xFF));
        let strength_txt = if let Some(err) = self.hex_error {
            t(err).to_string()
        } else if self.telemetry.win10_fallback_locked {
            format!("Strength: {eff:.2} (Win10 floor)")
        } else {
            format!("Strength: {eff:.2} (#241F1C / #F9F7F5)")
        };
        let strength_col = if self.hex_error.is_some() { COL_DANGER_INK } else { COL_INK_SEG };
        ui.text_mid(662.0, 349.0, &strength_txt, 10.0, 400, strength_col, 168.0);
        self.draw_focus_ring(ui, id_of(Key::DockTintStrength), [654.0, 337.0, 182.0, 24.0], 6.0);
    }

    fn draw_behavior_card(&self, ui: &mut Ui) {
        // Card 3: Behavior & Visual Effects — 7 Toggles (y = 390..584)
        ui.fill(CONTENT_X, 390.0, CARD_W, 194.0, CARD_R, COL_CARD_BG);
        ui.outline(CONTENT_X, 390.0, CARD_W, 194.0, CARD_R, 1.0, COL_CARD_BORDER);
        ui.text(250.0, 402.0, t("BEHAVIOR & VISUAL EFFECTS (7 TOGGLES)"), 11.0, 700, COL_INK_SECONDARY, 420.0);
        let live_helper = if self.telemetry.win10_fallback_locked {
            t("Live Glass is disabled on Windows 10 to prevent the yellow capture border. Frosted translucent mode is active.")
        } else {
            t("Win11 WGC capture (auto-OFF Win10)")
        };
        let left_toggles: [(Key, &str, &str, bool); 4] = [
            (Key::LiveGlass, t("Live Glass"), live_helper, self.telemetry.win10_fallback_locked),
            (Key::Tiles, t("Icon Tiles"), t("macOS squircle tile normalization"), false),
            (Key::AutoHide, t("Auto-Hide"), t("Edge trigger 3 DIP (min 4 px) · delay 350 ms · Off / Always / Smart"), false),
            (Key::Genie, t("Genie Minimize"), t("D3D11 128-row GPU mesh (560ms)"), false),
        ];
        for (idx, &(key, label, sub, locked)) in left_toggles.iter().enumerate() {
            let ry = 423.0 + idx as f32 * 40.0;
            ui.text(250.0, ry, label, 13.0, 600, if locked { COL_INK_SECONDARY } else { COL_INK_PRIMARY }, 230.0);
            ui.text(250.0, ry + 15.0, sub, 10.5, 400, COL_INK_SECONDARY, 232.0);
            let on = !locked && self.value(key) >= 0.5;
            self.draw_toggle_pill(ui, id_of(key), 488.0, ry + 2.0, on, locked);
            if idx < 3 {
                ui.fill(250.0, ry + 34.0, 276.0, 1.0, 0.0, white(0x12));
            }
        }
        ui.fill(542.0, 422.0, 1.0, 152.0, 0.0, white(0x1A));
        let right_toggles: [(Key, &str, &str); 4] = [
            (Key::MenuBar, t("Menu Bar"), t("Top 30 DIP bar · requires restart")),
            (Key::SecondaryDocks, t("Secondary Docks"), t("Show dock on extra monitors")),
            (Key::ReduceMotion, t("Reduce Motion"), t("WCAG motion cap (0ms / 150ms)")),
            (Key::LightMode, t("Light Mode"), t("Bright light interface for Dock, menu bar & settings")),
        ];
        for (idx, &(key, label, sub)) in right_toggles.iter().enumerate() {
            let ry = 423.0 + idx as f32 * 40.0;
            ui.text(558.0, ry, label, 13.0, 600, COL_INK_PRIMARY, 232.0);
            ui.text(558.0, ry + 15.0, sub, 10.5, 400, COL_INK_SECONDARY, 232.0);
            self.draw_toggle_pill(ui, id_of(key), 798.0, ry + 2.0, self.value(key) >= 0.5, false);
            if idx < 3 {
                ui.fill(558.0, ry + 34.0, 278.0, 1.0, 0.0, white(0x12));
            }
        }
    }

    fn draw_winrust_tab(&self, ui: &mut Ui) {
        ui.text(CONTENT_X, 66.0, t("WinRust Integration, Hotkeys & Privacy"), 18.0, 700, COL_INK_PRIMARY, 600.0);
        ui.text(
            CONTENT_X,
            88.0,
            t("Deterministic conflict resolution, Ed25519 trust boundary, opt-in privacy & runtime hygiene"),
            11.5,
            400,
            COL_INK_SUBTITLE,
            612.0,
        );
        self.draw_hotkey_card(ui);
        self.draw_managed_updates_card(ui);
        self.draw_privacy_card(ui);
        self.draw_runtime_telemetry_cards(ui);
        self.draw_diagnostics_card(ui);
    }

    fn draw_hotkey_card(&self, ui: &mut Ui) {
        // Card 1: Spotlight Hotkey Mode (y = 108..226)
        ui.fill(CONTENT_X, 108.0, CARD_W, 118.0, CARD_R, COL_CARD_BG);
        ui.outline(CONTENT_X, 108.0, CARD_W, 118.0, CARD_R, 1.0, COL_CARD_BORDER);
        ui.text(250.0, 120.0, t("SPOTLIGHT HOTKEY MODE"), 11.0, 700, COL_INK_SECONDARY, 260.0);
        let det_bg = if self.telemetry.rust_search_detected { COL_WARN_BG } else { COL_CHIP_BG };
        let det_border = if self.telemetry.rust_search_detected { COL_WARN_BORDER } else { (0x0A, 0x84, 0xFF, 0x80) };
        let det_ink = if self.telemetry.rust_search_detected { COL_WARN_INK } else { COL_CHIP_INK };
        let det_lbl = if self.telemetry.rust_search_detected {
            t("rust-search detected")
        } else {
            t("rust-search not installed")
        };
        ui.fill(672.0, 115.0, 164.0, 20.0, 10.0, det_bg);
        ui.outline(672.0, 115.0, 164.0, 20.0, 10.0, 1.0, det_border);
        ui.circle(684.0, 125.0, 3.0, det_ink);
        ui.text_mid(693.0, 125.0, det_lbl, 9.5, 600, det_ink, 138.0);

        ui.fill(250.0, 140.0, 586.0, 32.0, 8.0, COL_SEG_BG);
        ui.outline(250.0, 140.0, 586.0, 32.0, 8.0, 1.0, COL_CARD_BORDER);
        let hk_row = choice_row_index(Key::SpotlightHotkeyMode);
        let cur_hk = self.value(Key::SpotlightHotkeyMode).round() as usize;
        let seg_w = 582.0 / HOTKEY_MODE_NAMES.len() as f32;
        for (j, name) in HOTKEY_MODE_NAMES.iter().enumerate() {
            let sx = 252.0 + j as f32 * seg_w;
            let id = ID_CHOICE + 10 * hk_row + j as u32;
            let hov = ui.hit(id, sx, 142.0, seg_w, 28.0);
            if j == cur_hk {
                ui.fill(sx, 142.0, seg_w, 28.0, 6.0, COL_ACCENT_BLUE);
            } else if hov {
                ui.fill(sx, 142.0, seg_w, 28.0, 6.0, white(0x14));
            }
            let lbl = t(name);
            let lw = ui.text_w(lbl, 12.0, if j == cur_hk { 700 } else { 500 });
            let fg = if j == cur_hk { COL_INK_ON_BLUE } else { COL_INK_SEG };
            ui.text_mid(sx + (seg_w - lw) / 2.0, 156.0, lbl, 12.0, if j == cur_hk { 700 } else { 500 }, fg, seg_w - 6.0);
        }
        self.draw_focus_ring(ui, ID_CHOICE + 10 * hk_row, [250.0, 140.0, 586.0, 32.0], 8.0);

        let res = self.current_hotkey_resolution();
        if let Some(err) = &res.conflict_error {
            ui.fill(250.0, 181.0, 586.0, 34.0, 8.0, COL_DANGER_BG);
            ui.outline(250.0, 181.0, 586.0, 34.0, 8.0, 1.0, COL_ERR_RED);
            ui.text_mid(262.0, 198.0, t(err), 11.0, 600, COL_DANGER_INK, 560.0);
        } else {
            ui.fill(250.0, 181.0, 586.0, 34.0, 8.0, COL_INFO_BG);
            ui.outline(250.0, 181.0, 586.0, 34.0, 8.0, 1.0, (0x0A, 0x84, 0xFF, 0x8C));
            ui.circle(267.0, 198.0, 7.0, COL_ACCENT_BLUE);
            ui.text_mid(265.0, 198.0, "i", 10.0, 800, COL_INK_ON_BLUE, 12.0);
            let status_copy = match res.active_chord {
                ActiveChord::CtrlAltSpace if res.rust_search_detected => {
                    t("Alt+Space is used by WinRust Search → Ctrl+Alt+Space")
                }
                ActiveChord::AltSpace => t("Standalone mode — Spotlight uses Alt+Space"),
                ActiveChord::CtrlAltSpace => "Ctrl+Alt+Space",
                ActiveChord::None => t("Spotlight hotkey is disabled"),
            };
            ui.text_mid(282.0, 198.0, status_copy, 12.0, 600, COL_INFO_INK, 430.0);
            ui.fill(722.0, 187.0, 104.0, 22.0, 5.0, COL_ACCENT_BLUE);
            let bw = ui.text_w(res.badge, 10.5, 700);
            ui.text_mid(722.0 + (104.0 - bw) / 2.0, 198.0, res.badge, 10.5, 700, COL_INK_ON_BLUE, 98.0);
        }
    }

    fn draw_managed_updates_card(&self, ui: &mut Ui) {
        // Card 2: WinRust Managed Updates — strictly read-only, 0 self-updater toggles (y = 236..314)
        ui.fill(CONTENT_X, 236.0, CARD_W, 78.0, CARD_R, COL_UPDATE_BG);
        ui.outline(CONTENT_X, 236.0, CARD_W, 78.0, CARD_R, 1.0, (0x30, 0xD1, 0x58, 0x8C));
        ui.fill(250.0, 253.0, 42.0, 42.0, 10.0, (0x1E, 0x3B, 0x2A, 0xFF));
        ui.outline(250.0, 253.0, 42.0, 42.0, 10.0, 1.0, (0x30, 0xD1, 0x58, 0xA6));
        ui.line(271.0, 261.0, 281.0, 265.0, 1.8, COL_GREEN);
        ui.line(281.0, 265.0, 281.0, 273.0, 1.8, COL_GREEN);
        ui.line(281.0, 273.0, 271.0, 286.5, 1.8, COL_GREEN);
        ui.line(271.0, 286.5, 261.0, 273.0, 1.8, COL_GREEN);
        ui.line(261.0, 273.0, 261.0, 265.0, 1.8, COL_GREEN);
        ui.line(261.0, 265.0, 271.0, 261.0, 1.8, COL_GREEN);
        ui.fill(267.0, 272.0, 8.0, 6.5, 1.5, COL_GREEN);
        ui.outline(268.5, 268.0, 5.0, 5.0, 2.5, 1.5, COL_GREEN);
        ui.text(306.0, 248.0, t("WinRust Managed Updates"), 13.5, 700, COL_INK_PRIMARY, 186.0);
        ui.fill(496.0, 247.0, 118.0, 20.0, 10.0, COL_GREEN);
        let ev_lbl = t("Ed25519 Verified");
        let ev_w = ui.text_w(ev_lbl, 10.0, 700);
        ui.text_mid(496.0 + (118.0 - ev_w) / 2.0, 257.0, ev_lbl, 10.0, 700, COL_UPDATE_BADGE_INK, 112.0);
        ui.fill(622.0, 247.0, 114.0, 20.0, 10.0, COL_UPDATE_OFF_BG);
        ui.outline(622.0, 247.0, 114.0, 20.0, 10.0, 1.0, (0x30, 0xD1, 0x58, 0x73));
        let off_lbl = t("UpdateCheck=OFF");
        let off_w = ui.text_w(off_lbl, 9.5, 600);
        ui.text_mid(622.0 + (114.0 - off_w) / 2.0, 257.0, off_lbl, 9.5, 600, COL_UPDATE_OFF_INK, 108.0);
        ui.text(
            306.0,
            270.0,
            t("Updated securely via WinRust Ed25519 Updater — external GitHub self-updater is disabled."),
            11.5,
            400,
            COL_UPDATE_BODY,
            530.0,
        );
        ui.text(
            306.0,
            288.0,
            "winrust-manifest 1 + SHA-256 · api.github.com self-updater compiled out",
            10.0,
            400,
            COL_UPDATE_MONO,
            530.0,
        );
    }

    fn draw_privacy_card(&self, ui: &mut Ui) {
        // Card 3: Privacy & Opt-In Features — all default OFF (y = 324..460)
        ui.fill(CONTENT_X, 324.0, CARD_W, 136.0, CARD_R, COL_CARD_BG);
        ui.outline(CONTENT_X, 324.0, CARD_W, 136.0, CARD_R, 1.0, COL_CARD_BORDER);
        ui.text(250.0, 336.0, t("PRIVACY & OPT-IN FEATURES"), 11.0, 700, COL_INK_SECONDARY, 280.0);
        ui.fill(692.0, 331.0, 144.0, 20.0, 10.0, (0x2F, 0x2F, 0x38, 0xFF));
        ui.outline(692.0, 331.0, 144.0, 20.0, 10.0, 1.0, (0x4D, 0x4D, 0x58, 0xFF));
        let pbadge = t("Default OFF (Zero Cloud)");
        let pbw = ui.text_w(pbadge, 9.5, 600);
        ui.text_mid(692.0 + (144.0 - pbw) / 2.0, 341.0, pbadge, 9.5, 600, (0xD8, 0xD8, 0xE0, 0xFF), 138.0);
        let privacy_rows: [(Key, &str, &str, bool); 3] = [
            (Key::AiUsage, t("AI Usage"), t("Scan local ~/.claude & ~/.codex JSONL logs for desktop widget"), false),
            (Key::ClaudeOAuth, t("Claude OAuth"), t("Opt-in network query to api.anthropic.com (0 calls by default)"), !self.cfg.ai_usage),
            (Key::Widgets, t("Desktop Widgets"), t("Disabled by default to prevent overlap with WinRust desktop"), false),
        ];
        for (idx, &(key, label, sub, disabled)) in privacy_rows.iter().enumerate() {
            let cy = 367.0 + idx as f32 * 31.0;
            let on = self.value(key) >= 0.5;
            ui.text_mid(250.0, cy, label, 13.0, 600, COL_INK_PRIMARY, 118.0);
            ui.text_mid(370.0, cy, sub, 11.0, 400, COL_INK_SECONDARY, 380.0);
            let state_lbl = if on { "ON" } else { "OFF" };
            ui.text_mid(758.0, cy, state_lbl, 10.5, 700, if on { COL_GREEN_INK } else { COL_INK_SUBTITLE }, 30.0);
            self.draw_toggle_pill(ui, id_of(key), 798.0, cy - 10.0, on, disabled);
            if idx < 2 {
                ui.fill(250.0, cy + 16.0, 586.0, 1.0, 0.0, white(0x12));
            }
        }
        ui.text(
            250.0,
            442.0,
            t("Guard: WinKeySpotlight = OFF (protects ReShell Win+1/2/3, Win+`, Win+I) · Weather Open-Meteo inactive"),
            9.5,
            400,
            COL_INK_SECONDARY,
            586.0,
        );
    }

    fn draw_runtime_telemetry_cards(&self, ui: &mut Ui) {
        // Card 4: Runtime Adapter Status — De-Elevation & MemAuto/Eco (y = 470..552)
        ui.fill(CONTENT_X, 470.0, 304.0, 82.0, CARD_R, COL_CARD_BG);
        ui.outline(CONTENT_X, 470.0, 304.0, 82.0, CARD_R, 1.0, COL_CARD_BORDER);
        ui.text(248.0, 482.0, t("DE-ELEVATION LAUNCH"), 11.0, 700, COL_INK_SECONDARY, 190.0);
        ui.fill(462.0, 478.0, 60.0, 18.0, 9.0, COL_GREEN_BG);
        ui.outline(462.0, 478.0, 60.0, 18.0, 9.0, 1.0, (0x30, 0xD1, 0x58, 0xA6));
        let de_badge = t(self.telemetry.deelevation_badge);
        let debw = ui.text_w(de_badge, 9.5, 700);
        ui.text_mid(462.0 + (60.0 - debw) / 2.0, 487.0, de_badge, 9.5, 700, COL_GREEN_INK, 56.0);
        ui.text(248.0, 502.0, &format!("Token Donor: {}", self.telemetry.donor_processes), 12.0, 600, COL_INK_PRIMARY, 274.0);
        ui.text(248.0, 519.0, t("Child apps never inherit High IL Admin token"), 10.5, 400, COL_INK_SUBTITLE, 274.0);
        ui.text(248.0, 535.0, self.telemetry.scoped_uipi_summary, 9.5, 400, COL_INK_SIDE_HEADER, 274.0);

        ui.fill(548.0, 470.0, 304.0, 82.0, CARD_R, COL_CARD_BG);
        ui.outline(548.0, 470.0, 304.0, 82.0, CARD_R, 1.0, COL_CARD_BORDER);
        ui.text(564.0, 482.0, t("MEMAUTO & ECO LOOPS"), 11.0, 700, COL_INK_SECONDARY, 190.0);
        let mem_badge = if self.telemetry.mem_auto_synced == "SYNCED" || self.telemetry.eco_synced == "SYNCED" {
            t("SYNCED")
        } else {
            t("IDLE")
        };
        ui.fill(778.0, 478.0, 60.0, 18.0, 9.0, COL_GREEN_BG);
        ui.outline(778.0, 478.0, 60.0, 18.0, 9.0, 1.0, (0x30, 0xD1, 0x58, 0xA6));
        let mbw = ui.text_w(mem_badge, 9.5, 700);
        ui.text_mid(778.0 + (60.0 - mbw) / 2.0, 487.0, mem_badge, 9.5, 700, COL_GREEN_INK, 56.0);
        ui.text(564.0, 502.0, "rtaskmgr-win32 Cross-Plugin Loops", 12.0, 600, COL_INK_PRIMARY, 274.0);
        ui.text(564.0, 519.0, t("autopurge.txt (10s) & profile.txt (Game Mode)"), 10.5, 400, COL_INK_SUBTITLE, 274.0);
        ui.text(564.0, 535.0, "eco::KEEP protects topbar.exe & reshell.exe", 9.5, 400, COL_INK_SIDE_HEADER, 274.0);
    }

    /// Card 5: `DIAGNOSTICS & WATCHDOG` (`M-D8` Panel C, `[232, 562, 620, 76]`, `10` DIP bottom margin).
    fn draw_diagnostics_card(&self, ui: &mut Ui) {
        let [cx, cy, cw, ch] = SETTINGS_DIAG_CARD_RECT_DIP;
        ui.fill(cx, cy, cw, ch, CARD_R, COL_CARD_BG);
        ui.outline(cx, cy, cw, ch, CARD_R, 1.0, COL_CARD_BORDER);

        // Header + overall async state pill
        ui.text(cx + 16.0, cy + 11.0, t("DIAGNOSTICS & WATCHDOG"), 11.0, 700, COL_INK_SECONDARY, 220.0);
        let (st_bg, st_bd, st_ink, st_lbl) = match self.diag_state {
            DiagLoadState::Loading => (COL_DIAG_LOAD_BG, COL_DIAG_LOAD_BORDER, COL_DIAG_LOAD_INK, t("Loading")),
            DiagLoadState::Ready => (COL_DIAG_OK_BG, COL_DIAG_OK_BORDER, COL_DIAG_OK_INK, t("Ready")),
            DiagLoadState::Alert => (COL_DIAG_ERR_BG, COL_DIAG_ERR_BORDER, COL_DIAG_ERR_INK, t("Alert")),
        };
        ui.fill(cx + 188.0, cy + 8.0, 62.0, 18.0, 9.0, st_bg);
        ui.outline(cx + 188.0, cy + 8.0, 62.0, 18.0, 9.0, 1.0, st_bd);
        let st_w = ui.text_w(st_lbl, 9.5, 700).min(56.0);
        ui.text_mid(cx + 188.0 + (62.0 - st_w) * 0.5, cy + 17.0, st_lbl, 9.5, 700, st_ink, 56.0);

        // Right-top toggle: MACDOCK_DIAG=1 (default OFF, 38x20)
        ui.text_mid(cx + 462.0, cy + 18.0, "MACDOCK_DIAG=1", 10.0, 600, COL_INK_SUBTITLE, 108.0);
        self.draw_toggle_pill(ui, ID_DIAG_TOGGLE, cx + 566.0, cy + 8.0, self.diag_enabled, false);

        // Bottom-left status pills: ReShell, hang.log, trace
        let (rs_bg, rs_bd, rs_ink, rs_lbl) = match self.diag_state {
            DiagLoadState::Loading => (COL_DIAG_LOAD_BG, COL_DIAG_LOAD_BORDER, COL_DIAG_LOAD_INK, "ReShell: Checking"),
            _ if self.telemetry.watchdog_ok => (COL_DIAG_OK_BG, COL_DIAG_OK_BORDER, COL_DIAG_OK_INK, "ReShell: OK 0/3"),
            _ => (COL_DIAG_ERR_BG, COL_DIAG_ERR_BORDER, COL_DIAG_ERR_INK, "ReShell: 3/3 --restore"),
        };
        let pill_y = cy + 40.0;
        ui.fill(cx + 16.0, pill_y, 136.0, 22.0, 11.0, rs_bg);
        ui.outline(cx + 16.0, pill_y, 136.0, 22.0, 11.0, 1.0, rs_bd);
        ui.text_mid(cx + 24.0, pill_y + 11.0, rs_lbl, 9.8, 600, rs_ink, 122.0);

        let (hl_bg, hl_bd, hl_ink, hl_lbl) = match self.diag_state {
            DiagLoadState::Loading => (COL_DIAG_LOAD_BG, COL_DIAG_LOAD_BORDER, COL_DIAG_LOAD_INK, "hang.log: …"),
            _ if self.has_hang_log => (COL_DIAG_WARN_BG, COL_DIAG_WARN_BORDER, COL_DIAG_WARN_INK, "hang.log: Found"),
            _ => (COL_DIAG_OK_BG, COL_DIAG_OK_BORDER, COL_DIAG_OK_INK, "hang.log: None"),
        };
        ui.fill(cx + 158.0, pill_y, 114.0, 22.0, 11.0, hl_bg);
        ui.outline(cx + 158.0, pill_y, 114.0, 22.0, 11.0, 1.0, hl_bd);
        ui.text_mid(cx + 166.0, pill_y + 11.0, hl_lbl, 9.8, 600, hl_ink, 100.0);

        let (tr_bg, tr_bd, tr_ink, tr_lbl) = match (self.diag_state, self.trace_status) {
            (DiagLoadState::Loading, _) => (COL_DIAG_LOAD_BG, COL_DIAG_LOAD_BORDER, COL_DIAG_LOAD_INK, "trace: …"),
            (_, 2) => (COL_DIAG_OK_BG, COL_DIAG_OK_BORDER, COL_DIAG_OK_INK, "trace: Flushed"),
            (_, 1) => (COL_DIAG_WARN_BG, COL_DIAG_WARN_BORDER, COL_DIAG_WARN_INK, "trace: Active"),
            _ => (COL_SEG_BG, COL_CARD_BORDER, COL_INK_SUBTITLE, "trace: Idle"),
        };
        ui.fill(cx + 278.0, pill_y, 104.0, 22.0, 11.0, tr_bg);
        ui.outline(cx + 278.0, pill_y, 104.0, 22.0, 11.0, 1.0, tr_bd);
        ui.text_mid(cx + 286.0, pill_y + 11.0, tr_lbl, 9.8, 600, tr_ink, 90.0);

        // Bottom-right CTA: Open Crash/Hang Log (`174×28, r = 7`, off-UI)
        let bx = cx + 430.0;
        let by = cy + 38.0;
        let bhov = ui.hit(ID_DIAG_OPEN_LOG, bx, by, 174.0, 28.0);
        ui.fill(bx, by, 174.0, 28.0, 7.0, if bhov { COL_BTN_SEC_HOV } else { COL_BTN_SEC_BG });
        ui.outline(bx, by, 174.0, 28.0, 7.0, 1.0, COL_DIAG_BTN_BORDER);
        let blbl = t("Open Crash/Hang Log");
        let blw = ui.text_w(blbl, 11.2, 600).min(162.0);
        ui.text_mid(bx + (174.0 - blw) * 0.5, by + 14.0, blbl, 11.2, 600, COL_INK_PRIMARY, 162.0);
        self.draw_focus_ring(ui, ID_DIAG_OPEN_LOG, [bx, by, 174.0, 28.0], 7.0);
    }

    fn draw_secondary_toggle_list(
        &self,
        ui: &mut Ui,
        heading: &str,
        items: &[(Key, &str, Option<&str>)],
        card_h: f32,
    ) -> f32 {
        ui.text(CONTENT_X, 66.0, t(heading), 18.0, 700, COL_INK_PRIMARY, 580.0);
        ui.fill(CONTENT_X, 108.0, CARD_W, card_h, CARD_R, COL_CARD_BG);
        ui.outline(CONTENT_X, 108.0, CARD_W, card_h, CARD_R, 1.0, COL_CARD_BORDER);
        let mut row_top = 112.0;
        for (idx, &(key, label, sub)) in items.iter().enumerate() {
            let row_h = if sub.is_some() { SETTINGS_MENUBAR_BAT_ROW_H_DIP } else { 40.0 };
            if let Some(sub_label) = sub {
                ui.text(250.0, row_top + 8.0, t(label), 13.0, 500, COL_INK_PRIMARY, 500.0);
                ui.text(250.0, row_top + 25.0, t(sub_label), 11.0, 400, COL_INK_SECONDARY, 500.0);
                self.draw_toggle_pill(ui, id_of(key), 798.0, row_top + 14.0, self.value(key) >= 0.5, false);
            } else {
                let cy = row_top + 20.0;
                ui.text_mid(250.0, cy, t(label), 13.0, 500, COL_INK_PRIMARY, 500.0);
                self.draw_toggle_pill(ui, id_of(key), 798.0, cy - 10.0, self.value(key) >= 0.5, false);
            }
            if idx + 1 < items.len() {
                ui.fill(250.0, row_top + row_h, 586.0, 1.0, 0.0, white(0x12));
            }
            row_top += row_h;
        }
        108.0 + card_h + 14.0
    }

    fn draw_menubar_tab(&self, ui: &mut Ui) {
        let items = [
            (Key::MenuBar, "Menu bar", None),
            (Key::MenuBarSolid, "Solid menu bar when a window is maximized", None),
            (Key::BatteryPct, "Battery percentage", Some("Shown in Control Center")),
            (Key::TrayIcons, "Background apps in Control Center & Dock", None),
            (Key::HideTaskbar, "Hide the Windows taskbar", None),
            (Key::Recents, "Show recent apps", None),
            (Key::WindowFan, "Fan out windows on hover", None),
            (Key::Downloads, "Show Downloads stack", None),
            (Key::Batteries, "Wireless device batteries", None),
            (Key::Badges, "Notification badges", None),
        ];
        let y = self.draw_secondary_toggle_list(ui, "Menu Bar & Flyouts", &items, SETTINGS_MENUBAR_CARD_H_DIP);
        button(ui, ID_WIDGETS, CONTENT_X, y, 200.0, t("Edit Widgets…"), false);
        self.draw_footer(ui);
    }

    fn draw_hotkeys_tab(&self, ui: &mut Ui) {
        let items = [
            (Key::Switcher, "Mac-style Alt+Tab", None),
            (Key::ThisScreen, "Alt+Tab: windows on this screen only", None),
            (Key::PerWindow, "Alt+Tab: one entry per window", None),
            (Key::WinSpotlight, "Windows key opens Spotlight", None),
            (Key::LaunchBounce, "Bounce icons while apps open", None),
        ];
        let mut y = self.draw_secondary_toggle_list(ui, "Hotkeys & Switcher", &items, 212.0);
        ui.fill(CONTENT_X, y, CARD_W, 180.0, CARD_R, COL_CARD_BG);
        ui.outline(CONTENT_X, y, CARD_W, 180.0, CARD_R, 1.0, COL_CARD_BORDER);
        let g_out = format!("{:.0} ms", self.cfg.genie_ms);
        self.draw_slider_row(ui, Key::GenieMs, "Minimize duration", "GenieDuration · 150–1200 ms", "150", "1200", &g_out, y + 14.0, config::GENIE_MS.0, 1200.0);
        let ms_out = format!("{:.2}x", self.cfg.magnify_speed);
        self.draw_slider_row(ui, Key::MagnifySpeed, "Magnification speed", "MagnifySpeed · 0.25x–3.0x", "0.25", "3.0", &ms_out, y + 54.0, config::SPEED.0, 3.0);
        let hs_out = format!("{:.2}x", self.cfg.hide_speed);
        self.draw_slider_row(ui, Key::HideSpeed, "Dock show / hide speed", "AutoHideSpeed · 0.25x–3.0x", "0.25", "3.0", &hs_out, y + 94.0, config::SPEED.0, 3.0);
        let hd_out = format!("{:.0} ms", self.cfg.hide_delay_ms);
        self.draw_slider_row(ui, Key::HideDelay, "Hide delay", "AutoHideDelay · 0–1500 ms", "0", "1500", &hd_out, y + 134.0, 0.0, 1500.0);
        y += 192.0;
        button(ui, ID_RESET, CONTENT_X, y, 200.0, t("Reset Animations"), false);
        self.draw_footer(ui);
    }

    fn draw_language_tab(&self, ui: &mut Ui) {
        ui.text(CONTENT_X, 66.0, t("Language & Font"), 18.0, 700, COL_INK_PRIMARY, 580.0);
        ui.fill(CONTENT_X, 108.0, CARD_W, SETTINGS_LANG_CARD_H_DIP, CARD_R, COL_CARD_BG);
        ui.outline(CONTENT_X, 108.0, CARD_W, SETTINGS_LANG_CARD_H_DIP, CARD_R, 1.0, COL_CARD_BORDER);

        // Language dropdown
        let lang_idx = (self.value(Key::Language) as usize).min(LANGUAGES.len() - 1);
        ui.text_mid(250.0, 134.0, t("Language"), 13.0, 600, COL_INK_PRIMARY, 180.0);
        let lhov = ui.hit(ID_LANGUAGE, 636.0, 120.0, 200.0, 28.0);
        ui.fill(636.0, 120.0, 200.0, 28.0, 7.0, if lhov { COL_BTN_SEC_HOV } else { COL_BTN_SEC_BG });
        ui.text_mid(648.0, 134.0, t(LANGUAGES[lang_idx].1), 12.0, 500, COL_INK_PRIMARY, 166.0);
        ui.glyph(822.0, 134.0, '\u{E70D}', 10.0, COL_INK_SECONDARY);
        self.draw_focus_ring(ui, ID_LANGUAGE, [636.0, 120.0, 200.0, 28.0], 7.0);

        ui.fill(250.0, 156.0, 586.0, 1.0, 0.0, white(0x12));

        // Interface font dropdown
        let font_idx = self.value(Key::InterfaceFont) as usize;
        ui.text_mid(250.0, 178.0, t("Interface font"), 13.0, 600, COL_INK_PRIMARY, 180.0);
        let fhov = ui.hit(ID_FONT, 576.0, 164.0, 260.0, 28.0);
        ui.fill(576.0, 164.0, 260.0, 28.0, 7.0, if fhov { COL_BTN_SEC_HOV } else { COL_BTN_SEC_BG });
        ui.text_mid(588.0, 178.0, font_name(font_idx), 12.0, 500, COL_INK_PRIMARY, 224.0);
        ui.glyph(822.0, 178.0, '\u{E70D}', 10.0, COL_INK_SECONDARY);
        self.draw_focus_ring(ui, ID_FONT, [576.0, 164.0, 260.0, 28.0], 7.0);

        ui.fill(250.0, 200.0, 586.0, 1.0, 0.0, white(0x12));

        // Launchpad style
        ui.text_mid(250.0, 222.0, t("All apps"), 13.0, 600, COL_INK_PRIMARY, 180.0);
        let lp_row = choice_row_index(Key::LaunchpadStyle);
        let cur_lp = self.value(Key::LaunchpadStyle).round() as usize;
        for (j, name) in STYLE_NAMES.iter().enumerate() {
            let sx = 596.0 + j as f32 * 120.0;
            let id = ID_CHOICE + 10 * lp_row + j as u32;
            let hov = ui.hit(id, sx, 208.0, 116.0, 28.0);
            ui.fill(sx, 208.0, 116.0, 28.0, 6.0, if j == cur_lp { COL_ACCENT_BLUE } else if hov { COL_BTN_SEC_HOV } else { COL_SEG_BG });
            let lbl = t(name);
            let lw = ui.text_w(lbl, 11.5, 600);
            ui.text_mid(sx + (116.0 - lw) / 2.0, 222.0, lbl, 11.5, 600, if j == cur_lp { COL_INK_ON_BLUE } else { COL_INK_SEG }, 110.0);
        }
        self.draw_focus_ring(ui, ID_CHOICE + 10 * lp_row, [596.0, 208.0, 236.0, 28.0], 6.0);

        // Card 2: Clock & Time options (y = 262..456)
        ui.fill(CONTENT_X, 262.0, CARD_W, 194.0, CARD_R, COL_CARD_BG);
        ui.outline(CONTENT_X, 262.0, CARD_W, 194.0, CARD_R, 1.0, COL_CARD_BORDER);
        ui.text(250.0, 274.0, t("CLOCK & TIME"), 11.0, 700, COL_INK_SECONDARY, 260.0);

        // Row 1: Time format (Auto | 24-hour | 12-hour)
        ui.text_mid(250.0, 308.0, t("Time format"), 13.0, 600, COL_INK_PRIMARY, 160.0);
        ui.fill(496.0, 293.0, 340.0, 30.0, 8.0, COL_SEG_BG);
        ui.outline(496.0, 293.0, 340.0, 30.0, 8.0, 1.0, COL_CARD_BORDER);
        let cf_row = choice_row_index(Key::ClockFormat);
        let cur_cf = self.value(Key::ClockFormat).round() as usize;
        let cf_w = 336.0 / CLOCK_FORMAT_NAMES.len() as f32;
        for (j, name) in CLOCK_FORMAT_NAMES.iter().enumerate() {
            let sx = 498.0 + j as f32 * cf_w;
            let id = ID_CHOICE + 10 * cf_row + j as u32;
            let hov = ui.hit(id, sx, 295.0, cf_w, 26.0);
            if j == cur_cf {
                ui.fill(sx, 295.0, cf_w, 26.0, 6.0, COL_ACCENT_BLUE);
            } else if hov {
                ui.fill(sx, 295.0, cf_w, 26.0, 6.0, white(0x14));
            }
            let lbl = t(name);
            let lw = ui.text_w(lbl, 11.5, if j == cur_cf { 700 } else { 500 });
            let fg = if j == cur_cf { COL_INK_ON_BLUE } else { COL_INK_SEG };
            ui.text_mid(sx + (cf_w - lw) / 2.0, 308.0, lbl, 11.5, if j == cur_cf { 700 } else { 500 }, fg, cf_w - 6.0);
        }
        self.draw_focus_ring(ui, ID_CHOICE + 10 * cf_row, [496.0, 293.0, 340.0, 30.0], 8.0);

        ui.fill(250.0, 332.0, 586.0, 1.0, 0.0, white(0x12));

        // Row 2: Show seconds
        ui.text_mid(250.0, 353.0, t("Show seconds"), 13.0, 500, COL_INK_PRIMARY, 460.0);
        self.draw_toggle_pill(ui, id_of(Key::ClockSeconds), 798.0, 343.0, self.value(Key::ClockSeconds) >= 0.5, false);

        ui.fill(250.0, 374.0, 586.0, 1.0, 0.0, white(0x12));

        // Row 3: Show date
        ui.text_mid(250.0, 395.0, t("Show date"), 13.0, 500, COL_INK_PRIMARY, 460.0);
        self.draw_toggle_pill(ui, id_of(Key::ClockShowDate), 798.0, 385.0, self.value(Key::ClockShowDate) >= 0.5, false);

        ui.fill(250.0, 416.0, 586.0, 1.0, 0.0, white(0x12));

        // Row 4: System date & time button
        ui.text_mid(250.0, 436.0, t("System date & time"), 13.0, 500, COL_INK_PRIMARY, 340.0);
        let dhov = ui.hit(ID_DATETIME, 616.0, 422.0, 220.0, 28.0);
        ui.fill(616.0, 422.0, 220.0, 28.0, 7.0, if dhov { COL_BTN_SEC_HOV } else { COL_BTN_SEC_BG });
        ui.outline(616.0, 422.0, 220.0, 28.0, 7.0, 1.0, COL_BTN_SEC_BORDER);
        let dlbl = t("Date & Time Settings…");
        let dlw = ui.text_w(dlbl, 11.5, 600).min(206.0);
        ui.text_mid(616.0 + (220.0 - dlw) / 2.0, 436.0, dlbl, 11.5, 600, COL_INK_PRIMARY, 206.0);
        self.draw_focus_ring(ui, ID_DATETIME, [616.0, 422.0, 220.0, 28.0], 7.0);

        self.draw_footer(ui);
    }

    fn draw_footer(&self, ui: &mut Ui) {
        ui.fill(SIDEBAR_W, 593.0, FRAME_W - SIDEBAR_W, 1.0, 0.0, white(0x1A));
        let rhov = ui.hit(ID_RESET_ALL, CONTENT_X, 604.0, 124.0, 32.0);
        ui.fill(CONTENT_X, 604.0, 124.0, 32.0, 8.0, if rhov { (0x4A, 0x26, 0x2A, 0xFF) } else { COL_DANGER_BG });
        ui.outline(CONTENT_X, 604.0, 124.0, 32.0, 8.0, 1.0, COL_DANGER_BORDER);
        Self::draw_refresh_icon(ui, 250.0, 620.0, 4.5, 1.4, (0xFF, 0x9B, 0x95, 0xFF));
        ui.text_mid(266.0, 620.0, t("Reset All"), 12.5, 600, COL_DANGER_INK, 84.0);
        self.draw_focus_ring(ui, ID_RESET_ALL, [CONTENT_X, 604.0, 124.0, 32.0], 8.0);

        ui.text_mid(372.0, 620.0, "%APPDATA%\\MacDock\\config.json", 10.5, 400, COL_INK_SECONDARY, 308.0);

        let chov = ui.hit(ID_CONFIG, 692.0, 604.0, 160.0, 32.0);
        ui.fill(692.0, 604.0, 160.0, 32.0, 8.0, if chov { COL_BTN_SEC_HOV } else { COL_BTN_SEC_BG });
        ui.outline(692.0, 604.0, 160.0, 32.0, 8.0, 1.0, COL_BTN_SEC_BORDER);
        ui.outline(706.0, 613.5, 10.5, 13.0, 1.5, 1.4, COL_INK_PRIMARY);
        ui.line(712.5, 613.5, 716.5, 617.5, 1.4, COL_INK_PRIMARY);
        ui.text_mid(726.0, 620.0, t("Open config.json"), 12.5, 600, COL_INK_PRIMARY, 120.0);
        self.draw_focus_ring(ui, ID_CONFIG, [692.0, 604.0, 160.0, 32.0], 8.0);
    }

    fn draw_reset_modal(&self, ui: &mut Ui) {
        ui.fill(0.0, 0.0, FRAME_W, FRAME_H, 0.0, (0, 0, 0, 0xA8));
        let (mx, my, mw, mh) = (214.0, 224.0, 440.0, 196.0);
        ui.fill(mx, my, mw, mh, 14.0, COL_CARD_BG);
        ui.outline(mx, my, mw, mh, 14.0, 1.0, COL_CARD_BORDER);
        ui.text(mx + 22.0, my + 22.0, t("Reset MacDock settings to WinRust defaults?"), 14.5, 700, COL_INK_PRIMARY, mw - 44.0);
        ui.text_wrap(
            mx + 22.0,
            my + 54.0,
            t("Icon size, tint, and behavior return to safe defaults. Privacy toggles stay OFF and your pinned apps stay intact."),
            12.0,
            400,
            COL_INK_SUBTITLE,
            mw - 44.0,
        );
        let chov = ui.hit(ID_RESET_CANCEL, mx + 146.0, my + 144.0, 120.0, 34.0);
        ui.fill(mx + 146.0, my + 144.0, 120.0, 34.0, 8.0, if chov { COL_BTN_SEC_HOV } else { COL_BTN_SEC_BG });
        ui.outline(mx + 146.0, my + 144.0, 120.0, 34.0, 8.0, 1.0, COL_BTN_SEC_BORDER);
        let clbl = t("Cancel");
        let cw = ui.text_w(clbl, 12.5, 600);
        ui.text_mid(mx + 146.0 + (120.0 - cw) / 2.0, my + 161.0, clbl, 12.5, 600, COL_INK_PRIMARY, 110.0);
        self.draw_focus_ring(ui, ID_RESET_CANCEL, [mx + 146.0, my + 144.0, 120.0, 34.0], 8.0);

        let rhov = ui.hit(ID_RESET_CONFIRM, mx + 276.0, my + 144.0, 142.0, 34.0);
        ui.fill(mx + 276.0, my + 144.0, 142.0, 34.0, 8.0, if rhov { (0x4D, 0x26, 0x2A, 0xFF) } else { COL_DANGER_BG });
        ui.outline(mx + 276.0, my + 144.0, 142.0, 34.0, 8.0, 1.0, COL_ERR_RED);
        let rlbl = t("Reset to Defaults");
        let rw = ui.text_w(rlbl, 12.5, 700);
        ui.text_mid(mx + 276.0 + (142.0 - rw) / 2.0, my + 161.0, rlbl, 12.5, 700, COL_DANGER_INK, 134.0);
        self.draw_focus_ring(ui, ID_RESET_CONFIRM, [mx + 276.0, my + 144.0, 142.0, 34.0], 8.0);
    }

    fn execute_reset_all(&mut self) {
        self.confirm_reset = false;
        self.editing_hex = false;
        self.hex_error = None;
        reset_to_winrust_defaults(&mut self.cfg);
        crate::i18n::set(&self.cfg.language);
        push(Ev::Settings(Change::ResetAll));
    }
}

const KNOB: f32 = 9.0;

/// macOS settings slider (shared with `fly_widgets.rs`): thin track, accent fill up to a white knob.
pub(crate) fn slider(ui: &mut Ui, id: u32, x: f32, y: f32, w: f32, f: f32) {
    ui.hit(id, x, y - 6.0, w, 2.0 * KNOB + 12.0);
    let cy = y + KNOB;
    ui.fill(x, cy - 2.0, w, 4.0, 2.0, white(0x33));
    let kx = x + w * f;
    ui.fill(x, cy - 2.0, (kx - x).max(4.0), 4.0, 2.0, (ACCENT.0, ACCENT.1, ACCENT.2, 255));
    let kx = kx.clamp(x + KNOB, x + w - KNOB);
    ui.circle(kx, cy + 1.0, KNOB, (0, 0, 0, 0x40));
    ui.circle(kx, cy, KNOB, white(255));
}

/// Shared button primitive (consumed by `fly_widgets.rs` and secondary Settings tabs).
pub(crate) fn button(ui: &mut Ui, id: u32, x: f32, y: f32, w: f32, text: &str, primary: bool) {
    let hov = ui.hit(id, x, y, w, 30.0);
    let fill = match (primary, hov) {
        (true, false) => COL_ACCENT_BLUE,
        (true, true) => (0x30, 0x98, 0xFF, 255),
        (false, false) => COL_BTN_SEC_BG,
        (false, true) => COL_BTN_SEC_HOV,
    };
    let fg = if primary { COL_INK_ON_BLUE } else { COL_INK_PRIMARY };
    ui.fill(x, y, w, 30.0, 8.0, fill);
    let tw = ui.text_w(text, 13.0, if primary { 700 } else { 500 });
    ui.text_mid(x + (w - tw) / 2.0, y + 15.0, text, 13.0, if primary { 700 } else { 500 }, fg, 0.0);
}

/// Shared destructive button primitive (consumed by `fly_widgets.rs`).
pub(crate) fn button_red(ui: &mut Ui, id: u32, x: f32, y: f32, w: f32, text: &str) {
    let hov = ui.hit(id, x, y, w, 30.0);
    ui.fill(x, y, w, 30.0, 8.0, if hov { (0x4D, 0x26, 0x2A, 0xFF) } else { COL_DANGER_BG });
    ui.outline(x, y, w, 30.0, 8.0, 1.0, COL_ERR_RED);
    let tw = ui.text_w(text, 13.0, 600);
    ui.text_mid(x + (w - tw) / 2.0, y + 15.0, text, 13.0, 600, COL_DANGER_INK, 0.0);
}

/// Close, minimize, zoom macOS traffic lights (shared with `fly_widgets.rs`).
pub(crate) fn traffic_lights(ui: &mut Ui, cy: f32) {
    traffic_lights_at(ui, 8.0, cy);
}

fn traffic_lights_at(ui: &mut Ui, x0: f32, cy: f32) {
    const R: f32 = 6.0;
    const STEP: f32 = 20.0;
    let over: Vec<bool> = (0..3)
        .map(|i| ui.hit(ID_CLOSE + i, x0 + i as f32 * STEP - R - 2.0, cy - R - 3.0, 2.0 * R + 4.0, 2.0 * R + 6.0))
        .collect();
    let hov = over.iter().any(|&h| h);
    let colors = [(0xFF, 0x5F, 0x57, 255), (0xFE, 0xBC, 0x2E, 255), (0x28, 0xC8, 0x40, 255)];
    let mark = (0x4D, 0x00, 0x00, 0xCC);
    for (i, c) in colors.iter().enumerate() {
        let cx = x0 + i as f32 * STEP;
        ui.circle(cx, cy, R, *c);
        if !hov {
            continue;
        }
        let d = 2.6;
        match i {
            0 => {
                ui.line(cx - d, cy - d, cx + d, cy + d, 1.2, mark);
                ui.line(cx - d, cy + d, cx + d, cy - d, 1.2, mark);
            }
            1 => ui.line(cx - 3.2, cy, cx + 3.2, cy, 1.2, mark),
            _ => {
                ui.line(cx - 3.2, cy, cx + 3.2, cy, 1.2, mark);
                ui.line(cx, cy - 3.2, cx, cy + 3.2, 1.2, mark);
            }
        }
    }
}

impl Content for Settings {
    fn width(&self) -> f32 {
        FRAME_W + 2.0 * MARGIN
    }

    fn padding(&self) -> (f32, f32) {
        (0.0, 0.0)
    }

    fn panel_fill(&self) -> Option<(u8, u8, u8, u8)> {
        self.cfg.light_mode.then_some((0xF2, 0xF2, 0xF7, 0xF5))
    }

    fn panel_rim(&self) -> Option<(u8, u8, u8, u8)> {
        self.cfg.light_mode.then_some((0x00, 0x00, 0x00, 0x26))
    }

    fn drag_area(&self, _x: f32, y: f32) -> bool {
        !self.confirm_reset && y < TITLEBAR_H
    }

    fn redraw_on_move(&self) -> bool {
        false
    }

    fn motion(&self) -> bool {
        !self.cfg.reduce_motion
    }

    fn opened(&mut self, hwnd: isize) {
        self.hwnd = hwnd;
        self.request_async_telemetry();
    }

    fn period_ms(&self) -> u32 {
        5000 // Live ecosystem telemetry poll (5s) offloaded to async worker
    }

    fn tick(&mut self) {
        self.request_async_telemetry();
    }

    fn data(&mut self) {
        let snap = self.diag_slot.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(s) = snap {
            self.telemetry = s.telemetry;
            self.has_hang_log = s.has_hang_log;
            self.diag_enabled = s.diag_enabled;
            self.trace_status = s.trace_status;
            self.diag_state = if !self.telemetry.watchdog_ok || self.has_hang_log {
                DiagLoadState::Alert
            } else {
                DiagLoadState::Ready
            };
        }
    }

    fn draw(&mut self, ui: &mut Ui) -> f32 {
        self.draw_titlebar(ui);
        self.draw_sidebar(ui);
        match self.pane {
            0 => self.draw_appearance_tab(ui),
            1 => self.draw_winrust_tab(ui),
            2 => self.draw_menubar_tab(ui),
            3 => self.draw_hotkeys_tab(ui),
            _ => self.draw_language_tab(ui),
        }
        if self.confirm_reset {
            self.draw_reset_modal(ui);
        }
        FRAME_H
    }

    fn press(&mut self, id: u32, fx: f32) {
        if !self.confirm_reset {
            self.slide(id, fx, false);
        }
    }

    fn drag(&mut self, id: u32, fx: f32) {
        if !self.confirm_reset {
            self.slide(id, fx, false);
        }
    }

    fn release(&mut self, id: u32, fx: f32) {
        if !self.confirm_reset {
            self.slide(id, fx, true);
        }
    }

    fn escape(&mut self) -> Cmd {
        if self.confirm_reset {
            self.confirm_reset = false;
            return Cmd::None;
        }
        if self.editing_hex {
            self.editing_hex = false;
            self.hex_error = None;
            return Cmd::None;
        }
        Cmd::Close
    }

    fn char(&mut self, c: char) -> Cmd {
        if !self.editing_hex {
            return Cmd::None;
        }
        if c == '\x08' {
            self.hex_buffer.pop();
            self.hex_error = None;
        } else if c == '\r' || c == '\n' {
            match apply_custom_hex(&mut self.cfg, &self.hex_buffer) {
                Ok(_) => {
                    self.editing_hex = false;
                    self.hex_error = None;
                    if let Some((r, g, b)) = config::tint_rgb(&self.cfg.dock_tint_color) {
                        let packed = ((r as u32) << 16 | (g as u32) << 8 | b as u32) as f64;
                        push(Ev::Settings(Change::Set(Key::DockTintColor, CUSTOM_RGB + packed, true)));
                    }
                }
                Err(msg) => self.hex_error = Some(msg),
            }
        } else if (c == '#' || c.is_ascii_hexdigit()) && self.hex_buffer.len() < 7 {
            self.hex_buffer.push(c);
            self.hex_error = None;
        }
        Cmd::None
    }

    fn key(&mut self, vk: u32) -> Cmd {
        const VK_TAB: u32 = 0x09;
        const VK_RETURN: u32 = 0x0D;
        const VK_SPACE: u32 = 0x20;
        const VK_LEFT: u32 = 0x25;
        const VK_RIGHT: u32 = 0x27;
        const VK_SHIFT: i32 = 0x10;
        let shift = unsafe { (GetKeyState(VK_SHIFT) as u16 & 0x8000) != 0 };
        match vk {
            VK_TAB => {
                self.advance_focus(shift);
                Cmd::None
            }
            VK_LEFT => {
                self.nudge_focused(-1, shift);
                Cmd::None
            }
            VK_RIGHT => {
                self.nudge_focused(1, shift);
                Cmd::None
            }
            VK_SPACE | VK_RETURN if !self.editing_hex => {
                if let Some(id) = self.focused {
                    self.click(id, 0.5)
                } else {
                    Cmd::None
                }
            }
            _ => Cmd::None,
        }
    }

    fn click_at(&mut self, id: u32, fx: f32, owner: HWND, anchor: (i32, i32)) -> Cmd {
        if self.confirm_reset {
            return self.click(id, fx);
        }
        if id == ID_CUSTOM_HEX {
            let start = config::tint_rgb(&self.cfg.dock_tint_color).unwrap_or((10, 132, 255));
            if let Some(rgb) = pick_colour(owner, start) {
                self.hex_error = None;
                self.editing_hex = false;
                let packed = ((rgb.0 as u32) << 16 | (rgb.1 as u32) << 8 | rgb.2 as u32) as f64;
                self.set(Key::DockTintColor, CUSTOM_RGB + packed, true);
            } else {
                self.editing_hex = true;
                self.hex_buffer = format!("#{:02X}{:02X}{:02X}", start.0, start.1, start.2);
            }
            return Cmd::None;
        }
        let (key, options): (Key, Vec<&str>) = match id {
            ID_LANGUAGE => (Key::Language, LANGUAGES.iter().map(|&(_, name)| t(name)).collect()),
            ID_FONT => (
                Key::InterfaceFont,
                (0..crate::gfx::interface_fonts().len()).map(font_name).collect(),
            ),
            _ => return self.click(id, fx),
        };
        let selected = self.value(key) as usize;
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return Cmd::None };
            for (index, name) in options.iter().enumerate() {
                let label = crate::shell::wide(name);
                let flags = if index == selected { MF_STRING | MF_CHECKED } else { MF_STRING };
                if AppendMenuW(menu, flags, index + 1, PCWSTR(label.as_ptr())).is_err() {
                    let _ = DestroyMenu(menu);
                    return Cmd::None;
                }
            }
            let mut flags = TPM_RETURNCMD | TPM_NONOTIFY;
            let mut y = anchor.1;
            if id == ID_FONT {
                let dpi = GetDpiForWindow(owner).max(96);
                let monitor = MonitorFromPoint(POINT { x: anchor.0, y }, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let height = if GetMonitorInfoW(monitor, &mut mi).as_bool() {
                    let (edge, height, upwards) =
                        font_menu_layout(y, mi.rcWork.top, mi.rcWork.bottom, dpi);
                    y = edge;
                    if upwards {
                        flags |= TPM_BOTTOMALIGN;
                    }
                    height
                } else {
                    280 * dpi / 96
                };
                let info = MENUINFO {
                    cbSize: std::mem::size_of::<MENUINFO>() as u32,
                    fMask: MIM_MAXHEIGHT,
                    cyMax: height,
                    ..Default::default()
                };
                if SetMenuInfo(menu, &info).is_err() {
                    let _ = DestroyMenu(menu);
                    return Cmd::None;
                }
            }
            let _modal = crate::hang::ModalGuard::enter();
            let choice = TrackPopupMenu(menu, flags, anchor.0, y, 0, owner, None).0;
            let _ = DestroyMenu(menu);
            if choice > 0 {
                self.set(key, (choice - 1) as f64, true);
            }
        }
        Cmd::None
    }

    fn click(&mut self, id: u32, _fx: f32) -> Cmd {
        if self.confirm_reset {
            match id {
                ID_RESET_CONFIRM => self.execute_reset_all(),
                ID_RESET_CANCEL => self.confirm_reset = false,
                _ => {}
            }
            return Cmd::None;
        }
        self.focused = Some(id);
        match id {
            ID_RESET_ALL => {
                self.confirm_reset = true;
                self.focused = Some(ID_RESET_CANCEL);
            }
            ID_CLOSE => return Cmd::Close,
            ID_MIN => return Cmd::Minimize,
            ID_ZOOM => return Cmd::Zoom,
            ID_RESTART => push(Ev::Settings(Change::Restart)),
            _ if (ID_PANE..ID_PANE + PANES.len() as u32).contains(&id) => {
                self.pane = (id - ID_PANE) as usize;
                self.editing_hex = false;
                self.hex_error = None;
            }
            ID_CONFIG => push(Ev::Settings(Change::OpenConfig)),
            ID_DATETIME => push(Ev::Settings(Change::OpenDateTime)),
            ID_WIDGETS => push(Ev::Settings(Change::EditWidgets(usize::MAX))),
            ID_RESET => {
                reset_animations(&mut self.cfg);
                push(Ev::Settings(Change::ResetAnimations));
            }
            ID_CUSTOM_HEX => {
                self.editing_hex = true;
                self.hex_buffer = self.cfg.dock_tint_color.clone();
            }
            ID_DIAG_TOGGLE => {
                let next = !self.diag_enabled;
                self.diag_enabled = next;
                crate::diag_trace::set_enabled(next);
                self.trace_status = crate::diag_trace::status() as u8;
            }
            ID_DIAG_OPEN_LOG => {
                Self::open_crash_hang_log_async();
            }
            _ if (ID_CHOICE..ID_CHOICE + 10 * CHOICES.len() as u32).contains(&id) => {
                let offset = id - ID_CHOICE;
                let row = (offset / 10) as usize;
                let opt = (offset % 10) as f64;
                if let Some(&key) = CHOICES.get(row) {
                    self.hex_error = None;
                    self.editing_hex = false;
                    self.set(key, opt, true);
                }
            }
            _ => {
                if let Some(k) = Self::key_of(id).filter(|&k| Self::range(k).is_none()) {
                    if k == Key::LiveGlass && self.telemetry.win10_fallback_locked {
                        return Cmd::None;
                    }
                    let v = if self.value(k) >= 0.5 { 0.0 } else { 1.0 };
                    self.set(k, v, true);
                }
            }
        }
        Cmd::None
    }
}

/// The Windows colour picker, opened on `start`; returns the picked RGB or `None` when cancelled.
/// Drops `SLOTS` borrow BEFORE entering modal `ChooseColorW` and arms `hang::ModalGuard`.
fn pick_colour(owner: HWND, start: (u8, u8, u8)) -> Option<(u8, u8, u8)> {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::UI::Controls::Dialogs::{
        ChooseColorW, CC_ANYCOLOR, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW,
    };
    thread_local! {
        static SLOTS: std::cell::RefCell<[COLORREF; 16]> = const { std::cell::RefCell::new([COLORREF(0xFFFFFF); 16]) };
    }
    let bgr = |(r, g, b): (u8, u8, u8)| COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16);
    let mut local_slots = SLOTS.with(|slots| {
        slots.try_borrow().map(|s| *s).unwrap_or([COLORREF(0xFFFFFF); 16])
    });
    let mut cc = CHOOSECOLORW {
        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: owner,
        rgbResult: bgr(start),
        lpCustColors: local_slots.as_mut_ptr(),
        Flags: CC_RGBINIT | CC_FULLOPEN | CC_ANYCOLOR,
        ..Default::default()
    };
    let _modal = crate::hang::ModalGuard::enter();
    let picked = unsafe { ChooseColorW(&mut cc) }.as_bool().then(|| {
        let c = cc.rgbResult.0;
        ((c & 0xFF) as u8, (c >> 8 & 0xFF) as u8, (c >> 16 & 0xFF) as u8)
    });
    SLOTS.with(|slots| {
        if let Ok(mut guard) = slots.try_borrow_mut() {
            *guard = local_slots;
        }
    });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_prg_sa3_10_m07_sliders_swatches_hex_win10_lock_and_reset_safe_defaults() {
        let mut c = Config::default();
        // Sliders clamp strictly within DSG4-M09 bounds
        apply_with_win10(&mut c, Key::IconSize, 4.0, false);
        assert_eq!(c.icon_size, 16.0);
        apply_with_win10(&mut c, Key::IconSize, 250.0, false);
        assert_eq!(c.icon_size, 128.0);
        apply_with_win10(&mut c, Key::Magnify, 0.2, false);
        assert_eq!(c.magnify, 1.0);
        apply_with_win10(&mut c, Key::Magnify, 5.5, false);
        assert_eq!(c.magnify, 3.0);
        apply_with_win10(&mut c, Key::DockGap, -3.0, false);
        assert_eq!(c.dock_gap, 0.0);
        apply_with_win10(&mut c, Key::DockGap, 99.0, false);
        assert_eq!(c.dock_gap, 24.0);
        apply_with_win10(&mut c, Key::DockTintStrength, 1.8, false);
        assert_eq!(c.dock_tint_strength, 1.0);
        assert_eq!(effective_tint_strength(0.35, false), 0.35);
        assert_eq!(effective_tint_strength(0.35, true), 0.88);

        // 5 exact swatches
        assert_eq!(
            config::TINT_COLORS,
            [
                ("blue", (0x0A, 0x84, 0xFF)),
                ("purple", (0xBF, 0x5A, 0xF2)),
                ("pink", (0xFF, 0x37, 0x5F)),
                ("orange", (0xFF, 0x9F, 0x0A)),
                ("green", (0x30, 0xD1, 0x58)),
            ]
        );

        // Custom hex validation (#RRGGBB) rejects invalid and preserves last valid
        assert!(apply_custom_hex(&mut c, "#0a84ff").unwrap());
        assert_eq!(c.dock_tint_color, "#0A84FF");
        assert!(apply_custom_hex(&mut c, "#12345").is_err());
        assert!(apply_custom_hex(&mut c, "0A84FF").is_err());
        assert!(apply_custom_hex(&mut c, "#GGGGGG").is_err());
        assert_eq!(c.dock_tint_color, "#0A84FF");

        // Win10 fallback locks LiveGlass = false
        c.live_glass = true;
        apply_with_win10(&mut c, Key::LiveGlass, 1.0, true);
        assert!(!c.live_glass);

        // 2-step Reset All preserves pinned apps and enforces WinRust privacy defaults OFF
        c.pinned = vec!["custom.exe".into()];
        apply_with_win10(&mut c, Key::AiUsage, 1.0, false);
        apply_with_win10(&mut c, Key::ClaudeOAuth, 1.0, false);
        apply_with_win10(&mut c, Key::Widgets, 1.0, false);
        let mut s = Settings::new(&c);
        assert!(!s.confirm_reset);
        s.click(ID_RESET_ALL, 0.5);
        assert!(s.confirm_reset, "first click must open 2-step confirmation");
        s.click(ID_RESET_CONFIRM, 0.5);
        assert!(!s.confirm_reset);
        assert_eq!(s.cfg.pinned, vec!["custom.exe".to_string()]);
        assert!(!s.cfg.ai_usage);
        assert!(!s.cfg.claude_usage_oauth);
        assert!(!s.cfg.desktop_widgets);
        assert!(!s.cfg.update_check);
        assert!(!s.cfg.win_spotlight);
        assert_eq!(s.cfg.spotlight_hotkey_mode, "auto");
    }

    #[test]
    fn t_prg_sa3_11_m08_winrust_integration_hotkeys_updates_privacy_and_telemetry() {
        let mut c = Config::default();
        // Privacy defaults OFF & updater compiled out
        assert!(!c.ai_usage);
        assert!(!c.claude_usage_oauth);
        assert!(!c.desktop_widgets);
        assert!(!c.win_spotlight);
        assert!(!c.update_check);
        assert!(!winrust_adapter::is_upstream_updater_enabled());

        // 4 SpotlightHotkeyMode values round-trip cleanly
        for (idx, expected) in [
            (0.0, "auto"),
            (1.0, "alt_space"),
            (2.0, "ctrl_alt_space"),
            (3.0, "disabled"),
        ] {
            apply_with_win10(&mut c, Key::SpotlightHotkeyMode, idx, false);
            assert_eq!(c.spotlight_hotkey_mode, expected);
            assert_eq!(value_of(&c, Key::SpotlightHotkeyMode), idx);
        }

        // Conflict resolution with rust-search detected
        apply_with_win10(&mut c, Key::SpotlightHotkeyMode, 0.0, false);
        let mut s = Settings::new(&c);
        s.set_telemetry(winrust_adapter::telemetry_snapshot(
            true,
            true,
            true,
            true,
            true,
            22631,
            true,
            SpotlightHotkeyMode::Auto,
        ));
        let res = s.current_hotkey_resolution();
        assert_eq!(res.active_chord, ActiveChord::CtrlAltSpace);
        assert_eq!(res.badge, "Ctrl+Alt+Space");
        assert_eq!(s.telemetry.deelevation_badge, "MEDIUM");
        assert_eq!(s.telemetry.mem_auto_synced, "SYNCED");
        assert!(s.telemetry.hide_onedrive);
    }

    #[test]
    fn t_prg_sa3_12_restart_banner_keyboard_nav_and_reduce_motion() {
        let mut s = Settings::new(&Config::default());
        assert!(!s.restart_due(), "clean config must not show restart banner");

        // Live setting must NOT trigger restart banner
        s.set(Key::IconSize, 64.0, true);
        assert!(!s.restart_due());

        // Startup-only setting MUST trigger restart banner
        s.set(Key::MenuBar, 0.0, true);
        assert!(s.restart_due());
        assert!(s.focusable_ids().contains(&ID_RESTART));

        // Keyboard Tab / Shift+Tab / Arrow Left-Right / Escape navigation
        let first = s.advance_focus(false);
        assert_eq!(first, Some(ID_PANE));
        let last = s.advance_focus(true);
        assert_eq!(last, Some(ID_RESTART));
        s.focused = Some(id_of(Key::IconSize));
        assert!(s.nudge_focused(1, true));
        assert_eq!(s.cfg.icon_size, 69.0);
        assert!(s.nudge_focused(-1, false));
        assert_eq!(s.cfg.icon_size, 68.0);

        // ReduceMotion policy
        s.set(Key::ReduceMotion, 1.0, true);
        assert!(!s.motion());
        let mp = active_motion_policy(&s.cfg);
        assert_eq!(mp.panel_in_ms, 0);
        assert_eq!(mp.glass_in_ms, 150);
        assert_eq!(mp.genie_minimize_ms, 150);
        assert_eq!(mp.genie_restore_ms, 134);
        assert!(!mp.launch_bounce);

        // Escape cancels confirmation modal before closing window
        s.confirm_reset = true;
        assert!(matches!(s.escape(), Cmd::None));
        assert!(!s.confirm_reset);
        assert!(matches!(s.escape(), Cmd::Close));
    }

    #[test]
    fn font_menu_fits_the_work_area() {
        assert_eq!(font_menu_layout(100, 0, 900, 96), (100, 280, false));
        assert_eq!(font_menu_layout(830, 0, 900, 96), (804, 280, true));
        assert_eq!(font_menu_layout(-90, -400, 0, 144), (-129, 259, true));
        assert_eq!(font_menu_layout(140, 0, 300, 96), (140, 152, false));
    }

    #[test]
    fn every_key_has_an_id() {
        for (i, k) in ALL.iter().enumerate() {
            assert_eq!(id_of(*k), i as u32 + 1);
            assert_eq!(Settings::key_of(i as u32 + 1), Some(*k));
        }
        assert_eq!(ALL.len(), 42);
        assert_eq!(CHOICES.len(), 5);
        assert!(ALL.len() < ID_RESTART as usize);
    }

    #[test]
    fn launchpad_style_focus_tab4_and_nudge() {
        let mut s = Settings::new(&Config::default());
        let lp_id = ID_CHOICE + 10 * choice_row_index(Key::LaunchpadStyle);
        s.set_pane(3);
        assert!(!s.focusable_ids().contains(&lp_id));
        s.set_pane(4);
        let tab4 = s.focusable_ids();
        let cf_id = ID_CHOICE + 10 * choice_row_index(Key::ClockFormat);
        assert_eq!(
            tab4,
            vec![
                ID_PANE,
                ID_PANE + 1,
                ID_PANE + 2,
                ID_PANE + 3,
                ID_PANE + 4,
                ID_LANGUAGE,
                ID_FONT,
                lp_id,
                cf_id,
                id_of(Key::ClockSeconds),
                id_of(Key::ClockShowDate),
                ID_DATETIME,
                ID_RESET_ALL,
                ID_CONFIG,
            ]
        );
        s.focused = Some(lp_id);
        assert_eq!(s.cfg.launchpad_style, "apps");
        assert!(s.nudge_focused(-1, false));
        assert_eq!(s.cfg.launchpad_style, "apps");
        assert!(s.nudge_focused(1, false));
        assert_eq!(s.cfg.launchpad_style, "classic");
        assert!(s.nudge_focused(1, false));
        assert_eq!(s.cfg.launchpad_style, "classic");
        assert!(s.nudge_focused(-1, false));
        assert_eq!(s.cfg.launchpad_style, "apps");
    }

    #[test]
    fn t_prg4_sa1_md8_panel_c_diagnostics_card_and_pane1_restart() {
        assert_eq!(SETTINGS_DIAG_CARD_RECT_DIP, [232.0, 562.0, 620.0, 76.0]);
        assert!(SETTINGS_DIAG_CARD_RECT_DIP[1] + SETTINGS_DIAG_CARD_RECT_DIP[3] <= FRAME_H - 10.0);

        let mut s = Settings::new(&Config::default());
        // Settings::new must stay non-blocking in Loading state until async telemetry finishes
        assert_eq!(s.diag_state(), DiagLoadState::Loading);

        s.set_pane(1);
        let p1 = s.focusable_ids();
        assert!(p1.contains(&ID_DIAG_TOGGLE));
        assert!(p1.contains(&ID_DIAG_OPEN_LOG));

        // Restart button works on Pane 1 too (removed && self.pane != 1)
        s.set(Key::MenuBar, 0.0, true);
        assert!(s.restart_due());
        assert!(s.focusable_ids().contains(&ID_RESTART));

        // Toggling MACDOCK_DIAG flips runtime state
        let before = s.diag_enabled;
        let _ = s.click(ID_DIAG_TOGGLE, 0.5);
        assert_ne!(s.diag_enabled, before);
        let _ = s.click(ID_DIAG_TOGGLE, 0.5);
        assert_eq!(s.diag_enabled, before);
    }

    /// Captures real HiDPI 2x runtime `.png` renders of `DSG4-M09` Settings tabs via `flyout::snapshot`.
    #[test]
    #[ignore]
    fn snapshot_m07_m08_hidpi_2x() {
        crate::i18n::set("en");
        let mut cfg = Config::default();
        cfg.dock_tint = "auto".into();
        cfg.live_glass = true; // Win11 22631 snapshot state (DSG4-M09)
        let mut s = Settings::new(&cfg);
        s.cfg.live_glass = true;
        s.set_telemetry(winrust_adapter::telemetry_snapshot(
            true,
            true,
            true,
            true,
            true,
            22631,
            true,
            SpotlightHotkeyMode::Auto,
        ));
        // Appearance & Dock tab
        s.set_pane(0);
        let (w, h, px) = crate::flyout::snapshot(&mut s, 2.0);
        let tab0 = format!(r"{}\target\prg4_sa1-settings-tab0-2x.png", env!("CARGO_MANIFEST_DIR"));
        assert!(crate::gfx::save_png(&tab0, w, h, &px));

        // WinRust Integration tab (with Restart MacDock banner visible)
        s.set_pane(1);
        s.cfg.menu_bar = false;
        let (w8, h8, px8) = crate::flyout::snapshot(&mut s, 2.0);
        let tab1 = format!(r"{}\target\prg4_sa1-settings-tab1-2x.png", env!("CARGO_MANIFEST_DIR"));
        assert!(crate::gfx::save_png(&tab1, w8, h8, &px8));
    }
}
