//! Physical monitor coordinates; DIPs are local to each monitor's scale.
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromRect, MonitorFromWindow,
    HDC, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, GetWindowPlacement, IsIconic, SM_CXSCREEN, SM_CYSCREEN,
    WINDOWPLACEMENT,
};

/// Physical-pixel auto-hide bottom trigger strip height (`ADR-003`: `max(4, round(3.0 * scale))`).
pub fn auto_hide_trigger_px(scale: f64) -> i32 {
    crate::visual_tokens::auto_hide_trigger_px(scale)
}

/// Physical-pixel near-bottom band height for adaptive `TIMER_EDGE` (`60 ms -> 32 ms`).
pub fn auto_hide_near_band_px(scale: f64) -> i32 {
    crate::visual_tokens::auto_hide_near_band_px(scale)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Display {
    pub id: HMONITOR,
    pub rect: RECT,
    pub scale: f64,
    pub primary: bool,
}

impl Display {
    fn read(id: HMONITOR) -> Option<Self> {
        unsafe {
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(id, &mut info).as_bool() { return None; }
            let (mut dx, mut dy) = (96, 96);
            let scale = if GetDpiForMonitor(id, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 { dx as f64 / 96.0 } else { 1.0 };
            Some(Self { id, rect: info.rcMonitor, scale, primary: info.dwFlags & 1 != 0 })
        }
    }

    pub fn primary() -> Self {
        unsafe {
            let id = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            Self::read(id).unwrap_or_else(|| Self { id, primary: true, scale: 1.0, rect: RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) } })
        }
    }

    pub fn dimensions(self) -> (f64, f64, f64) {
        ((self.rect.right - self.rect.left) as f64 / self.scale, (self.rect.bottom - self.rect.top) as f64 / self.scale, self.scale)
    }

    pub fn bottom_strip(self, height: i32) -> RECT { RECT { top: self.rect.bottom - height, ..self.rect } }

    /// Mirror of [`bottom_strip`](Self::bottom_strip) anchored to the monitor's top edge (used for
    /// upward Genie targets on secondary monitors without a menu bar).
    pub fn top_strip(self, height: i32) -> RECT { RECT { bottom: self.rect.top + height, ..self.rect } }

    pub fn at_bottom(self, p: POINT) -> bool {
        let r = self.bottom_strip(auto_hide_trigger_px(self.scale));
        p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
    }

    /// True when `p` enters the near-bottom pre-trigger band (`TIMER_EDGE` switches `60 -> 32 ms`).
    pub fn near_bottom_edge(self, p: POINT) -> bool {
        let r = self.bottom_strip(auto_hide_near_band_px(self.scale));
        p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
    }
}

/// Work area and scale of the monitor from which the user opens the Apps window.
pub fn cursor_work_area() -> (RECT, f64) {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let id = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let display = Display::read(id).unwrap_or_else(Display::primary);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let rect = if GetMonitorInfoW(display.id, &mut info).as_bool() { info.rcWork } else { display.rect };
        (rect, display.scale)
    }
}

/// Monitor that hosts `h`, using `WINDOWPLACEMENT::rcNormalPosition` when minimized so restored
/// animations stay on their originating display instead of `(-32000, -32000)`.
pub fn for_window_restored(h: HWND) -> Display {
    unsafe {
        if !h.0.is_null() && IsIconic(h).as_bool() {
            let mut wp = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(h, &mut wp).is_ok() {
                let rc = wp.rcNormalPosition;
                if rc.right > rc.left && rc.bottom > rc.top {
                    let id = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
                    if let Some(d) = Display::read(id) {
                        return d;
                    }
                }
            }
        }
        let id = if h.0.is_null() {
            MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY)
        } else {
            MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST)
        };
        Display::read(id).unwrap_or_else(Display::primary)
    }
}

pub fn secondary() -> Vec<Display> {
    unsafe extern "system" fn each(id: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        if let Some(d) = Display::read(id).filter(|d| !d.primary) { (*(data.0 as *mut Vec<Display>)).push(d); }
        true.into()
    }
    let mut out = Vec::new();
    unsafe { let _ = EnumDisplayMonitors(HDC::default(), None, Some(each), LPARAM(&mut out as *mut _ as isize)); }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secondary_above_left_with_mixed_dpi() {
        let d = Display { id: HMONITOR::default(), primary: false, scale: 1.5, rect: RECT { left: -1920, top: -1080, right: 0, bottom: 0 } };
        assert_eq!(d.dimensions(), (1280.0, 720.0, 1.5));
        assert_eq!(d.bottom_strip(90).top, -90);
        assert_eq!(d.top_strip(45).top, -1080);
        assert_eq!(d.top_strip(45).bottom, -1035);
        assert!(d.at_bottom(POINT { x: -1920, y: -2 }));
        assert!(d.at_bottom(POINT { x: -1920, y: -5 }));
        assert!(!d.at_bottom(POINT { x: -1920, y: -6 }));
        assert!(d.near_bottom_edge(POINT { x: -1920, y: -20 }));
        assert!(!d.at_bottom(POINT { x: 0, y: -1 }));
        assert!(!d.at_bottom(POINT { x: -1, y: 0 }));
    }

    #[test]
    fn auto_hide_trigger_scales_across_4_dpi() {
        assert_eq!(auto_hide_trigger_px(1.0), 4);
        assert_eq!(auto_hide_trigger_px(1.25), 4);
        assert_eq!(auto_hide_trigger_px(1.5), 5);
        assert_eq!(auto_hide_trigger_px(2.0), 6);
    }
}
