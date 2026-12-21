//! Direct per-monitor work-area reservation (`SPI_SETWORKAREA`) for Top Bar + Dock.
//!
//! `SHAppBarMessage` (`ABM_NEW` / `ABM_SETPOS`) silently returns `0` when WinRust replaces
//! `explorer.exe` (`ReplaceExplorer=1`, `rs-shell` + `rs-desktop`, no `Shell_TrayWnd`), and
//! Explorer itself frequently resets work area when its taskbar is hidden (`ABS_AUTOHIDE`, #89).
//! Without an active work area, maximized windows stretch to `y = 0..screen_h`, overlapping both
//! the top panel / Dynamic Island and the bottom Dock.
//!
//! This module applies `SPI_SETWORKAREA` directly per monitor, notifies `rs-desktop` and running
//! apps asynchronously (`PostMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, SPI_SETWORKAREA, 0)` —
//! avoiding `SPIF_SENDCHANGE`'s 3-second synchronous stall), trims already-maximized windows
//! (`fit_maximized`) while clamping their restore bounds (`fit_normal`), and gates Explorer drift
//! retries to at most 3 per minute (#312).

use crate::backdrop_math::PxRect;

/// Desired edge reservations for a single monitor in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorWorkRequest {
    pub monitor: PxRect,
    pub top_px: i32,
    pub bottom_px: i32,
}

/// Computes a safe work-area rectangle inside `req.monitor`, clamping top/bottom strips so a stale
/// or extreme DPI value can never collapse the usable screen.
pub fn compute_desired_work_area(req: MonitorWorkRequest) -> PxRect {
    let m = req.monitor;
    let mh = (m.bottom - m.top).max(1);
    let max_top = (mh / 4).max(0);
    let max_bottom = (mh / 3).max(0);
    let top = req.top_px.clamp(0, max_top);
    let bottom = req.bottom_px.clamp(0, max_bottom);
    let clamped_top = m.top + top;
    let clamped_bottom = (m.bottom - bottom).max(clamped_top + 1);
    PxRect::new(m.left, clamped_top, m.right, clamped_bottom)
}

/// Limits Explorer-vs-topbar work-area fight retries to 3 corrections per 60-second window (#312).
pub fn drift_gate((window_start_ms, count): (u64, u32), now_ms: u64) -> ((u64, u32), bool) {
    if count == 0 || now_ms.saturating_sub(window_start_ms) > 60_000 {
        ((now_ms, 1), true)
    } else {
        ((window_start_ms, count.min(3) + 1), count < 3)
    }
}

/// Computes trimmed bounds for an already-maximized window (`IsZoomed`), preserving its invisible
/// maximized border overhang `frame_px` (`SM_CXFRAME + SM_CXPADDEDBORDER`). Returns `None` when
/// the window already sits inside `work`.
pub fn fit_maximized_rect(cur: PxRect, work: PxRect, frame_px: i32) -> Option<PxRect> {
    let f = frame_px.max(0);
    let next = PxRect::new(
        cur.left.max(work.left - f),
        cur.top.max(work.top - f),
        cur.right.min(work.right + f),
        cur.bottom.min(work.bottom + f),
    );
    if next != cur && !next.is_empty() {
        Some(next)
    } else {
        None
    }
}

/// Clamps a normal/restore rectangle into `work` (in workspace coordinates), returning `Some(clamped)`
/// only when it would otherwise land under the top panel or outside the monitor.
pub fn clamp_restore_rect(cur: PxRect, work: PxRect) -> Option<PxRect> {
    let max_w = (work.right - work.left).max(1);
    let max_h = (work.bottom - work.top).max(1);
    let nw = (cur.right - cur.left).clamp(1, max_w);
    let nh = (cur.bottom - cur.top).clamp(1, max_h);
    let x = cur.left.max(work.left).min(work.right - nw);
    let y = cur.top.max(work.top).min(work.bottom - nh);
    let next = PxRect::new(x, y, x + nw, y + nh);
    (next != cur).then_some(next)
}

/// Converts screen `work` into `WINDOWPLACEMENT.rcNormalPosition` workspace coordinates
/// (offset by the work area's top/left shift relative to `monitor`).
pub fn to_workspace_coords(work: PxRect, monitor: PxRect) -> PxRect {
    let dx = work.left - monitor.left;
    let dy = work.top - monitor.top;
    PxRect::new(work.left - dx, work.top - dy, work.right - dx, work.bottom - dy)
}

#[cfg(windows)]
mod win32 {
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::OnceLock;
    use std::time::Instant;

    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromRect, MonitorFromWindow, HMONITOR, MONITORINFO,
        MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetSystemMetrics, GetWindowPlacement,
        GetWindowRect, GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindowVisible,
        IsZoomed, PostMessageW, SetWindowPlacement, SetWindowPos, SystemParametersInfoW,
        HWND_BROADCAST, SM_CXFRAME, SM_CXPADDEDBORDER, SPI_SETWORKAREA, SWP_NOACTIVATE,
        SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WINDOWPLACEMENT, WM_SETTINGCHANGE,
    };

    use super::{
        clamp_restore_rect, compute_desired_work_area, drift_gate, fit_maximized_rect,
        to_workspace_coords, MonitorWorkRequest, PxRect,
    };

    fn now_ms() -> u64 {
        static T0: OnceLock<Instant> = OnceLock::new();
        T0.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
    }

    fn may_fix_explorer_drift() -> bool {
        thread_local! {
            static GATE: Cell<(u64, u32)> = const { Cell::new((0, 0)) };
        }
        let (next, ok) = drift_gate(GATE.get(), now_ms());
        GATE.set(next);
        ok
    }

    fn to_px(r: RECT) -> PxRect {
        PxRect::new(r.left, r.top, r.right, r.bottom)
    }

    fn to_rect(r: PxRect) -> RECT {
        RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }

    fn maximized_frame_overhang(h: HWND) -> i32 {
        unsafe {
            let dpi = GetDpiForWindow(h);
            if dpi > 0 {
                GetSystemMetricsForDpi(SM_CXFRAME, dpi)
                    + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
            } else {
                GetSystemMetrics(SM_CXFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER)
            }
        }
    }

    struct FitCtx {
        mon: HMONITOR,
        want: PxRect,
        me: u32,
    }

    unsafe extern "system" fn fit_maximized_cb(h: HWND, lp: LPARAM) -> BOOL {
        let ctx = &*(lp.0 as *const FitCtx);
        if !IsWindowVisible(h).as_bool()
            || IsIconic(h).as_bool()
            || !IsZoomed(h).as_bool()
            || IsHungAppWindow(h).as_bool()
        {
            return true.into();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == ctx.me {
            return true.into();
        }
        if MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) != ctx.mon {
            return true.into();
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(h, &mut cls) as usize;
        let cls = String::from_utf16_lossy(&cls[..n]);
        if matches!(
            cls.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return true.into();
        }

        let mut cur = RECT::default();
        let mut trimmed = false;
        if GetWindowRect(h, &mut cur).is_ok() {
            let f = maximized_frame_overhang(h);
            if let Some(next) = fit_maximized_rect(to_px(cur), ctx.want, f) {
                trimmed = true;
                let _ = SetWindowPos(
                    h,
                    HWND::default(),
                    next.left,
                    next.top,
                    next.right - next.left,
                    next.bottom - next.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }

        // Only clamp restore rect when we actually had to trim an overlapping maximized window (#268),
        // avoiding superfluous SetWindowPlacement calls on already-fitted custom-chrome apps.
        if trimmed {
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(ctx.mon, &mut mi).as_bool() {
                let mut wp = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                if GetWindowPlacement(h, &mut wp).is_ok()
                    && wp.showCmd == windows::Win32::UI::WindowsAndMessaging::SW_SHOWMAXIMIZED.0 as u32
                {
                    let ws_work = to_workspace_coords(to_px(mi.rcWork), to_px(mi.rcMonitor));
                    if let Some(clamped) = clamp_restore_rect(to_px(wp.rcNormalPosition), ws_work) {
                        wp.rcNormalPosition = to_rect(clamped);
                        let _ = SetWindowPlacement(h, &wp);
                    }
                }
            }
        }
        true.into()
    }

    /// Ensures the monitor's work area (`rcWork`) reserves `top_px` and `bottom_px`.
    /// No-ops immediately when `rcWork` already matches.
    pub fn apply_monitor_work_area(
        monitor: RECT,
        top_px: i32,
        bottom_px: i32,
        force: bool,
        explorer_running: bool,
    ) {
        let want_px = compute_desired_work_area(MonitorWorkRequest {
            monitor: to_px(monitor),
            top_px,
            bottom_px,
        });
        let mut want = to_rect(want_px);
        unsafe {
            let hmon = MonitorFromRect(&monitor, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
                return;
            }
            let cur = to_px(mi.rcWork);
            if cur == want_px {
                return;
            }
            if !force && explorer_running && !may_fix_explorer_drift() {
                return;
            }
            let ok = SystemParametersInfoW(
                SPI_SETWORKAREA,
                0,
                Some(&mut want as *mut RECT as *mut c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
            if ok.is_ok() {
                let _ = PostMessageW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    WPARAM(SPI_SETWORKAREA.0 as usize),
                    LPARAM(0),
                );
                let mut ctx = FitCtx {
                    mon: hmon,
                    want: want_px,
                    me: GetCurrentProcessId(),
                };
                let _ = EnumWindows(Some(fit_maximized_cb), LPARAM(&mut ctx as *mut FitCtx as isize));
            }
        }
    }

    /// Restores full monitor work area on clean shutdown when `explorer.exe` is not running.
    pub fn restore_monitor_work_area(monitor: RECT) {
        let mut full = monitor;
        unsafe {
            let hmon = MonitorFromRect(&monitor, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut mi).as_bool() && to_px(mi.rcWork) != to_px(monitor) {
                let _ = SystemParametersInfoW(
                    SPI_SETWORKAREA,
                    0,
                    Some(&mut full as *mut RECT as *mut c_void),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                );
                let _ = PostMessageW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    WPARAM(SPI_SETWORKAREA.0 as usize),
                    LPARAM(0),
                );
            }
        }
    }
}

#[cfg(windows)]
pub use win32::{apply_monitor_work_area, restore_monitor_work_area};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desired_work_area_reserves_top_bar_and_bottom_dock_safely() {
        let mon = PxRect::new(0, 0, 1920, 1080);
        let work = compute_desired_work_area(MonitorWorkRequest {
            monitor: mon,
            top_px: 30,
            bottom_px: 88,
        });
        assert_eq!(work, PxRect::new(0, 30, 1920, 992));

        // Extreme bogus values are clamped so the screen never collapses.
        let extreme = compute_desired_work_area(MonitorWorkRequest {
            monitor: mon,
            top_px: 900,
            bottom_px: 900,
        });
        assert_eq!(extreme.top, 270); // 1080 / 4
        assert_eq!(extreme.bottom, 720); // 1080 - 1080 / 3
    }

    #[test]
    fn fit_maximized_trims_overlapping_window_with_border_overhang() {
        let work = PxRect::new(0, 30, 1920, 992);
        // Maximized before work area existed: covers -8..1928 x -8..1088.
        let before = PxRect::new(-8, -8, 1928, 1088);
        let fitted = fit_maximized_rect(before, work, 8).unwrap();
        assert_eq!(fitted, PxRect::new(-8, 22, 1928, 1000));
        // Already fitted -> None (no redundant SetWindowPos).
        assert_eq!(fit_maximized_rect(fitted, work, 8), None);
    }

    #[test]
    fn clamp_restore_rect_pushes_window_below_top_panel() {
        let work = PxRect::new(0, 0, 1920, 962); // workspace coords
        let oversized = PxRect::new(-10, -20, 1950, 1020);
        let clamped = clamp_restore_rect(oversized, work).unwrap();
        assert_eq!(clamped, PxRect::new(0, 0, 1920, 962));
    }

    #[test]
    fn drift_gate_allows_three_retries_per_minute() {
        let (s1, ok1) = drift_gate((0, 0), 1_000);
        assert!(ok1);
        let (s2, ok2) = drift_gate(s1, 2_000);
        assert!(ok2);
        let (s3, ok3) = drift_gate(s2, 3_000);
        assert!(ok3);
        let (s4, ok4) = drift_gate(s3, 4_000);
        assert!(!ok4);
        let (_, ok5) = drift_gate(s4, 62_000);
        assert!(ok5);
    }
}
