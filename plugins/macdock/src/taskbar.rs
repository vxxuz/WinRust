//! Hides the Windows taskbar while the dock runs and puts it back cleanly (`H-R1-03`, `ADR-001`, `ADR-002`).
//!
//! Safety guarantees:
//! - Global atomics (`HIDDEN`, `ORIGINAL`, `WATCH_HOOK`, `WATCH_PID`, `RESTORING`) instead of `thread_local!`.
//! - `SHAppBarMessage` (`ABM_GETSTATE` / `ABM_SETSTATE`) offloaded to bounded `appbar-worker` with
//!   exponential backoff (`700 ms → 10 s`, reset when Explorer PID changes).
//! - `restore()` uses `ShowWindowAsync` and guards `RESTORING` so `EVENT_OBJECT_SHOW` never re-hides.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetShellWindow, GetWindowThreadProcessId, IsWindowVisible,
    PostMessageW, RegisterWindowMessageW, ShowWindowAsync, HWND_BROADCAST, SW_HIDE, SW_SHOWNA,
};

const ABS_AUTOHIDE: isize = 1;
const ABS_ALWAYSONTOP: isize = 2;

const APPBAR_BACKOFF_MIN_MS: u64 = 700;
const APPBAR_BACKOFF_MAX_MS: u64 = 10_000;

static HIDDEN: AtomicBool = AtomicBool::new(false);
static RESTORING: AtomicBool = AtomicBool::new(false);
static ORIGINAL: AtomicIsize = AtomicIsize::new(ABS_ALWAYSONTOP);
static WATCH_HOOK: AtomicIsize = AtomicIsize::new(0);
static WATCH_PID: AtomicU32 = AtomicU32::new(0);
static HIDE_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

const EVENT_OBJECT_SHOW: u32 = 0x8002;
const WINEVENT_OUTOFCONTEXT: u32 = 0;

enum AppBarCmd {
    Hide {
        main_hwnd: isize,
        explorer_pid: u32,
        record_original: bool,
        min_anim: bool,
    },
    Restore {
        main_hwnd: isize,
        state: isize,
        ack: Option<mpsc::SyncSender<()>>,
    },
}

static APPBAR_TX: OnceLock<mpsc::SyncSender<AppBarCmd>> = OnceLock::new();

fn appbar_worker() -> &'static mpsc::SyncSender<AppBarCmd> {
    APPBAR_TX.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<AppBarCmd>(8);
        let _ = std::thread::Builder::new()
            .name("appbar-worker".into())
            .spawn(move || {
                crate::winrust_adapter::run_guarded("appbar-worker", || {
                    let _com = crate::hang::ComGuard::init_sta();
                    let mut backoff_ms: u64 = 0;
                    let mut last_pid: u32 = 0;
                    let mut next_allowed = Instant::now();

                    while let Ok(cmd) = rx.recv() {
                        match cmd {
                            AppBarCmd::Hide {
                                main_hwnd,
                                explorer_pid,
                                record_original,
                                min_anim,
                            } => {
                                struct ResetFlag;
                                impl Drop for ResetFlag {
                                    fn drop(&mut self) {
                                        HIDE_IN_FLIGHT.store(false, Ordering::Release);
                                    }
                                }
                                let _reset = ResetFlag;

                                if explorer_pid != last_pid {
                                    last_pid = explorer_pid;
                                    backoff_ms = 0;
                                    next_allowed = Instant::now();
                                }
                                let now = Instant::now();
                                if backoff_ms > 0 && now < next_allowed {
                                    continue;
                                }
                                if RESTORING.load(Ordering::Acquire) || !HIDDEN.load(Ordering::Acquire) {
                                    continue;
                                }

                                let main = HWND(main_hwnd as *mut _);
                                let started = Instant::now();
                                unsafe {
                                    let mut d = data(main, 0);
                                    let state = appbar_message(ABM_GETSTATE, &mut d) as isize;
                                    if record_original {
                                        let snap = crate::winrust_adapter::remember_taskbar_state_in(
                                            &crate::winrust_adapter::taskbar_state_path(),
                                            state as usize,
                                            min_anim,
                                        );
                                        ORIGINAL.store(snap.appbar_state as isize, Ordering::Release);
                                    }
                                    if state & ABS_AUTOHIDE == 0 {
                                        let mut d = data(main, state | ABS_AUTOHIDE);
                                        appbar_message(ABM_SETSTATE, &mut d);
                                    }
                                }
                                // Slow/unresponsive Explorer -> exponential backoff 700 ms -> 10 s.
                                if started.elapsed() >= Duration::from_millis(250) {
                                    backoff_ms = if backoff_ms == 0 {
                                        APPBAR_BACKOFF_MIN_MS
                                    } else {
                                        (backoff_ms.saturating_mul(2)).min(APPBAR_BACKOFF_MAX_MS)
                                    };
                                    next_allowed = Instant::now() + Duration::from_millis(backoff_ms);
                                } else {
                                    backoff_ms = 0;
                                }
                            }
                            AppBarCmd::Restore { main_hwnd, state, ack } => {
                                backoff_ms = 0;
                                let main = HWND(main_hwnd as *mut _);
                                unsafe {
                                    let mut d = data(main, state);
                                    appbar_message(ABM_SETSTATE, &mut d);
                                }
                                if let Some(tx_ack) = ack {
                                    let _ = tx_ack.try_send(());
                                }
                            }
                        }
                    }
                });
            });
        tx
    })
}

fn is_bar(h: HWND) -> bool {
    let mut buf = [0u16; 32];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    let c = String::from_utf16_lossy(&buf[..n]);
    c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd"
}

/// Explorer shows the taskbar again on its own: hide it immediately unless a restore is active.
unsafe extern "system" fn on_show(
    _: HWINEVENTHOOK,
    _: u32,
    h: HWND,
    obj: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if obj == 0
        && !h.0.is_null()
        && HIDDEN.load(Ordering::Acquire)
        && !RESTORING.load(Ordering::Acquire)
        && is_bar(h)
    {
        let _ = ShowWindowAsync(h, SW_HIDE);
    }
}

fn watch(main: HWND) {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(main, Some(&mut pid)) };
    let cur = WATCH_PID.load(Ordering::Acquire);
    let hook = WATCH_HOOK.load(Ordering::Acquire);
    if pid == 0 || (pid == cur && hook != 0) {
        return;
    }
    unwatch();
    let h = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_SHOW,
            None,
            Some(on_show),
            pid,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    WATCH_HOOK.store(h.0 as isize, Ordering::Release);
    WATCH_PID.store(pid, Ordering::Release);
}

fn unwatch() {
    let hook = WATCH_HOOK.swap(0, Ordering::AcqRel);
    WATCH_PID.store(0, Ordering::Release);
    if hook != 0 {
        unsafe {
            let _ = UnhookWinEvent(HWINEVENTHOOK(hook as *mut _));
        }
    }
}

/// Explorer's taskbar must be owned by the process owning the OS shell window; class names alone are spoofable.
fn shell_identity() -> Option<(HWND, u32)> {
    unsafe {
        let shell = GetShellWindow();
        if shell.0.is_null() {
            return None;
        }
        let mut shell_pid = 0u32;
        if GetWindowThreadProcessId(shell, Some(&mut shell_pid)) == 0 || shell_pid == 0 {
            return None;
        }
        Some((shell, shell_pid))
    }
}

fn main_bar() -> Option<(HWND, u32)> {
    let (_, shell_pid) = shell_identity()?;
    unsafe {
        let mut h = HWND::default();
        loop {
            h = FindWindowExW(HWND::default(), h, w!("Shell_TrayWnd"), None).ok()?;
            if h.0.is_null() {
                return None;
            }
            let mut pid = 0u32;
            if GetWindowThreadProcessId(h, Some(&mut pid)) != 0 && pid == shell_pid {
                return Some((h, shell_pid));
            }
        }
    }
}

/// The validated Explorer taskbar and its shell-owner PID.
pub fn explorer_taskbar() -> Option<(HWND, u32)> {
    main_bar()
}

/// The real Explorer taskbar owner, excluding any temporary notification-area host.
pub fn explorer_pid() -> Option<u32> {
    explorer_taskbar().map(|(_, pid)| pid)
}

/// SHAppBarMessage discovers its own receiver, independently of APPBARDATA.hWnd.
/// Only call it if the first tray window is Explorer's or our validated forwarding host.
pub unsafe fn appbar_message(msg: u32, data: &mut APPBARDATA) -> usize {
    let Ok(receiver) = FindWindowExW(HWND::default(), HWND::default(), w!("Shell_TrayWnd"), None) else {
        return 0;
    };
    let Some((_, pid)) = shell_identity() else {
        return 0;
    };
    let mut owner = 0;
    if GetWindowThreadProcessId(receiver, Some(&mut owner)) == 0 {
        return 0;
    }
    if owner != pid && !(owner == std::process::id() && crate::tray::owns_window(receiver)) {
        return 0;
    }
    SHAppBarMessage(msg, data)
}

fn bars() -> Vec<HWND> {
    let Some((main, shell_pid)) = explorer_taskbar() else {
        return Vec::new();
    };
    let mut v = vec![main];
    let mut h = HWND::default();
    while let Ok(n) = unsafe { FindWindowExW(HWND::default(), h, w!("Shell_SecondaryTrayWnd"), None) } {
        if n.0.is_null() {
            break;
        }
        let mut pid = 0u32;
        let tid = unsafe { GetWindowThreadProcessId(n, Some(&mut pid)) };
        if tid != 0 && pid == shell_pid {
            v.push(n);
        }
        h = n;
    }
    v
}

fn data(h: HWND, state: isize) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: h,
        lParam: LPARAM(state),
        ..Default::default()
    }
}

pub fn hide() {
    if crate::winrust_adapter::is_explorer_lent() {
        return;
    }
    let Some((main, explorer_pid)) = main_bar() else {
        return;
    };
    RESTORING.store(false, Ordering::Release);
    let was_hidden = HIDDEN.swap(true, Ordering::AcqRel);
    let min_anim = if !was_hidden {
        crate::genie::current_min_animate().unwrap_or(true)
    } else {
        true
    };
    unsafe {
        for b in bars() {
            let _ = ShowWindowAsync(b, SW_HIDE);
        }
    }
    watch(main);

    if !HIDE_IN_FLIGHT.swap(true, Ordering::AcqRel) {
        if appbar_worker()
            .try_send(AppBarCmd::Hide {
                main_hwnd: main.0 as isize,
                explorer_pid,
                record_original: !was_hidden,
                min_anim,
            })
            .is_err()
        {
            HIDE_IN_FLIGHT.store(false, Ordering::Release);
        }
    }
}

/// Explorer re-shows the taskbar after restarts or display changes.
pub fn keep_hidden() {
    if crate::winrust_adapter::is_explorer_lent() || RESTORING.load(Ordering::Acquire) {
        return;
    }
    if HIDDEN.load(Ordering::Acquire)
        && bars()
            .into_iter()
            .any(|b| unsafe { IsWindowVisible(b) }.as_bool())
    {
        hide();
    }
}

/// `force` (the --restore escape hatch) puts the taskbar back even if this process never hid it.
/// Strictly idempotent and null-safe when `Shell_TrayWnd` does not exist (`ReplaceExplorer=1`).
pub fn restore(force: bool) {
    let hidden = HIDDEN.swap(false, Ordering::AcqRel);
    if !hidden && !force {
        return;
    }
    RESTORING.store(true, Ordering::Release);
    unwatch();
    let saved =
        crate::winrust_adapter::consume_taskbar_state_in(&crate::winrust_adapter::taskbar_state_path());
    if let Some(anim) = saved.and_then(|s| s.min_animate) {
        crate::genie::set_min_animate(anim);
    } else if force {
        crate::genie::restore_system_animation();
    }
    let restore_state = saved
        .map(|s| s.appbar_state as isize)
        .unwrap_or_else(|| if hidden { ORIGINAL.load(Ordering::Acquire) } else { ABS_ALWAYSONTOP });
    let Some((main, _)) = main_bar() else {
        RESTORING.store(false, Ordering::Release);
        // When Explorer is absent and WinRust shell replacement (`R4`) is NOT active, revive Explorer.
        if force && !crate::winrust_adapter::shell_replacement_installed() {
            let _ = winrust_common::proc::start_shell_explorer();
        }
        return;
    };
    if force {
        let (ack_tx, ack_rx) = mpsc::sync_channel::<()>(1);
        if appbar_worker()
            .try_send(AppBarCmd::Restore {
                main_hwnd: main.0 as isize,
                state: restore_state,
                ack: Some(ack_tx),
            })
            .is_ok()
        {
            let _ = ack_rx.recv_timeout(Duration::from_millis(800));
        }
    } else {
        let _ = appbar_worker().try_send(AppBarCmd::Restore {
            main_hwnd: main.0 as isize,
            state: restore_state,
            ack: None,
        });
    }
    unsafe {
        for b in bars() {
            let _ = ShowWindowAsync(b, SW_SHOWNA);
        }
        let msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        if msg != 0 {
            let _ = PostMessageW(
                HWND_BROADCAST,
                msg,
                windows::Win32::Foundation::WPARAM(0),
                LPARAM(0),
            );
        }
    }
    RESTORING.store(false, Ordering::Release);
}
