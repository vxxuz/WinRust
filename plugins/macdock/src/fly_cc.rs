//! Control Center (`R4`, `R6`, `ADR-01`, `ADR-08`, `D11`, `D12`, `DSG4-M05`, `DSG4-M06`).
//!
//! Hosts dynamic LAN/Wi-Fi connectivity (with embedded `Page::Network`), Bluetooth, Dark Mode,
//! Power Mode (with laptop battery summary card), Display, Sound, Now Playing, and footer shortcuts.

use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

use crate::fly_wifi::{self, spawn, spawn_named, WifiPane};
use crate::flyout::{rgba4, white, Cmd, Content, Ui, ACCENT4};
use crate::menubar::net;
use crate::net_model::{
    classify_net_tile, lock_unpoisoned, BusyGuard, DualWifiDot, LinkLevel, NetDotAction, NetSnapshot, NetTileCircle,
    NetTileIcon, RadioToggleResult, ThrottleGate,
};
use crate::sysctl;
use crate::visual_tokens::{
    COLOR_ACCENT_BLUE_HOVER_HC, COLOR_ACCENT_BLUE_IDLE, COLOR_BADGE_RED, COLOR_INK_DARK_PRIMARY, COLOR_NET_DUAL_WIFI_OFF,
    COLOR_NET_DUAL_WIFI_ON, COLOR_NET_ETHERNET, COLOR_NET_LIMITED, COLOR_NET_LIMITED_ON, COLOR_POWER_DANGER_INK,
    COLOR_TINT_GREEN, COLOR_TINT_ORANGE, FLYOUT_CC_WIDTH_DIP,
};
use crate::winrust_adapter::{log_diagnostic, spawn_guarded};

const OFF: (u8, u8, u8, u8) = (255, 255, 255, 0x30);
const POLL_INTERVAL: Duration = Duration::from_secs(2);

// Control Center appearance:
// - Dark Mode OFF -> original 45% translucent Liquid Glass (`PANEL_FILL` / `PANEL_RIM`).
// - Dark Mode ON  -> pure transparent black (`rgba(0,0,0,184)`) with subtle rim.
const CC_DARK_PANEL_FILL: (u8, u8, u8, u8) = (0x00, 0x00, 0x00, 0xB8);
const CC_DARK_PANEL_RIM: (u8, u8, u8, u8) = (0xFF, 0xFF, 0xFF, 0x22);

#[derive(Clone, Copy)]
struct CcPal {
    dark: bool,
    tile_bg: (u8, u8, u8, u8),
    tile_rim: (u8, u8, u8, u8),
    off_circle: (u8, u8, u8, u8),
    ink_pri: (u8, u8, u8, u8),
    ink_sec: (u8, u8, u8, u8),
    ink_muted: (u8, u8, u8, u8),
    ink_off_glyph: (u8, u8, u8, u8),
    ink_dim_glyph: (u8, u8, u8, u8),
    hover_bg: (u8, u8, u8, u8),
    hover_soft: (u8, u8, u8, u8),
    divider: (u8, u8, u8, u8),
    slider_track: (u8, u8, u8, u8),
    slider_fill: (u8, u8, u8, u8),
    slider_rim: Option<(u8, u8, u8, u8)>,
    slider_glyph: (u8, u8, u8, u8),
    footer_bg: (u8, u8, u8, u8),
    footer_hov: (u8, u8, u8, u8),
    dual_ring: (u8, u8, u8, u8),
    vpn_ink: (u8, u8, u8, u8),
    saver_ink: (u8, u8, u8, u8),
    bat_outline: (u8, u8, u8, u8),
    bat_track: (u8, u8, u8, u8),
    note_box_bg: (u8, u8, u8, u8),
    note_box_rim: (u8, u8, u8, u8),
    eth_card_bg: (u8, u8, u8, u8),
    eth_card_rim: (u8, u8, u8, u8),
}

fn cc_pal(dark: bool) -> CcPal {
    if dark {
        CcPal {
            dark: true,
            tile_bg: (255, 255, 255, 0x10),
            tile_rim: (255, 255, 255, 0x14),
            off_circle: OFF,
            ink_pri: white(0xF2),
            ink_sec: white(0x99),
            ink_muted: white(0x80),
            ink_off_glyph: white(0xFF),
            ink_dim_glyph: white(0x80),
            hover_bg: white(0x1C),
            hover_soft: white(0x10),
            divider: white(0x1A),
            slider_track: OFF,
            slider_fill: white(0xFF),
            slider_rim: None,
            slider_glyph: (0x45, 0x45, 0x4A, 0xFF),
            footer_bg: white(0x12),
            footer_hov: white(0x20),
            dual_ring: (0x08, 0x08, 0x0A, 0xFF),
            vpn_ink: (0x93, 0xC5, 0xFD, 0xFF),
            saver_ink: (0xFF, 0xD6, 0x8A, 0xF2),
            bat_outline: white(0xCC),
            bat_track: white(0x26),
            note_box_bg: white(0x0F),
            note_box_rim: white(0x1A),
            eth_card_bg: white(0x10),
            eth_card_rim: white(0x14),
        }
    } else {
        // Original 45% translucent Liquid Glass appearance.
        CcPal {
            dark: true,
            tile_bg: white(0x14),
            tile_rim: white(0x14),
            off_circle: OFF,
            ink_pri: white(0xF2),
            ink_sec: white(0x99),
            ink_muted: white(0x80),
            ink_off_glyph: white(0xFF),
            ink_dim_glyph: white(0x80),
            hover_bg: white(0x1C),
            hover_soft: white(0x10),
            divider: white(0x1A),
            slider_track: OFF,
            slider_fill: white(0xFF),
            slider_rim: None,
            slider_glyph: (0x55, 0x55, 0x5A, 0xFF),
            footer_bg: white(0x13),
            footer_hov: white(0x20),
            dual_ring: (0x1C, 0x1C, 0x1F, 0xFF),
            vpn_ink: (0x93, 0xC5, 0xFD, 0xFF),
            saver_ink: (0xFF, 0xD6, 0x8A, 0xF2),
            bat_outline: white(0xCC),
            bat_track: white(0x26),
            note_box_bg: white(0x0F),
            note_box_rim: white(0x1A),
            eth_card_bg: white(0x12),
            eth_card_rim: white(0x14),
        }
    }
}

// Hit-test IDs strictly in 1..=116 (disjoint from WifiPane >= 200).
const ID_WIFI_DOT: u32 = 1;
const ID_WIFI_TEXT: u32 = 2;
const ID_BT_DOT: u32 = 3;
const ID_BT_TEXT: u32 = 4;
const ID_DARK: u32 = 5;
const ID_POWER_DOT: u32 = 6;
const ID_POWER_TEXT: u32 = 7;
const ID_BRIGHT: u32 = 8;
const ID_VOL: u32 = 9;
const ID_PREV: u32 = 10;
const ID_PLAY: u32 = 11;
const ID_NEXT: u32 = 12;
const ID_DISPLAY_TEXT: u32 = 13;
const ID_SOUND_TEXT: u32 = 14;
const ID_BACK: u32 = 20;
const ID_FOOTER: u32 = 21;
const ID_WINRUST_SETTINGS: u32 = 22;
const ID_MACDOCK_SETTINGS: u32 = 23;
const ID_TRAY_ROW: u32 = 24;
const ID_TRAY_RESTORE_ALL: u32 = 25;
const ID_TRAY_RESTORE_BASE: u32 = 140;
const ID_PM: u32 = 30;
const ID_OUT: u32 = 40;
const ID_MON: u32 = 60;
const ID_BT_DEV: u32 = 100;
const MAX_ROWS: usize = 16;

/// One page at a time; a tile's text opens its detail page and `<` or `Esc` returns to `Main`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Main,
    Network,
    Bluetooth,
    Power,
    Display,
    Sound,
    Tray,
}

static LAST_SAVER: AtomicBool = AtomicBool::new(false);
static LAST_NET: Mutex<Option<NetSnapshot>> = Mutex::new(None);

fn cache_net(snap: &NetSnapshot) {
    let mut stored = snap.clone();
    stored.wifi_toggling = false;
    *lock_unpoisoned(&LAST_NET) = Some(stored);
}

/// Lightweight battery status read via `GetSystemPowerStatus` (no NVML/IOCTL wake-up, `ADR-01`).
#[derive(Clone, Copy, Default)]
struct BatterySummary {
    present: bool,
    percent: u8,
    on_ac: bool,
    charging: bool,
    seconds_left: i32,
}

fn read_battery_summary() -> BatterySummary {
    let mut ps = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut ps) }.is_err() {
        return BatterySummary::default();
    }
    if ps.BatteryFlag == 128 || ps.BatteryFlag == 255 {
        return BatterySummary::default();
    }
    let percent = if ps.BatteryLifePercent <= 100 { ps.BatteryLifePercent } else { 100 };
    let on_ac = ps.ACLineStatus == 1;
    let charging = (ps.BatteryFlag & 8) != 0;
    let secs = ps.BatteryLifeTime as i32;
    BatterySummary {
        present: true,
        percent,
        on_ac,
        charging,
        seconds_left: if secs > 0 { secs } else { -1 },
    }
}

fn format_duration_mins(secs: i32) -> String {
    let total = (secs.max(0) + 30) / 60;
    let (h, m) = (total / 60, total % 60);
    if h > 0 {
        crate::i18n::fmt!("{h} h {m:02} min", "{h}小时{m:02}分钟")
    } else {
        crate::i18n::fmt!("{m} min", "{m}分钟")
    }
}

fn format_battery_time(b: &BatterySummary) -> String {
    if !b.present {
        return String::new();
    }
    if !b.on_ac && b.seconds_left > 0 {
        return format!(
            "{} · {}{}",
            crate::i18n::t("On battery"),
            format_duration_mins(b.seconds_left),
            crate::i18n::t(" remaining")
        );
    }
    if b.charging {
        crate::i18n::t("Charging…").into()
    } else if b.on_ac {
        if b.percent >= 95 {
            crate::i18n::t("Fully charged").into()
        } else {
            crate::i18n::t("Holding charge").into()
        }
    } else {
        crate::i18n::t("Estimating…").into()
    }
}

#[derive(Default)]
struct State {
    net: NetSnapshot,
    net_loaded: bool,
    net_error: String,
    bt: Option<bool>,
    bt_looked: bool,
    brightness: Option<f32>,
    volume: Option<f32>,
    media: Option<Arc<crate::media_service::MediaSnapshot>>,
    saver: Option<bool>,
    battery: BatterySummary,
    monitors: Option<Vec<sysctl::Monitor>>,
    outputs: Option<Vec<sysctl::AudioOut>>,
    bt_devs: Option<Vec<sysctl::BtDevice>>,
}

type Job<T> = Arc<Mutex<(Option<T>, bool)>>;

pub struct ControlCenter {
    hwnd: isize,
    st: Arc<Mutex<State>>,
    wifi: WifiPane,
    show_battery_pct: bool,
    show_tray: bool,
    dark: bool,
    power: usize,
    saver: bool,
    drag: Option<(u32, f32)>,
    bright_job: Job<u8>,
    vol_job: Job<f32>,
    mon_job: Job<(usize, u8)>,
    page: Page,
    net_gate: ThrottleGate,
    battery_gate: ThrottleGate,
    bt_gate: ThrottleGate,
    born: Instant,
}

impl ControlCenter {
    #[allow(dead_code)]
    pub fn new() -> ControlCenter {
        Self::with_battery_percent(false)
    }

    pub fn with_battery_percent(show_pct: bool) -> ControlCenter {
        Self::with_options(show_pct, true)
    }

    pub fn with_options(show_pct: bool, show_tray: bool) -> ControlCenter {
        let cached = lock_unpoisoned(&LAST_NET).clone();
        let net_loaded = cached.is_some();
        let st = State {
            net: cached.unwrap_or_default(),
            net_loaded,
            battery: read_battery_summary(),
            ..Default::default()
        };
        ControlCenter {
            hwnd: 0,
            st: Arc::new(Mutex::new(st)),
            wifi: WifiPane::new(),
            show_battery_pct: show_pct,
            show_tray,
            dark: sysctl::dark(),
            power: sysctl::power_mode(),
            saver: LAST_SAVER.load(Ordering::Relaxed),
            drag: None,
            bright_job: Arc::new(Mutex::new((None, false))),
            vol_job: Arc::new(Mutex::new((None, false))),
            mon_job: Arc::new(Mutex::new((None, false))),
            page: Page::Main,
            net_gate: ThrottleGate::new(POLL_INTERVAL),
            battery_gate: ThrottleGate::new(POLL_INTERVAL),
            bt_gate: ThrottleGate::new(POLL_INTERVAL),
            born: Instant::now(),
        }
    }

    fn work(&self, f: impl FnOnce(&Mutex<State>) + Send + 'static) {
        let st = self.st.clone();
        spawn(self.hwnd, move || f(&st));
    }

    fn work_named(&self, name: &'static str, f: impl FnOnce(&Mutex<State>) + Send + 'static) {
        let st = self.st.clone();
        spawn_named(name, self.hwnd, move || f(&st));
    }

    /// Latest-value-wins setter: one guarded worker drains the slot so a fast drag never queues a backlog.
    fn push_job<T: Send + 'static + Copy>(&self, slot: &Job<T>, v: T, apply: fn(T)) {
        let start = {
            let mut s = lock_unpoisoned(slot);
            s.0 = Some(v);
            !std::mem::replace(&mut s.1, true)
        };
        if start {
            let slot = slot.clone();
            let guard = BusyGuard::from_already_set(slot.clone(), |s| s.1 = false);
            spawn_guarded(
                "cc-slider-job",
                AssertUnwindSafe(move || {
                    let _guard = guard;
                    unsafe {
                        let _ = windows::Win32::System::Com::CoInitializeEx(
                            None,
                            windows::Win32::System::Com::COINIT_MULTITHREADED,
                        );
                    }
                    loop {
                        let next = lock_unpoisoned(&slot).0.take();
                        match next {
                            Some(val) => apply(val),
                            None => break,
                        }
                    }
                }),
            );
        }
    }

    fn slider_value(&self, _id: u32, fx: f32, w: f32) -> f32 {
        ((fx * w - 6.0) / (w - 12.0).max(1.0)).clamp(0.0, 1.0)
    }

    fn set_slider(&mut self, id: u32, v: f32) {
        self.drag = Some((id, v));
        let pct = (v * 100.0).round() as u8;
        if id == ID_VOL {
            lock_unpoisoned(&self.st).volume = Some(v);
            self.push_job(&self.vol_job.clone(), v, sysctl::set_volume);
        } else if id >= ID_MON && id < ID_MON + MAX_ROWS as u32 {
            let i = (id - ID_MON) as usize;
            if let Some(m) = lock_unpoisoned(&self.st).monitors.as_mut().and_then(|m| m.get_mut(i)) {
                m.level = pct;
            }
            self.push_job(&self.mon_job.clone(), (i, pct), sysctl::set_monitor_brightness);
        } else {
            let mut st = lock_unpoisoned(&self.st);
            if st.brightness.is_some() {
                st.brightness = Some(v);
                drop(st);
                self.push_job(&self.bright_job.clone(), pct, sysctl::set_brightness);
            } else {
                for m in st.monitors.iter_mut().flatten() {
                    m.level = pct;
                }
                drop(st);
                self.push_job(&self.mon_job.clone(), (usize::MAX, pct), sysctl::set_monitor_brightness);
            }
        }
    }

    fn is_slider(id: u32) -> bool {
        id == ID_BRIGHT || id == ID_VOL || (ID_MON..ID_MON + MAX_ROWS as u32).contains(&id)
    }

    fn open_page(&mut self, p: Page) {
        if self.page == Page::Network && p != Page::Network {
            self.wifi.clear_password_zeroized();
        }
        self.page = p;
        match p {
            Page::Network => {
                let snap = lock_unpoisoned(&self.st).net.clone();
                self.wifi.on_opened(self.hwnd, &snap);
            }
            Page::Sound => self.work(|st| {
                let outs = sysctl::audio_outputs();
                lock_unpoisoned(st).outputs = Some(outs);
            }),
            Page::Bluetooth => self.work(|st| {
                let devs = sysctl::bt_paired();
                lock_unpoisoned(st).bt_devs = Some(devs);
            }),
            Page::Display => self.work(|st| {
                let mons = sysctl::monitors();
                lock_unpoisoned(st).monitors = Some(mons);
            }),
            Page::Power => {
                lock_unpoisoned(&self.st).battery = read_battery_summary();
            }
            Page::Tray => {}
            Page::Main => {}
        }
    }

    fn media_cmd(&self, id: u32) {
        use crate::island_media_model::MusicAction;
        let action = match id {
            ID_PREV => MusicAction::Prev,
            ID_NEXT => MusicAction::Next,
            _ => MusicAction::PlayPause,
        };
        crate::media_service::send(action);
    }

    fn release_media(&self) {
        crate::media_service::set_cc_notify(0);
        crate::media_service::set_subscribed(crate::media_service::SUB_CC, false);
    }
}

impl Drop for ControlCenter {
    fn drop(&mut self) {
        self.release_media();
    }
}

/// `335.0` outer - `26.0` shadow margin - `20.0` panel padding - `20.0` tile inset = `269.0` DIP (`D11`).
const SLIDER_W: f32 = FLYOUT_CC_WIDTH_DIP - 26.0 - 20.0 - 20.0;

impl Content for ControlCenter {
    fn width(&self) -> f32 {
        FLYOUT_CC_WIDTH_DIP
    }

    fn padding(&self) -> (f32, f32) {
        (10.0, 10.0)
    }

    fn panel_fill(&self) -> Option<(u8, u8, u8, u8)> {
        self.dark.then_some(CC_DARK_PANEL_FILL)
    }

    fn panel_rim(&self) -> Option<(u8, u8, u8, u8)> {
        self.dark.then_some(CC_DARK_PANEL_RIM)
    }

    fn setting_changed(&mut self) {
        self.dark = sysctl::dark();
    }

    fn period_ms(&self) -> u32 {
        2000
    }

    fn opened(&mut self, hwnd: isize) {
        self.hwnd = hwnd;
        let now = Instant::now();
        self.net_gate.mark_now(now);
        self.battery_gate.mark_now(now);
        self.bt_gate.mark_now(now);
        crate::media_service::set_cc_notify(hwnd);
        crate::media_service::set_subscribed(crate::media_service::SUB_CC, true);
        lock_unpoisoned(&self.st).media = crate::media_service::latest().0;
        self.work_named("cc-open", |st| {
            let rs = fly_wifi::radio_state();
            let snap = net::snapshot(rs);
            cache_net(&snap);
            let vol = sysctl::volume();
            let bat = read_battery_summary();
            {
                let mut s = lock_unpoisoned(st);
                if !s.net.wifi_toggling {
                    s.net = snap;
                }
                s.net_loaded = true;
                s.volume = vol;
                s.battery = bat;
            }
            let saver = sysctl::power_saver();
            LAST_SAVER.store(saver, Ordering::Relaxed);
            lock_unpoisoned(st).saver = Some(saver);
            let bt = sysctl::bluetooth()
                .map(|r| r.State().is_ok_and(|x| x == windows::Devices::Radios::RadioState::On));
            {
                let mut s = lock_unpoisoned(st);
                s.bt = bt;
                s.bt_looked = true;
            }
            let b = sysctl::brightness();
            lock_unpoisoned(st).brightness = b.map(|v| v as f32 / 100.0);
            let mons = sysctl::monitors();
            lock_unpoisoned(st).monitors = Some(mons);
        });
    }

    fn tick(&mut self) {
        self.dark = sysctl::dark();
        let now = Instant::now();
        if matches!(self.page, Page::Main | Page::Network) && !lock_unpoisoned(&self.st).net.wifi_toggling {
            if let Some(guard) = self.net_gate.try_acquire(now) {
                self.work_named("cc-net-poll", move |st| {
                    let _guard = guard;
                    let rs = fly_wifi::radio_state();
                    let snap = net::snapshot(rs);
                    cache_net(&snap);
                    let mut s = lock_unpoisoned(st);
                    if !s.net.wifi_toggling {
                        s.net = snap;
                    }
                    s.net_loaded = true;
                });
            }
        }
        if self.page == Page::Network {
            self.wifi.tick();
        }
        if self.page == Page::Bluetooth {
            if let Some(guard) = self.bt_gate.try_acquire(now) {
                self.work_named("cc-bt-poll", move |st| {
                    let _guard = guard;
                    let devs = sysctl::bt_paired();
                    lock_unpoisoned(st).bt_devs = Some(devs);
                });
            }
        } else if let Some(guard) = self.battery_gate.try_acquire(now) {
            self.work_named("cc-battery-poll", move |st| {
                let _guard = guard;
                lock_unpoisoned(st).battery = read_battery_summary();
            });
        }
    }

    fn data(&mut self) {
        lock_unpoisoned(&self.st).media = crate::media_service::latest().0;
        if let Some(snap) = self.wifi.take_latest_snap() {
            cache_net(&snap);
            let mut s = lock_unpoisoned(&self.st);
            if !s.net.wifi_toggling {
                s.net = snap;
                s.net_error.clear();
            }
            s.net_loaded = true;
        }
        let snap = lock_unpoisoned(&self.st).net.clone();
        self.wifi.sync_snapshot(&snap);
    }

    fn animating(&self) -> bool {
        lock_unpoisoned(&self.st).net.wifi_toggling || (self.page == Page::Network && self.wifi.animating())
    }

    fn escape(&mut self) -> Cmd {
        if self.page != Page::Main {
            if self.page == Page::Network {
                self.wifi.clear_password_zeroized();
            }
            self.page = Page::Main;
            return Cmd::None;
        }
        Cmd::Close
    }

    fn closing(&mut self) {
        self.wifi.clear_password_zeroized();
        self.release_media();
    }

    fn char(&mut self, c: char) -> Cmd {
        if self.page == Page::Network {
            self.wifi.char(c)
        } else {
            Cmd::None
        }
    }

    fn wheel(&mut self, delta: i32) {
        if self.page == Page::Network {
            self.wifi.wheel(delta);
        }
    }

    fn press(&mut self, id: u32, fx: f32) {
        if Self::is_slider(id) {
            let v = self.slider_value(id, fx, SLIDER_W);
            self.set_slider(id, v);
        }
    }

    fn drag(&mut self, id: u32, fx: f32) {
        if Self::is_slider(id) {
            let v = self.slider_value(id, fx, SLIDER_W);
            self.set_slider(id, v);
        }
    }

    fn release(&mut self, _id: u32, _fx: f32) {
        self.drag = None;
    }

    fn click(&mut self, id: u32, _fx: f32) -> Cmd {
        if self.page == Page::Network && id >= fly_wifi::ID_MIN {
            let busy = lock_unpoisoned(&self.st).net.wifi_toggling;
            return self.wifi.click(id, busy);
        }
        match id {
            ID_TRAY_ROW => self.open_page(Page::Tray),
            ID_TRAY_RESTORE_ALL => {
                crate::tray_apps::restore_all();
            }
            id if (ID_TRAY_RESTORE_BASE..ID_TRAY_RESTORE_BASE + MAX_ROWS as u32).contains(&id) => {
                let idx = (id - ID_TRAY_RESTORE_BASE) as usize;
                crate::tray_apps::restore_index(idx);
            }
            ID_WIFI_DOT => {
                let action = {
                    let s = lock_unpoisoned(&self.st);
                    classify_net_tile(&s.net).dot_action
                };
                match action {
                    NetDotAction::Ignore => {}
                    NetDotAction::OpenNetworkPage => self.open_page(Page::Network),
                    NetDotAction::ToggleWifi(target_on) => {
                        {
                            let mut s = lock_unpoisoned(&self.st);
                            if s.net.wifi_toggling {
                                return Cmd::None;
                            }
                            s.net.wifi_toggling = true;
                            s.net.wifi_turning_on = target_on;
                            s.net_error.clear();
                        }
                        let guard = BusyGuard::from_already_set(self.st.clone(), |s| s.net.wifi_toggling = false);
                        self.work_named("cc-wifi-toggle", move |st| {
                            let _guard = guard;
                            let res = fly_wifi::set_on(target_on);
                            if matches!(res, RadioToggleResult::Applied(_)) {
                                std::thread::sleep(Duration::from_millis(if target_on { 1500 } else { 200 }));
                            } else {
                                log_diagnostic(&format!(
                                    "component=cc action=wifi_toggle target={target_on} result={res:?}"
                                ));
                            }
                            let actual_rs = fly_wifi::radio_state();
                            let mut snap = net::snapshot(actual_rs);
                            snap.wifi_toggling = false;
                            cache_net(&snap);
                            let mut s = lock_unpoisoned(st);
                            s.net = snap;
                            s.net_loaded = true;
                            s.net_error = match res {
                                RadioToggleResult::Applied(_) => String::new(),
                                RadioToggleResult::DeniedByUser => {
                                    "Allow radio access in Settings › Privacy › Radios.".into()
                                }
                                _ => "Windows could not change Wi-Fi state".into(),
                            };
                            drop(s);
                            drop(_guard);
                        });
                    }
                }
            }
            ID_WIFI_TEXT => self.open_page(Page::Network),
            ID_BT_DOT => {
                let on = {
                    let mut s = lock_unpoisoned(&self.st);
                    let Some(b) = s.bt else { return Cmd::None };
                    s.bt = Some(!b);
                    !b
                };
                let page = self.page == Page::Bluetooth;
                self.work(move |st| {
                    if let Some(r) = sysctl::bluetooth() {
                        sysctl::set_radio(&r, on);
                    }
                    if page && on {
                        std::thread::sleep(Duration::from_millis(1500));
                        let devs = sysctl::bt_paired();
                        lock_unpoisoned(st).bt_devs = Some(devs);
                    }
                });
            }
            ID_BT_TEXT => self.open_page(Page::Bluetooth),
            ID_POWER_TEXT => self.open_page(Page::Power),
            ID_DISPLAY_TEXT => self.open_page(Page::Display),
            ID_SOUND_TEXT => self.open_page(Page::Sound),
            ID_BACK => self.open_page(Page::Main),
            ID_FOOTER => {
                let uri = match self.page {
                    Page::Network => {
                        let snap = &lock_unpoisoned(&self.st).net;
                        if snap.wifi_radio.is_present() && snap.ethernet == LinkLevel::None {
                            "ms-settings:network-wifi"
                        } else {
                            "ms-settings:network-status"
                        }
                    }
                    Page::Bluetooth => "ms-settings:bluetooth",
                    Page::Power => "ms-settings:powersleep",
                    Page::Display => "ms-settings:display",
                    Page::Tray => "ms-settings:taskbar",
                    _ => "ms-settings:sound",
                };
                return Cmd::Launch(uri.into());
            }
            ID_WINRUST_SETTINGS => return Cmd::Launch("ms-settings:".into()),
            ID_MACDOCK_SETTINGS => return Cmd::Settings,
            id if (ID_PM..ID_PM + 3).contains(&id) => {
                sysctl::set_power_mode((id - ID_PM) as usize);
                self.power = sysctl::power_mode();
                self.work(|st| {
                    let saver = sysctl::power_saver();
                    LAST_SAVER.store(saver, Ordering::Relaxed);
                    lock_unpoisoned(st).saver = Some(saver);
                });
            }
            id if (ID_OUT..ID_OUT + MAX_ROWS as u32).contains(&id) => {
                let i = (id - ID_OUT) as usize;
                let target = {
                    let mut s = lock_unpoisoned(&self.st);
                    let Some(outs) = s.outputs.as_mut() else { return Cmd::None };
                    let Some(t) = outs.get(i).map(|o| o.id.clone()) else { return Cmd::None };
                    for (j, o) in outs.iter_mut().enumerate() {
                        o.default = j == i;
                    }
                    t
                };
                self.work(move |st| {
                    sysctl::set_audio_output(&target);
                    let outs = sysctl::audio_outputs();
                    let vol = sysctl::volume();
                    let mut s = lock_unpoisoned(st);
                    s.outputs = Some(outs);
                    s.volume = vol;
                });
            }
            id if (ID_BT_DEV..ID_BT_DEV + MAX_ROWS as u32).contains(&id) => {
                return Cmd::Launch("ms-settings:bluetooth".into());
            }
            ID_DARK => {
                self.dark = !self.dark;
                let d = self.dark;
                spawn_guarded("cc-dark-mode", move || sysctl::set_dark(d));
            }
            ID_POWER_DOT => {
                self.power = (sysctl::power_mode() + 1) % 3;
                sysctl::set_power_mode(self.power);
                self.power = sysctl::power_mode();
                self.work(|st| {
                    let saver = sysctl::power_saver();
                    LAST_SAVER.store(saver, Ordering::Relaxed);
                    lock_unpoisoned(st).saver = Some(saver);
                });
            }
            ID_PREV | ID_PLAY | ID_NEXT => self.media_cmd(id),
            _ => {}
        }
        Cmd::None
    }

    fn draw(&mut self, ui: &mut Ui) -> f32 {
        if self.page == Page::Tray {
            return self.draw_tray(ui);
        }
        if self.page == Page::Network {
            let snap = lock_unpoisoned(&self.st).net.clone();
            return self.draw_network(ui, &snap);
        }
        let arc = self.st.clone();
        let st = lock_unpoisoned(&arc);
        match self.page {
            Page::Main => self.draw_main(ui, &st),
            Page::Power => self.draw_power(ui, &st),
            Page::Sound => self.draw_sound(ui, &st),
            Page::Display => self.draw_display(ui, &st),
            Page::Bluetooth => self.draw_bluetooth(ui, &st),
            Page::Tray => unreachable!(),
            Page::Network => unreachable!(),
        }
    }
}

impl ControlCenter {
    fn draw_net_toggle(&self, ui: &mut Ui, st: &State, pal: &CcPal, x: f32, y: f32, w: f32) {
        let row_h = 32.0;
        let cy = y + row_h / 2.0;
        let cx = x + 14.0;
        ui.hit(ID_WIFI_TEXT, x, y, w, row_h);
        ui.hit(ID_WIFI_DOT, x, cy - 14.0, 28.0, 28.0);

        let view = classify_net_tile(&st.net);
        let circle_c = match view.circle {
            NetTileCircle::Accent => rgba4(COLOR_NET_ETHERNET),
            NetTileCircle::Limited => rgba4(COLOR_NET_LIMITED),
            NetTileCircle::Off => pal.off_circle,
            NetTileCircle::Busy => (0x0A, 0x84, 0xFF, 0x99),
        };
        let glyph_c = if view.dark_glyph {
            rgba4(COLOR_NET_LIMITED_ON)
        } else if matches!(view.circle, NetTileCircle::Off) {
            pal.ink_off_glyph
        } else {
            white(0xFF)
        };
        ui.circle(cx, cy, 14.0, circle_c);

        match view.icon {
            NetTileIcon::Lan => ui.glyph(cx, cy, '\u{E839}', 13.0, glyph_c),
            NetTileIcon::LanLimited => {
                ui.glyph(cx - 2.0, cy, '\u{E839}', 12.0, glyph_c);
                ui.net_bang(cx + 6.5, cy - 4.8, 9.6, glyph_c);
            }
            NetTileIcon::LanOff => {
                ui.glyph(cx, cy, '\u{E839}', 13.0, pal.ink_dim_glyph);
                ui.line(cx - 5.5, cy - 5.5, cx + 5.5, cy + 5.5, 1.4, pal.ink_off_glyph);
            }
            NetTileIcon::WifiBars(bars) => {
                ui.wifi_colored(cx - 7.5, cy - 6.0, 15.0, 11.0, bars, false, glyph_c);
            }
            NetTileIcon::WifiLimited => {
                ui.wifi_colored(cx - 8.5, cy - 5.5, 13.0, 10.0, 3, false, glyph_c);
                ui.net_bang(cx + 6.8, cy - 4.8, 9.6, glyph_c);
            }
            NetTileIcon::WifiIdle => {
                ui.wifi_colored(cx - 7.5, cy - 6.0, 15.0, 11.0, 3, false, pal.ink_dim_glyph);
            }
            NetTileIcon::WifiSlashed => {
                if pal.dark {
                    ui.wifi_slashed(cx - 7.5, cy - 6.0, 15.0, 11.0);
                } else {
                    ui.wifi_colored(cx - 7.5, cy - 6.0, 15.0, 11.0, 3, true, pal.ink_dim_glyph);
                    ui.line(cx - 6.0, cy - 5.0, cx + 6.0, cy + 5.0, 1.4, pal.ink_off_glyph);
                }
            }
            NetTileIcon::WifiBusy => {
                fly_wifi::spinner(ui, cx, cy, self.born.elapsed().as_secs_f32());
            }
        }

        if view.dual_wifi_dot != DualWifiDot::Hidden {
            let (dx, dy) = (cx + 10.0, cy + 10.0);
            let dot_c = match view.dual_wifi_dot {
                DualWifiDot::On => rgba4(COLOR_NET_DUAL_WIFI_ON),
                DualWifiDot::Off => rgba4(COLOR_NET_DUAL_WIFI_OFF),
                DualWifiDot::Hidden => unreachable!(),
            };
            ui.circle(dx, dy, 4.75, pal.dual_ring);
            ui.circle(dx, dy, 4.0, dot_c);
        }

        let title = if !st.net_loaded {
            crate::i18n::t("Network")
        } else {
            crate::i18n::t(view.title_key)
        };
        let sub = if !st.net_loaded {
            crate::i18n::t("Checking Wi-Fi…").to_string()
        } else if !st.net_error.is_empty() && !st.net.wifi_toggling {
            crate::i18n::t(&st.net_error).to_string()
        } else {
            view.format_subtitle(crate::i18n::t)
        };
        let tx = x + 28.0 + 9.0;
        let (h1, h2) = (ui.line_h(12.5, 600), ui.line_h(11.0, 400));
        let ty = cy - (h1 + h2) / 2.0;
        ui.text(tx, ty, title, 12.5, 600, pal.ink_pri, w - (tx - x));
        ui.text(tx, ty + h1, &sub, 11.0, 400, pal.ink_sec, w - (tx - x));
    }

    fn draw_main(&mut self, ui: &mut Ui, st: &State) -> f32 {
        let pal = cc_pal(self.dark);
        let w = ui.w;
        let col = (w - 8.0) / 2.0;
        let row_h = 32.0;

        let right_h = 2.0 * (10.0 + row_h + 10.0) + 8.0;
        tile(ui, &pal, 0.0, 0.0, col, right_h);
        self.draw_net_toggle(ui, st, &pal, 10.0, 10.0, col - 20.0);

        let bt_sub = match st.bt {
            None if st.bt_looked => crate::i18n::t("Unavailable"),
            None => "",
            Some(true) => crate::i18n::t("On"),
            Some(false) => crate::i18n::t("Off"),
        };
        toggle(
            ui,
            &pal,
            10.0,
            10.0 + row_h + 10.0,
            col - 20.0,
            '\u{E702}',
            crate::i18n::t("Bluetooth"),
            bt_sub,
            st.bt == Some(true),
            ID_BT_DOT,
            ID_BT_TEXT,
        );

        let rx = col + 8.0;
        let th = 10.0 + row_h + 10.0;
        tile(ui, &pal, rx, 0.0, col, th);
        toggle(
            ui,
            &pal,
            rx + 10.0,
            10.0,
            col - 20.0,
            '\u{E708}',
            crate::i18n::t("Dark Mode"),
            if self.dark { crate::i18n::t("On") } else { crate::i18n::t("Off") },
            self.dark,
            ID_DARK,
            ID_DARK,
        );
        tile(ui, &pal, rx, th + 8.0, col, th);
        let mode = crate::i18n::t(sysctl::POWER_MODES[self.power].0);
        let saver = st.saver.unwrap_or(self.saver);
        let bat = st.battery;
        let bat_crit = bat.present && !bat.on_ac && bat.percent <= 10;
        let bat_low = bat.present && !bat.on_ac && bat.percent <= 20;
        let power_sub = if bat.present && self.show_battery_pct {
            format!("{mode} · {}%", bat.percent)
        } else if saver {
            format!("{mode} · {}", crate::i18n::t("Saver"))
        } else {
            mode.to_string()
        };
        let pg = match self.power {
            0 => '\u{EC0A}',
            _ => '\u{E945}',
        };
        let power_active = self.power != 1 || saver;
        let (p_circle, p_glyph, p_sub_c) = if bat_crit {
            (rgba4(COLOR_BADGE_RED), rgba4(COLOR_INK_DARK_PRIMARY), rgba4(COLOR_POWER_DANGER_INK))
        } else if bat_low {
            (rgba4(COLOR_TINT_ORANGE), rgba4(COLOR_INK_DARK_PRIMARY), pal.ink_sec)
        } else if power_active {
            (ACCENT4, white(0xFF), pal.ink_sec)
        } else {
            (pal.off_circle, pal.ink_off_glyph, pal.ink_sec)
        };
        toggle_styled(
            ui,
            &pal,
            rx + 10.0,
            th + 8.0 + 10.0,
            col - 20.0,
            pg,
            crate::i18n::t("Power Mode"),
            &power_sub,
            p_circle,
            p_glyph,
            p_sub_c,
            ID_POWER_DOT,
            ID_POWER_TEXT,
        );
        let mut y = right_h + 8.0;

        // display and sound
        let title_h = ui.line_h(12.5, 600);
        let ext = st.monitors.as_ref().and_then(|m| m.first()).map(|m| m.level as f32 / 100.0);
        for (id, text_id, title, v) in [
            (ID_BRIGHT, ID_DISPLAY_TEXT, "Display", st.brightness.or(ext)),
            (ID_VOL, ID_SOUND_TEXT, "Sound", st.volume),
        ] {
            if id == ID_BRIGHT && v.is_none() && st.monitors.is_some() {
                continue;
            }
            let h = 10.0 + title_h + 8.0 + 26.0 + 10.0;
            tile(ui, &pal, 0.0, y, w, h);
            if ui.hit(text_id, 4.0, y + 4.0, w - 8.0, title_h + 12.0) {
                ui.fill(4.0, y + 4.0, w - 8.0, title_h + 12.0, 8.0, pal.hover_soft);
            }
            ui.text(12.0, y + 10.0, crate::i18n::t(title), 12.5, 600, pal.ink_pri, 0.0);
            ui.glyph(w - 16.0, y + 10.0 + title_h / 2.0, '\u{E76C}', 9.0, pal.ink_muted);
            let sy = y + 10.0 + title_h + 8.0;
            let v = self.drag.filter(|d| d.0 == id).map(|d| d.1).or(v).unwrap_or(0.0);
            let g = if id == ID_BRIGHT { '\u{E706}' } else { vol_glyph(v) };
            slider(ui, &pal, id, 10.0, sy, SLIDER_W, v, g);
            y += h + 8.0;
        }

        // now playing
        if let Some(m) = &st.media {
            let h = 60.0;
            tile(ui, &pal, 0.0, y, w, h);
            let (ax, ay) = (10.0, y + 10.0);
            ui.fill(ax, ay, 40.0, 40.0, 7.0, pal.off_circle);
            if let Some(a) = &m.art {
                let side = a.width().min(a.height()) as f32;
                let (sw, sh) = (40.0 * a.width() as f32 / side, 40.0 * a.height() as f32 / side);
                ui.image_rounded(a, ax - (sw - 40.0) / 2.0, ay - (sh - 40.0) / 2.0, sw, sh, (ax, ay, 40.0, 40.0), 7.0);
            }
            let ctrl_w = 3.0 * 28.0;
            let tx = ax + 40.0 + 10.0;
            let tw = w - tx - ctrl_w - 10.0 - 6.0;
            let (h1, h2) = (ui.line_h(13.0, 600), ui.line_h(11.5, 400));
            let ty = y + (h - h1 - h2) / 2.0;
            ui.text(tx, ty, &m.title, 13.0, 600, pal.ink_pri, tw);
            ui.text(tx, ty + h1, &m.artist, 11.5, 400, pal.ink_sec, tw);
            let mut bx = w - 10.0 - ctrl_w;
            for (id, g, size) in [
                (ID_PREV, '\u{E892}', 13.0),
                (ID_PLAY, if m.playing { '\u{E769}' } else { '\u{E768}' }, 15.0),
                (ID_NEXT, '\u{E893}', 13.0),
            ] {
                let by = y + (h - 28.0) / 2.0;
                if ui.hit(id, bx, by, 28.0, 28.0) {
                    ui.fill(bx, by, 28.0, 28.0, 14.0, pal.hover_bg);
                }
                ui.glyph(bx + 14.0, by + 14.0, g, size, pal.ink_pri);
                bx += 28.0;
            }
            y += h + 8.0;
        }

        // Tray apps: the apps hidden from the Dock stay reachable here.
        if self.show_tray {
            let tray_n = crate::tray_apps::count();
            let th = 32.0;
            if ui.hit(ID_TRAY_ROW, 0.0, y, w, th) {
                ui.fill(0.0, y, w, th, 10.0, pal.hover_soft);
            } else {
                ui.fill(0.0, y, w, th, 10.0, pal.footer_bg);
            }
            ui.glyph(18.0, y + th / 2.0, '\u{E71D}', 11.5, pal.ink_pri);
            let tray_label = if tray_n == 0 {
                crate::i18n::t("Tray apps").to_string()
            } else {
                crate::i18n::fill("Tray apps ({})", &tray_n.to_string())
            };
            ui.text_mid(34.0, y + th / 2.0, &tray_label, 11.5, 500, pal.ink_pri, w - 60.0);
            ui.glyph(w - 16.0, y + th / 2.0, '\u{E76C}', 9.0, pal.ink_muted);
            y += th + 8.0;
        }

        // DSG4-M05 footer quick actions: System Settings & MacDock Settings (HC hover #0066CCFF)
        let fh = 32.0;
        let fw = (w - 8.0) / 2.0;
        if ui.hit(ID_WINRUST_SETTINGS, 0.0, y, fw, fh) {
            ui.fill(0.0, y, fw, fh, 10.0, pal.footer_hov);
        } else {
            ui.fill(0.0, y, fw, fh, 10.0, pal.footer_bg);
        }
        ui.text_mid(10.0, y + fh / 2.0, crate::i18n::t("System Settings"), 11.5, 500, pal.ink_pri, fw - 20.0);
        let fx = fw + 8.0;
        let md_bg = if ui.hit(ID_MACDOCK_SETTINGS, fx, y, fw, fh) {
            rgba4(COLOR_ACCENT_BLUE_HOVER_HC)
        } else {
            rgba4(COLOR_ACCENT_BLUE_IDLE)
        };
        ui.fill(fx, y, fw, fh, 10.0, md_bg);
        ui.text_mid(fx + 10.0, y + fh / 2.0, crate::i18n::t("MacDock Settings"), 11.5, 600, white(0xFF), fw - 20.0);
        y + fh
    }

    fn draw_tray(&mut self, ui: &mut Ui) -> f32 {
        let pal = cc_pal(self.dark);
        let w = ui.w;
        let mut y = header(ui, &pal, crate::i18n::t("Tray apps"));
        let apps = crate::tray_apps::snapshot();
        if apps.is_empty() {
            y = note(ui, &pal, y, w, crate::i18n::t("No apps hidden in tray"));
            y = note(ui, &pal, y, w, crate::i18n::t("Right-click a Dock icon → Hide in Tray"));
            return footer(ui, &pal, y, w, crate::i18n::t("Taskbar Settings…"));
        }
        if ui.hit(ID_TRAY_RESTORE_ALL, 0.0, y, w, 30.0) {
            ui.fill(0.0, y, w, 30.0, 8.0, pal.hover_bg);
        }
        ui.text_mid(10.0, y + 15.0, crate::i18n::t("Restore all"), 11.5, 500, pal.ink_pri, w - 20.0);
        y += 34.0;
        for (i, app) in apps.iter().take(MAX_ROWS).enumerate() {
            let sub = if app.title.is_empty() { app.name.clone() } else { app.title.clone() };
            y += choice_row(
                ui,
                &pal,
                ID_TRAY_RESTORE_BASE + i as u32,
                y,
                w,
                '\u{E71D}',
                &app.name,
                Some(&sub),
                true,
            );
        }
        footer(ui, &pal, y, w, crate::i18n::t("Taskbar Settings…"))
    }

    fn draw_network(&mut self, ui: &mut Ui, snap: &NetSnapshot) -> f32 {
        let pal = cc_pal(self.dark);
        let w = ui.w;
        let mut y = header(ui, &pal, crate::i18n::t("Network"));
        let has_wifi = snap.wifi_radio.is_present();
        let show_eth = snap.ethernet != LinkLevel::None || (snap.has_any_adapter && !has_wifi);

        if snap.vpn_active && !show_eth {
            draw_vpn_pill(ui, &pal, w - 53.0, 4.0);
        }

        if show_eth {
            if has_wifi {
                ui.text(10.0, y, crate::i18n::t("Ethernet"), 11.5, 600, pal.ink_muted, 0.0);
                y += 18.0;
            } else {
                y += 2.0;
            }
            let ch = 42.0;
            ui.fill(0.0, y, w, ch, 10.0, pal.eth_card_bg);
            ui.outline(0.0, y, w, ch, 10.0, 0.8, pal.eth_card_rim);
            let cy = y + ch / 2.0;
            let (ec, eg, esub) = match snap.ethernet {
                LinkLevel::Internet => (rgba4(COLOR_NET_ETHERNET), white(0xFF), "Connected"),
                LinkLevel::Constrained => (rgba4(COLOR_NET_LIMITED), rgba4(COLOR_NET_LIMITED_ON), "Action needed"),
                LinkLevel::Local => (rgba4(COLOR_NET_LIMITED), rgba4(COLOR_NET_LIMITED_ON), "No internet"),
                LinkLevel::None => (pal.off_circle, pal.ink_off_glyph, "Disconnected"),
            };
            ui.circle(24.0, cy, 13.0, ec);
            ui.glyph(24.0, cy, '\u{E839}', 12.0, eg);
            let tx = 46.0;
            let right_pad = if snap.vpn_active { 62.0 } else { 12.0 };
            let (h1, h2) = (ui.line_h(12.5, 500), ui.line_h(11.0, 400));
            let ty = cy - (h1 + h2) / 2.0;
            ui.text(tx, ty, crate::i18n::t("Ethernet"), 12.5, 500, pal.ink_pri, w - tx - right_pad);
            ui.text(tx, ty + h1, crate::i18n::t(esub), 11.0, 400, pal.ink_sec, w - tx - right_pad);
            if snap.vpn_active {
                draw_vpn_pill(ui, &pal, w - 53.0, y + 11.0);
            }
            y += ch;
        }

        if has_wifi {
            if show_eth {
                y += 8.0;
                ui.fill(6.0, y, w - 12.0, 1.0, 0.0, pal.divider);
                y += 8.0;
            }
            y = self.wifi.draw_embedded(ui, y, snap.wifi_toggling, true);
        } else {
            y += 8.0;
            let bh = 40.0;
            ui.fill(0.0, y, w, bh, 8.0, pal.note_box_bg);
            ui.outline(0.0, y, w, bh, 8.0, 0.8, pal.note_box_rim);
            let l1 = if snap.ethernet != LinkLevel::None {
                "Wi-Fi unavailable · using Ethernet"
            } else {
                "Wi-Fi unavailable"
            };
            ui.text_mid(12.0, y + 14.0, crate::i18n::t(l1), 11.0, 500, pal.ink_pri, w - 24.0);
            ui.text_mid(
                12.0,
                y + 28.0,
                crate::i18n::t("Wi-Fi adapter not detected."),
                10.5,
                400,
                pal.ink_sec,
                w - 24.0,
            );
            y += bh;
        }

        let footer_key = if has_wifi && snap.ethernet == LinkLevel::None {
            "Wi-Fi Settings…"
        } else {
            "Network Settings…"
        };
        footer(ui, &pal, y, w, crate::i18n::t(footer_key))
    }

    fn draw_power(&mut self, ui: &mut Ui, st: &State) -> f32 {
        let pal = cc_pal(self.dark);
        let w = ui.w;
        let mut y = header(ui, &pal, crate::i18n::t("Power Mode"));

        if st.battery.present {
            let b = st.battery;
            let card_h = 84.0;
            tile(ui, &pal, 0.0, y, w, card_h);
            ui.text_mid(12.0, y + 14.0, crate::i18n::t("Battery"), 12.0, 600, pal.ink_pri, 0.0);

            let (chip_c, chip_key) = if b.charging {
                (rgba4(COLOR_TINT_GREEN), "Charging")
            } else if b.on_ac {
                (rgba4(COLOR_TINT_GREEN), "Plugged in")
            } else if b.percent <= 10 {
                (rgba4(COLOR_BADGE_RED), "Critical")
            } else if b.percent <= 20 {
                (rgba4(COLOR_TINT_ORANGE), "Low")
            } else {
                (rgba4(COLOR_TINT_GREEN), "On battery")
            };
            let chip_lbl = crate::i18n::t(chip_key);
            let chip_w = (ui.text_w(chip_lbl, 10.0, 700) + 16.0).max(42.0);
            let chip_x = w - 12.0 - chip_w;
            ui.fill(chip_x, y + 5.0, chip_w, 18.0, 9.0, chip_c);
            let lw = ui.text_w(chip_lbl, 10.0, 700);
            ui.text_mid(chip_x + (chip_w - lw) / 2.0, y + 14.0, chip_lbl, 10.0, 700, rgba4(COLOR_INK_DARK_PRIMARY), 0.0);

            // Row 2: vector battery icon (34x16), optional percentage, remaining time
            let iy = y + 34.0;
            ui.outline(12.0, iy, 30.5, 16.0, 3.2, 1.4, pal.bat_outline);
            ui.fill(43.5, iy + 4.8, 2.5, 6.4, 1.0, pal.bat_outline);
            let frac = (b.percent as f32 / 100.0).clamp(0.0, 1.0);
            let inner_w = (26.5 * frac).max(if b.percent > 0 { 2.0 } else { 0.0 });
            ui.fill(14.0, iy + 2.0, inner_w, 12.0, 1.6, chip_c);

            let mut left_end = 52.0;
            if self.show_battery_pct {
                let pct_s = format!("{}%", b.percent);
                let pw = ui.text_mid(54.0, y + 42.0, &pct_s, 22.0, 600, pal.ink_pri, 0.0);
                left_end = 54.0 + pw + 8.0;
            }
            let time_s = format_battery_time(&b);
            let time_max = (w - 12.0 - left_end).max(40.0);
            let tw = ui.text_w(&time_s, 9.8, 400).min(time_max);
            ui.text_mid(w - 12.0 - tw, y + 42.0, &time_s, 9.8, 400, pal.ink_sec, time_max);

            // Row 3: progress bar (265x6) with 10% and 20% threshold ticks
            let bx = 12.0;
            let bw = (w - 24.0).max(40.0);
            let by = y + 66.0;
            ui.fill(bx, by, bw, 6.0, 3.0, pal.bat_track);
            let fw = (bw * frac).max(if b.percent > 0 { 4.0 } else { 0.0 });
            ui.fill(bx, by, fw, 6.0, 3.0, chip_c);
            ui.line(bx + bw * 0.10, by - 2.0, bx + bw * 0.10, by + 8.0, 0.9, (0xFF, 0x45, 0x3A, 0xAA));
            ui.line(bx + bw * 0.20, by - 2.0, bx + bw * 0.20, by + 8.0, 0.9, (0xFF, 0x9F, 0x0A, 0xAA));

            y += card_h + 8.0;
        }

        for (i, (name, _)) in sysctl::POWER_MODES.iter().enumerate() {
            let g = ['\u{EC0A}', '\u{E83F}', '\u{E945}'][i];
            y += choice_row(ui, &pal, ID_PM + i as u32, y, w, g, crate::i18n::t(name), None, self.power == i);
        }
        if st.saver.unwrap_or(self.saver) {
            y += 6.0;
            let bh = 40.0;
            ui.fill(0.0, y, w, bh, 8.0, (0xFF, 0x9F, 0x0A, 0x26));
            ui.outline(0.0, y, w, bh, 8.0, 0.9, (0xFF, 0x9F, 0x0A, 0x73));
            let ink = pal.saver_ink;
            ui.glyph(16.0, y + bh / 2.0, '\u{EC0A}', 11.5, ink);
            let msg = crate::i18n::t("Energy Saver is on, so Windows runs at Efficiency until it turns off.");
            let max_w = (w - 40.0).max(80.0);
            let lh = ui.line_h(10.5, 400);
            let lines = ui.wrapped_lines(msg, 10.5, 400, max_w);
            let total_th = lines.len().max(1) as f32 * lh;
            let ty = y + ((bh - total_th) / 2.0).max(0.0);
            for (idx, line) in lines.iter().enumerate() {
                ui.text(30.0, ty + idx as f32 * lh, line, 10.5, 400, ink, max_w);
            }
            y += bh;
        }
        footer(ui, &pal, y, w, crate::i18n::t("Power Settings…"))
    }

    fn draw_sound(&mut self, ui: &mut Ui, st: &State) -> f32 {
        let pal = cc_pal(self.dark);
        let w = ui.w;
        let mut y = header(ui, &pal, crate::i18n::t("Sound"));
        let v = self.drag.filter(|d| d.0 == ID_VOL).map(|d| d.1).or(st.volume).unwrap_or(0.0);
        slider(ui, &pal, ID_VOL, 10.0, y, SLIDER_W, v, vol_glyph(v));
        y += 26.0 + 12.0;
        y = section(ui, &pal, y, crate::i18n::t("Output"));
        match &st.outputs {
            None => y += note(ui, &pal, y, w, crate::i18n::t("Loading…")),
            Some(o) if o.is_empty() => y += note(ui, &pal, y, w, crate::i18n::t("No output devices")),
            Some(outs) => {
                for (i, o) in outs.iter().take(MAX_ROWS).enumerate() {
                    let n = o.name.to_lowercase();
                    let g = if ["headphone", "headset", "earbud", "buds", "airpods"].iter().any(|k| n.contains(k)) {
                        '\u{E7F6}'
                    } else {
                        '\u{E767}'
                    };
                    y += choice_row(ui, &pal, ID_OUT + i as u32, y, w, g, &o.name, None, o.default);
                }
            }
        }
        footer(ui, &pal, y, w, crate::i18n::t("Sound Settings…"))
    }

    fn draw_display(&mut self, ui: &mut Ui, st: &State) -> f32 {
        let pal = cc_pal(self.dark);
        let w = ui.w;
        let mut y = header(ui, &pal, crate::i18n::t("Display"));
        let lh = ui.line_h(11.5, 600);
        let mut any = false;
        if let Some(b) = st.brightness {
            any = true;
            ui.text(10.0, y, crate::i18n::t("Built-in Display"), 11.5, 600, pal.ink_sec, w - 20.0);
            y += lh + 4.0;
            let v = self.drag.filter(|d| d.0 == ID_BRIGHT).map(|d| d.1).unwrap_or(b);
            slider(ui, &pal, ID_BRIGHT, 10.0, y, SLIDER_W, v, '\u{E706}');
            y += 26.0 + 10.0;
        }
        for (i, m) in st.monitors.iter().flatten().take(MAX_ROWS).enumerate() {
            any = true;
            let id = ID_MON + i as u32;
            ui.text(10.0, y, &m.name, 11.5, 600, pal.ink_sec, w - 20.0);
            y += lh + 4.0;
            let v = self.drag.filter(|d| d.0 == id).map(|d| d.1).unwrap_or(m.level as f32 / 100.0);
            slider(ui, &pal, id, 10.0, y, SLIDER_W, v, '\u{E706}');
            y += 26.0 + 10.0;
        }
        if !any {
            let msg = if st.monitors.is_none() {
                "Looking for displays…"
            } else {
                "This display's brightness can't be changed from Windows (DDC/CI is off or unsupported)."
            };
            y += note(ui, &pal, y, w, crate::i18n::t(msg));
        }
        y += 2.0;
        let rh = 32.0;
        if ui.hit(ID_DARK, 0.0, y, w, rh) {
            ui.fill(0.0, y, w, rh, 8.0, pal.hover_bg);
        }
        ui.glyph(22.0, y + rh / 2.0, '\u{E708}', 13.0, pal.ink_pri);
        ui.text_mid(42.0, y + rh / 2.0, crate::i18n::t("Dark Mode"), 12.5, 500, pal.ink_pri, w - 42.0 - 52.0);
        cc_switch(ui, &pal, ID_DARK, w - 10.0 - 36.0, y + (rh - 20.0) / 2.0, self.dark);
        y += rh;
        footer(ui, &pal, y, w, crate::i18n::t("Display Settings…"))
    }

    fn draw_bluetooth(&mut self, ui: &mut Ui, st: &State) -> f32 {
        let pal = cc_pal(self.dark);
        let w = ui.w;
        let mut y = header(ui, &pal, crate::i18n::t("Bluetooth"));
        if let Some(on) = st.bt {
            cc_switch(ui, &pal, ID_BT_DOT, w - 10.0 - 36.0, 4.0, on);
        }
        match st.bt {
            None if st.bt_looked => y += note(ui, &pal, y, w, crate::i18n::t("No Bluetooth adapter found.")),
            None => y += note(ui, &pal, y, w, crate::i18n::t("Loading…")),
            Some(false) => y += note(ui, &pal, y, w, crate::i18n::t("Bluetooth is off.")),
            Some(true) => {
                y = section(ui, &pal, y, crate::i18n::t("My Devices"));
                let batt = crate::wireless::devices().0;
                match &st.bt_devs {
                    None => y += note(ui, &pal, y, w, crate::i18n::t("Looking for devices…")),
                    Some(d) if d.is_empty() => y += note(ui, &pal, y, w, crate::i18n::t("No paired devices")),
                    Some(devs) => {
                        for (i, d) in devs.iter().take(MAX_ROWS).enumerate() {
                            let mut sub = crate::i18n::t(if d.connected { "Connected" } else { "Not Connected" }).to_string();
                            let n = d.name.to_lowercase();
                            if let Some(b) = batt.iter().find(|b| {
                                b.known && {
                                    let bn = b.name.to_lowercase();
                                    bn.contains(&n) || n.contains(&bn)
                                }
                            }) {
                                sub = format!("{sub} · {}%", b.level);
                            }
                            let g = if ["headphone", "headset", "earbud", "buds", "airpods"].iter().any(|k| n.contains(k)) {
                                '\u{E7F6}'
                            } else if n.contains("mouse") || n.contains("mx ") {
                                '\u{E962}'
                            } else if n.contains("keyboard") || n.contains("keys") {
                                '\u{E765}'
                            } else if n.contains("controller") || n.contains("gamepad") {
                                '\u{E7FC}'
                            } else {
                                '\u{E702}'
                            };
                            y += choice_row(ui, &pal, ID_BT_DEV + i as u32, y, w, g, &d.name, Some(&sub), d.connected);
                        }
                    }
                }
            }
        }
        footer(ui, &pal, y, w, crate::i18n::t("Bluetooth Settings…"))
    }
}

fn cc_switch(ui: &mut Ui, pal: &CcPal, id: u32, x: f32, y: f32, on: bool) {
    ui.hit(id, x, y, 36.0, 20.0);
    let track = if on { ACCENT4 } else if pal.dark { white(0x40) } else { (0, 0, 0, 0x26) };
    ui.fill(x, y, 36.0, 20.0, 10.0, track);
    let kx = if on { x + 36.0 - 18.0 } else { x + 2.0 };
    ui.circle(kx + 8.0, y + 11.0, 8.0, (0, 0, 0, 0x30));
    ui.circle(kx + 8.0, y + 10.0, 8.0, white(255));
}

fn draw_vpn_pill(ui: &mut Ui, pal: &CcPal, x: f32, y: f32) {
    ui.fill(x, y, 42.0, 20.0, 6.0, (0x0A, 0x84, 0xFF, 0x33));
    ui.outline(x, y, 42.0, 20.0, 6.0, 0.9, (0x0A, 0x84, 0xFF, 0x88));
    let lw = ui.text_w("VPN", 9.5, 700);
    ui.text_mid(x + (42.0 - lw) / 2.0, y + 10.0, "VPN", 9.5, 700, pal.vpn_ink, 0.0);
}

fn vol_glyph(v: f32) -> char {
    if v <= 0.001 {
        '\u{E74F}'
    } else if v < 0.34 {
        '\u{E993}'
    } else if v < 0.67 {
        '\u{E994}'
    } else {
        '\u{E995}'
    }
}

fn header(ui: &mut Ui, pal: &CcPal, title: &str) -> f32 {
    if ui.hit(ID_BACK, 0.0, 0.0, 28.0, 28.0) {
        ui.circle(14.0, 14.0, 14.0, pal.hover_bg);
    }
    ui.glyph(14.0, 14.0, '\u{E76B}', 11.0, pal.ink_pri);
    ui.text_mid(32.0, 14.0, title, 13.5, 600, pal.ink_pri, 0.0);
    36.0
}

fn section(ui: &mut Ui, pal: &CcPal, y: f32, label: &str) -> f32 {
    ui.text(10.0, y, label, 11.5, 600, pal.ink_muted, 0.0);
    y + ui.line_h(11.5, 600) + 4.0
}

fn note(ui: &mut Ui, pal: &CcPal, y: f32, w: f32, msg: &str) -> f32 {
    ui.text_wrap(10.0, y, msg, 11.5, 400, pal.ink_sec, w - 20.0) + 6.0
}

#[allow(clippy::too_many_arguments)]
fn choice_row(ui: &mut Ui, pal: &CcPal, id: u32, y: f32, w: f32, g: char, title: &str, sub: Option<&str>, on: bool) -> f32 {
    let h = if sub.is_some() { 42.0 } else { 36.0 };
    if ui.hit(id, 0.0, y, w, h) {
        ui.fill(0.0, y, w, h, 8.0, pal.hover_bg);
    }
    let cy = y + h / 2.0;
    ui.circle(24.0, cy, 13.0, if on { ACCENT4 } else { pal.off_circle });
    ui.glyph(24.0, cy, g, 12.0, if on { white(0xFF) } else { pal.ink_off_glyph });
    let tx = 46.0;
    let tw = w - tx - 30.0;
    match sub {
        Some(s) => {
            let (h1, h2) = (ui.line_h(12.5, 500), ui.line_h(11.0, 400));
            let ty = cy - (h1 + h2) / 2.0;
            ui.text(tx, ty, title, 12.5, 500, pal.ink_pri, tw);
            ui.text(tx, ty + h1, s, 11.0, 400, pal.ink_sec, tw);
        }
        None => {
            ui.text_mid(tx, cy, title, 12.5, 500, pal.ink_pri, tw);
        }
    }
    if on && sub.is_none() {
        ui.glyph(w - 16.0, cy, '\u{E73E}', 11.0, pal.ink_pri);
    }
    h
}

fn footer(ui: &mut Ui, pal: &CcPal, y: f32, w: f32, label: &str) -> f32 {
    ui.fill(6.0, y + 5.0, w - 12.0, 1.0, 0.0, pal.divider);
    let ry = y + 10.0;
    if ui.hit(ID_FOOTER, 0.0, ry, w, 28.0) {
        ui.fill(0.0, ry, w, 28.0, 8.0, pal.hover_bg);
    }
    ui.text_mid(10.0, ry + 14.0, label, 12.5, 400, pal.ink_pri, w - 20.0);
    ry + 28.0
}

fn tile(ui: &mut Ui, pal: &CcPal, x: f32, y: f32, w: f32, h: f32) {
    ui.fill(x, y, w, h, 12.0, pal.tile_bg);
    ui.outline(x, y, w, h, 12.0, 1.0, pal.tile_rim);
}

#[allow(clippy::too_many_arguments)]
fn toggle(ui: &mut Ui, pal: &CcPal, x: f32, y: f32, w: f32, g: char, title: &str, sub: &str, on: bool, dot_id: u32, text_id: u32) {
    let circle_c = if on { ACCENT4 } else { pal.off_circle };
    let glyph_c = if on { white(0xFF) } else { pal.ink_off_glyph };
    toggle_styled(ui, pal, x, y, w, g, title, sub, circle_c, glyph_c, pal.ink_sec, dot_id, text_id);
}

#[allow(clippy::too_many_arguments)]
fn toggle_styled(
    ui: &mut Ui,
    pal: &CcPal,
    x: f32,
    y: f32,
    w: f32,
    g: char,
    title: &str,
    sub: &str,
    circle_c: (u8, u8, u8, u8),
    glyph_c: (u8, u8, u8, u8),
    sub_c: (u8, u8, u8, u8),
    dot_id: u32,
    text_id: u32,
) {
    let row_h = 32.0;
    let cy = y + row_h / 2.0;
    ui.hit(text_id, x, y, w, row_h);
    ui.hit(dot_id, x, cy - 14.0, 28.0, 28.0);
    ui.circle(x + 14.0, cy, 14.0, circle_c);
    ui.glyph(x + 14.0, cy, g, 13.0, glyph_c);
    let tx = x + 28.0 + 9.0;
    let (h1, h2) = (ui.line_h(12.5, 600), ui.line_h(11.0, 400));
    let ty = cy - (h1 + h2) / 2.0;
    ui.text(tx, ty, title, 12.5, 600, pal.ink_pri, w - (tx - x));
    ui.text(tx, ty + h1, sub, 11.0, 400, sub_c, w - (tx - x));
}

fn slider(ui: &mut Ui, pal: &CcPal, id: u32, x: f32, y: f32, w: f32, v: f32, g: char) {
    let h = 26.0;
    ui.hit(id, x, y, w, h);
    ui.fill(x, y, w, h, 13.0, pal.slider_track);
    let fw = h + (w - h) * v.clamp(0.0, 1.0);
    ui.fill(x, y, fw, h, 13.0, pal.slider_fill);
    if let Some(rim) = pal.slider_rim {
        ui.outline(x, y, fw, h, 13.0, 0.9, rim);
    }
    ui.glyph(x + 8.0 + 6.0, y + h / 2.0, g, 12.0, pal.slider_glyph);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net_model::RadioHwState;

    #[test]
    #[ignore]
    fn cc_snapshot() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        for (lang, sfx) in [("en", ""), ("id", "_id")] {
            crate::i18n::set(lang);
            let mut cc = ControlCenter::with_battery_percent(true);
            {
                let mut s = lock_unpoisoned(&cc.st);
                s.net = NetSnapshot {
                    ethernet: LinkLevel::Internet,
                    wifi_radio: RadioHwState::On,
                    wifi_level: LinkLevel::Internet,
                    wifi_ssid: Some("Home".into()),
                    wifi_bars: 3,
                    has_any_adapter: true,
                    vpn_active: true,
                    ..Default::default()
                };
                s.net_loaded = true;
                s.bt = Some(true);
                s.bt_looked = true;
                s.volume = sysctl::volume();
                s.brightness = sysctl::brightness().map(|b| b as f32 / 100.0);
                s.saver = Some(false);
                s.monitors = Some(sysctl::monitors());
                s.outputs = Some(sysctl::audio_outputs());
                s.bt_devs = Some(sysctl::bt_paired());
            }
            for (page, name) in [
                (Page::Main, "main"),
                (Page::Network, "network"),
                (Page::Power, "power"),
                (Page::Sound, "sound"),
                (Page::Display, "display"),
                (Page::Bluetooth, "bluetooth"),
            ] {
                cc.page = page;
                let (w, h, px) = crate::flyout::snapshot(&mut cc, 1.25);
                let path = format!(r"{}\target\cc_{name}{sfx}.png", env!("CARGO_MANIFEST_DIR"));
                assert!(crate::gfx::save_png(&path, w, h, &px));
            }
        }
        crate::i18n::set("en");
    }
}
