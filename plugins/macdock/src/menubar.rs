//! 3-zone top bar across the primary monitor:
//! - Left zone: running-app icon strip (`PerWindow`, `28×30` DIP slots, `18×18` raw BGRA icons
//!   rendered on Layer 2 completely outside the `text_dark` inversion pass) plus `+N` overflow chip.
//! - Center zone: Dynamic Island collapsed notch (`Item::Island`, `172..=200 × 30` DIP,
//!   single closed cubic-Bezier `Path` with `shoulder_dip = 12.0` DIP, rendered on Layer 3
//!   completely outside the `text_dark` inversion pass) with two-tone localized clock,
//!   `idle_fit` fallback, and `Ø6.0` DIP media/unread indicator dots.
//! - Right zone (`min3`, `ADR-01`): `Chevron` (`29` DIP) → `Cc` (`35` DIP, with optional `Ø5` low
//!   battery dot when `<= 20% && !on_ac`) → `Power` (`32` DIP).
//!
//! One layered topmost window reserved as an AppBar (`ABE_TOP`), redrawn only when dirty.

use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, LineCap, Paint, PathBuilder, Pixmap, PixmapPaint,
    Rect, Stroke, StrokeDash, Transform,
};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONULL,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_SZ, RRF_RT_REG_SZ,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::dock::{RunningAppsSnapshot, RunningWindowEntry};
use crate::gfx::{self, Font, Surface};
use crate::island_fsm::{IslandCollapsedSummary, IslandVisualMode};
use crate::island_layout;
use crate::menu::{self, Entry, MenuResult};
use crate::shell;
use crate::topbar_layout::{
    self, TopBarAnchor, TopBarLayout, TopBarLayoutItem, APP_ICON, APP_SLOT_W, CC_SLOT_W,
    OVERFLOW_MIN_W, POWER_SLOT_W,
};
use crate::visual_tokens as vt;
use crate::{push, Ev};

const H: f64 = 30.0;
const GAP: f64 = 1.0; // between buttons
const CB_APPBAR: u32 = WM_APP + 21;
const TIMER_TICK: usize = 1;
const TIMER_DISPLAY: usize = 2;
/// a new wallpaper has faded in: read the desktop again
const TIMER_WALLPAPER: usize = 3;
/// the solid-menu-bar crossfade (about 150 ms of 16 ms steps)
const TIMER_SOLID: usize = 4;
const SOLID_STEP: f32 = 16.0 / 150.0;
const WM_MOUSELEAVE: u32 = 0x02A3;
const MAX_TITLE_CHARS: usize = 48;

/// Sub-shell rim tokens not listed in the 78 `visual_tokens.rs` `pub const` delta
/// (tagged with their `dsg4_sa1-design-tokens.json` `v3.0.0` paths).
#[allow(dead_code)]
const COLOR_ISLAND_RIM_TRANSPARENT: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x24]; // component.dynamic_island.rim_transparent_rgba8
#[allow(dead_code)]
const COLOR_ISLAND_RIM_SOLID_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x26]; // component.dynamic_island.rim_solid_dark_rgba8
#[allow(dead_code)]
const COLOR_ISLAND_RIM_HOVER: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x38]; // component.dynamic_island.rim_hover_rgba8
const ISLAND_TIME_PX: f32 = 12.5; // semantic.typography.island_clock_time.size_dip
const ISLAND_DATE_PX: f32 = 12.0; // semantic.typography.island_clock_date.size_dip

pub enum BarEv {
    Move(i32, i32),
    Leave,
    Up(i32, i32),
    RightUp(i32, i32),
    MiddleUp(i32, i32),
    Timer(usize),
    AppBar(usize, isize),
    Display,
    Wallpaper,
}

/// What the bar asks the app to do.
#[allow(dead_code)]
pub enum BarAct {
    Quit,
    /// an update was put in place: start it and quit
    Restart,
    ToggleAutoHide,
    Fullscreen,
    /// a menu bar setting was switched; the app saves it to config.json
    Option(BarOpt, bool),
    /// open (or close, if it is the open one) a menu bar extra under the item spanning these screen px
    Flyout(Extra, i32, i32),
    /// click-only toggle for the centered Dynamic Island notch (`R3`, `ADR-05`)
    ToggleIsland { center_x_px: i32, outer_w_px: i32 },
    /// emitted after `TIMER_DISPLAY` finishes repositioning so `IslandOverlay` can sync DPI/metrics
    DisplayChanged,
    OpenSettings,
    ActivateWindow(HWND),
    Minimize { fg: HWND, wins: Vec<HWND> },
    Restore { front: HWND, minimized: Vec<HWND> },
    CloseWindows(Vec<HWND>),
    LaunchNewWindow(String),
    PinToggle { launch: String, pin: bool },
    ShowInExplorer(String),
    ShowWindowMenu { hwnd: HWND, x_px: i32 },
    ShowOverflowMenu { x_px: i32 },
    ShowBarContextMenu { x_px: i32 },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub enum BarOpt {
    BatteryPercent,
    AiUsage,
    TrayIcons,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub enum Extra {
    Tray,
    Ai,
    Battery,
    ControlCenter,
    Power,
    Calendar,
    Settings,
    Launchpad,
    Spotlight,
    WinX,
}

impl Extra {
    /// A panel of its own in the middle of the screen, not a drop-down under its menu bar item.
    pub fn centred(self) -> bool {
        matches!(self, Extra::Settings | Extra::Launchpad | Extra::Spotlight | Extra::WinX)
    }

    /// A window of its own (traffic lights, stays open, can be dragged), not a drop-down.
    pub fn is_window(self) -> bool {
        self == Extra::Settings
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    RunningApp(usize),
    Overflow(usize),
    Island,
    Chevron,
    Cc,
    Power,
}

struct Slot {
    item: Item,
    x: f64, // DIPs, button left
    w: f64, // DIPs, button width
}

// ------------------------------------------------------------------ status sources

/// `(percent, on_ac, charging)` when a battery is present; used for the low-battery dot on `Cc`.
fn power() -> Option<(u8, bool, bool)> {
    let mut ps = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut ps).ok()? };
    if ps.BatteryFlag == 128 || ps.BatteryLifePercent > 100 {
        return None;
    }
    let on_ac = ps.ACLineStatus == 1;
    Some((ps.BatteryLifePercent, on_ac, on_ac && ps.BatteryFlag & 8 != 0))
}

pub mod net {
    use windows::core::GUID;
    use windows::Networking::Connectivity::{
        ConnectionProfile, NetworkConnectivityLevel, NetworkInformation,
    };

    use crate::net_model::{LinkLevel, NetSnapshot, RadioHwState, RawNetProfile};

    fn map_level(l: NetworkConnectivityLevel) -> LinkLevel {
        match l {
            NetworkConnectivityLevel::InternetAccess => LinkLevel::Internet,
            NetworkConnectivityLevel::ConstrainedInternetAccess => LinkLevel::Constrained,
            NetworkConnectivityLevel::LocalAccess => LinkLevel::Local,
            _ => LinkLevel::None,
        }
    }

    fn is_ethernet_if_type(t: u32) -> bool {
        matches!(t, 6 | 62 | 69 | 117)
    }

    fn is_ignored_if_type(t: u32) -> bool {
        // Loopback (24), propVirtual (53), tunnel (131) — never treated as physical LAN/Wi-Fi.
        matches!(t, 24 | 53 | 131)
    }

    fn adapter_id(p: &ConnectionProfile) -> Option<GUID> {
        p.NetworkAdapter().ok().and_then(|a| a.NetworkAdapterId().ok())
    }

    fn if_type_of(p: &ConnectionProfile) -> u32 {
        p.NetworkAdapter().ok().and_then(|a| a.IanaInterfaceType().ok()).unwrap_or(0)
    }

    fn collect_profiles() -> Vec<(ConnectionProfile, bool)> {
        let inet = NetworkInformation::GetInternetConnectionProfile().ok();
        let inet_id = inet.as_ref().and_then(adapter_id);
        let inet_name = inet.as_ref().and_then(|p| p.ProfileName().ok()).map(|s| s.to_string());
        let mut out = Vec::new();
        let mut matched_inet = false;
        if let Ok(all) = NetworkInformation::GetConnectionProfiles() {
            for i in 0..all.Size().unwrap_or(0) {
                let Ok(p) = all.GetAt(i) else { continue };
                let same = match (&inet_id, adapter_id(&p)) {
                    (Some(a), Some(b)) => a == &b,
                    _ => {
                        inet_name.is_some()
                            && p.ProfileName().ok().map(|s| s.to_string()) == inet_name
                    }
                };
                if same {
                    matched_inet = true;
                }
                out.push((p, same));
            }
        }
        if !matched_inet {
            if let Some(ip) = inet {
                out.push((ip, true));
            }
        }
        out
    }

    fn to_raw_profile(p: &ConnectionProfile, is_internet_default: bool) -> RawNetProfile {
        let is_wlan = p.IsWlanConnectionProfile().unwrap_or(false);
        let is_wwan = p.IsWwanConnectionProfile().unwrap_or(false);
        let level = p.GetNetworkConnectivityLevel().ok().map(map_level).unwrap_or(LinkLevel::None);
        let ssid = if is_wlan {
            p.WlanConnectionProfileDetails()
                .ok()
                .and_then(|d| d.GetConnectedSsid().ok())
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty())
        } else {
            None
        };
        let profile_name = p.ProfileName().ok().map(|s| s.to_string()).filter(|s| !s.is_empty());
        // Pass raw WinRT 0..=5 signal bars (fallback 5 => 3 bars) to avoid double-mapping in aggregate_profiles.
        let signal_bars = p.GetSignalBars().ok().and_then(|r| r.Value().ok()).unwrap_or(5);
        RawNetProfile {
            if_type: if_type_of(p),
            is_wlan,
            is_wwan,
            level,
            is_internet_default,
            ssid,
            profile_name,
            signal_bars,
        }
    }

    /// Maps raw WinRT signal bars (`0..=5`) to visual bar count (`0..=3`).
    #[allow(dead_code)]
    pub fn bars(signal: u8) -> u8 {
        crate::net_model::net_bars(signal)
    }

    /// Reads all WinRT connection profiles and aggregates them via `net_model` (on-demand; no
    /// permanent background polling thread).
    pub fn snapshot(wifi_radio: RadioHwState) -> NetSnapshot {
        let profiles: Vec<RawNetProfile> = collect_profiles()
            .into_iter()
            .map(|(p, is_def)| to_raw_profile(&p, is_def))
            .collect();
        crate::net_model::aggregate_profiles(&profiles, wifi_radio)
    }

    /// Connected WLAN SSID and signal bars (`0..=3`), scanning `GetConnectionProfiles()` so the
    /// SSID remains visible on dual-NIC hosts where Ethernet holds the default internet route.
    #[allow(dead_code)]
    pub fn current() -> Option<(String, u8)> {
        collect_profiles()
            .into_iter()
            .filter_map(|(p, _)| {
                if !p.IsWlanConnectionProfile().ok()? {
                    return None;
                }
                let lvl = p.GetNetworkConnectivityLevel().ok()?;
                let ssid = p.WlanConnectionProfileDetails().ok()?.GetConnectedSsid().ok()?.to_string();
                if ssid.is_empty() {
                    return None;
                }
                let raw = p.GetSignalBars().ok().and_then(|r| r.Value().ok()).unwrap_or(5);
                Some((lvl.0, ssid, bars(raw)))
            })
            .max_by_key(|(lvl, _, _)| *lvl)
            .map(|(_, ssid, b)| (ssid, b))
    }

    /// Best connected physical network as `(is_wlan, reaches_internet)` with tie-break `!r.0`
    /// (`LAN > Wi-Fi`) and `IanaInterfaceType` filtering (`24 | 53 | 131` ignored).
    #[allow(dead_code)]
    pub fn link() -> Option<(bool, bool)> {
        collect_profiles()
            .into_iter()
            .filter_map(|(p, _)| {
                let it = if_type_of(&p);
                if is_ignored_if_type(it) {
                    return None;
                }
                let l = p.GetNetworkConnectivityLevel().ok()?;
                if l == NetworkConnectivityLevel::None {
                    return None;
                }
                let is_wlan = p.IsWlanConnectionProfile().unwrap_or(false) || it == 71;
                if !is_wlan && !is_ethernet_if_type(it) {
                    return None;
                }
                Some((is_wlan, l == NetworkConnectivityLevel::InternetAccess, l.0))
            })
            .max_by_key(|r| (r.2, !r.0))
            .map(|(w, i, _)| (w, i))
    }

    /// True when a physical Ethernet interface (`6 | 62 | 69 | 117`, excluding `24 | 53 | 131`)
    /// is connected.
    #[allow(dead_code)]
    pub fn wired() -> bool {
        collect_profiles().into_iter().any(|(p, _)| {
            let it = if_type_of(&p);
            !is_ignored_if_type(it)
                && is_ethernet_if_type(it)
                && p.GetNetworkConnectivityLevel()
                    .map(|l| l != NetworkConnectivityLevel::None)
                    .unwrap_or(false)
        })
    }
}

pub(crate) fn clock_text() -> String {
    let t = unsafe { GetLocalTime() };
    let hms = crate::i18n::hms(t.wHour, t.wMinute, t.wSecond);
    if !crate::i18n::clock_show_date() {
        return hms;
    }
    crate::i18n::format_clock_text(
        crate::i18n::lang(),
        t.wDayOfWeek as usize,
        t.wDay,
        t.wMonth,
        &hms,
    )
}

/// Splits `i18n::format_clock_text`'s `"{date}   {hm}"` string (3 spaces) into
/// `(time, Some(date))` so the Dynamic Island renders `6:44 PM` before `Wed 16 Dec`
/// without altering `i18n.rs`.
pub(crate) fn split_clock_text(clock: &str) -> (&str, Option<&str>) {
    match clock.split_once("   ") {
        Some((date, hm)) => (hm.trim(), Some(date.trim()).filter(|d| !d.is_empty())),
        None => (clock.trim(), None),
    }
}

#[allow(dead_code)]
fn lerp_rgba(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    let mix = |u: u8, v: u8| {
        (u as f32 + (v as f32 - u as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2]), mix(a[3], b[3])]
}

/// Draws the two-tone collapsed clock (`hm` 600 + `8.0 DIP` + `date` 400 with `idle_fit`)
/// and optional `Ø6.0 DIP` media/unread indicator dots inside a collapsed notch slot.
///
/// `gfx::text_ex` receives straight RGB (swaps `R <-> B` internally); indicator dots
/// swap `R <-> B` via [`bgra`].
pub(crate) fn draw_collapsed_clock_and_dots(
    pm: &mut Pixmap,
    slot_x_dip: f64,
    slot_w_dip: f64,
    dpi_f64: f64,
    clock: &str,
    summary: IslandCollapsedSummary,
    mode: IslandVisualMode,
) {
    let dpi = dpi_f64 as f32;
    let s_dip = island_layout::SHOULDER_DIP;
    let outer_w = slot_w_dip as f32;
    let body_w = (outer_w - 2.0 * s_dip).max(1.0);
    let body_left = slot_x_dip as f32 + s_dip;
    let body_right = body_left + body_w;
    let mid_px = island_layout::COLLAPSED_H_DIP * 0.5 * dpi;

    let (time_col, date_col, media_col, unread_col) = match mode {
        IslandVisualMode::Win11Dark | IslandVisualMode::Win10Fallback => (
            vt::COLOR_INK_LIGHT_PRIMARY,
            vt::COLOR_INK_LIGHT_SECONDARY,
            vt::COLOR_TINT_GREEN,
            vt::COLOR_TINT_ORANGE,
        ),
        IslandVisualMode::HighContrastDark => (
            vt::COLOR_HC_DARK_FG,
            vt::COLOR_HC_DARK_FG,
            vt::COLOR_HC_DARK_FOCUS,
            vt::COLOR_HC_DARK_BORDER,
        ),
        IslandVisualMode::HighContrastLight => (
            vt::COLOR_HC_LIGHT_FG,
            vt::COLOR_HC_LIGHT_FG,
            vt::COLOR_HC_LIGHT_FOCUS,
            vt::COLOR_HC_LIGHT_FG,
        ),
    };

    let (time_s, date_s) = split_clock_text(clock);
    let make_font = |size: f32, weight: i32| Font {
        face: gfx::ui_face(),
        px: (size * dpi).round().max(1.0) as i32,
        weight,
    };
    let raw_tw = gfx::measure(time_s, make_font(ISLAND_TIME_PX, 600)).0 as f32 / dpi;
    let raw_dw = date_s.map_or(0.0, |d| gfx::measure(d, make_font(ISLAND_DATE_PX, 400)).0 as f32 / dpi);
    let has_ind = summary.has_indicator();
    let fit = island_layout::compute_idle_fit(raw_tw, raw_dw, has_ind);

    let tf = make_font(ISLAND_TIME_PX * fit.scale, 600);
    let df = make_font(ISLAND_DATE_PX * fit.scale, 400);
    let tw = gfx::measure(time_s, tf).0 as f32 / dpi;
    let show_date = fit.show_date && date_s.is_some();
    let dw = if show_date {
        gfx::measure(date_s.unwrap_or(""), df).0 as f32 / dpi
    } else {
        0.0
    };
    let gap = if show_date {
        island_layout::COLLAPSED_CLOCK_GAP_DIP * fit.scale
    } else {
        0.0
    };
    let ind_reserve = if has_ind {
        island_layout::COLLAPSED_INDICATOR_W_DIP
    } else {
        0.0
    };
    let text_area_w = (body_w - ind_reserve).max(1.0);
    let total_w = tw + gap + dw;
    let start_x_dip = body_left + ((text_area_w - total_w) * 0.5).max(island_layout::COLLAPSED_PAD_X_DIP * 0.5);

    let draw_str = |pm: &mut Pixmap, text: &str, f: Font, col: [u8; 4], x_dip: f32| {
        if let Some(img) = gfx::text_ex(text, f, (col[0], col[1], col[2])) {
            let x_px = (x_dip * dpi).round() as i32;
            let y_px = (mid_px - img.height() as f32 * 0.5).round() as i32;
            let pp = PixmapPaint {
                opacity: col[3] as f32 / 255.0,
                ..Default::default()
            };
            pm.draw_pixmap(x_px, y_px, img.as_ref(), &pp, Transform::identity(), None);
        }
    };
    draw_str(pm, time_s, tf, time_col, start_x_dip);
    if show_date {
        if let Some(ds) = date_s {
            draw_str(pm, ds, df, date_col, start_x_dip + tw + gap);
        }
    }

    // `Ø6.0 DIP` (`r = 3.0 DIP`) indicator dot(s) in the right `14.0 DIP` slot (`DSG4-M02`).
    let dot_r = island_layout::COLLAPSED_INDICATOR_DOT_DIP * 0.5 * dpi;
    let has_media = summary.media_playing;
    let has_unread = summary.unread_count > 0;
    let draw_dot = |pm: &mut Pixmap, cx_dip: f32, col: [u8; 4]| {
        if let Some(c) = PathBuilder::from_circle(cx_dip * dpi, mid_px, dot_r) {
            let mut p = Paint::default();
            p.set_color(bgra(col, col[3]));
            p.anti_alias = true;
            pm.fill_path(&c, &p, FillRule::Winding, Transform::identity(), None);
        }
    };
    if has_media && has_unread {
        draw_dot(pm, body_right - island_layout::COLLAPSED_PAD_X_DIP - 7.0, media_col);
        draw_dot(pm, body_right - island_layout::COLLAPSED_PAD_X_DIP, unread_col);
    } else if has_media {
        draw_dot(pm, body_right - island_layout::COLLAPSED_PAD_X_DIP, media_col);
    } else if has_unread {
        draw_dot(pm, body_right - island_layout::COLLAPSED_PAD_X_DIP, unread_col);
    }
}

// login helper (modal confirmations replaced by inline non-modal PowerFly `ADR-002`)

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

fn run_value() -> Option<String> {
    unsafe {
        let mut buf = [0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            w!("MacDock"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        )
        .ok()
        .ok()?;
        let n = (len as usize / 2).saturating_sub(1).min(buf.len());
        Some(String::from_utf16_lossy(&buf[..n]))
    }
}

fn set_run_value(k: HKEY) {
    if let Ok(exe) = std::env::current_exe() {
        let v = shell::wide(&format!("\"{}\"", exe.display()));
        unsafe {
            let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2);
            let _ = RegSetValueExW(k, w!("MacDock"), 0, REG_SZ, Some(bytes));
        }
    }
}

/// At start: when standalone "Open MacDock at Login" points at a moved executable, update it.
/// Skipped whenever WinRust Scheduled Task `"topbar"` manages autorun.
pub fn heal_login() {
    if crate::winrust_adapter::autorun_managed_by_winrust() {
        return;
    }
    let Some(cmd) = run_value() else { return };
    let path = cmd.trim().trim_matches('"');
    if path.is_empty() || std::path::Path::new(path).is_file() {
        return;
    }
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_SET_VALUE, &mut k).is_ok() {
            set_run_value(k);
            let _ = RegCloseKey(k);
        }
    }
}

fn truncate_title(s: &str, max_chars: usize) -> String {
    if s.chars().count() > max_chars {
        s.chars().take(max_chars.saturating_sub(1)).chain(Some('…')).collect()
    } else {
        s.to_string()
    }
}

fn bgra(c: [u8; 4], alpha: u8) -> Color {
    Color::from_rgba8(c[2], c[1], c[0], alpha)
}

// ------------------------------------------------------------------ window

unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let x = (l.0 & 0xFFFF) as i16 as i32;
    let y = ((l.0 >> 16) & 0xFFFF) as i16 as i32;
    match msg {
        WM_MOUSEMOVE => push(Ev::Bar(BarEv::Move(x, y))),
        WM_MOUSELEAVE => push(Ev::Bar(BarEv::Leave)),
        WM_LBUTTONUP => push(Ev::Bar(BarEv::Up(x, y))),
        WM_RBUTTONUP => push(Ev::Bar(BarEv::RightUp(x, y))),
        WM_MBUTTONUP => push(Ev::Bar(BarEv::MiddleUp(x, y))),
        WM_TIMER => push(Ev::Bar(BarEv::Timer(w.0))),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_DISPLAYCHANGE => push(Ev::Bar(BarEv::Display)),
        WM_SETTINGCHANGE if w.0 == SPI_SETDESKWALLPAPER.0 as usize => {
            push(Ev::Bar(BarEv::Wallpaper))
        }
        WM_SYSCOLORCHANGE => push(Ev::Bar(BarEv::Wallpaper)),
        WM_DPICHANGED => {
            push(Ev::Bar(BarEv::Display));
            return LRESULT(0);
        }
        CB_APPBAR => push(Ev::Bar(BarEv::AppBar(w.0, l.0))),
        m if m == crate::island::WM_ISLAND_DATA => {
            push(Ev::IslandData(w.0 as u32, l.0));
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, msg, w, l)
}

pub fn create_window() -> HWND {
    unsafe {
        let hinst = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(e) => {
                crate::winrust_adapter::log_diagnostic(&format!("component=menubar op=GetModuleHandleW err={e}"));
                return HWND::default();
            }
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("MacDockMenuBar"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("MacDockMenuBar"),
            w!("MacDock Menu Bar"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                crate::winrust_adapter::log_diagnostic(&format!("component=menubar op=CreateWindowExW err={e}"));
                HWND::default()
            }
        }
    }
}

// ------------------------------------------------------------------ the bar

pub struct MenuBar {
    pub hwnd: HWND,
    dpi: f64,
    screen_w: f64,
    screen_h: f64,
    appbar: bool,
    hidden: bool,
    tray: bool,
    surface: Option<Surface>,
    /// Per-zone WCAG 2.2 luminance decisions (`ADR-004`): bright wallpaper behind a zone => dark ink.
    dark_text_left: bool,
    dark_text_right: bool,
    dark_text_initialized: bool,
    slots: Vec<Slot>,
    last_layout: TopBarLayout,
    running: Vec<RunningWindowEntry>,
    running_hwnds: Vec<isize>,
    running_gen: u64,
    hover: Option<usize>,
    open: Option<usize>, // its flyout is up
    target: HWND,        // last foreground window not belonging to this process
    clock: String,
    battery: Option<(u8, bool, bool)>,
    tracking: bool,
    dirty: bool,
    pub auto_hide_dock: bool,
    solid_opt: bool,
    covered: bool,
    solid_mix: f32,
    solid_dark: bool,
    light_mode: bool,
    reduce_motion: bool,
    island_overlay_active: bool,
    island_summary: IslandCollapsedSummary,
    island_mode: IslandVisualMode,
}

impl MenuBar {
    pub fn new(hwnd: HWND, _tray: bool, _ai: bool, _battery_pct: bool) -> MenuBar {
        let (sw, sh, dpi) = crate::dock::primary_screen();
        let empty_layout = topbar_layout::compute_topbar_layout(
            sw,
            0.0,
            &[],
            0,
            |_| OVERFLOW_MIN_W,
        );
        MenuBar {
            hwnd,
            dpi,
            screen_w: sw,
            screen_h: sh,
            appbar: false,
            hidden: false,
            tray: _tray,
            surface: None,
            dark_text_left: false,
            dark_text_right: false,
            dark_text_initialized: false,
            slots: Vec::new(),
            last_layout: empty_layout,
            running: Vec::new(),
            running_hwnds: Vec::new(),
            running_gen: u64::MAX,
            hover: None,
            open: None,
            target: HWND::default(),
            clock: clock_text(),
            battery: power(),
            tracking: false,
            dirty: true,
            auto_hide_dock: false,
            solid_opt: false,
            covered: false,
            solid_mix: 0.0,
            solid_dark: false,
            light_mode: false,
            reduce_motion: false,
            island_overlay_active: false,
            island_summary: IslandCollapsedSummary::default(),
            island_mode: crate::island::resolve_visual_mode(),
        }
    }

    pub fn start(&mut self) {
        self.load_frost();
        unsafe {
            SetTimer(self.hwnd, TIMER_TICK, 1000, None);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.place();
        self.on_foreground(unsafe { GetForegroundWindow() });
        self.render();
    }

    pub fn shutdown(&mut self) {
        self.unreserve();
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }

    fn px(&self, v: f64) -> i32 {
        (v * self.dpi).round() as i32
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// Apply a generation-tagged running-apps snapshot from the primary dock.
    /// Recomputes layout synchronously so [`icon_rect_for`](Self::icon_rect_for) stays exact.
    pub fn set_running_apps(&mut self, snap: RunningAppsSnapshot) {
        if snap.generation == self.running_gen {
            return;
        }
        self.running_gen = snap.generation;
        self.running_hwnds = snap.windows.iter().map(|w| w.hwnd).collect();
        self.running = snap.windows;
        self.dirty = true;
        self.layout();
        if !self.hidden {
            self.render();
        }
    }

    /// Slot (or `+N` overflow chip) rectangle in primary-monitor-local DIP, flush with `y = 0.0`.
    pub fn icon_rect_for(&self, hwnd: HWND) -> Option<TopBarAnchor> {
        if self.hidden || hwnd.0.is_null() {
            return None;
        }
        topbar_layout::find_anchor_for_hwnd(&self.last_layout, &self.running_hwnds, hwnd.0 as isize)
    }

    /// Fallback anchor at the trailing end of the running-app strip (or `(10.0, 0.0, 28.0, 30.0)`).
    pub fn running_strip_fallback_dip(&self) -> (f64, f64, f64, f64) {
        topbar_layout::running_strip_fallback_dip(&self.last_layout)
    }

    fn place(&mut self) {
        let (sw, sh, dpi) = crate::dock::primary_screen();
        (self.screen_w, self.screen_h, self.dpi) = (sw, sh, dpi);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                self.px(sw),
                self.px(H),
                SWP_NOACTIVATE,
            );
        }
        self.surface = None;
        self.dirty = true;
        if !self.hidden {
            self.reserve();
        }
    }

    fn appbar_data(&self) -> APPBARDATA {
        APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: self.hwnd,
            uCallbackMessage: CB_APPBAR,
            uEdge: ABE_TOP,
            ..Default::default()
        }
    }

    fn reserve(&mut self) {
        let mut d = self.appbar_data();
        unsafe {
            if !self.appbar {
                if crate::taskbar::appbar_message(ABM_NEW, &mut d) == 0 {
                    return;
                }
                self.appbar = true;
            }
            d.rc = RECT { left: 0, top: 0, right: self.px(self.screen_w), bottom: self.px(H) };
            crate::taskbar::appbar_message(ABM_QUERYPOS, &mut d);
            d.rc.bottom = d.rc.top + self.px(H);
            crate::taskbar::appbar_message(ABM_SETPOS, &mut d);
        }
    }

    pub fn shell_restarted(&mut self) {
        self.appbar = false;
        self.reserve();
    }

    pub fn ensure_reservation(&mut self) {
        if !self.appbar {
            self.reserve();
        }
    }

    fn unreserve(&mut self) {
        if self.appbar {
            let mut d = self.appbar_data();
            unsafe {
                crate::taskbar::appbar_message(ABM_REMOVE, &mut d);
            }
            self.appbar = false;
        }
    }

    pub fn set_hidden(&mut self, on: bool) {
        if on == self.hidden {
            return;
        }
        self.hidden = on;
        unsafe {
            if on {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                let _ = KillTimer(self.hwnd, TIMER_TICK);
            } else {
                SetTimer(self.hwnd, TIMER_TICK, 1000, None);
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.tick();
                self.dirty = true;
                self.render();
            }
        }
    }

    pub fn on_foreground(&mut self, h: HWND) {
        if h.0.is_null() {
            return;
        }
        if shell::window_pid(h) == std::process::id() {
            return;
        }
        self.target = h;
    }

    fn tick(&mut self) {
        let c = clock_text();
        if c != self.clock {
            self.clock = c;
            self.dirty = true;
        }
        let b = power();
        if b != self.battery {
            self.battery = b;
            self.dirty = true;
        }
        let m = crate::island::resolve_visual_mode();
        if m != self.island_mode {
            self.island_mode = m;
            self.dirty = true;
        }
    }

    /// Toggles Layer 3 collapsed-notch rendering during Option A1 `IslandOverlay` handoff.
    pub fn set_island_overlay_active(&mut self, active: bool) {
        if self.island_overlay_active != active {
            self.island_overlay_active = active;
            self.dirty = true;
            self.render();
        }
    }

    /// Updates the collapsed notch indicator dots (`media_playing` / `unread_count`).
    /// Never expands the notch (`DROP-06`).
    pub fn set_island_summary(&mut self, summary: IslandCollapsedSummary) {
        if self.island_summary != summary {
            self.island_summary = summary;
            self.dirty = true;
            self.render();
        }
    }

    /// Returns `(center_x_px, outer_w_px)` of the `Item::Island` slot in primary-monitor-local px.
    pub fn island_anchor_px(&self) -> Option<(i32, i32)> {
        self.slots
            .iter()
            .find(|s| s.item == Item::Island)
            .map(|s| {
                let l = self.px(s.x);
                let r = self.px(s.x + s.w);
                ((l + r) / 2, r - l)
            })
    }

    /// Returns `(screen_w_dip, screen_h_dip, dpi_scale)` for the primary monitor.
    pub fn screen_info(&self) -> (f64, f64, f64) {
        (self.screen_w, self.screen_h, self.dpi)
    }

    pub fn handle(&mut self, e: BarEv) -> Option<BarAct> {
        match e {
            BarEv::Move(x, y) => {
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                    self.tracking = true;
                }
                let h = self.slot_at_xy(x, y);
                if h != self.hover {
                    self.hover = h;
                    self.dirty = true;
                }
            }
            BarEv::Leave => {
                self.tracking = false;
                if self.hover.is_some() {
                    self.hover = None;
                    self.dirty = true;
                }
            }
            BarEv::Up(x, y) => {
                let i = self.slot_at_xy(x, y)?;
                return self.click(i);
            }
            BarEv::RightUp(x, y) => match self.slot_at_xy(x, y) {
                Some(i) => {
                    if let Item::RunningApp(idx) = self.slots[i].item {
                        let entry = self.running.get(idx)?;
                        return Some(BarAct::ShowWindowMenu {
                            hwnd: HWND(entry.hwnd as *mut _),
                            x_px: self.px(self.slots[i].x),
                        });
                    }
                }
                None => return Some(BarAct::ShowBarContextMenu { x_px: x }),
            },
            BarEv::MiddleUp(x, y) => {
                let i = self.slot_at_xy(x, y)?;
                if let Item::RunningApp(idx) = self.slots[i].item {
                    if let Some(target) = self.running.get(idx).and_then(|e| e.launch_target.clone()) {
                        return Some(BarAct::LaunchNewWindow(target));
                    }
                }
            }
            BarEv::Timer(TIMER_TICK) => self.tick(),
            BarEv::Timer(TIMER_DISPLAY) => {
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_DISPLAY);
                }
                self.place();
                self.render();
                return Some(BarAct::DisplayChanged);
            }
            BarEv::Timer(TIMER_WALLPAPER) => {
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_WALLPAPER);
                }
                crate::gfx::forget_desktop();
                crate::flyout::forget_backdrop();
                self.load_frost();
            }
            BarEv::Timer(TIMER_SOLID) => self.step_solid(),
            BarEv::Timer(_) => {}
            BarEv::Display => unsafe {
                SetTimer(self.hwnd, TIMER_DISPLAY, 400, None);
            },
            BarEv::AppBar(1 /* ABN_POSCHANGED */, _) => {
                if !self.hidden {
                    self.reserve();
                }
            }
            BarEv::AppBar(2 /* ABN_FULLSCREENAPP */, _) => return Some(BarAct::Fullscreen),
            BarEv::AppBar(..) => {}
            BarEv::Wallpaper => {
                crate::gfx::forget_desktop();
                crate::flyout::forget_backdrop();
                self.load_frost();
                unsafe { SetTimer(self.hwnd, TIMER_WALLPAPER, 3500, None) };
                self.render();
            }
        }
        self.render();
        None
    }

    pub fn set_solid_option(&mut self, on: bool) {
        self.solid_opt = on;
        if !on {
            self.set_covered(false);
            self.render();
        }
    }

    pub fn set_reduce_motion(&mut self, on: bool) {
        self.reduce_motion = on;
    }

    pub fn set_light_mode(&mut self, on: bool) {
        if self.light_mode != on {
            self.light_mode = on;
            if self.covered {
                self.solid_dark = !on && crate::sysctl::system_dark();
            }
            self.dirty = true;
            self.render();
        }
    }

    pub fn poll_covered(&mut self) {
        if !self.solid_opt || self.hidden {
            return;
        }
        let covered = unsafe { covers_bar(self.px(H)) };
        self.set_covered(covered);
        self.render();
    }

    fn set_covered(&mut self, on: bool) {
        if on == self.covered {
            return;
        }
        self.covered = on;
        if on {
            self.solid_dark = !self.light_mode && crate::sysctl::system_dark();
        }
        if self.reduce_motion {
            self.solid_mix = if on { 1.0 } else { 0.0 };
            self.dirty = true;
        } else {
            unsafe { SetTimer(self.hwnd, TIMER_SOLID, 16, None) };
        }
    }

    fn step_solid(&mut self) {
        let target = if self.covered { 1.0 } else { 0.0 };
        self.solid_mix = if self.solid_mix < target {
            (self.solid_mix + SOLID_STEP).min(target)
        } else {
            (self.solid_mix - SOLID_STEP).max(target)
        };
        self.dirty = true;
        if self.solid_mix == target {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_SOLID);
            }
        }
    }

    /// Refresh localized clock and redraw (e.g. after interface language or font changes).
    pub fn redraw(&mut self) {
        self.clock = clock_text();
        self.dirty = true;
        self.render();
    }

    pub fn set_option(&mut self, o: BarOpt, on: bool) {
        match o {
            BarOpt::TrayIcons => {
                self.tray = on;
            }
            BarOpt::BatteryPercent | BarOpt::AiUsage => {
                // Under `min3` (ADR-01), Battery% lives in Control Center and AI usage in its widget.
            }
        }
    }

    pub fn set_open_extra(&mut self, e: Option<Extra>) {
        let want = e.and_then(|e| {
            self.slots.iter().position(|s| {
                matches!(
                    (s.item, e),
                    (Item::Chevron, Extra::Tray)
                        | (Item::Cc, Extra::ControlCenter)
                        | (Item::Power, Extra::Power)
                )
            })
        });
        if want != self.open {
            self.open = want;
            self.dirty = true;
            self.render();
        }
    }

    #[allow(dead_code)]
    pub fn extra_span(&self, e: Extra) -> Option<(i32, i32)> {
        let item = match e {
            Extra::Tray => Item::Chevron,
            Extra::ControlCenter => Item::Cc,
            Extra::Power => Item::Power,
            Extra::Calendar => Item::Island,
            Extra::Ai | Extra::Battery | Extra::Settings | Extra::Launchpad | Extra::Spotlight | Extra::WinX => {
                return None;
            }
        };
        self.slots.iter().find(|s| s.item == item).map(|s| (self.px(s.x), self.px(s.x + s.w)))
    }

    pub fn dpi(&self) -> f64 {
        self.dpi
    }

    pub fn bottom_px(&self) -> i32 {
        self.px(H)
    }

    fn slot_at_xy(&self, x_px: i32, y_px: i32) -> Option<usize> {
        let x = x_px as f64 / self.dpi;
        let y = y_px as f64 / self.dpi;
        self.slots.iter().position(|s| match s.item {
            Item::Island => {
                if x < s.x || x >= s.x + s.w {
                    return false;
                }
                let bw = (s.w as f32 - 2.0 * island_layout::SHOULDER_DIP).max(1.0);
                island_layout::point_in_notch(
                    (x - s.x) as f32,
                    y as f32,
                    bw,
                    island_layout::COLLAPSED_H_DIP,
                    island_layout::COLLAPSED_R_DIP,
                    island_layout::SHOULDER_DIP,
                )
            }
            _ => x >= s.x - GAP && x < s.x + s.w + GAP,
        })
    }

    fn click(&mut self, i: usize) -> Option<BarAct> {
        let s = self.slots.get(i)?;
        let (l, r) = (self.px(s.x), self.px(s.x + s.w));
        match s.item {
            Item::RunningApp(idx) => {
                let entry = self.running.get(idx)?;
                let h = HWND(entry.hwnd as *mut _);
                if h.0.is_null() || !unsafe { IsWindow(h) }.as_bool() {
                    return None;
                }
                let mut fg = unsafe { GetForegroundWindow() };
                if shell::window_pid(fg) == std::process::id() {
                    fg = self.target;
                }
                if unsafe { IsIconic(h) }.as_bool() {
                    return Some(BarAct::Restore { front: h, minimized: vec![h] });
                }
                if !unsafe { IsIconic(fg) }.as_bool() && fg == h {
                    return Some(BarAct::Minimize { fg: h, wins: vec![h] });
                }
                Some(BarAct::ActivateWindow(h))
            }
            Item::Overflow(_) => Some(BarAct::ShowOverflowMenu { x_px: l }),
            Item::Chevron => Some(BarAct::Flyout(Extra::Tray, l, r)),
            Item::Cc => Some(BarAct::Flyout(Extra::ControlCenter, l, r)),
            Item::Power => Some(BarAct::Flyout(Extra::Power, l, r)),
            Item::Island => Some(BarAct::ToggleIsland {
                center_x_px: (l + r) / 2,
                outer_w_px: r - l,
            }),
        }
    }

    // -------------------------------------------------------------- popup menus (called after close_flyout)

    fn finish_popup(&mut self, result: MenuResult) -> Result<Option<usize>, Option<BarAct>> {
        self.open = None;
        self.hover = None;
        self.dirty = true;
        self.render();
        crate::ensure_no_activate(self.hwnd);
        match result {
            MenuResult::Chosen(row) => Ok(Some(row)),
            MenuResult::BarClick(bx) => {
                let mid_y = (H * 0.5 * self.dpi).round() as i32;
                Err(self.slot_at_xy(bx, mid_y).and_then(|next| self.click(next)))
            }
            MenuResult::Dismissed => Ok(None),
        }
    }

    /// Context menu for a running-app icon (right-click, `DSG4-M02` + `rnd4_sa2` §5.3).
    pub fn show_window_menu(&mut self, hwnd: HWND, x_px: i32) -> Option<BarAct> {
        if hwnd.0.is_null() || !unsafe { IsWindow(hwnd) }.as_bool() {
            return None;
        }
        let hv = hwnd.0 as isize;
        let entry = self.running.iter().find(|e| e.hwnd == hv)?.clone();
        let group_wins: Vec<HWND> = self
            .running
            .iter()
            .filter(|e| e.group_key == entry.group_key)
            .map(|e| HWND(e.hwnd as *mut _))
            .collect();
        let is_min = unsafe { IsIconic(hwnd) }.as_bool();
        let is_max = unsafe { IsZoomed(hwnd) }.as_bool();

        enum Act {
            Restore,
            Minimize,
            ToggleMax,
            NewWindow(String),
            Pin(String, bool),
            Explorer(String),
            CloseOne,
            HideToTray,
            QuitGroup,
        }
        let mut entries = Vec::new();
        let mut acts: Vec<Option<Act>> = Vec::new();
        let mut add = |e: Entry, a: Option<Act>| {
            entries.push(e);
            acts.push(a);
        };

        let header = truncate_title(
            if entry.title.is_empty() { &entry.app_name } else { &entry.title },
            MAX_TITLE_CHARS,
        );
        if !header.is_empty() {
            add(Entry::named(header).enabled(false), None);
            add(Entry::Sep, None);
        }
        if is_min {
            add(Entry::item("Restore"), Some(Act::Restore));
        } else {
            add(Entry::item("Minimize"), Some(Act::Minimize));
        }
        add(Entry::item(if is_max { "Restore" } else { "Maximize" }), Some(Act::ToggleMax));
        add(Entry::Sep, None);
        if let Some(launch) = entry.launch_target.clone() {
            add(Entry::item("New Window"), Some(Act::NewWindow(launch.clone())));
            if entry.is_pinned {
                add(Entry::item("Remove from Dock"), Some(Act::Pin(launch, false)));
            } else {
                add(Entry::item("Keep in Dock"), Some(Act::Pin(launch, true)));
            }
        }
        // Avoid synchronous UI-thread `Path::exists()` (`F-R1-16`): validate syntactically here; reveal handles missing paths safely.
        if let Some(exe) = entry.exe.clone().filter(|p| !p.trim().is_empty() && !crate::winrust_adapter::is_unc_path(p)) {
            add(Entry::item("Show in Explorer"), Some(Act::Explorer(exe)));
        }
        add(Entry::Sep, None);
        let hwnds: Vec<isize> = group_wins.iter().map(|h| h.0 as isize).collect();
        if self.tray && !unsafe { IsIconic(hwnd) }.as_bool() && crate::tray_apps::supports_hide(&hwnds) {
            add(Entry::item("Hide in Tray"), Some(Act::HideToTray));
        }
        add(Entry::item("Close Window").gesture("Alt+F4"), Some(Act::CloseOne));
        if group_wins.len() >= 2 {
            let label = crate::i18n::fill("Quit {}", &entry.app_name);
            add(Entry::item(label), Some(Act::QuitGroup));
        }

        let res = menu::bar_popup(self.hwnd, &entries, x_px, self.px(H) + 1, self.dpi);
        let row = match self.finish_popup(res) {
            Ok(Some(r)) => r,
            Ok(None) => return None,
            Err(next) => return next,
        };
        match acts.get_mut(row).and_then(Option::take)? {
            Act::Restore => Some(BarAct::Restore { front: hwnd, minimized: vec![hwnd] }),
            Act::Minimize => Some(BarAct::Minimize { fg: hwnd, wins: vec![hwnd] }),
            Act::ToggleMax => {
                let cmd = if is_max { SC_RESTORE } else { SC_MAXIMIZE };
                unsafe {
                    let _ = PostMessageW(hwnd, WM_SYSCOMMAND, WPARAM(cmd as usize), LPARAM(0));
                }
                None
            }
            Act::NewWindow(t) => Some(BarAct::LaunchNewWindow(t)),
            Act::Pin(launch, pin) => Some(BarAct::PinToggle { launch, pin }),
            Act::Explorer(exe) => Some(BarAct::ShowInExplorer(exe)),
            Act::CloseOne => Some(BarAct::CloseWindows(vec![hwnd])),
            Act::HideToTray => {
                let hwnds: Vec<isize> = group_wins.iter().map(|h| h.0 as isize).collect();
                crate::tray_apps::hide_app(
                    &entry.group_key,
                    &entry.app_name,
                    &entry.title,
                    entry.pid,
                    &hwnds,
                );
                None
            }
            Act::QuitGroup => Some(BarAct::CloseWindows(group_wins)),
        }
    }

    /// Popup listing windows overflowing past the left-zone running strip (`+N`, `DSG4-M02`).
    pub fn show_overflow_menu(&mut self, x_px: i32) -> Option<BarAct> {
        let vis = self.last_layout.visible_apps;
        if vis >= self.running.len() {
            return None;
        }
        let hidden: Vec<(HWND, String, bool)> = self.running[vis..]
            .iter()
            .map(|e| {
                let raw = if e.title.is_empty() { &e.app_name } else { &e.title };
                (HWND(e.hwnd as *mut _), truncate_title(raw, MAX_TITLE_CHARS), e.is_foreground)
            })
            .collect();
        let entries: Vec<Entry> = hidden
            .iter()
            .map(|(_, label, fg)| Entry::named(label.clone()).checked(*fg))
            .collect();
        let res = menu::bar_popup(self.hwnd, &entries, x_px, self.px(H) + 1, self.dpi);
        let row = match self.finish_popup(res) {
            Ok(Some(r)) => r,
            Ok(None) => return None,
            Err(next) => return next,
        };
        let (h, _, _) = hidden.get(row)?;
        if !unsafe { IsWindow(*h) }.as_bool() {
            return None;
        }
        if unsafe { IsIconic(*h) }.as_bool() {
            Some(BarAct::Restore { front: *h, minimized: vec![*h] })
        } else {
            Some(BarAct::ActivateWindow(*h))
        }
    }

    /// Context menu on empty top-bar area (exact 7 entries per `DSG4-M07` / `ADR-09`).
    pub fn show_bar_context_menu(&mut self, x_px: i32) -> Option<BarAct> {
        let entries = [
            Entry::item("MacDock Settings…"),
            Entry::item("System Settings…"),
            Entry::Sep,
            Entry::item("Force Quit…").gesture("Ctrl+Shift+Esc"),
            Entry::item("Automatically Hide Dock").checked(self.auto_hide_dock),
            Entry::Sep,
            Entry::item("Quit MacDock"),
        ];
        let res = menu::bar_popup(self.hwnd, &entries, x_px, self.px(H) + 1, self.dpi);
        let row = match self.finish_popup(res) {
            Ok(Some(r)) => r,
            Ok(None) => return None,
            Err(next) => return next,
        };
        match row {
            0 => Some(BarAct::OpenSettings),
            1 => {
                crate::winrust_adapter::open_settings("ms-settings:");
                None
            }
            3 => {
                let _ = crate::winrust_adapter::launch_system32_deelevated("taskmgr.exe");
                None
            }
            4 => Some(BarAct::ToggleAutoHide),
            6 => Some(BarAct::Quit),
            _ => None,
        }
    }

    // -------------------------------------------------------------- layout and 4-layer drawing

    fn overflow_font(&self) -> Font {
        Font { face: gfx::ui_face(), px: (11.5 * self.dpi).round() as i32, weight: 600 }
    }

    fn island_outer_w_dip(&self) -> f64 {
        let (time_s, date_s) = split_clock_text(&self.clock);
        let dpi = self.dpi as f32;
        let tw = gfx::measure(
            time_s,
            Font { face: gfx::ui_face(), px: (ISLAND_TIME_PX * dpi).round().max(1.0) as i32, weight: 600 },
        )
        .0 as f32
            / dpi;
        let dw = date_s.map_or(0.0, |d| {
            gfx::measure(
                d,
                Font { face: gfx::ui_face(), px: (ISLAND_DATE_PX * dpi).round().max(1.0) as i32, weight: 400 },
            )
            .0 as f32
                / dpi
        });
        let has_ind = self.island_summary.has_indicator();
        let fit = island_layout::compute_idle_fit(tw, dw, has_ind);
        island_layout::compute_collapsed_outer_w(
            tw * fit.scale,
            if fit.show_date { dw * fit.scale } else { 0.0 },
            has_ind,
        ) as f64
    }

    fn layout(&mut self) {
        let clock_w = self.island_outer_w_dip();
        let right_items = [Item::Cc, Item::Power];
        let right_widths = [CC_SLOT_W, POWER_SLOT_W];

        let ov_font = self.overflow_font();
        let dpi = self.dpi;
        let solved = topbar_layout::compute_topbar_layout(
            self.screen_w,
            clock_w,
            &right_widths,
            self.running.len(),
            |n| {
                let label = format!("+{n}");
                (gfx::smooth_text_width(&label, ov_font) / dpi + 12.0).max(OVERFLOW_MIN_W)
            },
        );
        self.slots = solved
            .slots
            .iter()
            .map(|s| {
                let item = match s.item {
                    TopBarLayoutItem::Running(i) => Item::RunningApp(i),
                    TopBarLayoutItem::Overflow(n) => Item::Overflow(n),
                    TopBarLayoutItem::Clock => Item::Island,
                    TopBarLayoutItem::Right(k) => right_items[k],
                };
                Slot { item, x: s.x, w: s.w }
            })
            .collect();
        self.last_layout = solved;
        if self.hover.is_some_and(|i| i >= self.slots.len()) {
            self.hover = None;
        }
        if self.open.is_some_and(|i| i >= self.slots.len()) {
            self.open = None;
        }
    }

    pub fn render(&mut self) {
        if !self.dirty || self.hidden {
            return;
        }
        self.dirty = false;
        self.layout();
        let (w, h) = (self.px(self.screen_w).max(1) as u32, self.px(H).max(1) as u32);
        if self.surface.as_ref().is_none_or(|s| s.w != w || s.h != h) {
            self.surface = Surface::new(w, h);
        }
        let dpi = self.dpi as f32;
        let mode = crate::island::resolve_visual_mode();
        self.island_mode = mode;
        let is_hc_dark = matches!(mode, IslandVisualMode::HighContrastDark);
        let is_hc_light = matches!(mode, IslandVisualMode::HighContrastLight);
        let is_hc = is_hc_dark || is_hc_light;
        let text_dark_left = if is_hc_dark {
            false
        } else if is_hc_light {
            true
        } else if self.light_mode {
            true
        } else if self.solid_mix >= 0.5 {
            !self.solid_dark
        } else {
            self.dark_text_left
        };
        let text_dark_right = if is_hc_dark {
            false
        } else if is_hc_light {
            true
        } else if self.light_mode {
            true
        } else if self.solid_mix >= 0.5 {
            !self.solid_dark
        } else {
            self.dark_text_right
        };

        // Layer 0 (pm): alpha=1 hit-testable WS_EX_LAYERED sentinel (receives mouse hit-testing,
        // not click-through) + solid_mix fill (only when maximized solid mode active) + Liquid Glass
        // per-zone capsules (strip stays 100% transparent when solid_mix < 0.5) + slot pills.
        let mut pm = Pixmap::new(w, h).unwrap();
        pm.fill(Color::from_rgba8(0, 0, 0, 1));
        // Keep top bar strip completely transparent (hit-testable alpha=1 sentinel only) unless High Contrast is active.
        if self.solid_mix > 0.0 && is_hc {
            let a = (self.solid_mix * 255.0).round().max(1.0) as u8;
            let col = if is_hc_dark {
                bgra(vt::COLOR_HC_DARK_BG, a)
            } else {
                bgra(vt::COLOR_HC_LIGHT_BG, a)
            };
            pm.fill(col);
            let hl_h = vt::hairline_px(dpi);
            if let Some(r) = Rect::from_xywh(0.0, (h as f32 - hl_h).max(0.0), w as f32, hl_h) {
                let mut hp = Paint::default();
                hp.set_color(if is_hc_dark {
                    bgra(vt::COLOR_HC_DARK_BORDER, 0xFF)
                } else {
                    bgra(vt::COLOR_HC_LIGHT_BORDER, 0xFF)
                });
                pm.fill_rect(r, &hp, Transform::identity(), None);
            }
        }

        // Only draw capsule chrome in High Contrast mode; otherwise keep top bar icons floating with zero background.
        if is_hc && self.solid_mix < 0.5 {
            if let Some((cx, cy, cw, ch)) = topbar_layout::left_capsule_rect_dip(&self.last_layout) {
                draw_menubar_capsule(&mut pm, cx as f32, cy as f32, cw as f32, ch as f32, dpi, text_dark_left, mode);
            }
            if let Some((cx, cy, cw, ch)) = topbar_layout::right_capsule_rect_dip(&self.last_layout) {
                draw_menubar_capsule(&mut pm, cx as f32, cy as f32, cw as f32, ch as f32, dpi, text_dark_right, mode);
            }
        }

        // Slot pills + Layer 1 monochrome chrome (tiny-skia vectors for min3 & fallback U+E737; +N text).
        // Zero halo / silhouette border around icons and glyphs ("tanpa pinggiran").
        let mid = H as f32 * 0.5 * dpi;
        let use_halo = false;
        let left_ink_rgba = if is_hc_dark {
            vt::COLOR_HC_DARK_FG
        } else if is_hc_light {
            vt::COLOR_HC_LIGHT_FG
        } else if text_dark_left {
            vt::COLOR_INK_DARK_PRIMARY
        } else {
            vt::COLOR_INK_LIGHT_PRIMARY
        };
        let right_ink_rgba = if is_hc_dark {
            vt::COLOR_HC_DARK_FG
        } else if is_hc_light {
            vt::COLOR_HC_LIGHT_FG
        } else if text_dark_right {
            vt::COLOR_INK_DARK_PRIMARY
        } else {
            vt::COLOR_INK_LIGHT_PRIMARY
        };
        let left_halo: Option<Color> = None;
        let right_halo: Option<Color> = None;

        let mut overflow_layer: Option<Pixmap> = None;
        for (i, s) in self.slots.iter().enumerate() {
            let is_open = self.open == Some(i);
            let is_hover = self.hover == Some(i);
            let entry = match s.item {
                Item::RunningApp(idx) => self.running.get(idx),
                _ => None,
            };
            let is_left_slot = matches!(s.item, Item::RunningApp(_) | Item::Overflow(_));
            let zone_dark = if is_left_slot { text_dark_left } else { text_dark_right };

            // Draw slot pill (background + optional solid/dashed border) on Layer 0.
            if !matches!(s.item, Item::Island) {
                let mut fill_col: Option<Color> = None;
                let mut stroke_spec: Option<(Color, f32, bool)> = None; // (color, width_dip, dashed)
                match s.item {
                    Item::RunningApp(_) => {
                        if let Some(e) = entry {
                            if is_hc {
                                let (hc_fg_fill, hc_fg_bd, hc_bd, hc_foc) = if is_hc_dark {
                                    (
                                        vt::COLOR_PILL_HC_DARK_FG_FILL,
                                        vt::COLOR_PILL_HC_DARK_FG_BORDER,
                                        vt::COLOR_HC_DARK_BORDER,
                                        vt::COLOR_HC_DARK_FOCUS,
                                    )
                                } else {
                                    (
                                        vt::COLOR_PILL_HC_LIGHT_FG_FILL,
                                        vt::COLOR_PILL_HC_LIGHT_FG_BORDER,
                                        vt::COLOR_HC_LIGHT_BORDER,
                                        vt::COLOR_HC_LIGHT_FOCUS,
                                    )
                                };
                                if is_open || e.is_foreground {
                                    fill_col = Some(vt::rgba8_to_bgra_color(hc_fg_fill));
                                    stroke_spec = Some((vt::rgba8_to_bgra_color(hc_fg_bd), 2.0, false));
                                } else if e.attention {
                                    stroke_spec = Some((vt::rgba8_to_bgra_color(hc_foc), 2.0, false));
                                } else if is_hover {
                                    stroke_spec = Some((vt::rgba8_to_bgra_color(hc_foc), vt::HC_BORDER_WIDTH_DIP, false));
                                } else if e.is_minimized {
                                    stroke_spec = Some((vt::rgba8_to_bgra_color(hc_bd), 1.0, true));
                                } else {
                                    stroke_spec = Some((vt::rgba8_to_bgra_color(hc_bd), 1.0, false));
                                }
                            } else if is_open || is_hover {
                                fill_col = Some(if zone_dark {
                                    Color::from_rgba8(0, 0, 0, if is_open { 0x20 } else { 0x18 })
                                } else {
                                    Color::from_rgba8(255, 255, 255, if is_open { 0x40 } else { 0x30 })
                                });
                            } else if e.attention {
                                fill_col = Some(bgra(vt::COLOR_TINT_ORANGE, if zone_dark { 0x24 } else { 0x29 }));
                            }
                            // Leave resting/foreground/minimized icons completely background- and border-free;
                            // the Ø3 DIP running dot underneath conveys state cleanly on the transparent top bar.
                        }
                    }
                    Item::Overflow(_) => {
                        if is_hc {
                            let (bg, bd) = if is_hc_dark {
                                (vt::COLOR_HC_DARK_BG, if is_hover || is_open { vt::COLOR_HC_DARK_FOCUS } else { vt::COLOR_HC_DARK_BORDER })
                            } else {
                                (vt::COLOR_HC_LIGHT_BG, if is_hover || is_open { vt::COLOR_HC_LIGHT_FOCUS } else { vt::COLOR_HC_LIGHT_BORDER })
                            };
                            fill_col = Some(vt::rgba8_to_bgra_color(bg));
                            stroke_spec = Some((vt::rgba8_to_bgra_color(bd), vt::HC_BORDER_WIDTH_DIP, false));
                        } else if is_open || is_hover {
                            fill_col = Some(if zone_dark {
                                Color::from_rgba8(0, 0, 0, if is_open { 0x20 } else { 0x18 })
                            } else {
                                Color::from_rgba8(255, 255, 255, if is_open { 0x40 } else { 0x30 })
                            });
                        }
                    }
                    Item::Chevron | Item::Cc | Item::Power => {
                        if is_hc {
                            if is_open || is_hover {
                                let bd = if is_hc_dark {
                                    if is_open { vt::COLOR_HC_DARK_BORDER } else { vt::COLOR_HC_DARK_FOCUS }
                                } else if is_open {
                                    vt::COLOR_HC_LIGHT_BORDER
                                } else {
                                    vt::COLOR_HC_LIGHT_FOCUS
                                };
                                stroke_spec = Some((vt::rgba8_to_bgra_color(bd), vt::HC_BORDER_WIDTH_DIP, false));
                            }
                        } else if is_open {
                            fill_col = Some(if zone_dark {
                                Color::from_rgba8(0, 0, 0, 0x20)
                            } else {
                                Color::from_rgba8(255, 255, 255, 0x40)
                            });
                        } else if is_hover {
                            fill_col = Some(if zone_dark {
                                Color::from_rgba8(0, 0, 0, 0x18)
                            } else {
                                Color::from_rgba8(255, 255, 255, 0x30)
                            });
                        }
                    }
                    Item::Island => {}
                }

                if let Some(col) = fill_col {
                    if let Some(p) = gfx::rrect(
                        s.x as f32 * dpi,
                        3.0 * dpi,
                        s.w as f32 * dpi,
                        (H as f32 - 6.0) * dpi,
                        5.0 * dpi,
                    ) {
                        let mut paint = Paint::default();
                        paint.set_color(col);
                        paint.anti_alias = true;
                        pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
                    }
                }
                if let Some((scol, sw_dip, dashed)) = stroke_spec {
                    let inset = (sw_dip * 0.5) * dpi;
                    if let Some(p) = gfx::rrect(
                        s.x as f32 * dpi + inset,
                        3.0 * dpi + inset,
                        (s.w as f32 * dpi - 2.0 * inset).max(1.0),
                        ((H as f32 - 6.0) * dpi - 2.0 * inset).max(1.0),
                        (5.0 * dpi - inset).max(0.5),
                    ) {
                        let mut paint = Paint::default();
                        paint.set_color(scol);
                        paint.anti_alias = true;
                        let dash = if dashed {
                            StrokeDash::new(
                                vec![
                                    vt::MENUBAR_PILL_MINIMIZED_DASH_DIP[0] * dpi,
                                    vt::MENUBAR_PILL_MINIMIZED_DASH_DIP[1] * dpi,
                                ],
                                0.0,
                            )
                        } else {
                            None
                        };
                        let st = Stroke { width: sw_dip * dpi, dash, ..Default::default() };
                        pm.stroke_path(&p, &paint, &st, Transform::identity(), None);
                    }
                }
            }

            // Layer 1: pure tiny-skia vector min3 + fallback U+E737; +N rendered on overflow_layer.
            match s.item {
                Item::RunningApp(_) => {
                    if let Some(e) = entry {
                        if e.icon.is_none() {
                            let alpha = if e.is_minimized { vt::MENUBAR_APP_MINIMIZED_ALPHA } else { 0xFF };
                            let ink = vt::rgba8_to_bgra_color_alpha(left_ink_rgba, alpha);
                            let ox = s.x as f32 + (s.w as f32 - vt::MENUBAR_VECTOR_GRID_DIP) * 0.5;
                            vt::draw_topbar_vector_fallback_window(&mut pm, ox, 6.0, dpi, ink, left_halo);
                        }
                    }
                }
                Item::Overflow(n) => {
                    if overflow_layer.is_none() {
                        overflow_layer = Pixmap::new(w, h);
                    }
                    if let Some(layer) = overflow_layer.as_mut() {
                        let label = format!("+{n}");
                        self.draw_text_centered(layer, &label, self.overflow_font(), s.x, s.w, mid);
                    }
                }
                Item::Island => {
                    // Rendered on Layer 3 completely outside left/right luminance passes.
                }
                Item::Chevron => {
                    let ox = s.x as f32 + (s.w as f32 - vt::MENUBAR_VECTOR_GRID_DIP) * 0.5;
                    vt::draw_topbar_vector_chevron(&mut pm, ox, 7.0, dpi, vt::rgba8_to_bgra_color(right_ink_rgba), right_halo);
                }
                Item::Cc => {
                    let ox = s.x as f32 + (s.w as f32 - vt::MENUBAR_VECTOR_GRID_DIP) * 0.5;
                    vt::draw_topbar_vector_cc(&mut pm, ox, 7.0, dpi, vt::rgba8_to_bgra_color(right_ink_rgba), right_halo);
                }
                Item::Power => {
                    let ox = s.x as f32 + (s.w as f32 - vt::MENUBAR_VECTOR_GRID_DIP) * 0.5;
                    vt::draw_topbar_vector_power(&mut pm, ox, 7.0, dpi, vt::rgba8_to_bgra_color(right_ink_rgba), right_halo);
                }
            }
        }

        // Composite `+N` overflow text with exact left-zone ink (`#1C1C1EFF` / `#F5F5F7FF` / HC) + 1.0 DIP halo.
        if let Some(mut ov) = overflow_layer {
            if use_halo {
                let halo_rgba = if text_dark_left {
                    vt::COLOR_MENUBAR_HALO_DARK_INK
                } else {
                    vt::COLOR_MENUBAR_HALO_LIGHT_INK
                };
                if let Some(mut halo_pm) = tint_alpha_mask(&ov, halo_rgba) {
                    gfx::blur(&mut halo_pm, vt::MENUBAR_HALO_RADIUS_DIP * dpi);
                    pm.draw_pixmap(0, 0, halo_pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                }
            }
            recolor_monochrome_pixmap(&mut ov, left_ink_rgba);
            pm.draw_pixmap(0, 0, ov.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }

        // Layer 2 (icons): full-color raw BGRA app icons — completely outside ink tinting — with
        // 1.0 DIP silhouette separation rim (`#1C1C1EB3` light zone / `#00000059` dark zone, `M-D2`).
        let mut icons = Pixmap::new(w, h).unwrap();
        let mut has_icons = false;
        let icon_px = (APP_ICON * self.dpi) as f32;
        for s in &self.slots {
            let Item::RunningApp(idx) = s.item else { continue };
            let Some(entry) = self.running.get(idx) else { continue };
            let Some(ic) = &entry.icon else { continue };
            has_icons = true;
            let scale = icon_px / ic.width().max(ic.height()).max(1) as f32;
            let dw = ic.width() as f32 * scale;
            let dh = ic.height() as f32 * scale;
            let ix = (s.x + (APP_SLOT_W - APP_ICON) * 0.5) as f32 * dpi + (icon_px - dw) * 0.5;
            let iy = 5.0 * dpi + (icon_px - dh) * 0.5;
            let opacity = if entry.is_minimized { vt::MENUBAR_APP_MINIMIZED_OPACITY } else { 1.0 };
            let pp = PixmapPaint { opacity, quality: FilterQuality::Bilinear, ..Default::default() };
            let tf = Transform::from_scale(scale, scale).post_translate(ix, iy);
            icons.draw_pixmap(0, 0, ic.as_ref().as_ref(), &pp, tf, None);
        }
        if has_icons {
            pm.draw_pixmap(0, 0, icons.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }

        // Running dots (Ø3.0 DIP at cy = 27.0 DIP) + 1.0 DIP halo drawn STRICTLY AFTER capsule border,
        // pills, Layer 1, and Layer 2 (`ADV-02` Z-order contract), plus low-battery dot on `Cc`.
        let low_battery = self.battery.is_some_and(|(pct, on_ac, _)| pct <= 20 && !on_ac);
        for s in &self.slots {
            match s.item {
                Item::RunningApp(idx) => {
                    let Some(entry) = self.running.get(idx) else { continue };
                    let dot_rgba = if is_hc_dark {
                        vt::COLOR_HC_DARK_FOCUS
                    } else if is_hc_light {
                        vt::COLOR_HC_LIGHT_FOCUS
                    } else if entry.attention {
                        if text_dark_left {
                            vt::COLOR_DOT_ATTENTION_LIGHT_AA
                        } else {
                            vt::COLOR_DOT_ATTENTION_DARK_AA
                        }
                    } else if entry.is_foreground {
                        if text_dark_left {
                            vt::COLOR_DOT_FOCUSED_LIGHT_AA
                        } else {
                            vt::COLOR_DOT_FOCUSED_DARK_AA
                        }
                    } else if entry.is_minimized {
                        if text_dark_left {
                            vt::COLOR_DOT_LIGHT_MINIMIZED_V31
                        } else {
                            vt::COLOR_DOT_DARK_MINIMIZED_V31
                        }
                    } else if text_dark_left {
                        vt::COLOR_DOT_LIGHT_IDLE
                    } else {
                        vt::COLOR_DOT_DARK_IDLE
                    };
                    let cx = (s.x + s.w * 0.5) as f32 * dpi;
                    let cy = vt::MENUBAR_RUNNING_DOT_CY_DIP * dpi;
                    if let Some(hc) = left_halo {
                        if let Some(halo_circle) = PathBuilder::from_circle(cx, cy, (1.5 + 0.8) * dpi) {
                            let mut hp = Paint::default();
                            hp.set_color(hc);
                            hp.anti_alias = true;
                            pm.fill_path(&halo_circle, &hp, FillRule::Winding, Transform::identity(), None);
                        }
                    }
                    if let Some(c) = PathBuilder::from_circle(cx, cy, 1.5 * dpi) {
                        let mut paint = Paint::default();
                        paint.set_color(vt::rgba8_to_bgra_color(dot_rgba));
                        paint.anti_alias = true;
                        pm.fill_path(&c, &paint, FillRule::Winding, Transform::identity(), None);
                    }
                }
                Item::Cc if low_battery => {
                    let dx = (s.x as f32 + 27.0) * dpi;
                    let dy = 6.0 * dpi;
                    let halo_col = if is_hc_dark {
                        vt::rgba8_to_bgra_color(vt::COLOR_HC_DARK_BG)
                    } else if is_hc_light {
                        vt::rgba8_to_bgra_color(vt::COLOR_HC_LIGHT_BG)
                    } else if text_dark_right {
                        bgra(vt::COLOR_MENUBAR_SOLID_LIGHT, 0xFF)
                    } else {
                        bgra(vt::COLOR_MENUBAR_SOLID_DARK, 0xFF)
                    };
                    let dot_col = if is_hc_dark {
                        vt::rgba8_to_bgra_color(vt::COLOR_HC_DARK_FOCUS)
                    } else if is_hc_light {
                        vt::rgba8_to_bgra_color(vt::COLOR_HC_LIGHT_FOCUS)
                    } else if text_dark_right {
                        bgra(vt::COLOR_BAT_LOW_DOT_LIGHT, 0xFF)
                    } else {
                        bgra(vt::COLOR_BAT_LOW_DOT_DARK, 0xFF)
                    };
                    if is_hc {
                        if let Some(halo) = PathBuilder::from_circle(dx, dy, 3.5 * dpi) {
                            let mut hp = Paint::default();
                            hp.set_color(halo_col);
                            hp.anti_alias = true;
                            pm.fill_path(&halo, &hp, FillRule::Winding, Transform::identity(), None);
                        }
                    }
                    if let Some(dot) = PathBuilder::from_circle(dx, dy, 2.5 * dpi) {
                        let mut dp = Paint::default();
                        dp.set_color(dot_col);
                        dp.anti_alias = true;
                        pm.fill_path(&dot, &dp, FillRule::Winding, Transform::identity(), None);
                    }
                }
                _ => {}
            }
        }

        // Layer 3: Dynamic Island collapsed notch — completely outside left/right luminance passes.
        if !self.island_overlay_active {
            if let Some((idx, slot)) = self
                .slots
                .iter()
                .enumerate()
                .find(|(_, s)| s.item == Item::Island)
            {
                let is_hover = self.hover == Some(idx);
                let x0_px = slot.x as f32 * dpi;
                let outer_w_px = slot.w as f32 * dpi;
                let sh_px = island_layout::SHOULDER_DIP * dpi;
                let bw_px = (outer_w_px - 2.0 * sh_px).max(1.0);
                let h_px = H as f32 * dpi;
                let r_px = island_layout::COLLAPSED_R_DIP * dpi;
                if mode.is_high_contrast() {
                    let (fill_rgba, rim_rgba, rim_w_px) = match mode {
                        IslandVisualMode::HighContrastDark => (
                            vt::COLOR_HC_DARK_BG,
                            if is_hover { vt::COLOR_HC_DARK_FOCUS } else { vt::COLOR_HC_DARK_BORDER },
                            (vt::HC_BORDER_WIDTH_DIP * dpi).max(1.0),
                        ),
                        _ => (
                            vt::COLOR_HC_LIGHT_BG,
                            if is_hover { vt::COLOR_HC_LIGHT_FOCUS } else { vt::COLOR_HC_LIGHT_BORDER },
                            (vt::HC_BORDER_WIDTH_DIP * dpi).max(1.0),
                        ),
                    };
                    if let Some(path) =
                        island_layout::build_notch_path(x0_px, 0.0, bw_px, h_px, r_px, sh_px)
                    {
                        let mut fp = Paint::default();
                        fp.set_color(bgra(fill_rgba, fill_rgba[3]));
                        fp.anti_alias = true;
                        fp.blend_mode = if self.solid_mix == 0.0 {
                            BlendMode::Source
                        } else {
                            BlendMode::SourceOver
                        };
                        pm.fill_path(&path, &fp, FillRule::Winding, Transform::identity(), None);
                    }
                    if let Some(rim) = island_layout::build_notch_rim_inset_path(
                        x0_px,
                        0.0,
                        bw_px,
                        h_px,
                        r_px,
                        sh_px,
                        rim_w_px * 0.5,
                    ) {
                        let mut rp = Paint::default();
                        rp.set_color(bgra(rim_rgba, rim_rgba[3]));
                        rp.anti_alias = true;
                        pm.stroke_path(
                            &rim,
                            &rp,
                            &Stroke { width: rim_w_px, ..Default::default() },
                            Transform::identity(),
                            None,
                        );
                    }
                } else {
                    if let Some(path) =
                        island_layout::build_notch_path(x0_px, 0.0, bw_px, h_px, r_px, sh_px)
                    {
                        crate::island::paint_glossy_doff_fill(
                            &mut pm,
                            &path,
                            x0_px,
                            outer_w_px,
                            h_px,
                            dpi,
                            is_hover,
                            self.solid_mix,
                            self.solid_mix == 0.0,
                        );
                    }
                    crate::island::paint_glossy_doff_rim(
                        &mut pm,
                        x0_px,
                        bw_px,
                        h_px,
                        r_px,
                        sh_px,
                        vt::hairline_px(dpi),
                        is_hover,
                    );
                }
                draw_collapsed_clock_and_dots(
                    &mut pm,
                    slot.x,
                    slot.w,
                    self.dpi,
                    &self.clock,
                    self.island_summary,
                    mode,
                );
            }
        }

        // Blit composed frame to the layered surface and present.
        if let Some(sf) = self.surface.as_mut() {
            let copy = PixmapPaint { blend_mode: tiny_skia::BlendMode::Source, ..Default::default() };
            sf.pixmap().draw_pixmap(0, 0, pm.as_ref(), &copy, Transform::identity(), None);
            sf.present(self.hwnd, 0, 0);
        }
    }

    fn load_frost(&mut self) {
        if self.slots.is_empty() {
            self.layout();
        }
        let fw = 128u32;
        let fh = (fw as f64 * self.screen_h / self.screen_w).round().max(1.0) as u32;
        if let Some(fr) = gfx::wallpaper(fw, fh) {
            let rows = ((fh as f64 * H / self.screen_h).ceil() as usize + 1).clamp(1, fh as usize);
            let sw = self.screen_w.max(1.0);
            let left_end = (((self.last_layout.left_max_x + vt::MENUBAR_CAPSULE_PAD_X_DIP as f64) / sw)
                * fw as f64)
                .ceil()
                .clamp(1.0, fw as f64) as usize;
            let right_start = (((self.last_layout.right_min_x - vt::MENUBAR_CAPSULE_PAD_X_DIP as f64).max(0.0) / sw)
                * fw as f64)
                .floor()
                .clamp(0.0, (fw - 1) as f64) as usize;
            let prev_left = self.dark_text_initialized.then_some(self.dark_text_left);
            let prev_right = self.dark_text_initialized.then_some(self.dark_text_right);
            let l_left = vt::wcag_sample_bgra_zone_luma(fr.data(), fw as usize, fh as usize, 0, left_end, 0, rows)
                .unwrap_or(0.0);
            let l_right = vt::wcag_sample_bgra_zone_luma(
                fr.data(),
                fw as usize,
                fh as usize,
                right_start,
                fw as usize,
                0,
                rows,
            )
            .unwrap_or(l_left);
            self.dark_text_left = vt::wcag_zone_dark_text_hysteresis(l_left, prev_left);
            self.dark_text_right = vt::wcag_zone_dark_text_hysteresis(l_right, prev_right);
            self.dark_text_initialized = true;
        } else {
            let fallback_dark_text = !crate::sysctl::system_dark();
            self.dark_text_left = fallback_dark_text;
            self.dark_text_right = fallback_dark_text;
            self.dark_text_initialized = true;
        }
        self.dirty = true;
    }

    fn draw_text_centered(
        &self,
        pm: &mut Pixmap,
        s: &str,
        f: Font,
        slot_x: f64,
        slot_w: f64,
        mid: f32,
    ) {
        if let Some(t) = gfx::smooth_text(s, f) {
            let x = ((slot_x + slot_w * 0.5) * self.dpi - t.width() as f64 * 0.5).round() as i32;
            let y = (mid - t.height() as f32 * 0.5).round() as i32;
            pm.draw_pixmap(x, y, t.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
    }
}

// ------------------------------------------------------------------ glyphs (pixels)

fn white(a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(255, 255, 255, a);
    p.anti_alias = true;
    p
}

unsafe fn covers_bar(bar_px: i32) -> bool {
    let fg = GetForegroundWindow();
    if fg.0.is_null()
        || shell::window_pid(fg) == std::process::id()
        || !IsWindowVisible(fg).as_bool()
        || IsIconic(fg).as_bool()
    {
        return false;
    }
    if GetWindowLongPtrW(fg, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize != 0 {
        return false;
    }
    let mut cls = [0u16; 64];
    let n = GetClassNameW(fg, &mut cls) as usize;
    let cls = String::from_utf16_lossy(&cls[..n]);
    if ["Progman", "WorkerW", "Shell_TrayWnd"].contains(&cls.as_str()) {
        return false;
    }
    let primary = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
    if MonitorFromWindow(fg, MONITOR_DEFAULTTONULL) != primary {
        return false;
    }
    let mut mi =
        MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(primary, &mut mi).as_bool() {
        return false;
    }
    let mut r = RECT::default();
    if GetWindowRect(fg, &mut r).is_err() {
        return false;
    }
    let m = mi.rcMonitor;
    const SLACK: i32 = 16;
    r.left <= m.left + SLACK
        && r.right >= m.right - SLACK
        && r.top <= m.top + bar_px + 2
        && r.bottom > m.top + bar_px
}

/// Draws a Liquid Glass top-bar capsule (`M-D1` / `M-D2`, `CEO-DIR-2026-12-17-TRANSPARENT`)
/// with 1.0 DIP border, top specular highlight, bottom bevel, and full High Contrast support.
fn draw_menubar_capsule(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    dpi: f32,
    text_dark: bool,
    mode: IslandVisualMode,
) {
    let is_hc_dark = matches!(mode, IslandVisualMode::HighContrastDark);
    let is_hc_light = matches!(mode, IslandVisualMode::HighContrastLight);
    let (fill_rgba, border_rgba, border_w_dip) = if is_hc_dark {
        (vt::COLOR_HC_DARK_BG, vt::COLOR_HC_DARK_BORDER, vt::HC_BORDER_WIDTH_DIP)
    } else if is_hc_light {
        (vt::COLOR_HC_LIGHT_BG, vt::COLOR_HC_LIGHT_BORDER, vt::HC_BORDER_WIDTH_DIP)
    } else if text_dark {
        (
            vt::COLOR_MENUBAR_CAPSULE_LIGHT,
            vt::COLOR_MENUBAR_CAPSULE_BORDER_LIGHT,
            vt::MENUBAR_CAPSULE_BORDER_W_DIP,
        )
    } else {
        (
            vt::COLOR_MENUBAR_CAPSULE_DARK,
            vt::COLOR_MENUBAR_CAPSULE_BORDER_DARK,
            vt::MENUBAR_CAPSULE_BORDER_W_DIP,
        )
    };
    let inset = border_w_dip * 0.5;
    if let Some(p) = gfx::rrect(
        (x + inset) * dpi,
        (y + inset) * dpi,
        (w - border_w_dip).max(1.0) * dpi,
        (h - border_w_dip).max(1.0) * dpi,
        vt::MENUBAR_CAPSULE_R_DIP * dpi,
    ) {
        let mut fp = Paint { anti_alias: true, ..Default::default() };
        fp.set_color(vt::rgba8_to_bgra_color(fill_rgba));
        pm.fill_path(&p, &fp, FillRule::Winding, Transform::identity(), None);

        let mut bp = Paint { anti_alias: true, ..Default::default() };
        bp.set_color(vt::rgba8_to_bgra_color(border_rgba));
        let st = Stroke { width: border_w_dip * dpi, ..Default::default() };
        pm.stroke_path(&p, &bp, &st, Transform::identity(), None);
    }
    if !is_hc_dark && !is_hc_light && w > 18.0 {
        let (spec_rgba, bevel_rgba) = if text_dark {
            (vt::COLOR_MENUBAR_CAPSULE_SPEC_LIGHT, vt::COLOR_MENUBAR_CAPSULE_BEVEL_LIGHT)
        } else {
            (vt::COLOR_MENUBAR_CAPSULE_SPEC_DARK, vt::COLOR_MENUBAR_CAPSULE_BEVEL_DARK)
        };
        let x0 = (x + 8.0) * dpi;
        let x1 = (x + w - 8.0) * dpi;
        let mut pb_top = PathBuilder::new();
        pb_top.move_to(x0, (y + 1.2) * dpi);
        pb_top.line_to(x1, (y + 1.2) * dpi);
        if let Some(path) = pb_top.finish() {
            let mut sp = Paint { anti_alias: true, ..Default::default() };
            sp.set_color(vt::rgba8_to_bgra_color(spec_rgba));
            let st = Stroke { width: 0.9 * dpi, line_cap: LineCap::Round, ..Default::default() };
            pm.stroke_path(&path, &sp, &st, Transform::identity(), None);
        }
        let mut pb_bot = PathBuilder::new();
        pb_bot.move_to(x0, (y + h - 1.2) * dpi);
        pb_bot.line_to(x1, (y + h - 1.2) * dpi);
        if let Some(path) = pb_bot.finish() {
            let mut bv = Paint { anti_alias: true, ..Default::default() };
            bv.set_color(vt::rgba8_to_bgra_color(bevel_rgba));
            let st = Stroke { width: 0.8 * dpi, line_cap: LineCap::Round, ..Default::default() };
            pm.stroke_path(&path, &bv, &st, Transform::identity(), None);
        }
    }
}

/// Tints an alpha-bearing pixmap into a uniform BGRA premultiplied mask color.
fn tint_alpha_mask(src: &Pixmap, rgba: [u8; 4]) -> Option<Pixmap> {
    let mut out = Pixmap::new(src.width(), src.height())?;
    let (b, g, r, ca) = (rgba[2] as u16, rgba[1] as u16, rgba[0] as u16, rgba[3] as u16);
    for (dst, px) in out.pixels_mut().iter_mut().zip(src.pixels().iter()) {
        let a = ((px.alpha() as u16 * ca + 127) / 255) as u8;
        if a > 0 {
            let bp = ((b * a as u16 + 127) / 255) as u8;
            let gp = ((g * a as u16 + 127) / 255) as u8;
            let rp = ((r * a as u16 + 127) / 255) as u8;
            if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(bp, gp, rp, a) {
                *dst = c;
            }
        }
    }
    Some(out)
}

/// Recolors monochrome white glyphs in `pm` in-place to BGRA premultiplied `rgba`.
fn recolor_monochrome_pixmap(pm: &mut Pixmap, rgba: [u8; 4]) {
    let (b, g, r, ca) = (rgba[2] as u16, rgba[1] as u16, rgba[0] as u16, rgba[3] as u16);
    for px in pm.pixels_mut() {
        let a = ((px.alpha() as u16 * ca + 127) / 255) as u8;
        if a == 0 {
            *px = tiny_skia::PremultipliedColorU8::TRANSPARENT;
        } else {
            let bp = ((b * a as u16 + 127) / 255) as u8;
            let gp = ((g * a as u16 + 127) / 255) as u8;
            let rp = ((r * a as u16 + 127) / 255) as u8;
            if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(bp, gp, rp, a) {
                *px = c;
            }
        }
    }
}

/// Builds a 1.0 DIP silhouette-hugging separation rim around Layer 2 running-app icons (`M-D2`).
fn build_dilated_icon_rim(icons: &Pixmap, max_x: usize, radius: i32, rgba: [u8; 4]) -> Option<Pixmap> {
    let (w, h) = (icons.width() as usize, icons.height() as usize);
    let scan_w = max_x.min(w);
    if scan_w == 0 || h == 0 || radius <= 0 {
        return None;
    }
    let mut out = Pixmap::new(icons.width(), icons.height())?;
    let src = icons.data();
    let dst = out.data_mut();
    let (b, g, r, ca) = (rgba[2] as u16, rgba[1] as u16, rgba[0] as u16, rgba[3] as u16);
    let rad_sq = radius * radius + 1;
    for y in 0..h as i32 {
        let y0 = (y - radius).max(0);
        let y1 = (y + radius).min(h as i32 - 1);
        for x in 0..scan_w as i32 {
            let x0 = (x - radius).max(0);
            let x1 = (x + radius).min(scan_w as i32 - 1);
            let mut max_a = 0u8;
            for ny in y0..=y1 {
                let dy = ny - y;
                let row = ny as usize * w;
                for nx in x0..=x1 {
                    let dx = nx - x;
                    if dx * dx + dy * dy <= rad_sq {
                        let a = src[(row + nx as usize) * 4 + 3];
                        if a > max_a {
                            max_a = a;
                            if max_a == 255 {
                                break;
                            }
                        }
                    }
                }
                if max_a == 255 {
                    break;
                }
            }
            if max_a > 0 {
                let a = ((max_a as u16 * ca + 127) / 255) as u8;
                let idx = (y as usize * w + x as usize) * 4;
                dst[idx] = ((b * a as u16 + 127) / 255) as u8;
                dst[idx + 1] = ((g * a as u16 + 127) / 255) as u8;
                dst[idx + 2] = ((r * a as u16 + 127) / 255) as u8;
                dst[idx + 3] = a;
            }
        }
    }
    Some(out)
}

/// Wi-Fi as a dot and two arcs (macOS style); missing bars dimmed.
pub fn draw_wifi(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, bars: u8, off: bool) {
    let (cx, cy) = (x + w / 2.0, y + h * 0.95);
    let width = (h * 0.14).max(1.2);
    let stroke = Stroke { width, line_cap: LineCap::Round, ..Default::default() };
    let s45 = std::f32::consts::FRAC_1_SQRT_2;
    for i in 1..=2u8 {
        let r = h * (0.08 + 0.40 * i as f32);
        let (x0, y0, x1) = (cx - r * s45, cy - r * s45, cx + r * s45);
        let k = 0.5523 * r;
        let mut pb = PathBuilder::new();
        pb.move_to(x0, y0);
        pb.cubic_to(x0 + k * s45, y0 - k * s45, x1 - k * s45, y0 - k * s45, x1, y0);
        let lit = !off && bars > i;
        if let Some(p) = pb.finish() {
            pm.stroke_path(&p, &white(if lit { 255 } else { 0x4D }), &stroke, Transform::identity(), None);
        }
    }
    let dot = (h * 0.12).max(1.2);
    if let Some(c) = PathBuilder::from_circle(cx, cy - dot, dot) {
        pm.fill_path(
            &c,
            &white(if !off && bars >= 1 { 255 } else { 0x4D }),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

#[cfg(test)]
const NET_BANG: f64 = 5.0;

/// A small "!" centred on x, top at y, h tall: connected, but no internet.
pub fn draw_bang(pm: &mut Pixmap, x: f32, y: f32, h: f32) {
    let width = (h * 0.16).max(1.4);
    let stroke = Stroke { width, line_cap: LineCap::Round, ..Default::default() };
    let mut pb = PathBuilder::new();
    pb.move_to(x, y + h * 0.12);
    pb.line_to(x, y + h * 0.58);
    if let Some(p) = pb.finish() {
        pm.stroke_path(&p, &white(255), &stroke, Transform::identity(), None);
    }
    if let Some(c) = PathBuilder::from_circle(x, y + h * 0.86, width * 0.62) {
        pm.fill_path(&c, &white(255), FillRule::Winding, Transform::identity(), None);
    }
}

/// Wi-Fi with nothing connected: the dimmed fan crossed out.
pub fn draw_wifi_slashed(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32) {
    draw_wifi(pm, x, y, w, h, 0, true);
    let width = (h * 0.14).max(1.2);
    let stroke = Stroke { width, line_cap: LineCap::Round, ..Default::default() };
    let (cx, s) = (x + w / 2.0, h * 0.5);
    let mut pb = PathBuilder::new();
    pb.move_to(cx - s, y + h * 0.02);
    pb.line_to(cx + s, y + h * 1.0);
    if let Some(p) = pb.finish() {
        pm.stroke_path(&p, &white(255), &stroke, Transform::identity(), None);
    }
}

/// macOS battery: outline, fill by charge, terminal nub, bolt while plugged in.
pub fn draw_battery(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, pct: u8, plugged: bool, charging: bool) {
    let nub_w = (w * 0.07).max(1.5);
    let body_w = w - nub_w - w * 0.03;
    let stroke = (h * 0.085).max(1.0);
    let r = h * 0.3;
    if let Some(p) = gfx::rrect(x + stroke / 2.0, y + stroke / 2.0, body_w - stroke, h - stroke, r) {
        pm.stroke_path(&p, &white(0x8C), &Stroke { width: stroke, ..Default::default() }, Transform::identity(), None);
    }
    let nub_h = h * 0.36;
    if let Some(p) = gfx::rrect(x + w - nub_w, y + (h - nub_h) / 2.0, nub_w, nub_h, nub_w / 2.0) {
        pm.fill_path(&p, &white(0x8C), FillRule::Winding, Transform::identity(), None);
    }
    let inset = stroke + (h * 0.09).max(1.0);
    let (iw, ih) = (body_w - 2.0 * inset, h - 2.0 * inset);
    let fill_w = (iw * pct as f32 / 100.0).max(if pct > 0 { ih * 0.5 } else { 0.0 });
    let (cr, cg, cb) = if charging {
        (0x34, 0xC7, 0x59)
    } else if pct <= 10 && !plugged {
        (0xFF, 0x45, 0x3A)
    } else if pct <= 20 && !plugged {
        (0xFF, 0x9F, 0x0A)
    } else {
        (255, 255, 255)
    };
    let ir = (r - inset + stroke / 2.0).max(0.5);
    if fill_w > 0.0 {
        if let Some(p) = gfx::rrect(x + inset, y + inset, fill_w, ih, ir) {
            let mut paint = Paint::default();
            paint.set_color_rgba8(cb, cg, cr, 255);
            paint.anti_alias = true;
            pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }
    if plugged {
        let (bh, bw) = (h * 0.86, h * 0.86 * 0.56);
        let (cx, cy) = (x + stroke / 2.0 + (body_w - stroke) / 2.0, y + h / 2.0);
        let mut pb = PathBuilder::new();
        pb.move_to(cx + bw * 0.12, cy - bh / 2.0);
        pb.line_to(cx - bw * 0.50, cy + bh * 0.08);
        pb.line_to(cx - bw * 0.02, cy + bh * 0.08);
        pb.line_to(cx - bw * 0.12, cy + bh / 2.0);
        pb.line_to(cx + bw * 0.50, cy - bh * 0.08);
        pb.line_to(cx + bw * 0.02, cy - bh * 0.08);
        pb.close();
        if let Some(p) = pb.finish() {
            let mut rim = Paint::default();
            rim.set_color_rgba8(0, 0, 0, 0xA0);
            rim.anti_alias = true;
            let s = Stroke {
                width: (h * 0.14).max(1.2),
                line_join: tiny_skia::LineJoin::Round,
                ..Default::default()
            };
            pm.stroke_path(&p, &rim, &s, Transform::identity(), None);
            pm.fill_path(&p, &white(255), FillRule::Winding, Transform::identity(), None);
        }
    }
}

#[cfg(test)]
mod net_icon_tests {
    use super::*;

    /// The network icon states side by side on a dark strip, to target/net_icons.png
    /// (cargo test net_icons_snapshot -- --ignored).
    #[test]
    #[ignore]
    fn net_icons_snapshot() {
        let s = 4.0f32;
        let (w, h) = ((5.0 * 30.0 * s) as u32, (24.0 * s) as u32);
        let mut pm = Pixmap::new(w, h).unwrap();
        pm.fill(Color::from_rgba8(40, 44, 52, 255));
        let (y, ih) = (6.0 * s, 12.5 * s);
        draw_wifi(&mut pm, 6.0 * s, y, 17.0 * s, ih, 3, false);
        draw_wifi(&mut pm, 36.0 * s, y, 17.0 * s, ih, 0, true);
        draw_bang(&mut pm, (36.0 + 17.0 + NET_BANG as f32 * 0.55) * s, y, ih);
        draw_wifi_slashed(&mut pm, 66.0 * s, y, 17.0 * s, ih);
        draw_wifi(&mut pm, 96.0 * s, y, 17.0 * s, ih, 1, false);
        let _ = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            )
        };
        let path = format!(r"{}/target/net_icons.png", env!("CARGO_MANIFEST_DIR"));
        assert!(crate::gfx::save_png(&path, w, h, pm.data()));
    }
}
