//! %APPDATA%\MacDock\config.json, shared with the C# build (same keys, same defaults as Config.cs).

use serde_json::{json, Map, Value};

/// Three-mode dock auto-hide policy (`ADR-003`, synced with `winrust_common::style::AutoHide`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum AutoHideMode {
    /// Dock stays always visible and reserves its desktop work-area strip.
    Off = 0,
    /// Dock hides whenever the pointer leaves it and peeks at the bottom edge trigger.
    #[default]
    Always = 1,
    /// Dock stays visible unless the active foreground window overlaps the dock strip.
    Smart = 2,
}

impl AutoHideMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "0" | "false" | "never" => Some(Self::Off),
            "always" | "1" | "true" | "on" => Some(Self::Always),
            "smart" | "2" | "intellihide" => Some(Self::Smart),
            _ => None,
        }
    }

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Off),
            1 => Some(Self::Always),
            2 => Some(Self::Smart),
            _ => None,
        }
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        if let Some(s) = v.as_str() {
            Self::parse(s)
        } else if let Some(n) = v.as_u64() {
            u8::try_from(n).ok().and_then(Self::from_u8)
        } else {
            v.as_bool().map(Self::from_legacy_bool)
        }
    }

    pub const fn from_legacy_bool(auto_hide: bool) -> Self {
        if auto_hide {
            Self::Always
        } else {
            Self::Off
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Always => "Always",
            Self::Smart => "Smart",
        }
    }

    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }
}

#[derive(Clone)]
pub struct Config {
    pub pinned: Vec<String>,
    pub icon_size: f64,
    pub magnify: f64,
    /// Gap between the dock and the bottom of the screen, in DIPs (0: the plate touches the edge).
    pub dock_gap: f64,
    pub hide_taskbar: bool,
    pub menu_bar: bool,
    pub genie: bool,
    /// Put every app icon on a macOS-style squircle tile.
    pub icon_tiles: bool,
    /// Slide the dock away until the pointer touches the bottom edge (no space reserved for it).
    /// Kept synchronized with [`auto_hide_mode`](Self::auto_hide_mode) for backward compatibility.
    pub auto_hide: bool,
    /// Explicit 3-mode auto-hide policy (`Off` | `Always` | `Smart`, `ADR-003`).
    pub auto_hide_mode: AutoHideMode,
    /// Red unread badges from window titles and Action Center toasts.
    pub badges: bool,
    /// Host the notification-area icons behind a ^ item in the menu bar.
    pub tray_icons: bool,
    /// A maximized window under the menu bar turns the bar solid (dark or light by theme), as macOS does; off keeps
    /// the bar as it is over every window.
    pub menu_bar_solid: bool,
    /// Claude Code / Codex token burn and limits in the menu bar, read from their local logs.
    pub ai_usage: bool,
    /// Tokens per 5-hour Claude block that count as 100% (Claude Code logs no limit itself). None = no %.
    pub claude_limit_5h: Option<u64>,
    /// Ask Anthropic's usage endpoint (with Claude Code's own login) for Claude's real 5-hour / weekly limits.
    pub claude_usage_oauth: bool,
    /// Dock item key → image or exe the user picked as its icon (right-click → Change Icon…).
    pub icon_overrides: Map<String, Value>,
    /// Up to 3 apps that ran unpinned and quit, newest first, shown after a divider like macOS
    /// ({Key, Launch, Exe, Aumid, Name}).
    pub recent: Vec<Value>,
    pub show_recents: bool,
    /// Ask GitHub for a newer MacDock release at start and every 6 hours (nothing installs without a click).
    pub update_check: bool,
    /// Hovering an app with two or more windows fans their snapshots out above its icon.
    pub window_fan: bool,
    /// A tap of the Windows key opens Spotlight instead of Start.
    pub win_spotlight: bool,
    /// A Downloads folder item before the Trash; click lists the newest files.
    pub downloads_stack: bool,
    /// A Batteries tile before Downloads: the charge of wireless mice, keyboards and headsets (wireless.rs).
    pub dock_batteries: bool,
    /// The battery percentage next to the battery icon (off like macOS; still shown at 20% or less).
    pub battery_percent: bool,
    /// Show a dock on secondary monitors, in addition to the primary monitor.
    pub secondary_docks: bool,
    /// macOS-style widgets on the desktop (clock, date, battery, system).
    /// Layout lives in its own `"Widgets"` object (`widget_cfg.rs`), written by the widget window.
    pub desktop_widgets: bool,
    /// macOS-style Alt+Tab: one icon per app in a frosted panel (replaces the Windows switcher).
    pub app_switcher: bool,
    /// Alt+Tab lists only the windows on the monitor it opens on (and the current virtual desktop always).
    pub switcher_this_screen: bool,
    /// Alt+Tab lists each window on its own (titled, in Z-order) instead of one icon per app.
    pub switcher_per_window: bool,
    /// How long the Genie minimize takes, in ms (restoring takes a little less).
    pub genie_ms: f64,
    /// Multiplier on how fast icons grow and shrink under the pointer.
    pub magnify_speed: f64,
    /// How long a hidden dock lingers after the pointer leaves, in ms.
    pub hide_delay_ms: f64,
    /// Multiplier on how fast an auto-hiding dock slides in and out.
    pub hide_speed: f64,
    /// Snap instead of animating: magnification, auto-hide and a very short minimize.
    pub reduce_motion: bool,
    /// The dock's glass shows the app windows behind it, captured live (backdrop.rs). Off: the wallpaper only,
    /// for GPUs or drivers that struggle with window capture.
    pub live_glass: bool,
    /// An app's icon bounces while it starts, as on macOS (#18: some want it still).
    pub launch_bounce: bool,
    /// A colour laid over the dock's glass: "none" (clear, the default), "auto" (dark in Windows dark mode,
    /// light otherwise), "dark", "light" or "color" (dock_tint_color).
    pub dock_tint: String,
    /// For "color": blue, purple, pink, orange, green, or any "#RRGGBB".
    pub dock_tint_color: String,
    /// How strong the tint is, 0 to 1.
    pub dock_tint_strength: f64,
    /// Interface language: "auto" (follow Windows), "en", "id" or "zh-CN".
    pub language: String,
    pub interface_font: String,
    /// All apps: "apps" (the macOS 26 Apps window, the default) or "classic" (the full-screen Launchpad).
    pub launchpad_style: String,
    /// WinRust Spotlight hotkey conflict policy: "auto" | "alt_space" | "ctrl_alt_space" | "disabled".
    pub spotlight_hotkey_mode: String,
    /// Optional fixed drive letter persisted for Dynamic Island Hardware Monitor (`"IslandDiskDrive"`, ASCII `A..=Z`; `None` -> `C:`).
    pub island_disk_drive: Option<char>,
    /// Light mode appearance for MacDock UI (Settings window, light dock glass, light menu bar).
    pub light_mode: bool,
    /// Clock time format: "auto" (follow Windows), "24h", or "12h".
    pub clock_format: String,
    /// Show seconds in the menu bar / Dynamic Island clock (e.g. 14:05:32).
    pub clock_seconds: bool,
    /// Show the date next to the clock in the menu bar / Dynamic Island.
    pub clock_show_date: bool,
    /// Keys we don't know (written by a newer build) survive a save.
    extra: Map<String, Value>,
}

/// Supported language codes (pure Rust so `config` compiles cleanly on Linux & Windows tests).
pub const SUPPORTED_LANGUAGES: [&str; 4] = ["auto", "en", "id", "zh-CN"];
/// Supported clock format modes in Settings.
pub const CLOCK_FORMATS: [&str; 3] = ["auto", "24h", "12h"];

/// Allowed ranges (min, max) of the numeric settings.
pub const ICON_SIZE: (f64, f64) = (16.0, 128.0);
pub const MAGNIFY: (f64, f64) = (1.0, 3.0);
pub const GENIE_MS: (f64, f64) = (150.0, 1500.0);
pub const HIDE_DELAY_MS: (f64, f64) = (0.0, 2000.0);
pub const SPEED: (f64, f64) = (0.25, 4.0);
/// Settings slider range for the gap under the dock, in DIPs
pub const DOCK_GAP: (f64, f64) = (0.0, 24.0);

/// Strictly validates a single ASCII drive letter (`A..=Z`, normalized uppercase).
pub fn sanitize_drive_letter(raw: &str) -> Option<char> {
    let mut chars = raw.trim().chars();
    let ch = chars.next()?.to_ascii_uppercase();
    if chars.next().is_none() && ch.is_ascii_uppercase() {
        Some(ch)
    } else {
        None
    }
}

impl Config {
    /// Per-frame smoothing factor for a rate (1/s) scaled by a speed setting; 1 = jump there now.
    pub fn ease(&self, dt: f64, rate: f64, speed: f64) -> f64 {
        if self.reduce_motion {
            1.0
        } else {
            1.0 - (-dt * rate * speed).exp()
        }
    }

    /// Sets the 3-mode auto-hide policy while keeping legacy `auto_hide: bool` synchronized.
    pub fn set_auto_hide_mode(&mut self, mode: AutoHideMode) {
        self.auto_hide_mode = mode;
        self.auto_hide = mode.is_enabled();
    }

    /// Resolves the effective auto-hide mode, honoring direct mutations to legacy `auto_hide: bool`.
    pub const fn effective_auto_hide_mode(&self) -> AutoHideMode {
        if !self.auto_hide {
            AutoHideMode::Off
        } else if matches!(self.auto_hide_mode, AutoHideMode::Off) {
            AutoHideMode::Always
        } else {
            self.auto_hide_mode
        }
    }

    /// Enforces WinRust compile-time security & OS compatibility invariants on an in-memory Config.
    pub fn enforce_winrust_safety_invariants(&mut self) {
        if !crate::winrust_adapter::is_upstream_updater_enabled() {
            self.update_check = false;
        }
        if !crate::winrust_adapter::is_claude_oauth_compiled() {
            self.claude_usage_oauth = false;
        }
        if crate::winrust_adapter::is_win10_fallback() {
            self.live_glass = false;
        }
        let resolved_mode = self.effective_auto_hide_mode();
        self.auto_hide_mode = resolved_mode;
        self.auto_hide = resolved_mode.is_enabled();
        self.icon_size = self.icon_size.clamp(ICON_SIZE.0, ICON_SIZE.1);
        self.magnify = self.magnify.clamp(MAGNIFY.0, MAGNIFY.1);
        self.dock_gap = self.dock_gap.clamp(DOCK_GAP.0, DOCK_GAP.1);
        self.genie_ms = self.genie_ms.clamp(GENIE_MS.0, GENIE_MS.1);
        self.hide_delay_ms = self.hide_delay_ms.clamp(HIDE_DELAY_MS.0, HIDE_DELAY_MS.1);
        self.hide_speed = self.hide_speed.clamp(SPEED.0, SPEED.1);
        self.magnify_speed = self.magnify_speed.clamp(SPEED.0, SPEED.1);
        self.dock_tint_strength = self.dock_tint_strength.clamp(0.0, 1.0);
        self.spotlight_hotkey_mode = crate::winrust_adapter::SpotlightHotkeyMode::parse(&self.spotlight_hotkey_mode)
            .as_str()
            .to_string();
        self.island_disk_drive = self
            .island_disk_drive
            .map(|c| c.to_ascii_uppercase())
            .filter(|c| c.is_ascii_uppercase());
        if !CLOCK_FORMATS.contains(&self.clock_format.as_str()) {
            self.clock_format = "auto".into();
        }
    }

    /// Resets all appearance, behavior, hotkey, and privacy settings to safe WinRust defaults
    /// while preserving pinned apps, icon overrides, and unknown/widget layout keys (`DSG4-M09`).
    pub fn reset_winrust_defaults(&mut self) {
        let pinned = std::mem::take(&mut self.pinned);
        let overrides = std::mem::take(&mut self.icon_overrides);
        let mut extra = std::mem::take(&mut self.extra);
        extra.remove("Seasonal");
        extra.remove("Snow");
        *self = Config::default();
        self.pinned = pinned;
        self.icon_overrides = overrides;
        self.extra = extra;
        self.enforce_winrust_safety_invariants();
    }

    /// Genie length in seconds for a minimize (false) or a restore (true).
    pub fn genie_secs(&self, restore: bool) -> f64 {
        let s = if self.reduce_motion { 0.15 } else { self.genie_ms / 1000.0 };
        if restore { s * 0.5 / 0.56 } else { s }
    }
}

pub fn dir() -> String {
    format!("{}\\MacDock", std::env::var("APPDATA").unwrap_or_default())
}

pub fn path() -> String {
    format!("{}\\config.json", dir())
}

/// The dock's Apps item (macOS 26's Launchpad icon): opens the Apps window, or the full-screen Launchpad.
pub const APPS_ITEM: &str = "macdock:apps";

/// Values of DockTint, in the order Settings shows them.
pub const TINTS: [&str; 5] = ["none", "auto", "dark", "light", "color"];
/// Named DockTintColor values, in the order Settings shows them (macOS accent colours).
pub const TINT_COLORS: [(&str, (u8, u8, u8)); 5] =
    [("blue", (10, 132, 255)), ("purple", (191, 90, 242)), ("pink", (255, 55, 95)), ("orange", (255, 159, 10)), ("green", (48, 209, 88))];

#[cfg(test)]
mod tint_tests {
    use super::*;
    #[test]
    fn tint_defaults_clear_and_parses_colours() {
        let mut c = Config::default();
        assert_eq!(c.dock_tint_rgba(true), None, "clear glass by default, as in 0.7.0");
        c.dock_tint = "auto".into();
        assert_eq!(c.dock_tint_rgba(true), Some((36, 31, 28, 89)));
        assert_eq!(c.dock_tint_rgba(false), Some((249, 247, 245, 89)));
        c.dock_tint = "color".into();
        c.dock_tint_color = "#FF8000".into();
        c.dock_tint_strength = 1.0;
        assert_eq!(c.dock_tint_rgba(false), Some((255, 128, 0, 255)));
        c.dock_tint_strength = 0.0;
        assert_eq!(c.dock_tint_rgba(false), None);
        assert_eq!(tint_rgb("Purple"), Some((191, 90, 242)));
        assert_eq!(tint_rgb("#12345"), None);
        assert_eq!(tint_rgb("nope"), None);
        let v = Config::from_value(Some(serde_json::json!({"DockTint": "dark", "DockTintColor": "#00ff00", "DockTintStrength": 3.0, "AppsInDock": true}))).unwrap();
        assert_eq!((v.dock_tint.as_str(), v.dock_tint_color.as_str(), v.dock_tint_strength), ("dark", "#00ff00", 1.0));
        let back = Config::from_value(Some(v.to_value())).unwrap();
        assert_eq!(back.dock_tint, "dark");
    }
}

/// A DockTintColor as RGB: a name from TINT_COLORS or "#RRGGBB".
pub fn tint_rgb(s: &str) -> Option<(u8, u8, u8)> {
    if let Some(&(_, c)) = TINT_COLORS.iter().find(|(n, _)| n.eq_ignore_ascii_case(s)) {
        return Some(c);
    }
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some((p(0)?, p(2)?, p(4)?))
}

impl Config {
    /// The colour laid over the dock's glass (RGBA), or None for clear glass.
    pub fn dock_tint_rgba(&self, system_dark: bool) -> Option<(u8, u8, u8, u8)> {
        const DARK: (u8, u8, u8) = (36, 31, 28);
        const LIGHT: (u8, u8, u8) = (249, 247, 245);
        let effective_dark = if self.light_mode { false } else { system_dark };
        if self.light_mode && self.dock_tint == "none" {
            return Some((LIGHT.0, LIGHT.1, LIGHT.2, 115));
        }
        let rgb = match self.dock_tint.as_str() {
            "auto" => if effective_dark { DARK } else { LIGHT },
            "dark" => DARK,
            "light" => LIGHT,
            "color" => tint_rgb(&self.dock_tint_color)?,
            _ => return None,
        };
        let a = (self.dock_tint_strength.clamp(0.0, 1.0) * 255.0).round() as u8;
        (a > 0).then_some((rgb.0, rgb.1, rgb.2, a))
    }
}

/// Resolves the default file-manager pinned slot (`R3`–`R4` seam): uses `Arke` when installed,
/// otherwise preserves `shell:AppsFolder\Microsoft.Windows.Explorer`.
pub fn default_file_manager_pin(arke_exe: Option<&str>) -> String {
    match arke_exe.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => p.to_string(),
        None => r"shell:AppsFolder\Microsoft.Windows.Explorer".to_string(),
    }
}

fn runtime_default_file_manager_pin() -> String {
    #[cfg(windows)]
    {
        if let Some(arke) = winrust_common::file_manager() {
            return default_file_manager_pin(Some(&arke.to_string_lossy()));
        }
    }
    default_file_manager_pin(None)
}

impl Default for Config {
    fn default() -> Self {
        Config {
            pinned: vec![
                runtime_default_file_manager_pin(),
                APPS_ITEM.to_string(),
                r"shell:AppsFolder\Chrome".to_string(),
                r"shell:AppsFolder\Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows".to_string(),
                r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".to_string(),
                r"shell:AppsFolder\Microsoft.VisualStudioCode".to_string(),
                r"shell:AppsFolder\com.squirrel.Discord.Discord".to_string(),
                r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel".to_string(),
            ],
            icon_size: 52.0,
            magnify: 1.75,
            dock_gap: 6.0,
            hide_taskbar: true,
            menu_bar: true,
            genie: true,
            icon_tiles: true,
            auto_hide: true,
            auto_hide_mode: AutoHideMode::Always,
            badges: true,
            tray_icons: true,
            menu_bar_solid: false,
            ai_usage: false,
            claude_limit_5h: None,
            claude_usage_oauth: false,
            icon_overrides: Map::new(),
            recent: Vec::new(),
            show_recents: false,
            update_check: false,
            window_fan: true,
            win_spotlight: false,
            downloads_stack: false,
            dock_batteries: false,
            desktop_widgets: false,
            app_switcher: true,
            switcher_this_screen: false, // opt in: existing multi-monitor setups keep the all-screens list
            switcher_per_window: false, // opt in: the one-icon-per-app list stays the default
            battery_percent: false,
            secondary_docks: true,
            genie_ms: 560.0,
            magnify_speed: 1.0,
            hide_delay_ms: 350.0,
            hide_speed: 1.0,
            reduce_motion: false,
            live_glass: !crate::winrust_adapter::is_win10_fallback(),
            launch_bounce: true,
            dock_tint: "none".into(),
            dock_tint_color: "blue".into(),
            dock_tint_strength: 0.35,
            language: "auto".into(),
            interface_font: "auto".into(),
            launchpad_style: "apps".into(),
            spotlight_hotkey_mode: "auto".into(),
            island_disk_drive: None,
            light_mode: false,
            clock_format: "auto".into(),
            clock_seconds: false,
            clock_show_date: true,
            extra: Map::new(),
        }
    }
}

/// Write config.json through a temporary file and a rename, so a crash or power cut mid-write never leaves a
/// half-written file (which the next start would read as no config at all).
fn write_atomic(s: &str) {
    let tmp = format!("{}.tmp", path());
    if std::fs::write(&tmp, s).is_ok() && std::fs::rename(&tmp, path()).is_err() {
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::write(path(), s);
    }
}

impl Config {
    pub fn load() -> Config {
        let Some(mut c) = Self::from_value(
            std::fs::read_to_string(path())
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok()),
        ) else {
            let mut c = Config::default();
            let seed = crate::winrust_adapter::WinRustSeedFiles::read_system();
            #[cfg(windows)]
            let build = winrust_common::windows_build();
            #[cfg(not(windows))]
            let build = 22_631;
            crate::winrust_adapter::migrate_winrust_first_run(&mut c, &seed, build);
            c.extra.insert("AppsInDock".into(), Value::Bool(true));
            c.save();
            return c;
        };
        // docks set up before the Apps item existed get it once, after Finder (File Explorer) as on macOS;
        // removed later, it stays removed
        if !c.extra.contains_key("AppsInDock") {
            if !c.pinned.iter().any(|p| p == APPS_ITEM) {
                c.pinned.insert(c.pinned.len().min(1), APPS_ITEM.into());
            }
            c.extra.insert("AppsInDock".into(), Value::Bool(true));
            c.save();
        }
        c
    }

    /// Parses raw JSON text (stripping any UTF-8 BOM) into a sanitized `Config` without disk I/O.
    pub fn parse_json_str(raw: &str) -> Option<Config> {
        let val = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).ok()?;
        Self::from_value(Some(val))
    }

    pub fn from_value(value: Option<Value>) -> Option<Config> {
        let mut c = Config::default();
        let Some(Value::Object(mut v)) = value else { return None };
        let saw_auto_hide = v.contains_key("AutoHide");
        let mut b = |k: &str, d: &mut bool| {
            if let Some(x) = v.remove(k).and_then(|x| x.as_bool()) {
                *d = x;
            }
        };
        b("HideTaskbar", &mut c.hide_taskbar);
        b("MenuBar", &mut c.menu_bar);
        b("Genie", &mut c.genie);
        b("IconTiles", &mut c.icon_tiles);
        b("AutoHide", &mut c.auto_hide);
        b("Badges", &mut c.badges);
        b("TrayIcons", &mut c.tray_icons);
        b("MenuBarSolidWhenMaximized", &mut c.menu_bar_solid);
        b("AiUsage", &mut c.ai_usage);
        b("ClaudeUsageOAuth", &mut c.claude_usage_oauth);
        b("ShowRecents", &mut c.show_recents);
        b("UpdateCheck", &mut c.update_check);
        b("WindowFan", &mut c.window_fan);
        b("WinKeySpotlight", &mut c.win_spotlight);
        b("DownloadsStack", &mut c.downloads_stack);
        b("DockBatteries", &mut c.dock_batteries);
        b("BatteryPercent", &mut c.battery_percent);
        b("SecondaryDocks", &mut c.secondary_docks);
        b("DesktopWidgets", &mut c.desktop_widgets);
        b("AppSwitcher", &mut c.app_switcher);
        b("SwitcherThisScreen", &mut c.switcher_this_screen);
        b("SwitcherPerWindow", &mut c.switcher_per_window);
        b("ReduceMotion", &mut c.reduce_motion);
        // "DockLiquidGlass" is the name people guessed for it (#12); LiveGlass wins when both are there
        b("DockLiquidGlass", &mut c.live_glass);
        b("LiveGlass", &mut c.live_glass);
        b("LaunchBounce", &mut c.launch_bounce);
        b("LightMode", &mut c.light_mode);
        b("ClockSeconds", &mut c.clock_seconds);
        b("ClockShowDate", &mut c.clock_show_date);
        if let Some(raw_mode) = v.remove("AutoHideMode") {
            if let Some(mode) = AutoHideMode::from_json(&raw_mode) {
                c.set_auto_hide_mode(mode);
            } else if saw_auto_hide {
                c.set_auto_hide_mode(AutoHideMode::from_legacy_bool(c.auto_hide));
            }
        } else if saw_auto_hide {
            c.set_auto_hide_mode(AutoHideMode::from_legacy_bool(c.auto_hide));
        }
        // Prune removed legacy keys (regardless of JSON type) so they never leak into `extra`.
        v.remove("Seasonal");
        v.remove("Snow");
        let mut f = |k: &str, d: &mut f64, lo: f64, hi: f64| {
            if let Some(x) = v.remove(k).and_then(|x| x.as_f64()).filter(|x| x.is_finite()) {
                *d = x.clamp(lo, hi);
            }
        };
        f("GenieDuration", &mut c.genie_ms, GENIE_MS.0, GENIE_MS.1);
        f("MagnifySpeed", &mut c.magnify_speed, SPEED.0, SPEED.1);
        f("AutoHideDelay", &mut c.hide_delay_ms, HIDE_DELAY_MS.0, HIDE_DELAY_MS.1);
        f("AutoHideSpeed", &mut c.hide_speed, SPEED.0, SPEED.1);
        f("DockTintStrength", &mut c.dock_tint_strength, 0.0, 1.0);
        if let Some(Value::String(face)) = v.remove("InterfaceFont") {
            if !face.contains('\0') && face.chars().count() <= 128 {
                c.interface_font = face;
            }
        }
        if let Some(l) = v.remove("Language").and_then(|x| x.as_str().map(String::from)) {
            if SUPPORTED_LANGUAGES.contains(&l.as_str()) {
                c.language = l;
            }
        }
        if let Some(s) = v.remove("DockTint").and_then(|x| x.as_str().map(String::from)) {
            if TINTS.contains(&s.as_str()) {
                c.dock_tint = s;
            }
        }
        if let Some(s) = v.remove("DockTintColor").and_then(|x| x.as_str().map(String::from)) {
            if tint_rgb(&s).is_some() {
                c.dock_tint_color = s;
            }
        }
        if let Some(l) = v.remove("LaunchpadStyle").and_then(|x| x.as_str().map(String::from)) {
            if ["apps", "classic"].contains(&l.as_str()) {
                c.launchpad_style = l;
            }
        }
        if let Some(m) = v.remove("SpotlightHotkeyMode").and_then(|x| x.as_str().map(String::from)) {
            c.spotlight_hotkey_mode = crate::winrust_adapter::SpotlightHotkeyMode::parse(&m).as_str().to_string();
        }
        if let Some(val) = v.remove("IslandDiskDrive") {
            c.island_disk_drive = val.as_str().and_then(sanitize_drive_letter);
        }
        if let Some(cf) = v.remove("ClockFormat").and_then(|x| x.as_str().map(String::from)) {
            if CLOCK_FORMATS.contains(&cf.as_str()) {
                c.clock_format = cf;
            }
        }
        if let Some(Value::Array(r)) = v.remove("Recent") {
            c.recent = r.into_iter().filter(|x| x.get("Key").and_then(|k| k.as_str()).is_some()).collect();
        }
        c.claude_limit_5h = v.remove("ClaudeLimit5h").and_then(|x| x.as_u64()).filter(|x| *x > 0);
        if let Some(Value::Object(o)) = v.remove("IconOverrides") {
            c.icon_overrides = o;
        }
        if let Some(Value::Array(p)) = v.remove("Pinned") {
            c.pinned = p
                .iter()
                .filter_map(|s| s.as_str())
                .filter(|s| !s.trim().is_empty() && !s.contains('\0') && s.chars().count() <= crate::winrust_adapter::DROP_MAX_PATH_CHARS)
                .map(String::from)
                .collect();
        }
        if let Some(x) = v.remove("IconSize").and_then(|x| x.as_f64()).filter(|x| x.is_finite()) {
            c.icon_size = x.clamp(ICON_SIZE.0, ICON_SIZE.1);
        }
        if let Some(x) = v.remove("Magnify").and_then(|x| x.as_f64()).filter(|x| x.is_finite()) {
            c.magnify = x.clamp(MAGNIFY.0, MAGNIFY.1);
        }
        if let Some(x) = v.remove("DockGap").and_then(|x| x.as_f64()).filter(|x| x.is_finite()) {
            c.dock_gap = x.clamp(DOCK_GAP.0, DOCK_GAP.1);
        }
        c.extra = v;
        c.enforce_winrust_safety_invariants();
        Some(c)
    }

    /// A string setting this build has no field for (read-only, kept as it is on save).
    pub fn extra_str(&self, key: &str) -> Option<String> {
        self.extra.get(key).and_then(|v| v.as_str()).map(String::from)
    }

    /// Serializes this `Config` into a JSON `Value` (preserving `extra` & widget keys).
    pub fn to_json_value(&self) -> Value {
        self.to_value()
    }

    fn to_value(&self) -> Value {
        let mut m = self.extra.clone();
        let fields = json!({
            "Pinned": self.pinned,
            "IconSize": self.icon_size,
            "Magnify": self.magnify,
            "HideTaskbar": self.hide_taskbar,
            "MenuBar": self.menu_bar,
            "Genie": self.genie,
            "IconTiles": self.icon_tiles,
            "AutoHide": self.auto_hide,
            "Badges": self.badges,
            "TrayIcons": self.tray_icons,
            "AiUsage": self.ai_usage,
            "ClaudeLimit5h": self.claude_limit_5h,
            "ClaudeUsageOAuth": self.claude_usage_oauth,
            "IconOverrides": self.icon_overrides,
            "Recent": self.recent,
            "ShowRecents": self.show_recents,
            "UpdateCheck": self.update_check,
            "WindowFan": self.window_fan,
            "WinKeySpotlight": self.win_spotlight,
            "DownloadsStack": self.downloads_stack,
            "DockBatteries": self.dock_batteries,
            "BatteryPercent": self.battery_percent,
            "SecondaryDocks": self.secondary_docks,
            "DesktopWidgets": self.desktop_widgets,
            "AppSwitcher": self.app_switcher,
            "SwitcherThisScreen": self.switcher_this_screen,
            "SwitcherPerWindow": self.switcher_per_window,
            "GenieDuration": self.genie_ms,
            "MagnifySpeed": self.magnify_speed,
            "AutoHideDelay": self.hide_delay_ms,
            "AutoHideSpeed": self.hide_speed,
            "ReduceMotion": self.reduce_motion,
            "LiveGlass": self.live_glass,
            "LaunchBounce": self.launch_bounce,
            "DockTint": self.dock_tint,
            "DockTintColor": self.dock_tint_color,
            "DockTintStrength": self.dock_tint_strength,
            "Language": self.language,
            "InterfaceFont": self.interface_font,
            "LaunchpadStyle": self.launchpad_style,
        });
        if let Value::Object(f) = fields {
            m.extend(f);
        }
        // written apart: one more key in the json! above overflows the macro's recursion limit
        let eff_auto_hide_mode = self.effective_auto_hide_mode();
        m.insert("AutoHide".into(), json!(eff_auto_hide_mode.is_enabled()));
        m.insert("AutoHideMode".into(), json!(eff_auto_hide_mode.as_str()));
        m.insert("DockGap".into(), json!(self.dock_gap));
        m.insert("MenuBarSolidWhenMaximized".into(), json!(self.menu_bar_solid));
        m.insert("SpotlightHotkeyMode".into(), json!(self.spotlight_hotkey_mode));
        m.insert("LightMode".into(), json!(self.light_mode));
        m.insert("ClockFormat".into(), json!(self.clock_format));
        m.insert("ClockSeconds".into(), json!(self.clock_seconds));
        m.insert("ClockShowDate".into(), json!(self.clock_show_date));
        match self.island_disk_drive.filter(|c| c.is_ascii_uppercase()) {
            Some(ch) => {
                m.insert("IslandDiskDrive".into(), json!(ch.to_string()));
            }
            None => {
                m.insert("IslandDiskDrive".into(), Value::Null);
            }
        }
        m.remove("Seasonal");
        m.remove("Snow");
        Value::Object(m)
    }

    pub fn save(&self) {
        let mut val = self.to_value();
        // the widget window writes its layout on its own: keep what is on disk, not the copy read at start
        if let Some(Value::Object(disk_map)) = read_disk() {
            if let Value::Object(ref mut m) = val {
                for key in ["Widgets", "WidgetItems", "WidgetPosition", "WidgetOffset"] {
                    match disk_map.get(key) {
                        Some(v) => m.insert(key.to_string(), v.clone()),
                        None => m.remove(key),
                    };
                }
            }
        }
        let _ = std::fs::create_dir_all(dir());
        if let Ok(s) = serde_json::to_string_pretty(&val) {
            write_atomic(&s);
        }
    }

}

/// The Alt+Tab "this screen only" switch as it is on disk now (read per Alt+Tab, so it applies at once).
pub fn switcher_this_screen() -> bool {
    read_disk().and_then(|v| v.get("SwitcherThisScreen").and_then(Value::as_bool)).unwrap_or(Config::default().switcher_this_screen)
}

/// The Alt+Tab "one entry per window" switch as it is on disk now (read per Alt+Tab, so it applies at once).
pub fn switcher_per_window() -> bool {
    read_disk().and_then(|v| v.get("SwitcherPerWindow").and_then(Value::as_bool)).unwrap_or(Config::default().switcher_per_window)
}

/// config.json as it is on disk now.
pub fn read_disk() -> Option<Value> {
    std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok())
}

/// Pure helper for [`save_key`]: inserts `key` unless it is a pruned legacy key (`Seasonal`/`Snow`),
/// and always strips both legacy keys from `map`.
pub fn apply_save_key(map: &mut Map<String, Value>, key: &str, value: Value) {
    map.remove("Seasonal");
    map.remove("Snow");
    if key == "AutoHideMode" {
        let mode = AutoHideMode::from_json(&value).unwrap_or(AutoHideMode::Off);
        map.insert("AutoHideMode".into(), json!(mode.as_str()));
        map.insert("AutoHide".into(), json!(mode.is_enabled()));
        return;
    }
    if key == "AutoHide" {
        if let Some(enabled) = value.as_bool() {
            map.insert("AutoHide".into(), json!(enabled));
            if !enabled {
                map.insert("AutoHideMode".into(), json!(AutoHideMode::Off.as_str()));
            } else {
                let current = map.get("AutoHideMode").and_then(AutoHideMode::from_json).unwrap_or(AutoHideMode::Off);
                let next = if current.is_enabled() { current } else { AutoHideMode::Always };
                map.insert("AutoHideMode".into(), json!(next.as_str()));
            }
            return;
        }
    }
    if key == "IslandDiskDrive" {
        let sanitized = value
            .as_str()
            .and_then(sanitize_drive_letter)
            .map(|c| json!(c.to_string()))
            .unwrap_or(Value::Null);
        map.insert(key.into(), sanitized);
        return;
    }
    if !matches!(key, "Seasonal" | "Snow") {
        map.insert(key.into(), value);
    }
}

/// Set one top-level key in config.json, leaving the rest as it is on disk.
pub fn save_key(key: &str, value: Value) {
    let mut disk = read_disk().unwrap_or_else(|| Config::default().to_value());
    if let Value::Object(ref mut m) = disk {
        apply_save_key(m, key, value);
    }
    let _ = std::fs::create_dir_all(dir());
    if let Ok(s) = serde_json::to_string_pretty(&disk) {
        write_atomic(&s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_font_round_trips() {
        let mut cfg = Config::default();
        assert_eq!(cfg.interface_font, "auto");
        cfg.interface_font = "测试字体".into();
        assert_eq!(Config::from_value(Some(cfg.to_value())).unwrap().interface_font, "测试字体");
    }

    #[test]
    fn language_choices_round_trip() {
        for &code in SUPPORTED_LANGUAGES.iter() {
            let mut cfg = Config::default();
            cfg.language = code.into();
            assert_eq!(Config::from_value(Some(cfg.to_value())).unwrap().language, code);
        }
    }

    #[test]
    fn secondary_docks_default_true_and_round_trip() {
        let default = Config::default();
        assert!(default.secondary_docks);
        assert_eq!(default.to_value()["SecondaryDocks"], Value::Bool(true));

        let parsed = Config::from_value(Some(json!({ "SecondaryDocks": false, "AppsInDock": true }))).unwrap();
        assert!(!parsed.secondary_docks);
        let legacy = Config::from_value(Some(json!({ "MenuBar": true, "AppsInDock": true }))).unwrap();
        assert!(legacy.secondary_docks);
        assert_eq!(Config::from_value(Some(json!({ "SecondaryDocks": "false", "AppsInDock": true }))).unwrap().secondary_docks, true);
        let legacy_saved = legacy.to_value();
        assert_eq!(legacy_saved["SecondaryDocks"], Value::Bool(true));
    }

    #[test]
    fn menu_bar_solid_is_off_by_default_and_saved_under_its_name() {
        assert!(!Config::default().menu_bar_solid);
        let on = Config::from_value(Some(json!({ "MenuBarSolidWhenMaximized": true, "AppsInDock": true }))).unwrap();
        assert!(on.menu_bar_solid);
        assert_eq!(on.to_value()["MenuBarSolidWhenMaximized"], Value::Bool(true));
    }

    #[test]
    fn live_glass_default_on_and_takes_the_guessed_name() {
        let expect_on = !crate::winrust_adapter::is_win10_fallback();
        assert_eq!(Config::default().live_glass, expect_on);
        let off = Config::from_value(Some(json!({ "LiveGlass": false, "AppsInDock": true }))).unwrap();
        assert!(!off.live_glass);
        // #12 wrote "DockLiquidGlass": it now works, and is saved back under the real name
        let guessed = Config::from_value(Some(json!({ "DockLiquidGlass": false, "AppsInDock": true }))).unwrap();
        assert!(!guessed.live_glass);
        let saved = guessed.to_value();
        assert_eq!(saved["LiveGlass"], Value::Bool(false));
        assert!(saved.get("DockLiquidGlass").is_none());
        let both = Config::from_value(Some(json!({ "DockLiquidGlass": false, "LiveGlass": true, "AppsInDock": true }))).unwrap();
        assert_eq!(both.live_glass, expect_on);
    }

    #[test]
    fn legacy_seasonal_and_snow_pruned_with_45_field_schema() {
        let default_obj = Config::default().to_value();
        let default_map = default_obj.as_object().expect("Config serializes to JSON object");
        // 49 serialized public fields (incl. AutoHideMode, LightMode, ClockFormat, ClockSeconds, ClockShowDate) + 1 private `extra` map.
        assert_eq!(default_map.len(), 49);
        assert_eq!(default_map.get("AutoHide"), Some(&json!(true)));
        assert_eq!(default_map.get("AutoHideMode"), Some(&json!("Always")));
        assert_eq!(default_map.get("LightMode"), Some(&json!(false)));
        assert_eq!(default_map.get("ClockFormat"), Some(&json!("auto")));
        assert_eq!(default_map.get("ClockSeconds"), Some(&json!(false)));
        assert_eq!(default_map.get("ClockShowDate"), Some(&json!(true)));
        assert!(!default_map.contains_key("Seasonal"));
        assert!(!default_map.contains_key("Snow"));

        // CFG-L1..L4: UTF-8 BOM, valid and malformed legacy keys pruned; unknown/widget keys kept.
        let raw_valid = "\u{feff}{\"Seasonal\":\"on\",\"Snow\":true,\"AppsInDock\":true,\"FutureFlag\":42,\"Widgets\":{\"Columns\":2}}";
        let cfg_valid = Config::parse_json_str(raw_valid).expect("valid BOM JSON parses");
        let out_valid = cfg_valid.to_value();
        assert!(out_valid.get("Seasonal").is_none());
        assert!(out_valid.get("Snow").is_none());
        assert!(!cfg_valid.extra.contains_key("Seasonal"));
        assert!(!cfg_valid.extra.contains_key("Snow"));
        assert_eq!(out_valid["AppsInDock"], json!(true));
        assert_eq!(out_valid["FutureFlag"], json!(42));
        assert_eq!(out_valid["Widgets"], json!({"Columns": 2}));

        let raw_malformed = "{\"Seasonal\":123,\"Snow\":[true,\"x\"],\"AppsInDock\":true,\"FutureFlag\":\"keep\"}";
        let cfg_mal = Config::parse_json_str(raw_malformed).expect("malformed legacy values still parse");
        let out_mal = cfg_mal.to_value();
        assert!(out_mal.get("Seasonal").is_none());
        assert!(out_mal.get("Snow").is_none());
        assert!(!cfg_mal.extra.contains_key("Seasonal"));
        assert!(!cfg_mal.extra.contains_key("Snow"));
        assert_eq!(out_mal["FutureFlag"], json!("keep"));
    }

    #[test]
    fn reset_and_save_key_prune_seasonal_and_snow() {
        // CFG-L5: reset_winrust_defaults preserves pinned/overrides/extra and prunes legacy keys.
        let mut cfg = Config::default();
        cfg.extra.insert("Seasonal".into(), json!("on"));
        cfg.extra.insert("Snow".into(), json!(true));
        cfg.extra.insert("FutureFlag".into(), json!(true));
        cfg.extra.insert("AppsInDock".into(), json!(true));
        cfg.pinned = vec!["custom:app".into()];
        cfg.reset_winrust_defaults();
        assert!(!cfg.extra.contains_key("Seasonal"));
        assert!(!cfg.extra.contains_key("Snow"));
        assert_eq!(cfg.extra.get("FutureFlag"), Some(&json!(true)));
        assert_eq!(cfg.pinned, vec!["custom:app".to_string()]);

        // apply_save_key ignores writes to legacy keys and strips pre-existing entries.
        let mut map = Map::new();
        map.insert("Seasonal".into(), json!("auto"));
        map.insert("Snow".into(), json!(true));
        map.insert("MenuBar".into(), json!(true));
        apply_save_key(&mut map, "Seasonal", json!("on"));
        apply_save_key(&mut map, "Snow", json!(false));
        apply_save_key(&mut map, "FutureKey", json!("ok"));
        assert!(!map.contains_key("Seasonal"));
        assert!(!map.contains_key("Snow"));
        assert_eq!(map.get("MenuBar"), Some(&json!(true)));
        assert_eq!(map.get("FutureKey"), Some(&json!("ok")));
    }

    #[test]
    fn island_disk_drive_sanitized_and_round_trips() {
        let mut cfg = Config::default();
        assert_eq!(cfg.island_disk_drive, None);
        assert_eq!(cfg.to_value()["IslandDiskDrive"], Value::Null);

        for (raw, expected) in [
            (json!("d"), Some('D')),
            (json!("Z"), Some('Z')),
            (json!(" c "), Some('C')),
            (json!(""), None),
            (json!("CD"), None),
            (json!("C:"), None),
            (json!("1"), None),
            (json!("é"), None),
            (json!(42), None),
            (Value::Null, None),
        ] {
            let parsed = Config::from_value(Some(json!({ "IslandDiskDrive": raw, "AppsInDock": true }))).unwrap();
            assert_eq!(parsed.island_disk_drive, expected, "raw={raw:?}");
            assert!(!parsed.extra.contains_key("IslandDiskDrive"));
        }

        cfg.island_disk_drive = Some('e');
        cfg.enforce_winrust_safety_invariants();
        assert_eq!(cfg.island_disk_drive, Some('E'));
        assert_eq!(cfg.to_value()["IslandDiskDrive"], json!("E"));
        cfg.island_disk_drive = Some('9');
        cfg.enforce_winrust_safety_invariants();
        assert_eq!(cfg.island_disk_drive, None);

        let mut map = Map::new();
        apply_save_key(&mut map, "IslandDiskDrive", json!("f"));
        assert_eq!(map.get("IslandDiskDrive"), Some(&json!("F")));
        apply_save_key(&mut map, "IslandDiskDrive", json!("bad"));
        assert_eq!(map.get("IslandDiskDrive"), Some(&Value::Null));
    }

    #[test]
    fn auto_hide_mode_round_trip_and_legacy_migration() {
        // Default is Always (auto-hide ON by default)
        let def = Config::default();
        assert_eq!(def.auto_hide_mode, AutoHideMode::Always);
        assert!(def.auto_hide);

        // Legacy JSON with only AutoHide: false migrates to Off
        let legacy_off = Config::from_value(Some(json!({ "AutoHide": false, "AppsInDock": true }))).unwrap();
        assert_eq!(legacy_off.auto_hide_mode, AutoHideMode::Off);
        assert!(!legacy_off.auto_hide);
        assert_eq!(legacy_off.to_value()["AutoHideMode"], json!("Off"));

        // Legacy JSON with only AutoHide: true migrates to Always
        let legacy_on = Config::from_value(Some(json!({ "AutoHide": true, "AppsInDock": true }))).unwrap();
        assert_eq!(legacy_on.auto_hide_mode, AutoHideMode::Always);
        assert!(legacy_on.auto_hide);
        assert_eq!(legacy_on.to_value()["AutoHideMode"], json!("Always"));

        // Explicit AutoHideMode: Smart (string & numeric) round-trips and overrides AutoHide: false
        let smart_str = Config::from_value(Some(json!({ "AutoHide": false, "AutoHideMode": "Smart", "AppsInDock": true }))).unwrap();
        assert_eq!(smart_str.auto_hide_mode, AutoHideMode::Smart);
        assert!(smart_str.auto_hide);
        assert_eq!(smart_str.to_value()["AutoHideMode"], json!("Smart"));
        assert_eq!(smart_str.to_value()["AutoHide"], json!(true));

        let smart_num = Config::from_value(Some(json!({ "AutoHideMode": 2, "AppsInDock": true }))).unwrap();
        assert_eq!(smart_num.auto_hide_mode, AutoHideMode::Smart);
        assert!(smart_num.auto_hide);

        // Explicit AutoHideMode: Off wins over stale AutoHide: true
        let off_explicit = Config::from_value(Some(json!({ "AutoHide": true, "AutoHideMode": "Off", "AppsInDock": true }))).unwrap();
        assert_eq!(off_explicit.auto_hide_mode, AutoHideMode::Off);
        assert!(!off_explicit.auto_hide);

        // Direct legacy bool toggle stays coherent via effective_auto_hide_mode & invariants
        let mut cfg = Config::default();
        cfg.set_auto_hide_mode(AutoHideMode::Off);
        assert!(!cfg.auto_hide);
        cfg.auto_hide = true;
        assert_eq!(cfg.effective_auto_hide_mode(), AutoHideMode::Always);
        cfg.enforce_winrust_safety_invariants();
        assert_eq!(cfg.auto_hide_mode, AutoHideMode::Always);
        cfg.set_auto_hide_mode(AutoHideMode::Smart);
        assert!(cfg.auto_hide);
        cfg.auto_hide = false;
        assert_eq!(cfg.effective_auto_hide_mode(), AutoHideMode::Off);

        // apply_save_key keeps AutoHide and AutoHideMode synchronized
        let mut map = Map::new();
        apply_save_key(&mut map, "AutoHideMode", json!("Smart"));
        assert_eq!(map.get("AutoHideMode"), Some(&json!("Smart")));
        assert_eq!(map.get("AutoHide"), Some(&json!(true)));
        apply_save_key(&mut map, "AutoHide", json!(true));
        assert_eq!(map.get("AutoHideMode"), Some(&json!("Smart")), "enabling AutoHide keeps existing Smart");
        apply_save_key(&mut map, "AutoHide", json!(false));
        assert_eq!(map.get("AutoHideMode"), Some(&json!("Off")));
        assert_eq!(map.get("AutoHide"), Some(&json!(false)));
    }
}
