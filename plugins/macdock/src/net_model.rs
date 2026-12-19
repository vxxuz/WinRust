//! Pure-Rust network classification, dual-NIC aggregation, and concurrency guards (`R4`, `D3`, `D12`).
//!
//! Compiles on both Linux and Windows so unit and contract tests verify all 14 `S01`–`S14` scenarios,
//! IANA interface filtering, tie-breaking (`LAN > Wi-Fi`), VPN-over-Wi-Fi preservation, and RAII/throttle
//! guards deterministically via `cargo test --lib`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Normalized `NetworkConnectivityLevel` ordered by reachability priority (`Internet > Constrained > Local > None`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum LinkLevel {
    #[default]
    None = 0,
    Local = 1,
    Constrained = 2,
    Internet = 3,
}

/// Hardware/OS state of the primary `RadioKind::WiFi` radio.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RadioHwState {
    #[default]
    Absent,
    Off,
    On,
    DisabledBySystem,
    Unknown,
}

impl RadioHwState {
    /// Returns `Some(true)` for `On`, `Some(false)` for `Off`, and `None` when absent/unswitchable.
    pub const fn as_on_opt(self) -> Option<bool> {
        match self {
            Self::On => Some(true),
            Self::Off => Some(false),
            Self::Absent | Self::DisabledBySystem | Self::Unknown => None,
        }
    }

    /// True when a Wi-Fi radio object exists (not `Absent`).
    pub const fn is_present(self) -> bool {
        !matches!(self, Self::Absent)
    }
}

/// Structured outcome of a WinRT `Radio::SetStateAsync` call (`rnd4_sa3` §4.1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RadioToggleResult {
    Applied(bool),
    NoRadio,
    DeniedByUser,
    DeniedBySystem,
    HardwareBlocked,
    Failed(u32),
}

/// Physical/virtual classification derived from `IanaInterfaceType` and WinRT profile flags.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InterfaceKind {
    Ethernet,
    Wifi,
    Cellular,
    VpnOrVirtual,
    Loopback,
    Other,
}

/// Snapshot of a single WinRT `ConnectionProfile` fed into [`aggregate_profiles`].
///
/// `signal_bars` holds the raw WinRT `GetSignalBars()` value (`0..=5`; pass `5` when unavailable).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawNetProfile {
    pub if_type: u32,
    pub is_wlan: bool,
    pub is_wwan: bool,
    pub level: LinkLevel,
    pub is_internet_default: bool,
    pub ssid: Option<String>,
    pub profile_name: Option<String>,
    pub signal_bars: u8,
}

/// Aggregated physical network state consumed by `ControlCenter` (`fly_cc.rs`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct NetSnapshot {
    pub ethernet: LinkLevel,
    pub ethernet_name: Option<String>,
    pub wifi_radio: RadioHwState,
    pub wifi_level: LinkLevel,
    pub wifi_ssid: Option<String>,
    pub wifi_bars: u8,
    pub has_any_adapter: bool,
    pub vpn_active: bool,
    pub wifi_toggling: bool,
    pub wifi_turning_on: bool,
}

/// Icon variant rendered inside the `28×28` DIP Control Center network circle (`DSG4-M05`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NetTileIcon {
    Lan,
    LanLimited,
    LanOff,
    WifiBars(u8),
    WifiLimited,
    WifiIdle,
    WifiSlashed,
    WifiBusy,
}

/// Semantic background circle fill for the Control Center network tile (`D12`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NetTileCircle {
    Accent,
    Limited,
    Off,
    Busy,
}

/// Click action when the user clicks the `28×28` DIP circular icon button (`ID_WIFI_DOT`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NetDotAction {
    OpenNetworkPage,
    ToggleWifi(bool),
    Ignore,
}

/// Dual-NIC `8×8` DIP Wi-Fi radio status micro-dot displayed at `(+10, +10)` when Ethernet is primary.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DualWifiDot {
    Hidden,
    On,
    Off,
}

/// Deterministic render view produced by [`classify_net_tile`] for `S01`–`S14` and `BUSY`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetTileView {
    pub scenario: &'static str,
    pub icon: NetTileIcon,
    pub circle: NetTileCircle,
    /// `true` when rendered on `#FFD60AFF` (`D12`), requiring `#1C1C1EFF` foreground glyph (`12.05:1`).
    pub dark_glyph: bool,
    pub dual_wifi_dot: DualWifiDot,
    pub title_key: &'static str,
    pub subtitle_key: &'static str,
    pub subtitle_ssid: Option<String>,
    pub subtitle_prefix_wifi: bool,
    pub dot_action: NetDotAction,
    pub show_wifi_switch: bool,
    pub wifi_switch_on: bool,
}

/// Backwards-compatible alias for [`NetTileView`].
pub type NetTileState = NetTileView;

impl NetTileView {
    /// Formats the localized subtitle using `translate` (`crate::i18n::t` in runtime UI).
    pub fn format_subtitle(&self, translate: impl Fn(&str) -> &str) -> String {
        if let Some(ref ssid) = self.subtitle_ssid {
            if !ssid.is_empty() {
                return if self.subtitle_prefix_wifi {
                    format!("Wi-Fi: {ssid}")
                } else {
                    ssid.clone()
                };
            }
        }
        translate(self.subtitle_key).to_string()
    }
}

/// Maps raw WinRT signal bars (`0..=5`) to the 0..=3 bar scale drawn by `draw_wifi`.
pub const fn net_bars(signal: u8) -> u8 {
    match signal {
        4.. => 3,
        2 | 3 => 2,
        1 => 1,
        _ => 0,
    }
}

/// Classifies a WinRT `ConnectionProfile` using `IanaInterfaceType` before WLAN/WWAN flags.
///
/// Loopback (`24`) and virtual/VPN tunnels (`53`, `131`) are never classified as physical Ethernet
/// so VPN-over-Wi-Fi preserves its Wi-Fi tile identity.
pub const fn classify_iana_interface(if_type: u32, is_wlan: bool, is_wwan: bool) -> InterfaceKind {
    match if_type {
        24 => InterfaceKind::Loopback,
        53 | 131 => InterfaceKind::VpnOrVirtual,
        71 => InterfaceKind::Wifi,
        243 | 244 => InterfaceKind::Cellular,
        _ if is_wlan => InterfaceKind::Wifi,
        _ if is_wwan => InterfaceKind::Cellular,
        6 | 62 | 69 | 117 => InterfaceKind::Ethernet,
        _ => InterfaceKind::Other,
    }
}

/// Aggregates WinRT connection profiles into a single [`NetSnapshot`].
///
/// Keeps `wifi_ssid` even when Ethernet owns the default internet route (dual-NIC `S04`),
/// sets `vpn_active` when an active `53 | 131` tunnel is the default internet route, and
/// converts raw `signal_bars` (`0..=5`) through [`net_bars`].
pub fn aggregate_profiles(profiles: &[RawNetProfile], wifi_radio: RadioHwState) -> NetSnapshot {
    let mut snap = NetSnapshot {
        wifi_radio,
        has_any_adapter: wifi_radio.is_present(),
        ..Default::default()
    };

    let mut best_eth_key: Option<(LinkLevel, bool)> = None;
    let mut best_wifi_key: Option<(LinkLevel, bool, u8)> = None;

    for p in profiles {
        let kind = classify_iana_interface(p.if_type, p.is_wlan, p.is_wwan);
        match kind {
            InterfaceKind::VpnOrVirtual => {
                if p.level != LinkLevel::None && p.is_internet_default {
                    snap.vpn_active = true;
                }
            }
            InterfaceKind::Ethernet => {
                snap.has_any_adapter = true;
                let key = (p.level, p.is_internet_default);
                if best_eth_key.is_none_or(|cur| key > cur) {
                    best_eth_key = Some(key);
                    snap.ethernet = p.level;
                    snap.ethernet_name = p
                        .profile_name
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                }
            }
            InterfaceKind::Wifi => {
                snap.has_any_adapter = true;
                let bars = net_bars(p.signal_bars);
                let key = (p.level, p.is_internet_default, bars);
                if best_wifi_key.is_none_or(|cur| key > cur) {
                    best_wifi_key = Some(key);
                    snap.wifi_level = p.level;
                    snap.wifi_bars = bars;
                    snap.wifi_ssid = if p.level != LinkLevel::None {
                        p.ssid
                            .as_deref()
                            .or(p.profile_name.as_deref())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    } else {
                        None
                    };
                }
            }
            InterfaceKind::Cellular | InterfaceKind::Loopback | InterfaceKind::Other => {}
        }
    }

    snap
}

/// Returns `true` when Ethernet is connected and wins the reachability tie-break (`LAN >= Wi-Fi`).
pub const fn primary_is_ethernet(snap: &NetSnapshot) -> bool {
    !matches!(snap.ethernet, LinkLevel::None) && (snap.ethernet as u8) >= (snap.wifi_level as u8)
}

/// Evaluates the deterministic Control Center network tile view for all `14` scenarios `S01`–`S14` plus `BUSY`.
pub fn classify_net_tile(snap: &NetSnapshot) -> NetTileView {
    let (wifi_dot_action, show_wifi_switch, wifi_switch_on, dual_wifi_dot) = match snap.wifi_radio {
        RadioHwState::On => (NetDotAction::ToggleWifi(false), true, true, DualWifiDot::On),
        RadioHwState::Off => (NetDotAction::ToggleWifi(true), true, false, DualWifiDot::Off),
        RadioHwState::Absent | RadioHwState::DisabledBySystem | RadioHwState::Unknown => {
            (NetDotAction::OpenNetworkPage, false, false, DualWifiDot::Hidden)
        }
    };

    if snap.wifi_toggling {
        return NetTileView {
            scenario: "BUSY",
            icon: NetTileIcon::WifiBusy,
            circle: NetTileCircle::Busy,
            dark_glyph: false,
            dual_wifi_dot: DualWifiDot::Hidden,
            title_key: "Wi-Fi",
            subtitle_key: if snap.wifi_turning_on { "Turning on…" } else { "Turning off…" },
            subtitle_ssid: None,
            subtitle_prefix_wifi: false,
            dot_action: NetDotAction::Ignore,
            show_wifi_switch,
            wifi_switch_on: snap.wifi_turning_on,
        };
    }

    if primary_is_ethernet(snap) {
        if snap.ethernet == LinkLevel::Internet {
            let (scenario, subtitle_key, subtitle_ssid, subtitle_prefix_wifi) = match snap.wifi_radio {
                RadioHwState::Off => ("S02", "Wi-Fi Off", None, false),
                RadioHwState::On => {
                    let ssid = (snap.wifi_level != LinkLevel::None)
                        .then(|| snap.wifi_ssid.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
                        .flatten();
                    if ssid.is_some() {
                        ("S04", "Wi-Fi On", ssid, true)
                    } else {
                        ("S03", "Wi-Fi On", None, false)
                    }
                }
                RadioHwState::Absent | RadioHwState::DisabledBySystem | RadioHwState::Unknown => {
                    ("S01", "Connected", None, false)
                }
            };
            return NetTileView {
                scenario,
                icon: NetTileIcon::Lan,
                circle: NetTileCircle::Accent,
                dark_glyph: false,
                dual_wifi_dot,
                title_key: "Ethernet",
                subtitle_key,
                subtitle_ssid,
                subtitle_prefix_wifi,
                dot_action: wifi_dot_action,
                show_wifi_switch,
                wifi_switch_on,
            };
        }

        let scenario = match snap.wifi_radio {
            RadioHwState::Off => "S06",
            RadioHwState::On => "S08",
            RadioHwState::Absent | RadioHwState::DisabledBySystem | RadioHwState::Unknown => "S05",
        };
        return NetTileView {
            scenario,
            icon: NetTileIcon::LanLimited,
            circle: NetTileCircle::Limited,
            dark_glyph: true,
            dual_wifi_dot,
            title_key: "Ethernet",
            subtitle_key: "No internet",
            subtitle_ssid: None,
            subtitle_prefix_wifi: false,
            dot_action: wifi_dot_action,
            show_wifi_switch,
            wifi_switch_on,
        };
    }

    if snap.wifi_level != LinkLevel::None && snap.wifi_radio != RadioHwState::Off {
        if snap.wifi_level == LinkLevel::Internet {
            let scenario = if snap.ethernet != LinkLevel::None { "S07" } else { "S09" };
            let ssid = snap
                .wifi_ssid
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            return NetTileView {
                scenario,
                icon: NetTileIcon::WifiBars(snap.wifi_bars.min(3)),
                circle: NetTileCircle::Accent,
                dark_glyph: false,
                dual_wifi_dot: DualWifiDot::Hidden,
                title_key: "Wi-Fi",
                subtitle_key: "Connected",
                subtitle_ssid: ssid,
                subtitle_prefix_wifi: false,
                dot_action: wifi_dot_action,
                show_wifi_switch,
                wifi_switch_on,
            };
        }
        return NetTileView {
            scenario: "S10",
            icon: NetTileIcon::WifiLimited,
            circle: NetTileCircle::Limited,
            dark_glyph: true,
            dual_wifi_dot: DualWifiDot::Hidden,
            title_key: "Wi-Fi",
            subtitle_key: if snap.wifi_level == LinkLevel::Constrained {
                "Action needed"
            } else {
                "No internet"
            },
            subtitle_ssid: None,
            subtitle_prefix_wifi: false,
            dot_action: wifi_dot_action,
            show_wifi_switch,
            wifi_switch_on,
        };
    }

    if snap.wifi_radio == RadioHwState::On {
        return NetTileView {
            scenario: "S11",
            icon: NetTileIcon::WifiIdle,
            circle: NetTileCircle::Accent,
            dark_glyph: false,
            dual_wifi_dot: DualWifiDot::Hidden,
            title_key: "Wi-Fi",
            subtitle_key: "Not connected",
            subtitle_ssid: None,
            subtitle_prefix_wifi: false,
            dot_action: NetDotAction::ToggleWifi(false),
            show_wifi_switch: true,
            wifi_switch_on: true,
        };
    }

    if snap.wifi_radio == RadioHwState::Off {
        return NetTileView {
            scenario: "S12",
            icon: NetTileIcon::WifiSlashed,
            circle: NetTileCircle::Off,
            dark_glyph: false,
            dual_wifi_dot: DualWifiDot::Hidden,
            title_key: "Wi-Fi",
            subtitle_key: "Off",
            subtitle_ssid: None,
            subtitle_prefix_wifi: false,
            dot_action: NetDotAction::ToggleWifi(true),
            show_wifi_switch: true,
            wifi_switch_on: false,
        };
    }

    if snap.has_any_adapter && snap.wifi_radio == RadioHwState::Absent {
        return NetTileView {
            scenario: "S13",
            icon: NetTileIcon::LanOff,
            circle: NetTileCircle::Off,
            dark_glyph: false,
            dual_wifi_dot: DualWifiDot::Hidden,
            title_key: "Ethernet",
            subtitle_key: "Disconnected",
            subtitle_ssid: None,
            subtitle_prefix_wifi: false,
            dot_action: NetDotAction::OpenNetworkPage,
            show_wifi_switch: false,
            wifi_switch_on: false,
        };
    }

    NetTileView {
        scenario: "S14",
        icon: NetTileIcon::WifiSlashed,
        circle: NetTileCircle::Off,
        dark_glyph: false,
        dual_wifi_dot: DualWifiDot::Hidden,
        title_key: "Network",
        subtitle_key: "Unavailable",
        subtitle_ssid: None,
        subtitle_prefix_wifi: false,
        dot_action: NetDotAction::OpenNetworkPage,
        show_wifi_switch: false,
        wifi_switch_on: false,
    }
}

/// Locks `mutex` and recovers cleanly if a previous holder panicked (`SEC-SA3-06`).
pub fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// RAII token that clears an atomic in-flight flag when a throttled worker exits or unwinds.
pub struct InFlightGuard {
    flag: Arc<AtomicBool>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::Release);
    }
}

/// Minimum-interval + in-flight throttle protecting `ControlCenter::tick()` from 10 ms `anim_tick()` storms.
#[derive(Clone, Debug)]
pub struct ThrottleGate {
    min_interval: Duration,
    last_started: Option<Instant>,
    in_flight: Arc<AtomicBool>,
}

impl ThrottleGate {
    pub fn new(min_interval: Duration) -> Self {
        Self {
            min_interval,
            last_started: None,
            in_flight: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Marks the gate as having just run (for example when `opened()` performs the initial poll).
    pub fn mark_now(&mut self, now: Instant) {
        self.last_started = Some(now);
    }

    /// Attempts to start a poll at `now`; returns `None` if throttled or already in flight.
    pub fn try_acquire(&mut self, now: Instant) -> Option<InFlightGuard> {
        if let Some(last) = self.last_started {
            if now.saturating_duration_since(last) < self.min_interval {
                return None;
            }
        }
        if self.in_flight.swap(true, Ordering::AcqRel) {
            return None;
        }
        self.last_started = Some(now);
        Some(InFlightGuard {
            flag: self.in_flight.clone(),
        })
    }

    pub fn is_in_flight(&self) -> bool {
        self.in_flight.load(Ordering::Acquire)
    }
}

/// Cooldown gate replacing the sticky `ASKED` boolean in `fly_wifi.rs`.
///
/// Stays sticky once [`record_allowed`](Self::record_allowed) is called; after a denial it throttles
/// retries for `cooldown` (10 s) until elapsed or reset on explicit refresh / page re-open.
#[derive(Clone, Debug)]
pub struct AskCooldown {
    cooldown: Duration,
    allowed: bool,
    last_denied: Option<Instant>,
}

impl AskCooldown {
    pub const fn new(cooldown: Duration) -> Self {
        Self {
            cooldown,
            allowed: false,
            last_denied: None,
        }
    }

    pub const fn is_allowed(&self) -> bool {
        self.allowed
    }

    pub fn should_request(&self, now: Instant) -> bool {
        if self.allowed {
            return false;
        }
        match self.last_denied {
            Some(ts) => now.saturating_duration_since(ts) >= self.cooldown,
            None => true,
        }
    }

    pub fn record_allowed(&mut self) {
        self.allowed = true;
        self.last_denied = None;
    }

    pub fn record_denied(&mut self, now: Instant) {
        self.allowed = false;
        self.last_denied = Some(now);
    }

    /// Clears a pending denial cooldown (keeps `allowed == true` sticky).
    pub fn reset(&mut self) {
        self.last_denied = None;
    }
}

/// RAII guard that resets a boolean flag inside an `Arc<Mutex<T>>` on drop, including during unwinds.
pub struct BusyGuard<T: 'static> {
    state: Arc<Mutex<T>>,
    clear: fn(&mut T),
}

impl<T: 'static> BusyGuard<T> {
    /// Sets `*field(&mut state) = true` if currently `false`, returning a guard that resets it on drop.
    pub fn try_acquire(state: &Arc<Mutex<T>>, field: fn(&mut T) -> &mut bool, clear: fn(&mut T)) -> Option<Self> {
        let mut guard = lock_unpoisoned(state);
        let flag = field(&mut guard);
        if *flag {
            return None;
        }
        *flag = true;
        drop(guard);
        Some(Self {
            state: state.clone(),
            clear,
        })
    }

    /// Wraps a flag that the caller already set under the same mutex acquisition.
    pub fn from_already_set(state: Arc<Mutex<T>>, clear: fn(&mut T)) -> Self {
        Self { state, clear }
    }
}

impl<T: 'static> Drop for BusyGuard<T> {
    fn drop(&mut self) {
        let mut guard = lock_unpoisoned(&self.state);
        (self.clear)(&mut guard);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(if_type: u32, level: LinkLevel, is_default: bool) -> RawNetProfile {
        RawNetProfile {
            if_type,
            is_wlan: if_type == 71,
            is_wwan: matches!(if_type, 243 | 244),
            level,
            is_internet_default: is_default,
            ssid: None,
            profile_name: None,
            signal_bars: 5,
        }
    }

    #[test]
    fn t_prg4_sa3_01_classify_iana_interface_matrix() {
        for eth in [6, 62, 69, 117] {
            assert_eq!(classify_iana_interface(eth, false, false), InterfaceKind::Ethernet, "if_type={eth}");
        }
        assert_eq!(classify_iana_interface(71, false, false), InterfaceKind::Wifi);
        assert_eq!(classify_iana_interface(0, true, false), InterfaceKind::Wifi);
        assert_eq!(classify_iana_interface(243, false, false), InterfaceKind::Cellular);
        assert_eq!(classify_iana_interface(244, false, true), InterfaceKind::Cellular);
        assert_eq!(classify_iana_interface(0, false, true), InterfaceKind::Cellular);
        assert_eq!(classify_iana_interface(53, false, false), InterfaceKind::VpnOrVirtual);
        assert_eq!(classify_iana_interface(131, false, false), InterfaceKind::VpnOrVirtual);
        assert_eq!(classify_iana_interface(24, false, false), InterfaceKind::Loopback);
        assert_eq!(classify_iana_interface(1, false, false), InterfaceKind::Other);
    }

    #[test]
    fn t_prg4_sa3_02_classify_net_tile_all_14_scenarios() {
        fn id_tr(s: &str) -> &str {
            s
        }

        let s01 = classify_net_tile(&NetSnapshot {
            ethernet: LinkLevel::Internet,
            wifi_radio: RadioHwState::Absent,
            has_any_adapter: true,
            ..Default::default()
        });
        assert_eq!(s01.scenario, "S01");
        assert_eq!((s01.icon, s01.circle, s01.dark_glyph, s01.dual_wifi_dot), (NetTileIcon::Lan, NetTileCircle::Accent, false, DualWifiDot::Hidden));
        assert_eq!((s01.title_key, s01.format_subtitle(id_tr).as_str()), ("Ethernet", "Connected"));
        assert_eq!((s01.dot_action, s01.show_wifi_switch), (NetDotAction::OpenNetworkPage, false));

        let s02 = classify_net_tile(&NetSnapshot {
            ethernet: LinkLevel::Internet,
            wifi_radio: RadioHwState::Off,
            has_any_adapter: true,
            ..Default::default()
        });
        assert_eq!(s02.scenario, "S02");
        assert_eq!((s02.dual_wifi_dot, s02.dot_action, s02.show_wifi_switch, s02.wifi_switch_on), (DualWifiDot::Off, NetDotAction::ToggleWifi(true), true, false));
        assert_eq!(s02.format_subtitle(id_tr), "Wi-Fi Off");

        let s03 = classify_net_tile(&NetSnapshot {
            ethernet: LinkLevel::Internet,
            wifi_radio: RadioHwState::On,
            has_any_adapter: true,
            ..Default::default()
        });
        assert_eq!(s03.scenario, "S03");
        assert_eq!((s03.dual_wifi_dot, s03.dot_action, s03.show_wifi_switch, s03.wifi_switch_on), (DualWifiDot::On, NetDotAction::ToggleWifi(false), true, true));
        assert_eq!(s03.format_subtitle(id_tr), "Wi-Fi On");

        let s04 = classify_net_tile(&NetSnapshot {
            ethernet: LinkLevel::Internet,
            wifi_radio: RadioHwState::On,
            wifi_level: LinkLevel::Internet,
            wifi_ssid: Some("Home".into()),
            wifi_bars: 3,
            has_any_adapter: true,
            ..Default::default()
        });
        assert_eq!(s04.scenario, "S04");
        assert_eq!((s04.icon, s04.dual_wifi_dot, s04.dot_action), (NetTileIcon::Lan, DualWifiDot::On, NetDotAction::ToggleWifi(false)));
        assert_eq!(s04.format_subtitle(id_tr), "Wi-Fi: Home");

        for lvl in [LinkLevel::Local, LinkLevel::Constrained] {
            let s05 = classify_net_tile(&NetSnapshot {
                ethernet: lvl,
                wifi_radio: RadioHwState::Absent,
                has_any_adapter: true,
                ..Default::default()
            });
            assert_eq!((s05.scenario, s05.icon, s05.circle, s05.dark_glyph, s05.dual_wifi_dot), ("S05", NetTileIcon::LanLimited, NetTileCircle::Limited, true, DualWifiDot::Hidden));
            assert_eq!((s05.dot_action, s05.show_wifi_switch), (NetDotAction::OpenNetworkPage, false));
            assert_eq!(s05.format_subtitle(id_tr), "No internet");

            let s06 = classify_net_tile(&NetSnapshot {
                ethernet: lvl,
                wifi_radio: RadioHwState::Off,
                has_any_adapter: true,
                ..Default::default()
            });
            assert_eq!((s06.scenario, s06.circle, s06.dark_glyph, s06.dual_wifi_dot, s06.dot_action), ("S06", NetTileCircle::Limited, true, DualWifiDot::Off, NetDotAction::ToggleWifi(true)));
        }

        let s07 = classify_net_tile(&NetSnapshot {
            ethernet: LinkLevel::Local,
            wifi_radio: RadioHwState::On,
            wifi_level: LinkLevel::Internet,
            wifi_ssid: Some("Cafe".into()),
            wifi_bars: 2,
            has_any_adapter: true,
            ..Default::default()
        });
        assert_eq!((s07.scenario, s07.icon, s07.circle, s07.dual_wifi_dot), ("S07", NetTileIcon::WifiBars(2), NetTileCircle::Accent, DualWifiDot::Hidden));
        assert_eq!((s07.title_key, s07.format_subtitle(id_tr).as_str(), s07.dot_action), ("Wi-Fi", "Cafe", NetDotAction::ToggleWifi(false)));

        for wf in [LinkLevel::None, LinkLevel::Local] {
            let s08 = classify_net_tile(&NetSnapshot {
                ethernet: LinkLevel::Local,
                wifi_radio: RadioHwState::On,
                wifi_level: wf,
                has_any_adapter: true,
                ..Default::default()
            });
            assert_eq!((s08.scenario, s08.icon, s08.circle, s08.dark_glyph, s08.dual_wifi_dot, s08.dot_action), ("S08", NetTileIcon::LanLimited, NetTileCircle::Limited, true, DualWifiDot::On, NetDotAction::ToggleWifi(false)));
        }

        let s09 = classify_net_tile(&NetSnapshot {
            wifi_radio: RadioHwState::On,
            wifi_level: LinkLevel::Internet,
            wifi_ssid: Some("Office".into()),
            wifi_bars: 3,
            has_any_adapter: true,
            ..Default::default()
        });
        assert_eq!((s09.scenario, s09.icon, s09.circle), ("S09", NetTileIcon::WifiBars(3), NetTileCircle::Accent));
        assert_eq!((s09.title_key, s09.format_subtitle(id_tr).as_str()), ("Wi-Fi", "Office"));

        let s10_local = classify_net_tile(&NetSnapshot {
            wifi_radio: RadioHwState::On,
            wifi_level: LinkLevel::Local,
            wifi_ssid: Some("Hotel".into()),
            has_any_adapter: true,
            ..Default::default()
        });
        assert_eq!((s10_local.scenario, s10_local.icon, s10_local.circle, s10_local.dark_glyph), ("S10", NetTileIcon::WifiLimited, NetTileCircle::Limited, true));
        assert_eq!(s10_local.format_subtitle(id_tr), "No internet");

        let s10_captive = classify_net_tile(&NetSnapshot {
            wifi_radio: RadioHwState::On,
            wifi_level: LinkLevel::Constrained,
            wifi_ssid: Some("Hotel".into()),
            has_any_adapter: true,
            ..Default::default()
        });
        assert_eq!(s10_captive.scenario, "S10");
        assert_eq!(s10_captive.format_subtitle(id_tr), "Action needed");

        let s11 = classify_net_tile(&NetSnapshot {
            wifi_radio: RadioHwState::On,
            has_any_adapter: true,
            ..Default::default()
        });
        assert_eq!((s11.scenario, s11.icon, s11.circle, s11.dot_action), ("S11", NetTileIcon::WifiIdle, NetTileCircle::Accent, NetDotAction::ToggleWifi(false)));
        assert_eq!(s11.format_subtitle(id_tr), "Not connected");

        let s12 = classify_net_tile(&NetSnapshot {
            wifi_radio: RadioHwState::Off,
            has_any_adapter: true,
            ..Default::default()
        });
        assert_eq!((s12.scenario, s12.icon, s12.circle, s12.dot_action), ("S12", NetTileIcon::WifiSlashed, NetTileCircle::Off, NetDotAction::ToggleWifi(true)));
        assert_eq!(s12.format_subtitle(id_tr), "Off");

        let s13 = classify_net_tile(&NetSnapshot {
            wifi_radio: RadioHwState::Absent,
            has_any_adapter: true,
            ..Default::default()
        });
        assert_eq!((s13.scenario, s13.icon, s13.circle, s13.dot_action, s13.show_wifi_switch), ("S13", NetTileIcon::LanOff, NetTileCircle::Off, NetDotAction::OpenNetworkPage, false));
        assert_eq!((s13.title_key, s13.format_subtitle(id_tr).as_str()), ("Ethernet", "Disconnected"));

        let s14 = classify_net_tile(&NetSnapshot::default());
        assert_eq!((s14.scenario, s14.icon, s14.circle, s14.dot_action, s14.show_wifi_switch), ("S14", NetTileIcon::WifiSlashed, NetTileCircle::Off, NetDotAction::OpenNetworkPage, false));
        assert_eq!((s14.title_key, s14.format_subtitle(id_tr).as_str()), ("Network", "Unavailable"));

        let s14_disabled = classify_net_tile(&NetSnapshot {
            wifi_radio: RadioHwState::DisabledBySystem,
            has_any_adapter: true,
            ..Default::default()
        });
        assert_eq!(s14_disabled.scenario, "S14");
        assert_eq!(s14_disabled.dot_action, NetDotAction::OpenNetworkPage);
    }

    #[test]
    fn t_prg4_sa3_03_dual_nic_tiebreak_and_vpn_preservation() {
        let mut wifi = profile(71, LinkLevel::Internet, false);
        wifi.ssid = Some("Home".into());
        wifi.signal_bars = 4;
        let eth = profile(6, LinkLevel::Internet, true);
        let snap = aggregate_profiles(&[wifi.clone(), eth], RadioHwState::On);
        assert_eq!(snap.ethernet, LinkLevel::Internet);
        assert_eq!(snap.wifi_level, LinkLevel::Internet);
        assert_eq!(snap.wifi_ssid.as_deref(), Some("Home"));
        assert_eq!(snap.wifi_bars, 3);
        assert!(primary_is_ethernet(&snap));
        assert_eq!(classify_net_tile(&snap).scenario, "S04");

        // Tie on Local/Local: Ethernet wins over Wi-Fi.
        let tie_local = aggregate_profiles(
            &[profile(71, LinkLevel::Local, false), profile(117, LinkLevel::Local, false)],
            RadioHwState::On,
        );
        assert!(primary_is_ethernet(&tie_local));
        assert_eq!(classify_net_tile(&tie_local).scenario, "S08");

        // S07: LAN Local + Wi-Fi Internet -> Wi-Fi wins.
        let mut cafe = profile(71, LinkLevel::Internet, true);
        cafe.ssid = Some("Cafe".into());
        let s07 = aggregate_profiles(&[profile(6, LinkLevel::Local, false), cafe], RadioHwState::On);
        assert!(!primary_is_ethernet(&s07));
        assert_eq!(classify_net_tile(&s07).scenario, "S07");

        // VPN (53 / 131) over Wi-Fi preserves Wi-Fi tile identity and sets vpn_active.
        for vpn_if in [53, 131] {
            let mut office = profile(71, LinkLevel::Internet, false);
            office.ssid = Some("Office".into());
            let vpn = profile(vpn_if, LinkLevel::Internet, true);
            let vpn_snap = aggregate_profiles(&[office, vpn], RadioHwState::On);
            assert!(vpn_snap.vpn_active);
            assert_eq!(vpn_snap.ethernet, LinkLevel::None);
            let view = classify_net_tile(&vpn_snap);
            assert_eq!(view.scenario, "S09");
            assert_eq!(view.title_key, "Wi-Fi");
            assert_eq!(view.format_subtitle(|s| s), "Office");
        }
    }

    #[test]
    fn t_prg4_sa3_04_wifi_toggling_and_net_bars() {
        let on = classify_net_tile(&NetSnapshot {
            wifi_radio: RadioHwState::Off,
            wifi_toggling: true,
            wifi_turning_on: true,
            ..Default::default()
        });
        assert_eq!((on.scenario, on.icon, on.circle, on.dot_action), ("BUSY", NetTileIcon::WifiBusy, NetTileCircle::Busy, NetDotAction::Ignore));
        assert_eq!(on.format_subtitle(|s| s), "Turning on…");

        let off = classify_net_tile(&NetSnapshot {
            wifi_radio: RadioHwState::On,
            wifi_toggling: true,
            wifi_turning_on: false,
            ..Default::default()
        });
        assert_eq!(off.format_subtitle(|s| s), "Turning off…");
        assert_eq!(off.dot_action, NetDotAction::Ignore);

        assert_eq!(net_bars(0), 0);
        assert_eq!(net_bars(1), 1);
        assert_eq!(net_bars(2), 2);
        assert_eq!(net_bars(3), 2);
        assert_eq!(net_bars(4), 3);
        assert_eq!(net_bars(5), 3);
    }

    #[test]
    fn t_prg4_sa3_05_throttle_gate_and_ask_cooldown() {
        let t0 = Instant::now();
        let mut gate = ThrottleGate::new(Duration::from_millis(2000));
        let g1 = gate.try_acquire(t0).expect("first acquire succeeds");
        assert!(gate.is_in_flight());
        assert!(gate.try_acquire(t0 + Duration::from_secs(5)).is_none(), "blocked while in flight");
        drop(g1);
        assert!(!gate.is_in_flight());
        assert!(gate.try_acquire(t0 + Duration::from_millis(1999)).is_none(), "blocked within 2000 ms");
        assert!(gate.try_acquire(t0 + Duration::from_millis(2000)).is_some(), "allowed at >= 2000 ms");

        let mut ask = AskCooldown::new(Duration::from_secs(10));
        assert!(ask.should_request(t0));
        ask.record_denied(t0);
        assert!(!ask.should_request(t0 + Duration::from_secs(9)));
        assert!(ask.should_request(t0 + Duration::from_secs(10)));
        ask.record_denied(t0 + Duration::from_secs(10));
        ask.reset();
        assert!(ask.should_request(t0 + Duration::from_secs(11)));
        ask.record_allowed();
        assert!(!ask.should_request(t0 + Duration::from_secs(100)));
        ask.reset();
        assert!(ask.is_allowed());
        assert!(!ask.should_request(t0 + Duration::from_secs(101)));
    }

    #[test]
    fn t_prg4_sa3_06_busy_guard_raii_and_panic_recovery() {
        #[derive(Default)]
        struct Dummy {
            busy: bool,
        }
        let st = Arc::new(Mutex::new(Dummy::default()));

        {
            let g = BusyGuard::try_acquire(&st, |d| &mut d.busy, |d| d.busy = false).expect("acquire");
            assert!(lock_unpoisoned(&st).busy);
            assert!(BusyGuard::try_acquire(&st, |d| &mut d.busy, |d| d.busy = false).is_none());
            drop(g);
        }
        assert!(!lock_unpoisoned(&st).busy);

        // Poison the mutex and unwind while holding BusyGuard.
        let st_panic = st.clone();
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _g = BusyGuard::try_acquire(&st_panic, |d| &mut d.busy, |d| d.busy = false).expect("acquire");
            let mut inner = lock_unpoisoned(&st_panic);
            inner.busy = true;
            panic!("simulated worker panic while holding lock");
        }));
        assert!(res.is_err());
        assert!(!lock_unpoisoned(&st).busy, "BusyGuard must reset flag even after poisoned panic");
    }
}
