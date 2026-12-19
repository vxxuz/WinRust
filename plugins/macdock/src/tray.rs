//! Notification-area host (`H-R1-02`, `ADR-002`).
//!
//! Default mode is **Safe Overflow**: MacDock NEVER creates a foreign `Shell_TrayWnd` window and
//! NEVER broadcasts `TaskbarCreated` storms to `explorer.exe` or WinUI/XAML hosts.
//!
//! Explicit opt-in legacy mode (`MACDOCK_LEGACY_TRAY_HOST=1`) remains hardened:
//! - Excludes self PID, `explorer.exe`, WinUI/XAML hosts, and Lively from `TaskbarCreated`.
//! - Never fights z-order with `TIMER_TOP` `HWND_TOPMOST`.
//! - Offloads COM `app_name` (`SHCreateItemFromParsingName`) and `icon_pixmap` out of `WM_COPYDATA`
//!   onto a dedicated STA worker (`tray-icon-worker`).
//! - Uses `try_borrow_mut()` + deferred stop + `RemovePropW("TaskbandHWND")` on teardown.
//! - Separates `IconTarget` snapshot from `HOST` borrow so `send_mouse_target` can never re-enter.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use windows::core::{w, GUID};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const ENV_LEGACY_TRAY_HOST: &str = "MACDOCK_LEGACY_TRAY_HOST";

/// Detached mouse-routing target copied out of `HOST` so `send_mouse_target` never holds `RefCell`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconTarget {
    pub hwnd: u32,
    pub uid: u32,
    pub callback: u32,
    pub version: u32,
}

pub struct Icon {
    pub hwnd: u32,
    pub uid: u32,
    pub guid: Option<GUID>,
    pub callback: u32,
    pub version: u32,
    pub hicon: u32,
    pub tip: String,
    /// the owning app's friendly name, for icons without a tooltip
    pub name: String,
    hidden: bool,
    deleted: bool,
    withdrawn_at: Option<Instant>,
    pub image: Option<Pixmap>,
    /// screen rect of its cell, for apps that anchor popups to the icon
    pub place: RECT,
}

// Keep the old cell during short hide/show and delete/add bursts.
const WITHDRAW_GRACE: Duration = Duration::from_secs(1);
const WM_TRAY_ASSET_READY: u32 = WM_APP + 19;

impl Icon {
    pub fn visible(&self, now: Instant) -> bool {
        self.image.is_some()
            && (self.active()
                || self
                    .withdrawn_at
                    .is_some_and(|at| now.duration_since(at) < WITHDRAW_GRACE))
    }

    pub fn active(&self) -> bool {
        !self.hidden && !self.deleted
    }

    pub fn target(&self) -> IconTarget {
        IconTarget {
            hwnd: self.hwnd,
            uid: self.uid,
            callback: self.callback,
            version: self.version,
        }
    }

    fn update_withdrawal(&mut self, was_visible: bool, now: Instant) {
        if self.active() {
            self.withdrawn_at = None;
        } else if was_visible && self.withdrawn_at.is_none() {
            self.withdrawn_at = Some(now);
        }
    }
}

struct Host {
    hwnd: HWND,
    icons: Vec<Icon>,
    notify: isize, // the flyout to wake on changes
}

struct AssetJob {
    host_hwnd: isize,
    notify_hwnd: isize,
    owner_hwnd: u32,
    uid: u32,
    hicon_copy: isize,
    need_name: bool,
}

struct AssetResult {
    owner_hwnd: u32,
    uid: u32,
    name: Option<String>,
    image: Option<Pixmap>,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

static STOP_DEFERRED: AtomicBool = AtomicBool::new(false);
static ASSET_RESULTS: OnceLock<Mutex<Vec<AssetResult>>> = OnceLock::new();
static ASSET_WORKER: OnceLock<mpsc::SyncSender<AssetJob>> = OnceLock::new();

const TIMER_GC: usize = 1;

/// Returns `true` when operating in the default Safe Overflow mode (no fake `Shell_TrayWnd`,
/// no `TaskbarCreated` broadcast).
pub fn is_safe_overflow_mode() -> bool {
    !is_legacy_host_enabled()
}

fn is_legacy_host_enabled() -> bool {
    std::env::var(ENV_LEGACY_TRAY_HOST)
        .ok()
        .is_some_and(|v| v.trim() == "1" || v.trim().eq_ignore_ascii_case("true"))
}

/// Safely opens Windows' native taskbar corner overflow or taskbar settings without creating a
/// foreign `Shell_TrayWnd` or broadcasting `TaskbarCreated`.
pub fn open_system_tray_overflow() {
    crate::shell::launch("ms-settings:taskbar");
}

fn taskbar_created() -> u32 {
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

/// Processes that MUST NEVER receive synthetic `TaskbarCreated` broadcasts even in legacy opt-in
/// mode: Explorer, WinUI/XAML shell hosts, Widgets, Search, Lively Wallpaper, and WinRust itself.
const DONT_TELL: &[&str] = &[
    "explorer.exe",
    "shellexperiencehost.exe",
    "shellhost.exe",
    "startmenuexperiencehost.exe",
    "widgets.exe",
    "widgetservice.exe",
    "applicationframehost.exe",
    "searchhost.exe",
    "lively.exe",
    "livelywpf.exe",
    "topbar.exe",
    "reshell.exe",
];

fn told(exe: Option<&str>) -> bool {
    let Some(exe) = exe else { return false };
    let name = exe
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(exe)
        .to_ascii_lowercase();
    !name.is_empty() && !DONT_TELL.contains(&name.as_str())
}

fn asset_queue() -> &'static Mutex<Vec<AssetResult>> {
    ASSET_RESULTS.get_or_init(|| Mutex::new(Vec::new()))
}

fn asset_worker() -> &'static mpsc::SyncSender<AssetJob> {
    ASSET_WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<AssetJob>(64);
        let _ = std::thread::Builder::new()
            .name("tray-icon-worker".into())
            .spawn(move || {
                crate::winrust_adapter::run_guarded("tray-icon-worker", || {
                    let _com = crate::hang::ComGuard::init_sta();
                    let mut sh = crate::shell::Shell::default();
                    while let Ok(job) = rx.recv() {
                        let name = if job.need_name {
                            let pid =
                                crate::shell::window_pid(HWND(job.owner_hwnd as usize as *mut _));
                            let exe = sh.process_info(pid).0;
                            exe.map(|e| crate::shell::friendly_name(Some(&e), None, ""))
                                .filter(|s| !s.is_empty())
                        } else {
                            None
                        };
                        let image = if job.hicon_copy != 0 {
                            let hicon = HICON(job.hicon_copy as *mut _);
                            let pm = crate::gfx::icon_pixmap(hicon, 32);
                            unsafe {
                                let _ = DestroyIcon(hicon);
                            }
                            pm
                        } else {
                            None
                        };
                        if name.is_some() || image.is_some() {
                            let mut q = asset_queue().lock().unwrap_or_else(|e| e.into_inner());
                            if q.len() < 128 {
                                q.push(AssetResult {
                                    owner_hwnd: job.owner_hwnd,
                                    uid: job.uid,
                                    name,
                                    image,
                                });
                            }
                            drop(q);
                            if job.host_hwnd != 0 {
                                unsafe {
                                    let _ = PostMessageW(
                                        HWND(job.host_hwnd as *mut _),
                                        WM_TRAY_ASSET_READY,
                                        WPARAM(0),
                                        LPARAM(job.notify_hwnd),
                                    );
                                }
                            }
                        }
                    }
                });
            });
        tx
    })
}

/// Ask eligible non-shell apps to re-register icons (LEGACY OPT-IN MODE ONLY).
fn broadcast() {
    struct S {
        shell: crate::shell::Shell,
        msg: u32,
        self_pid: u32,
        explorer_pid: Option<u32>,
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> windows::Win32::Foundation::BOOL {
        let s = &mut *(lp.0 as *mut S);
        let pid = crate::shell::window_pid(h);
        if pid == 0 || pid == s.self_pid || Some(pid) == s.explorer_pid {
            return true.into();
        }
        if told(s.shell.process_info(pid).0.as_deref()) {
            let _ = SendNotifyMessageW(h, s.msg, WPARAM(0), LPARAM(0));
        }
        true.into()
    }
    let msg = taskbar_created();
    if msg == 0 {
        return;
    }
    let mut s = S {
        shell: crate::shell::Shell::default(),
        msg,
        self_pid: std::process::id(),
        explorer_pid: crate::taskbar::explorer_pid(),
    };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut S as isize));
    }
}

pub fn running() -> bool {
    HOST.with(|h| h.try_borrow().map(|h| h.is_some()).unwrap_or(true))
}

pub fn owns_window(hwnd: HWND) -> bool {
    HOST.with(|cell| {
        cell.try_borrow()
            .ok()
            .is_some_and(|h| h.as_ref().is_some_and(|h| h.hwnd == hwnd))
    })
}

/// Start tray hosting. In default Safe Overflow mode, returns `false` cleanly without creating a
/// synthetic `Shell_TrayWnd` or broadcasting `TaskbarCreated`.
pub fn start(notify: isize) -> bool {
    if is_safe_overflow_mode() {
        return false;
    }
    if running() {
        HOST.with(|h| {
            if let Ok(mut h) = h.try_borrow_mut() {
                if let Some(h) = h.as_mut() {
                    h.notify = notify;
                }
            }
        });
        return true;
    }
    unsafe {
        if crate::taskbar::explorer_taskbar().is_none() {
            return false;
        }
        let Ok(hinst) = GetModuleHandleW(None) else {
            return false;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("Shell_TrayWnd"),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("Shell_TrayWnd"),
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        ) else {
            return false;
        };
        crate::winrust_adapter::apply_scoped_uipi_tray(hwnd, taskbar_created());
        let stored = HOST.with(|h| {
            if let Ok(mut cell) = h.try_borrow_mut() {
                *cell = Some(Host { hwnd, icons: Vec::new(), notify });
                true
            } else {
                false
            }
        });
        if !stored {
            let _ = RemovePropW(hwnd, w!("TaskbandHWND"));
            let _ = DestroyWindow(hwnd);
            return false;
        }
        // GC & dead-flyout check only (no HWND_TOPMOST fighting).
        SetTimer(hwnd, TIMER_GC, 500, None);
        broadcast();
    }
    true
}

pub fn stop() {
    let host = HOST.with(|h| match h.try_borrow_mut() {
        Ok(mut cell) => cell.take(),
        Err(_) => {
            STOP_DEFERRED.store(true, Ordering::Release);
            None
        }
    });
    if let Some(h) = host {
        STOP_DEFERRED.store(false, Ordering::Release);
        unsafe {
            let _ = KillTimer(h.hwnd, TIMER_GC);
            let _ = RemovePropW(h.hwnd, w!("TaskbandHWND"));
            let _ = DestroyWindow(h.hwnd);
        }
        broadcast();
    }
}

fn flush_deferred_stop() {
    if STOP_DEFERRED.swap(false, Ordering::AcqRel) {
        stop();
    }
}

/// Run `f` over the icon vector (re-entrancy safe).
pub fn with_icons<R>(f: impl FnOnce(Option<&mut Vec<Icon>>) -> R) -> R {
    let res = HOST.with(|h| match h.try_borrow_mut() {
        Ok(mut h) => f(h.as_mut().map(|h| &mut h.icons)),
        Err(_) => f(None),
    });
    flush_deferred_stop();
    res
}

fn wstr(b: &[u8], off: usize, chars: usize) -> String {
    let end = (off + chars * 2).min(b.len());
    let v: Vec<u16> = b[off.min(end)..end]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&c| c != 0)
        .collect();
    String::from_utf16_lossy(&v)
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4)
        .and_then(|s| s.try_into().ok())
        .map(u32::from_le_bytes)
        .unwrap_or(0)
}

fn guid_at(b: &[u8], o: usize) -> Option<GUID> {
    let s = b.get(o..o + 16)?;
    let g = GUID::from_values(
        u32::from_le_bytes(s[0..4].try_into().ok()?),
        u16::from_le_bytes(s[4..6].try_into().ok()?),
        u16::from_le_bytes(s[6..8].try_into().ok()?),
        s[8..16].try_into().ok()?,
    );
    (g != GUID::zeroed()).then_some(g)
}

fn enqueue_asset_job(host: &Host, owner_hwnd: u32, uid: u32, hicon_raw: u32, need_name: bool) {
    let hicon_copy = if hicon_raw != 0 {
        unsafe { CopyIcon(HICON(hicon_raw as usize as *mut _)) }
            .map(|h| h.0 as isize)
            .unwrap_or(0)
    } else {
        0
    };
    if !need_name && hicon_copy == 0 {
        return;
    }
    if asset_worker()
        .try_send(AssetJob {
            host_hwnd: host.hwnd.0 as isize,
            notify_hwnd: host.notify,
            owner_hwnd,
            uid,
            hicon_copy,
            need_name,
        })
        .is_err()
        && hicon_copy != 0
    {
        unsafe {
            let _ = DestroyIcon(HICON(hicon_copy as *mut _));
        }
    }
}

/// Shell_NotifyIcon arriving as WM_COPYDATA (dwData 1).
/// Performs ZERO COM / `SHCreateItemFromParsingName` / GDI icon rasterization on the message thread.
fn on_notify(host: &mut Host, b: &[u8]) -> bool {
    if crate::winrust_adapter::validate_tray_copydata(1, b).is_err() {
        return false;
    }
    let msg = u32_at(b, 4);
    let n = &b[8..];
    let (hwnd, uid, flags) = (u32_at(n, 4), u32_at(n, 8), u32_at(n, 12));
    let guid = if flags & 0x20 != 0 { guid_at(n, 936) } else { None };
    let pos = host.icons.iter().position(|i| match (guid, i.guid) {
        (Some(g), Some(ig)) => g == ig,
        _ => i.hwnd == hwnd && i.uid == uid,
    });
    let now = Instant::now();
    match msg {
        0 | 1 => {
            let (i, is_new) = match pos {
                Some(p) => (p, false),
                None => {
                    host.icons.push(Icon {
                        hwnd,
                        uid,
                        guid,
                        callback: 0,
                        version: 0,
                        hicon: 0,
                        tip: String::new(),
                        name: String::new(),
                        hidden: false,
                        deleted: false,
                        withdrawn_at: None,
                        image: None,
                        place: RECT::default(),
                    });
                    (host.icons.len() - 1, true)
                }
            };
            let mut need_hicon = 0u32;
            {
                let ic = &mut host.icons[i];
                let was_visible = ic.visible(now);
                if ic.deleted {
                    if msg != 0 {
                        return false;
                    }
                    ic.deleted = false;
                    ic.hidden = false;
                    ic.callback = 0;
                    ic.version = 0;
                    ic.tip.clear();
                }
                if msg == 0 {
                    ic.hwnd = hwnd;
                    ic.uid = uid;
                    ic.guid = guid;
                }
                if flags & 1 != 0 {
                    ic.callback = u32_at(n, 16);
                }
                if flags & 2 != 0 {
                    let hicon = u32_at(n, 20);
                    if hicon != 0 && (hicon != ic.hicon || ic.image.is_none()) {
                        ic.hicon = hicon;
                        need_hicon = hicon;
                    }
                }
                if flags & 4 != 0 {
                    ic.tip = wstr(n, 24, 128);
                }
                if flags & 8 != 0 {
                    let (state, mask) = (u32_at(n, 280), u32_at(n, 284));
                    if mask & 1 != 0 {
                        ic.hidden = state & 1 != 0;
                    }
                }
                ic.update_withdrawal(was_visible, now);
            }
            if !host.hwnd.0.is_null() && (is_new || need_hicon != 0) {
                enqueue_asset_job(host, hwnd, uid, need_hicon, is_new);
            }
            true
        }
        2 => {
            if let Some(p) = pos {
                let ic = &mut host.icons[p];
                let was_visible = ic.visible(now);
                ic.deleted = true;
                ic.hicon = 0;
                ic.update_withdrawal(was_visible, now);
                true
            } else {
                false
            }
        }
        4 => {
            if let Some(p) = pos {
                host.icons[p].version = u32_at(n, 800);
                true
            } else {
                false
            }
        }
        _ => pos.is_some(),
    }
}

fn drain_asset_results(host: &mut Host) -> bool {
    let batch: Vec<AssetResult> = {
        let mut q = asset_queue().lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *q)
    };
    let mut changed = false;
    for item in batch {
        if let Some(ic) = host
            .icons
            .iter_mut()
            .find(|i| i.hwnd == item.owner_hwnd && i.uid == item.uid)
        {
            if let Some(name) = item.name {
                ic.name = name;
                changed = true;
            }
            if let Some(img) = item.image {
                ic.image = Some(img);
                changed = true;
            }
        }
    }
    changed
}

fn on_identify(host: &Host, b: &[u8]) -> isize {
    let (msg, hwnd, uid, guid) = (u32_at(b, 4), u32_at(b, 16), u32_at(b, 20), guid_at(b, 24));
    let Some(ic) = host.icons.iter().find(|i| match (guid, i.guid) {
        (Some(g), Some(ig)) => g == ig,
        _ => i.hwnd == hwnd && i.uid == uid,
    }) else {
        return 0;
    };
    let r = ic.place;
    let mk = |x: i32, y: i32| ((x & 0xFFFF) | ((y & 0xFFFF) << 16)) as isize;
    match msg {
        1 => mk(r.left, r.top),
        2 => mk(r.right, r.bottom),
        _ => 0,
    }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COPYDATA => {
            if lp.0 == 0 {
                return LRESULT(0);
            }
            let cds = &*(lp.0 as *const COPYDATASTRUCT);
            let cb = cds.cbData as usize;
            if cb > crate::winrust_adapter::TRAY_COPYDATA_MAX_BYTES {
                return LRESULT(0);
            }
            let bytes = if cds.lpData.is_null() {
                &[][..]
            } else {
                std::slice::from_raw_parts(cds.lpData as *const u8, cb)
            };
            let Ok(kind) = crate::winrust_adapter::validate_tray_copydata(cds.dwData, bytes) else {
                return LRESULT(0);
            };
            let r = HOST.with(|host| {
                let Ok(mut g) = host.try_borrow_mut() else {
                    return None;
                };
                let host = g.as_mut()?;
                match kind {
                    crate::winrust_adapter::TrayPacketKind::NotifyIcon => {
                        let ok = on_notify(host, bytes);
                        if ok && host.notify != 0 {
                            let _ = PostMessageW(
                                HWND(host.notify as *mut _),
                                crate::flyout::WM_FLY_DATA,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        Some(LRESULT(ok as isize))
                    }
                    crate::winrust_adapter::TrayPacketKind::IdentifyRect => {
                        Some(LRESULT(on_identify(host, bytes)))
                    }
                    crate::winrust_adapter::TrayPacketKind::ForwardAppBar => {
                        drop(g);
                        let Some((ex, _)) = crate::taskbar::explorer_taskbar() else {
                            return Some(LRESULT(0));
                        };
                        let mut result = 0usize;
                        if SendMessageTimeoutW(
                            ex,
                            WM_COPYDATA,
                            wp,
                            lp,
                            SMTO_ABORTIFHUNG,
                            200,
                            Some(&mut result),
                        )
                        .0 == 0
                        {
                            Some(LRESULT(0))
                        } else {
                            Some(LRESULT(result as isize))
                        }
                    }
                }
            });
            flush_deferred_stop();
            return r.unwrap_or(LRESULT(0));
        }
        WM_TRAY_ASSET_READY => {
            let mut notify = lp.0;
            let changed = HOST.with(|cell| {
                let Ok(mut g) = cell.try_borrow_mut() else {
                    return false;
                };
                let Some(host) = g.as_mut() else {
                    return false;
                };
                notify = host.notify;
                drain_asset_results(host)
            });
            if changed && notify != 0 {
                let _ = PostMessageW(
                    HWND(notify as *mut _),
                    crate::flyout::WM_FLY_DATA,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            flush_deferred_stop();
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_GC => {
            let now = Instant::now();
            let mut should_stop = false;
            HOST.with(|cell| {
                if let Ok(mut host) = cell.try_borrow_mut() {
                    if let Some(host) = host.as_mut() {
                        host.icons.retain(|ic| !ic.deleted || ic.visible(now));
                        let notify_hwnd = HWND(host.notify as *mut _);
                        if host.notify != 0 && !IsWindow(notify_hwnd).as_bool() {
                            should_stop = true;
                        }
                    }
                }
            });
            if should_stop {
                stop();
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

/// Delivers mouse input to an extracted `IconTarget` (guaranteed outside `HOST` borrow).
pub fn send_mouse_target(ic: IconTarget, mouse_msg: u32) {
    if ic.callback == 0 {
        return;
    }
    let mut p = windows::Win32::Foundation::POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
        let target = HWND(ic.hwnd as usize as *mut _);
        let mut pid = 0u32;
        GetWindowThreadProcessId(target, Some(&mut pid));
        if pid != 0 {
            let _ = AllowSetForegroundWindow(pid);
        }
        let (wp, lp) = if ic.version >= 4 {
            (
                ((p.x & 0xFFFF) | ((p.y & 0xFFFF) << 16)) as usize,
                ((mouse_msg & 0xFFFF) | ((ic.uid & 0xFFFF) << 16)) as isize,
            )
        } else {
            (ic.uid as usize, mouse_msg as isize)
        };
        let _ = SendNotifyMessageW(target, ic.callback, WPARAM(wp), LPARAM(lp));
    }
}

/// Backward-compatible wrapper accepting `&Icon`.
#[allow(dead_code)]
pub fn send_mouse(ic: &Icon, mouse_msg: u32) {
    send_mouse_target(ic.target(), mouse_msg);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_updates_keep_the_icon_cell() {
        let mut host = Host { hwnd: HWND::default(), icons: Vec::new(), notify: 0 };
        let mut packet = [0u8; crate::winrust_adapter::TRAY_COPYDATA_MIN_BYTES];
        assert!(on_notify(&mut host, &packet)); // add
        host.icons[0].image = Pixmap::new(1, 1);
        packet[4] = 1; // modify with an unusable HICON
        packet[20] = 2;
        assert!(on_notify(&mut host, &packet));
        assert!(host.icons[0].visible(Instant::now()));

        packet[20] = 8; // NIF_STATE
        packet[288] = 1; // NIS_HIDDEN
        packet[292] = 1; // state mask
        assert!(on_notify(&mut host, &packet));
        let hidden = host.icons[0].withdrawn_at.unwrap();
        assert!(host.icons[0].visible(hidden));
        assert!(!host.icons[0].active());
        assert!(!host.icons[0].visible(hidden + WITHDRAW_GRACE));
        packet[288] = 0;
        assert!(on_notify(&mut host, &packet));
        assert!(host.icons[0].active());

        packet[4] = 2; // delete then re-add the same cell
        assert!(on_notify(&mut host, &packet));
        assert!(host.icons[0].visible(Instant::now()));
        packet[4] = 0;
        assert!(on_notify(&mut host, &packet));
        assert_eq!(host.icons.len(), 1);
        assert!(host.icons[0].visible(Instant::now() + WITHDRAW_GRACE));
    }

    #[test]
    fn shell_and_lively_are_excluded_from_broadcast() {
        assert!(!super::told(Some(r"C:\Windows\explorer.exe")));
        assert!(!super::told(Some(r"C:\Windows\SystemApps\ShellExperienceHost.exe")));
        assert!(!super::told(Some("Widgets.exe")));
        assert!(!super::told(Some("StartMenuExperienceHost.exe")));
        assert!(!super::told(Some(r"C:\Program Files\Lively Wallpaper\Lively.exe")));
        assert!(!super::told(Some("livelywpf.exe")));
        assert!(super::told(Some(r"C:\Program Files\Steam\steam.exe")));
        assert!(!super::told(None));
    }
}
