//! Embedded Wi-Fi pane and shared WinRT radio/adapter helpers for `ControlCenter` (`Page::Network`, `R4`).
//!
//! Every WinRT call runs on a panic-guarded COM MTA worker (`winrust_adapter::spawn_guarded`) and
//! posts `WM_FLY_DATA` on completion. Password buffers are overwritten across `0..capacity()` with
//! `winrust_adapter::zeroize_string` on submit, SSID change, `Esc`, back navigation, close, and `Drop`.

use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::HSTRING;
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Devices::WiFi::{
    WiFiAccessStatus, WiFiAdapter, WiFiAvailableNetwork, WiFiConnectionStatus, WiFiReconnectionKind,
};
use windows::Networking::Connectivity::NetworkAuthenticationType;
use windows::Security::Credentials::PasswordCredential;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::flyout::{rgba4, white, Cmd, Ui, ACCENT4, WM_FLY_DATA};
use crate::hang::{await_winrt_action, await_winrt_op, ComGuard, WinRtWaitErr};
use crate::i18n::t;
use crate::menubar::net;
use crate::net_model::{
    lock_unpoisoned, net_bars, AskCooldown, BusyGuard, LinkLevel, NetSnapshot, RadioHwState, RadioToggleResult,
};
use crate::visual_tokens::COLOR_ACCENT_BLUE_HOVER_HC;
use crate::winrust_adapter::{log_diagnostic, spawn_guarded, zeroize_string};

// Unified with `crate::visual_tokens` (`v3.1.0`)
const TIMEOUT_RADIO_MS: u32 = crate::visual_tokens::ISLAND_TIMEOUT_RADIO_MS;
const TIMEOUT_WIFI_SCAN_MS: u32 = crate::visual_tokens::ISLAND_TIMEOUT_WIFI_SCAN_MS;
const TIMEOUT_WIFI_CONN_MS: u32 = crate::visual_tokens::ISLAND_TIMEOUT_WIFI_CONN_MS;

static ADAPTER: Mutex<Option<WiFiAdapter>> = Mutex::new(None);
static ASKED: Mutex<AskCooldown> = Mutex::new(AskCooldown::new(Duration::from_secs(10)));

/// Clears any pending `RequestAccessAsync` denial cooldown (keeps `Allowed` sticky).
pub fn reset_access_cooldown() {
    lock_unpoisoned(&ASKED).reset();
}

/// Drops the cached `WiFiAdapter` handle after a scan/report failure (e.g. unplugged USB dongle).
pub fn invalidate_adapter() {
    *lock_unpoisoned(&ADAPTER) = None;
}

/// Blocking: returns the primary `WiFiAdapter` without holding mutexes across WinRT awaits.
pub fn adapter() -> Option<WiFiAdapter> {
    if let Some(existing) = lock_unpoisoned(&ADAPTER).clone() {
        return Some(existing);
    }
    let need_request = {
        let ask = lock_unpoisoned(&ASKED);
        if ask.is_allowed() {
            false
        } else if !ask.should_request(Instant::now()) {
            return None;
        } else {
            true
        }
    };
    if need_request {
        let granted = WiFiAdapter::RequestAccessAsync()
            .ok()
            .and_then(|o| await_winrt_op(&o, TIMEOUT_RADIO_MS).ok())
            .is_some_and(|s| s == WiFiAccessStatus::Allowed);
        let mut ask = lock_unpoisoned(&ASKED);
        if granted {
            ask.record_allowed();
        } else {
            ask.record_denied(Instant::now());
            return None;
        }
    }
    let found = WiFiAdapter::FindAllAdaptersAsync()
        .ok()
        .and_then(|o| await_winrt_op(&o, TIMEOUT_RADIO_MS).ok())
        .and_then(|v| v.GetAt(0).ok());
    *lock_unpoisoned(&ADAPTER) = found.clone();
    found
}

/// Blocking (bounded by `TIMEOUT_RADIO_MS`).
fn radio() -> Option<Radio> {
    let op = Radio::GetRadiosAsync().ok()?;
    await_winrt_op(&op, TIMEOUT_RADIO_MS)
        .ok()?
        .into_iter()
        .find(|r| r.Kind().ok() == Some(RadioKind::WiFi))
}

/// Blocking: classifies the primary Wi-Fi radio into [`RadioHwState`].
pub fn radio_state() -> RadioHwState {
    let Some(r) = radio() else {
        return RadioHwState::Absent;
    };
    match r.State().ok() {
        Some(RadioState::On) => RadioHwState::On,
        Some(RadioState::Off) => RadioHwState::Off,
        Some(RadioState::Disabled) => RadioHwState::DisabledBySystem,
        _ => RadioHwState::Unknown,
    }
}

/// `None` means Windows has no readable, switchable Wi-Fi radio.
#[allow(dead_code)]
pub fn is_on() -> Option<bool> {
    radio_state().as_on_opt()
}

/// Blocking: requests radio access and switches the Wi-Fi radio to `on`.
pub fn set_on(on: bool) -> RadioToggleResult {
    let Some(r) = radio() else {
        return RadioToggleResult::NoRadio;
    };
    let access_op = match Radio::RequestAccessAsync() {
        Ok(op) => op,
        Err(e) => return RadioToggleResult::Failed(e.code().0 as u32),
    };
    match await_winrt_op(&access_op, TIMEOUT_RADIO_MS) {
        Ok(RadioAccessStatus::Allowed) => {}
        Ok(RadioAccessStatus::DeniedByUser) => return RadioToggleResult::DeniedByUser,
        Ok(RadioAccessStatus::DeniedBySystem) | Ok(_) => return RadioToggleResult::DeniedBySystem,
        Err(WinRtWaitErr::TimedOut) => return RadioToggleResult::Failed(0x8007_05B4),
        Err(WinRtWaitErr::Failed(e)) => return RadioToggleResult::Failed(e.code().0 as u32),
    }
    if r.State().ok() == Some(RadioState::Disabled) {
        return RadioToggleResult::HardwareBlocked;
    }
    let target = if on { RadioState::On } else { RadioState::Off };
    let set_op = match r.SetStateAsync(target) {
        Ok(op) => op,
        Err(e) => return RadioToggleResult::Failed(e.code().0 as u32),
    };
    match await_winrt_op(&set_op, TIMEOUT_RADIO_MS) {
        Ok(RadioAccessStatus::Allowed) => RadioToggleResult::Applied(on),
        Ok(RadioAccessStatus::DeniedByUser) => RadioToggleResult::DeniedByUser,
        Ok(RadioAccessStatus::DeniedBySystem) => RadioToggleResult::DeniedBySystem,
        Ok(_) => RadioToggleResult::Failed(0),
        Err(WinRtWaitErr::TimedOut) => RadioToggleResult::Failed(0x8007_05B4),
        Err(WinRtWaitErr::Failed(e)) => RadioToggleResult::Failed(e.code().0 as u32),
    }
}

/// Runs `f` on a named, panic-guarded COM MTA worker (`ComGuard` RAII) and wakes the flyout when finished.
pub fn spawn_named(name: &'static str, hwnd: isize, f: impl FnOnce() + Send + 'static) {
    spawn_guarded(
        name,
        AssertUnwindSafe(move || {
            let _com = ComGuard::init_mta();
            f();
            if hwnd != 0 {
                unsafe {
                    let _ = PostMessageW(HWND(hwnd as *mut _), WM_FLY_DATA, WPARAM(0), LPARAM(0));
                }
            }
        }),
    );
}

/// Runs `f` on a panic-guarded COM MTA worker and wakes the flyout when finished.
pub fn spawn(hwnd: isize, f: impl FnOnce() + Send + 'static) {
    spawn_named("macdock-fly-worker", hwnd, f);
}

// ---- embedded Wi-Fi pane (hit-test IDs strictly >= 200, disjoint from fly_cc 1..=116)

pub(crate) const ID_MIN: u32 = 200;
const ID_WIFI_SWITCH: u32 = 201;
const ID_WIFI_CURRENT: u32 = 202;
const ID_WIFI_FIELD: u32 = 204;
const ID_WIFI_JOIN: u32 = 205;
const ID_WIFI_REFRESH: u32 = 206;
const ID_WIFI_PRIVACY: u32 = 207;
const ID_WIFI_NET: u32 = 220;
const ROW_H: f32 = 36.0;
const LIST_MAX: f32 = 330.0;
/// Seconds between scans while `Page::Network` stays open.
const RESCAN_S: u64 = 15;

struct ZeroizingSecret(String);

impl Drop for ZeroizingSecret {
    fn drop(&mut self) {
        zeroize_string(&mut self.0);
    }
}

#[derive(Clone)]
struct NetInfo {
    ssid: String,
    bars: u8,
    secured: bool,
}

#[derive(Default)]
struct State {
    loaded: bool,
    radio: RadioHwState,
    on: Option<bool>,
    ethernet_up: bool,
    current: Option<(String, u8)>,
    nets: Vec<NetInfo>,
    status: String,
    radio_denied: bool,
    /// The network whose password row is open.
    expanded: Option<String>,
    busy: bool,
    /// A scan is running (the header shows a spinner instead of the refresh button).
    scanning: bool,
    latest_snap: Option<NetSnapshot>,
}

pub(crate) struct WifiPane {
    hwnd: isize,
    st: Arc<Mutex<State>>,
    scroll: usize,
    password: String,
    scanned: Instant,
    born: Instant,
}

impl Drop for WifiPane {
    fn drop(&mut self) {
        self.clear_password_zeroized();
    }
}

fn status_name(s: WiFiConnectionStatus) -> String {
    match s {
        WiFiConnectionStatus::AccessRevoked => t("AccessRevoked").into(),
        WiFiConnectionStatus::InvalidCredential => t("InvalidCredential").into(),
        WiFiConnectionStatus::NetworkNotAvailable => t("NetworkNotAvailable").into(),
        WiFiConnectionStatus::Timeout => t("Timeout").into(),
        WiFiConnectionStatus::UnsupportedAuthenticationProtocol => t("UnsupportedAuthenticationProtocol").into(),
        _ => t("UnspecifiedFailure").into(),
    }
}

/// The adapter's report entry for an SSID (strongest RSSI).
fn find_net(ad: &WiFiAdapter, ssid: &str) -> Option<WiFiAvailableNetwork> {
    let list = ad.NetworkReport().ok()?.AvailableNetworks().ok()?;
    list.into_iter()
        .filter(|n| n.Ssid().is_ok_and(|s| s.to_string() == ssid))
        .max_by(|a, b| {
            let (x, y) = (
                a.NetworkRssiInDecibelMilliwatts().unwrap_or(-100.0),
                b.NetworkRssiInDecibelMilliwatts().unwrap_or(-100.0),
            );
            x.total_cmp(&y)
        })
}

/// Blocking: refill the Wi-Fi pane state using `net::snapshot` (scan first when asked).
fn reload(st: &Mutex<State>, scan: bool) {
    let rs = radio_state();
    let on = rs.as_on_opt();
    let snap = net::snapshot(rs);
    let wired = snap.ethernet != LinkLevel::None;
    {
        let mut s = lock_unpoisoned(st);
        s.radio = rs;
        s.on = on;
        s.ethernet_up = wired;
        s.latest_snap = Some(snap.clone());
        s.loaded = true;
        if on != Some(true) {
            s.current = None;
            s.nets.clear();
            s.expanded = None;
            if !s.radio_denied {
                s.status = match rs {
                    RadioHwState::Off => "Wi-Fi is off",
                    _ if wired => "Wi-Fi unavailable · using Ethernet",
                    _ => "Wi-Fi unavailable",
                }
                .into();
            }
            return;
        }
        s.radio_denied = false;
        if matches!(
            s.status.as_str(),
            "Wi-Fi is off"
                | "Wi-Fi unavailable"
                | "Wi-Fi unavailable · using Ethernet"
                | "Allow radio access in Settings › Privacy › Radios."
        ) {
            s.status.clear();
        }
    }
    let cur = (snap.wifi_level != LinkLevel::None)
        .then(|| snap.wifi_ssid.clone().map(|ssid| (ssid, snap.wifi_bars)))
        .flatten();
    {
        let mut s = lock_unpoisoned(st);
        s.current = cur.clone();
        if cur.is_none() && wired && s.status.is_empty() {
            s.status = "Not connected · Ethernet".into();
        } else if cur.is_some() && s.status == "Not connected · Ethernet" {
            s.status.clear();
        }
    }
    let Some(ad) = adapter() else {
        lock_unpoisoned(st).status =
            "No access to Wi-Fi. Allow location for desktop apps in Settings › Privacy › Location.".into();
        return;
    };
    if scan {
        {
            let mut s = lock_unpoisoned(st);
            s.scanning = true;
            if s.nets.is_empty() && s.status.is_empty() {
                s.status = "Searching…".into();
            }
        }
        let scan_res = match ad.ScanAsync() {
            Ok(op) => await_winrt_action(&op, TIMEOUT_WIFI_SCAN_MS),
            Err(e) => Err(WinRtWaitErr::Failed(e)),
        };
        if let Err(err) = scan_res {
            if err.is_timeout() {
                lock_unpoisoned(st).status = "Wi-Fi scan timed out.".into();
            } else {
                invalidate_adapter();
            }
        }
        lock_unpoisoned(st).scanning = false;
    }
    let mut nets: Vec<(NetInfo, f64)> = Vec::new();
    match ad.NetworkReport().and_then(|r| r.AvailableNetworks()) {
        Ok(list) => {
            for n in list {
                let ssid = n.Ssid().map(|s| s.to_string()).unwrap_or_default();
                if ssid.is_empty() || cur.as_ref().is_some_and(|c| c.0 == ssid) {
                    continue;
                }
                let rssi = n.NetworkRssiInDecibelMilliwatts().unwrap_or(-100.0);
                let secured = n
                    .SecuritySettings()
                    .and_then(|s| s.NetworkAuthenticationType())
                    .is_ok_and(|a| a != NetworkAuthenticationType::Open80211 && a != NetworkAuthenticationType::None);
                let info = NetInfo {
                    ssid,
                    bars: net_bars(n.SignalBars().unwrap_or(0)),
                    secured,
                };
                match nets.iter_mut().find(|(x, _)| x.ssid == info.ssid) {
                    Some(e) if e.1 < rssi => *e = (info, rssi),
                    Some(_) => {}
                    None => nets.push((info, rssi)),
                }
            }
        }
        Err(_) => invalidate_adapter(),
    }
    let mut nets: Vec<NetInfo> = nets.into_iter().map(|(n, _)| n).collect();
    nets.sort_by(|a, b| {
        b.bars
            .cmp(&a.bars)
            .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });
    let mut s = lock_unpoisoned(st);
    if s.status == "Searching…" {
        s.status.clear();
    }
    if s.current.is_none() && nets.is_empty() && s.status.is_empty() {
        s.status = "No networks found".into();
    }
    s.nets = nets;
}

impl WifiPane {
    pub(crate) fn new() -> Self {
        let now = Instant::now();
        Self {
            hwnd: 0,
            st: Arc::new(Mutex::new(State::default())),
            scroll: 0,
            password: String::new(),
            scanned: now,
            born: now,
        }
    }

    pub(crate) fn clear_password_zeroized(&mut self) {
        zeroize_string(&mut self.password);
    }

    pub(crate) fn on_opened(&mut self, hwnd: isize, snap: &NetSnapshot) {
        reset_access_cooldown();
        self.clear_password_zeroized();
        self.hwnd = hwnd;
        self.scroll = 0;
        self.sync_snapshot(snap);
        lock_unpoisoned(&self.st).expanded = None;
        self.scanned = Instant::now();
        self.run("wifi-reload", |st| reload(st, true));
    }

    pub(crate) fn sync_snapshot(&self, snap: &NetSnapshot) {
        let mut s = lock_unpoisoned(&self.st);
        if s.busy {
            return;
        }
        s.radio = snap.wifi_radio;
        s.on = snap.wifi_radio.as_on_opt();
        s.ethernet_up = snap.ethernet != LinkLevel::None;
        s.current = (snap.wifi_level != LinkLevel::None)
            .then(|| snap.wifi_ssid.clone().map(|ssid| (ssid, snap.wifi_bars)))
            .flatten();
        if s.on != Some(true) {
            s.nets.clear();
            s.expanded = None;
        }
    }

    pub(crate) fn take_latest_snap(&self) -> Option<NetSnapshot> {
        lock_unpoisoned(&self.st).latest_snap.take()
    }

    fn run(&self, name: &'static str, f: impl FnOnce(&Mutex<State>) + Send + 'static) {
        let Some(guard) = BusyGuard::try_acquire(&self.st, |s| &mut s.busy, |s| {
            s.busy = false;
            s.scanning = false;
        }) else {
            return;
        };
        let st = self.st.clone();
        spawn_named(name, self.hwnd, move || {
            let _guard = guard;
            f(&st);
            drop(_guard);
        });
    }

    fn rescan(&mut self, explicit: bool) {
        if explicit {
            reset_access_cooldown();
        }
        {
            let s = lock_unpoisoned(&self.st);
            if s.busy || s.on != Some(true) || s.expanded.is_some() {
                return;
            }
        }
        self.scanned = Instant::now();
        self.run("wifi-scan", |st| reload(st, true));
    }

    fn join(&mut self, ssid: String, secured: bool, password: Option<ZeroizingSecret>) {
        lock_unpoisoned(&self.st).status = crate::i18n::fmt!("Joining {ssid}…", "正在连接 {ssid}…");
        self.run("wifi-join", move |st| {
            let mut secret = password;
            let had_password = secret.is_some();
            let Some(ad) = adapter() else { return };
            let Some(n) = find_net(&ad, &ssid) else {
                lock_unpoisoned(st).status = crate::i18n::fmt!("{ssid} is out of range.", "{ssid} 不在连接范围内。");
                return;
            };
            let mut timed_out = false;
            let r = match secret.take() {
                Some(mut p) => match PasswordCredential::new().and_then(|c| {
                    let hs = HSTRING::from(p.0.as_str());
                    zeroize_string(&mut p.0);
                    drop(p);
                    c.SetPassword(&hs)?;
                    ad.ConnectWithPasswordCredentialAsync(&n, WiFiReconnectionKind::Automatic, &c)
                }) {
                    Ok(op) => match await_winrt_op(&op, TIMEOUT_WIFI_CONN_MS) {
                        Ok(res) => Ok(res),
                        Err(WinRtWaitErr::TimedOut) => {
                            timed_out = true;
                            Err(windows::core::Error::empty())
                        }
                        Err(WinRtWaitErr::Failed(e)) => Err(e),
                    },
                    Err(e) => Err(e),
                },
                None => match ad.ConnectAsync(&n, WiFiReconnectionKind::Automatic) {
                    Ok(op) => match await_winrt_op(&op, TIMEOUT_WIFI_CONN_MS) {
                        Ok(res) => Ok(res),
                        Err(WinRtWaitErr::TimedOut) => {
                            timed_out = true;
                            Err(windows::core::Error::empty())
                        }
                        Err(WinRtWaitErr::Failed(e)) => Err(e),
                    },
                    Err(e) => Err(e),
                },
            };
            if timed_out {
                lock_unpoisoned(st).status = "Connection timed out (15 s).".into();
                return;
            }
            let status = r
                .and_then(|res| res.ConnectionStatus())
                .unwrap_or(WiFiConnectionStatus::UnspecifiedFailure);
            if status == WiFiConnectionStatus::Success {
                {
                    let mut s = lock_unpoisoned(st);
                    s.expanded = None;
                    s.status.clear();
                }
                std::thread::sleep(Duration::from_millis(500));
                reload(st, false);
                return;
            }
            let mut s = lock_unpoisoned(st);
            if had_password {
                s.status = if status == WiFiConnectionStatus::InvalidCredential {
                    "Wrong password.".into()
                } else {
                    crate::i18n::fmt!("Couldn't join ({}).", "无法连接（{}）。", status_name(status))
                };
            } else if secured
                && [
                    WiFiConnectionStatus::InvalidCredential,
                    WiFiConnectionStatus::UnspecifiedFailure,
                    WiFiConnectionStatus::AccessRevoked,
                ]
                .contains(&status)
            {
                s.status.clear();
                s.expanded = Some(ssid);
            } else {
                s.status = crate::i18n::fmt!("Couldn't join {ssid} ({}).", "无法连接 {ssid}（{}）。", status_name(status));
            }
        });
    }

    fn submit(&mut self) {
        let Some(ssid) = lock_unpoisoned(&self.st).expanded.clone() else {
            return;
        };
        if self.password.is_empty() {
            return;
        }
        let secret = ZeroizingSecret(std::mem::take(&mut self.password));
        self.join(ssid, true, Some(secret));
    }

    pub(crate) fn tick(&mut self) {
        if self.scanned.elapsed().as_secs() >= RESCAN_S {
            self.rescan(false);
        }
    }

    pub(crate) fn animating(&self) -> bool {
        lock_unpoisoned(&self.st).scanning
    }

    pub(crate) fn click(&mut self, id: u32, external_busy: bool) -> Cmd {
        match id {
            ID_WIFI_SWITCH => {
                if external_busy {
                    return Cmd::None;
                }
                let current = {
                    let s = lock_unpoisoned(&self.st);
                    let Some(on) = s.on else { return Cmd::None };
                    if s.busy {
                        return Cmd::None;
                    }
                    on
                };
                self.clear_password_zeroized();
                self.run("wifi-switch", move |st| {
                    let requested = !current;
                    let res = set_on(requested);
                    match res {
                        RadioToggleResult::Applied(val) => {
                            std::thread::sleep(Duration::from_millis(if val { 1500 } else { 200 }));
                            let mut s = lock_unpoisoned(st);
                            s.radio_denied = false;
                            s.status.clear();
                            drop(s);
                            reload(st, val);
                        }
                        RadioToggleResult::DeniedByUser => {
                            {
                                let mut s = lock_unpoisoned(st);
                                s.radio_denied = true;
                                s.status = "Allow radio access in Settings › Privacy › Radios.".into();
                            }
                            reload(st, false);
                        }
                        RadioToggleResult::DeniedBySystem
                        | RadioToggleResult::HardwareBlocked
                        | RadioToggleResult::NoRadio
                        | RadioToggleResult::Failed(_) => {
                            log_diagnostic(&format!("component=wifi action=set_on requested={requested} result={res:?}"));
                            reload(st, false);
                            let mut s = lock_unpoisoned(st);
                            if s.on.is_some() && s.on != Some(requested) {
                                s.status = "Windows could not change Wi-Fi state".into();
                            }
                        }
                    }
                });
            }
            ID_WIFI_CURRENT => self.run("wifi-disconnect", |st| {
                if let Some(ad) = adapter() {
                    let _ = ad.Disconnect();
                }
                std::thread::sleep(Duration::from_millis(800));
                reload(st, false);
            }),
            ID_WIFI_REFRESH => self.rescan(true),
            ID_WIFI_PRIVACY => return Cmd::Launch("ms-settings:privacy-radios".into()),
            ID_WIFI_JOIN => self.submit(),
            id if id >= ID_WIFI_NET => {
                let n = lock_unpoisoned(&self.st).nets.get((id - ID_WIFI_NET) as usize).cloned();
                if let Some(n) = n {
                    if lock_unpoisoned(&self.st).expanded.as_deref() == Some(&n.ssid) {
                        return Cmd::None;
                    }
                    self.clear_password_zeroized();
                    self.join(n.ssid, n.secured, None);
                }
            }
            _ => {}
        }
        Cmd::None
    }

    pub(crate) fn char(&mut self, c: char) -> Cmd {
        if lock_unpoisoned(&self.st).expanded.is_none() {
            return Cmd::None;
        }
        match c {
            '\r' => self.submit(),
            '\u{8}' => {
                let old_len = self.password.len();
                if self.password.pop().is_some() {
                    let new_len = self.password.len();
                    // SAFETY: `new_len..old_len` lies strictly within `0..capacity()` of `self.password`.
                    unsafe {
                        let ptr = self.password.as_mut_vec().as_mut_ptr();
                        for i in new_len..old_len {
                            std::ptr::write_volatile(ptr.add(i), 0u8);
                        }
                    }
                    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
                }
            }
            c if !c.is_control() => self.password.push(c),
            _ => {}
        }
        Cmd::None
    }

    pub(crate) fn wheel(&mut self, delta: i32) {
        let n = lock_unpoisoned(&self.st).nets.len();
        let visible = (LIST_MAX / ROW_H) as usize;
        let max = n.saturating_sub(visible);
        self.scroll = if delta < 0 {
            (self.scroll + 1).min(max)
        } else {
            self.scroll.saturating_sub(1)
        };
    }

    /// Draws the embedded Wi-Fi section inside `ControlCenter`'s `Page::Network` (`DSG4-M06`).
    pub(crate) fn draw_embedded(&mut self, ui: &mut Ui, mut y: f32, external_busy: bool, dark: bool) -> f32 {
        let w = ui.w;
        let st = lock_unpoisoned(&self.st);
        let disabled = external_busy || st.busy;
        let ink_pri = if dark { white(0xF2) } else { (0x14, 0x14, 0x18, 0xF2) };
        let ink_muted = if dark { white(0x80) } else { (0x52, 0x52, 0x5C, 0xC4) };
        let ink_hint = if dark { white(0x60) } else { (0x58, 0x58, 0x64, 0xB8) };
        let ink_link = if dark { (0x8A, 0xC4, 0xFF, 0xFF) } else { (0x00, 0x5A, 0xB5, 0xFF) };
        let hover_bg = if dark { white(0x1C) } else { (0, 0, 0, 0x12) };
        let btn_bg = if dark { white(0x14) } else { (0, 0, 0, 0x0E) };
        let btn_hov = if dark { white(0x1F) } else { (0, 0, 0, 0x18) };
        let field_bg = if dark { white(0x1A) } else { (255, 255, 255, 0xDC) };
        let track_off = if dark { white(0x40) } else { (0, 0, 0, 0x26) };
        let scroll_thumb = if dark { white(0x40) } else { (0, 0, 0, 0x30) };

        // Section header: label "Wi-Fi", refresh/spinner at cx = w - 59, switch at x = w - 40
        let header_cy = y + 11.0;
        ui.text_mid(10.0, header_cy, "Wi-Fi", 12.5, 600, ink_pri, 0.0);
        if let Some(on) = st.on {
            let sx = w - 40.0;
            let sy = header_cy - 10.0;
            if disabled {
                let track = if on { (0x0A, 0x84, 0xFF, 0x70) } else { track_off };
                ui.fill(sx, sy, 36.0, 20.0, 10.0, track);
                let kx = if on { sx + 18.0 } else { sx + 2.0 };
                ui.circle(kx + 8.0, sy + 10.0, 8.0, white(0xB0));
            } else {
                ui.hit(ID_WIFI_SWITCH, sx, sy, 36.0, 20.0);
                let track = if on { ACCENT4 } else { track_off };
                ui.fill(sx, sy, 36.0, 20.0, 10.0, track);
                let kx = if on { sx + 36.0 - 18.0 } else { sx + 2.0 };
                ui.circle(kx + 8.0, sy + 11.0, 8.0, (0, 0, 0, 0x30));
                ui.circle(kx + 8.0, sy + 10.0, 8.0, white(255));
            }
        }
        if st.on == Some(true) {
            let (cx, cy, r) = (w - 59.0, header_cy, 12.0);
            if st.scanning {
                spinner(ui, cx, cy, self.born.elapsed().as_secs_f32());
            } else {
                if ui.hit(ID_WIFI_REFRESH, cx - r, cy - r, 2.0 * r, 2.0 * r) {
                    ui.circle(cx, cy, r, btn_hov);
                } else {
                    ui.circle(cx, cy, r, btn_bg);
                }
                ui.glyph(cx, cy, '\u{E72C}', 12.0, ink_muted);
            }
        }
        y += 28.0;

        if !st.loaded {
            y += ui.text_wrap(10.0, y, t("Checking Wi-Fi…"), 11.5, 400, ink_muted, w - 20.0) + 4.0;
        } else if !st.status.is_empty() {
            if st.radio_denied {
                let lh = ui.text_wrap(10.0, y, t(&st.status), 11.5, 400, ink_link, w - 20.0);
                ui.hit(ID_WIFI_PRIVACY, 6.0, y, w - 12.0, lh);
                y += lh + 4.0;
            } else {
                y += ui.text_wrap(10.0, y, t(&st.status), 11.5, 400, ink_muted, w - 20.0) + 4.0;
            }
        }

        // Joined network row (40 DIP)
        if st.on == Some(true) {
            if let Some((ssid, bars)) = &st.current {
                if ui.hit(ID_WIFI_CURRENT, 0.0, y, w, ROW_H + 4.0) {
                    ui.fill(0.0, y, w, ROW_H + 4.0, 8.0, hover_bg);
                }
                net_row(ui, y + 2.0, w, ssid, *bars, true, true, dark);
                y += ROW_H + 4.0;
            }
        }

        // Other Networks list
        if st.on == Some(true) && !st.nets.is_empty() {
            y += 6.0;
            ui.text(10.0, y, t("Other Networks"), 11.5, 600, ink_muted, 0.0);
            y += ui.line_h(11.5, 600) + 4.0;
            let visible = (LIST_MAX / ROW_H) as usize;
            let list_top = y;
            for (i, n) in st.nets.iter().enumerate().skip(self.scroll).take(visible) {
                if ui.hit(ID_WIFI_NET + i as u32, 0.0, y, w, ROW_H) {
                    ui.fill(0.0, y, w, ROW_H, 8.0, hover_bg);
                }
                net_row(ui, y, w, &n.ssid, n.bars, n.secured, false, dark);
                y += ROW_H;
                if st.expanded.as_deref() == Some(&n.ssid) {
                    let (fx, fw) = (44.0, (w - 44.0 - 8.0 - 56.0 - 6.0).max(80.0));
                    let fy = y + 2.0;
                    ui.hit(ID_WIFI_FIELD, fx, fy, fw, 28.0);
                    ui.fill(fx, fy, fw, 28.0, 6.0, field_bg);
                    ui.outline(fx, fy, fw, 28.0, 6.0, 1.0, ACCENT4);
                    let dots: String = "•".repeat(self.password.chars().count());
                    let tw = if dots.is_empty() {
                        ui.text_mid(fx + 8.0, fy + 14.0, t("Password"), 13.0, 400, ink_hint, fw - 16.0);
                        0.0
                    } else {
                        ui.text_mid(fx + 8.0, fy + 14.0, &dots, 13.0, 400, ink_pri, fw - 16.0)
                    };
                    ui.fill(fx + 8.0 + tw + 1.0, fy + 7.0, 1.0, 14.0, 0.0, ink_pri);
                    let jx = w - 8.0 - 56.0;
                    let hov = ui.hit(ID_WIFI_JOIN, jx, fy, 56.0, 28.0);
                    let join_bg = if hov { rgba4(COLOR_ACCENT_BLUE_HOVER_HC) } else { ACCENT4 };
                    ui.fill(jx, fy, 56.0, 28.0, 6.0, join_bg);
                    let jw = ui.text_w(t("Join"), 13.0, 500);
                    ui.text_mid(jx + (56.0 - jw) / 2.0, fy + 14.0, t("Join"), 13.0, 500, white(255), 0.0);
                    y += 2.0 + 28.0 + 8.0;
                }
            }
            if st.nets.len() > visible {
                let total = st.nets.len() as f32;
                let list_h = (y - list_top).max(visible as f32 * ROW_H);
                let th = (list_h * visible as f32 / total).max(20.0);
                let ty = list_top + (list_h - th) * self.scroll as f32 / (total - visible as f32);
                ui.fill(w - 3.0, ty, 2.0, th, 1.0, scroll_thumb);
            }
        }
        y
    }
}

/// The macOS activity spinner: eight spokes, the brightest one going round once a second.
pub(crate) fn spinner(ui: &mut Ui, cx: f32, cy: f32, secs: f32) {
    const N: usize = 8;
    let head = (secs * N as f32) as usize % N;
    for i in 0..N {
        let a = i as f32 / N as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let (s, c) = a.sin_cos();
        let age = (head + N - i) % N;
        let alpha = (0xE0 as f32 * (1.0 - age as f32 / N as f32)).max(0x30 as f32) as u8;
        ui.line(cx + c * 3.5, cy + s * 3.5, cx + c * 7.0, cy + s * 7.0, 1.6, white(alpha));
    }
}

/// Bubble with bars, name (and "Connected"), lock on the right (aligned to `DSG4-M06`: `cx = 24, tx = 46`).
fn net_row(ui: &mut Ui, y: f32, w: f32, ssid: &str, bars: u8, secured: bool, connected: bool, dark: bool) {
    let cy = y + ROW_H / 2.0;
    let off_circle = if dark { white(0x26) } else { (0, 0, 0, 0x18) };
    let ink_pri = if dark { white(0xF2) } else { (0x14, 0x14, 0x18, 0xF2) };
    let ink_muted = if dark { white(0x80) } else { (0x52, 0x52, 0x5C, 0xC4) };
    let glyph_c = if connected || dark { white(0xFF) } else { (0x1E, 0x1E, 0x24, 0xE6) };
    ui.circle(24.0, cy, 13.0, if connected { ACCENT4 } else { off_circle });
    ui.wifi_colored(24.0 - 7.5, cy - 6.0, 15.0, 11.0, bars, false, glyph_c);
    let tx = 46.0;
    let right = if secured { 24.0 } else { 8.0 };
    if connected {
        let (h1, h2) = (ui.line_h(13.0, 600), ui.line_h(11.0, 400));
        let top = cy - (h1 + h2) / 2.0;
        ui.text(tx, top, ssid, 13.0, 600, ink_pri, w - tx - right);
        ui.text(tx, top + h1, t("Connected"), 11.0, 400, ink_muted, 0.0);
    } else {
        ui.text_mid(tx, cy, ssid, 13.0, 400, ink_pri, w - tx - right);
    }
    if secured {
        ui.glyph(w - 14.0, cy, '\u{E72E}', 11.0, ink_muted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyout::Content;

    struct EmbeddedHarness(WifiPane);

    impl Content for EmbeddedHarness {
        fn width(&self) -> f32 {
            crate::visual_tokens::FLYOUT_CC_WIDTH_DIP
        }
        fn padding(&self) -> (f32, f32) {
            (10.0, 10.0)
        }
        fn draw(&mut self, ui: &mut Ui) -> f32 {
            self.0.draw_embedded(ui, 0.0, false, true)
        }
    }

    #[test]
    #[ignore = "requires an Ethernet connection and no Wi-Fi radio"]
    fn ethernet_only_flyout() {
        let _com = ComGuard::init_mta();
        let mut pane = WifiPane::new();
        reload(&pane.st, true);
        {
            let s = lock_unpoisoned(&pane.st);
            assert!(s.loaded);
            assert_eq!(s.on, None);
            assert_eq!(s.status, "Wi-Fi unavailable · using Ethernet");
            assert!(s.nets.is_empty());
        }
        assert!(matches!(pane.click(ID_WIFI_SWITCH, false), Cmd::None));
        assert!(!lock_unpoisoned(&pane.st).busy);
    }

    #[test]
    #[ignore]
    fn wifi_snapshot() {
        for (scanning, file) in [(true, "wifi_scan"), (false, "wifi_idle")] {
            let mut h = EmbeddedHarness(WifiPane::new());
            {
                let mut s = lock_unpoisoned(&h.0.st);
                s.radio = RadioHwState::On;
                s.on = Some(true);
                s.loaded = true;
                s.current = Some(("Home 5G".into(), 3));
                s.scanning = scanning;
                s.nets = vec![
                    NetInfo { ssid: "Neighbour".into(), bars: 3, secured: true },
                    NetInfo { ssid: "Cafe Free WiFi".into(), bars: 2, secured: false },
                ];
            }
            h.0.born -= Duration::from_millis(300);
            let (w, pw_h, px) = crate::flyout::snapshot(&mut h, 1.25);
            let path = format!(r"{}\target\{file}.png", env!("CARGO_MANIFEST_DIR"));
            assert!(crate::gfx::save_png(&path, w, pw_h, &px));
        }
    }
}
