//! The dock (port of DockWindow.cs): frosted plate, cosine magnification, launch and attention bounces,
//! running dots, unread badges, hover label, Trash, drag to reorder or remove, context menus, auto-hide and
//! an AppBar so maximized windows stop above it. One layered window that tiny-skia paints straight into.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LinearGradient, Paint, Pattern, PathBuilder, Pixmap, PixmapPaint,
    Point, Rect, SpreadMode, Stroke, Transform,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use crate::display::Display;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{SHEmptyRecycleBinW, ABE_BOTTOM, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::badges;
use crate::config::{AutoHideMode, Config, APPS_ITEM};
use crate::gfx::{self, Font, Surface};
use crate::island_fsm::IslandVisualMode;
use crate::menu::{self, Anchor, Entry};
use crate::shell::{self, eq_ic, AppWindow, Shell};
pub use crate::topbar_layout::TopBarGroupingMode;
use crate::visual_tokens as vt;
use crate::{push, taskbar, tile, Ev};

/// Single running top-level window projected from primary [`Dock`] to [`crate::menubar::MenuBar`].
/// Single UI-thread DTO so `Rc<Pixmap>` avoids atomic refcount overhead or bitmap cloning.
#[derive(Clone)]
#[allow(dead_code)]
pub struct RunningWindowEntry {
    pub hwnd: isize,
    pub pid: u32,
    pub identity: String,
    pub group_key: String,
    pub app_name: String,
    pub title: String,
    pub is_foreground: bool,
    pub is_minimized: bool,
    pub is_pinned: bool,
    pub attention: bool,
    /// Raw BGRA icon (no squircle `tile::make`), rendered in MenuBar Layer 2 outside `text_dark`.
    pub icon: Option<Rc<Pixmap>>,
    pub launch_target: Option<String>,
    pub exe: Option<String>,
}

/// Generation-tagged snapshot of all running top-level windows published by the primary dock.
#[derive(Clone)]
#[allow(dead_code)]
pub struct RunningAppsSnapshot {
    pub generation: u64,
    pub foreground_hwnd: Option<isize>,
    pub mode: TopBarGroupingMode,
    pub windows: Vec<RunningWindowEntry>,
}

struct RawWin {
    hwnd: isize,
    pid: u32,
    identity: String,
    group_key: String,
    app_name: String,
    title: String,
    is_pinned: bool,
    launch_target: Option<String>,
    exe: Option<String>,
    icon_src: String,
}

// macOS: the glass above and below a tile is ~35% of the tile (tiles fill ~88% of their box)
const PAD: f64 = 13.0;
const RADIUS: f64 = 24.0;
const PAD_X: f64 = 8.0;
const CB_APPBAR: u32 = WM_APP + 1;
const TIMER_REFRESH: usize = 1;
const TIMER_DISPLAY: usize = 2;
const TIMER_EDGE: usize = 3;
const TIMER_TOASTS: usize = 4;
const TIMER_BACKDROP: usize = 5;
const TIMER_BACKDROP_RECHECK: usize = 6;
/// slideshows, Spotlight and live wallpapers change the desktop without telling anyone
const TIMER_WALLPAPER: usize = 7;
/// after a wallpaper change: look again while the new one fades in
const TIMER_WALLPAPER_SETTLE: usize = 8;
/// periodic content refresh for windows behind the dock when captured via PrintWindow fallback
const TIMER_BACKDROP_POLL: usize = 9;
/// debounce burst `HSHELL_WINDOWCREATED` / `HSHELL_WINDOWDESTROYED` events (40 ms)
const TIMER_SHELL_DEBOUNCE: usize = 10;
const HSHELL_WINDOWCREATED: usize = 1;
const HSHELL_WINDOWDESTROYED: usize = 2;
/// changes behind the plate (video, a window dragged) repaint at most this often; hover and magnify stay at full rate
const BACKDROP_FPS: f64 = 30.0;
const ABN_POSCHANGED: usize = 1;
const ABN_FULLSCREENAPP: usize = 2;
const HSHELL_FLASH: usize = 0x8006;
const SPI_SETDESKWALLPAPER: usize = 0x14;
const TRASH: &str = "shell:RecycleBinFolder";
const WM_MOUSELEAVE: u32 = 0x02A3;
const ATTENTION_HOP: f64 = 0.5;
const ATTENTION_CYCLE: f64 = 1.1;
const LAUNCH_PERIOD: f64 = 0.62;
/// seconds the pointer rests on an app with several windows before they fan out
const FAN_DWELL: f64 = 0.4;

// ------------------------------------------------------------------ window messages → events
// The window procedure only queues events; the main loop handles them. That keeps re-entrant calls
// (UpdateLayeredWindow, ShowWindow… send messages synchronously) away from the dock's state.

pub enum DockEv {
    Wake,
    Down,
    Up,
    RightUp,
    Refresh,
    /// Debounced `HSHELL_WINDOWCREATED` / `HSHELL_WINDOWDESTROYED` notification (< 50 ms refresh)
    ShellWindowChanged,
    DisplayChanged,
    DisplaySettled,
    Edge,
    Toasts,
    Wallpaper,
    WallpaperCheck,
    WallpaperSettle,
    Flash(isize),
    AppBar(usize, isize),
    /// something behind the plate changed (true: windows moved; false: a window drew)
    Backdrop(bool),
    BackdropTick,
    BackdropReady, // the capture worker finished new strips
    /// look again shortly after windows changed: a window opening is still cloaked during its animation
    BackdropRecheck,
    /// periodic content refresh for PrintWindow-captured windows overlapping the dock
    BackdropPoll,
    /// files are being dragged over the dock (true) or left / were dropped (false)
    DragFiles(bool),
    /// files dropped at screen px (x, y)
    DropFiles(Vec<String>, i32, i32),
    /// a card of the window fan was clicked: bring this window up
    FanPick(isize),
    /// mouse capture was lost (`WM_CAPTURECHANGED` / `WM_CANCELMODE`): release any stuck drag state
    CancelCapture,
}

/// What the dock wants done by the app around it.
pub enum Act {
    Quit,
    Fullscreen,
    /// bring an already-visible (non-minimized) window directly to the foreground on the UI thread
    ActivateWindow(HWND),
    /// minimize these windows (the genie animates `fg` into its icon first)
    Minimize { fg: HWND, wins: Vec<HWND> },
    /// restore these minimized windows (back to front) and bring `front` forward
    Restore { front: HWND, minimized: Vec<HWND> },
    OpenSettings,
    OpenLaunchpad,
    OpenWinX,
}

thread_local! {
    static TRACKING: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static PRIMARY_HWND: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static SHELLHOOK: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn fresh_used(layer: &Option<([u32; 6], Pixmap, i32, i32)>, key: &[u32; 6]) -> bool {
    layer.as_ref().is_some_and(|l| &l.0 == key)
}


fn ev(h: HWND, e: DockEv) {
    push(Ev::Dock(h, e));
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            if TRACKING.get() != h.0 as isize {
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
                TRACKING.set(h.0 as isize);
            }
            ev(h, DockEv::Wake);
        }
        WM_MOUSELEAVE => {
            if TRACKING.get() == h.0 as isize { TRACKING.set(0); }
            ev(h, DockEv::Wake);
        }
        WM_LBUTTONDOWN => ev(h, DockEv::Down),
        WM_LBUTTONUP => ev(h, DockEv::Up),
        WM_RBUTTONUP => ev(h, DockEv::RightUp),
        WM_CAPTURECHANGED | WM_CANCELMODE => ev(h, DockEv::CancelCapture),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER => match w.0 {
            TIMER_REFRESH => ev(h, DockEv::Refresh),
            TIMER_DISPLAY => ev(h, DockEv::DisplaySettled),
            TIMER_EDGE => ev(h, DockEv::Edge),
            TIMER_TOASTS => ev(h, DockEv::Toasts),
            TIMER_WALLPAPER => ev(h, DockEv::WallpaperCheck),
            TIMER_WALLPAPER_SETTLE => ev(h, DockEv::WallpaperSettle),
            TIMER_SHELL_DEBOUNCE => {
                let _ = KillTimer(h, TIMER_SHELL_DEBOUNCE);
                ev(h, DockEv::ShellWindowChanged);
            }
            TIMER_BACKDROP_RECHECK => {
                let _ = KillTimer(h, TIMER_BACKDROP_RECHECK);
                ev(h, DockEv::BackdropRecheck);
            }
            TIMER_BACKDROP => {
                let _ = KillTimer(h, TIMER_BACKDROP);
                ev(h, DockEv::BackdropTick);
            }
            TIMER_BACKDROP_POLL => ev(h, DockEv::BackdropPoll),
            _ => {}
        },
        WM_DISPLAYCHANGE => ev(h, DockEv::DisplayChanged),
        // we size the window ourselves on every frame; don't let Windows apply its suggested rect
        WM_DPICHANGED => {
            ev(h, DockEv::DisplayChanged);
            return LRESULT(0);
        }
        WM_SETTINGCHANGE if w.0 == SPI_SETDESKWALLPAPER => ev(h, DockEv::Wallpaper),
        WM_SYSCOLORCHANGE => ev(h, DockEv::Wallpaper),
        CB_APPBAR => ev(h, DockEv::AppBar(w.0, l.0)),
        crate::backdrop::WM_BACKDROP if w.0 == 2 => ev(h, DockEv::BackdropReady),
        crate::backdrop::WM_BACKDROP => ev(h, DockEv::Backdrop(w.0 == 1)),
        crate::fan::WM_FAN_PICK => ev(h, DockEv::FanPick(w.0 as isize)),
        // the session is ending and we may not get another chance: put the taskbar back now
        WM_ENDSESSION if w.0 != 0 => {
            crate::tray::stop();
            taskbar::restore(false);
            crate::genie::restore_system_animation();
        }
        WM_DESTROY if PRIMARY_HWND.get() == h.0 as isize => PostQuitMessage(0),
        // HSHELL_FLASH: an app flashes its taskbar button (FlashWindowEx) asking for attention. It is
        // HSHELL_REDRAW (6, the title changed) plus the high bit, so compare it whole: masked, every title change
        // of a window in the background bounced its icon (a terminal with a spinner in its title: forever).
        m if m != 0 && m == SHELLHOOK.get() => {
            if w.0 == HSHELL_FLASH {
                ev(h, DockEv::Flash(l.0));
            } else if (w.0 == HSHELL_WINDOWCREATED || w.0 == HSHELL_WINDOWDESTROYED)
                && PRIMARY_HWND.get() == h.0 as isize
            {
                let _ = SetTimer(h, TIMER_SHELL_DEBOUNCE, 40, None);
            }
        }
        _ => {}
    }
    DefWindowProcW(h, msg, w, l)
}

/// Route launches through WinRust de-elevation / Settings routing so child apps never inherit Admin token.
fn launch_target(target: &str) -> bool {
    if target.to_ascii_lowercase().starts_with("ms-settings:") {
        crate::winrust_adapter::open_settings(target);
        return true;
    }
    crate::winrust_adapter::launch_deelevated(target, None)
}

pub fn create_window() -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap();
        let class = w!("MacDockRs");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class, w!("MacDock"), WS_POPUP, 0, 0, 1, 1, HWND::default(), HMENU::default(), hinst, None,
        )
        .unwrap();
        // Scoped UIPI on MacDockRs only: WM_DROPFILES, WM_COPYDATA, WM_COPYGLOBALDATA (0x0049)
        crate::winrust_adapter::apply_scoped_uipi_dock(hwnd);
        hwnd
    }
}

// ------------------------------------------------------------------ dock items

struct Item {
    key: String,
    name: String,
    launch: Option<String>,
    aumid: Option<String>,
    profile_directory: Option<String>,
    exe: Option<String>,
    trash: bool,
    stack: bool,       // the Downloads stack
    batteries: bool,   // the wireless batteries tile (wireless.rs)
    /// width in icon widths: 1 for an icon, more for a dock widget (which does not magnify)
    wide: f64,
    sep_before: bool,  // a divider goes before this item
    icon: Option<Rc<Pixmap>>,
    wins: Vec<AppWindow>,
    // animation state, DIPs
    scale: f64,
    presence: f64,
    leaving: bool,
    x: f64,
    size: f64,
    bounce_t: f64,
    launching: bool,
    launch_started: Instant,
    wins_at_launch: usize,
    attention: bool,
    attention_bounce: bool,
    attention_started: Instant,
    /// the last flash of this app's request; a flash soon after its bounces ended is the same request
    attention_last: Option<Instant>,
    dot: f64,
    /// the running dot is drawn dark: the glass right under it is light
    dot_dark: bool,
    badge: u32,
    badge_text: Option<(u32, Pixmap)>,
    /// App is hidden in the tray (windows hidden via Hide in Tray).
    tray_hidden: bool,
}

impl Item {
    fn new(key: String, name: String, icon: Option<Rc<Pixmap>>, presence: f64) -> Item {
        Item {
            key, name, launch: None, aumid: None, profile_directory: None, exe: None, trash: false, stack: false, batteries: false, wide: 1.0, sep_before: false, icon, wins: Vec::new(),
            scale: 1.0, presence, leaving: false, x: 0.0, size: 0.0, bounce_t: 0.0,
            launching: false, launch_started: Instant::now(), wins_at_launch: 0,
            attention: false, attention_bounce: false, attention_started: Instant::now(), attention_last: None,
            dot: 0.0, dot_dark: false, badge: 0, badge_text: None, tray_hidden: false,
        }
    }

    fn running(&self) -> bool {
        !self.wins.is_empty() || self.tray_hidden
    }

    fn pinned(&self) -> bool {
        self.key.starts_with("pin:")
    }

    fn match_score(&self, w: &AppWindow) -> Option<u8> {
        let same_exe = self.exe.as_deref().zip(w.exe.as_deref())
            .is_some_and(|(a, b)| eq_ic(a, b) || launcher_of(a, b));
        if let Some(profile) = &self.profile_directory {
            if !same_exe { return None; }
            if let Some(actual) = &w.profile_directory {
                return eq_ic(profile, actual).then_some(4);
            }
            // Chromium also uses normalized profile directory names in window AppIDs.
            if let Some((_, suffix)) = w.window_aumid.as_deref().and_then(|s| s.rsplit_once('.')) {
                if eq_ic(&profile.replace(' ', ""), suffix) { return Some(4); }
            }
        }
        if let Some(pin) = &self.aumid {
            if w.window_aumid.as_deref().is_some_and(|id| eq_ic(pin, id)) { return Some(3); }
            if w.window_aumid.is_none() && w.aumid.as_deref().is_some_and(|id| eq_ic(pin, id)) { return Some(2); }
        }
        if self.profile_directory.is_some() && (w.window_aumid.is_some() || w.profile_directory.is_some()) { return None; }
        if same_exe { return Some(1); }
        None
    }

}

/// The Apps icon, drawn: nine coloured squares on a light tile, the way macOS 26 draws it. A full square at
/// 256 px, which `tile::make` shapes and shadows like every other icon.
fn apps_icon() -> Option<Pixmap> {
    let n = 256.0;
    let mut pm = Pixmap::new(256, 256)?;
    let mut bg = Paint::default();
    bg.shader = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(0.0, n),
        vec![GradientStop::new(0.0, Color::from_rgba8(0xFD, 0xFD, 0xFE, 255)), GradientStop::new(1.0, Color::from_rgba8(0xD6, 0xDA, 0xE2, 255))],
        SpreadMode::Pad,
        Transform::identity(),
    )?;
    pm.fill_rect(Rect::from_xywh(0.0, 0.0, n, n)?, &bg, Transform::identity(), None);
    const COLOURS: [(u8, u8, u8); 9] = [
        (0xFF, 0x45, 0x3A), (0xFF, 0x9F, 0x0A), (0xFF, 0xD6, 0x0A),
        (0x30, 0xD1, 0x58), (0x40, 0xC8, 0xE0), (0x0A, 0x84, 0xFF),
        (0x5E, 0x5C, 0xE6), (0xBF, 0x5A, 0xF2), (0xFF, 0x37, 0x5F),
    ];
    let (size, gap) = (50.0, 17.0);
    let start = (n - (3.0 * size + 2.0 * gap)) / 2.0;
    for (k, &(r, g, b)) in COLOURS.iter().enumerate() {
        let (x, y) = (start + (k % 3) as f32 * (size + gap), start + (k / 3) as f32 * (size + gap));
        let Some(path) = gfx::rrect(x, y, size, size, 14.0) else { continue };
        let mut p = Paint::default();
        p.anti_alias = true;
        // a little lighter at the top, like a lit glass chip (pixels are BGRA here, as Windows hands icons over)
        let lift = |c: u8| c.saturating_add(((255 - c) as f32 * 0.22) as u8);
        p.shader = LinearGradient::new(
            Point::from_xy(0.0, y),
            Point::from_xy(0.0, y + size),
            vec![GradientStop::new(0.0, Color::from_rgba8(lift(b), lift(g), lift(r), 255)), GradientStop::new(1.0, Color::from_rgba8(b, g, r, 255))],
            SpreadMode::Pad,
            Transform::identity(),
        )?;
        pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }
    Some(pm)
}

/// Squirrel apps are pinned through …\App\Update.exe while their windows belong to …\App\app-1.2.3\App.exe:
/// the launcher's folder owns everything below it (same rule as DockItem.LauncherOf).
fn best_pinned_match(items: &[Item], w: &AppWindow) -> Option<usize> {
    let (mut high, mut owner) = (0, None);
    for (i, it) in items.iter().enumerate().filter(|(_, it)| it.pinned()) {
        if let Some(score) = it.match_score(w) {
            if score > high { high = score; owner = Some(i); }
            else if score == high { owner = None; }
        }
    }
    owner
}

fn running_identity(w: &AppWindow) -> String {
    if let Some(profile) = &w.profile_directory {
        let app = w.aumid.as_deref().or(w.exe.as_deref()).unwrap_or("unknown");
        return format!("{}#profile:{}", app, profile).to_lowercase();
    }
    w.aumid.clone().or(w.exe.clone()).unwrap_or_else(|| w.pid.to_string()).to_lowercase()
}

fn launcher_of(pinned: &str, running: &str) -> bool {
    let p = std::path::Path::new(pinned);
    let (Some(dir), Some(file)) = (p.parent(), p.file_name()) else { return false };
    let prefix = format!("{}\\", dir.to_string_lossy());
    if running.len() <= prefix.len() || !running.is_char_boundary(prefix.len()) || !eq_ic(&running[..prefix.len()], &prefix) {
        return false;
    }
    let file = file.to_string_lossy();
    let run_file = std::path::Path::new(running).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    eq_ic(&file, "Update.exe") || eq_ic(&file, &run_file)
}

pub fn approach(v: f64, target: f64, k: f64) -> f64 {
    let v = v + (target - v) * k;
    if (target - v).abs() < 0.002 { target } else { v }
}

/// Primary screen size in DIPs and its scale. Read fresh each time: monitors come and go.
pub fn primary_screen() -> (f64, f64, f64) {
    Display::primary().dimensions()
}

fn now_secs(t: Instant, base: Instant) -> f64 {
    t.saturating_duration_since(base).as_secs_f64()
}

// ------------------------------------------------------------------ the dock

pub struct Dock {
    pub hwnd: HWND,
    pub cfg: Config,
    pub display: Display,
    pub config_dirty: bool,
    shell: Shell,
    pub dpi: f64,
    screen_w: f64,
    screen_h: f64,
    fit_b: f64,
    win_w: f64,
    win_h: f64,
    items: Vec<Item>,
    icons: HashMap<String, (String, Option<Rc<Pixmap>>)>, // name + icon per item key, kept across app restarts
    surface: Option<Surface>,
    drawn: Vec<u64>, // everything the last rendered frame depended on; same again = skip the frame
    frost: Option<Pixmap>,
    glass: Option<Pixmap>, // the wallpaper at half the screen's pixels, lightly blurred: what Liquid Glass shows
    system_dark: bool,
    wall_settle: u8, // looks left while a new wallpaper fades in
    wall_sig: (u64, u8), // gfx::wallpaper_sig at the last desktop render, and quiet checks since then
    backdrop: Option<crate::backdrop::Backdrop>, // live captures of the windows behind the plate
    backdrop_gen: u64,
    bd_due: (bool, bool), // backdrop events waiting for the next allowed repaint: (frames, layout)
    bd_last: f64,
    bd_timer: bool,
    bd_poll_on: bool,
    wall_strip: Option<(windows::Win32::Foundation::RECT, usize, Pixmap)>, // the wallpaper under the plate, scaled once
    over: Option<Pixmap>, // icons, rim, labels: everything drawn over the glass
    glass_layer: Option<([u32; 6], Pixmap, i32, i32)>, // the finished glass, kept while the plate and what is behind stay put
    behind: Option<(windows::Win32::Foundation::RECT, u64, usize, Pixmap)>, // the composed backdrop, kept while nothing behind changes
    label: Option<(String, Pixmap)>,
    label_alpha: f64,
    menu_up: bool, // a dock menu is open: no hover label over it
    drag_files: bool, // files are dragged over the dock: publish drop zones
    label_at: (f64, f64, f64, f64),
    hovered: Option<usize>,
    plate_left: f64,
    plate_w: f64,
    seps: Vec<f64>,
    clock: Instant,
    last_t: f64,
    pub awake: bool,
    hidden: bool, // game mode: a fullscreen app is in front
    /// True while the user temporarily summoned the Dock over a fullscreen app (bottom edge or Win key).
    fullscreen_revealed: bool,
    /// True while a dock-anchored flyout (Apps / Win+X / Spotlight) is open so the Dock stays visible.
    flyout_open: bool,
    sig: String,
    refreshes: u32,
    appbar: bool,
    reserved: Option<windows::Win32::Foundation::RECT>,
    // auto-hide
    hide: f64,
    peek_until: Instant,
    last_near: Instant,
    edge_poll_fast: bool,
    /// Mean desktop wallpaper RGB behind the bottom dock strip (`ADV-05` fallback 42% luminance).
    wall_dock_rgb: Option<[u8; 3]>,
    // press / drag
    pressed: Option<String>,
    press_pt: (f64, f64),
    dragging: bool,
    drag_out: bool,
    drag_x: f64,
    // the last foreground window that isn't ours
    pub last_app: HWND,
    // badges
    seen: Option<badges::Seen>,
    /// icon size / magnification / tiles changed while a slider was dragged: cut the icons again on release
    look_pending: bool,
    toasts: Vec<(String, i64)>,
    toast_job: Option<Arc<Mutex<Option<Vec<(String, i64)>>>>>,
    /// the item the pointer rests on, since when, and whether its window fan was opened this time
    fan_hover: Option<(String, Instant, bool)>,
    /// raw (non-squircle) icon + friendly-name cache for the primary top-bar running-apps strip
    raw_icons: HashMap<String, Option<Rc<Pixmap>>>,
    raw_icon_neg: vt::NegativeIconCache,
    started_at: Instant,
    raw_names: HashMap<String, String>,
    /// first-seen stable window ordering `(hwnd, group_key)` with new siblings grouped adjacent
    window_order: Vec<(isize, String)>,
    attention_hwnds: HashSet<isize>,
    snapshot_gen: u64,
    snapshot_hash: u64,
    last_snapshot: Option<RunningAppsSnapshot>,
    pending_snapshot: Option<RunningAppsSnapshot>,
    /// the device list generation and icon px the batteries tile was last drawn for
    batt_drawn: (u64, u32),
    /// The Trash and Downloads tiles as the shell worker last resolved them (see shell_tiles), and its generation.
    tiles_seen: u64,
    dl_dir: Option<String>,
    dl_icon: Option<Rc<Pixmap>>,
    trash_icon: Option<Rc<Pixmap>>,
}

impl Dock {
    fn b(&self) -> f64 {
        self.cfg.icon_size.min(self.fit_b)
    }
    /// Distance from the plate to the bottom of the screen (Settings: Distance from the screen edge). The window,
    /// the AppBar strip and everything drawn on the plate are placed from it, so they all move together.
    fn bottom_gap(&self) -> f64 {
        self.cfg.dock_gap
    }
    fn gap(&self) -> f64 {
        (self.b() * (crate::visual_tokens::DOCK_ICON_SPACING_DIP as f64 / crate::visual_tokens::DOCK_ICON_SIZE_DEFAULT_DIP as f64)).round().max(2.0)
    }
    fn plate_h(&self) -> f64 {
        self.b() + PAD * 2.0
    }
    fn win_x(&self) -> f64 {
        self.display.rect.left as f64 / self.dpi + (self.screen_w - self.win_w) / 2.0
    }
    fn win_y(&self) -> f64 {
        self.reserved.unwrap_or(self.display.rect).bottom as f64 / self.dpi - self.win_h
    }
    fn icon_px(&self) -> u32 {
        (self.cfg.icon_size * self.cfg.magnify * self.dpi).ceil() as u32
    }

    pub fn new(hwnd: HWND, mut cfg: Config, display: Display) -> Dock {
        if display.primary { PRIMARY_HWND.set(hwnd.0 as isize); crate::tray_apps::set_primary_dock(hwnd); }
        let win10_fallback = crate::winrust_adapter::is_win10_fallback();
        if win10_fallback {
            cfg.live_glass = false;
        }
        let backdrop = if !cfg.live_glass { None } else { crate::backdrop::Backdrop::new(hwnd, display.primary) };
        let (screen_w, screen_h, dpi) = display.dimensions();
        let now = Instant::now();
        Dock {
            hwnd, cfg, display, config_dirty: false, shell: Shell::default(), dpi, screen_w, screen_h, fit_b: f64::MAX,
            win_w: 1.0, win_h: 1.0, items: Vec::new(), icons: HashMap::new(), surface: None, drawn: Vec::new(), frost: None, glass: None, system_dark: crate::sysctl::system_dark(), wall_settle: 0, wall_sig: (0, 0), backdrop, backdrop_gen: 0, bd_due: (false, false), bd_last: 0.0, bd_timer: false, bd_poll_on: false, behind: None, glass_layer: None, over: None, wall_strip: None,
            label: None, label_alpha: 0.0, menu_up: false, drag_files: false, label_at: (0.0, 0.0, 0.0, 0.0), hovered: None, plate_left: 0.0,
            plate_w: 0.0, seps: Vec::new(), clock: now, last_t: 0.0, awake: false, hidden: false,
            fullscreen_revealed: false, flyout_open: false,
            sig: String::new(), refreshes: 0, appbar: false, reserved: None,
            hide: 0.0, peek_until: now, last_near: now, edge_poll_fast: false, wall_dock_rgb: None,
            pressed: None, press_pt: (0.0, 0.0), dragging: false, drag_out: false, drag_x: 0.0,
            last_app: unsafe { GetForegroundWindow() },
            seen: None, toasts: Vec::new(), toast_job: None, look_pending: false, fan_hover: None,
            raw_icons: HashMap::new(), raw_icon_neg: vt::NegativeIconCache::new(), started_at: now, raw_names: HashMap::new(), window_order: Vec::new(), attention_hwnds: HashSet::new(),
            snapshot_gen: 0, snapshot_hash: 0, last_snapshot: None, pending_snapshot: None,
            batt_drawn: (u64::MAX, 0), tiles_seen: 0, dl_dir: None, dl_icon: None, trash_icon: None,
        }
    }

    pub fn start(&mut self) {
        self.load_frost();
        if self.cfg.badges {
            self.seen = Some(badges::Seen::load());
        }
        self.refresh(true);
        let auto_mode = self.cfg.effective_auto_hide_mode();
        unsafe {
            SetTimer(self.hwnd, TIMER_REFRESH, 700, None);
            SetTimer(self.hwnd, TIMER_WALLPAPER, 5_000, None);
            if auto_mode.is_enabled() {
                SetTimer(self.hwnd, TIMER_EDGE, vt::DOCK_EDGE_POLL_IDLE_MS, None);
                self.edge_poll_fast = false;
            }
            if self.cfg.badges {
                SetTimer(self.hwnd, TIMER_TOASTS, 3000, None);
            }
            let m = RegisterWindowMessageW(w!("SHELLHOOK"));
            SHELLHOOK.set(m);
            let _ = RegisterShellHookWindow(self.hwnd);
        }
        self.wake();
        self.frame();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        // Reset near timestamp & enforce topmost AFTER ShowWindow so cold-start time never eats hide delay (ADR-003).
        self.last_near = Instant::now();
        self.reassert_topmost();
        if auto_mode.is_enabled() {
            self.peek(vt::DOCK_STARTUP_PEEK_GRACE_MS as f64 / 1000.0);
        } else {
            self.reserve();
        }
        self.log_dock_start(auto_mode);
    }

    fn reassert_topmost(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            );
        }
    }

    fn reassert_topmost_sync(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    fn log_dock_start(&self, auto_mode: AutoHideMode) {
        let line = format!(
            "dock_start primary={} auto_hide={} auto_hide_mode={} hide_delay_ms={:.0} reserved={:?} items_len={} dpi={:.2} frost={} live_glass={} backdrop_engine={} win10_fallback={}\n",
            self.display.primary,
            auto_mode.is_enabled(),
            auto_mode.as_str(),
            self.cfg.hide_delay_ms,
            self.reserved.map(|r| (r.left, r.top, r.right, r.bottom)),
            self.items.len(),
            self.dpi,
            self.frost.is_some(),
            self.cfg.live_glass,
            self.backdrop.as_ref().map_or("none", |b| b.engine_name()),
            crate::backdrop::is_fallback_active(),
        );
        let dir = crate::config::dir();
        let _ = std::fs::create_dir_all(&dir);
        let log_path = format!("{dir}\\dock.log");
        let append = std::fs::metadata(&log_path).map(|m| m.len() < 262_144).unwrap_or(true);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).write(true).append(append).truncate(!append).open(&log_path) {
            use std::io::Write;
            let _ = f.write_all(line.as_bytes());
        }
    }

    pub fn shutdown(&mut self) {
        self.unreserve();
        unsafe {
            let _ = DeregisterShellHookWindow(self.hwnd);
        }
    }

    pub fn wake(&mut self) {
        if !self.awake {
            self.awake = true;
            self.last_t = self.clock.elapsed().as_secs_f64();
        }
    }

    // -------------------------------------------------------------- AppBar

    fn appbar_data(&self) -> APPBARDATA {
        APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: self.hwnd,
            uCallbackMessage: CB_APPBAR,
            uEdge: ABE_BOTTOM,
            ..Default::default()
        }
    }

    /// Reserve the strip at the bottom so maximized windows stop above the dock.
    fn reserve(&mut self) {
        let t = ((self.plate_h() + self.bottom_gap() * 2.0) * self.dpi).round() as i32;
        let mut d = self.appbar_data();
        unsafe {
            if !self.appbar {
                if crate::taskbar::appbar_message(ABM_NEW, &mut d) == 0 {
                    return;
                }
                self.appbar = true;
            }
            d.rc = self.display.bottom_strip(t);
            crate::taskbar::appbar_message(ABM_QUERYPOS, &mut d);
            d.rc.top = d.rc.bottom - t;
            let requested = d.rc;
            if self.reserved != Some(requested) && crate::taskbar::appbar_message(ABM_SETPOS, &mut d) != 0 {
                // Validate ABM_SETPOS output rect stays non-empty and inside this monitor (ADR-003).
                let mon = self.display.rect;
                let valid_rc = d.rc.bottom > d.rc.top
                    && d.rc.right > d.rc.left
                    && d.rc.left >= mon.left
                    && d.rc.right <= mon.right
                    && d.rc.top >= mon.top
                    && d.rc.bottom <= mon.bottom;
                self.reserved = Some(if valid_rc { d.rc } else { requested });
                self.wake();
            }
        }
    }

    /// Explorer owns AppBar registrations; a new shell starts with an empty list.
    pub fn shell_restarted(&mut self) {
        self.appbar = false;
        self.reserved = None;
        if !self.cfg.effective_auto_hide_mode().is_enabled() {
            self.reserve();
        }
    }

    pub fn ensure_reservation(&mut self) {
        if self.reserved.is_none() && !self.cfg.effective_auto_hide_mode().is_enabled() {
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
            self.reserved = None;
        }
    }

    // -------------------------------------------------------------- auto-hide

    pub fn auto_hide(&self) -> bool {
        self.cfg.auto_hide
    }

    /// Physical height (px) reserved at the bottom edge of this dock's monitor (`0` when auto-hide is on).
    pub fn reserved_strip_px(&self) -> i32 {
        if self.cfg.effective_auto_hide_mode().is_enabled() {
            0
        } else {
            ((self.plate_h() + self.bottom_gap() * 2.0) * self.dpi).round() as i32
        }
    }

    pub fn is_fullscreen_hidden(&self) -> bool {
        self.hidden
    }

    /// True when the Dock window is actually hidden off-screen (`SW_HIDE`) because a fullscreen app
    /// is active and the user has not summoned the Dock over it.
    fn is_actively_hidden(&self) -> bool {
        self.hidden && !self.fullscreen_revealed
    }

    /// Keeps the Dock visible while a dock-aligned flyout (`Apps`, `Win + X`, `Spotlight`) is open,
    /// then allows it to auto-hide cleanly once closed (especially over fullscreen apps).
    pub fn set_flyout_open(&mut self, open: bool) {
        if self.flyout_open == open {
            return;
        }
        self.flyout_open = open;
        if !open && (self.hidden || self.cfg.effective_auto_hide_mode().is_enabled()) {
            self.last_near = Instant::now();
            self.wake();
        }
    }

    /// Resting screen rectangle `(plate_rect_px, monitor_rect_px, dpi)` of the Dock plate (ignoring transient hover magnification / auto-hide slide).
    pub fn resting_plate_rect_px(&self) -> (windows::Win32::Foundation::RECT, windows::Win32::Foundation::RECT, f64) {
        let rest_w = self.width(|_| 1.0) + PAD_X * 2.0;
        let plate_left_dip = self.win_x() + (self.win_w - rest_w) / 2.0;
        let plate_top_dip = self.win_y() + (self.win_h - self.bottom_gap() - self.plate_h());
        let plate_rect = windows::Win32::Foundation::RECT {
            left: (plate_left_dip * self.dpi).round() as i32,
            top: (plate_top_dip * self.dpi).round() as i32,
            right: ((plate_left_dip + rest_w) * self.dpi).round() as i32,
            bottom: ((plate_top_dip + self.plate_h()) * self.dpi).round() as i32,
        };
        (plate_rect, self.display.rect, self.dpi)
    }

    /// Change a setting owned by another part of the app (the menu bar) through the dock's config, so the
    /// dock's next save doesn't write the old value back.
    pub fn update_config(&mut self, f: impl FnOnce(&mut Config)) -> &Config {
        f(&mut self.cfg);
        self.persist();
        &self.cfg
    }

    fn persist(&mut self) {
        self.cfg.save();
        self.config_dirty = true;
    }

    pub fn mirror_config(&mut self, cfg: &Config, relayout: bool) {
        let old = std::mem::replace(&mut self.cfg, cfg.clone());
        self.settings_changed(&old, relayout);
        if old.pinned != cfg.pinned || old.recent != cfg.recent || old.icon_overrides != cfg.icon_overrides {
            self.refresh(false);
            for i in 0..self.items.len() {
                let key = &self.items[i].key;
                if old.icon_overrides.get(key) != cfg.icon_overrides.get(key) { self.reload_icon(i); }
            }
        }
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// The Settings panel changed the config (already saved): redo what depends on what changed. `relayout`
    /// is false while a size slider is still being dragged (icons are cut again once it is let go).
    pub fn settings_changed(&mut self, old: &Config, relayout: bool) {
        if crate::winrust_adapter::is_win10_fallback() {
            self.cfg.live_glass = false;
        }
        if old.live_glass != self.cfg.live_glass {
            // off: stop every capture and fall back to the wallpaper glass; on: create/resume backdrop
            if let Some(b) = self.backdrop.as_mut() {
                b.clear();
            }
            if self.cfg.live_glass && self.backdrop.is_none() {
                self.backdrop = crate::backdrop::Backdrop::new(self.hwnd, self.display.primary);
            }
            self.sync_backdrop_poll_timer();
            self.behind = None;
            self.glass_layer = None;
            self.backdrop_gen += 1;
            self.drawn.clear();
            self.wake();
        }
        if (&old.dock_tint, &old.dock_tint_color, old.dock_tint_strength, old.light_mode)
            != (&self.cfg.dock_tint, &self.cfg.dock_tint_color, self.cfg.dock_tint_strength, self.cfg.light_mode)
        {
            self.drawn.clear();
            self.wake();
        }
        if old.effective_auto_hide_mode() != self.cfg.effective_auto_hide_mode() {
            let mode = self.cfg.effective_auto_hide_mode();
            self.apply_auto_hide_mode(mode);
        }
        if old.interface_font != self.cfg.interface_font || old.language != self.cfg.language {
            self.label = None;
            for item in &mut self.items { item.badge_text = None; }
        }
        if old.badges != self.cfg.badges {
            unsafe {
                if self.cfg.badges {
                    self.seen = Some(badges::Seen::load());
                    SetTimer(self.hwnd, TIMER_TOASTS, 3000, None);
                } else {
                    let _ = KillTimer(self.hwnd, TIMER_TOASTS);
                    self.seen = None;
                    for it in &mut self.items {
                        it.badge = 0;
                        it.badge_text = None;
                    }
                }
            }
            self.update_badges();
        }
        if old.show_recents != self.cfg.show_recents
            || old.downloads_stack != self.cfg.downloads_stack
            || old.dock_batteries != self.cfg.dock_batteries
            || old.menu_bar != self.cfg.menu_bar
        {
            self.refresh(false);
        }
        // the gap moves the window and the AppBar strip, so it is laid out again like a size change
        let look = old.icon_size != self.cfg.icon_size || old.magnify != self.cfg.magnify || old.icon_tiles != self.cfg.icon_tiles || old.dock_gap != self.cfg.dock_gap;
        if relayout && (look || self.look_pending) {
            self.look_pending = false;
            self.apply_display();
        } else if look {
            self.look_pending = true;
        }
        self.drawn.clear();
        self.wake();
    }

    pub fn set_auto_hide(&mut self, on: bool) {
        let mode = AutoHideMode::from_legacy_bool(on);
        self.set_auto_hide_mode(mode);
    }

    pub fn set_auto_hide_mode(&mut self, mode: AutoHideMode) {
        self.cfg.set_auto_hide_mode(mode);
        self.persist();
        self.apply_auto_hide_mode(mode);
    }

    fn apply_auto_hide_mode(&mut self, mode: AutoHideMode) {
        unsafe {
            if mode.is_enabled() {
                self.unreserve();
                SetTimer(self.hwnd, TIMER_EDGE, vt::DOCK_EDGE_POLL_IDLE_MS, None);
                self.edge_poll_fast = false;
                self.last_near = Instant::now();
                self.peek(vt::DOCK_STARTUP_PEEK_GRACE_MS as f64 / 1000.0);
            } else {
                self.reserve();
                if !self.hidden {
                    let _ = KillTimer(self.hwnd, TIMER_EDGE);
                    self.edge_poll_fast = false;
                }
            }
        }
        self.wake();
    }

    /// True when the active foreground window (on this monitor, excluding our own UI & desktop shell)
    /// overlaps the resting bottom dock strip (`AutoHideMode::Smart`, `ADR-003`).
    fn foreground_occludes_dock(&self) -> bool {
        unsafe {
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
            if ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"].contains(&cls.as_str()) {
                return false;
            }
            let mut wr = RECT::default();
            let got_dwm = DwmGetWindowAttribute(
                fg,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut wr as *mut _ as *mut _,
                std::mem::size_of::<RECT>() as u32,
            )
            .is_ok();
            if !got_dwm && GetWindowRect(fg, &mut wr).is_err() {
                return false;
            }
            if wr.right <= wr.left || wr.bottom <= wr.top {
                return false;
            }
            let strip_h = ((self.plate_h() + self.bottom_gap() * 2.0) * self.dpi).round().max(1.0) as i32;
            let strip = self.display.bottom_strip(strip_h);
            wr.right > strip.left && wr.left < strip.right && wr.bottom > strip.top && wr.top < strip.bottom
        }
    }

    /// The pointer is on the bottom edge of this screen (where the hidden dock waits).
    fn at_bottom_edge(&self) -> bool {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        self.display.at_bottom(p)
    }

    /// Show the dock for a moment even when hidden: a genie aiming at it, an app asking for attention,
    /// or the user pressing Win / moving to the bottom edge over a fullscreen app.
    pub fn peek(&mut self, seconds: f64) {
        if self.hidden {
            self.reveal_fullscreen(seconds);
            return;
        }
        if !self.cfg.effective_auto_hide_mode().is_enabled() {
            return;
        }
        let until = Instant::now() + Duration::from_secs_f64(seconds);
        if until > self.peek_until {
            self.peek_until = until;
        }
        self.wake();
    }

    /// Temporarily reveals the Dock over an active fullscreen app (triggered by moving/dragging the
    /// cursor to the bottom screen edge or pressing the Windows key).
    pub fn reveal_fullscreen(&mut self, seconds: f64) {
        if !self.hidden {
            if seconds > 0.0 {
                self.peek(seconds);
            }
            return;
        }
        let now = Instant::now();
        let was_hidden = !self.fullscreen_revealed;
        self.fullscreen_revealed = true;
        self.last_near = now;
        if seconds > 0.0 {
            let until = now + Duration::from_secs_f64(seconds);
            if until > self.peek_until {
                self.peek_until = until;
            }
        }
        if was_hidden {
            self.hide = 1.0;
            self.drawn.clear();
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            self.reassert_topmost_sync();
            self.sync_backdrop_poll_timer();
            self.refresh(false);
        } else {
            self.reassert_topmost_sync();
        }
        self.wake();
    }

    fn slide(&self) -> f64 {
        self.hide * (self.plate_h() + self.bottom_gap() + 3.0)
    }

    // -------------------------------------------------------------- display changes

    pub fn apply_display(&mut self) {
        self.drawn.clear();
        (self.screen_w, self.screen_h, self.dpi) = self.display.dimensions();
        self.fit_b = f64::MAX;
        self.fit_icons();
        if !self.cfg.effective_auto_hide_mode().is_enabled() {
            self.reserve();
        }
        self.fit_window();
        self.reassert_topmost();
        self.load_frost();
        // icons were cut for the old scale
        self.icons.clear();
        self.raw_icons.clear();
        self.raw_icon_neg = vt::NegativeIconCache::new();
        let px = self.icon_px();
        for i in 0..self.items.len() {
            let it = &self.items[i];
            // Trash and Downloads keep their old icons until the shell worker sends ones at the new size
            let icon = if it.trash || it.stack {
                it.icon.clone()
            } else if it.batteries {
                let (devs, gen) = crate::wireless::devices();
                self.batt_drawn = (gen, px);
                crate::wireless::card(px, &devs).map(Rc::new)
            } else {
                it.launch.clone().and_then(|src| self.app_icon(&it.key, &src, it.exe.clone().as_deref()))
            };
            self.items[i].icon = icon;
            self.items[i].badge_text = None;
        }
        self.label = None;
        self.wake();
    }

    /// Read the desktop again, cheaply, and rebuild the glass only if it changed.
    fn reload_frost_if_changed(&mut self) -> bool {
        // Checked every 5 s. Rendering the desktop to compare costs ~40 ms per dock, so do it only when the
        // wallpaper's fingerprint moved, and every 12th check anyway (1 min) for a live wallpaper app drawing on
        // the desktop, which changes no fingerprint (#13: the glass kept an old picture for minutes).
        let sig = gfx::wallpaper_sig();
        if sig == self.wall_sig.0 && self.wall_sig.1 < 12 {
            self.wall_sig.1 += 1;
            return false;
        }
        // just moved: look once more next time too, in case this render caught the new picture mid fade
        self.wall_sig = (sig, if sig == self.wall_sig.0 { 0 } else { 12 });
        let fh = (240.0 * self.screen_h / self.screen_w).round().max(1.0) as u32;
        let now = gfx::wallpaper_on(Some(self.display.rect), 240, fh);
        let changed = now.as_ref().map(|p| p.data()) != self.frost.as_ref().map(|p| p.data());
        if changed {
            self.load_frost();
        }
        changed
    }

    fn load_frost(&mut self) {
        // 240 px wide: light enough blur that the wallpaper still reads through the glass, as on macOS
        let fh = (240.0 * self.screen_h / self.screen_w).round().max(1.0) as u32;
        self.frost = gfx::wallpaper_on(Some(self.display.rect), 240, fh);
        self.wall_dock_rgb = self.frost.as_ref().and_then(|fr| {
            let strip_frac = ((self.plate_h() + self.bottom_gap() * 2.0) / self.screen_h.max(1.0)).clamp(0.05, 0.4);
            let y0 = ((1.0 - strip_frac) * fh as f64).floor().clamp(0.0, (fh.saturating_sub(1)) as f64) as usize;
            vt::sample_bgra_zone_mean_rgb(fr.data(), 240, fh as usize, 0, 240, y0, fh as usize)
        });
        let gw = (self.screen_w * self.dpi / 2.0).round().max(1.0) as u32;
        let gh = (self.screen_h * self.dpi / 2.0).round().max(1.0) as u32;
        self.glass = gfx::wallpaper_on(Some(self.display.rect), gw, gh).map(|mut p| {
            gfx::blur(&mut p, 1.0);
            p
        });
        self.wall_strip = None;
        self.behind = None;
        self.glass_layer = None;
        self.backdrop_gen += 1;
        self.drawn.clear();
        self.wake();
    }

    pub fn set_fullscreen_hidden(&mut self, on: bool) {
        if self.hidden == on { return; }
        self.hidden = on;
        self.fullscreen_revealed = false;
        self.sync_backdrop_poll_timer();
        self.drawn.clear();
        unsafe {
            let _ = ShowWindow(self.hwnd, if on { SW_HIDE } else { SW_SHOWNOACTIVATE });
            // Keep edge polling active during fullscreen so moving/dragging cursor to the bottom edge
            // can always summon the Dock, even when Auto-Hide is Off.
            if on {
                SetTimer(self.hwnd, TIMER_EDGE, vt::DOCK_EDGE_POLL_IDLE_MS, None);
                self.edge_poll_fast = false;
                SetTimer(self.hwnd, TIMER_REFRESH, 1500, None);
            } else {
                if !self.cfg.effective_auto_hide_mode().is_enabled() {
                    let _ = KillTimer(self.hwnd, TIMER_EDGE);
                    self.edge_poll_fast = false;
                }
                SetTimer(self.hwnd, TIMER_REFRESH, 700, None);
            }
        }
        if on {
            self.hide = 1.0;
            self.awake = false;
            self.surface = None; // its pixels are big; it comes back on the next frame
        } else {
            self.reassert_topmost();
            self.wake();
        }
    }

    // -------------------------------------------------------------- items

    /// The shell icon for an item, put on a squircle tile when tiles are on (fetched big, tiled at draw size).
    fn app_icon(&self, key: &str, spec: &str, exe: Option<&str>) -> Option<Rc<Pixmap>> {
        // A display change reloads every icon of every dock on the UI thread, and a slow shell lookup or PNG
        // decode there made the dock stop answering (hang.log, 4 Dec 2026). Same inputs, same pixels: reuse them.
        thread_local! {
            static DONE: std::cell::RefCell<HashMap<(String, Option<String>, Option<String>, u32, bool), Rc<Pixmap>>> =
                std::cell::RefCell::new(HashMap::new());
        }
        let over = self.cfg.icon_overrides.get(key).and_then(|v| v.as_str()).map(String::from);
        let ck = (spec.to_lowercase(), exe.map(str::to_lowercase), over, self.icon_px(), self.cfg.icon_tiles);
        if let Some(pm) = DONE.with(|d| d.borrow().get(&ck).cloned()) {
            return Some(pm);
        }
        let pm = self.app_icon_uncached(key, spec, exe)?;
        DONE.with(|d| {
            let mut d = d.borrow_mut();
            if d.len() >= 400 {
                d.clear();
            }
            d.insert(ck, pm.clone());
        });
        Some(pm)
    }

    fn app_icon_uncached(&self, key: &str, spec: &str, exe: Option<&str>) -> Option<Rc<Pixmap>> {
        let px = self.icon_px();
        if spec == APPS_ITEM && !self.cfg.icon_overrides.contains_key(key) {
            return apps_icon().and_then(|raw| tile::make(&raw, px)).map(Rc::new);
        }
        // a picked icon is drawn as it is (already shaped, e.g. a macOS-style PNG), only trimmed and fitted
        if let Some(path) = self.cfg.icon_overrides.get(key).and_then(|v| v.as_str()) {
            let lower = path.to_lowercase();
            let raw = if lower.ends_with(".exe") || lower.ends_with(".dll") || lower.ends_with(".lnk") {
                shell::icon(path, 256)
            } else {
                gfx::image_file(path, 256)
            };
            if let Some(t) = raw.and_then(|r| tile::fit(&r, px)) {
                return Some(Rc::new(t));
            }
        }
        let ask = if self.cfg.icon_tiles { 256 } else { px };
        let raw = shell::icon(spec, ask).or_else(|| exe.and_then(|e| shell::icon(e, ask)))?;
        if self.cfg.icon_tiles {
            if let Some(t) = tile::make(&raw, px) {
                return Some(Rc::new(t));
            }
        }
        Some(Rc::new(raw))
    }

    fn raw_app_icon(&mut self, key: &str, spec: &str, exe: Option<&str>) -> Option<Rc<Pixmap>> {
        if let Some(Some(cached)) = self.raw_icons.get(key) {
            return Some(cached.clone());
        }
        let now_ms = self.started_at.elapsed().as_millis() as u64;
        if self.raw_icon_neg.should_skip(key, now_ms) {
            return None;
        }
        let ask = (crate::topbar_layout::APP_ICON * self.dpi * 2.0).ceil().clamp(32.0, 96.0) as u32;
        let fetched = if let Some(path) = self.cfg.icon_overrides.get(key).and_then(|v| v.as_str()) {
            let lower = path.to_lowercase();
            if lower.ends_with(".exe") || lower.ends_with(".dll") || lower.ends_with(".lnk") {
                shell::icon(path, ask)
            } else {
                gfx::image_file(path, ask)
            }
        } else {
            let first = if spec.is_empty() { None } else { shell::icon(spec, ask) };
            first.or_else(|| exe.and_then(|e| shell::icon(e, ask)))
        }
        // Reject fully transparent all-alpha-0 pixmaps so transient UWP/shell icons retry cleanly (ADR-003).
        .filter(|pm| !vt::pixmap_is_all_alpha_zero(pm))
        .map(Rc::new);
        if let Some(ref ic) = fetched {
            self.raw_icon_neg.clear(key);
            if self.raw_icons.len() >= 400 {
                self.raw_icons.clear();
            }
            self.raw_icons.insert(key.to_string(), Some(ic.clone()));
        } else {
            self.raw_icon_neg.record_failure(key.to_string(), now_ms);
        }
        fetched
    }

    fn update_window_order(&mut self, live: &[(isize, String)]) {
        self.window_order.retain_mut(|(h, gk)| {
            if let Some((_, next_gk)) = live.iter().find(|(lh, _)| lh == h) {
                if gk != next_gk {
                    *gk = next_gk.clone();
                }
                true
            } else {
                false
            }
        });
        for (h, gk) in live {
            if self.window_order.iter().any(|(eh, _)| eh == h) {
                continue;
            }
            if let Some(last_sib) = self.window_order.iter().rposition(|(_, egk)| egk == gk) {
                self.window_order.insert(last_sib + 1, (*h, gk.clone()));
            } else {
                self.window_order.push((*h, gk.clone()));
            }
        }
    }

    fn effective_foreground_hwnd(&self) -> Option<isize> {
        let mut fg = unsafe { GetForegroundWindow() };
        if fg.0.is_null() || shell::window_pid(fg) == std::process::id() {
            fg = self.last_app;
        }
        if fg.0.is_null() || unsafe { IsIconic(fg).as_bool() } {
            None
        } else {
            Some(fg.0 as isize)
        }
    }

    fn commit_running_snapshot(&mut self, mut snap: RunningAppsSnapshot) {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (snap.mode as u8).hash(&mut hasher);
        snap.foreground_hwnd.hash(&mut hasher);
        snap.windows.len().hash(&mut hasher);
        for w in &snap.windows {
            w.hwnd.hash(&mut hasher);
            w.is_minimized.hash(&mut hasher);
            w.is_foreground.hash(&mut hasher);
            w.attention.hash(&mut hasher);
            w.is_pinned.hash(&mut hasher);
            w.title.hash(&mut hasher);
            w.app_name.hash(&mut hasher);
            w.group_key.hash(&mut hasher);
            w.icon.as_ref().map_or(0usize, |rc| Rc::as_ptr(rc) as usize).hash(&mut hasher);
        }
        let h = hasher.finish();
        if h == self.snapshot_hash && self.last_snapshot.is_some() {
            return;
        }
        self.snapshot_hash = h;
        self.snapshot_gen = self.snapshot_gen.wrapping_add(1);
        snap.generation = self.snapshot_gen;
        self.last_snapshot = Some(snap.clone());
        self.pending_snapshot = Some(snap);
    }

    fn rebuild_running_snapshot(&mut self, raw_wins: Vec<RawWin>) {
        let live: Vec<(isize, String)> = raw_wins.iter().map(|w| (w.hwnd, w.group_key.clone())).collect();
        self.update_window_order(&live);
        let fg = self.effective_foreground_hwnd();
        self.attention_hwnds.retain(|h| live.iter().any(|(lh, _)| lh == h) && fg != Some(*h));

        let mut by_hwnd: HashMap<isize, RawWin> = raw_wins.into_iter().map(|w| (w.hwnd, w)).collect();
        let order: Vec<isize> = self.window_order.iter().map(|(h, _)| *h).collect();
        let mut windows = Vec::with_capacity(order.len());
        for hv in order {
            let Some(rw) = by_hwnd.remove(&hv) else { continue };
            let is_minimized = unsafe { IsIconic(HWND(hv as *mut _)).as_bool() };
            let is_foreground = fg == Some(hv) && !is_minimized;
            let attention = self.attention_hwnds.contains(&hv);
            let icon = self.raw_app_icon(&rw.group_key, &rw.icon_src, rw.exe.as_deref());
            windows.push(RunningWindowEntry {
                hwnd: rw.hwnd,
                pid: rw.pid,
                identity: rw.identity,
                group_key: rw.group_key,
                app_name: rw.app_name,
                title: rw.title,
                is_foreground,
                is_minimized,
                is_pinned: rw.is_pinned,
                attention,
                icon,
                launch_target: rw.launch_target,
                exe: rw.exe,
            });
        }
        self.commit_running_snapshot(RunningAppsSnapshot {
            generation: 0,
            foreground_hwnd: fg,
            mode: TopBarGroupingMode::PerWindow,
            windows,
        });
    }

    /// Take the latest changed running-apps snapshot (primary dock only).
    pub fn take_running_snapshot(&mut self) -> Option<RunningAppsSnapshot> {
        self.pending_snapshot.take()
    }

    /// Trigger an immediate refresh (e.g. when leaving fullscreen).
    pub fn refresh_now(&mut self) {
        self.refresh(false);
    }

    /// Optimistically mark `h` minimized in the cached top-bar snapshot for instant opacity/dot update.
    /// If `h` is not yet tracked in `last_snapshot`, immediately refreshes so newly opened windows
    /// minimized before the 700 ms poll still receive an instant top-bar slot (`ADR-003`).
    pub fn mark_minimized_hint(&mut self, h: HWND) {
        if !self.display.primary || h.0.is_null() {
            return;
        }
        let hv = h.0 as isize;
        let present = self.last_snapshot.as_ref().is_some_and(|s| s.windows.iter().any(|w| w.hwnd == hv));
        if !present {
            self.refresh(false);
        }
        let Some(mut snap) = self.last_snapshot.clone() else { return };
        let mut touched = false;
        for w in &mut snap.windows {
            if w.hwnd == hv && (!w.is_minimized || w.is_foreground) {
                w.is_minimized = true;
                w.is_foreground = false;
                touched = true;
            }
        }
        if snap.foreground_hwnd == Some(hv) {
            snap.foreground_hwnd = None;
            touched = true;
        }
        if touched {
            self.commit_running_snapshot(snap);
        }
    }

    /// Clears the minimized state of `h` in the cached top-bar snapshot upon `EVENT_SYSTEM_MINIMIZEEND` (`0x17`).
    pub fn clear_minimized_hint(&mut self, h: HWND) {
        if !self.display.primary || h.0.is_null() {
            return;
        }
        let hv = h.0 as isize;
        let Some(mut snap) = self.last_snapshot.clone() else { return };
        let mut touched = false;
        for w in &mut snap.windows {
            if w.hwnd == hv && w.is_minimized {
                w.is_minimized = false;
                touched = true;
            }
        }
        if touched {
            self.commit_running_snapshot(snap);
        }
    }

    /// Unpin an app matching `spec` (triggered from the top-bar running-app context menu).
    pub fn unpin_by_launch(&mut self, spec: &str) {
        if let Some(i) = self.items.iter().position(|it| it.pinned() && it.launch.as_deref().is_some_and(|l| eq_ic(l, spec))) {
            self.unpin(i);
            return;
        }
        let before = self.cfg.pinned.len();
        self.cfg.pinned.retain(|p| !eq_ic(p, spec));
        if self.cfg.pinned.len() != before {
            self.persist();
            self.refresh(false);
        }
    }

    fn pinned_item(&mut self, spec: &str) -> Item {
        let key = format!("pin:{}", spec.to_lowercase());
        let mut it = Item::new(key.clone(), String::new(), None, 1.0);
        it.launch = Some(spec.to_string());
        if spec == APPS_ITEM {
            it.name = "Apps".to_string();
            it.icon = self.app_icon(&key, spec, None);
            return it;
        }
        const APPS: &str = "shell:AppsFolder\\";
        if spec.len() > APPS.len() && spec.is_char_boundary(APPS.len()) && eq_ic(&spec[..APPS.len()], APPS) {
            let aumid = spec[APPS.len()..].to_string();
            if let Some(t) = shell::link_target(spec).filter(|t| t.to_lowercase().ends_with(".exe")) {
                it.exe = Some(t);
            }
            if eq_ic(&aumid, "Microsoft.Windows.Explorer") {
                if let Some(arke) = winrust_common::replacement_file_manager() {
                    it.exe = Some(arke.to_string_lossy().into_owned());
                } else {
                    it.exe = Some(format!("{}\\explorer.exe", std::env::var("WINDIR").unwrap_or("C:\\Windows".into())));
                }
            }
            it.aumid = Some(aumid);
        } else if spec.to_lowercase().ends_with(".lnk") {
            it.aumid = shell::item_aumid(spec);
            it.exe = shell::link_target(spec);
            let (shortcut_aumid, profile) = shell::shortcut_identity(spec);
            it.aumid = shortcut_aumid.or(it.aumid);
            it.profile_directory = profile;
        } else {
            it.exe = Some(spec.to_string());
        }
        let (name, icon) = self.icons.get(&key).cloned().unwrap_or_else(|| {
            let mut name = shell::display_name(spec)
                .unwrap_or_else(|| shell::friendly_name(it.exe.as_deref(), it.aumid.as_deref(), spec));
            if it.exe.is_some() && name.to_lowercase().ends_with(".exe") {
                name = shell::friendly_name(it.exe.as_deref(), None, &name);
            }
            let icon = self.app_icon(&key, spec, it.exe.as_deref());
            (name, icon)
        });
        self.icons.insert(key, (name.clone(), icon.clone()));
        it.name = name;
        it.icon = icon;
        it
    }

    fn running_item(&mut self, key: String, w: &AppWindow) -> Item {
        let src = match (&w.aumid, &w.exe) {
            (Some(a), _) => format!("shell:AppsFolder\\{a}"),
            (None, Some(e)) => e.clone(),
            _ => String::new(),
        };
        let (name, icon) = self.icons.get(&key).cloned().unwrap_or_else(|| {
            let name = shell::friendly_name(w.exe.as_deref(), w.aumid.as_deref(), &w.title);
            let icon = self.app_icon(&key, &src, w.exe.as_deref());
            (name, icon)
        });
        self.icons.insert(key.clone(), (name.clone(), icon.clone()));
        let mut it = Item::new(key, name, icon, 0.0);
        it.aumid = w.aumid.clone();
        it.exe = w.exe.clone();
        it.launch = if w.aumid.is_some() { Some(src) } else { w.exe.clone() };
        it
    }

    fn refresh(&mut self, initial: bool) {
        self.drawn.clear();
        let wins = self.shell.app_windows();
        let tray_entries = crate::tray_apps::snapshot();
        let old_order: Vec<String> = self.items.iter().map(|i| i.key.clone()).collect();
        let mut old: HashMap<String, Item> = self.items.drain(..).map(|i| (i.key.clone(), i)).collect();

        let mut next: Vec<Item> = Vec::new();
        for spec in self.cfg.pinned.clone() {
            let key = format!("pin:{}", spec.to_lowercase());
            if next.iter().any(|i| i.key == key) {
                continue;
            }
            let mut it = old.remove(&key).unwrap_or_else(|| self.pinned_item(&spec));
            it.wins.clear();
            it.tray_hidden = false;
            next.push(it);
        }
        let pinned_n = next.len();

        // Dock never shows recent (closed) apps: layout is strictly [pinned] | [active running] | [Recycle Bin].
        if self.display.primary && !self.cfg.recent.is_empty() {
            self.cfg.recent.clear();
            self.persist();
        }

        let mut raw_wins: Vec<RawWin> = Vec::with_capacity(if self.display.primary { wins.len() } else { 0 });
        for w in wins {
            let ident = running_identity(&w);
            if let Some(owner) = best_pinned_match(&next, &w) {
                if self.display.primary {
                    let it = &next[owner];
                    raw_wins.push(RawWin {
                        hwnd: w.hwnd.0 as isize,
                        pid: w.pid,
                        identity: ident,
                        group_key: it.key.clone(),
                        app_name: it.name.clone(),
                        title: w.title.clone(),
                        is_pinned: true,
                        launch_target: it.launch.clone(),
                        exe: w.exe.clone().or_else(|| it.exe.clone()),
                        icon_src: it.launch.clone().or_else(|| w.exe.clone()).unwrap_or_default(),
                    });
                }
                next[owner].wins.push(w);
                next[owner].tray_hidden = false;
                continue;
            }
            let key = format!("run:{ident}");
            if self.display.primary {
                let launch = match (&w.aumid, &w.exe) {
                    (Some(a), _) => Some(format!("shell:AppsFolder\\{a}")),
                    (None, Some(e)) => Some(e.clone()),
                    _ => None,
                };
                let app_name = self
                    .icons
                    .get(&key)
                    .map(|(n, _)| n.clone())
                    .or_else(|| self.raw_names.get(&key).cloned())
                    .unwrap_or_else(|| {
                        let n = shell::friendly_name(w.exe.as_deref(), w.aumid.as_deref(), &w.title);
                        if self.raw_names.len() >= 400 {
                            self.raw_names.clear();
                        }
                        self.raw_names.insert(key.clone(), n.clone());
                        n
                    });
                let icon_src = launch.clone().or_else(|| w.exe.clone()).unwrap_or_default();
                raw_wins.push(RawWin {
                    hwnd: w.hwnd.0 as isize,
                    pid: w.pid,
                    identity: ident,
                    group_key: key.clone(),
                    app_name,
                    title: w.title.clone(),
                    is_pinned: false,
                    launch_target: launch,
                    exe: w.exe.clone(),
                    icon_src,
                });
            }
            if let Some(existing) = next.iter_mut().find(|i| i.key == key) {
                existing.wins.push(w);
                existing.tray_hidden = false;
                continue;
            }
            let mut it = old.remove(&key).unwrap_or_else(|| self.running_item(key, &w));
            it.wins.clear();
            it.wins.push(w);
            it.tray_hidden = false;
            next.push(it);
        }
        // Apps hidden in the tray remain in the Dock (with a running dot) so a click can restore them.
        for entry in &tray_entries {
            if entry.hwnds.is_empty() {
                continue;
            }
            if let Some(existing) = next.iter_mut().find(|i| i.key == entry.key) {
                existing.tray_hidden = true;
                existing.wins.clear();
                if existing.name.is_empty() {
                    existing.name = entry.name.clone();
                }
                continue;
            }
            let mut it = old.remove(&entry.key).unwrap_or_else(|| {
                let icon = self.icons.get(&entry.key).and_then(|(_, ic)| ic.clone());
                Item::new(entry.key.clone(), entry.name.clone(), icon, 1.0)
            });
            it.tray_hidden = true;
            it.wins.clear();
            it.presence = 1.0;
            if it.name.is_empty() {
                it.name = entry.name.clone();
            }
            next.push(it);
        }
        // running apps keep the order they first appeared in instead of reshuffling by focus
        let pos = |k: &str| old_order.iter().position(|o| o == k).unwrap_or(usize::MAX);
        next[pinned_n..].sort_by_key(|i| pos(&i.key));

        // Trash (empty ↔ full) and the Downloads folder come from a worker, re-read every ~30 s
        let configured = if self.cfg.downloads_stack { self.cfg.extra_str("DownloadsFolder") } else { None };
        let fresh = shell_tiles(configured, self.icon_px(), Duration::from_secs(28), self.tiles_seen, initial);
        let tiles_new = fresh.is_some();
        if let Some(t) = fresh {
            self.tiles_seen = t.gen;
            self.dl_dir = t.downloads;
            self.dl_icon = t.downloads_icon.map(Rc::new);
            self.trash_icon = t.trash_icon.map(Rc::new);
            self.wake();
        }
        let mut trash = old.remove("trash").unwrap_or_else(|| {
            let mut t = Item::new("trash".into(), "Recycle Bin".into(), self.trash_icon.clone(), 1.0);
            t.trash = true;
            t.launch = Some(TRASH.into());
            t
        });
        if tiles_new && self.trash_icon.is_some() {
            trash.icon = self.trash_icon.clone();
        }
        self.refreshes += 1;
        // wireless batteries: a tile before Downloads while a device is there to show
        crate::wireless::want(self.cfg.dock_batteries);
        if self.cfg.dock_batteries {
            let (devs, gen) = crate::wireless::devices();
            if !devs.is_empty() {
                let px = self.icon_px();
                let mut b = old.remove("batteries").unwrap_or_else(|| {
                    let mut b = Item::new("batteries".into(), String::new(), None, 1.0);
                    b.batteries = true;
                    b
                });
                if b.icon.is_none() || self.batt_drawn != (gen, px) {
                    b.wide = crate::wireless::card_wide(&devs);
                    b.icon = crate::wireless::card(px, &devs).map(Rc::new);
                    b.name = crate::wireless::label(&devs);
                    self.batt_drawn = (gen, px);
                    self.wake();
                }
                next.push(b);
            }
        }
        if self.cfg.downloads_stack {
            if let Some(dir) = self.dl_dir.clone() {
                let mut d = old.remove("downloads").unwrap_or_else(|| {
                    let mut d = Item::new("downloads".into(), "Downloads".into(), self.dl_icon.clone(), 1.0);
                    d.stack = true;
                    d
                });
                if tiles_new && self.dl_icon.is_some() {
                    d.icon = self.dl_icon.clone();
                }
                d.launch = Some(dir);
                next.push(d);
            }
        }
        // dividers: [pinned apps] | [active running apps] | [tail + Recycle Bin]
        next.push(trash);
        apply_section_dividers(&mut next, pinned_n);

        for it in &mut next {
            it.leaving = false;
            if initial {
                it.presence = 1.0;
            }
            if it.launching && (it.wins.len() > it.wins_at_launch || it.launch_started.elapsed().as_secs_f64() > 6.0) {
                it.launching = false;
            }
        }
        // items that vanished shrink away in place before they are dropped
        for (i, key) in old_order.iter().enumerate() {
            if let Some(mut gone) = old.remove(key) {
                gone.leaving = true;
                gone.wins.clear();
                let at = i.min(next.len().saturating_sub(1));
                next.insert(at, gone);
            }
        }
        self.items = next;

        let sig: String = self.items.iter().map(|i| {
            format!("{}{}{}{}|", i.key, if i.running() { "*" } else { "" }, if i.leaving { "-" } else { "" }, if i.launching { "^" } else { "" })
        }).collect();
        if sig != self.sig {
            self.sig = sig;
            self.fit_icons();
            self.fit_window();
            self.wake();
        }
        self.update_badges();
        if self.display.primary {
            self.rebuild_running_snapshot(raw_wins);
        }
        if self.items.iter().any(|i| i.launching) {
            self.wake();
        }
    }

    /// Like macOS: the dock grows to the screen edges, then its icons shrink so everything still fits.
    fn fit_icons(&mut self) {
        let n: f64 = self.items.iter().filter(|i| !i.leaving).map(|i| i.wide).sum();
        if n == 0.0 {
            return;
        }
        let b = (self.screen_w - 2.0 * 16.0 - PAD_X * 2.0 - 1.0) / (n * 1.14);
        let next = if b >= self.cfg.icon_size { f64::MAX } else { b.floor() };
        if next != self.fit_b {
            self.fit_b = next;
            if !self.cfg.auto_hide {
                self.reserve(); // the plate got shorter or taller
            }
            for it in &mut self.items {
                it.badge_text = None;
            }
        }
    }

    /// The window only needs to be as wide as a fully magnified dock plus room for the label.
    fn fit_window(&mut self) {
        let (b, gap) = (self.b(), self.gap());
        self.win_w = self
            .screen_w
            .min(self.items.iter().map(|i| i.wide).sum::<f64>() * (b * self.cfg.magnify + gap) + PAD_X * 2.0 + 2.0 * gap + 320.0);
        self.win_h = self.bottom_gap() + self.plate_h() + b * (self.cfg.magnify - 1.0) + 64.0;
    }

    // -------------------------------------------------------------- badges

    /// Read the Action Center off the UI thread; the result is picked up on a later refresh.
    fn poll_toasts(&mut self) {
        if let Some(job) = &self.toast_job {
            let done = job.lock().ok().and_then(|mut g| g.take());
            match done {
                Some(list) => {
                    self.toasts = list;
                    self.toast_job = None;
                    self.update_badges();
                }
                None => return, // still reading
            }
        }
        if self.is_actively_hidden() {
            return;
        }
        let slot = Arc::new(Mutex::new(None));
        let out = slot.clone();
        if std::thread::Builder::new()
            .name("toasts".into())
            .spawn(move || {
                crate::winrust_adapter::run_guarded("toasts", std::panic::AssertUnwindSafe(move || {
                    let list = badges::toasts();
                    if let Ok(mut g) = out.lock() {
                        *g = Some(list);
                    }
                }));
            })
            .is_ok()
        {
            self.toast_job = Some(slot);
        }
    }

    /// Badge = the larger of a "(N)" window title and Action Center toasts since the app was last in front.
    fn update_badges(&mut self) {
        let Some(seen) = self.seen.as_mut() else { return };
        let fg = unsafe { GetForegroundWindow() };
        let mut changed = false;
        for it in &mut self.items {
            if it.trash || it.stack || it.batteries {
                continue;
            }
            let mut n = it.wins.iter().map(|w| badges::from_title(&w.title)).max().unwrap_or(0);
            if let Some(a) = &it.aumid {
                // the app is in front: whatever it showed has been seen
                let front = it.wins.iter().any(|w| w.hwnd == fg);
                let at = seen.at(a);
                let mut fresh = self.toasts.iter().filter(|t| t.1 > at && eq_ic(&t.0, a)).count() as u32;
                if front && fresh > 0 {
                    seen.mark(a);
                    fresh = 0;
                }
                n = n.max(fresh);
            }
            if n != it.badge {
                it.badge = n;
                changed = true;
            }
        }
        if changed {
            self.wake();
        }
    }

    // -------------------------------------------------------------- attention

    fn wants_attention(&mut self, h: HWND) {
        if h.0.is_null() || h == unsafe { GetForegroundWindow() } {
            return;
        }
        if self.display.primary && self.attention_hwnds.insert(h.0 as isize) {
            if let Some(mut snap) = self.last_snapshot.clone() {
                if let Some(e) = snap.windows.iter_mut().find(|w| w.hwnd == h.0 as isize) {
                    e.attention = true;
                    self.commit_running_snapshot(snap);
                }
            }
        }
        let Some(it) = self.items.iter_mut().find(|i| !i.leaving && i.wins.iter().any(|w| w.hwnd == h)) else { return };
        // FlashWindowEx with a timer flashes the button about once a second until the app is opened: bounce a
        // few times for that request, not again after every flash
        let same = it.attention_last.is_some_and(|t| t.elapsed() < Duration::from_secs(5));
        it.attention_last = Some(Instant::now());
        if it.attention || same {
            return;
        }
        it.attention = true;
        it.attention_started = Instant::now();
        self.peek(ATTENTION_CYCLE * 5.0);
        self.wake();
    }

    // -------------------------------------------------------------- input

    fn cursor(&self) -> (f64, f64) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        (p.x as f64 / self.dpi - self.win_x(), p.y as f64 / self.dpi - self.win_y())
    }

    fn item_at(&self, x: f64) -> Option<usize> {
        let g = self.gap() / 2.0;
        self.items.iter().position(|i| !i.leaving && x >= i.x - g && x < i.x + i.size * i.wide + g)
    }

    fn index_of(&self, key: &str) -> Option<usize> {
        self.items.iter().position(|i| i.key == key)
    }

    fn on_down(&mut self) {
        crate::fan::hide();
        let p = self.cursor();
        self.press_pt = p;
        self.pressed = self.item_at(p.0).map(|i| self.items[i].key.clone());
        self.dragging = false;
        self.drag_out = false;
        if self.pressed.is_some() {
            unsafe {
                SetCapture(self.hwnd);
            }
        }
        self.wake();
    }

    /// Called every frame while an item is pressed: start a drag, follow it, reorder pinned items.
    fn track_drag(&mut self) {
        let Some(key) = self.pressed.clone() else { return };
        let Some(from) = self.index_of(&key) else {
            self.pressed = None;
            return;
        };
        let (mx, my) = self.cursor();
        if !self.dragging {
            let (dx, dy) = ((mx - self.press_pt.0).abs(), (my - self.press_pt.1).abs());
            if self.items[from].pinned() && (dx > 12.0 || dy > 12.0) {
                self.dragging = true;
            } else {
                return;
            }
        }
        self.drag_x = mx;
        self.drag_out = my < self.win_h - self.bottom_gap() - self.plate_h() - 60.0;
        // reorder as the dragged icon passes a neighbour's centre
        for oi in 0..self.items.len() {
            let other = &self.items[oi];
            if oi == from || !other.pinned() || other.leaving {
                continue;
            }
            let c = other.x + other.size / 2.0;
            if (oi > from && self.drag_x > c) || (oi < from && self.drag_x < c) {
                let it = self.items.remove(from);
                self.items.insert(oi, it);
                break;
            }
        }
    }

    fn on_up(&mut self) -> Option<Act> {
        unsafe {
            let _ = ReleaseCapture();
        }
        let key = self.pressed.take()?;
        self.wake();
        let idx = self.index_of(&key)?;
        if self.dragging {
            self.dragging = false;
            if self.drag_out {
                self.unpin(idx);
            } else {
                self.cfg.pinned = self.items.iter().filter(|i| i.pinned() && !i.leaving).filter_map(|i| i.launch.clone()).collect();
                self.persist();
            }
            return None;
        }
        let (mx, my) = self.cursor();
        let near_press = (mx - self.press_pt.0).abs() <= 12.0 && (my - self.press_pt.1).abs() <= 12.0;
        if my < 0.0 || my > self.win_h + 2.0 || (self.item_at(mx) != Some(idx) && !near_press) {
            return None;
        }
        if self.items[idx].tray_hidden {
            let key = self.items[idx].key.clone();
            crate::tray_apps::restore_app(&key);
            self.refresh(false);
            return None;
        }
        self.click(idx)
    }

    fn click(&mut self, i: usize) -> Option<Act> {
        self.wake();
        let it = &mut self.items[i];
        if it.trash {
            let _ = launch_target(TRASH);
            return None;
        }
        if it.stack {
            self.downloads_menu(i);
            return None;
        }
        if it.batteries {
            self.batteries_menu(i);
            return None;
        }
        if it.launch.as_deref() == Some(APPS_ITEM) {
            return Some(Act::OpenLaunchpad);
        }
        let it = &mut self.items[i];
        if !it.running() {
            let l = it.launch.clone()?;
            let mut launched = launch_target(&l);
            if !launched {
                if let Some(exe) = it.exe.as_deref().filter(|e| !eq_ic(e, &l)) {
                    launched = launch_target(exe);
                }
            }
            if launched {
                it.launching = true;
                it.launch_started = Instant::now();
                it.wins_at_launch = 0;
            }
            return None;
        }
        // the app the user was in, even if the dock itself somehow got focus
        let mut fg = unsafe { GetForegroundWindow() };
        if shell::window_pid(fg) == std::process::id() {
            fg = self.last_app;
        }
        // a just-minimized last window can still be "foreground" while iconic: that one wants restoring
        if !unsafe { IsIconic(fg) }.as_bool() && it.wins.iter().any(|w| w.hwnd == fg) {
            return Some(Act::Minimize { fg, wins: it.wins.iter().map(|w| w.hwnd).collect() });
        }
        let minimized: Vec<HWND> = it.wins.iter().map(|w| w.hwnd).filter(|&h| unsafe { IsIconic(h) }.as_bool()).collect();
        if minimized.is_empty() {
            // Already open (not minimized), just behind another window: activate directly on UI thread
            // like the top panel does (no fake Genie restore animation, guaranteed foreground rights).
            return Some(Act::ActivateWindow(it.wins[0].hwnd));
        }
        let front = minimized[0];
        Some(Act::Restore { front, minimized })
    }

    /// Screen rect (DIPs) of the dock icon that owns a window. Pure read: never calls `peek()`.
    pub fn icon_rect_for(&self, hwnd: HWND) -> (f64, f64, f64, f64) {
        let b = self.b();
        let plate_bottom = self.win_h - self.bottom_gap();
        let (wx, wy) = (self.win_x(), self.win_y());
        match self.items.iter().find(|i| !i.leaving && i.wins.iter().any(|w| w.hwnd == hwnd)) {
            Some(it) => (wx + it.x, wy + plate_bottom - PAD - it.size, it.size, it.size),
            None => (wx + self.win_w / 2.0 - b / 2.0, wy + plate_bottom - PAD - b, b, b),
        }
    }

    /// Called by `App::resolve_genie_anchor` only when the fallback branch targets the bottom dock.
    pub fn icon_rect_for_genie(&mut self, hwnd: HWND, peek: bool) -> (f64, f64, f64, f64) {
        if peek {
            self.peek(1.4); // a hidden dock slides up to catch the window
        }
        self.icon_rect_for(hwnd)
    }

    fn unpin(&mut self, i: usize) {
        let Some(l) = self.items[i].launch.clone() else { return };
        self.cfg.pinned.retain(|p| !eq_ic(p, &l));
        self.persist();
        self.items[i].leaving = true;
        self.refresh(false);
    }

    /// Keep an app (shell:AppsFolder\… or a path) in the dock, at the end of the pinned ones.
    pub fn pin(&mut self, spec: &str) {
        if self.cfg.pinned.iter().any(|p| eq_ic(p, spec)) {
            return;
        }
        self.cfg.pinned.push(spec.to_string());
        self.persist();
        self.refresh(true);
        self.wake();
    }

    fn keep(&mut self, i: usize) {
        let Some(l) = self.items[i].launch.clone() else { return };
        self.cfg.pinned.push(l);
        self.persist();
        // it reappears as a pinned item right away, in the same spot of the running list's order
        self.items.remove(i);
        self.refresh(true);
    }

    fn context_menu(&mut self) -> Option<Act> {
        crate::fan::hide();
        let (mx, my) = self.cursor();
        let on_plate = my >= self.win_h - self.bottom_gap() - self.plate_h() - 4.0;
        let idx = self.item_at(mx).filter(|&i| self.items[i].size > 0.5 && (on_plate || my >= self.win_h - self.bottom_gap() - PAD - self.items[i].size - 4.0));
        let dpi = self.dpi;
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        enum Do {
            Hide,
            QuitDock,
            Settings,
            Launchpad,
            WinX,
            OpenTrash,
            EmptyTrash,
            Activate(HWND),
            Launch,
            Unpin,
            Keep,
            Explorer,
            QuitApp,
            HideToTray,
            RestoreFromTray,
            ChangeIcon,
            ResetIcon,
            HideStack,
            ToggleStack,
            ToggleBatteries,
            HideBatteries,
            BtSettings,
        }
        let mut entries: Vec<Entry> = Vec::new();
        let mut acts: Vec<Option<Do>> = Vec::new();
        let mut add = |e: Entry, d: Option<Do>| {
            entries.push(e);
            acts.push(d);
        };
        let anchor;
        match idx {
            None => {
                // the plate between icons (the divider on macOS): dock settings
                add(Entry::item(if self.cfg.auto_hide { "Turn Hiding Off" } else { "Turn Hiding On" }), Some(Do::Hide));
                add(Entry::Sep, None);
                add(Entry::item("Show Downloads Stack").checked(self.cfg.downloads_stack), Some(Do::ToggleStack));
                add(Entry::item("Show Batteries").checked(self.cfg.dock_batteries), Some(Do::ToggleBatteries));
                add(Entry::Sep, None);
                add(Entry::item("Launchpad"), Some(Do::Launchpad));
                add(Entry::item("Dock Settings…"), Some(Do::Settings));
                add(Entry::Sep, None);
                add(Entry::item("Quit MacDock"), Some(Do::QuitDock));
                anchor = Anchor::Point(p.x, p.y);
            }
            Some(i) => {
                let it = &self.items[i];
                if it.stack {
                    add(Entry::item("Open Downloads"), Some(Do::Launch));
                    add(Entry::item("Remove from Dock"), Some(Do::HideStack));
                } else if it.batteries {
                    add(Entry::item("Bluetooth & devices…"), Some(Do::BtSettings));
                    add(Entry::item("Remove from Dock"), Some(Do::HideBatteries));
                } else if it.trash {
                    add(Entry::item("Open"), Some(Do::OpenTrash));
                    add(Entry::item("Empty Recycle Bin"), Some(Do::EmptyTrash));
                } else if it.launch.as_deref() == Some(APPS_ITEM) {
                    add(Entry::item("Open"), Some(Do::Launch));
                    add(Entry::item("Quick Link (Win+X)"), Some(Do::WinX));
                    add(Entry::Sep, None);
                    add(Entry::item("MacDock Settings…"), Some(Do::Settings));
                    if it.pinned() {
                        add(Entry::item("Remove from Dock"), Some(Do::Unpin));
                    }
                } else {
                    for w in it.wins.iter().take(12) {
                        let t: String = if w.title.chars().count() > 48 { w.title.chars().take(47).chain(Some('…')).collect() } else { w.title.clone() };
                        add(Entry::named(t), Some(Do::Activate(w.hwnd)));
                    }
                    let hwnds: Vec<isize> = it.wins.iter().map(|w| w.hwnd.0 as isize).collect();
                    if it.tray_hidden {
                        add(Entry::item("Restore from Tray"), Some(Do::RestoreFromTray));
                    } else if self.cfg.tray_icons && it.running() && crate::tray_apps::supports_hide(&hwnds) {
                        add(Entry::item("Hide in Tray"), Some(Do::HideToTray));
                    }
                    if it.running() {
                        add(Entry::Sep, None);
                    }
                    if !it.tray_hidden && it.launch.is_some() {
                        add(Entry::item(if it.running() { "New Window" } else { "Open" }), Some(Do::Launch));
                    }
                    if it.pinned() {
                        add(Entry::item("Remove from Dock"), Some(Do::Unpin));
                    } else if it.launch.is_some() {
                        add(Entry::item("Keep in Dock"), Some(Do::Keep));
                    }
                    if it.exe.as_ref().is_some_and(|e| std::path::Path::new(e).exists()) {
                        add(Entry::item("Show in Explorer"), Some(Do::Explorer));
                    }
                    add(Entry::item("Change Icon…"), Some(Do::ChangeIcon));
                    if self.cfg.icon_overrides.contains_key(&it.key) {
                        add(Entry::item("Reset Icon"), Some(Do::ResetIcon));
                    }
                    add(Entry::Sep, None);
                    add(Entry::item("Dock Settings…"), Some(Do::Settings));
                    if it.running() {
                        add(Entry::Sep, None);
                        add(Entry::item("Quit"), Some(Do::QuitApp));
                    }
                }
                // centred above the icon, its bottom a little over the icon's top
                let slide = self.slide();
                let top = self.win_y() + self.win_h - self.bottom_gap() - PAD - it.size + slide - 6.0;
                anchor = Anchor::Above(((self.win_x() + it.x + it.size * it.wide / 2.0) * dpi).round() as i32, (top * dpi).round() as i32);
            }
        }
        let chosen = self.popup(&entries, anchor, dpi);
        self.wake();
        let d = chosen.and_then(|c| acts.get_mut(c).and_then(|a| a.take()))?;
        let i = idx.unwrap_or(0);
        match d {
            Do::Hide => self.set_auto_hide(!self.cfg.auto_hide),
            Do::QuitDock => return Some(Act::Quit),
            Do::Settings => return Some(Act::OpenSettings),
            Do::Launchpad => return Some(Act::OpenLaunchpad),
            Do::WinX => return Some(Act::OpenWinX),
            Do::OpenTrash => { let _ = launch_target(TRASH); }
            Do::EmptyTrash => {
                unsafe {
                    let _ = SHEmptyRecycleBinW(HWND::default(), PCWSTR::null(), 0);
                }
                // the full ↔ empty icon arrives with the next refresh
                shell_tiles_stale();
            }
            Do::Activate(h) => {
                if unsafe { IsIconic(h) }.as_bool() {
                    return Some(Act::Restore { front: h, minimized: vec![h] });
                }
                shell::activate(h);
            }
            Do::Launch => {
                if self.items[i].launch.as_deref() == Some(APPS_ITEM) {
                    return Some(Act::OpenLaunchpad);
                }
                if let Some(l) = self.items[i].launch.clone() {
                    launch_target(&l);
                }
            }
            Do::Unpin => self.unpin(i),
            Do::Keep => self.keep(i),
            Do::Explorer => {
                if let Some(e) = self.items[i].exe.clone() {
                    shell::show_in_explorer(&e);
                }
            }
            Do::QuitApp => {
                for w in &self.items[i].wins {
                    shell::close(w.hwnd);
                }
            }
            Do::HideToTray => {
                let it = &self.items[i];
                let hwnds: Vec<isize> = it.wins.iter().map(|w| w.hwnd.0 as isize).collect();
                if let Some(first) = it.wins.first() {
                    if crate::tray_apps::hide_app(&it.key, &it.name, &first.title, first.pid, &hwnds) {
                        self.refresh(false);
                    }
                }
            }
            Do::RestoreFromTray => {
                let key = self.items[i].key.clone();
                if crate::tray_apps::restore_app(&key) {
                    self.refresh(false);
                }
            }
            Do::ChangeIcon => {
                if let Some(path) = shell::pick_icon_file(self.hwnd) {
                    let key = self.items[i].key.clone();
                    self.cfg.icon_overrides.insert(key, path.into());
                    self.persist();
                    self.reload_icon(i);
                }
            }
            Do::ToggleStack => {
                self.cfg.downloads_stack = !self.cfg.downloads_stack;
                self.persist();
                self.refresh(false);
            }
            Do::HideStack => {
                self.cfg.downloads_stack = false;
                self.persist();
                self.items[i].leaving = true;
                self.refresh(false);
            }
            Do::ToggleBatteries => {
                self.cfg.dock_batteries = !self.cfg.dock_batteries;
                self.persist();
                self.refresh(false);
            }
            Do::HideBatteries => {
                self.cfg.dock_batteries = false;
                self.persist();
                self.items[i].leaving = true;
                self.refresh(false);
            }
            Do::BtSettings => crate::winrust_adapter::open_settings("ms-settings:bluetooth"),
            Do::ResetIcon => {
                let key = self.items[i].key.clone();
                self.cfg.icon_overrides.remove(&key);
                self.persist();
                self.reload_icon(i);
            }
        }
        None
    }

    fn sync_backdrop_poll_timer(&mut self) {
        let want = !self.is_actively_hidden()
            && self.cfg.live_glass
            && self.backdrop.as_ref().is_some_and(|b| b.needs_poll());
        if want == self.bd_poll_on {
            return;
        }
        unsafe {
            if want {
                SetTimer(self.hwnd, TIMER_BACKDROP_POLL, 180, None);
            } else {
                let _ = KillTimer(self.hwnd, TIMER_BACKDROP_POLL);
            }
        }
        self.bd_poll_on = want;
    }

    /// Take in what changed behind the plate; repaint only when the strip under it really changed.
    fn backdrop_tick(&mut self) {
        let (frames, layout) = std::mem::take(&mut self.bd_due);
        self.bd_last = self.clock.elapsed().as_secs_f64();
        let actively_hidden = self.is_actively_hidden();
        let Some(b) = self.backdrop.as_mut().filter(|_| self.cfg.live_glass) else { return };
        if frames {
            b.handled(false);
        }
        if layout {
            b.handled(true);
            unsafe { SetTimer(self.hwnd, TIMER_BACKDROP_RECHECK, 400, None) };
        }
        let ch = !actively_hidden && b.update(b.region());
        self.sync_backdrop_poll_timer();
        if ch {
            self.backdrop_gen += 1;
            self.wake();
        }
    }

    /// Show a dock menu with the hover label cleared first (it would show through behind the menu).
    fn popup(&mut self, entries: &[Entry], anchor: Anchor, dpi: f64) -> Option<usize> {
        self.menu_up = true;
        self.label_alpha = 0.0;
        self.frame();
        let chosen = menu::popup(self.hwnd, entries, anchor, dpi);
        self.menu_up = false;
        chosen
    }

    /// Files dropped on an icon: open them with that app, or put them in the Recycle Bin on the Trash.
    fn drop_files(&mut self, files: &[String], x: i32, y: i32) {
        self.wake();
        let _ = y;
        let Some(i) = self.item_at(x as f64 / self.dpi - self.win_x()) else { return };
        let it = &mut self.items[i];
        if it.trash {
            crate::dropfiles::recycle(files);
            return;
        }
        if it.stack || it.batteries || it.launch.as_deref() == Some(APPS_ITEM) {
            return;
        }
        let aumid = it.aumid.clone().or_else(|| {
            it.launch.as_deref().filter(|l| l.len() > 17 && l.is_char_boundary(17) && l[..17].eq_ignore_ascii_case("shell:AppsFolder\\")).map(|l| l[17..].to_string())
        });
        let target = it.exe.clone().or_else(|| it.launch.clone());
        crate::dropfiles::open_with(target.as_deref(), aumid.as_deref(), files);
        if !it.running() {
            it.launching = true;
        }
    }

    /// The Downloads stack: its newest files in a menu above the icon (macOS "List" view); click opens one.
    /// Lists asynchronously on a guarded worker (`<= 50 ms` warm wait, never `1500 ms` UI stall, `F-R1-13`).
    fn downloads_menu(&mut self, i: usize) {
        let Some(dir) = self.items[i].launch.clone() else { return };
        type DlEntry = (std::time::SystemTime, String, String);
        static DL_CACHE: Mutex<Option<(String, Instant, Vec<DlEntry>)>> = Mutex::new(None);
        let cached = DL_CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|(k, t, _)| *k == dir && t.elapsed() < Duration::from_secs(5))
            .map(|(_, _, v)| v.clone());
        let files = if let Some(v) = cached {
            v
        } else {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let d = dir.clone();
            crate::winrust_adapter::spawn_guarded("downloads-list", std::panic::AssertUnwindSafe(move || {
                let mut files: Vec<DlEntry> = std::fs::read_dir(&d)
                    .map(|rd| rd.flatten().filter_map(|e| {
                        let name = e.file_name().to_string_lossy().into_owned();
                        if name.starts_with('.') || name.eq_ignore_ascii_case("desktop.ini") {
                            return None;
                        }
                        let md = e.metadata().ok()?;
                        let t = md.created().or_else(|_| md.modified()).ok()?;
                        Some((t, name, e.path().to_string_lossy().into_owned()))
                    }).collect())
                    .unwrap_or_default();
                files.sort_by(|a, b| b.0.cmp(&a.0));
                files.truncate(15);
                *DL_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((d, Instant::now(), files.clone()));
                let _ = tx.try_send(files);
            }));
            rx.recv_timeout(Duration::from_millis(50)).unwrap_or_else(|_| {
                DL_CACHE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .filter(|(k, _, _)| *k == dir)
                    .map(|(_, _, v)| v.clone())
                    .unwrap_or_default()
            })
        };
        let mut entries: Vec<Entry> = files.iter().map(|f| {
            let t: String = if f.1.chars().count() > 44 { f.1.chars().take(43).chain(Some('…')).collect() } else { f.1.clone() };
            Entry::named(t)
        }).collect();
        if entries.is_empty() {
            entries.push(Entry::item("No files").enabled(false));
        }
        entries.push(Entry::Sep);
        entries.push(Entry::item("Open in Explorer"));
        let it = &self.items[i];
        let top = self.win_y() + self.win_h - self.bottom_gap() - PAD - it.size + self.slide() - 6.0;
        let anchor = Anchor::Above(((self.win_x() + it.x + it.size * it.wide / 2.0) * self.dpi).round() as i32, (top * self.dpi).round() as i32);
        let n = entries.len();
        let chosen = self.popup(&entries, anchor, self.dpi);
        self.wake();
        match chosen {
            Some(c) if c == n - 1 => { let _ = launch_target(&dir); }
            Some(c) if c < files.len() => { let _ = launch_target(&files[c].2); }
            _ => {}
        }
    }

    /// The Batteries tile was clicked: every device with its charge, like the macOS Batteries widget.
    fn batteries_menu(&mut self, i: usize) {
        let (devs, _) = crate::wireless::devices();
        let mut entries: Vec<Entry> = devs.iter().map(|d| Entry::named(d.name.clone()).gesture(&d.status())).collect();
        if entries.is_empty() {
            entries.push(Entry::item("No wireless devices found").enabled(false));
        }
        entries.push(Entry::Sep);
        entries.push(Entry::item("Bluetooth & devices…"));
        let it = &self.items[i];
        let top = self.win_y() + self.win_h - self.bottom_gap() - PAD - it.size + self.slide() - 6.0;
        let anchor = Anchor::Above(((self.win_x() + it.x + it.size * it.wide / 2.0) * self.dpi).round() as i32, (top * self.dpi).round() as i32);
        let n = entries.len();
        let chosen = self.popup(&entries, anchor, self.dpi);
        self.wake();
        if chosen == Some(n - 1) {
            crate::winrust_adapter::open_settings("ms-settings:bluetooth");
        }
    }

    /// Fetch item `i`'s icon again (after its override changed) and redraw.
    fn reload_icon(&mut self, i: usize) {
        let it = &self.items[i];
        let key = it.key.clone();
        let spec = it.launch.clone().or_else(|| it.exe.clone()).unwrap_or_default();
        let exe = it.exe.clone();
        let icon = self.app_icon(&key, &spec, exe.as_deref());
        if let Some(e) = self.icons.get_mut(&key) {
            e.1 = icon.clone();
        }
        self.raw_icons.remove(&key);
        self.items[i].icon = icon;
        self.drawn.clear();
        self.wake();
    }

    // -------------------------------------------------------------- frame

    pub fn frame(&mut self) {
        if self.is_actively_hidden() {
            self.awake = false;
            return;
        }
        if self.pressed.is_some() {
            self.track_drag();
        }
        let t = self.clock.elapsed().as_secs_f64();
        let dt = (t - self.last_t).clamp(0.0, 0.05);
        self.last_t = t;
        let now = Instant::now();

        let (b, gap, plate_h, mag) = (self.b(), self.gap(), self.plate_h(), self.cfg.magnify);
        let (mx, my) = self.cursor();
        let plate_bottom = self.win_h - self.bottom_gap();
        let plate_top = plate_bottom - plate_h;
        let tallest = self.items.iter().map(|i| i.size).fold(b, f64::max);
        let mut hovering = self.hide < 0.5
            && mx >= self.plate_left
            && mx <= self.plate_left + self.plate_w
            && my >= plate_bottom - PAD - tallest - 6.0
            && my <= self.win_h + 2.0;
        if self.dragging {
            hovering = my >= plate_top - 70.0;
        }

        let kh = self.cfg.ease(dt, 13.0, self.cfg.hide_speed);
        let auto_mode = self.cfg.effective_auto_hide_mode();
        let delay_s = (self.cfg.hide_delay_ms / 1000.0).max(0.0);
        let fullscreen_auto = self.hidden;
        let should_hide = fullscreen_auto
            || match auto_mode {
                AutoHideMode::Off => false,
                AutoHideMode::Always => true,
                AutoHideMode::Smart => self.foreground_occludes_dock(),
            };
        let mut keep_shown = !should_hide;
        if auto_mode.is_enabled() || fullscreen_auto {
            keep_shown = !should_hide
                || hovering
                || self.dragging
                || self.pressed.is_some()
                || self.at_bottom_edge()
                || self.menu_up
                || self.flyout_open
                || crate::fan::is_open();
            if keep_shown {
                self.last_near = now;
            }
            // linger a moment after the pointer leaves, like macOS
            let show = keep_shown || now < self.peek_until || now_secs(now, self.last_near) < delay_s;
            self.hide = approach(self.hide, if show { 0.0 } else { 1.0 }, kh);
        } else {
            self.hide = approach(self.hide, 0.0, kh);
        }

        // magnification targets come from the resting layout so they don't feed back on themselves
        let rest_w = self.width(|_| 1.0) + PAD_X * 2.0;
        let mut x = (self.win_w - rest_w) / 2.0 + PAD_X;
        let r = (b + gap) * crate::visual_tokens::DOCK_MAGNIFY_INFLUENCE_RADIUS as f64;
        let (k, kp) = (self.cfg.ease(dt, 17.0, self.cfg.magnify_speed), self.cfg.ease(dt, 9.0, 1.0));
        let mut settled = !self.dragging && self.pressed.is_none();
        let fg = unsafe { GetForegroundWindow() };
        for it in &mut self.items {
            if it.sep_before {
                x += gap + 1.0;
            }
            let center = x + b * it.wide * it.presence / 2.0;
            x += (b * it.wide + gap) * it.presence;
            let mut target = 1.0;
            if hovering && it.wide <= 1.0 {
                let d = (mx - center).abs();
                if d < r {
                    target = 1.0 + (mag - 1.0) * ((std::f64::consts::PI * d / r).cos() + 1.0) / 2.0;
                }
            }
            it.scale = approach(it.scale, target, k);
            it.presence = approach(it.presence, if it.leaving { 0.0 } else { 1.0 }, kp);
            if it.attention {
                // stop once the user goes to the app, or after a few bounces like macOS does for a request
                if it.wins.iter().any(|w| w.hwnd == fg) || it.attention_started.elapsed().as_secs_f64() > ATTENTION_CYCLE * 5.0 {
                    it.attention = false;
                }
            }
            if it.scale != target || (!it.leaving && it.presence != 1.0) || (it.launching && self.cfg.launch_bounce && !self.cfg.reduce_motion) || it.attention || it.bounce_t > 0.0 {
                settled = false;
            }
        }
        self.items.retain(|i| !(i.leaving && i.presence < 0.02));

        let content_w = self.width(|i| i.scale);
        self.plate_w = content_w + PAD_X * 2.0;
        self.plate_left = (self.win_w - self.plate_w) / 2.0;

        // place icons left to right
        self.hovered = None;
        self.seps.clear();
        let mut x = self.plate_left + PAD_X;
        for (idx, it) in self.items.iter_mut().enumerate() {
            if it.sep_before {
                self.seps.push(x + gap * 0.5);
                x += gap + 1.0;
            }
            let size = b * it.scale * it.presence;
            it.x = x;
            it.size = size;
            if it.attention || it.attention_bounce {
                let prev = it.bounce_t % ATTENTION_CYCLE;
                it.bounce_t += dt;
                it.attention_bounce = true;
                let cur = it.bounce_t % ATTENTION_CYCLE;
                if !it.attention && cur < prev {
                    it.bounce_t = 0.0;
                    it.attention_bounce = false;
                }
            } else if (it.launching && self.cfg.launch_bounce && !self.cfg.reduce_motion) || it.bounce_t > 0.0 {
                let prev = it.bounce_t % LAUNCH_PERIOD;
                it.bounce_t += dt;
                let cur = it.bounce_t % LAUNCH_PERIOD;
                if !it.launching && cur < prev {
                    it.bounce_t = 0.0;
                }
            }
            let want = if it.running() { 1.0 } else { 0.0 };
            it.dot = approach(it.dot, want, kp);
            if it.dot != want {
                settled = false;
            }
            if hovering && !self.dragging && mx >= x - gap / 2.0 && mx < x + size * it.wide + gap / 2.0 {
                self.hovered = Some(idx);
            }
            x += (b * it.scale * it.wide + gap) * it.presence;
        }

        if self.drag_files {
            // where dropped files can go, in screen px (magnified icons rise above the plate)
            use crate::dropfiles::Zone;
            let (d, wx, wy) = (self.dpi, self.win_x(), self.win_y() + self.slide());
            let zones = self.items.iter()
                .filter(|it| !it.leaving && !it.stack && (it.trash || it.launch.is_some() || it.exe.is_some() || it.aumid.is_some()))
                .map(|it| {
                    let g = gap / 2.0;
                    (
                        ((wx + it.x - g) * d).round() as i32,
                        ((wy + plate_bottom - PAD - it.size - 8.0) * d).round() as i32,
                        ((wx + it.x + it.size + g) * d).round() as i32,
                        ((wy + self.win_h) * d).round() as i32,
                        if it.trash { Zone::Trash } else { Zone::Open },
                    )
                })
                .collect();
            crate::dropfiles::set_zones(self.hwnd, zones);
        }

        self.fan_tick(plate_bottom);
        let want = if self.hovered.is_some() && !self.menu_up && !crate::fan::is_open() { 1.0 } else { 0.0 };
        self.label_alpha = approach(self.label_alpha, want, 1.0 - (-dt * 22.0).exp());
        if self.label_alpha != want {
            settled = false;
        }

        self.render(plate_top, plate_bottom);

        // nothing moving and the pointer is away: stop ticking until something wakes us
        let hide_target = if should_hide && !keep_shown && now >= self.peek_until && now_secs(now, self.last_near) >= delay_s { 1.0 } else { 0.0 };
        if settled && self.hide == hide_target && !hovering && self.items.iter().all(|i| !i.leaving) {
            if self.hidden && self.fullscreen_revealed && self.hide >= 1.0 {
                self.fullscreen_revealed = false;
                self.drawn.clear();
                self.surface = None;
                self.sync_backdrop_poll_timer();
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
            }
            self.awake = false; // sleep in GetMessage until the pointer, a timer or a launch wakes us
        }
    }

    /// Rest on an app with two or more windows and they fan out above its icon (once per visit).
    fn fan_tick(&mut self, plate_bottom: f64) {
        let cand = self
            .hovered
            .filter(|_| self.cfg.window_fan && !self.menu_up && !self.dragging && self.pressed.is_none() && self.hide < 0.05)
            .filter(|&i| !self.items[i].leaving && self.items[i].wins.len() >= 2);
        let Some(i) = cand else {
            self.fan_hover = None;
            return;
        };
        let key = self.items[i].key.clone();
        match &mut self.fan_hover {
            Some((k, since, done)) if *k == key => {
                if *done || since.elapsed().as_secs_f64() < FAN_DWELL {
                    return;
                }
                *done = true;
            }
            _ => {
                self.fan_hover = Some((key, Instant::now(), false));
                return;
            }
        }
        let it = &self.items[i];
        if crate::fan::open_for(&it.key) {
            return;
        }
        let (d, wx, wy) = (self.dpi, self.win_x(), self.win_y() + self.slide());
        let top = plate_bottom - PAD - it.size;
        let anchor = windows::Win32::Foundation::RECT {
            left: ((wx + it.x) * d).round() as i32,
            top: ((wy + top) * d).round() as i32,
            right: ((wx + it.x + it.size) * d).round() as i32,
            bottom: ((wy + top + it.size) * d).round() as i32,
        };
        crate::fan::show(crate::fan::Request {
            key: it.key.clone(),
            wins: it.wins.iter().map(|w| (w.hwnd.0 as isize, w.title.clone())).collect(),
            icon: it.icon.as_deref().cloned(),
            anchor,
            monitor: self.display.rect,
            scale: d as f32,
            motion: !self.cfg.reduce_motion,
            dock: self.hwnd.0 as isize,
        });
    }

    fn frame_key(&self, plate_top: f64, plate_bottom: f64, win_x: f64, win_y: f64, slide: f64, px: (u32, u32)) -> Vec<u64> {
        let f = |v: f64| v.to_bits();
        let mut k = vec![
            px.0 as u64, px.1 as u64, f(win_x), f(win_y), f(slide), f(plate_top), f(plate_bottom), f(self.plate_left),
            f(self.plate_w), f(self.seps.iter().sum::<f64>() + self.seps.len() as f64 * 1e5), f(self.label_alpha), f(self.label_at.0), f(self.label_at.1),
            self.hovered.map_or(u64::MAX, |h| h as u64),
            self.label.as_ref().map_or(0, |l| l.1.data().as_ptr() as u64),
            self.frost.as_ref().map_or(0, |p| p.data().as_ptr() as u64),
            self.dragging as u64 | (self.drag_out as u64) << 1 | (self.edge_poll_fast as u64) << 2, f(self.drag_x),
        ];
        for it in &self.items {
            let pressed = self.pressed.as_deref() == Some(it.key.as_str());
            k.extend([
                f(it.x), f(it.size), f(it.presence), f(it.dot), f(it.bounce_t),
                it.attention_bounce as u64 | (pressed as u64) << 1 | (it.badge as u64) << 2,
                it.icon.as_ref().map_or(0, |i| Rc::as_ptr(i) as u64),
                it.badge_text.as_ref().map_or(0, |t| t.1.data().as_ptr() as u64),
            ]);
        }
        k.push(self.backdrop_gen); // last: a frame differing only here redraws just the glass
        k
    }

    fn width(&self, scale: impl Fn(&Item) -> f64) -> f64 {
        let (b, gap) = (self.b(), self.gap());
        let mut w = 0.0;
        for it in &self.items {
            if it.sep_before {
                w += gap + 1.0;
            }
            w += (b * scale(it) * it.wide + gap) * it.presence;
        }
        (w - gap).max(0.0)
    }

    fn render(&mut self, plate_top: f64, plate_bottom: f64) {
        let dpi = self.dpi;
        let (pw, ph) = ((self.win_w * dpi).round() as u32, (self.win_h * dpi).round() as u32);
        if self.surface.as_ref().map(|s| (s.w, s.h)) != Some((pw, ph)) {
            self.surface = Surface::new(pw.max(1), ph.max(1));
            self.drawn.clear();
        }
        // Cache the filtered label while the same icon is hovered.
        if let Some(i) = self.hovered {
            let item = &self.items[i];
            let name = if item.key == "trash" || item.key == "downloads" || item.launch.as_deref() == Some(APPS_ITEM) {
                crate::i18n::t(&item.name)
            } else {
                &item.name
            };
            if self.label.as_ref().map(|l| l.0.as_str()) != Some(name) {
                let font = Font { face: gfx::ui_face(), px: (14.0 * dpi).round() as i32, weight: 400 };
                self.label = gfx::smooth_text(name, font).map(|p| (name.to_string(), p));
            }
        }
        // badge numbers, rasterized at the largest size they get drawn at
        let b = self.b();
        let badge_h = b * 0.38;
        let badge_px = (badge_h * 0.64 * dpi * self.cfg.magnify).round() as i32;
        for it in &mut self.items {
            if it.badge > 0 && it.badge_text.as_ref().map(|t| t.0) != Some(it.badge) {
                let s = if it.badge > 999 { "999+".to_string() } else { it.badge.to_string() };
                it.badge_text = gfx::text_ex(&s, Font { face: gfx::ui_face(), px: badge_px.max(6), weight: 600 }, (255, 255, 255)).map(|p| (it.badge, p));
            }
        }

        let (win_x, win_y) = (self.win_x(), self.win_y());
        let slide = self.slide();
        let pressed_key = self.pressed.clone();

        // Re-rendering the plate costs ~10 ms of CPU on battery; when nothing it depends on has changed
        // (pointer resting on the dock, or the dock awake only because something else animates), skip it.
        let key = self.frame_key(plate_top, plate_bottom, win_x, win_y, slide, (pw, ph));
        if !self.drawn.is_empty() && key == self.drawn {
            return;
        }
        // only what is behind the plate changed: keep the icon layer, redraw just the glass under it
        let mut only_backdrop = self.over.is_some() && key.len() == self.drawn.len() && key[..key.len() - 1] == self.drawn[..key.len() - 1];
        self.drawn = key;
        let edge_hovered = self.edge_poll_fast || self.at_bottom_edge();
        let actively_hidden = self.is_actively_hidden();
        let Some(surface) = self.surface.as_mut() else { return };
        let mut pm = surface.pixmap();
        pm.fill(Color::TRANSPARENT);

        let base = Transform::from_scale(dpi as f32, dpi as f32).pre_translate(0.0, slide as f32);
        let (pl, pt, pwid, phgt) = (self.plate_left as f32, plate_top as f32, self.plate_w as f32, (plate_bottom - plate_top) as f32);
        let plate = gfx::rrect(pl, pt, pwid, phgt, RADIUS as f32);
        // colours are (b, g, r, a): the surface is BGRA
        let white = |a: u8| Color::from_rgba8(255, 255, 255, a);

        let hc_mode = crate::island::resolve_visual_mode();
        let is_hc_dark = matches!(hc_mode, IslandVisualMode::HighContrastDark);
        let is_hc_light = matches!(hc_mode, IslandVisualMode::HighContrastLight);
        let is_hc = is_hc_dark || is_hc_light;
        let mut used_liquid_fallback_42 = false;

        if let Some(plate) = &plate {
            // soft drop shadow: stacked, growing, faint pills (cheap stand-in for a blur, redrawn every frame).
            // Only the ring outside the plate is filled: the glass covers the rest.
            if !is_hc {
                for i in 1..=6 {
                    let g = i as f32 * 1.0;
                    let ring = gfx::rrect(pl - g, pt - g + 1.5, pwid + g * 2.0, phgt + g * 2.0, RADIUS as f32 + g).map(|outer| {
                        let mut pb = PathBuilder::new();
                        pb.push_path(&outer);
                        pb.push_path(plate);
                        pb.finish()
                    });
                    if let Some(p) = ring.flatten() {
                        let mut paint = Paint::default();
                        paint.anti_alias = true;
                        paint.set_color(Color::from_rgba8(0, 0, 0, 0x03));
                        pm.fill_path(&p, &paint, FillRule::EvenOdd, base, None);
                    }
                }
            }
            if is_hc {
                let hc_fill = if is_hc_dark { vt::COLOR_HC_DARK_BG } else { vt::COLOR_HC_LIGHT_BG };
                let mut paint = Paint { anti_alias: true, ..Default::default() };
                paint.set_color(vt::rgba8_to_bgra_color(hc_fill));
                pm.fill_path(plate, &paint, FillRule::Winding, base, None);
            } else {
                // Live Liquid Glass: composites real-time app windows behind the dock (WGC on real Win11 GPUs,
                // or off-UI PrintWindow(PW_RENDERFULLCONTENT) on VirtualBox/VBoxSVGA/low-VRAM/Win10) over the
                // desktop wallpaper strip before applying curved Liquid Glass lens refraction.
                let use_live_backdrop = self.cfg.live_glass;
                let region = windows::Win32::Foundation::RECT {
                    left: (win_x * dpi).floor() as i32,
                    top: ((win_y + plate_top) * dpi).floor() as i32,
                    right: ((win_x + self.win_w) * dpi).ceil() as i32,
                    bottom: ((win_y + plate_bottom) * dpi).ceil() as i32,
                };
                let glass_id = self.glass.as_ref().map_or(0, |g| g.data().as_ptr() as usize);
                let cached = self.behind.as_ref().is_some_and(|c| c.0 == region && c.1 == self.backdrop_gen && c.2 == glass_id)
                    && self.backdrop.as_ref().filter(|_| use_live_backdrop).is_none_or(|b| b.region() == region);
                if !cached {
                    self.behind = None;
                }
                let fresh = if cached { None } else { self.glass.as_ref().and_then(|g| {
                    if self.wall_strip.as_ref().is_none_or(|w| w.0 != region || w.1 != glass_id) {
                        let mut strip = Pixmap::new((region.right - region.left).max(1) as u32, (region.bottom - region.top).max(1) as u32)?;
                        let (sx, sy) = ((self.screen_w * dpi) as f32 / g.width() as f32, (self.screen_h * dpi) as f32 / g.height() as f32);
                        strip.draw_pixmap(
                            0, 0, g.as_ref(), &PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() },
                            Transform::from_scale(sx, sy).post_translate((self.display.rect.left - region.left) as f32, (self.display.rect.top - region.top) as f32), None,
                        );
                        self.wall_strip = Some((region, glass_id, strip));
                    }
                    let mut comp = self.wall_strip.as_ref()?.2.clone();
                    if let Some(b) = self.backdrop.as_mut().filter(|_| use_live_backdrop) {
                        if actively_hidden {
                            b.clear();
                        } else {
                            if region != b.region() {
                                b.update(region);
                            }
                            b.draw(region, &mut comp);
                        }
                    }
                    gfx::soften(&mut comp);
                    Some(comp)
                }) };
                if let Some(c) = fresh {
                    self.behind = Some((region, self.backdrop_gen, glass_id, c));
                }
                let d = dpi as f32;
                let gkey = [
                    (pl * d * 16.0) as u32, ((pt + slide as f32) * d * 16.0) as u32, (pwid * d * 16.0) as u32, (phgt * d * 16.0) as u32,
                    ((win_x * dpi * 16.0) as u32) ^ ((win_y * dpi * 16.0) as u32).rotate_left(16), (self.backdrop_gen as u32) ^ (glass_id as u32),
                ];
                if !fresh_used(&self.glass_layer, &gkey) || self.glass_layer.is_none() {
                    let wx_px = (win_x * dpi).round() as i32;
                    let wy_px = (win_y * dpi).round() as i32;
                    self.glass_layer = self.behind.as_ref().map(|c| &c.3).and_then(|g| {
                        gfx::liquid_glass(
                            g, pl * d, (pt + slide as f32) * d, pwid * d, phgt * d, RADIUS as f32 * d, 16.0 * d,
                            ((win_x * dpi) as f32, (win_y * dpi) as f32), (region.left as f32, region.top as f32),
                        )
                    }).map(|(mut p, x, y)| {
                        // Uniform light frosted glass wash (no vertical gradient).
                        gfx::white_wash(&mut p, (pt + slide as f32) * d - y as f32, phgt * d, 0x24, 0x24);
                        if let Some(b) = self.backdrop.as_ref().filter(|_| use_live_backdrop) {
                            b.punch_unreadable(&mut p, wx_px + x, wy_px + y);
                        }
                        (gkey, p, x, y)
                    });
                }
                let glass = self.glass_layer.as_ref();
                if let Some((_, layer, gx, gy)) = glass {
                    gfx::blit_over(&mut pm, layer, *gx, *gy);
                } else if vt::DOCK_PRESERVE_ASYNC_FROST_WHEN_WGC_OFF && self.frost.is_some() {
                    if let Some(fr) = &self.frost {
                        let (fx, fy) = ((self.screen_w / fr.width() as f64) as f32, (self.screen_h / fr.height() as f64) as f32);
                        let mut paint = Paint::default();
                        paint.anti_alias = true;
                        paint.shader = Pattern::new(
                            fr.as_ref(), SpreadMode::Pad, FilterQuality::Bilinear, 1.0,
                            Transform::from_scale(fx, fy).post_translate((self.display.rect.left as f64 / dpi - win_x) as f32, (self.display.rect.top as f64 / dpi - win_y - slide) as f32),
                        );
                        pm.fill_path(plate, &paint, FillRule::Winding, base, None);
                    }
                } else if self.cfg.dock_tint == "none" {
                    // Clear bright translucent Liquid Glass fallback when glass_layer & frost are both absent
                    // (never fall back to dark brown/black when user did not select a dark dock tint).
                    used_liquid_fallback_42 = true;
                    let c = vt::COLOR_DOCK_FALLBACK_LIQUID_LIGHT;
                    let mut paint = Paint { anti_alias: true, ..Default::default() };
                    paint.set_color(vt::rgba8_to_bgra_color(c));
                    pm.fill_path(plate, &paint, FillRule::Winding, base, None);
                }
                // the tint the user picked (Settings → Dock → Glass tint); none by default: clear glass as in 0.7.0
                if let Some((r, g, b, a)) = self.cfg.dock_tint_rgba(self.system_dark) {
                    let mut paint = Paint::default();
                    paint.anti_alias = true;
                    paint.set_color(Color::from_rgba8(b, g, r, a)); // the surface is BGRA
                    pm.fill_path(plate, &paint, FillRule::Winding, base, None);
                }
            }
        }
        // The running dot is light on dark glass and dark on light glass, as on macOS.
        // ADV-05: when the 42% fallback plate is active without frost/glass, composite stored wallpaper
        // luminance source-over the 42% plate so white desktops still get a high-contrast dark dot.
        {
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let px = pm.data_mut();
            let cy = ((plate_bottom - 3.5 + slide) * dpi).round() as i32;
            let r = (3.0 * dpi).round().max(1.0) as i32;
            let fb_plate = used_liquid_fallback_42.then_some(vt::COLOR_DOCK_FALLBACK_LIQUID_LIGHT);
            let effective_dark = if self.cfg.light_mode { false } else { self.system_dark };
            for it in self.items.iter_mut().filter(|i| i.size >= 0.5) {
                let cx = ((it.x + it.size / 2.0) * dpi).round() as i32;
                let dark = if is_hc_dark {
                    false
                } else if is_hc_light {
                    true
                } else if used_liquid_fallback_42 {
                    vt::dot_dark_on_with_fallback(
                        px,
                        (w as usize, h as usize),
                        (cx, cy),
                        r,
                        self.wall_dock_rgb,
                        fb_plate,
                    )
                } else {
                    dot_dark_on(px, w, h, cx, cy, r, it.dot_dark).unwrap_or(!effective_dark)
                };
                if dark != it.dot_dark {
                    it.dot_dark = dark;
                    only_backdrop = false;
                }
            }
        }
        // everything over the glass goes on its own layer, kept for frames where only the backdrop changed
        let mut over = self.over.take().filter(|o| (o.width(), o.height()) == (pw, ph)).or_else(|| Pixmap::new(pw.max(1), ph.max(1)));
        if let (false, Some(over)) = (only_backdrop, over.as_mut()) {
        over.fill(Color::TRANSPARENT);
        let mut pm = over.as_mut();
        if plate.is_some() {
            let mut paint = Paint::default();
            paint.anti_alias = true;
            let grad = |a: u8, b: u8| LinearGradient::new(
                Point::from_xy(0.0, pt), Point::from_xy(0.0, pt + phgt),
                vec![GradientStop::new(0.0, white(a)), GradientStop::new(1.0, white(b))],
                SpreadMode::Pad, Transform::identity(),
            );
            // macOS edge: a faint dark outline for separation, and a thin light rim just inside it,
            // brightest along the top like light catching glass
            let hair = Stroke { width: 1.0 / dpi as f32, ..Default::default() };
            if is_hc {
                let hc_bd = if is_hc_dark { vt::COLOR_HC_DARK_BORDER } else { vt::COLOR_HC_LIGHT_BORDER };
                let hc_stroke = Stroke { width: vt::HC_BORDER_WIDTH_DIP, ..Default::default() };
                if let Some(edge) = gfx::rrect(pl, pt, pwid, phgt, RADIUS as f32) {
                    paint.set_color(vt::rgba8_to_bgra_color(hc_bd));
                    pm.stroke_path(&edge, &paint, &hc_stroke, base, None);
                }
            } else if used_liquid_fallback_42 {
                let hc = vt::COLOR_DOCK_FALLBACK_HAIRLINE_LIGHT;
                if let Some(edge) = gfx::rrect(pl, pt, pwid, phgt, RADIUS as f32) {
                    paint.set_color(vt::rgba8_to_bgra_color(hc));
                    pm.stroke_path(&edge, &paint, &hair, base, None);
                }
                if pwid > 48.0 {
                    let spec = vt::COLOR_DOCK_FALLBACK_SPEC_LIGHT;
                    let mut pb = PathBuilder::new();
                    pb.move_to(pl + 20.0, pt + 0.8);
                    pb.line_to(pl + pwid - 20.0, pt + 0.8);
                    if let Some(sp) = pb.finish() {
                        let mut sp_paint = Paint { anti_alias: true, ..Default::default() };
                        sp_paint.set_color(vt::rgba8_to_bgra_color(spec));
                        let st = Stroke { width: 1.0, line_cap: tiny_skia::LineCap::Round, ..Default::default() };
                        pm.stroke_path(&sp, &sp_paint, &st, base, None);
                    }
                }
            } else {
                if let Some(edge) = gfx::rrect(pl, pt, pwid, phgt, RADIUS as f32) {
                    let mut dark = Paint::default();
                    dark.anti_alias = true;
                    dark.set_color(Color::from_rgba8(0, 0, 0, 0x38));
                    pm.stroke_path(&edge, &dark, &hair, base, None);
                }
                let inset = 1.0 / dpi as f32;
                if let (Some(g), Some(rim)) = (grad(0x6B, 0x2E), gfx::rrect(pl + inset, pt + inset, pwid - inset * 2.0, phgt - inset * 2.0, RADIUS as f32 - inset)) {
                    paint.shader = g;
                    pm.stroke_path(&rim, &paint, &hair, base, None);
                }
            }
        }
        for &sx in &self.seps {
            let dh = (phgt - 22.0).min(crate::visual_tokens::DOCK_DIVIDER_HEIGHT_DIP).max(16.0);
            if let Some(r) = Rect::from_xywh(sx as f32, pt + (phgt - dh) / 2.0, crate::visual_tokens::DOCK_DIVIDER_WIDTH_DIP, dh) {
                let mut paint = Paint::default();
                paint.set_color(if self.system_dark { white(0x3D) } else { Color::from_rgba8(0, 0, 0, 0x38) });
                pm.fill_rect(r, &paint, base, None);
            }
        }

        // the dragged icon is drawn last so it floats over its neighbours
        let order: Vec<usize> = {
            let mut v: Vec<usize> = (0..self.items.len()).collect();
            if let Some(k) = &pressed_key {
                if let Some(p) = v.iter().position(|&i| &self.items[i].key == k) {
                    let x = v.remove(p);
                    v.push(x);
                }
            }
            v
        };
        let mut badges_to_draw = Vec::new();
        for &idx in &order {
            let it = &self.items[idx];
            if it.size < 0.5 {
                continue;
            }
            let is_pressed = pressed_key.as_deref() == Some(it.key.as_str());
            let bounce = {
                // same as bounce_of, inlined: self is partly borrowed
                if it.attention_bounce {
                    let cur = it.bounce_t % ATTENTION_CYCLE;
                    if cur < ATTENTION_HOP { b * 0.9 * (std::f64::consts::PI * cur / ATTENTION_HOP).sin() } else { 0.0 }
                } else if it.bounce_t > 0.0 {
                    b * 0.55 * (std::f64::consts::PI * (it.bounce_t % LAUNCH_PERIOD) / LAUNCH_PERIOD).sin().abs()
                } else {
                    0.0
                }
            };
            let ix = if is_pressed && self.dragging { self.drag_x - it.size / 2.0 } else { it.x };
            let iy = plate_bottom - PAD - it.size - bounce;
            let opacity = if is_pressed {
                if self.dragging { if self.drag_out { 0.45 } else { 0.9 } } else { 0.6 }
            } else {
                (it.presence * 1.3).min(1.0)
            };
            if let Some(ic) = &it.icon {
                let s = (it.size / ic.height() as f64) as f32;
                let tf = base.pre_translate(ix as f32, iy as f32).pre_scale(s, s);
                let pp = PixmapPaint { opacity: opacity as f32, quality: FilterQuality::Bilinear, ..Default::default() };
                pm.draw_pixmap(0, 0, ic.as_ref().as_ref(), &pp, tf, None);
            }
            let a = it.dot * it.presence;
            if a > 0.01 {
                // DSG-M01 + ADV-05: 4 DIP running dot + adaptive 1.0 DIP halo for translucent glass legibility.
                let focused = it.wins.iter().any(|w| w.hwnd == self.last_app);
                let dot_x = (ix + it.size / 2.0) as f32;
                let dot_y = (plate_bottom - 5.0) as f32;
                let dot_r = vt::DOCK_RUNNING_DOT_DIP / 2.0;
                if !is_hc {
                    if let Some(hc) = PathBuilder::from_circle(dot_x, dot_y, dot_r + vt::MENUBAR_HALO_RADIUS_DIP) {
                        let halo_rgba = if it.dot_dark {
                            vt::COLOR_MENUBAR_HALO_DARK_INK
                        } else {
                            vt::COLOR_MENUBAR_HALO_LIGHT_INK
                        };
                        let mut hp = Paint { anti_alias: true, ..Default::default() };
                        hp.set_color(vt::rgba8_to_bgra_color_alpha(halo_rgba, (halo_rgba[3] as f64 * a) as u8));
                        pm.fill_path(&hc, &hp, FillRule::Winding, base, None);
                    }
                }
                if let Some(c) = PathBuilder::from_circle(dot_x, dot_y, dot_r) {
                    let mut paint = Paint::default();
                    paint.anti_alias = true;
                    if is_hc_dark {
                        paint.set_color(vt::rgba8_to_bgra_color_alpha(vt::COLOR_HC_DARK_FOCUS, (255.0 * a) as u8));
                    } else if is_hc_light {
                        paint.set_color(vt::rgba8_to_bgra_color_alpha(vt::COLOR_HC_LIGHT_FOCUS, (255.0 * a) as u8));
                    } else if focused {
                        paint.set_color(Color::from_rgba8(0xFF, 0x84, 0x0A, (255.0 * a) as u8)); // BGRA #0A84FF
                    } else if it.dot_dark {
                        paint.set_color(Color::from_rgba8(0x1E, 0x1C, 0x1C, (0xE6 as f64 * a) as u8)); // BGRA #1C1C1E
                    } else {
                        paint.set_color(Color::from_rgba8(0xF7, 0xF5, 0xF5, (0xF2 as f64 * a) as u8)); // BGRA #F5F5F7
                    }
                    pm.fill_path(&c, &paint, FillRule::Winding, base, None);
                }
            }
            if it.badge > 0 {
                badges_to_draw.push((idx, ix, iy, opacity));
            }
        }

        // badges over every icon (a neighbour's corner overlaps them), under the label
        for (idx, ix, iy, op) in badges_to_draw {
            let it = &self.items[idx];
            let Some((_, txt)) = &it.badge_text else { continue };
            let s = it.size / b; // scaled with the icon
            let h = badge_h * s;
            let text_scale = s / self.cfg.magnify; // text was rasterized for the fully magnified size
            let (tw, th) = (txt.width() as f64 / dpi * text_scale, txt.height() as f64 / dpi * text_scale);
            let bw = (tw + 2.0 * 0.26 * h).max(h);
            let bx = ix + it.size * 0.94 - bw * 0.72;
            let by = iy + it.size * 0.05 - h * 0.32;
            if let Some(pill) = gfx::rrect(bx as f32, by as f32, bw as f32, h as f32, (h / 2.0) as f32) {
                let mut paint = Paint::default();
                paint.anti_alias = true;
                // soft shadow: a slightly bigger, faint dark pill one pixel down
                if let Some(sh) = gfx::rrect((bx - 0.5) as f32, (by + 0.5) as f32, (bw + 1.0) as f32, (h + 1.0) as f32, (h / 2.0 + 0.5) as f32) {
                    paint.set_color(Color::from_rgba8(0, 0, 0, (0x30 as f64 * op) as u8));
                    pm.fill_path(&sh, &paint, FillRule::Winding, base, None);
                }
                paint.set_color(Color::from_rgba8(0x3A, 0x45, 0xFF, (255.0 * op) as u8)); // BGRA #FF453A (DSG-M01)
                pm.fill_path(&pill, &paint, FillRule::Winding, base, None);
            }
            let tx = bx + (bw - tw) / 2.0;
            let ty = by + (h - th) / 2.0 - h * 0.02;
            let k = (text_scale / dpi) as f32; // pixmap pixels → DIPs, then to the badge's scale
            let tf = base.pre_translate(tx as f32, ty as f32).pre_scale(k, k);
            let pp = PixmapPaint { opacity: op as f32, quality: FilterQuality::Bilinear, ..Default::default() };
            pm.draw_pixmap(0, 0, txt.as_ref(), &pp, tf, None);
        }

        // tooltip pill above the hovered icon (DSG-M02: #1C1C1FF2, H=26 DIP, r=13 DIP, pad_x=12 DIP, offset +12 DIP)
        if let (Some(i), Some((_, txt))) = (self.hovered, &self.label) {
            let it = &self.items[i];
            let lw = txt.width() as f64 / dpi + 2.0 * crate::visual_tokens::DOCK_TOOLTIP_PAD_X_DIP as f64;
            let lh = (txt.height() as f64 / dpi + 10.0).max(crate::visual_tokens::DOCK_TOOLTIP_HEIGHT_DIP as f64);
            let lx = (it.x + it.size * it.wide / 2.0 - lw / 2.0).clamp(8.0, (self.win_w - lw - 8.0).max(8.0));
            self.label_at = (lx, plate_bottom - PAD - it.size - lh - crate::visual_tokens::DOCK_TOOLTIP_OFFSET_DIP as f64, lw, lh);
        }
        if self.label_alpha > 0.01 {
            if let Some((_, txt)) = &self.label {
                let (lx, ly, lw, lh) = self.label_at;
                let la = self.label_alpha;
                let pill_r = (lh as f32 / 2.0).min(crate::visual_tokens::DOCK_TOOLTIP_RADIUS_DIP);
                if let Some(bg) = gfx::rrect(lx as f32, ly as f32, lw as f32, lh as f32, pill_r) {
                    let mut paint = Paint::default();
                    paint.anti_alias = true;
                    paint.set_color(Color::from_rgba8(0x1F, 0x1C, 0x1C, (0xF2 as f64 * la) as u8)); // BGRA #1C1C1FF2
                    pm.fill_path(&bg, &paint, FillRule::Winding, base, None);
                    paint.set_color(white((0x29 as f64 * la) as u8)); // rgba(255,255,255,0.16)
                    pm.stroke_path(&bg, &paint, &Stroke { width: 1.0, ..Default::default() }, base, None);
                }
                let ty = ly + (lh - txt.height() as f64 / dpi) / 2.0;
                let tf = Transform::from_translate(((lx + crate::visual_tokens::DOCK_TOOLTIP_PAD_X_DIP as f64) * dpi).round() as f32, ((ty + slide) * dpi).round() as f32);
                pm.draw_pixmap(0, 0, txt.as_ref(), &PixmapPaint { opacity: la as f32, ..Default::default() }, tf, None);
            }
        }

        // Auto-hide bottom edge handle (96×2 DIP, r=1 DIP, bottom=2 DIP, 1.0 DIP halo, M-D3a/b).
        // Drawn in un-slid window coordinates so it stays anchored at the bottom monitor edge while hidden.
        if !self.hidden && self.cfg.effective_auto_hide_mode().is_enabled() && self.hide > 0.75 {
            let ha = ((self.hide - 0.75) / 0.25).clamp(0.0, 1.0);
            let hw = vt::DOCK_EDGE_HANDLE_W_DIP;
            let hh = vt::DOCK_EDGE_HANDLE_H_DIP;
            let hr = vt::DOCK_EDGE_HANDLE_R_DIP;
            let hx = ((self.win_w as f32 - hw) * 0.5).max(0.0);
            let hy = (self.win_h as f32 - vt::DOCK_EDGE_HANDLE_BOTTOM_DIP - hh).max(0.0);
            let unslid = Transform::from_scale(dpi as f32, dpi as f32);
            let bg_is_light = self
                .wall_dock_rgb
                .map(|rgb| vt::wcag_relative_luminance_rgb(rgb[0], rgb[1], rgb[2]) >= vt::WCAG_LUMINANCE_EQ as f64)
                .unwrap_or(!self.system_dark);
            let (fill_rgba, halo_opt) = if is_hc_dark {
                (vt::COLOR_HC_DARK_BORDER, None)
            } else if is_hc_light {
                (vt::COLOR_HC_LIGHT_BORDER, None)
            } else if edge_hovered {
                (vt::COLOR_DOCK_EDGE_HOVER_FILL, Some(vt::COLOR_DOCK_EDGE_HOVER_HALO))
            } else if bg_is_light {
                (vt::COLOR_DOCK_EDGE_LIGHT_FILL, Some(vt::COLOR_DOCK_EDGE_LIGHT_HALO))
            } else {
                (vt::COLOR_DOCK_EDGE_DARK_FILL, Some(vt::COLOR_DOCK_EDGE_DARK_HALO))
            };
            if let Some(hcol) = halo_opt {
                if let Some(hp_path) = gfx::rrect(hx - 1.0, hy - 1.0, hw + 2.0, hh + 2.0, hr + 1.0) {
                    let mut hp = Paint { anti_alias: true, ..Default::default() };
                    hp.set_color(vt::rgba8_to_bgra_color_alpha(hcol, (hcol[3] as f64 * ha).round() as u8));
                    pm.fill_path(&hp_path, &hp, FillRule::Winding, unslid, None);
                }
            }
            if let Some(pill) = gfx::rrect(hx, hy, hw, hh, hr) {
                let mut fp = Paint { anti_alias: true, ..Default::default() };
                fp.set_color(vt::rgba8_to_bgra_color_alpha(fill_rgba, (fill_rgba[3] as f64 * ha).round() as u8));
                pm.fill_path(&pill, &fp, FillRule::Winding, unslid, None);
            }
        }

        }
        if let Some(o) = &over {
            gfx::over_sparse(pm.data_mut(), o.data());
        }
        self.over = over;
        surface.present(self.hwnd, (win_x * dpi).round() as i32, (win_y * dpi).round() as i32);
    }

    // -------------------------------------------------------------- events

    pub fn on_foreground(&mut self, h: HWND) {
        if !h.0.is_null() {
            self.last_app = h;
            let hv = h.0 as isize;
            self.attention_hwnds.remove(&hv);
            if self.display.primary {
                let fg = self.effective_foreground_hwnd();
                if let Some(mut snap) = self.last_snapshot.clone() {
                    snap.foreground_hwnd = fg;
                    for w in &mut snap.windows {
                        let min = unsafe { IsIconic(HWND(w.hwnd as *mut _)).as_bool() };
                        w.is_minimized = min;
                        w.is_foreground = fg == Some(w.hwnd) && !min;
                        if w.hwnd == hv {
                            w.attention = false;
                        }
                    }
                    self.commit_running_snapshot(snap);
                }
            }
            self.update_badges();
        }
    }

    pub fn handle(&mut self, e: DockEv) -> Option<Act> {
        match e {
            DockEv::Wake => self.wake(),
            DockEv::Down => self.on_down(),
            DockEv::Up => return self.on_up(),
            DockEv::RightUp => return self.context_menu(),
            DockEv::Refresh => {
                let dark = crate::sysctl::system_dark();
                if self.system_dark != dark {
                    self.system_dark = dark;
                    self.drawn.clear();
                    self.wake();
                }
                if self.display.primary && self.cfg.hide_taskbar {
                    taskbar::keep_hidden();
                }
                if !self.is_actively_hidden() {
                    crate::ensure_no_activate(self.hwnd);
                    self.refresh(false);
                    // safety net for window changes no event told us about
                    ev(self.hwnd, DockEv::BackdropRecheck);
                }
            }
            DockEv::ShellWindowChanged => {
                if !self.is_actively_hidden() {
                    self.refresh(false);
                }
            }
            DockEv::Toasts => self.poll_toasts(),
            DockEv::DragFiles(on) => {
                self.drag_files = on;
                if !on {
                    crate::dropfiles::set_zones(self.hwnd, Vec::new());
                }
                self.wake();
            }
            DockEv::DropFiles(files, x, y) => self.drop_files(&files, x, y),
            DockEv::FanPick(v) => {
                let h = HWND(v as *mut _);
                if !unsafe { IsWindow(h) }.as_bool() {
                    return None;
                }
                // a minimized one comes back out of the icon with the genie; one on screen just comes forward
                if unsafe { IsIconic(h) }.as_bool() {
                    return Some(Act::Restore { front: h, minimized: vec![h] });
                }
                shell::activate(h);
            }
            DockEv::CancelCapture => {
                if self.pressed.is_some() || self.dragging || self.drag_out {
                    self.pressed = None;
                    self.dragging = false;
                    self.drag_out = false;
                    self.wake();
                }
            }
            DockEv::Edge => {
                if self.hidden || self.cfg.effective_auto_hide_mode().is_enabled() {
                    let mut pt = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut pt);
                    }
                    let near = self.display.near_bottom_edge(pt);
                    if near != self.edge_poll_fast {
                        self.edge_poll_fast = near;
                        let ms = if near { vt::DOCK_EDGE_POLL_NEAR_MS } else { vt::DOCK_EDGE_POLL_IDLE_MS };
                        unsafe {
                            SetTimer(self.hwnd, TIMER_EDGE, ms, None);
                        }
                        if !self.is_actively_hidden() && self.hide > 0.75 {
                            self.wake();
                        }
                    }
                    if self.hidden && !self.fullscreen_revealed {
                        if self.display.at_bottom(pt) {
                            self.reveal_fullscreen(0.8);
                        }
                    } else {
                        if self.hidden && self.display.at_bottom(pt) && self.hide > 0.0 {
                            self.reassert_topmost();
                        }
                        let smart_clear = !self.hidden
                            && matches!(self.cfg.effective_auto_hide_mode(), AutoHideMode::Smart)
                            && !self.foreground_occludes_dock();
                        if (self.hide > 0.0 && (self.display.at_bottom(pt) || smart_clear))
                            || (self.hide < 1.0 && !self.awake)
                        {
                            self.wake();
                        }
                    }
                }
            }
            DockEv::Wallpaper => {
                // Windows says so as the new wallpaper starts to fade in: what is drawn now is still mostly the
                // old one, so look again a few times while it settles
                gfx::forget_desktop();
                self.load_frost();
                self.wall_settle = 4;
                unsafe { SetTimer(self.hwnd, TIMER_WALLPAPER_SETTLE, 700, None) };
            }
            DockEv::WallpaperSettle => {
                gfx::forget_desktop();
                let _ = self.reload_frost_if_changed();
                self.wall_settle = self.wall_settle.saturating_sub(1);
                if self.wall_settle == 0 {
                    unsafe { let _ = KillTimer(self.hwnd, TIMER_WALLPAPER_SETTLE); }
                }
            }
            DockEv::WallpaperCheck => {
                // a render of the desktop takes ~40 ms: not while the dock is animating, or hidden
                if !self.is_actively_hidden() && !self.awake && self.reload_frost_if_changed() {
                    // the desktop changed without a word (slideshow, Spotlight): tell the menu bar and widgets,
                    // and the other docks, as Windows would have
                    tell_wallpaper_changed(self.hwnd);
                }
            }
            DockEv::Backdrop(layout) => {
                if layout {
                    self.bd_due.1 = true;
                } else {
                    self.bd_due.0 = true;
                }
                let wait = self.bd_last + 1.0 / BACKDROP_FPS - self.clock.elapsed().as_secs_f64();
                if wait <= 0.0 {
                    self.backdrop_tick();
                } else if !self.bd_timer {
                    // until the timer fires, the capture thread posts nothing more (its pending flag stays set)
                    self.bd_timer = true;
                    unsafe { SetTimer(self.hwnd, TIMER_BACKDROP, (wait * 1000.0).ceil() as u32, None) };
                }
            }
            DockEv::BackdropRecheck => {
                let actively_hidden = self.is_actively_hidden();
                let changed = self
                    .backdrop
                    .as_mut()
                    .filter(|_| self.cfg.live_glass && !actively_hidden)
                    .is_some_and(|b| b.update(b.region()));
                self.sync_backdrop_poll_timer();
                if changed {
                    self.backdrop_gen += 1;
                    self.wake();
                }
            }
            DockEv::BackdropPoll => {
                if !self.is_actively_hidden() && self.cfg.live_glass {
                    if let Some(b) = self.backdrop.as_mut() {
                        b.poll();
                    }
                }
            }
            DockEv::BackdropTick => {
                self.bd_timer = false;
                self.backdrop_tick();
            }
            DockEv::BackdropReady => {
                let actively_hidden = self.is_actively_hidden();
                let changed = self
                    .backdrop
                    .as_mut()
                    .filter(|_| self.cfg.live_glass)
                    .is_some_and(|b| b.take() && !actively_hidden);
                self.sync_backdrop_poll_timer();
                if changed {
                    self.backdrop_gen += 1;
                    self.wake();
                }
            }
            DockEv::Flash(h) => self.wants_attention(HWND(h as *mut _)),
            // Windows sends a burst while monitors come and go: settle first
            DockEv::DisplayChanged => unsafe {
                SetTimer(self.hwnd, TIMER_DISPLAY, 400, None);
            },
            DockEv::DisplaySettled => {
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_DISPLAY);
                }
                self.apply_display();
            }
            DockEv::AppBar(ABN_POSCHANGED, _) => {
                if !self.cfg.auto_hide {
                    self.reserve();
                }
            }
            DockEv::AppBar(ABN_FULLSCREENAPP, _) => return Some(Act::Fullscreen),
            DockEv::AppBar(..) => {}
        }
        None
    }
}

/// What the shell worker found for the Trash and Downloads tiles.
#[derive(Default)]
struct ShellTiles {
    gen: u64,
    downloads: Option<String>,
    downloads_icon: Option<Pixmap>,
    trash_icon: Option<Pixmap>,
}

struct TileState {
    /// (configured Downloads folder, icon px) of the last request
    key: Option<(Option<String>, u32)>,
    busy: bool,
    done: Option<Instant>,
    last: Option<ShellTiles>,
}

static TILES: Mutex<TileState> = Mutex::new(TileState { key: None, busy: false, done: None, last: None });

/// The Trash and Downloads tiles, resolved on a worker thread. The Downloads folder can be on a drive that is gone or
/// on a network share, where even the existence check stalls for seconds, and the dock's refresh runs on the UI
/// thread every 700 ms: that froze 0.6.3 on 6 Dec 2026 (hang.log: Dock::refresh → Path::is_dir). A new lookup starts
/// when the last answer is older than `max_age` or was for another folder or icon size, never two at once, so a
/// stuck one only keeps the old answer. Returns the newest answer when it is newer than `seen`. `wait` (the first
/// refresh) waits up to 300 ms so the tiles are there from the start.
fn shell_tiles(configured: Option<String>, px: u32, max_age: Duration, seen: u64, wait: bool) -> Option<ShellTiles> {
    let lock = || TILES.lock().unwrap_or_else(|e| e.into_inner());
    {
        let mut t = lock();
        let key = (configured.clone(), px);
        let stale = t.key.as_ref() != Some(&key) || t.done.is_none_or(|d| d.elapsed() >= max_age);
        if stale && !t.busy {
            t.busy = true;
            t.key = Some(key);
            // each part is published as soon as it is known, so a stalled Downloads drive cannot hold up the Trash
            fn publish(f: impl FnOnce(&mut ShellTiles)) {
                let mut t = TILES.lock().unwrap_or_else(|e| e.into_inner());
                let mut l = t.last.take().unwrap_or_default();
                l.gen += 1;
                f(&mut l);
                t.last = Some(l);
            }
            crate::winrust_adapter::spawn_guarded("shell-tiles", std::panic::AssertUnwindSafe(move || {
                struct BusyReset;
                impl Drop for BusyReset {
                    fn drop(&mut self) {
                        let mut t = TILES.lock().unwrap_or_else(|e| e.into_inner());
                        t.busy = false;
                        t.done = Some(Instant::now());
                    }
                }
                let _reset = BusyReset;
                let _com = crate::hang::ComGuard::init_sta();
                let trash_icon = shell::icon(TRASH, px);
                publish(|l| l.trash_icon = trash_icon);
                let downloads = configured.filter(|d| std::path::Path::new(d).is_dir()).or_else(downloads_dir);
                let downloads_icon = downloads.as_deref().and_then(|d| shell::icon(d, px));
                publish(|l| {
                    l.downloads = downloads;
                    l.downloads_icon = downloads_icon;
                });
            }));
        }
    }
    let end = Instant::now() + Duration::from_millis(if wait { 40 } else { 0 });
    loop {
        {
            let t = lock();
            if !t.busy || Instant::now() >= end {
                let l = t.last.as_ref().filter(|l| l.gen != seen)?;
                return Some(ShellTiles { gen: l.gen, downloads: l.downloads.clone(), downloads_icon: l.downloads_icon.clone(), trash_icon: l.trash_icon.clone() });
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Makes the next refresh look the tiles up again (after emptying the Recycle Bin).
fn shell_tiles_stale() {
    TILES.lock().unwrap_or_else(|e| e.into_inner()).done = None;
}

/// The user's Downloads folder (FOLDERID_Downloads, so a moved folder is found too).
fn downloads_dir() -> Option<String> {
    use windows::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Downloads, KNOWN_FOLDER_FLAG(0), None) {
            let s = p.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const std::ffi::c_void));
            if let Some(s) = s.filter(|s| std::path::Path::new(s).is_dir()) {
                return Some(s);
            }
        }
        let s = format!("{}\\Downloads", std::env::var("USERPROFILE").ok()?);
        std::path::Path::new(&s).is_dir().then_some(s)
    }
}

/// Whether the running dot centred at (cx, cy) should be dark, from the glass under it in a BGRA premultiplied
/// buffer w x h (a 3-row band 2r+1 wide). None where nothing opaque is under it. ~0.49 is where both dots stand
/// out equally; the gap around it (was_dark) keeps a dot from flickering over a moving backdrop.
fn dot_dark_on(px: &[u8], w: i32, h: i32, cx: i32, cy: i32, r: i32, was_dark: bool) -> Option<bool> {
    let (mut sum, mut n) = (0.0, 0);
    for y in (cy - 1).max(0)..=(cy + 1).min(h - 1) {
        for x in (cx - r).max(0)..=(cx + r).min(w - 1) {
            let i = (y * w + x) as usize * 4;
            let a = px[i + 3] as f64;
            if a >= 128.0 {
                sum += (0.0722 * px[i] as f64 + 0.7152 * px[i + 1] as f64 + 0.2126 * px[i + 2] as f64) / a;
                n += 1;
            }
        }
    }
    let l = (n > 0).then(|| sum / n as f64)?;
    Some(if was_dark { l > 0.45 } else { l > 0.53 })
}



#[cfg(test)]
mod dot_tests {
    #[test]
    fn running_dot_follows_the_glass_under_it() {
        let (w, h) = (40, 10);
        let fill = |b: u8, g: u8, r: u8, a: u8| (0..w * h).flat_map(|_| [b, g, r, a]).collect::<Vec<u8>>();
        let dark = |px: &[u8], was| super::dot_dark_on(px, w, h, 20, 5, 3, was);
        // light glass (issue #8: a pale wallpaper) gets the dark dot, dark glass the light one
        assert_eq!(dark(&fill(235, 235, 235, 255), false), Some(true));
        assert_eq!(dark(&fill(30, 30, 30, 255), true), Some(false));
        // premultiplied: half-transparent white still reads as white
        assert_eq!(dark(&fill(128, 128, 128, 128), false), Some(true));
        // green weighs most (BGRA): bright green is light, bright blue is not
        assert_eq!(dark(&fill(0, 220, 0, 255), false), Some(true));
        assert_eq!(dark(&fill(220, 0, 0, 255), false), Some(false));
        // mid grey near the switch point keeps whatever it was
        assert_eq!(dark(&fill(126, 126, 126, 255), true), Some(true));
        assert_eq!(dark(&fill(126, 126, 126, 255), false), Some(false));
        // nothing opaque under it: no opinion
        assert_eq!(dark(&fill(0, 0, 0, 0), false), None);
    }

    #[test]
    fn fallback_42_adv05_dot_contrast_and_halo() {
        let (w, h) = (40usize, 10usize);
        let pm_plate = crate::visual_tokens::rgba8_to_bgra_premultiplied(
            crate::visual_tokens::COLOR_DOCK_FALLBACK_LIQUID_DARK,
        );
        let bgra: Vec<u8> = (0..w * h).flat_map(|_| pm_plate).collect();
        // Raw alpha=0x6B (107 < 128) causes legacy dot_dark_on to return None, whereas ADV-05 helper resolves correctly.
        assert_eq!(super::dot_dark_on(&bgra, w as i32, h as i32, 20, 5, 3, false), None);
        assert!(crate::visual_tokens::dot_dark_on_with_fallback(
            &bgra,
            (w, h),
            (20, 5),
            3,
            Some([255, 255, 255]),
            Some(crate::visual_tokens::COLOR_DOCK_FALLBACK_LIQUID_DARK),
        ));
        assert!(!crate::visual_tokens::dot_dark_on_with_fallback(
            &bgra,
            (w, h),
            (20, 5),
            3,
            Some([0x0D, 0x13, 0x22]),
            Some(crate::visual_tokens::COLOR_DOCK_FALLBACK_LIQUID_DARK),
        ));
    }
}

#[cfg(test)]
mod display_tests {
    use super::*;

    #[test]
    #[ignore = "requires an interactive Windows desktop with an extended display"]
    fn secondary_window_lands_on_its_monitor() {
        use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL};
        use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
        let screens = crate::display::secondary();
        assert!(!screens.is_empty(), "connect a second monitor in Extend mode");
        for screen in screens {
            let hwnd = create_window();
            let mut cfg = Config::default();
            cfg.auto_hide = true;
            let mut dock = Dock::new(hwnd, cfg, screen);
            // Render while hidden (never show, register an AppBar or change user settings).
            dock.fit_window();
            dock.frame();
            let mut rect = windows::Win32::Foundation::RECT::default();
            unsafe { GetWindowRect(hwnd, &mut rect).unwrap(); }
            let actual = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) };
            assert_eq!(actual, screen.id);
            assert_eq!(rect.bottom, screen.rect.bottom);
            assert!(((rect.left + rect.right) - (screen.rect.left + screen.rect.right)).abs() <= 2);
            unsafe { DestroyWindow(hwnd).unwrap(); }
        }
    }
}

#[cfg(test)]
mod item_identity_tests {
    use super::{best_pinned_match, launcher_of, Item};
    use crate::shell::AppWindow;
    use windows::Win32::Foundation::HWND;

    fn item(key: &str, aumid: Option<&str>, exe: Option<&str>) -> Item {
        let mut item = Item::new(key.to_string(), key.to_string(), None, 1.0);
        item.aumid = aumid.map(str::to_string);
        item.exe = exe.map(str::to_string);
        if key.ends_with("brave-default") { item.profile_directory = Some("Default".into()); }
        if key.ends_with("brave-work") { item.profile_directory = Some("Profile 1".into()); }
        item
    }

    fn window(aumid: Option<&str>, exe: Option<&str>) -> AppWindow {
        AppWindow {
            hwnd: HWND::default(), pid: 1,
            exe: exe.map(str::to_string), aumid: aumid.map(str::to_string), window_aumid: aumid.map(str::to_string), profile_directory: None, title: String::new(),
        }
    }

    #[test]
    fn window_aumid_beats_shared_process_executable() {
        let items = [
            item("pin:brave-default", Some("Brave.Default"), Some(r"C:\\Brave\\brave.exe")),
            item("pin:brave-work", Some("Brave.Work"), Some(r"C:\\Brave\\brave.exe")),
        ];
        let mut work = window(Some("Brave.Default"), Some(r"C:\\Brave\\brave.exe"));
        work.window_aumid = Some("Brave.Default".into());
        work.profile_directory = Some("Profile 1".into());
        assert_eq!(best_pinned_match(&items, &work), Some(1));
        let mut default = window(Some("Brave.Default"), Some(r"C:\\Brave\\brave.exe"));
        default.profile_directory = Some("Default".into());
        assert_eq!(best_pinned_match(&items, &default), Some(0));
    }

    #[test]
    fn shared_executable_fallback_is_unpinned_when_identity_is_ambiguous() {
        let items = [
            item("pin:brave-default", Some("Brave.Default"), Some(r"C:\\Brave\\brave.exe")),
            item("pin:brave-work", Some("Brave.Work"), Some(r"C:\\Brave\\brave.exe")),
        ];
        assert_eq!(best_pinned_match(&items, &window(None, Some(r"C:\\Brave\\brave.exe"))), None);
    }

    #[test]
    fn profile_match_requires_same_executable_and_unambiguous_profile() {
        let mut different_app = window(None, Some(r"C:\\Other\\app.exe"));
        different_app.profile_directory = Some("Profile 1".into());
        let items = [
            item("pin:brave-default", None, Some(r"C:\\Brave\\brave.exe")),
            item("pin:brave-work", None, Some(r"C:\\Brave\\brave.exe")),
        ];
        assert_eq!(best_pinned_match(&items, &different_app), None);
        let mut work = window(None, Some(r"C:\\Brave\\brave.exe"));
        work.profile_directory = Some("Profile 1".into());
        assert_eq!(best_pinned_match(&items, &work), Some(1));
    }

    #[test]
    fn launcher_fallback_still_matches_squirrel_apps() {
        assert!(launcher_of(r"C:\\App\\Update.exe", r"C:\\App\\app-1.2.3\\App.exe"));
        assert!(!launcher_of(r"C:\\App\\Update.exe", r"C:\\Other\\App.exe"));
    }

    #[test]
    fn dock_dividers_separate_pinned_active_and_recycle_bin() {
        use super::apply_section_dividers;
        let trash = || {
            let mut t = Item::new("trash".into(), "Recycle Bin".into(), None, 1.0);
            t.trash = true;
            t
        };
        let sep_flags = |items: &[Item]| items.iter().map(|i| i.sep_before).collect::<Vec<_>>();

        // [pinned, pinned] | [active, active] | [trash]
        let mut both = vec![
            item("pin:a", None, None),
            item("pin:b", None, None),
            item("run:x", None, None),
            item("run:y", None, None),
            trash(),
        ];
        apply_section_dividers(&mut both, 2);
        assert_eq!(sep_flags(&both), vec![false, false, true, false, true]);

        // [pinned, pinned] | [trash] (no active apps -> single divider, no double divider)
        let mut pinned_only = vec![item("pin:a", None, None), item("pin:b", None, None), trash()];
        apply_section_dividers(&mut pinned_only, 2);
        assert_eq!(sep_flags(&pinned_only), vec![false, false, true]);

        // [active] | [trash] (no pinned apps)
        let mut active_only = vec![item("run:x", None, None), trash()];
        apply_section_dividers(&mut active_only, 0);
        assert_eq!(sep_flags(&active_only), vec![false, true]);

        // [trash] alone (no leading divider)
        let mut trash_only = vec![trash()];
        apply_section_dividers(&mut trash_only, 0);
        assert_eq!(sep_flags(&trash_only), vec![false]);
    }
}

/// Places dock dividers for `[pinned apps] | [active running apps] | [tail widgets / Recycle Bin]`,
/// avoiding double dividers when the active section is empty or leading dividers when nothing precedes Recycle Bin.
fn apply_section_dividers(items: &mut [Item], pinned_n: usize) {
    for it in items.iter_mut() {
        it.sep_before = false;
    }
    let Some(first_tail) = items.iter().position(|i| i.batteries || i.stack || i.trash) else {
        return;
    };
    if pinned_n > 0 && pinned_n < first_tail {
        items[pinned_n].sep_before = true;
    }
    if first_tail > 0 {
        items[first_tail].sep_before = true;
    }
}

/// Post the wallpaper-changed broadcast to MacDock's other windows (not `me`).
fn tell_wallpaper_changed(me: HWND) {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::Win32::Foundation::BOOL {
        let me = HWND(l.0 as *mut _);
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if h != me && pid == windows::Win32::System::Threading::GetCurrentProcessId() {
            let _ = PostMessageW(h, WM_SETTINGCHANGE, WPARAM(SPI_SETDESKWALLPAPER), LPARAM(0));
        }
        true.into()
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(me.0 as isize));
    }
}

#[cfg(test)]
mod apps_icon_tests {
    /// The drawn Apps icon as the dock shows it: target/apps_icon.png
    #[test]
    #[ignore]
    fn apps_icon_snapshot() {
        let t = crate::tile::make(&super::apps_icon().unwrap(), 128).unwrap();
        let path = format!(r"{}\target\apps_icon.png", env!("CARGO_MANIFEST_DIR"));
        assert!(crate::gfx::save_png(&path, t.width(), t.height(), t.data()));
    }
}
