//! Lone Windows-key tap interceptor (`WH_KEYBOARD_LL`):
//! - Default (`win_spotlight == false`): suppresses Windows' built-in Start menu and opens/toggles
//!   MacDock's Dock Apps list (`Apps` / Launchpad, `HOTKEY_WIN_LAUNCHPAD`).
//! - When `win_spotlight == true`: opens/toggles Spotlight (`HOTKEY_WIN_SPOTLIGHT`).
//!
//! Start-menu suppression (`plugins/topbar/src/run.rs` proven Win32 pattern):
//! - Windows opens its built-in Start menu on a lone `VK_LWIN`/`VK_RWIN` *release*.
//! - On a lone Win release, `kb_proc` atomically injects `[0xE8 down, 0xE8 up, vk UP|EXTENDEDKEY]` via
//!   `SendInput` and swallows the physical Win release (`LRESULT(1)`), so Explorer sees `0xE8` before
//!   Win-up (zero Windows Start menu) while the synthetic Win-up clears OS modifier state.
//! - If `SendInput` returns `< 3` (UIPI elevated foreground window or secure desktop), the physical
//!   Win release is passed through `CallNextHookEx` so the Win key can never get stuck.
//! - Injected `0xE8` from `reshell.exe` (`Win+E/D/I/1..3`) marks `COMBO = true` while `HELD` so
//!   releasing `Win` after a `reshell` chord never triggers Apps.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const HOTKEY_WIN_SPOTLIGHT: usize = 2;
pub const HOTKEY_WIN_LAUNCHPAD: usize = 3;
pub const HOTKEY_WIN_X: usize = 4;
pub const HOTKEY_WIN_R: usize = 5;
const TIMER_REFRESH_HOOK: usize = 1;

static ON: AtomicBool = AtomicBool::new(false);
/// `false` (default) = lone Win tap opens Dock Apps list; `true` = opens Spotlight.
static SPOTLIGHT_MODE: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
static INSTALLED: AtomicBool = AtomicBool::new(false);
/// Main UI thread ID fallback when `TARGET_HWND` is unset.
static MAIN_THREAD: AtomicU32 = AtomicU32::new(0);
/// Primary dock HWND on the main UI thread (`PostMessageW` never drops during modal menus/drags).
static TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
/// Hook thread ID for deterministic `stop()` via `PostThreadMessageW(WM_QUIT)`.
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
/// Message-only helper window on the hook thread that owns the 30s hook-refresh timer.
static HOOK_HWND: AtomicIsize = AtomicIsize::new(0);
/// a Win key is down
static HELD: AtomicBool = AtomicBool::new(false);
/// another key went down while it was
static COMBO: AtomicBool = AtomicBool::new(false);
/// Ctrl / Alt / Shift modifier bitmask tracked from hook events (`1=LCtrl, 2=RCtrl, 4=LAlt, 8=RAlt, 16=LShift, 32=RShift`).
static EXTRA_MODS: AtomicU32 = AtomicU32::new(0);
/// Guards `Win + X` key-repeat and swallows the matching `X` keyup cleanly.
static WIN_X_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Guards `Win + R` key-repeat and swallows the matching `R` keyup cleanly.
static WIN_R_ACTIVE: AtomicBool = AtomicBool::new(false);

thread_local! {
    static CURRENT_HOOK: Cell<HHOOK> = const { Cell::new(HHOOK(std::ptr::null_mut())) };
    static HELD_TICKS: Cell<u8> = const { Cell::new(0) };
}

/// Bind the primary dock window so Win-key events post reliably via `PostMessageW`.
pub fn bind_target(hwnd: HWND) {
    TARGET_HWND.store(hwnd.0 as isize, Ordering::Release);
}

/// Pause hook interception during fullscreen games / RDP (`SEC-07`, `RSK-03`).
pub fn set_paused(on: bool) {
    PAUSED.store(on, Ordering::Relaxed);
    if on {
        HELD.store(false, Ordering::Relaxed);
        COMBO.store(false, Ordering::Relaxed);
        EXTRA_MODS.store(0, Ordering::Relaxed);
        WIN_X_ACTIVE.store(false, Ordering::Relaxed);
        WIN_R_ACTIVE.store(false, Ordering::Relaxed);
    }
}

/// Deterministically stops the low-level Win-key hook thread and unhooks `WH_KEYBOARD_LL`.
pub fn stop() {
    ON.store(false, Ordering::Release);
    HELD.store(false, Ordering::Release);
    COMBO.store(false, Ordering::Release);
    EXTRA_MODS.store(0, Ordering::Release);
    WIN_X_ACTIVE.store(false, Ordering::Release);
    WIN_R_ACTIVE.store(false, Ordering::Release);
    let h = HOOK_HWND.swap(0, Ordering::AcqRel);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    let tid = HOOK_THREAD.swap(0, Ordering::AcqRel);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
    INSTALLED.store(false, Ordering::Release);
}

/// Call on the main thread at startup and whenever `win_spotlight` changes.
/// Always keeps the lone-Win-key hook active: `win_spotlight == false` opens Dock Apps list (`Launchpad`),
/// while `win_spotlight == true` opens Spotlight.
pub fn set(win_spotlight: bool) {
    SPOTLIGHT_MODE.store(win_spotlight, Ordering::Release);
    ON.store(true, Ordering::Release);
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }
    MAIN_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
    let _ = std::thread::Builder::new()
        .name("winkey-hook".into())
        .spawn(|| {
            crate::winrust_adapter::run_guarded("winkey-hook", || unsafe {
                struct Cleanup {
                    hwnd: HWND,
                }
                impl Drop for Cleanup {
                    fn drop(&mut self) {
                        unsafe {
                            let hk = CURRENT_HOOK.with(|c| c.replace(HHOOK::default()));
                            if !hk.0.is_null() {
                                let _ = UnhookWindowsHookEx(hk);
                            }
                            if !self.hwnd.0.is_null() {
                                let _ = KillTimer(self.hwnd, TIMER_REFRESH_HOOK);
                                let _ = DestroyWindow(self.hwnd);
                            }
                        }
                        HOOK_HWND.store(0, Ordering::Release);
                        HOOK_THREAD.store(0, Ordering::Release);
                        INSTALLED.store(false, Ordering::Release);
                    }
                }

                let Ok(hinst) = GetModuleHandleW(None) else {
                    INSTALLED.store(false, Ordering::Release);
                    return;
                };
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(helper_wndproc),
                    hInstance: hinst.into(),
                    lpszClassName: w!("MacDockWinKeyHelper"),
                    ..Default::default()
                };
                RegisterClassW(&wc);
                let Ok(hwnd) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("MacDockWinKeyHelper"),
                    w!(""),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    HMENU::default(),
                    hinst,
                    None,
                ) else {
                    INSTALLED.store(false, Ordering::Release);
                    return;
                };
                let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_proc), hinst, 0) else {
                    let _ = DestroyWindow(hwnd);
                    INSTALLED.store(false, Ordering::Release);
                    return;
                };
                CURRENT_HOOK.with(|c| c.set(hook));
                let _cleanup = Cleanup { hwnd };
                SetTimer(hwnd, TIMER_REFRESH_HOOK, 30_000, None);
                HOOK_HWND.store(hwnd.0 as isize, Ordering::Release);
                HOOK_THREAD.store(GetCurrentThreadId(), Ordering::Release);

                let mut msg = MSG::default();
                while crate::hang::next_message(&mut msg, HWND::default()) {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            });
        });
}

unsafe extern "system" fn helper_wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp.0 == TIMER_REFRESH_HOOK => {
            if HELD.load(Ordering::Relaxed)
                && GetAsyncKeyState(VK_LWIN.0 as i32) >= 0
                && GetAsyncKeyState(VK_RWIN.0 as i32) >= 0
            {
                let ticks = HELD_TICKS.with(|t| {
                    let n = t.get().saturating_add(1);
                    t.set(n);
                    n
                });
                if ticks >= 2 {
                    HELD.store(false, Ordering::Relaxed);
                    COMBO.store(false, Ordering::Relaxed);
                    EXTRA_MODS.store(0, Ordering::Relaxed);
                    WIN_X_ACTIVE.store(false, Ordering::Relaxed);
                    WIN_R_ACTIVE.store(false, Ordering::Relaxed);
                    HELD_TICKS.with(|t| t.set(0));
                }
            } else {
                HELD_TICKS.with(|t| t.set(0));
            }
            if let Ok(hinst) = GetModuleHandleW(None) {
                if let Ok(new_hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_proc), hinst, 0) {
                    let old = CURRENT_HOOK.with(|c| c.replace(new_hook));
                    if !old.0.is_null() {
                        let _ = UnhookWindowsHookEx(old);
                    }
                }
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

/// What a key event means for the Win tap. `win`: the key is a Win key; `down`: pressed (not released).
/// Returns true when this event ends a lone tap of Win.
fn step(win: bool, down: bool) -> bool {
    match (win, down) {
        (true, true) => {
            if !HELD.swap(true, Ordering::Relaxed) {
                COMBO.store(false, Ordering::Relaxed);
            }
            false
        }
        (true, false) => HELD.swap(false, Ordering::Relaxed) && !COMBO.load(Ordering::Relaxed),
        (false, true) => {
            if HELD.load(Ordering::Relaxed) {
                COMBO.store(true, Ordering::Relaxed);
            }
            false
        }
        (false, false) => false,
    }
}

fn key_input_flags(vk: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

fn update_extra_mods(vk: u16, down: bool) -> u32 {
    let bit = match vk {
        x if x == VK_LCONTROL.0 || x == VK_CONTROL.0 => 1,
        x if x == VK_RCONTROL.0 => 2,
        x if x == VK_LMENU.0 || x == VK_MENU.0 => 4,
        x if x == VK_RMENU.0 => 8,
        x if x == VK_LSHIFT.0 || x == VK_SHIFT.0 => 16,
        x if x == VK_RSHIFT.0 => 32,
        _ => return EXTRA_MODS.load(Ordering::Relaxed),
    };
    if down {
        EXTRA_MODS.fetch_or(bit, Ordering::Relaxed) | bit
    } else {
        EXTRA_MODS.fetch_and(!bit, Ordering::Relaxed) & !bit
    }
}

/// Evaluates `Win + X` interception before `step()`:
/// Returns `(swallow_event, fire_win_x_now)`.
fn check_win_x_chord(vk: u16, down: bool) -> (bool, bool) {
    check_win_letter_chord(vk, down, b'X' as u16, &WIN_X_ACTIVE)
}

/// Evaluates `Win + R` interception before `step()` so the Windows Run dialog works
/// even when `explorer.exe` is permanently disabled as shell (`rs-shell.exe`).
/// Returns `(swallow_event, fire_win_r_now)`.
fn check_win_r_chord(vk: u16, down: bool) -> (bool, bool) {
    check_win_letter_chord(vk, down, b'R' as u16, &WIN_R_ACTIVE)
}

fn check_win_letter_chord(vk: u16, down: bool, target_vk: u16, active: &AtomicBool) -> (bool, bool) {
    if vk != target_vk {
        return (false, false);
    }
    if down {
        if HELD.load(Ordering::Relaxed) && EXTRA_MODS.load(Ordering::Relaxed) == 0 {
            COMBO.store(true, Ordering::Relaxed);
            let first = !active.swap(true, Ordering::Relaxed);
            return (true, first);
        }
        (false, false)
    } else if active.swap(false, Ordering::Relaxed) {
        (true, false)
    } else {
        (false, false)
    }
}

/// Injects an unassigned `0xE8` tap so releasing `Win` after `Win + X` never triggers Windows Start menu.
unsafe fn tap_e8() {
    let inputs = [
        key_input_flags(0xE8, KEYBD_EVENT_FLAGS(0)),
        key_input_flags(0xE8, KEYEVENTF_KEYUP),
    ];
    let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
}

/// Atomically injects an unassigned `0xE8` tap followed by a synthetic Win-key release so Explorer
/// sees a key between Win-down and Win-up (suppressing Windows' Start menu) while clearing Win state.
unsafe fn win_release(vk: u16) -> bool {
    let inputs = [
        key_input_flags(0xE8, KEYBD_EVENT_FLAGS(0)),
        key_input_flags(0xE8, KEYEVENTF_KEYUP),
        key_input_flags(vk, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY),
    ];
    SendInput(&inputs, size_of::<INPUT>() as i32) == inputs.len() as u32
}

unsafe fn post_hotkey_id(id: usize) {
    let _ = AllowSetForegroundWindow(u32::MAX); // ASFW_ANY
    let target = TARGET_HWND.load(Ordering::Acquire);
    if target != 0 {
        let _ = PostMessageW(HWND(target as *mut _), WM_HOTKEY, WPARAM(id), LPARAM(0));
    } else {
        let tid = MAIN_THREAD.load(Ordering::Acquire);
        if tid != 0 {
            let _ = PostThreadMessageW(tid, WM_HOTKEY, WPARAM(id), LPARAM(0));
        }
    }
}

unsafe fn notify_main_hotkey() {
    let id = if SPOTLIGHT_MODE.load(Ordering::Acquire) {
        HOTKEY_WIN_SPOTLIGHT
    } else {
        HOTKEY_WIN_LAUNCHPAD
    };
    post_hotkey_id(id);
}

fn note_injected_combo(vk: u32, down: bool) {
    // `reshell.exe` injects `0xE8` when it swallows Win+E/D/I/1..3 before our hook sees the letter.
    if vk == 0xE8 && down && HELD.load(Ordering::Relaxed) {
        COMBO.store(true, Ordering::Relaxed);
    }
}

unsafe extern "system" fn kb_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code < 0 || !ON.load(Ordering::Relaxed) || PAUSED.load(Ordering::Relaxed) {
        return CallNextHookEx(HHOOK::default(), code, wp, lp);
    }
    let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
    let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
    if k.flags.0 & LLKHF_INJECTED.0 != 0 {
        note_injected_combo(k.vkCode, down);
        return CallNextHookEx(HHOOK::default(), code, wp, lp);
    }
    let vk = k.vkCode as u16;
    update_extra_mods(vk, down);
    let (swallow_win_x, fire_win_x) = check_win_x_chord(vk, down);
    if swallow_win_x {
        if fire_win_x {
            tap_e8();
            post_hotkey_id(HOTKEY_WIN_X);
        }
        return LRESULT(1);
    }
    let (swallow_win_r, fire_win_r) = check_win_r_chord(vk, down);
    if swallow_win_r {
        if fire_win_r {
            tap_e8();
            post_hotkey_id(HOTKEY_WIN_R);
        }
        return LRESULT(1);
    }
    let win = vk == VK_LWIN.0 || vk == VK_RWIN.0;
    if step(win, down) {
        let sent = win_release(vk);
        notify_main_hotkey();
        if sent {
            return LRESULT(1);
        }
    }
    CallNextHookEx(HHOOK::default(), code, wp, lp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_lone_tap_counts() {
        assert!(!step(true, true));
        assert!(!step(true, true));
        assert!(step(true, false));
        assert!(!step(true, true));
        assert!(!step(false, true));
        assert!(!step(false, false));
        assert!(!step(true, false));
        assert!(!step(true, false));
        assert!(!step(true, true));
        assert!(step(true, false));
        // Injected 0xE8 from reshell while Win is held cancels lone-Win tap.
        assert!(!step(true, true));
        note_injected_combo(0xE8, true);
        assert!(!step(true, false));

        // Win + X fires once, swallows repeats + keyup, and cancels lone-Win release.
        EXTRA_MODS.store(0, Ordering::Relaxed);
        WIN_X_ACTIVE.store(false, Ordering::Relaxed);
        assert!(!step(true, true)); // Win down
        assert_eq!(check_win_x_chord(b'X' as u16, true), (true, true));
        assert_eq!(check_win_x_chord(b'X' as u16, true), (true, false)); // repeat
        assert_eq!(check_win_x_chord(b'X' as u16, false), (true, false)); // X up
        assert!(!step(true, false)); // Win up must NOT open Apps

        // Win + R fires once, swallows repeats + keyup, cancels lone-Win release, and ignores Ctrl+Win+R.
        EXTRA_MODS.store(0, Ordering::Relaxed);
        WIN_R_ACTIVE.store(false, Ordering::Relaxed);
        assert!(!step(true, true)); // Win down
        assert_eq!(check_win_r_chord(b'R' as u16, true), (true, true));
        assert_eq!(check_win_r_chord(b'R' as u16, true), (true, false)); // repeat
        assert_eq!(check_win_r_chord(b'R' as u16, false), (true, false)); // R up
        assert!(!step(true, false)); // Win up must NOT open Apps

        assert!(!step(true, true));
        update_extra_mods(VK_LCONTROL.0, true);
        assert!(!step(false, true));
        assert_eq!(check_win_r_chord(b'R' as u16, true), (false, false));
        assert!(!step(false, true));
        update_extra_mods(VK_LCONTROL.0, false);
        assert!(!step(true, false));
    }
}
