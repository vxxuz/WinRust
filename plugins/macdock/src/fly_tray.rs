//! The ^ extra (notification area flyout, `H-R1-02`, `ADR-002`).
//!
//! Default mode is **Safe Overflow**: opens without creating a synthetic `Shell_TrayWnd` or
//! broadcasting `TaskbarCreated`, providing safe access to Windows' taskbar corner overflow.
//! In opt-in legacy mode (`MACDOCK_LEGACY_TRAY_HOST=1`), icon targets are detached from
//! `tray::with_icons` before dispatching mouse messages so `RefCell` re-entrancy is impossible.

use std::time::Instant;

use crate::flyout::{white, Cmd, Content, Spot, Ui};
use crate::tray::{self, IconTarget};
use crate::visual_tokens::{
    FLYOUT_TRAY_BANNER_H_DIP, FLYOUT_TRAY_CELL_H_DIP, FLYOUT_TRAY_CELL_W_DIP, FLYOUT_TRAY_WIDTH_DIP,
};

const CELL_W: f32 = FLYOUT_TRAY_CELL_W_DIP;
const CELL_H: f32 = FLYOUT_TRAY_CELL_H_DIP;
const ID_OPEN_OVERFLOW: u32 = 50;
const ID_ICON: u32 = 100;

const WM_MOUSEMOVE: u32 = 0x200;
const WM_LBUTTONDOWN: u32 = 0x201;
const WM_LBUTTONUP: u32 = 0x202;
const WM_RBUTTONDOWN: u32 = 0x204;
const WM_RBUTTONUP: u32 = 0x205;
const WM_CONTEXTMENU: u32 = 0x7B;
const NIN_SELECT: u32 = 0x400;
const NIN_POPUPOPEN: u32 = 0x406;
const NIN_POPUPCLOSE: u32 = 0x407;

pub struct TrayFly {
    opened: Instant,
    hosted: bool,
    safe_overflow: bool,
    /// (hwnd, uid) per drawn cell, so a click finds its icon even if the list changed since
    shown: Vec<(u32, u32)>,
    hot: Option<u32>,
}

impl TrayFly {
    pub fn new() -> TrayFly {
        TrayFly {
            opened: Instant::now(),
            hosted: false,
            safe_overflow: tray::is_safe_overflow_mode(),
            shown: Vec::new(),
            hot: None,
        }
    }

    /// Snapshots `IconTarget` and releases `tray::HOST` borrow BEFORE calling `send_mouse_target`.
    fn icon_target(&self, id: u32) -> Option<IconTarget> {
        let &(h, u) = self.shown.get(id.wrapping_sub(ID_ICON) as usize)?;
        tray::with_icons(|icons| {
            icons
                .and_then(|v| v.iter().find(|i| i.hwnd == h && i.uid == u && i.active()))
                .map(|ic| ic.target())
        })
    }
}

impl Content for TrayFly {
    fn width(&self) -> f32 {
        FLYOUT_TRAY_WIDTH_DIP
    }

    fn opened(&mut self, hwnd: isize) {
        self.opened = Instant::now();
        self.safe_overflow = tray::is_safe_overflow_mode();
        self.hosted = if self.safe_overflow {
            false
        } else {
            tray::start(hwnd)
        };
    }

    fn closing(&mut self) {
        if let Some(id) = self.hot.take() {
            if let Some(target) = self.icon_target(id) {
                tray::send_mouse_target(target, NIN_POPUPCLOSE);
            }
        }
        if self.hosted {
            self.hosted = false;
            tray::stop();
        }
    }

    fn period_ms(&self) -> u32 {
        if self.safe_overflow { 0 } else { 500 }
    }

    fn draw(&mut self, ui: &mut Ui) -> f32 {
        let w = ui.w;
        let hide_od = crate::winrust_adapter::hide_onedrive();

        if self.safe_overflow {
            ui.text_mid(2.0, 9.0, crate::i18n::t("Background apps"), 13.0, 600, white(0xF2), w - 64.0);
            let tag = "Safe";
            let tw = ui.text_w(tag, 10.5, 600);
            let px = w - tw - 14.0;
            ui.fill(px, 1.0, tw + 12.0, 16.0, 8.0, (0x1D, 0x35, 0x26, 0xFF));
            ui.outline(px, 1.0, tw + 12.0, 16.0, 8.0, 1.0, (0x30, 0xD1, 0x58, 0x80));
            ui.text_mid(px + 6.0, 9.0, tag, 10.5, 600, (0x7E, 0xF0, 0x9C, 0xFF), tw + 2.0);

            let mut y = 26.0;
            let note = crate::i18n::t(
                "Safe overflow active: Explorer and WinUI apps keep native tray ownership.",
            );
            let lh = ui.text_wrap(2.0, y, note, 11.5, 400, white(0xB8), w - 4.0);
            y += lh + 10.0;

            let hov = ui.hit(ID_OPEN_OVERFLOW, 0.0, y, w, 28.0);
            ui.fill(
                0.0,
                y,
                w,
                28.0,
                7.0,
                if hov { (0x38, 0x38, 0x42, 0xFF) } else { (0x2E, 0x2E, 0x35, 0xFF) },
            );
            ui.outline(0.0, y, w, 28.0, 7.0, 1.0, (0x76, 0x76, 0x84, 0xFF));
            let btn = crate::i18n::t("Taskbar Corner Settings…");
            let bw = ui.text_w(btn, 12.0, 600).min(w - 16.0);
            ui.text_mid((w - bw) * 0.5, y + 14.0, btn, 12.0, 600, (0xF5, 0xF5, 0xF7, 0xFF), w - 12.0);
            y += 32.0;

            if hide_od {
                y += 4.0;
                let bh = FLYOUT_TRAY_BANNER_H_DIP;
                ui.fill(0.0, y, w, bh, 8.0, (0xFF, 0x9F, 0x0A, 0x26));
                ui.outline(0.5, y + 0.5, w - 1.0, bh - 1.0, 8.0, 1.0, (0xFF, 0x9F, 0x0A, 0x8C));
                let max_w = (w - 16.0).max(40.0);
                let lh = ui.line_h(10.5, 500);
                let lines = ui.wrapped_lines(crate::visual_tokens::TRAY_FILTER_BANNER_TEXT, 10.5, 500, max_w);
                let total_th = lines.len().max(1) as f32 * lh;
                let ty = y + ((bh - total_th) / 2.0).max(0.0);
                for (idx, line) in lines.iter().enumerate() {
                    ui.text(8.0, ty + idx as f32 * lh, line, 10.5, 500, (0xFF, 0xD6, 0x8A, 0xF2), max_w);
                }
                y += bh + 2.0;
            }
            self.shown.clear();
            return y;
        }

        let mut shown = Vec::new();
        let h = tray::with_icons(|icons| {
            let now = Instant::now();
            let all_visible: Vec<&tray::Icon> = icons
                .map(|v| v.iter().filter(|i| i.visible(now)).collect())
                .unwrap_or_default();
            let mut filtered_count = 0usize;
            let visible: Vec<&tray::Icon> = all_visible
                .into_iter()
                .filter(|i| {
                    if hide_od && crate::visual_tokens::is_onedrive_tray_item(&i.name, &i.tip) {
                        filtered_count += 1;
                        false
                    } else {
                        true
                    }
                })
                .collect();
            let n = visible.len();
            let hot_tip = self
                .hot
                .and_then(|id| visible.get(id.wrapping_sub(ID_ICON) as usize))
                .map(|i| {
                    match i
                        .tip
                        .lines()
                        .next()
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                    {
                        Some(t) => t.to_string(),
                        None => i.name.clone(),
                    }
                })
                .filter(|t| !t.is_empty());
            let badge_label = if hide_od && filtered_count > 0 {
                Some(crate::visual_tokens::tray_filter_badge(n, filtered_count))
            } else if n > 0 {
                Some(n.to_string())
            } else {
                None
            };
            let mut badge_w = 34.0f32;
            if let Some(ref lbl) = badge_label {
                let cw = ui.text_w(lbl, 11.5, 400);
                badge_w = cw + 12.0;
                ui.text_mid(w - 2.0 - cw, 9.0, lbl, 11.5, 400, white(0x98), cw + 2.0);
            }
            let title = hot_tip.unwrap_or_else(|| crate::i18n::t("Background apps").into());
            ui.text_mid(2.0, 9.0, &title, 13.0, 600, white(0xF2), (w - badge_w).max(60.0));
            let mut y = 22.0;
            if n == 0 {
                let msg = if !self.hosted {
                    crate::i18n::t("The notification area could not be hosted.")
                } else if self.opened.elapsed().as_secs_f32() < 1.4 {
                    crate::i18n::t("Loading…")
                } else {
                    crate::i18n::t("Nothing running in the background.")
                };
                y += 6.0;
                let lh = ui.text_wrap(4.0, y, msg, 12.0, 400, white(0x80), w - 8.0);
                y += lh + 2.0;
            } else {
                for (i, ic) in visible.iter().enumerate() {
                    let (cx, cy) = ((i % 5) as f32 * CELL_W, y + (i / 5) as f32 * CELL_H);
                    let id = ID_ICON + i as u32;
                    if ui.hit(id, cx, cy, CELL_W, CELL_H) {
                        ui.fill(cx, cy, CELL_W, CELL_H, 9.0, white(0x24));
                    }
                    if let Some(img) = &ic.image {
                        ui.image(img, cx + (CELL_W - 20.0) / 2.0, cy + (CELL_H - 20.0) / 2.0, 20.0, 20.0);
                    }
                    shown.push((ic.hwnd, ic.uid));
                }
                y += n.div_ceil(5) as f32 * CELL_H;
            }
            if hide_od {
                y += 6.0;
                let bh = FLYOUT_TRAY_BANNER_H_DIP;
                ui.fill(0.0, y, w, bh, 8.0, (0xFF, 0x9F, 0x0A, 0x26));
                ui.outline(0.5, y + 0.5, w - 1.0, bh - 1.0, 8.0, 1.0, (0xFF, 0x9F, 0x0A, 0x8C));
                let max_w = (w - 16.0).max(40.0);
                let lh = ui.line_h(10.5, 500);
                let lines = ui.wrapped_lines(crate::visual_tokens::TRAY_FILTER_BANNER_TEXT, 10.5, 500, max_w);
                let total_th = lines.len().max(1) as f32 * lh;
                let ty = y + ((bh - total_th) / 2.0).max(0.0);
                for (idx, line) in lines.iter().enumerate() {
                    ui.text(8.0, ty + idx as f32 * lh, line, 10.5, 500, (0xFF, 0xD6, 0x8A, 0xF2), max_w);
                }
                y += bh + 2.0;
            }
            y
        });
        self.shown = shown;
        h
    }

    fn placed(&mut self, spots: &[Spot], origin: (i32, i32), dpi: f32) {
        if self.safe_overflow {
            return;
        }
        let shown = &self.shown;
        tray::with_icons(|icons| {
            let Some(icons) = icons else { return };
            for s in spots.iter().filter(|s| s.id >= ID_ICON) {
                let Some(&(h, u)) = shown.get((s.id - ID_ICON) as usize) else { continue };
                if let Some(ic) = icons.iter_mut().find(|i| i.hwnd == h && i.uid == u) {
                    let (l, t) = (origin.0 + (s.x * dpi) as i32, origin.1 + (s.y * dpi) as i32);
                    ic.place = windows::Win32::Foundation::RECT {
                        left: l,
                        top: t,
                        right: l + (s.w * dpi) as i32,
                        bottom: t + (s.h * dpi) as i32,
                    };
                }
            }
        });
    }

    fn hover(&mut self, id: Option<u32>) {
        let id = id.filter(|&i| i >= ID_ICON);
        if id == self.hot {
            return;
        }
        if let Some(old) = self.hot {
            if let Some(target) = self.icon_target(old) {
                if target.version >= 4 {
                    tray::send_mouse_target(target, NIN_POPUPCLOSE);
                }
            }
        }
        self.hot = id;
        if let Some(new) = id {
            if let Some(target) = self.icon_target(new) {
                tray::send_mouse_target(target, WM_MOUSEMOVE);
                if target.version >= 4 {
                    tray::send_mouse_target(target, NIN_POPUPOPEN);
                }
            }
        }
    }

    fn press(&mut self, id: u32, _fx: f32) {
        if let Some(target) = self.icon_target(id) {
            tray::send_mouse_target(target, WM_LBUTTONDOWN);
        }
    }

    fn click(&mut self, id: u32, _fx: f32) -> Cmd {
        if id == ID_OPEN_OVERFLOW {
            tray::open_system_tray_overflow();
            return Cmd::Close;
        }
        if id < ID_ICON {
            return Cmd::None;
        }
        if let Some(target) = self.icon_target(id) {
            tray::send_mouse_target(target, WM_LBUTTONUP);
            if target.version >= 3 {
                tray::send_mouse_target(target, NIN_SELECT);
            }
        }
        Cmd::Close
    }

    fn right_click(&mut self, id: u32) -> Cmd {
        if let Some(target) = self.icon_target(id) {
            tray::send_mouse_target(target, WM_RBUTTONDOWN);
            tray::send_mouse_target(target, WM_RBUTTONUP);
            if target.version >= 3 {
                tray::send_mouse_target(target, WM_CONTEXTMENU);
            }
        }
        Cmd::None
    }
}
