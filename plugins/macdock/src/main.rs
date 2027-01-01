//! MacDock in Rust: dock (and, as the port goes on, menu bar and genie) on plain Win32. Every window's
//! procedure only queues events; the App below handles them and runs one frame loop paced by DwmFlush
//! that sleeps in GetMessage once nothing moves.

#![windows_subsystem = "windows"]
// the json! in config.rs writes out the whole config object: one more key than the default limit allows
#![recursion_limit = "256"]

mod backdrop;
#[allow(dead_code)]
mod backdrop_math;
mod badges;
#[allow(dead_code)]
mod config;
#[allow(dead_code)]
mod diag_trace;
mod display;
mod dock;
mod dropfiles;
mod fan;
mod ai_usage;
mod apps;
#[allow(dead_code)]
mod apps_model;
mod spotlight;
mod claude_oauth;
mod fly_ai;
mod fly_battery;
mod fly_cal;
mod fly_cc;
#[path = "fly_power.rs"]
#[allow(dead_code)]
mod fly_power_core;
mod fly_power {
    #[allow(unused_imports)]
    pub use super::fly_power_core::*;
    super::fly_power_core::define_ui!();
}
mod fly_settings;
mod fly_tray;
#[path = "fly_winx.rs"]
#[allow(dead_code)]
mod fly_winx_core;
mod fly_winx {
    #[allow(unused_imports)]
    pub use super::fly_winx_core::*;
    super::fly_winx_core::define_ui!();
}
mod launchpad;
mod fly_wifi;
mod flyout;
#[allow(dead_code)]
mod flyout_anchor;
mod genie;
#[allow(dead_code)]
mod genie_math;
mod i18n;
mod island;
#[allow(dead_code)]
mod island_cal_model;
#[allow(dead_code)]
mod island_fsm;
mod island_hwmon;
#[allow(dead_code)]
mod island_hwmon_model;
#[allow(dead_code)]
mod island_layout;
#[allow(dead_code)]
mod island_media_model;
mod island_notif;
#[allow(dead_code)]
mod island_notif_model;
mod island_tabs;
mod media_service;
mod genie_gpu;
mod gfx;
mod menu;
mod menubar;
#[allow(dead_code)]
mod net_model;
mod power;
mod shell;
mod switcher;
mod sysctl;
mod taskbar;
mod tile;
#[allow(dead_code)]
mod topbar_layout;
mod tray_apps;
mod tray;
mod update;
mod widget_cfg;
mod widget_data;
mod widgets;
mod fly_widgets;
mod hang;
#[allow(dead_code)]
mod visual_tokens;
mod winkey;
#[allow(dead_code)]
mod winrust_adapter;
mod wireless;
mod workarea;

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::*;

use config::Config;
use dock::{Act, Dock, DockEv};

const WM_APP_FRAME_TICK: u32 = WM_APP + 61;
const WM_APP_EVENTS_MORE: u32 = WM_APP + 62;
const MAX_EVENTS_PER_TICK: usize = 64;
const FRAME_PACER_FLOOR_MS: u64 = 8;
const PANIC_LOG_MAX_BYTES: u64 = 128 * 1024;
static PANIC_LOG_LOCK: Mutex<()> = Mutex::new(());

/// Off-UI `DwmFlush` frame pacer with an `8 ms` floor and single-bit coalescing (`H-R1-01`).
struct FramePacer {
    state: Arc<(Mutex<(bool, bool)>, Condvar)>, // (tick_requested, stop)
    in_flight: Arc<AtomicBool>,
    tick_ready: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl FramePacer {
    fn start(target_hwnd: isize) -> Self {
        let state = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let in_flight = Arc::new(AtomicBool::new(false));
        let tick_ready = Arc::new(AtomicBool::new(false));
        let st_bg = Arc::clone(&state);
        let inf_bg = Arc::clone(&in_flight);
        let rdy_bg = Arc::clone(&tick_ready);
        let handle = std::thread::Builder::new()
            .name("frame-pacer".into())
            .spawn(move || {
                let _ = winrust_adapter::run_guarded("frame-pacer", std::panic::AssertUnwindSafe(move || {
                    let (lock, cv) = &*st_bg;
                    loop {
                        {
                            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                            while !guard.0 && !guard.1 {
                                guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                            }
                            if guard.1 {
                                break;
                            }
                            guard.0 = false;
                        }
                        let t0 = Instant::now();
                        unsafe {
                            let _ = DwmFlush();
                        }
                        let floor = Duration::from_millis(FRAME_PACER_FLOOR_MS);
                        if let Some(rem) = floor.checked_sub(t0.elapsed()) {
                            std::thread::sleep(rem);
                        }
                        rdy_bg.store(true, Ordering::Release);
                        inf_bg.store(false, Ordering::Release);
                        if target_hwnd != 0 {
                            unsafe {
                                // Window-targeted PostMessageW wakes GetMessageW; tick_ready guarantees no lost tick even if swallowed by DefWindowProcW.
                                let _ = PostMessageW(HWND(target_hwnd as *mut _), WM_APP_FRAME_TICK, WPARAM(0), LPARAM(0));
                            }
                        }
                    }
                }));
            })
            .ok();
        Self { state, in_flight, tick_ready, handle }
    }

    fn take_ready(&self) -> bool {
        self.tick_ready.swap(false, Ordering::AcqRel)
    }

    fn request_tick(&self) {
        if self.tick_ready.load(Ordering::Acquire) || self.in_flight.swap(true, Ordering::AcqRel) {
            return;
        }
        let (lock, cv) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.0 = true;
        cv.notify_one();
    }

    fn stop(mut self) {
        {
            let (lock, cv) = &*self.state;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.1 = true;
            cv.notify_all();
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub enum Ev {
    Dock(HWND, DockEv),
    Genie(genie::GenieEv),
    Bar(menubar::BarEv),
    /// the flyout window it came from (a closing one still sends a deactivate)
    Fly(isize, flyout::FlyEv),
    Foreground(isize),
    MinimizeStart(isize),
    MinimizeEnd(isize),
    MoveSizeEnd(isize),
    Settings(fly_settings::Change),
    /// Alt+Space or Ctrl+Alt+Space (resolved by winrust_adapter)
    Spotlight,
    /// Lone Windows-key tap -> open/toggle Dock Apps list (`Apps` / Launchpad)
    Launchpad,
    /// `Win + X` -> open/toggle Dock-aligned Quick Link power-user menu
    WinX,
    /// `Win + R` -> open native Windows Run dialog (`shell32.dll!RunFileDlg`, de-elevated)
    RunDialog,
    /// Broadcast `WinRustStyleChanged` from winrust-common
    WinRustStyleChanged,
    /// Broadcast `MacDockConfigChanged` from WinRust Settings Dock tab (live reload `%APPDATA%\MacDock\config.json`)
    ConfigReloaded,
    /// Coalesced worker notification forwarded by MenuBar (`WM_APP + 50`)
    IslandData(u32, isize),
    /// Input/lifecycle event posted by `IslandOverlay`
    Island(island::IslandEv),
}

thread_local! {
    static EVENTS: RefCell<Vec<Ev>> = const { RefCell::new(Vec::new()) };
}

/// Which kind of event, for hang.log: 1 Dock .. 13 MinimizeEnd.
fn ev_kind(e: &Ev) -> u32 {
    match e {
        Ev::Dock(..) => 1,
        Ev::Genie(_) => 2,
        Ev::Bar(_) => 3,
        Ev::Fly(..) => 4,
        Ev::Foreground(_) => 5,
        Ev::MinimizeStart(_) => 6,
        Ev::MoveSizeEnd(_) => 7,
        Ev::Settings(_) => 8,
        Ev::Spotlight => 9,
        Ev::WinRustStyleChanged => 10,
        Ev::ConfigReloaded => 17,
        Ev::IslandData(..) => 11,
        Ev::Island(_) => 12,
        Ev::MinimizeEnd(_) => 13,
        Ev::Launchpad => 14,
        Ev::WinX => 15,
        Ev::RunDialog => 16,
    }
}

unsafe extern "system" fn sentinel_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> windows::Win32::Foundation::LRESULT {
    if msg != 0 && msg == winrust_adapter::wm_open_bar_settings() {
        push(Ev::Settings(fly_settings::Change::Open));
        return windows::Win32::Foundation::LRESULT(0);
    }
    if msg != 0 && msg == winrust_adapter::wm_style_changed() {
        push(Ev::WinRustStyleChanged);
        return windows::Win32::Foundation::LRESULT(0);
    }
    if msg != 0 && msg == winrust_adapter::wm_config_changed() {
        push(Ev::ConfigReloaded);
        return windows::Win32::Foundation::LRESULT(0);
    }
    if msg != 0 && msg == winrust_adapter::wm_dump_trace() {
        diag_trace::flush_async();
        winrust_adapter::log_unified_info("topbar", "action=ipc_dump_trace status=flushed");
        return windows::Win32::Foundation::LRESULT(0);
    }
    match msg {
        WM_QUERYENDSESSION => return windows::Win32::Foundation::LRESULT(1),
        WM_ENDSESSION => {
            if wp.0 != 0 {
                island::on_session_ending();
                media_service::shutdown();
                tray::stop();
                taskbar::restore(false);
                genie::restore_system_animation();
                PostQuitMessage(0);
            }
            return windows::Win32::Foundation::LRESULT(0);
        }
        WM_CLOSE => {
            PostQuitMessage(0);
            return windows::Win32::Foundation::LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

pub fn push(e: Ev) {
    EVENTS.with(|q| q.borrow_mut().push(e));
}

/// Our windows must never take focus from the user's app; a menu may have lifted the flag.
pub fn ensure_no_activate(h: HWND) {
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        if ex & WS_EX_NOACTIVATE.0 as isize == 0 {
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE.0 as isize);
        }
    }
}

const EVENT_SYSTEM_FOREGROUND: u32 = 3;
const EVENT_SYSTEM_MOVESIZEEND: u32 = 0xB;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x16;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x17;
const WINEVENT_SKIPOWNPROCESS: u32 = 2;

unsafe extern "system" fn on_win_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != 0 || h.0.is_null() {
        return;
    }
    match ev {
        EVENT_SYSTEM_FOREGROUND => push(Ev::Foreground(h.0 as isize)),
        EVENT_SYSTEM_MINIMIZESTART => push(Ev::MinimizeStart(h.0 as isize)),
        EVENT_SYSTEM_MINIMIZEEND => push(Ev::MinimizeEnd(h.0 as isize)),
        EVENT_SYSTEM_MOVESIZEEND => push(Ev::MoveSizeEnd(h.0 as isize)),
        _ => {}
    }
}

struct App {
    dock: Dock,
    secondary: Vec<Dock>,
    genie: Option<genie::Genie>,
    bar: Option<menubar::MenuBar>,
    island: Option<island::IslandOverlay>,
    fly: Option<flyout::Flyout>,
    /// the Settings window, which lives beside the drop-down flyouts
    win: Option<flyout::Flyout>,
    /// the window in win is Edit Widgets, not Settings
    win_widgets: bool,
    fullscreen: bool,
    explorer_pid: Option<u32>,
    /// menu bar, widgets, Alt+Tab, Claude login as this process started them (changing them needs a restart)
    started: [bool; 4],
}

impl App {
    fn awake(&self) -> bool {
        self.dock.awake
            || self.secondary.iter().any(|d| d.awake)
            || self.genie.as_ref().is_some_and(|g| g.busy())
            || self.fly.as_ref().is_some_and(|f| f.animating())
            || self.win.as_ref().is_some_and(|f| f.animating())
            || self.island.as_ref().is_some_and(|i| i.animating())
    }

    /// Resolves the Genie target anchor (4 priority branches per ADR-03; 0 `Dock::peek` on branches 1-3).
    fn resolve_genie_anchor(&mut self, h: HWND, source: Option<HWND>) -> genie::GenieAnchor {
        let mon = display::for_window_restored(h);

        if self.dock.config().menu_bar && !mon.primary {
            let s = mon.scale;
            let strip = mon.top_strip((visual_tokens::MENUBAR_HEIGHT_DIP as f64 * s).round() as i32);
            let w = (topbar_layout::APP_SLOT_W * s).round();
            let hh = (strip.bottom - strip.top) as f64;
            let cx = genie::window_center_x(h).unwrap_or((strip.left + strip.right) as f64 * 0.5);
            let x = (cx - w * 0.5).clamp(strip.left as f64, (strip.right as f64 - w).max(strip.left as f64));
            return genie::GenieAnchor {
                rect: genie::R { x, y: strip.top as f64, w, h: hh },
                dir: genie::GenieDir::Up,
                z_after: None,
            };
        }

        if let Some(b) = self.bar.as_ref().filter(|b| !b.is_hidden()) {
            let origin = display::Display::primary().rect;
            let dpi = b.dpi();
            let rect_dip = b
                .icon_rect_for(h)
                .map(|a| a.rect_dip)
                .unwrap_or_else(|| b.running_strip_fallback_dip());
            let rect = genie::R {
                x: origin.left as f64 + rect_dip.0 * dpi,
                y: origin.top as f64 + rect_dip.1 * dpi,
                w: rect_dip.2 * dpi,
                h: rect_dip.3 * dpi,
            };
            return genie::GenieAnchor {
                rect,
                dir: genie::GenieDir::Up,
                z_after: Some(b.hwnd),
            };
        }

        let dock = self
            .secondary
            .iter_mut()
            .find(|d| source.map_or(d.display.id == mon.id, |src| d.hwnd == src))
            .unwrap_or(&mut self.dock);
        let (x, y, w, hh) = dock.icon_rect_for_genie(h, true);
        let d = dock.dpi;
        genie::GenieAnchor {
            rect: genie::R { x: x * d, y: y * d, w: w * d, h: hh * d },
            dir: genie::GenieDir::Down,
            z_after: None,
        }
    }

    fn sync_genie_z(&mut self) {
        let z = self.bar.as_ref().filter(|b| !b.is_hidden()).map(|b| b.hwnd);
        if let Some(g) = self.genie.as_mut() {
            g.default_z_after = z;
        }
    }

    fn push_running_snapshot(&mut self) {
        if let Some(snap) = self.dock.take_running_snapshot() {
            if let Some(b) = self.bar.as_mut() {
                b.set_running_apps(snap);
            }
        }
    }

    /// Show desktop (Win+D, the three-finger swipe down) lifts the desktop window into the topmost band,
    /// above topmost windows that were lower in it: dock, menu bar and widgets vanish and only the wallpaper
    /// is left. Put ours back on top of it while the desktop is up, and the widgets back down after.
    fn keep_over_desktop(&mut self, fg: HWND) {
        let up = is_desktop(fg) && desktop_raised();
        unsafe {
            if up {
                let f = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                for d in std::iter::once(&self.dock).chain(&self.secondary) {
                    let _ = SetWindowPos(d.hwnd, HWND_TOPMOST, 0, 0, 0, 0, f);
                }
                if let Some(b) = self.bar.as_ref() {
                    let _ = SetWindowPos(b.hwnd, HWND_TOPMOST, 0, 0, 0, 0, f);
                }
                if let Some(isl) = self.island.as_ref() {
                    if isl.is_open_or_opening() && !isl.hwnd.0.is_null() {
                        let _ = SetWindowPos(isl.hwnd, HWND_TOPMOST, 0, 0, 0, 0, f);
                    }
                }
            }
        }
        widgets::set_raised(up);
    }

    /// Returns false to quit.
    fn act(&mut self, a: Act, source: HWND) -> bool {
        match a {
            Act::Quit => return false,
            Act::OpenSettings => self.open_settings(),
            Act::OpenLaunchpad => self.open_launchpad(),
            Act::OpenWinX => self.open_winx(),
            Act::Fullscreen => self.update_fullscreen(),
            Act::ActivateWindow(h) => shell::activate(h),
            Act::Minimize { fg, wins } => {
                let anchor = self.resolve_genie_anchor(fg, Some(source));
                match self.genie.as_mut() {
                    Some(g) => g.minimize_from_dock(fg, wins, anchor),
                    None => genie::minimize_all(&wins),
                }
                self.dock.mark_minimized_hint(fg);
                self.push_running_snapshot();
            }
            Act::Restore { front, minimized } => {
                let anchor = self.resolve_genie_anchor(front, Some(source));
                match self.genie.as_mut() {
                    Some(g) => g.restore(front, minimized, anchor),
                    None => genie::restore_async(front, minimized),
                }
            }
        }
        true
    }

    fn update_fullscreen(&mut self) {
        // While our own flyout/Apps menu or Settings window has foreground over a fullscreen app,
        // preserve the fullscreen state so we don't shrink the work area or flash the top bar behind it.
        if (self.fly.is_some() || self.win.is_some()) && foreground_is_own_process() {
            return;
        }
        let full_rect = foreground_fullscreen_rect();
        for d in &mut self.secondary {
            d.set_fullscreen_hidden(full_rect.is_some_and(|r| rect_covers_monitor(r, d.display.rect)));
        }
        let on = full_rect.is_some_and(|r| rect_covers_monitor(r, self.dock.display.rect));
        // Only pause the Windows-key hook for Remote Desktop / VM console sessions so the Win key
        // always summons the Dock + Apps menu over normal fullscreen apps and games.
        winkey::set_paused(on && foreground_is_remote_session());
        if on != self.fullscreen {
            self.fullscreen = on;
            self.dock.set_fullscreen_hidden(on);
            if let Some(g) = self.genie.as_mut() {
                g.pause(on); // game mode: nothing of ours in the input path
            }
            switcher::set_paused(on);
            ai_usage::set_paused(on);
            widgets::pause(on);
            if let Some(isl) = self.island.as_mut() {
                isl.on_fullscreen(on, self.bar.as_mut());
            }
            if let Some(b) = self.bar.as_mut() {
                b.set_hidden(on);
            }
            self.sync_genie_z();
            if !on {
                if !winrust_adapter::is_explorer_lent() {
                    taskbar::keep_hidden(); // Explorer re-shows it as the fullscreen app leaves
                }
                self.sync_work_areas(true);
                self.dock.refresh_now();
                self.push_running_snapshot();
            }
        }
        // the same refresh asks whether a maximized window sits under the bar (its solid mode, if on)
        if let Some(b) = self.bar.as_mut() {
            b.poll_covered();
        }
    }

    /// Registers or clears the Spotlight global hotkey deterministically per `SpotlightHotkeyMode` (`AC-CFG-01`, `DSG-M08`).
    fn apply_spotlight_hotkey(&self) {
        use windows::Win32::Foundation::GetLastError;
        use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS};
        unsafe {
            let _ = UnregisterHotKey(HWND::default(), 1);
        }
        let mode = winrust_adapter::SpotlightHotkeyMode::parse(&self.dock.config().spotlight_hotkey_mode);
        let rs_present = winrust_adapter::detect_rust_search();
        let mut res = winrust_adapter::resolve_spotlight_hotkey(mode, rs_present);
        if res.vk != 0 {
            let ok = unsafe { RegisterHotKey(HWND::default(), 1, HOT_KEY_MODIFIERS(res.modifiers), res.vk) };
            if ok.is_err() {
                let err_code = unsafe { GetLastError().0 };
                res = winrust_adapter::resolve_spotlight_hotkey_with_register_result(mode, rs_present, Some(err_code));
                if let Some(msg) = &res.conflict_error {
                    winrust_adapter::log_diagnostic(&format!("component=hotkey action=register_failed mode={} err={err_code} msg={msg}", mode.as_str()));
                }
            }
        }
        winrust_adapter::record_hotkey_resolution(&res);
    }

    fn close_flyout(&mut self) {
        if let Some(mut f) = self.fly.take() {
            f.close();
        }
        self.dock.set_flyout_open(false);
        if let Some(b) = self.bar.as_mut() {
            b.set_open_extra(None);
        }
    }

    /// Persists any pending `IslandDiskDrive` change via the single `Dock::update_config` writer
    /// (avoids racing `config.json.tmp` against concurrent `save_key` calls) and mirrors to secondary docks.
    fn flush_island_dirty_drive(&mut self) {
        if let Some(drive) = self.island.as_mut().and_then(|i| i.take_dirty_disk_drive()) {
            let cfg = self.dock.update_config(|c| c.island_disk_drive = drive).clone();
            for d in &mut self.secondary {
                d.mirror_config(&cfg, false);
            }
        }
    }

    fn close_island(&mut self, context_menu: bool) {
        if let Some(isl) = self.island.as_mut() {
            isl.close(self.bar.as_mut(), context_menu);
        }
        self.flush_island_dirty_drive();
    }

    fn toggle_island(&mut self, tab: Option<island_fsm::IslandTabId>) {
        hang::breadcrumb(17);
        self.close_flyout();
        if let (Some(isl), Some(b)) = (self.island.as_mut(), self.bar.as_mut()) {
            isl.toggle(b, tab);
        }
        self.flush_island_dirty_drive();
        hang::breadcrumb(18);
    }

    /// Open a menu bar extra under the item spanning `[left_px, right_px]`, or close it if already open.
    fn toggle_flyout(&mut self, kind: menubar::Extra, left_px: i32, right_px: i32) {
        hang::breadcrumb(2);
        if kind == menubar::Extra::Calendar {
            return self.toggle_island(Some(island_fsm::IslandTabId::Calendar));
        }
        let same = self.fly.as_ref().is_some_and(|f| f.kind == kind);
        hang::breadcrumb(3);
        self.close_flyout();
        if same {
            return;
        }
        hang::breadcrumb(4);
        self.close_island(false);
        hang::breadcrumb(5);
        let content: Box<dyn flyout::Content> = match kind {
            menubar::Extra::Battery => Box::new(fly_battery::BatteryFly::new()),
            menubar::Extra::ControlCenter => {
                Box::new(fly_cc::ControlCenter::with_options(
                    self.dock.config().battery_percent,
                    self.dock.config().tray_icons,
                ))
            }
            menubar::Extra::Power => Box::new(fly_power::PowerFly::new()),
            menubar::Extra::Tray => Box::new(fly_tray::TrayFly::new()),
            menubar::Extra::Ai => Box::new(fly_ai::AiFly::new()),
            menubar::Extra::Calendar => unreachable!("redirected to Dynamic Island Calendar tab above"),
            menubar::Extra::Settings => return self.open_settings(),
            menubar::Extra::Launchpad => {
                let reveal = self.dock.is_fullscreen_hidden()
                    || (self.dock.auto_hide() && self.dock.config().launchpad_style != "classic");
                if reveal {
                    self.dock.peek(2.2);
                    self.dock.set_flyout_open(true);
                }
                self.all_apps()
            }
            menubar::Extra::WinX => {
                if self.dock.is_fullscreen_hidden() || self.dock.auto_hide() {
                    self.dock.peek(2.2);
                    self.dock.set_flyout_open(true);
                }
                self.winx_content()
            }
            menubar::Extra::Spotlight => {
                if self.dock.is_fullscreen_hidden() {
                    self.dock.peek(2.2);
                    self.dock.set_flyout_open(true);
                }
                Box::new(spotlight::Spotlight::new(!self.dock.config().reduce_motion))
            }
        };
        let Some(b) = self.bar.as_mut() else { return };
        hang::breadcrumb(6);
        b.set_open_extra(Some(kind));
        let top = b.bottom_px() + if kind.centred() { (40.0 * b.dpi()) as i32 } else { 0 };
        let anchor = match kind {
            menubar::Extra::Calendar => flyout::AnchorAlign::center_of(left_px, right_px),
            _ if kind.centred() => flyout::AnchorAlign::ScreenCentered,
            _ => flyout::AnchorAlign::Right(right_px),
        };
        let below_dock = content.dock_aligned_rect().is_some().then_some(self.dock.hwnd);
        self.fly = Some(flyout::Flyout::open_with_z(kind, content, anchor, top, b.dpi(), below_dock));
    }

    /// The Settings panel, centred near the top of the screen. It stays up until closed with Esc or a click
    /// outside, so the dock can be watched while sliders move.
    fn open_settings(&mut self) {
        // Prefer unified WinRust Settings (`rust-settings.exe dock`) when installed; fall back to the embedded window otherwise.
        if winrust_adapter::open_rust_settings_dock() {
            self.close_flyout();
            return;
        }
        if let Some(w) = self.win.as_mut().filter(|_| !self.win_widgets) {
            return w.raise();
        }
        if let Some(mut w) = self.win.take() {
            w.close();
        }
        self.win_widgets = false;
        self.close_flyout();
        let mut s = fly_settings::Settings::new(self.dock.config());
        s.set_started(self.started);
        let (top, dpi) = match self.bar.as_ref() {
            Some(b) => (b.bottom_px() + (40.0 * b.dpi()) as i32, b.dpi()),
            None => ((80.0 * self.dock.dpi) as i32, self.dock.dpi),
        };
        self.win = Some(flyout::Flyout::open(menubar::Extra::Settings, Box::new(s), flyout::AnchorAlign::ScreenCentered, top, dpi));
    }

    /// Edit Widgets, in the window slot Settings uses (one of the two at a time).
    fn open_widget_editor(&mut self, sel: usize) {
        if let Some(w) = self.win.as_mut().filter(|_| self.win_widgets) {
            return w.raise();
        }
        if let Some(mut w) = self.win.take() {
            w.close();
        }
        self.close_flyout();
        let (top, dpi) = match self.bar.as_ref() {
            Some(b) => (b.bottom_px() + (40.0 * b.dpi()) as i32, b.dpi()),
            None => ((80.0 * self.dock.dpi) as i32, self.dock.dpi),
        };
        let content = Box::new(fly_widgets::EditWidgets::new(sel));
        self.win = Some(flyout::Flyout::open(menubar::Extra::Settings, content, flyout::AnchorAlign::ScreenCentered, top, dpi));
        self.win_widgets = true;
    }

    /// Spotlight from Alt+Space or the menu bar's magnifier (works without the menu bar too).
    fn open_spotlight(&mut self) {
        if self.bar.is_some() {
            return self.toggle_flyout(menubar::Extra::Spotlight, 0, 0);
        }
        // the same key again closes it, as with the menu bar (a Windows key pressed by mistake is one more tap)
        let open = self.fly.as_ref().is_some_and(|f| f.kind == menubar::Extra::Spotlight);
        self.close_flyout();
        if open {
            return;
        }
        self.close_island(false);
        if self.dock.is_fullscreen_hidden() {
            self.dock.peek(2.2);
            self.dock.set_flyout_open(true);
        }
        let content = Box::new(spotlight::Spotlight::new(!self.dock.config().reduce_motion));
        self.fly = Some(flyout::Flyout::open(menubar::Extra::Spotlight, content, flyout::AnchorAlign::ScreenCentered, (80.0 * self.dock.dpi) as i32, self.dock.dpi));
    }

    /// Launchpad from the dock's menu (works without the menu bar too).
    fn open_launchpad(&mut self) {
        if self.bar.is_some() {
            return self.toggle_flyout(menubar::Extra::Launchpad, 0, 0);
        }
        let open = self.fly.as_ref().is_some_and(|f| f.kind == menubar::Extra::Launchpad);
        self.close_flyout();
        if open {
            return;
        }
        self.close_island(false);
        if self.dock.is_fullscreen_hidden()
            || (self.dock.auto_hide() && self.dock.config().launchpad_style != "classic")
        {
            self.dock.peek(2.2);
            self.dock.set_flyout_open(true);
        }
        let dpi = self.dock.dpi;
        let content = self.all_apps();
        let below_dock = content.dock_aligned_rect().is_some().then_some(self.dock.hwnd);
        self.fly = Some(flyout::Flyout::open_with_z(menubar::Extra::Launchpad, content, flyout::AnchorAlign::ScreenCentered, (80.0 * dpi) as i32, dpi, below_dock));
    }

    /// `Win + X` Quick Link menu aligned 1:1 above the Dock (`win-x-quicklink-mockup.svg`).
    fn open_winx(&mut self) {
        if self.bar.is_some() {
            return self.toggle_flyout(menubar::Extra::WinX, 0, 0);
        }
        let open = self.fly.as_ref().is_some_and(|f| f.kind == menubar::Extra::WinX);
        self.close_flyout();
        if open {
            return;
        }
        self.close_island(false);
        if self.dock.is_fullscreen_hidden() || self.dock.auto_hide() {
            self.dock.peek(2.2);
            self.dock.set_flyout_open(true);
        }
        let dpi = self.dock.dpi;
        let content = self.winx_content();
        let below_dock = content.dock_aligned_rect().is_some().then_some(self.dock.hwnd);
        self.fly = Some(flyout::Flyout::open_with_z(menubar::Extra::WinX, content, flyout::AnchorAlign::ScreenCentered, (80.0 * dpi) as i32, dpi, below_dock));
    }

    fn dock_top_safe_px(&self, monitor_top_px: i32, dpi: f64) -> i32 {
        let pad = (8.0 * dpi).round() as i32;
        match self.bar.as_ref() {
            Some(b) => (b.bottom_px() + pad).max(monitor_top_px + pad),
            None => monitor_top_px + pad,
        }
    }

    fn winx_content(&self) -> Box<dyn flyout::Content> {
        let (dock_rect, monitor_rect, dpi) = self.dock.resting_plate_rect_px();
        let top_safe = self.dock_top_safe_px(monitor_rect.top, dpi);
        Box::new(fly_winx::WinXFly::new_dock_aligned(dock_rect, monitor_rect, top_safe, dpi))
    }

    /// Every app, in the style picked in Settings: the Dock-aligned Apps window (`apps-menu-mockup.svg`) or full-screen Launchpad.
    fn all_apps(&self) -> Box<dyn flyout::Content> {
        let c = self.dock.config();
        if c.launchpad_style == "classic" {
            Box::new(launchpad::Launchpad::new(!c.reduce_motion))
        } else {
            let (dock_rect, monitor_rect, dpi) = self.dock.resting_plate_rect_px();
            let top_safe = self.dock_top_safe_px(monitor_rect.top, dpi);
            Box::new(apps::Apps::new_dock_aligned(!c.reduce_motion, dock_rect, monitor_rect, top_safe, dpi))
        }
    }

    /// Reloads `%APPDATA%\MacDock\config.json` live when WinRust Settings (Dock tab) saves changes.
    fn reload_config_from_disk(&mut self) {
        let Some(mut fresh) = config::read_disk().and_then(|v| Config::from_value(Some(v))) else {
            return;
        };
        fresh.enforce_winrust_safety_invariants();
        let old = self.dock.config().clone();
        self.dock.update_config(|c| *c = fresh.clone());
        if old.spotlight_hotkey_mode != fresh.spotlight_hotkey_mode {
            self.apply_spotlight_hotkey();
        }
        if old.win_spotlight != fresh.win_spotlight {
            winkey::set(fresh.win_spotlight);
        }
        if old.genie != fresh.genie {
            if fresh.genie && self.genie.is_none() {
                let mut g = genie::Genie::new();
                g.start();
                self.genie = Some(g);
                self.sync_genie_z();
            } else if !fresh.genie {
                if let Some(mut g) = self.genie.take() {
                    g.stop();
                }
            }
        }
        if old.interface_font != fresh.interface_font {
            gfx::set_interface_font(&fresh.interface_font);
        }
        if old.language != fresh.language {
            i18n::set(&fresh.language);
        }
        i18n::set_clock_options(&fresh.clock_format, fresh.clock_seconds, fresh.clock_show_date);
        if old.hide_taskbar != fresh.hide_taskbar {
            if fresh.hide_taskbar {
                taskbar::hide();
            } else {
                taskbar::restore(false);
            }
        }
        if let Some(b) = self.bar.as_mut() {
            b.set_solid_option(fresh.menu_bar_solid);
            b.set_light_mode(fresh.light_mode);
            b.set_reduce_motion(fresh.reduce_motion);
            b.set_option(menubar::BarOpt::BatteryPercent, fresh.battery_percent);
            b.set_option(menubar::BarOpt::AiUsage, fresh.ai_usage);
            b.set_option(menubar::BarOpt::TrayIcons, fresh.tray_icons);
            b.redraw();
        }
        if let Some(isl) = self.island.as_mut() {
            isl.set_reduce_motion(fresh.reduce_motion);
            isl.invalidate();
        }
        if fresh.ai_usage && !old.ai_usage && fresh.menu_bar {
            ai_usage::start(fresh.claude_limit_5h, fresh.claude_usage_oauth && winrust_adapter::is_claude_oauth_compiled(), || {});
        }
        self.dock.settings_changed(&old, true);
        if old.secondary_docks != self.dock.cfg.secondary_docks {
            self.reconcile_displays();
        }
        self.sync_config(self.dock.hwnd, true);
        self.apply_genie_timing();
    }

    fn on_settings(&mut self, ch: fly_settings::Change) -> bool {
        use fly_settings::{Change, Key};
        let old = self.dock.config().clone();
        let mut done = true;
        match ch {
            Change::Open => {
                self.open_settings();
                return true;
            }
            Change::EditWidgets(sel) => {
                self.open_widget_editor(sel);
                return true;
            }
            Change::Restart => {
                self.dock.config().save();
                let _ = winrust_adapter::trigger_restart_handoff();
                return false;
            }
            Change::OpenConfig => {
                let _ = winrust_adapter::open_config_unelevated();
                return true;
            }
            Change::OpenDateTime => {
                winrust_adapter::open_settings("ms-settings:dateandtime");
                return true;
            }
            Change::ResetAnimations => {
                self.dock.update_config(fly_settings::reset_animations);
            }
            Change::ResetAll => {
                // one change at a time, so each gets the same follow-up as when it is set by hand
                for (k, v) in fly_settings::defaults_differing(self.dock.config()) {
                    self.on_settings(Change::Set(k, v, true));
                }
                self.dock.update_config(|c| c.reset_winrust_defaults());
                self.apply_spotlight_hotkey();
                return true;
            }
            Change::Set(k, v, d) => {
                done = d;
                let mut changed = false;
                self.dock.update_config(|c| {
                    changed = fly_settings::apply(c, k, v);
                    c.enforce_winrust_safety_invariants();
                });
                if !changed && !done {
                    return true;
                }
                let c = self.dock.config().clone();
                if old.spotlight_hotkey_mode != c.spotlight_hotkey_mode {
                    self.apply_spotlight_hotkey();
                }
                match k {
                    Key::WinSpotlight => winkey::set(c.win_spotlight),
                    Key::Genie => {
                        if c.genie && self.genie.is_none() {
                            let mut g = genie::Genie::new();
                            g.start();
                            self.genie = Some(g);
                            self.sync_genie_z();
                        } else if !c.genie {
                            if let Some(mut g) = self.genie.take() {
                                g.stop();
                            }
                        }
                    }
                    Key::InterfaceFont => {
                        gfx::set_interface_font(&c.interface_font);
                        if let Some(b) = self.bar.as_mut() { b.redraw(); }
                        if let Some(isl) = self.island.as_mut() { isl.invalidate(); }
                    }
                    Key::Language => {
                        i18n::set(&c.language);
                        if let Some(w) = &self.win {
                            let title = shell::wide(i18n::t("MacDock Settings"));
                            unsafe { let _ = SetWindowTextW(w.hwnd, windows::core::PCWSTR(title.as_ptr())); }
                        }
                        if let Some(b) = self.bar.as_mut() {
                            b.redraw();
                        }
                        if let Some(isl) = self.island.as_mut() {
                            isl.invalidate();
                        }
                    }
                    Key::HideTaskbar => {
                        if c.hide_taskbar {
                            taskbar::hide();
                        } else {
                            taskbar::restore(false);
                        }
                    }
                    Key::MenuBarSolid => {
                        if let Some(b) = self.bar.as_mut() { b.set_solid_option(c.menu_bar_solid); }
                    }
                    Key::LightMode => {
                        if let Some(b) = self.bar.as_mut() { b.set_light_mode(c.light_mode); }
                        if let Some(isl) = self.island.as_mut() { isl.invalidate(); }
                    }
                    Key::ClockFormat | Key::ClockSeconds | Key::ClockShowDate => {
                        i18n::set_clock_options(&c.clock_format, c.clock_seconds, c.clock_show_date);
                        if let Some(b) = self.bar.as_mut() { b.redraw(); }
                        if let Some(isl) = self.island.as_mut() { isl.invalidate(); }
                    }
                    Key::ReduceMotion => {
                        if let Some(b) = self.bar.as_mut() { b.set_reduce_motion(c.reduce_motion); }
                        if let Some(isl) = self.island.as_mut() { isl.set_reduce_motion(c.reduce_motion); }
                    }
                    Key::BatteryPct | Key::AiUsage | Key::TrayIcons => {
                        let (o, on) = match k {
                            Key::BatteryPct => (menubar::BarOpt::BatteryPercent, c.battery_percent),
                            Key::AiUsage => (menubar::BarOpt::AiUsage, c.ai_usage),
                            _ => (menubar::BarOpt::TrayIcons, c.tray_icons),
                        };
                        if let Some(b) = self.bar.as_mut() {
                            b.set_option(o, on);
                        }
                        if k == Key::AiUsage && on && c.menu_bar {
                            ai_usage::start(c.claude_limit_5h, c.claude_usage_oauth, || {});
                        }
                    }
                    _ => {}
                }
            }
        }
        self.dock.settings_changed(&old, done);
        if old.secondary_docks != self.dock.cfg.secondary_docks { self.reconcile_displays(); }
        self.sync_config(self.dock.hwnd, done);
        self.apply_genie_timing();
        true
    }

    fn reconcile_displays(&mut self) {
        self.dock.display = display::Display::primary();
        let wanted = if self.dock.cfg.secondary_docks { display::secondary() } else { Vec::new() };
        self.secondary.retain_mut(|dock| {
            if let Some(d) = wanted.iter().find(|d| d.id == dock.display.id) {
                if *d != dock.display { dock.display = *d; dock.apply_display(); }
                true
            } else {
                destroy_dock(dock);
                false
            }
        });
        for d in wanted {
            if self.secondary.iter().any(|dock| dock.display.id == d.id) { continue; }
            let hwnd = dock::create_window();
            winrust_adapter::apply_scoped_uipi_dock(hwnd);
            dropfiles::register(hwnd);
            let mut dock = Dock::new(hwnd, self.dock.cfg.clone(), d);
            dock.start();
            self.secondary.push(dock);
        }
    }

    /// Applies per-monitor `SPI_SETWORKAREA` directly so maximized windows never overlap the
    /// Top Bar / Dynamic Island or the bottom Dock, even when `explorer.exe` is replaced (`rs-shell`)
    /// or ignores AppBars while hidden.
    fn sync_work_areas(&self, force: bool) {
        let explorer_running = taskbar::explorer_pid().is_some();
        if !self.fullscreen {
            let top_px = self
                .bar
                .as_ref()
                .filter(|b| !b.is_hidden())
                .map_or(0, |b| b.bottom_px());
            let bottom_px = self.dock.reserved_strip_px();
            workarea::apply_monitor_work_area(
                self.dock.display.rect,
                top_px,
                bottom_px,
                force,
                explorer_running,
            );
        }
        for d in &self.secondary {
            if !d.is_fullscreen_hidden() {
                workarea::apply_monitor_work_area(
                    d.display.rect,
                    0,
                    d.reserved_strip_px(),
                    force,
                    explorer_running,
                );
            }
        }
    }

    // Propagate a saved change before another screen handles input and saves its copy.
    fn sync_config(&mut self, source: HWND, relayout: bool) {
        let cfg = if source == self.dock.hwnd {
            if !std::mem::take(&mut self.dock.config_dirty) { return; }
            self.sync_work_areas(true);
            if self.secondary.is_empty() { return; }
            self.dock.cfg.clone()
        } else {
            let Some(d) = self.secondary.iter_mut().find(|d| d.hwnd == source) else { return };
            if !std::mem::take(&mut d.config_dirty) { return; }
            self.dock.mirror_config(&d.cfg, relayout);
            self.sync_work_areas(true);
            self.dock.cfg.clone()
        };
        for d in &mut self.secondary { if d.hwnd != source { d.mirror_config(&cfg, relayout); } }
    }

    fn apply_genie_timing(&mut self) {
        let c = self.dock.config();
        let reduce_motion = c.reduce_motion;
        flyout::set_motion(!reduce_motion);
        let secs = (c.genie_secs(false), c.genie_secs(true));
        if let Some(g) = self.genie.as_mut() {
            g.secs = secs;
        }
        if let Some(isl) = self.island.as_mut() {
            isl.set_reduce_motion(reduce_motion);
        }
    }

    fn handle(&mut self, e: Ev) -> bool {
        match e {
            Ev::Dock(source, de) => {
                let primary = source == self.dock.hwnd;
                if !primary && matches!(de, DockEv::DisplayChanged) {
                    // A DPI change can be delivered only to the window on the affected monitor.
                    self.dock.handle(DockEv::DisplayChanged);
                    return true;
                }
                if primary && matches!(de, DockEv::DisplaySettled) {
                    self.reconcile_displays();
                    self.sync_work_areas(true);
                }
                if primary && matches!(de, DockEv::Backdrop(true)) {
                    for d in &mut self.secondary { d.handle(DockEv::Backdrop(true)); }
                }
                if primary && matches!(de, DockEv::Refresh) {
                    if let Some(pid) = taskbar::explorer_pid() {
                        if self.explorer_pid != Some(pid) {
                            self.explorer_pid = Some(pid);
                            if let Some(b) = self.bar.as_mut() {
                                b.shell_restarted();
                            }
                            self.dock.shell_restarted();
                            for d in &mut self.secondary { d.shell_restarted(); }
                        }
                        if let Some(b) = self.bar.as_mut() {
                            b.ensure_reservation();
                        }
                        self.dock.ensure_reservation();
                        for d in &mut self.secondary { d.ensure_reservation(); }
                    }
                    // Explorer's ABN_FULLSCREENAPP is unreliable with its taskbar hidden: ask on every refresh
                    self.update_fullscreen();
                    // Keep work area intact on both rs-shell (no Explorer) and Explorer-hidden sessions.
                    self.sync_work_areas(false);
                }
                let action = if primary { self.dock.handle(de) } else {
                    let Some(d) = self.secondary.iter_mut().find(|d| d.hwnd == source) else { return true };
                    d.handle(de)
                };
                if primary {
                    self.push_running_snapshot();
                }
                self.sync_config(source, true);
                if let Some(a) = action { return self.act(a, source); }
            }
            Ev::Foreground(h) => {
                let fg_hwnd = HWND(h as *mut _);
                for d in &mut self.secondary { d.on_foreground(fg_hwnd); }
                self.keep_over_desktop(fg_hwnd);
                self.dock.on_foreground(fg_hwnd);
                if let Some(b) = self.bar.as_mut() {
                    b.on_foreground(fg_hwnd);
                }
                if shell::window_pid(fg_hwnd) != std::process::id() {
                    self.update_fullscreen();
                }
                self.push_running_snapshot();
                if let Some(g) = self.genie.as_mut() {
                    g.on_foreground_or_moved(fg_hwnd);
                }
            }
            Ev::MoveSizeEnd(h) => {
                let hwnd = HWND(h as *mut _);
                if shell::window_pid(hwnd) != std::process::id() {
                    self.update_fullscreen();
                }
                if let Some(g) = self.genie.as_mut() {
                    g.on_foreground_or_moved(hwnd);
                }
            }
            Ev::MinimizeStart(h) => {
                let hwnd = HWND(h as *mut _);
                if self.genie.is_some() {
                    let anchor = self.resolve_genie_anchor(hwnd, None);
                    self.genie.as_mut().unwrap().on_minimize_start(hwnd, anchor);
                }
                self.dock.mark_minimized_hint(hwnd);
                self.push_running_snapshot();
            }
            Ev::MinimizeEnd(h) => {
                let hwnd = HWND(h as *mut _);
                self.dock.clear_minimized_hint(hwnd);
                self.push_running_snapshot();
            }
            Ev::Bar(be) => {
                let t0 = Instant::now();
                hang::breadcrumb(1);
                let Some(b) = self.bar.as_mut() else { return true };
                b.auto_hide_dock = self.dock.auto_hide();
                if let Some(act) = b.handle(be) {
                    let dur_us = t0.elapsed().as_micros().min(u32::MAX as u128) as u32;
                    let _ = diag_trace::record(
                        diag_trace::TraceKind::Click,
                        diag_trace::SurfaceId::MenuBar,
                        diag_trace::ActionTag::Open,
                        dur_us,
                        0,
                    );
                    if !self.handle_bar_act(act) {
                        return false;
                    }
                    let total_ms = t0.elapsed().as_millis();
                    if total_ms > 250 {
                        winrust_adapter::log_unified_warn(
                            "topbar-ui",
                            &format!("slow Ev::Bar action elapsed_ms={total_ms} last_breadcrumb={}", hang::breadcrumb_name(19)),
                        );
                    }
                }
                hang::breadcrumb(19);
            }
            Ev::Fly(h, fe) if self.win.as_ref().is_some_and(|w| w.hwnd.0 as isize == h) => {
                // the Settings window: only its red light (or Esc) ends it
                if let Some(cmd) = self.win.as_mut().and_then(|w| w.handle(fe)) {
                    if matches!(cmd, flyout::Cmd::Close) {
                        if let Some(mut w) = self.win.take() {
                            w.close();
                        }
                    }
                }
            }
            Ev::Fly(h, fe) => {
                if let Some(cmd) = self.fly.as_mut().filter(|f| f.hwnd.0 as isize == h).and_then(|f| f.handle(fe)) {
                    self.close_flyout();
                    match cmd {
                        flyout::Cmd::Launch(t) => shell::launch(&t),
                        flyout::Cmd::LaunchAdmin(t) => shell::launch_admin(&t),
                        flyout::Cmd::Pin(t) => self.dock.pin(&t),
                        flyout::Cmd::Copy(s) => {
                            shell::copy_text(&s);
                        }
                        flyout::Cmd::Settings => self.open_settings(),
                        flyout::Cmd::OpenLaunchpad => self.open_launchpad(),
                        flyout::Cmd::OpenSpotlight => self.open_spotlight(),
                        flyout::Cmd::Power(action) => {
                            let owner = self.bar.as_ref().map_or(self.dock.hwnd, |b| b.hwnd);
                            fly_power::execute_power_action(owner, action);
                        }
                        _ => {}
                    }
                }
            }
            Ev::Settings(ch) => return self.on_settings(ch),
            Ev::Spotlight => self.open_spotlight(),
            Ev::Launchpad => self.open_launchpad(),
            Ev::WinX => self.open_winx(),
            Ev::RunDialog => {
                self.close_flyout();
                let _ = winrust_adapter::open_run_dialog();
            }
            Ev::WinRustStyleChanged => {
                winrust_common::style::reload();
                let old = self.dock.config().clone();
                let seed = winrust_adapter::WinRustSeedFiles::read_system();
                self.dock.update_config(|c| {
                    if let Some(st) = seed.style_txt.as_deref().filter(|s| !s.trim().is_empty()) {
                        if matches!(c.dock_tint.as_str(), "auto" | "light" | "dark") {
                            c.dock_tint = winrust_adapter::map_winrust_style_to_tint(st).to_string();
                        }
                    }
                    if let Some(mode) = seed.autohide_txt.as_deref().and_then(winrust_adapter::map_winrust_autohide) {
                        c.set_auto_hide_mode(mode);
                    }
                    if let Some(lg) = seed.lang_txt.as_deref().filter(|s| !s.trim().is_empty()) {
                        c.language = winrust_adapter::map_winrust_lang(lg).to_string();
                    }
                    c.enforce_winrust_safety_invariants();
                });
                let cur = self.dock.config().clone();
                if old.language != cur.language {
                    i18n::set(&cur.language);
                }
                self.dock.settings_changed(&old, true);
                if let Some(b) = self.bar.as_mut() {
                    b.redraw();
                }
                if let Some(isl) = self.island.as_mut() {
                    isl.invalidate();
                }
            }
            Ev::ConfigReloaded => {
                self.reload_config_from_disk();
            }
            Ev::IslandData(mask, _gen) => {
                if let Some(isl) = self.island.as_mut() {
                    isl.on_data_ready(mask, self.bar.as_mut());
                }
                self.flush_island_dirty_drive();
            }
            Ev::Island(ie) => {
                let t0 = Instant::now();
                if let Some(isl) = self.island.as_mut() {
                    isl.handle(ie, self.bar.as_mut());
                }
                let dur_us = t0.elapsed().as_micros().min(u32::MAX as u128) as u32;
                let _ = diag_trace::record(
                    diag_trace::TraceKind::Click,
                    diag_trace::SurfaceId::DynamicIsland,
                    diag_trace::ActionTag::TabSwitch,
                    dur_us,
                    0,
                );
                self.flush_island_dirty_drive();
            }
            Ev::Genie(ge) => {
                if let Some(g) = self.genie.as_mut() {
                    g.handle(ge);
                }
            }
        }
        self.sync_config(self.dock.hwnd, true);
        true
    }

    fn handle_bar_act(&mut self, act: menubar::BarAct) -> bool {
        match act {
            menubar::BarAct::Quit => return false,
            menubar::BarAct::Restart => {
                self.dock.config().save();
                let _ = winrust_adapter::trigger_restart_handoff();
                return false;
            }
            menubar::BarAct::ToggleAutoHide => {
                let on = !self.dock.auto_hide();
                self.dock.set_auto_hide(on);
            }
            menubar::BarAct::Fullscreen => self.update_fullscreen(),
            menubar::BarAct::Option(o, on) => {
                let c = self.dock.update_config(|c| match o {
                    menubar::BarOpt::BatteryPercent => c.battery_percent = on,
                    menubar::BarOpt::AiUsage => c.ai_usage = on,
                    menubar::BarOpt::TrayIcons => c.tray_icons = on,
                });
                if o == menubar::BarOpt::AiUsage && on {
                    ai_usage::start(c.claude_limit_5h, c.claude_usage_oauth, || {});
                }
            }
            menubar::BarAct::Flyout(kind, l, r) => self.toggle_flyout(kind, l, r),
            menubar::BarAct::ToggleIsland { .. } => self.toggle_island(None),
            menubar::BarAct::DisplayChanged => {
                if let (Some(isl), Some(b)) = (self.island.as_mut(), self.bar.as_mut()) {
                    isl.on_display_changed(b);
                }
            }
            menubar::BarAct::OpenSettings => self.open_settings(),
            menubar::BarAct::ActivateWindow(h) => shell::activate(h),
            menubar::BarAct::Minimize { fg, wins } => {
                let anchor = self.resolve_genie_anchor(fg, None);
                match self.genie.as_mut() {
                    Some(g) => g.minimize_from_dock(fg, wins, anchor),
                    None => genie::minimize_all(&wins),
                }
                self.dock.mark_minimized_hint(fg);
                self.push_running_snapshot();
            }
            menubar::BarAct::Restore { front, minimized } => {
                let anchor = self.resolve_genie_anchor(front, None);
                match self.genie.as_mut() {
                    Some(g) => g.restore(front, minimized, anchor),
                    None => genie::restore_async(front, minimized),
                }
            }
            menubar::BarAct::CloseWindows(wins) => {
                for w in wins {
                    shell::close(w);
                }
            }
            menubar::BarAct::LaunchNewWindow(target) => {
                let _ = winrust_adapter::launch_deelevated(&target, None);
            }
            menubar::BarAct::PinToggle { launch, pin } => {
                if pin {
                    self.dock.pin(&launch);
                } else {
                    self.dock.unpin_by_launch(&launch);
                }
                self.push_running_snapshot();
            }
            menubar::BarAct::ShowInExplorer(exe) => shell::show_in_explorer(&exe),
            menubar::BarAct::ShowWindowMenu { hwnd, x_px } => {
                self.close_flyout();
                self.close_island(true);
                if let Some(next) = self.bar.as_mut().and_then(|b| b.show_window_menu(hwnd, x_px)) {
                    return self.handle_bar_act(next);
                }
            }
            menubar::BarAct::ShowOverflowMenu { x_px } => {
                self.close_flyout();
                self.close_island(true);
                if let Some(next) = self.bar.as_mut().and_then(|b| b.show_overflow_menu(x_px)) {
                    return self.handle_bar_act(next);
                }
            }
            menubar::BarAct::ShowBarContextMenu { x_px } => {
                self.close_flyout();
                self.close_island(true);
                let auto_hide = self.dock.auto_hide();
                if let Some(b) = self.bar.as_mut() {
                    b.auto_hide_dock = auto_hide;
                }
                if let Some(next) = self.bar.as_mut().and_then(|b| b.show_bar_context_menu(x_px)) {
                    return self.handle_bar_act(next);
                }
            }
        }
        true
    }
}

fn destroy_dock(d: &mut Dock) {
    d.shutdown();
    dropfiles::unregister(d.hwnd);
    unsafe { let _ = DestroyWindow(d.hwnd); }
}

#[cfg(test)]
mod monitor_tests {
    use super::*;

    #[test]
    #[ignore = "requires an interactive Windows desktop with an extended display"]
    fn secondary_toggle_preserves_primary_and_does_not_quit() {
        let displays = display::secondary();
        assert!(!displays.is_empty(), "connect an extended display");
        unsafe { let _ = windows::Win32::System::Ole::OleInitialize(None); }
        let hwnd = dock::create_window();
        let mut cfg = Config::default();
        cfg.auto_hide = true; // do not reserve work area or alter the running shell in this test
        cfg.hide_taskbar = false;
        cfg.badges = false;
        let mut app = App { dock: Dock::new(hwnd, cfg, display::Display::primary()), secondary: Vec::new(),
            genie: None, bar: None, island: None, fly: None, win: None, win_widgets: false, fullscreen: false, explorer_pid: None, started: [false; 4] };
        app.reconcile_displays();
        assert_eq!(app.secondary.len(), displays.len());
        let first = app.secondary[0].hwnd;
        app.reconcile_displays();
        assert_eq!(app.secondary[0].hwnd, first);
        app.dock.cfg.secondary_docks = false;
        app.reconcile_displays();
        assert!(app.secondary.is_empty());
        unsafe {
            assert!(!IsWindow(first).as_bool());
            assert!(IsWindow(hwnd).as_bool());
            assert!(!PeekMessageW(&mut MSG::default(), HWND::default(), WM_QUIT, WM_QUIT, PM_NOREMOVE).as_bool());
            DestroyWindow(hwnd).unwrap();
            windows::Win32::System::Ole::OleUninitialize();
        }
    }
}

/// Below medium integrity (a Low Mandatory Label on the exe or its folder carries over to the process).
fn low_integrity() -> bool {
    use windows::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel, TOKEN_MANDATORY_LABEL, TOKEN_QUERY};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut tok = windows::Win32::Foundation::HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_err() {
            return false;
        }
        let mut buf = [0u8; 128];
        let mut n = 0u32;
        let ok = GetTokenInformation(tok, TokenIntegrityLevel, Some(buf.as_mut_ptr() as *mut _), buf.len() as u32, &mut n).is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(tok);
        if !ok {
            return false;
        }
        let label = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let count = *GetSidSubAuthorityCount(label.Label.Sid) as u32;
        *GetSidSubAuthority(label.Label.Sid, count - 1) < 0x2000
    }
}

fn class_of(h: HWND) -> String {
    let mut cls = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut cls) } as usize;
    String::from_utf16_lossy(&cls[..n])
}

fn is_desktop(h: HWND) -> bool {
    matches!(class_of(h).as_str(), "Progman" | "WorkerW")
}

/// The desktop sits above every app window (show desktop is on), not at the bottom as usual. The first
/// visible, uncloaked, non-topmost window from the top tells: the desktop itself, or an app.
fn desktop_raised() -> bool {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    unsafe {
        let me = std::process::id();
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.0.is_null() {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
            if IsWindowVisible(h).as_bool() && cloaked == 0 && shell::window_pid(h) != me {
                if is_desktop(h) {
                    return true;
                }
                if ex & WS_EX_TOPMOST.0 as isize == 0 && ex & WS_EX_TOOLWINDOW.0 as isize == 0 {
                    return false;
                }
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
        false
    }
}

fn foreground_is_own_process() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        !fg.0.is_null() && shell::window_pid(fg) == std::process::id()
    }
}

fn is_remote_session_client(exe_name: Option<&str>, class_name: &str) -> bool {
    if matches!(class_name, "TscShellContainerClass" | "RAIL_WINDOW") {
        return true;
    }
    const REMOTE_EXES: [&str; 7] = [
        "mstsc.exe",
        "msrdc.exe",
        "vmconnect.exe",
        "vmware.exe",
        "vmware-vmx.exe",
        "VirtualBoxVM.exe",
        "vncviewer.exe",
    ];
    exe_name.is_some_and(|n| REMOTE_EXES.iter().any(|r| shell::eq_ic(r, n)))
}

fn foreground_is_remote_session() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(fg, &mut cls) as usize;
        let cls = String::from_utf16_lossy(&cls[..n]);
        let exe = shell::exe_name(shell::window_pid(fg));
        is_remote_session_client(exe.as_deref(), &cls)
    }
}

/// Returns `true` when a captionless foreground window covers the entire monitor `mon`
/// (tolerating borderless fullscreen overshoot like `1920x1082` or `-8..+8`, and up to 2 px inset,
/// while rejecting work-area-bounded maximized windows whose top sits below the top bar).
fn rect_covers_monitor(win: RECT, mon: RECT) -> bool {
    let mw = mon.right - mon.left;
    let mh = mon.bottom - mon.top;
    if mw <= 0 || mh <= 0 {
        return false;
    }
    const TOL: i32 = 2;
    win.left <= mon.left + TOL
        && win.top <= mon.top + TOL
        && win.right >= mon.right - TOL
        && win.bottom >= mon.bottom - TOL
}

fn foreground_fullscreen_rect() -> Option<RECT> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || shell::window_pid(fg) == std::process::id() {
            return None;
        }
        // screenshot / screen tool overlays cover the screen for a moment; hiding for them made dock and bar
        // blink away on every Win+Shift+S. Tool windows (no taskbar button) are never a game either.
        if GetWindowLongPtrW(fg, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize != 0 {
            return None;
        }
        const OVERLAYS: [&str; 9] = [
            "ScreenClippingHost.exe", "SnippingTool.exe", "ScreenSketch.exe", "ShareX.exe", "Lightshot.exe",
            "Greenshot.exe", "PowerToys.ScreenRuler.exe", "PowerToys.PowerOCR.exe", "PowerToys.ColorPickerUI.exe",
        ];
        if shell::exe_name(shell::window_pid(fg)).is_some_and(|n| OVERLAYS.iter().any(|o| shell::eq_ic(o, &n))) {
            return None;
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(fg, &mut cls) as usize;
        let cls = String::from_utf16_lossy(&cls[..n]);
        if ["Progman", "WorkerW", "Shell_TrayWnd"].contains(&cls.as_str()) {
            return None;
        }
        // anything with a title bar is not fullscreen, even when it covers the whole screen because no AppBar
        // space is reserved; a fullscreen app sits exactly on the monitor without one. Not IsZoomed: Chrome and
        // Edge keep WS_MAXIMIZE when a maximized window goes fullscreen (F11, YouTube), only the caption goes.
        if GetWindowLongPtrW(fg, GWL_STYLE) & WS_CAPTION.0 as isize == WS_CAPTION.0 as isize {
            return None;
        }
        let mut r = RECT::default();
        if GetWindowRect(fg, &mut r).is_err() {
            return None;
        }
        Some(r)
    }
}

fn main() {
    unsafe {
        use windows::Win32::System::LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32};
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
    let cli = winrust_adapter::parse_cli_args(std::env::args().skip(1));
    match cli {
        winrust_adapter::CliAction::Version => {
            println!("{} ({})", winrust_adapter::VERSION_BANNER, winrust_adapter::UPSTREAM_COMMIT);
            return;
        }
        winrust_adapter::CliAction::RunDialog => {
            winrust_adapter::run_native_run_dialog();
            return;
        }
        winrust_adapter::CliAction::Restore => {
            // Fast, idempotent, null-safe escape hatch (no mutex, no UI, always exit 0 even when ReplaceExplorer=1).
            taskbar::restore(true);
            genie::restore_system_animation();
            winrust_adapter::log_diagnostic("action=cli_restore status=ok");
            return;
        }
        winrust_adapter::CliAction::DumpTrace => {
            if !winrust_adapter::post_dump_trace_to_existing_sentinel() {
                diag_trace::flush_async();
            }
            winrust_adapter::log_diagnostic("action=cli_dump_trace status=ok");
            return;
        }
        winrust_adapter::CliAction::HangDump { pid } => {
            winrust_adapter::log_diagnostic(&format!("action=cli_hang_dump target_pid={pid} status=recorded"));
            return;
        }
        winrust_adapter::CliAction::RunNormal { open_settings: true } => {
            // Forward --settings to an already-running topbar sentinel window if present.
            if winrust_adapter::post_open_settings_to_existing_sentinel() {
                return;
            }
        }
        _ => {}
    }
    // Scoped panic hook (`H-R1-03`, `ADR-008`): 128 KB rotating append + skip taskbar recovery on caught workers.
    std::panic::set_hook(Box::new(|info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let stamp = winrust_adapter::format_iso8601_utc(ts);
        let worker_scoped = winrust_adapter::in_guarded_worker();
        {
            let _lock = PANIC_LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let path = winrust_adapter::panic_log_path();
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if std::fs::metadata(&path).is_ok_and(|m| m.len() >= PANIC_LOG_MAX_BYTES) {
                let rotated = path.with_extension("log.old");
                let _ = std::fs::remove_file(&rotated);
                let _ = std::fs::rename(&path, &rotated);
            }
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                use std::io::Write;
                let _ = writeln!(f, "[{stamp}] pid={} worker_scoped={worker_scoped} {info}\n{bt}\n---", std::process::id());
            }
        }
        winrust_adapter::log_diagnostic(&format!("component=panic_hook worker_scoped={worker_scoped} info={info}"));
        winrust_adapter::log_unified_error(
            "topbar-panic",
            &format!("worker_scoped={worker_scoped} info={info}"),
        );
        if !worker_scoped {
            if diag_trace::is_enabled() {
                diag_trace::flush_async();
            }
            taskbar::restore(true);
            genie::restore_system_animation();
        }
    }));
    // Arm early startup watchdog BEFORE DualMutexGuard / Explorer wait / window creation (`H-R1-08`).
    hang::watch_startup();
    // Dual single-instance guard: Local\topbar-single + MacDock.Singleton (10 tries normal, 200 tries --restart).
    let tries = winrust_adapter::mutex_retry_count(cli);
    let Some(dual_mutex) = winrust_adapter::DualMutexGuard::acquire(tries) else {
        winrust_adapter::log_unified_warn("topbar", "startup skipped: dual mutex already held by active instance");
        return;
    };
    winrust_adapter::log_unified_info(
        "topbar",
        &format!(
            "startup version={} os_build={} diag={}",
            winrust_adapter::VERSION_BANNER,
            winrust_common::windows_build(),
            diag_trace::is_enabled()
        ),
    );
    // Wait up to 45s for Explorer to become the shell unless ReplaceExplorer=1 && NativeDesktop!=1.
    let _ = winrust_adapter::wait_for_explorer_policy();
    // Autostart is managed solely by WinRust Scheduled Task "topbar" (never write HKCU\...\Run "MacDock").
    if !winrust_adapter::autorun_managed_by_winrust() {
        menubar::heal_login();
    }
    let cfg = Config::load();
    i18n::set(&cfg.language);
    i18n::set_clock_options(&cfg.clock_format, cfg.clock_seconds, cfg.clock_show_date);
    gfx::set_interface_font(&cfg.interface_font);
    if low_integrity() {
        // Explorer refuses AppBars from a low-integrity process and %APPDATA% is read-only to it: this happens
        // when the exe sits in a folder with a Low Mandatory Label (e.g. a sandboxed build folder)
        unsafe {
            MessageBoxW(
                None,
                windows::core::PCWSTR(shell::wide(i18n::t("MacDock is running at low integrity, so it cannot reserve screen space or save settings.

Copy topbar.exe to a normal folder (for example %ProgramFiles%\\topbar) and start it from there.")).as_ptr()),
                w!("WinRust Topbar"),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = windows::Win32::System::Ole::OleInitialize(None); // drag and drop onto the dock
    }
    // Register & create top-level hidden "topbar" sentinel window (NEVER HWND_MESSAGE) for ReShell/rs-shell/rust-explorer.
    let sentinel_hwnd = winrust_adapter::create_sentinel_window(Some(sentinel_proc));
    // Spawn panic-guarded WinRust resident loops (MemAuto + Eco Game Mode).
    winrust_adapter::start_resident_winrust_loops();
    if cfg.hide_taskbar && !winrust_adapter::is_explorer_lent() {
        taskbar::hide();
    }
    let hwnd = dock::create_window();
    winrust_adapter::apply_scoped_uipi_dock(hwnd);
    dropfiles::register(hwnd);
    let genie = cfg.genie.then(genie::Genie::new);
    let bar = cfg.menu_bar.then(|| {
        let mut b = menubar::MenuBar::new(menubar::create_window(), cfg.tray_icons, cfg.ai_usage, cfg.battery_percent);
        b.set_solid_option(cfg.menu_bar_solid);
        b.set_light_mode(cfg.light_mode);
        b.set_reduce_motion(cfg.reduce_motion);
        b
    });
    if cfg.menu_bar && cfg.ai_usage {
        ai_usage::start(cfg.claude_limit_5h, cfg.claude_usage_oauth && winrust_adapter::is_claude_oauth_compiled(), || {});
    }
    let want_widgets = cfg.desktop_widgets;
    let want_switcher = cfg.app_switcher;
    let started = [cfg.menu_bar, want_widgets, want_switcher, cfg.claude_usage_oauth];
    let mut app = App { dock: Dock::new(hwnd, cfg, display::Display::primary()), secondary: Vec::new(), genie, bar, island: None, fly: None, win: None, win_widgets: false, fullscreen: false, explorer_pid: taskbar::explorer_pid(), started };
    app.apply_genie_timing();
    if app.dock.config().launchpad_style == "classic" {
        flyout::warm_backdrop(); // only the full-screen Launchpad draws over it (~8 MB at 1080p)
    }
    let island_drive = app.dock.config().island_disk_drive;
    let island_reduce_motion = app.dock.config().reduce_motion;
    if let Some(b) = app.bar.as_mut() {
        b.start(); // reserve the top strip before the dock measures the work area
        let tabs = Box::new(island_tabs::IslandTabs::new(island_drive));
        app.island = Some(island::IslandOverlay::new(b, tabs, island_reduce_motion));
    }
    app.sync_genie_z();
    app.dock.start();
    app.push_running_snapshot();
    app.reconcile_displays();
    app.sync_work_areas(true);
    if want_widgets {
        widgets::start(); // after the bar and dock reserved their strips, so the work area is final
    }
    if want_switcher {
        switcher::start();
        fan::start();
    }
    winkey::bind_target(app.dock.hwnd);
    winkey::set(app.dock.config().win_spotlight);
    launchpad::refresh();
    launchpad::start_watcher();
    if winrust_adapter::is_upstream_updater_enabled() {
        update::cleanup();
        if app.dock.config().update_check {
            update::start();
        }
    }
    hang::attach_hwnd(hwnd);
    let open_settings_now = matches!(
        cli,
        winrust_adapter::CliAction::RunNormal { open_settings: true }
            | winrust_adapter::CliAction::Restart { open_settings: true }
    );
    if open_settings_now {
        app.open_settings();
    }
    if let Some(g) = app.genie.as_mut() {
        g.start();
    }
    let hooks: Vec<HWINEVENTHOOK> = [
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_MOVESIZEEND,
        EVENT_SYSTEM_MINIMIZESTART,
        EVENT_SYSTEM_MINIMIZEEND,
    ]
    .iter()
    .map(|&e| unsafe { SetWinEventHook(e, e, None, Some(on_win_event), 0, 0, WINEVENT_SKIPOWNPROCESS) })
    .collect();

    app.apply_spotlight_hotkey();
    let pacer = FramePacer::start(app.dock.hwnd.0 as isize);
    let mut frame_due = true;
    unsafe {
        let mut msg = MSG::default();
        'run: loop {
            if pacer.take_ready() {
                frame_due = true;
            }
            if !app.awake() || !frame_due {
                if app.awake() && !frame_due {
                    pacer.request_tick();
                }
                // asleep or waiting for off-UI frame pacer tick: stay responsive to input/WM_QUIT
                hang::mark(hang::IDLE, 0, 0);
                if !hang::next_message(&mut msg, HWND::default()) {
                    break;
                }
                if msg.message == WM_APP_FRAME_TICK {
                    let _ = pacer.take_ready();
                    frame_due = true;
                } else if msg.message == WM_APP_EVENTS_MORE {
                    // continue directly to bounded EVENTS drain
                } else {
                    if msg.message == WM_HOTKEY {
                        match msg.wParam.0 {
                            winkey::HOTKEY_WIN_LAUNCHPAD => push(Ev::Launchpad),
                            winkey::HOTKEY_WIN_X => push(Ev::WinX),
                            winkey::HOTKEY_WIN_R => push(Ev::RunDialog),
                            _ => push(Ev::Spotlight),
                        }
                    }
                    hang::mark(hang::DISPATCH, msg.message, msg.hwnd.0 as isize);
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'run;
                }
                if msg.message == WM_APP_FRAME_TICK {
                    let _ = pacer.take_ready();
                    frame_due = true;
                    continue;
                }
                if msg.message == WM_APP_EVENTS_MORE {
                    continue;
                }
                if msg.message == WM_HOTKEY {
                    match msg.wParam.0 {
                        winkey::HOTKEY_WIN_LAUNCHPAD => push(Ev::Launchpad),
                        winkey::HOTKEY_WIN_X => push(Ev::WinX),
                        winkey::HOTKEY_WIN_R => push(Ev::RunDialog),
                        _ => push(Ev::Spotlight),
                    }
                }
                hang::mark(hang::DISPATCH, msg.message, msg.hwnd.0 as isize);
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if pacer.take_ready() {
                frame_due = true;
            }
            let (events, has_more): (Vec<Ev>, bool) = EVENTS.with(|q| {
                let mut q = q.borrow_mut();
                let take = q.len().min(MAX_EVENTS_PER_TICK);
                let batch = q.drain(..take).collect();
                (batch, !q.is_empty())
            });
            for e in events {
                hang::mark(hang::EVENT, ev_kind(&e), 0);
                if !app.handle(e) {
                    break 'run;
                }
            }
            if has_more {
                let _ = PostMessageW(app.dock.hwnd, WM_APP_EVENTS_MORE, WPARAM(0), LPARAM(0));
            }
            if pacer.take_ready() {
                frame_due = true;
            }
            if app.awake() && frame_due {
                let t0 = Instant::now();
                hang::mark(hang::FRAME, 0, 0);
                if app.dock.awake {
                    app.dock.frame();
                    app.push_running_snapshot();
                }
                for d in &mut app.secondary { if d.awake { d.frame(); } }
                // an opening or moving flyout steps with the screen too
                for f in [app.fly.as_mut(), app.win.as_mut()].into_iter().flatten() {
                    if f.animating() {
                        f.anim_tick();
                    }
                }
                if let Some(isl) = app.island.as_mut() {
                    if isl.animating() {
                        isl.anim_tick(app.bar.as_mut());
                    }
                }
                let t1 = Instant::now();
                hang::mark(hang::GENIE, 0, 0);
                if let Some(g) = app.genie.as_mut() {
                    g.frame();
                }
                let t2 = Instant::now();
                hang::mark(hang::FLUSH, 0, 0);
                genie::loop_times((t1 - t0).as_secs_f64() * 1e3, t2.elapsed().as_secs_f64() * 1e3);
                frame_due = false;
                if app.awake() {
                    pacer.request_tick();
                }
            } else if app.awake() {
                pacer.request_tick();
            } else {
                frame_due = true;
            }
        }
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey(HWND::default(), 1);
        for h in hooks {
            let _ = UnhookWinEvent(h);
        }
        winkey::stop();
        switcher::stop();
        fan::stop();
        pacer.stop();
        hang::stop();
        if diag_trace::is_enabled() {
            diag_trace::flush_async();
        }
        if let Some(g) = app.genie.as_mut() {
            g.stop();
        }
        app.flush_island_dirty_drive();
        if let Some(mut isl) = app.island.take() {
            isl.shutdown();
        }
        if let Some(b) = app.bar.as_mut() {
            b.shutdown();
        }
        for d in &mut app.secondary { destroy_dock(d); }
        app.dock.shutdown();
        if !winrust_adapter::is_restart_requested() && taskbar::explorer_pid().is_none() {
            workarea::restore_monitor_work_area(app.dock.display.rect);
            for d in &app.secondary {
                workarea::restore_monitor_work_area(d.display.rect);
            }
        }
        dropfiles::unregister(hwnd);
        tray::stop();
        if !winrust_adapter::is_restart_requested() {
            taskbar::restore(false);
            genie::restore_system_animation();
        }
        if let Some(sh) = sentinel_hwnd {
            winrust_adapter::destroy_sentinel_window(sh);
        }
        let _ = DestroyWindow(hwnd);
    }
    // Release both Local\topbar-single and MacDock.Singleton before TerminateProcess so --restart acquires immediately.
    dual_mutex.release();
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
}

#[cfg(test)]
mod fullscreen_tests {
    use super::{is_remote_session_client, rect_covers_monitor};
    use windows::Win32::Foundation::RECT;

    #[test]
    fn remote_session_detection_only_pauses_winkey_for_rdp_and_vms() {
        assert!(is_remote_session_client(Some("mstsc.exe"), "MainWindow"));
        assert!(is_remote_session_client(Some("MSRDC.EXE"), "MainWindow"));
        assert!(is_remote_session_client(Some("VirtualBoxVM.exe"), "Qt5QWindowIcon"));
        assert!(is_remote_session_client(Some("vmware.exe"), "VMUIFrame"));
        assert!(is_remote_session_client(None, "TscShellContainerClass"));
        // Normal fullscreen apps & games keep Win key active so the Dock/Apps menu can always be summoned.
        assert!(!is_remote_session_client(Some("brave.exe"), "Chrome_WidgetWin_1"));
        assert!(!is_remote_session_client(Some("vlc.exe"), "Qt5QWindowIcon"));
        assert!(!is_remote_session_client(Some("Code.exe"), "Chrome_WidgetWin_1"));
        assert!(!is_remote_session_client(Some("game.exe"), "UnrealWindow"));
    }

    #[test]
    fn rect_covers_monitor_handles_overshoot_and_rejects_maximized_workarea() {
        let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        // Exact fullscreen
        assert!(rect_covers_monitor(RECT { left: 0, top: 0, right: 1920, bottom: 1080 }, mon));
        // Borderless fullscreen game overshoot (e.g. Defilade 1920x1082 or Unreal/Electron -8..+8)
        assert!(rect_covers_monitor(RECT { left: 0, top: 0, right: 1920, bottom: 1082 }, mon));
        assert!(rect_covers_monitor(RECT { left: -8, top: -8, right: 1928, bottom: 1088 }, mon));
        // 1px inset borderless
        assert!(rect_covers_monitor(RECT { left: 0, top: 0, right: 1920, bottom: 1079 }, mon));
        // Maximized windows below the 32px top bar must NOT trigger fullscreen
        assert!(!rect_covers_monitor(RECT { left: -8, top: 24, right: 1928, bottom: 1088 }, mon));
        assert!(!rect_covers_monitor(RECT { left: 0, top: 32, right: 1920, bottom: 1080 }, mon));
        // Partial window
        assert!(!rect_covers_monitor(RECT { left: 0, top: 0, right: 1200, bottom: 964 }, mon));
        // Secondary monitor with negative coordinates
        let sec = RECT { left: -1920, top: 0, right: 0, bottom: 1080 };
        assert!(rect_covers_monitor(RECT { left: -1920, top: 0, right: 0, bottom: 1082 }, sec));
        assert!(!rect_covers_monitor(RECT { left: 0, top: 0, right: 1920, bottom: 1082 }, sec));
    }
}
