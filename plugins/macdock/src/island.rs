//! Dynamic Island Win32 layered overlay (`IslandOverlay`, Option A1: `tiny-skia` +
//! `WS_EX_LAYERED`), coalesced `WM_ISLAND_DATA` IPC channel, thin `IslandUi<'a>`
//! drawing helper (`0` edits to `flyout.rs`), and `IslandTabRenderer` trait.
//!
//! BGRA channel-swap contract (anti-double-swap):
//! - `gfx::text_ex` and `gfx::shadow` expect straight `(r, g, b)` / `(r, g, b, a)`
//!   and swap `R <-> B` internally when writing premultiplied BGRA DIB pixels.
//! - `tiny_skia::Paint::set_color` on DIB BGRA surfaces MUST swap `R <-> B` via
//!   `crate::flyout::rgba` / `crate::flyout::rgba4`.

use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use tiny_skia::{
    BlendMode, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Mask,
    Paint, Path, PathBuilder, Pixmap, PixmapPaint, Point, RadialGradient, SpreadMode, Stroke,
    Transform,
};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::flyout::{rgba, rgba4, white, Spot};
use crate::gfx::{self, Font, Surface};
pub use crate::island_fsm::{
    IslandAction, IslandCollapsedSummary, IslandRenderCtx, IslandTabHost, IslandTabId,
    IslandVisualMode, WM_ISLAND_ANIM_DONE_OFFSET, WM_ISLAND_DATA_OFFSET,
};
use crate::island_fsm::{IslandEffect, IslandEvent, IslandFsm, IslandState};
use crate::island_layout::{self, ExpandedLayout};
use crate::menubar::MenuBar;
use crate::visual_tokens as vt;
use crate::{push, Ev};

/// Coalesced worker-to-UI wake message posted to `MenuBar.hwnd` (`WM_APP + 50`).
pub const WM_ISLAND_DATA: u32 = WM_APP + WM_ISLAND_DATA_OFFSET;

/// Internal animation-settled notification (`WM_APP + 51`).
#[allow(dead_code)]
pub(crate) const WM_ISLAND_ANIM_DONE: u32 = WM_APP + WM_ISLAND_ANIM_DONE_OFFSET;

static NOTIFY_HWND: AtomicIsize = AtomicIsize::new(0);
static PENDING_MASK: AtomicU32 = AtomicU32::new(0);
static DATA_GEN: AtomicU32 = AtomicU32::new(0);

/// Registers `MenuBar.hwnd` as the permanent target for [`notify_data`].
/// Pass `0` during shutdown. If worker bits arrived before registration, flushes
/// a single coalesced `WM_ISLAND_DATA` message immediately.
pub(crate) fn set_notify_hwnd(hwnd: isize) {
    NOTIFY_HWND.store(hwnd, Ordering::Release);
    if hwnd != 0 {
        let pending = PENDING_MASK.load(Ordering::Acquire);
        if pending != 0 {
            let generation = DATA_GEN.load(Ordering::Relaxed);
            unsafe {
                let _ = PostMessageW(
                    HWND(hwnd as *mut _),
                    WM_ISLAND_DATA,
                    WPARAM(pending as usize),
                    LPARAM(generation as isize),
                );
            }
        }
    }
}

/// Coalesces `mask` into the shared atomic bitmask and posts `WM_ISLAND_DATA`
/// to `MenuBar.hwnd` only on the `0 -> non-zero` transition (`prev == 0`).
pub(crate) fn notify_data(mask: u32) {
    if mask == 0 {
        return;
    }
    let prev = PENDING_MASK.fetch_or(mask, Ordering::AcqRel);
    let generation = DATA_GEN.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    let hwnd = NOTIFY_HWND.load(Ordering::Acquire);
    if prev == 0 && hwnd != 0 {
        unsafe {
            let _ = PostMessageW(
                HWND(hwnd as *mut _),
                WM_ISLAND_DATA,
                WPARAM(mask as usize),
                LPARAM(generation as isize),
            );
        }
    }
}

/// Atomically drains the coalesced pending mask and merges `wparam_mask`.
pub(crate) fn take_pending_mask(wparam_mask: u32) -> u32 {
    PENDING_MASK.swap(0, Ordering::AcqRel) | wparam_mask
}

/// Thin immediate-mode drawing context for Dynamic Island tabs (`0` edits to `flyout.rs`).
///
/// Method signatures mirror `flyout::Ui` 1:1 in content-local DIPs (`360 × 220` nominal).
/// All color parameters are straight `(r, g, b, a)`; shape fills/strokes swap `R <-> B`
/// via `flyout::rgba`, while text calls forward straight `(r, g, b)` to `gfx::text_ex`.
pub struct IslandUi<'a> {
    pm: &'a mut Pixmap,
    ctx: IslandRenderCtx,
    pub pressed: Option<u32>,
    spots: &'a mut Vec<Spot>,
    pub w: f32,
}

#[allow(dead_code)]
impl<'a> IslandUi<'a> {
    pub(crate) fn new(
        pm: &'a mut Pixmap,
        ctx: IslandRenderCtx,
        spots: &'a mut Vec<Spot>,
    ) -> Self {
        Self {
            pm,
            w: ctx.w,
            ctx,
            pressed: None,
            spots,
        }
    }

    fn tf(&self) -> Transform {
        Transform::from_row(
            self.ctx.s,
            0.0,
            0.0,
            self.ctx.s,
            self.ctx.ox * self.ctx.s,
            self.ctx.oy * self.ctx.s,
        )
    }

    fn font(&self, size: f32, weight: i32, icons: bool) -> Font {
        Font {
            face: if icons { gfx::ICONS } else { gfx::ui_face() },
            px: (size * self.ctx.s).round().max(1.0) as i32,
            weight,
        }
    }

    fn draw_text(&mut self, x: f32, y: f32, s: &str, f: Font, c: (u8, u8, u8, u8)) -> f32 {
        if c.3 == 0 || s.is_empty() {
            return 0.0;
        }
        // `gfx::text_ex` receives straight RGB (swaps R <-> B internally).
        let Some(t) = gfx::text_ex(s, f, (c.0, c.1, c.2)) else {
            return 0.0;
        };
        let w = (t.width() as f32 - 2.0) / self.ctx.s;
        let paint = PixmapPaint {
            opacity: c.3 as f32 / 255.0,
            ..Default::default()
        };
        let px = ((self.ctx.ox + x) * self.ctx.s).round() as i32;
        let py = ((self.ctx.oy + y) * self.ctx.s).round() as i32;
        self.pm
            .draw_pixmap(px, py, t.as_ref(), &paint, Transform::identity(), None);
        w
    }

    pub fn ctx(&self) -> &IslandRenderCtx {
        &self.ctx
    }

    pub fn scale(&self) -> f32 {
        self.ctx.s
    }

    pub fn pm_mut(&mut self) -> &mut Pixmap {
        self.pm
    }

    pub fn spots(&self) -> &[Spot] {
        self.spots
    }

    pub fn hovered(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        self.ctx
            .mouse
            .is_some_and(|(mx, my)| mx >= x && mx < x + w && my >= y && my < y + h)
    }

    pub fn hit(&mut self, id: u32, x: f32, y: f32, w: f32, h: f32) -> bool {
        self.spots.push(Spot { id, x, y, w, h });
        self.hovered(x, y, w, h)
    }

    pub fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: (u8, u8, u8, u8)) {
        if c.3 == 0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        if let Some(p) = gfx::rrect(x, y, w, h, r) {
            let mut paint = Paint::default();
            paint.set_color(rgba(c));
            paint.anti_alias = true;
            let tf = self.tf();
            self.pm.fill_path(&p, &paint, FillRule::Winding, tf, None);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn outline(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        width: f32,
        c: (u8, u8, u8, u8),
    ) {
        if c.3 == 0 || width <= 0.0 || w <= width || h <= width {
            return;
        }
        let inner_r = (r - width * 0.5).max(0.0);
        if let Some(p) = gfx::rrect(
            x + width * 0.5,
            y + width * 0.5,
            w - width,
            h - width,
            inner_r,
        ) {
            let mut paint = Paint::default();
            paint.set_color(rgba(c));
            paint.anti_alias = true;
            let tf = self.tf();
            self.pm.stroke_path(
                &p,
                &paint,
                &Stroke {
                    width,
                    ..Default::default()
                },
                tf,
                None,
            );
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: (u8, u8, u8, u8)) {
        if c.3 == 0 || r <= 0.0 {
            return;
        }
        if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
            let mut paint = Paint::default();
            paint.set_color(rgba(c));
            paint.anti_alias = true;
            let tf = self.tf();
            self.pm.fill_path(&p, &paint, FillRule::Winding, tf, None);
        }
    }

    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: (u8, u8, u8, u8)) {
        if c.3 == 0 || width <= 0.0 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(x0, y0);
        pb.line_to(x1, y1);
        if let Some(p) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color(rgba(c));
            paint.anti_alias = true;
            let tf = self.tf();
            self.pm.stroke_path(
                &p,
                &paint,
                &Stroke {
                    width,
                    line_cap: LineCap::Round,
                    ..Default::default()
                },
                tf,
                None,
            );
        }
    }

    /// Strokes a smooth sine-wave curve from `(x0, cy)` to `(x0 + span, cy)`.
    /// Amplitude tapers smoothly to zero at both endpoints so it joins cleanly to thumbs.
    #[allow(clippy::too_many_arguments)]
    pub fn wave_line(
        &mut self,
        x0: f32,
        cy: f32,
        span: f32,
        amplitude: f32,
        wavelength: f32,
        phase: f32,
        width: f32,
        c: (u8, u8, u8, u8),
    ) {
        if c.3 == 0 || width <= 0.0 || span <= 0.5 {
            return;
        }
        let wl = wavelength.max(4.0);
        let steps = ((span / 1.5).ceil() as usize).clamp(2, 512);
        let taper = 6.0f32.min(span * 0.25);
        let mut pb = PathBuilder::new();
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let dx = t * span;
            let env = if taper > 0.01 {
                let left = (dx / taper).clamp(0.0, 1.0);
                let right = ((span - dx) / taper).clamp(0.0, 1.0);
                let e = left.min(right);
                e * e * (3.0 - 2.0 * e)
            } else {
                1.0
            };
            let y = cy + (dx * std::f32::consts::TAU / wl - phase).sin() * amplitude * env;
            if i == 0 {
                pb.move_to(x0 + dx, y);
            } else {
                pb.line_to(x0 + dx, y);
            }
        }
        if let Some(p) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color(rgba(c));
            paint.anti_alias = true;
            let tf = self.tf();
            self.pm.stroke_path(
                &p,
                &paint,
                &Stroke {
                    width,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Default::default()
                },
                tf,
                None,
            );
        }
    }

    pub fn divider(&mut self, y: f32) {
        let w = self.w;
        self.fill(0.0, y, w, 1.0, 0.0, white(0x1A));
    }

    pub fn row(&mut self, id: u32, x: f32, y: f32, w: f32, h: f32) -> bool {
        let hov = self.hit(id, x, y, w, h);
        if hov {
            self.fill(x, y, w, h, 8.0, white(0x1C));
        }
        hov
    }

    pub fn text_w(&self, s: &str, size: f32, weight: i32) -> f32 {
        gfx::measure(s, self.font(size, weight, false)).0 as f32 / self.ctx.s
    }

    pub fn line_h(&self, size: f32, weight: i32) -> f32 {
        gfx::measure("Ag", self.font(size, weight, false)).1 as f32 / self.ctx.s
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &mut self,
        x: f32,
        y: f32,
        s: &str,
        size: f32,
        weight: i32,
        c: (u8, u8, u8, u8),
        max_w: f32,
    ) -> f32 {
        let f = self.font(size, weight, false);
        let mut owned = s.to_string();
        if max_w > 0.0 && gfx::measure(&owned, f).0 as f32 / self.ctx.s > max_w {
            while !owned.is_empty()
                && gfx::measure(&format!("{owned}…"), f).0 as f32 / self.ctx.s > max_w
            {
                owned.pop();
            }
            owned.push('…');
        }
        self.draw_text(x, y, &owned, f, c)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text_mid(
        &mut self,
        x: f32,
        cy: f32,
        s: &str,
        size: f32,
        weight: i32,
        c: (u8, u8, u8, u8),
        max_w: f32,
    ) -> f32 {
        let h = self.line_h(size, weight);
        self.text(x, cy - h * 0.5, s, size, weight, c, max_w)
    }

    pub fn glyph(&mut self, cx: f32, cy: f32, g: char, size: f32, c: (u8, u8, u8, u8)) {
        let f = self.font(size, 400, true);
        let mut buf = [0u8; 4];
        let s = g.encode_utf8(&mut buf);
        let (w, h) = gfx::measure(s, f);
        self.draw_text(
            cx - w as f32 / self.ctx.s * 0.5,
            cy - h as f32 / self.ctx.s * 0.5,
            s,
            f,
            c,
        );
    }

    pub fn image(&mut self, img: &Pixmap, x: f32, y: f32, w: f32, h: f32) {
        if img.width() == 0 || img.height() == 0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let s = self.ctx.s;
        let tf = Transform::from_row(
            w * s / img.width() as f32,
            0.0,
            0.0,
            h * s / img.height() as f32,
            (self.ctx.ox + x) * s,
            (self.ctx.oy + y) * s,
        );
        gfx::draw_pixmap_aa(
            &mut self.pm.as_mut(),
            img,
            1.0,
            tiny_skia::FilterQuality::Bicubic,
            tf,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn image_rounded(
        &mut self,
        img: &Pixmap,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        clip: (f32, f32, f32, f32),
        r: f32,
    ) {
        if img.width() == 0 || img.height() == 0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let s = self.ctx.s;
        let Some(mut mask) = Mask::new(self.pm.width(), self.pm.height()) else {
            return;
        };
        if let Some(p) = gfx::rrect(
            (self.ctx.ox + clip.0) * s,
            (self.ctx.oy + clip.1) * s,
            clip.2 * s,
            clip.3 * s,
            r * s,
        ) {
            mask.fill_path(&p, FillRule::Winding, true, Transform::identity());
        }
        let tf = Transform::from_row(
            w * s / img.width() as f32,
            0.0,
            0.0,
            h * s / img.height() as f32,
            (self.ctx.ox + x) * s,
            (self.ctx.oy + y) * s,
        );
        let paint = PixmapPaint {
            quality: tiny_skia::FilterQuality::Bicubic,
            ..Default::default()
        };
        self.pm
            .draw_pixmap(0, 0, img.as_ref(), &paint, tf, Some(&mask));
    }

    pub fn wrapped_lines(&self, s: &str, size: f32, weight: i32, max_w: f32) -> Vec<String> {
        let mut lines = Vec::new();
        let mut cur = String::new();
        for word in s.split_whitespace() {
            let next = if cur.is_empty() {
                word.to_string()
            } else {
                format!("{cur} {word}")
            };
            if self.text_w(&next, size, weight) <= max_w {
                cur = next;
                continue;
            }
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            for ch in word.chars() {
                let prev = cur.len();
                cur.push(ch);
                if prev > 0 && self.text_w(&cur, size, weight) > max_w {
                    cur.truncate(prev);
                    lines.push(std::mem::take(&mut cur));
                    cur.push(ch);
                }
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        lines
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text_wrap(
        &mut self,
        x: f32,
        y: f32,
        s: &str,
        size: f32,
        weight: i32,
        c: (u8, u8, u8, u8),
        max_w: f32,
    ) -> f32 {
        let lh = self.line_h(size, weight);
        let lines = self.wrapped_lines(s, size, weight, max_w);
        for (i, line) in lines.iter().enumerate() {
            self.text(x, y + i as f32 * lh, line, size, weight, c, 0.0);
        }
        lines.len() as f32 * lh
    }

    #[allow(clippy::too_many_arguments)]
    pub fn layer(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        opacity: f32,
        zoom: f32,
        fade: [f32; 4],
        f: impl FnOnce(&mut IslandUi<'_>),
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let s = self.ctx.s;
        let (dx0, dy0) = (
            ((self.ctx.ox + x) * s).floor(),
            ((self.ctx.oy + y) * s).floor(),
        );
        let (dw, dh) = ((w * s).ceil() as u32 + 1, (h * s).ceil() as u32 + 1);
        let Some(mut pm) = Pixmap::new(dw, dh) else {
            return;
        };
        let n0 = self.spots.len();
        let inside = |p: &(f32, f32)| p.0 >= x && p.0 < x + w && p.1 >= y && p.1 < y + h;
        let child_ctx = IslandRenderCtx {
            ox: self.ctx.ox - dx0 / s,
            oy: self.ctx.oy - dy0 / s,
            mouse: self.ctx.mouse.filter(inside),
            ..self.ctx
        };
        {
            let mut ui = IslandUi {
                pm: &mut pm,
                ctx: child_ctx,
                pressed: self.pressed,
                spots: &mut *self.spots,
                w: self.w,
            };
            f(&mut ui);
        }
        let added: Vec<Spot> = self.spots.drain(n0..).collect();
        for sp in added {
            let (l, t, r, b) = (
                sp.x.max(x),
                sp.y.max(y),
                (sp.x + sp.w).min(x + w),
                (sp.y + sp.h).min(y + h),
            );
            if r > l && b > t {
                self.spots.push(Spot {
                    id: sp.id,
                    x: l,
                    y: t,
                    w: r - l,
                    h: b - t,
                });
            }
        }
        if opacity <= 0.0 {
            return;
        }
        let smooth = |v: f32| v * v * (3.0 - 2.0 * v);
        let (fw, fh) = (dw as usize, dh as usize);
        let data = pm.data_mut();
        for (k, &edge) in fade.iter().enumerate() {
            let n = (edge * s).ceil() as usize;
            if n == 0 {
                continue;
            }
            for i in 0..n.min(if k < 2 { fh } else { fw }) {
                let a = smooth((i as f32 + 0.5) / n as f32);
                let m = (a * 256.0) as u32;
                if k < 2 {
                    let row = if k == 0 { i } else { fh - 1 - i };
                    for b in &mut data[row * fw * 4..(row + 1) * fw * 4] {
                        *b = ((*b as u32 * m) >> 8) as u8;
                    }
                } else {
                    let col = if k == 2 { i } else { fw - 1 - i };
                    for row in 0..fh {
                        let o = (row * fw + col) * 4;
                        for b in &mut data[o..o + 4] {
                            *b = ((*b as u32 * m) >> 8) as u8;
                        }
                    }
                }
            }
        }
        let quality = if (zoom - 1.0).abs() > 0.0005 {
            tiny_skia::FilterQuality::Bilinear
        } else {
            tiny_skia::FilterQuality::Nearest
        };
        let paint = PixmapPaint {
            opacity: opacity.min(1.0),
            quality,
            ..Default::default()
        };
        let (cx, cy) = (dw as f32 * 0.5, dh as f32 * 0.5);
        let tf = Transform::from_row(
            zoom,
            0.0,
            0.0,
            zoom,
            dx0 + cx - cx * zoom,
            dy0 + cy - cy * zoom,
        );
        self.pm.draw_pixmap(0, 0, pm.as_ref(), &paint, tf, None);
    }
}

/// Win32 rendering companion trait implemented by `island_tabs::IslandTabs`.
pub trait IslandTabRenderer: IslandTabHost {
    fn draw(&mut self, tab: IslandTabId, ui: &mut IslandUi<'_>, ctx: &IslandRenderCtx);
    fn on_hover(&mut self, _tab: IslandTabId, _pos: Option<(f32, f32)>) -> bool {
        false
    }
    fn take_dirty_disk_drive(&mut self) -> Option<Option<char>> {
        None
    }
    fn shutdown(&mut self);
}

/// Events posted from `IslandOverlay`'s window procedure to `Ev::Island`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandEv {
    Move(i32, i32),
    Leave,
    Down(i32, i32),
    Up(i32, i32),
    Wheel(i32),
    Key(u32),
    Deactivated,
    CancelCapture,
    SettingChanged,
    Timer(usize),
}

/// Sub-shell token literals not listed in the 78 `visual_tokens.rs` `pub const`
/// delta (each tagged with its canonical `dsg4_sa1-design-tokens.json` `v3.0.0` path).
#[allow(dead_code)]
const COLOR_RIM_TRANSPARENT: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x24]; // component.dynamic_island.rim_transparent_rgba8
#[allow(dead_code)]
const COLOR_GRIP_PILL: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x44]; // glossy-doff grip pill
#[allow(dead_code)]
const COLOR_TAB_STRIP_BG: [u8; 4] = [0x00, 0x00, 0x00, 0x46]; // recessed smoked doff track
#[allow(dead_code)]
const COLOR_TAB_STRIP_RIM: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x1A]; // subtle glossy track hairline
const COLOR_TAB_ACTIVE_FILL: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x24]; // elevated glossy active circle
const COLOR_TAB_ACTIVE_RIM: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x34]; // specular active button rim
const COLOR_TAB_HOVER_FILL: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x18]; // subtle hover circle
const COLOR_TAB_ACTIVE_INK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xFF]; // component.dynamic_island.tab_active_ink_rgba8
const COLOR_A11Y07_WHITE_69: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xB0]; // primitive.color.neutral.white_69 (A11Y-07)
const COLOR_ISLAND_FOCUS_RING: [u8; 4] = [0x8A, 0xC4, 0xFF, 0xFF]; // component.dynamic_island.focus_ring_dark_rgba8
const COLOR_COLLAPSE_BTN_BG: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x10]; // glossy-doff collapse button idle
const COLOR_COLLAPSE_BTN_HOVER: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x24]; // glossy-doff collapse button hover
const COLOR_COLLAPSE_BTN_RIM: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x22]; // subtle glossy button rim

/// BoringNotch wide landscape Dynamic Island shell geometry (DIP).
pub(crate) const BORING_OUTER_W_DIP: f32 = 548.0;
pub(crate) const BORING_OUTER_H_DIP: f32 = 188.0;
pub(crate) const BORING_HEADER_H_DIP: f32 = 34.0;
pub(crate) const BORING_CONTENT_W_DIP: f32 = 492.0;
pub(crate) const BORING_CONTENT_H_DIP: f32 = 138.0;
const BORING_PAD_X_DIP: f32 = 16.0;
const BORING_BOTTOM_PAD_DIP: f32 = 14.0;
const BORING_TAB_BTN_SZ: f32 = 24.0;
const BORING_TAB_BTN_GAP: f32 = 6.0;

fn compute_boring_layout(screen_w: f32, work_h: f32, anchor_cx: f32) -> ExpandedLayout {
    let sh = island_layout::SHOULDER_DIP;
    let margin = island_layout::SHADOW_MARGIN_DIP;
    let edge = island_layout::SCREEN_EDGE_MARGIN_DIP;
    let max_avail_w = (screen_w - 2.0 * edge).max(360.0);
    let outer_w_dip = BORING_OUTER_W_DIP.min(max_avail_w);
    let body_w_dip = (outer_w_dip - 2.0 * sh).max(320.0);
    let outer_h_dip = BORING_OUTER_H_DIP.min((work_h - 8.0).max(160.0));
    let content_w_dip = (body_w_dip - 2.0 * BORING_PAD_X_DIP).max(288.0);
    let content_y_local_dip = BORING_HEADER_H_DIP + 2.0;
    let content_h_dip = (outer_h_dip - content_y_local_dip - BORING_BOTTOM_PAD_DIP).max(110.0);

    let half_w = outer_w_dip * 0.5;
    let min_x = edge;
    let max_x = (screen_w - edge - outer_w_dip).max(min_x);
    let raw_x = anchor_cx - half_w;
    let outer_x_screen_dip = raw_x.clamp(min_x, max_x);
    let clamped = (outer_x_screen_dip - raw_x).abs() > 0.01
        || (outer_w_dip - BORING_OUTER_W_DIP).abs() > 0.01;

    let surface_x_dip = outer_x_screen_dip - margin;
    let outer_x_local_dip = margin;
    let surface_w_dip = outer_w_dip + 2.0 * margin;
    let surface_h_dip = outer_h_dip + margin;
    let content_x_local_dip = outer_x_local_dip + sh + BORING_PAD_X_DIP;
    let anchor_cx_local_dip = (anchor_cx - surface_x_dip)
        .clamp(outer_x_local_dip + sh + 16.0, outer_x_local_dip + outer_w_dip - sh - 16.0);

    ExpandedLayout {
        surface_x_dip,
        outer_x_screen_dip,
        outer_x_local_dip,
        surface_w_dip,
        surface_h_dip,
        outer_w_dip,
        body_w_dip,
        outer_h_dip,
        content_x_local_dip,
        content_y_local_dip,
        content_w_dip,
        content_h_dip,
        anchor_cx_local_dip,
        clamped,
    }
}

fn boring_tab_rect_local(layout: &ExpandedLayout, index: usize) -> (f32, f32, f32, f32) {
    let x = layout.content_x_local_dip + index as f32 * (BORING_TAB_BTN_SZ + BORING_TAB_BTN_GAP);
    let y = (BORING_HEADER_H_DIP - BORING_TAB_BTN_SZ) * 0.5 + 1.0;
    (x, y, BORING_TAB_BTN_SZ, BORING_TAB_BTN_SZ)
}

fn boring_tab_index_at(layout: &ExpandedLayout, x_local: f32, y_local: f32) -> Option<usize> {
    for i in 0..island_layout::TAB_COUNT {
        let (tx, ty, tw, th) = boring_tab_rect_local(layout, i);
        if x_local >= tx && x_local < tx + tw && y_local >= ty && y_local < ty + th {
            return Some(i);
        }
    }
    None
}

fn boring_collapse_btn_rect_local(layout: &ExpandedLayout) -> (f32, f32, f32, f32) {
    let x = layout.content_x_local_dip + layout.content_w_dip - BORING_TAB_BTN_SZ;
    let y = (BORING_HEADER_H_DIP - BORING_TAB_BTN_SZ) * 0.5 + 1.0;
    (x, y, BORING_TAB_BTN_SZ, BORING_TAB_BTN_SZ)
}

fn read_battery() -> Option<(u8, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_ok()
        && s.BatteryLifePercent <= 100
        && (s.BatteryFlag & 128) == 0
    {
        let charging = s.ACLineStatus == 1 || (s.BatteryFlag & 8) != 0;
        Some((s.BatteryLifePercent, charging))
    } else {
        None
    }
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let t = t.clamp(0.0, 1.0);
    (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8
}

/// Renders the Glossy Doff (smoked satin matte + glossy wet-glass top reflection +
/// subtle bottom refraction) body inside an already-built Dynamic Island notch `path`.
/// Caller handles High Contrast separately; this runs for Win11Dark / Win10Fallback.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_glossy_doff_fill(
    pm: &mut Pixmap,
    path: &Path,
    x0_px: f32,
    outer_w_px: f32,
    h_px: f32,
    dpi: f32,
    hover: bool,
    solid_mix: f32,
    replace_base: bool,
) {
    let h = h_px.max(1.0);
    let w = outer_w_px.max(1.0);
    let solid = solid_mix.clamp(0.0, 1.0);

    // 1. Base smoked doff satin vertical gradient.
    let a0 = lerp_u8(226, 250, solid);
    let a1 = lerp_u8(236, 252, solid);
    let a2 = lerp_u8(242, 254, solid);
    let a3 = lerp_u8(238, 252, solid);
    let top_rgb = if hover { (50, 54, 66) } else { (42, 45, 55) };
    let mut base_paint = Paint::default();
    base_paint.anti_alias = true;
    base_paint.blend_mode = if replace_base {
        BlendMode::Source
    } else {
        BlendMode::SourceOver
    };
    if let Some(grad) = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(0.0, h),
        vec![
            GradientStop::new(0.0, rgba((top_rgb.0, top_rgb.1, top_rgb.2, a0))),
            GradientStop::new(0.32, rgba((20, 22, 28, a1))),
            GradientStop::new(0.76, rgba((13, 14, 19, a2))),
            GradientStop::new(1.0, rgba((26, 29, 38, a3))),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        base_paint.shader = grad;
    } else {
        base_paint.set_color(rgba((18, 19, 24, a1)));
    }
    pm.fill_path(path, &base_paint, FillRule::Winding, Transform::identity(), None);

    // 2. Soft upper-center satin doff diffusion bloom (velvet frosted depth).
    let cx = x0_px + w * 0.5;
    let rad = (w * 0.52).max(h * 0.85);
    if let Some(bloom) = RadialGradient::new(
        Point::from_xy(cx, -h * 0.10),
        Point::from_xy(cx, -h * 0.10),
        rad,
        vec![
            GradientStop::new(0.0, rgba((255, 255, 255, if hover { 34 } else { 24 }))),
            GradientStop::new(0.55, rgba((210, 222, 248, if hover { 12 } else { 8 }))),
            GradientStop::new(1.0, rgba((255, 255, 255, 0))),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let mut bp = Paint::default();
        bp.anti_alias = true;
        bp.shader = bloom;
        pm.fill_path(path, &bp, FillRule::Winding, Transform::identity(), None);
    }

    // 3. Crisp glossy top specular reflection band (wet-glass sheen).
    let gloss_h = (h * 0.45).min(42.0 * dpi).max(8.0 * dpi);
    if let Some(gloss) = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(0.0, gloss_h),
        vec![
            GradientStop::new(0.0, rgba((255, 255, 255, if hover { 84 } else { 68 }))),
            GradientStop::new(0.22, rgba((255, 255, 255, if hover { 38 } else { 28 }))),
            GradientStop::new(0.60, rgba((255, 255, 255, if hover { 11 } else { 7 }))),
            GradientStop::new(1.0, rgba((255, 255, 255, 0))),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let mut gp = Paint::default();
        gp.anti_alias = true;
        gp.shader = gloss;
        pm.fill_path(path, &gp, FillRule::Winding, Transform::identity(), None);
    }

    // 4. Subtle bottom internal glass catchlight along the lower lip.
    let lip_h = (h * 0.22).min(22.0 * dpi).max(4.0 * dpi);
    if let Some(lip) = LinearGradient::new(
        Point::from_xy(0.0, (h - lip_h).max(0.0)),
        Point::from_xy(0.0, h),
        vec![
            GradientStop::new(0.0, rgba((255, 255, 255, 0))),
            GradientStop::new(0.68, rgba((195, 215, 255, if hover { 15 } else { 10 }))),
            GradientStop::new(1.0, rgba((255, 255, 255, if hover { 30 } else { 20 }))),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let mut lp = Paint::default();
        lp.anti_alias = true;
        lp.shader = lip;
        pm.fill_path(path, &lp, FillRule::Winding, Transform::identity(), None);
    }
}

/// Strokes the Glossy Doff glass rim (inner dark thickness bevel + dual-tone glossy specular rim).
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_glossy_doff_rim(
    pm: &mut Pixmap,
    x0_px: f32,
    bw_px: f32,
    h_px: f32,
    r_px: f32,
    sh_px: f32,
    rim_w_px: f32,
    hover: bool,
) {
    let w_px = rim_w_px.max(1.0);
    // Inner dark glass bevel for thick smoked-glass depth.
    if let Some(inner) = island_layout::build_notch_rim_inset_path(
        x0_px,
        0.0,
        bw_px,
        h_px,
        r_px,
        sh_px,
        w_px * 1.55,
    ) {
        let mut ip = Paint::default();
        ip.set_color(rgba((0, 0, 0, 88)));
        ip.anti_alias = true;
        pm.stroke_path(
            &inner,
            &ip,
            &Stroke {
                width: (w_px * 1.15).max(1.0),
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
    }

    // Outer dual-tone specular glass hairline (bright crown + soft frosted sides + bottom catchlight).
    if let Some(rim) = island_layout::build_notch_rim_inset_path(
        x0_px,
        0.0,
        bw_px,
        h_px,
        r_px,
        sh_px,
        w_px * 0.5,
    ) {
        let mut rp = Paint::default();
        rp.anti_alias = true;
        if let Some(grad) = LinearGradient::new(
            Point::from_xy(0.0, 0.0),
            Point::from_xy(0.0, h_px.max(1.0)),
            vec![
                GradientStop::new(0.0, rgba((255, 255, 255, if hover { 164 } else { 132 }))),
                GradientStop::new(0.28, rgba((255, 255, 255, if hover { 74 } else { 54 }))),
                GradientStop::new(0.72, rgba((255, 255, 255, if hover { 54 } else { 38 }))),
                GradientStop::new(1.0, rgba((255, 255, 255, if hover { 128 } else { 96 }))),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            rp.shader = grad;
        } else {
            rp.set_color(rgba((255, 255, 255, if hover { 96 } else { 68 })));
        }
        pm.stroke_path(
            &rim,
            &rp,
            &Stroke {
                width: w_px,
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
    }
}

const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_TAB: usize = 1;
const TIMER_BUFFER_DROP: usize = 2;
const TIMER_CLOCK_POLL: usize = 3;
const CLOCK_POLL_MS: u32 = 250;
const ANIM_MIN_INTERVAL_MS: u64 = 10; // <= 100 Hz (matches flyout.rs:1022)
const MAX_DT_MS: f32 = 250.0;
const VK_TAB_CODE: u32 = 0x09;
const VK_ESCAPE_CODE: u32 = 0x1B;
const VK_LEFT_CODE: u32 = 0x25;
const VK_RIGHT_CODE: u32 = 0x27;

#[derive(Clone, Copy, Default)]
struct HitState {
    hwnd: isize,
    visible: bool,
    click_through: bool,
    win_x_px: i32,
    win_y_px: i32,
    dpi: f32,
    x0_local_dip: f32,
    body_w_dip: f32,
    h_dip: f32,
    r_dip: f32,
    s_dip: f32,
}

thread_local! {
    static HIT_STATE: Cell<HitState> = const { Cell::new(HitState {
        hwnd: 0,
        visible: false,
        click_through: false,
        win_x_px: 0,
        win_y_px: 0,
        dpi: 1.0,
        x0_local_dip: 0.0,
        body_w_dip: 0.0,
        h_dip: 0.0,
        r_dip: 0.0,
        s_dip: 0.0,
    }) };
}

/// Resolves the active shell & accessibility mode per `dsg4_sa3-accessibility-fallback-spec.md` §3.3:
/// High Contrast (`SPI_GETHIGHCONTRAST`) > Windows 10 Fallback (`os_build < 22000`) > Win11 Dark.
pub(crate) fn resolve_visual_mode() -> IslandVisualMode {
    if crate::sysctl::high_contrast() {
        if crate::sysctl::high_contrast_light() == Some(true) {
            IslandVisualMode::HighContrastLight
        } else {
            IslandVisualMode::HighContrastDark
        }
    } else if crate::winrust_adapter::is_win10_fallback() {
        IslandVisualMode::Win10Fallback
    } else {
        IslandVisualMode::Win11Dark
    }
}

/// Clears the target IPC `HWND` during `WM_ENDSESSION` so workers cannot post into a dying queue.
pub(crate) fn on_session_ending() {
    set_notify_hwnd(0);
}

fn tab_meta(tab: IslandTabId) -> (char, &'static str) {
    match tab {
        IslandTabId::Music => ('\u{E80F}', "Music"),
        IslandTabId::Notifications => ('\u{EA8F}', "Notifications"),
        IslandTabId::Calendar => ('\u{E787}', "Calendar"),
        IslandTabId::HardwareMonitor => ('\u{E950}', "Hardware"),
    }
}

fn work_height_dip(origin_top_px: i32, screen_h_dip: f32, dpi: f32) -> f32 {
    let mut r = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut r as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    if ok && r.bottom > origin_top_px && dpi > 0.0 {
        (r.bottom - origin_top_px) as f32 / dpi
    } else {
        screen_h_dip
    }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = (
        (lp.0 & 0xFFFF) as i16 as i32,
        ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
    );
    match msg {
        WM_NCHITTEST => {
            let hs = HIT_STATE.with(Cell::get);
            if hs.hwnd != h.0 as isize || !hs.visible || hs.click_through || hs.dpi <= 0.0 {
                return LRESULT(HTTRANSPARENT as isize);
            }
            let lx = (x - hs.win_x_px) as f32 / hs.dpi - hs.x0_local_dip;
            let ly = (y - hs.win_y_px) as f32 / hs.dpi;
            if island_layout::point_in_notch(lx, ly, hs.body_w_dip, hs.h_dip, hs.r_dip, hs.s_dip) {
                return LRESULT(HTCLIENT as isize);
            }
            return LRESULT(HTTRANSPARENT as isize);
        }
        WM_MOUSEMOVE => push(Ev::Island(IslandEv::Move(x, y))),
        WM_MOUSELEAVE => push(Ev::Island(IslandEv::Leave)),
        WM_LBUTTONDOWN => {
            let _ = SetCapture(h);
            push(Ev::Island(IslandEv::Down(x, y)));
        }
        WM_LBUTTONUP => {
            push(Ev::Island(IslandEv::Up(x, y)));
            let _ = ReleaseCapture();
        }
        WM_CAPTURECHANGED => {
            push(Ev::Island(IslandEv::CancelCapture));
        }
        WM_CANCELMODE => {
            push(Ev::Island(IslandEv::CancelCapture));
            let _ = ReleaseCapture();
        }
        WM_SETTINGCHANGE => push(Ev::Island(IslandEv::SettingChanged)),
        WM_MOUSEWHEEL => push(Ev::Island(IslandEv::Wheel(
            ((wp.0 >> 16) & 0xFFFF) as i16 as i32,
        ))),
        WM_KEYDOWN => push(Ev::Island(IslandEv::Key(wp.0 as u32))),
        WM_ACTIVATE if (wp.0 & 0xFFFF) == 0 => push(Ev::Island(IslandEv::Deactivated)),
        WM_TIMER => push(Ev::Island(IslandEv::Timer(wp.0))),
        WM_CLOSE => {
            push(Ev::Island(IslandEv::Key(VK_ESCAPE_CODE)));
            return LRESULT(0);
        }
        msg if msg == WM_ISLAND_ANIM_DONE => return LRESULT(0),
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

fn create_overlay_window() -> Option<HWND> {
    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else {
            crate::winrust_adapter::log_diagnostic("island: GetModuleHandleW failed");
            return None;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("MacDockIsland"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        // WS_EX_NOACTIVATE avoids double activation on ShowWindow(SW_SHOWNOACTIVATE);
        // IslandEffect::FocusOverlay explicitly calls SetForegroundWindow + SetFocus once.
        match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("MacDockIsland"),
            w!("MacDock Dynamic Island"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        ) {
            Ok(hwnd) => Some(hwnd),
            Err(e) => {
                crate::winrust_adapter::log_diagnostic(&format!(
                    "island: CreateWindowExW failed: {e:?}"
                ));
                crate::winrust_adapter::log_unified_error("topbar-island", &format!("CreateWindowExW failed: {e:?}"));
                None
            }
        }
    }
}

/// Option A1 Win32 layered overlay hosting the expanded & animating Dynamic Island.
///
/// The Win32 `HWND` is lazily created on first open and reused across toggles;
/// offscreen buffers (`surface`, `shadow_cache`, `content_cache`) are released
/// after `30_000 ms` idle or immediately on `FullscreenChanged(true)`.
pub struct IslandOverlay {
    pub hwnd: HWND,
    host: Box<dyn IslandTabRenderer>,
    fsm: IslandFsm,
    epoch: Instant,
    last_anim: Instant,
    dpi: f32,
    screen_w_dip: f32,
    screen_h_dip: f32,
    work_h_dip: f32,
    origin_px: (i32, i32),
    anchor_cx_dip: f32,
    collapsed_w_dip: f32,
    layout: ExpandedLayout,
    reduce_motion: bool,
    surface: Option<Surface>,
    frame_pm: Option<Pixmap>,
    clip_mask: Option<Mask>,
    shadow_cache: Option<((u32, u32, u32), Pixmap, i32, i32)>,
    content_cache: Option<Pixmap>,
    content_dirty: bool,
    collapsed_clock_cache: Option<Pixmap>,
    mode: IslandVisualMode,
    mouse_local: Option<(f32, f32)>,
    pressed_local: Option<(f32, f32)>,
    hover_tab: Option<usize>,
    hover_header: bool,
    hover_collapse_btn: bool,
    keyboard_focus: bool,
    tracking: bool,
    click_through: bool,
    clock_cached: String,
    last_summary: IslandCollapsedSummary,
    active_tab_timer_ms: u32,
    dirty_disk_drive: Option<Option<char>>,
    shutdown_done: bool,
}

impl IslandOverlay {
    /// Creates the overlay controller bound to `bar` (`0` extra `HWND` until first click).
    pub fn new(
        bar: &mut MenuBar,
        host: Box<dyn IslandTabRenderer>,
        reduce_motion: bool,
    ) -> Self {
        set_notify_hwnd(bar.hwnd.0 as isize);
        let summary = host.collapsed_summary();
        bar.set_island_summary(summary);

        let (sw, sh, dpi_f64) = bar.screen_info();
        let dpi = dpi_f64.max(0.5) as f32;
        let screen_w_dip = sw.max(320.0) as f32;
        let screen_h_dip = sh.max(240.0) as f32;
        let primary_rect = crate::display::Display::primary().rect;
        let origin_px = (primary_rect.left, primary_rect.top);
        let work_h_dip = work_height_dip(origin_px.1, screen_h_dip, dpi);
        let (anchor_cx_dip, collapsed_w_dip) = match bar.island_anchor_px() {
            Some((cx_px, ow_px)) => (cx_px as f32 / dpi, (ow_px as f32 / dpi).clamp(
                island_layout::COLLAPSED_W_MIN_DIP,
                island_layout::COLLAPSED_W_MAX_DIP,
            )),
            None => (screen_w_dip * 0.5, island_layout::COLLAPSED_W_NOM_DIP),
        };
        let layout = compute_boring_layout(screen_w_dip, work_h_dip, anchor_cx_dip);
        let now = Instant::now();
        Self {
            hwnd: HWND::default(),
            host,
            fsm: IslandFsm::new(collapsed_w_dip),
            epoch: now,
            last_anim: now,
            dpi,
            screen_w_dip,
            screen_h_dip,
            work_h_dip,
            origin_px,
            anchor_cx_dip,
            collapsed_w_dip,
            layout,
            reduce_motion,
            surface: None,
            frame_pm: None,
            clip_mask: None,
            shadow_cache: None,
            content_cache: None,
            content_dirty: true,
            collapsed_clock_cache: None,
            mode: resolve_visual_mode(),
            mouse_local: None,
            pressed_local: None,
            hover_tab: None,
            hover_header: false,
            hover_collapse_btn: false,
            keyboard_focus: false,
            tracking: false,
            click_through: false,
            clock_cached: crate::menubar::clock_text(),
            last_summary: summary,
            active_tab_timer_ms: 0,
            dirty_disk_drive: None,
            shutdown_done: false,
        }
    }

    fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    fn ensure_window(&mut self) -> HWND {
        if self.hwnd.0.is_null() {
            if let Some(h) = create_overlay_window() {
                self.hwnd = h;
            }
        }
        self.hwnd
    }

    fn sync_metrics_from_bar(&mut self, bar: &MenuBar) {
        let (sw, sh, dpi_f64) = bar.screen_info();
        let dpi = dpi_f64.max(0.5) as f32;
        let screen_w_dip = sw.max(320.0) as f32;
        let screen_h_dip = sh.max(240.0) as f32;
        let primary_rect = crate::display::Display::primary().rect;
        let origin_px = (primary_rect.left, primary_rect.top);
        let work_h_dip = work_height_dip(origin_px.1, screen_h_dip, dpi);
        let (anchor_cx_dip, collapsed_w_dip) = match bar.island_anchor_px() {
            Some((cx_px, ow_px)) => (
                cx_px as f32 / dpi,
                (ow_px as f32 / dpi).clamp(
                    island_layout::COLLAPSED_W_MIN_DIP,
                    island_layout::COLLAPSED_W_MAX_DIP,
                ),
            ),
            None => (screen_w_dip * 0.5, self.collapsed_w_dip),
        };
        let dpi_changed = (dpi - self.dpi).abs() > 0.001;
        let size_changed = (screen_w_dip - self.screen_w_dip).abs() > 0.5
            || (work_h_dip - self.work_h_dip).abs() > 0.5;
        self.dpi = dpi;
        self.screen_w_dip = screen_w_dip;
        self.screen_h_dip = screen_h_dip;
        self.work_h_dip = work_h_dip;
        self.origin_px = origin_px;
        self.anchor_cx_dip = anchor_cx_dip;
        self.collapsed_w_dip = collapsed_w_dip;
        self.fsm.set_last_collapsed_w(collapsed_w_dip);
        self.layout = compute_boring_layout(screen_w_dip, work_h_dip, anchor_cx_dip);
        if dpi_changed || size_changed {
            self.drop_buffers();
        }
    }

    pub fn animating(&self) -> bool {
        self.fsm.state().is_animating()
    }

    #[allow(dead_code)]
    pub fn is_visible(&self) -> bool {
        self.fsm.state().is_overlay_visible()
    }

    pub fn is_open_or_opening(&self) -> bool {
        self.fsm.state().is_open_or_opening()
    }

    pub fn set_reduce_motion(&mut self, on: bool) {
        self.reduce_motion = on;
    }

    /// Invalidates cached shell & tab chrome after language, interface font, or style changes.
    pub fn invalidate(&mut self) {
        self.clock_cached = crate::menubar::clock_text();
        self.mode = resolve_visual_mode();
        self.content_dirty = true;
        self.collapsed_clock_cache = None;
        if matches!(self.fsm.state(), IslandState::Expanded { .. }) {
            self.render_steady();
        }
    }

    /// Drains any pending `IslandDiskDrive` preference change from Tab #4 so `main.rs`
    /// remains the single writer to `config.json`.
    pub fn take_dirty_disk_drive(&mut self) -> Option<Option<char>> {
        self.dirty_disk_drive
            .take()
            .or_else(|| self.host.take_dirty_disk_drive())
    }

    fn poll_dirty_disk_drive(&mut self) {
        if let Some(drive) = self.host.take_dirty_disk_drive() {
            self.dirty_disk_drive = Some(drive);
        }
    }

    fn sync_summary_to_bar(&mut self, bar: &mut Option<&mut MenuBar>) {
        let summary = self.host.collapsed_summary();
        if summary != self.last_summary {
            self.last_summary = summary;
            self.collapsed_clock_cache = None;
            if let Some(b) = bar.as_deref_mut() {
                b.set_island_summary(summary);
            }
        }
    }

    /// Handles a left-click toggle from `MenuBar` (`tab = None`) or a targeted redirect
    /// such as `Extra::Calendar` (`tab = Some(IslandTabId::Calendar)`).
    ///
    /// Caller (`main.rs::toggle_island`) must invoke `self.close_flyout()` beforehand.
    pub fn toggle(&mut self, bar: &mut MenuBar, tab: Option<IslandTabId>) {
        if self.shutdown_done {
            return;
        }
        self.sync_metrics_from_bar(bar);
        self.clock_cached = crate::menubar::clock_text();
        self.mode = resolve_visual_mode();
        self.collapsed_clock_cache = None;
        let ev = match tab {
            Some(t) => IslandEvent::OpenTab {
                tab: t,
                from_w: self.collapsed_w_dip,
                reduce_motion: self.reduce_motion,
            },
            None => IslandEvent::BarNotchClickUp {
                now_ms: self.now_ms(),
                from_w: self.collapsed_w_dip,
                reduce_motion: self.reduce_motion,
            },
        };
        let fx = self.fsm.step(ev);
        self.run_effects(fx, Some(bar));
    }

    /// Collapses the island cleanly when another flyout or modal context menu opens.
    /// Does NOT set `anti_reopen_active` and never calls `close_flyout()`.
    pub fn close(&mut self, bar: Option<&mut MenuBar>, context_menu: bool) {
        if self.shutdown_done || !self.fsm.state().is_open_or_opening() {
            return;
        }
        let ev = if context_menu {
            IslandEvent::ContextMenuOpening {
                reduce_motion: self.reduce_motion,
            }
        } else {
            IslandEvent::ExternalFlyoutOpening {
                reduce_motion: self.reduce_motion,
            }
        };
        let fx = self.fsm.step(ev);
        self.run_effects(fx, bar);
    }

    /// Handles a coalesced `WM_ISLAND_DATA` event delivered via `MenuBar`'s `wndproc`.
    pub fn on_data_ready(&mut self, wparam_mask: u32, bar: Option<&mut MenuBar>) {
        if self.shutdown_done {
            return;
        }
        let mask = take_pending_mask(wparam_mask);
        let fx = self.fsm.step(IslandEvent::DataReady(mask));
        self.run_effects(fx, bar);
    }

    /// Pauses workers and drops buffers immediately when primary monitor enters fullscreen.
    pub fn on_fullscreen(&mut self, on: bool, bar: Option<&mut MenuBar>) {
        if self.shutdown_done {
            return;
        }
        let fx = self.fsm.step(IslandEvent::FullscreenChanged(on));
        self.run_effects(fx, bar);
    }

    /// Cancels active animation, collapses cleanly, and refreshes metrics after DPI/display changes.
    pub fn on_display_changed(&mut self, bar: &mut MenuBar) {
        if self.shutdown_done {
            return;
        }
        let fx = self.fsm.step(IslandEvent::DisplayChanged);
        self.run_effects(fx, Some(bar));
        self.sync_metrics_from_bar(bar);
    }

    /// Advances the expand/collapse animation at most once every `10 ms` (`<= 100 Hz`).
    pub fn anim_tick(&mut self, bar: Option<&mut MenuBar>) {
        if self.shutdown_done || !self.animating() {
            return;
        }
        let elapsed = self.last_anim.elapsed();
        if elapsed < Duration::from_millis(ANIM_MIN_INTERVAL_MS) {
            return;
        }
        self.last_anim = Instant::now();
        let dt_ms = (elapsed.as_secs_f32() * 1000.0).min(MAX_DT_MS);
        let fx = self.fsm.step(IslandEvent::AnimTick { dt_ms });
        self.run_effects(fx, bar);
    }

    /// Dispatches one event posted by `IslandOverlay`'s window procedure.
    pub fn handle(&mut self, ev: IslandEv, mut bar: Option<&mut MenuBar>) {
        if self.shutdown_done {
            return;
        }
        match ev {
            IslandEv::Move(x_px, y_px) => {
                if !self.tracking && !self.hwnd.0.is_null() {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                    self.tracking = true;
                }
                let x = x_px as f32 / self.dpi;
                let y = y_px as f32 / self.dpi;
                self.mouse_local = Some((x, y));
                let was_kb = self.keyboard_focus;
                self.keyboard_focus = false;
                if self.update_hover(Some((x, y))) || was_kb {
                    self.content_dirty = true;
                    if matches!(self.fsm.state(), IslandState::Expanded { .. }) {
                        self.render_steady();
                    }
                }
            }
            IslandEv::Leave => {
                self.tracking = false;
                self.mouse_local = None;
                let fx = self.fsm.step(IslandEvent::OverlayMouseLeave);
                self.run_effects(fx, bar.as_deref_mut());
                if self.update_hover(None) {
                    self.content_dirty = true;
                    if matches!(self.fsm.state(), IslandState::Expanded { .. }) {
                        self.render_steady();
                    }
                }
            }
            IslandEv::Down(x_px, y_px) => {
                let x = x_px as f32 / self.dpi;
                let y = y_px as f32 / self.dpi;
                self.pressed_local = Some((x, y));
                self.mouse_local = Some((x, y));
            }
            IslandEv::Up(x_px, y_px) => {
                let had_press = self.pressed_local.take().is_some();
                if !had_press {
                    return;
                }
                let x = x_px as f32 / self.dpi;
                let y = y_px as f32 / self.dpi;
                self.mouse_local = Some((x, y));
                let outer_l = self.layout.outer_x_local_dip;
                let outer_r = outer_l + self.layout.outer_w_dip;
                if let Some(idx) = boring_tab_index_at(&self.layout, x, y) {
                    if let Some(tab) = IslandTabId::from_index(idx) {
                        let fx = self.fsm.step(IslandEvent::TabClickUp(tab));
                        self.run_effects(fx, bar);
                    }
                    return;
                }
                if y >= 0.0 && y < BORING_HEADER_H_DIP && x >= outer_l && x < outer_r {
                    let fx = self.fsm.step(IslandEvent::HeaderClickUp {
                        reduce_motion: self.reduce_motion,
                    });
                    self.run_effects(fx, bar);
                    return;
                }
                if let IslandState::Expanded { active_tab } = self.fsm.state() {
                    let cx = self.layout.content_x_local_dip;
                    let cy = self.layout.content_y_local_dip;
                    let cw = self.layout.content_w_dip;
                    let ch = self.layout.content_h_dip;
                    if x >= cx && x < cx + cw && y >= cy && y < cy + ch {
                        let action = self.host.on_click(active_tab, x - cx, y - cy);
                        self.poll_dirty_disk_drive();
                        self.sync_summary_to_bar(&mut bar);
                        match action {
                            IslandAction::None => {}
                            IslandAction::Redraw => {
                                self.content_dirty = true;
                                self.render_steady();
                            }
                            IslandAction::OpenSettings(uri) => {
                                crate::winrust_adapter::open_settings(uri);
                                let fx = self.fsm.step(IslandEvent::HeaderClickUp {
                                    reduce_motion: self.reduce_motion,
                                });
                                self.run_effects(fx, bar);
                            }
                            IslandAction::LaunchUri(uri) => {
                                let _ = crate::winrust_adapter::launch_deelevated(uri, None);
                                let fx = self.fsm.step(IslandEvent::HeaderClickUp {
                                    reduce_motion: self.reduce_motion,
                                });
                                self.run_effects(fx, bar);
                            }
                            IslandAction::CloseIsland => {
                                let fx = self.fsm.step(IslandEvent::HeaderClickUp {
                                    reduce_motion: self.reduce_motion,
                                });
                                self.run_effects(fx, bar);
                            }
                        }
                    }
                }
            }
            IslandEv::Wheel(delta) => {
                if let IslandState::Expanded { active_tab } = self.fsm.state() {
                    if self.host.on_wheel(active_tab, delta) {
                        self.content_dirty = true;
                        self.render_steady();
                    }
                }
            }
            IslandEv::Key(VK_ESCAPE_CODE) => {
                let fx = self.fsm.step(IslandEvent::KeyEscape {
                    reduce_motion: self.reduce_motion,
                });
                self.run_effects(fx, bar);
            }
            IslandEv::Key(vk) if matches!(vk, VK_LEFT_CODE | VK_RIGHT_CODE | VK_TAB_CODE) => {
                if let IslandState::Expanded { active_tab } = self.fsm.state() {
                    let cur = active_tab as usize;
                    let next_idx = if vk == VK_LEFT_CODE {
                        (cur + island_layout::TAB_COUNT - 1) % island_layout::TAB_COUNT
                    } else {
                        (cur + 1) % island_layout::TAB_COUNT
                    };
                    if let Some(next) = IslandTabId::from_index(next_idx) {
                        self.keyboard_focus = true;
                        let fx = self.fsm.step(IslandEvent::TabClickUp(next));
                        self.run_effects(fx, bar);
                    }
                }
            }
            IslandEv::Key(_) => {}
            IslandEv::Deactivated => {
                self.pressed_local = None;
                self.keyboard_focus = false;
                let fx = self.fsm.step(IslandEvent::OverlayDeactivated {
                    now_ms: self.now_ms(),
                    reduce_motion: self.reduce_motion,
                });
                self.run_effects(fx, bar);
            }
            IslandEv::CancelCapture => {
                self.pressed_local = None;
            }
            IslandEv::SettingChanged => {
                let new_mode = resolve_visual_mode();
                if new_mode != self.mode {
                    self.mode = new_mode;
                    self.shadow_cache = None;
                    self.content_dirty = true;
                    self.collapsed_clock_cache = None;
                    if matches!(self.fsm.state(), IslandState::Expanded { .. }) {
                        self.render_steady();
                    }
                }
            }
            IslandEv::Timer(TIMER_TAB) => {
                let fx = self.fsm.step(IslandEvent::TabTimerTick);
                self.run_effects(fx, bar);
            }
            IslandEv::Timer(TIMER_BUFFER_DROP) => {
                let fx = self.fsm.step(IslandEvent::BufferDropTimerFired);
                self.run_effects(fx, bar);
            }
            IslandEv::Timer(TIMER_CLOCK_POLL) => {
                if !matches!(self.fsm.state(), IslandState::Expanded { .. }) {
                    return;
                }
                let new_clock = crate::menubar::clock_text();
                if new_clock != self.clock_cached {
                    self.clock_cached = new_clock;
                    self.content_dirty = true;
                    self.collapsed_clock_cache = None;
                    self.render_steady();
                }
            }
            IslandEv::Timer(_) => {}
        }
    }

    fn update_hover(&mut self, pos: Option<(f32, f32)>) -> bool {
        let (outer_l, outer_r) = (
            self.layout.outer_x_local_dip,
            self.layout.outer_x_local_dip + self.layout.outer_w_dip,
        );
        let btn = boring_collapse_btn_rect_local(&self.layout);
        let (new_hdr, new_btn, new_tab, content_pos) = match pos {
            Some((x, y)) => {
                let tab = boring_tab_index_at(&self.layout, x, y);
                let cb = x >= btn.0 && x < btn.0 + btn.2 && y >= btn.1 && y < btn.1 + btn.3;
                let hdr = tab.is_none()
                    && y >= 0.0
                    && y < BORING_HEADER_H_DIP
                    && x >= outer_l
                    && x < outer_r;
                let cx = self.layout.content_x_local_dip;
                let cy = self.layout.content_y_local_dip;
                let cpos = if x >= cx
                    && x < cx + self.layout.content_w_dip
                    && y >= cy
                    && y < cy + self.layout.content_h_dip
                {
                    Some((x - cx, y - cy))
                } else {
                    None
                };
                (hdr, cb, tab, cpos)
            }
            None => (false, false, None, None),
        };
        let mut changed = new_hdr != self.hover_header
            || new_btn != self.hover_collapse_btn
            || new_tab != self.hover_tab;
        self.hover_header = new_hdr;
        self.hover_collapse_btn = new_btn;
        self.hover_tab = new_tab;
        if let IslandState::Expanded { active_tab } = self.fsm.state() {
            if self.host.on_hover(active_tab, content_pos) {
                changed = true;
            }
        }
        changed
    }

    /// Cleanly stops workers (`PdhCloseQuery`, `nvmlShutdown`, WinRT tokens) and
    /// destroys the layered `HWND`. Must be called before `TerminateProcess`.
    pub fn shutdown(&mut self) {
        if self.shutdown_done {
            return;
        }
        self.shutdown_done = true;
        set_notify_hwnd(0);
        self.poll_dirty_disk_drive();
        self.host.shutdown();
        self.drop_buffers();
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_TAB);
                let _ = KillTimer(self.hwnd, TIMER_BUFFER_DROP);
                let _ = KillTimer(self.hwnd, TIMER_CLOCK_POLL);
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
        HIT_STATE.set(HitState::default());
    }

    fn drop_buffers(&mut self) {
        self.surface = None;
        self.frame_pm = None;
        self.clip_mask = None;
        self.shadow_cache = None;
        self.content_cache = None;
        self.collapsed_clock_cache = None;
        self.content_dirty = true;
    }

    fn set_click_through(&mut self, on: bool) {
        self.click_through = on;
        if !self.hwnd.0.is_null() {
            unsafe {
                let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
                let bit = WS_EX_TRANSPARENT.0 as isize;
                let next = if on { ex | bit } else { ex & !bit };
                if next != ex {
                    SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, next);
                }
            }
        }
        HIT_STATE.with(|c| {
            let mut hs = c.get();
            hs.click_through = on;
            c.set(hs);
        });
    }

    fn sync_tab_timer(&mut self) {
        if self.hwnd.0.is_null() {
            return;
        }
        let mut ms = self.host.tick_ms();
        if self.reduce_motion && ms > 0 && ms < 1_000 {
            ms = 1_000;
        }
        unsafe {
            if ms != self.active_tab_timer_ms {
                if ms > 0 {
                    SetTimer(self.hwnd, TIMER_TAB, ms, None);
                } else {
                    let _ = KillTimer(self.hwnd, TIMER_TAB);
                }
                self.active_tab_timer_ms = ms;
            }
            SetTimer(self.hwnd, TIMER_CLOCK_POLL, CLOCK_POLL_MS, None);
        }
    }

    fn clear_tab_timers(&mut self) {
        self.active_tab_timer_ms = 0;
        if self.hwnd.0.is_null() {
            return;
        }
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_TAB);
            let _ = KillTimer(self.hwnd, TIMER_CLOCK_POLL);
        }
    }

    fn run_effects(&mut self, effects: Vec<IslandEffect>, mut bar: Option<&mut MenuBar>) {
        for fx in effects {
            match fx {
                IslandEffect::CloseOtherFlyouts => {}
                IslandEffect::RedrawMenuBar => {
                    if let Some(b) = bar.as_deref_mut() {
                        b.render();
                    }
                }
                IslandEffect::SetMenuBarOverlayActive(active) => {
                    if let Some(b) = bar.as_deref_mut() {
                        b.set_island_overlay_active(active);
                    }
                }
                IslandEffect::NotifyOnOpen(tab) => {
                    self.host.on_open(tab);
                    self.sync_summary_to_bar(&mut bar);
                }
                IslandEffect::NotifyOnTabChange(prev, next) => {
                    self.host.on_tab_change(prev, next);
                    self.sync_summary_to_bar(&mut bar);
                }
                IslandEffect::NotifyOnClose => {
                    self.hover_tab = None;
                    self.hover_header = false;
                    self.hover_collapse_btn = false;
                    self.mouse_local = None;
                    self.pressed_local = None;
                    self.clock_cached = crate::menubar::clock_text();
                    self.collapsed_clock_cache = None;
                    self.host.on_close();
                    self.poll_dirty_disk_drive();
                    self.sync_summary_to_bar(&mut bar);
                }
                IslandEffect::NotifyOnDataReady(mask) => {
                    let dirty = self.host.on_data_ready(mask);
                    self.sync_summary_to_bar(&mut bar);
                    if matches!(self.fsm.state(), IslandState::Expanded { .. }) {
                        self.sync_tab_timer();
                    }
                    if dirty {
                        self.content_dirty = true;
                        if matches!(self.fsm.state(), IslandState::Expanded { .. }) {
                            self.render_steady();
                        }
                    }
                }
                IslandEffect::SetFullscreenPaused(paused) => {
                    self.host.set_fullscreen_paused(paused);
                }
                IslandEffect::ShowOverlayFrame0 => {
                    let hwnd = self.ensure_window();
                    if hwnd.0.is_null() {
                        HIT_STATE.with(|c| {
                            let mut hs = c.get();
                            hs.visible = false;
                            c.set(hs);
                        });
                        continue;
                    }
                    self.render_frame(0.0);
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    }
                    HIT_STATE.with(|c| {
                        let mut hs = c.get();
                        hs.hwnd = hwnd.0 as isize;
                        hs.visible = true;
                        c.set(hs);
                    });
                }
                IslandEffect::HideOverlay => {
                    HIT_STATE.with(|c| {
                        let mut hs = c.get();
                        hs.visible = false;
                        c.set(hs);
                    });
                    if !self.hwnd.0.is_null() {
                        unsafe {
                            let _ = ShowWindow(self.hwnd, SW_HIDE);
                        }
                    }
                }
                IslandEffect::FocusOverlay => {
                    if !self.hwnd.0.is_null() {
                        unsafe {
                            let _ = SetForegroundWindow(self.hwnd);
                            let _ = SetFocus(self.hwnd);
                        }
                    }
                }
                IslandEffect::SetOverlayClickThrough(on) => {
                    self.set_click_through(on);
                }
                IslandEffect::RenderOverlayFrame(p) => {
                    self.render_frame(p);
                }
                IslandEffect::RenderOverlaySteady => {
                    self.render_steady();
                }
                IslandEffect::InvalidateContentCache => {
                    self.content_dirty = true;
                }
                IslandEffect::StartAnim => {
                    self.last_anim = Instant::now();
                }
                IslandEffect::StopAnim => {}
                IslandEffect::PostAnimDone => {
                    if !self.hwnd.0.is_null() {
                        unsafe {
                            let _ = PostMessageW(
                                self.hwnd,
                                WM_ISLAND_ANIM_DONE,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
                IslandEffect::SyncTabTimer => {
                    self.sync_tab_timer();
                }
                IslandEffect::ClearTabTimer => {
                    self.clear_tab_timers();
                }
                IslandEffect::ArmBufferDropTimer(ms) => {
                    if !self.hwnd.0.is_null() {
                        unsafe {
                            SetTimer(self.hwnd, TIMER_BUFFER_DROP, ms as u32, None);
                        }
                    }
                }
                IslandEffect::CancelBufferDropTimer => {
                    if !self.hwnd.0.is_null() {
                        unsafe {
                            let _ = KillTimer(self.hwnd, TIMER_BUFFER_DROP);
                        }
                    }
                }
                IslandEffect::DropBuffers => {
                    self.drop_buffers();
                }
            }
        }
    }

    fn surface_size_px(&self) -> (u32, u32) {
        (
            (self.layout.surface_w_dip * self.dpi).round().max(1.0) as u32,
            (self.layout.surface_h_dip * self.dpi).round().max(1.0) as u32,
        )
    }

    fn ensure_shadow_cache(&mut self) {
        if self.mode.is_high_contrast() {
            self.shadow_cache = None;
            return;
        }
        let s = self.dpi;
        let key = (
            s.to_bits(),
            self.layout.outer_w_dip.to_bits(),
            self.layout.outer_h_dip.to_bits(),
        );
        if self.shadow_cache.as_ref().is_some_and(|c| c.0 == key) {
            return;
        }
        let Some(path) = island_layout::build_notch_path(
            self.layout.outer_x_local_dip * s,
            0.0,
            self.layout.body_w_dip * s,
            self.layout.outer_h_dip * s,
            island_layout::EXPANDED_R_DIP * s,
            island_layout::SHOULDER_DIP * s,
        ) else {
            return;
        };
        // `gfx::shadow` receives straight RGBA and swaps R <-> B internally.
        if let Some((sh, sx, sy)) = gfx::shadow(&path, 14.0 * s, (0, 0, 0, 0xA8)) {
            self.shadow_cache = Some((key, sh, sx.round() as i32, (sy + 6.0 * s).round() as i32));
        }
    }

    fn ensure_collapsed_clock_cache(&mut self, from_w_dip: f32) {
        let s = self.dpi;
        let cw = (from_w_dip * s).round().max(1.0) as u32;
        let ch = (island_layout::COLLAPSED_H_DIP * s).round().max(1.0) as u32;
        if self
            .collapsed_clock_cache
            .as_ref()
            .is_some_and(|p| p.width() == cw && p.height() == ch)
        {
            return;
        }
        let Some(mut pm) = Pixmap::new(cw, ch) else {
            return;
        };
        crate::menubar::draw_collapsed_clock_and_dots(
            &mut pm,
            0.0,
            from_w_dip as f64,
            s as f64,
            &self.clock_cached,
            self.last_summary,
            self.mode,
        );
        self.collapsed_clock_cache = Some(pm);
    }

    fn ensure_content_cache(&mut self) {
        let (pw, ph) = self.surface_size_px();
        let stale = self
            .content_cache
            .as_ref()
            .is_none_or(|p| p.width() != pw || p.height() != ph);
        if !self.content_dirty && !stale {
            return;
        }
        let Some(mut pm) = Pixmap::new(pw, ph) else {
            return;
        };
        let s = self.dpi;
        let tab = self.fsm.active_or_target_tab();
        let mode = self.mode;

        let (time_ink, date_ink, focus_col) = match mode {
            IslandVisualMode::Win11Dark | IslandVisualMode::Win10Fallback => (
                rgba4(vt::COLOR_INK_LIGHT_PRIMARY),
                rgba4(vt::COLOR_INK_LIGHT_SECONDARY),
                rgba4(COLOR_ISLAND_FOCUS_RING),
            ),
            IslandVisualMode::HighContrastDark => (
                rgba4(vt::COLOR_HC_DARK_FG),
                rgba4(vt::COLOR_HC_DARK_FG),
                rgba4(vt::COLOR_HC_DARK_FOCUS),
            ),
            IslandVisualMode::HighContrastLight => (
                rgba4(vt::COLOR_HC_LIGHT_FG),
                rgba4(vt::COLOR_HC_LIGHT_FG),
                rgba4(vt::COLOR_HC_LIGHT_FOCUS),
            ),
        };

        // 1. BoringNotch compact header (y = 0..34 DIP):
        //    Left: 4 sleek circular icon buttons (Home, Notifications, Calendar, Hardware)
        //    Center: crisp live clock
        //    Right: live Battery % + vector battery icon + compact collapse button
        let chrome_ctx = IslandRenderCtx {
            s,
            ox: 0.0,
            oy: 0.0,
            w: self.layout.surface_w_dip,
            h: self.layout.surface_h_dip,
            mouse: self.mouse_local,
            pressed: self.pressed_local.is_some(),
            mode,
            reduce_motion: self.reduce_motion,
        };
        let mut chrome_spots = Vec::new();
        {
            let mut ui = IslandUi::new(&mut pm, chrome_ctx, &mut chrome_spots);
            let btn = boring_collapse_btn_rect_local(&self.layout);
            let cy = BORING_HEADER_H_DIP * 0.5 + 1.0;

            // Top-left circular icon buttons (BoringNotch style).
            for (i, item) in IslandTabId::ALL.iter().enumerate() {
                let (bx, by, bw, bh) = boring_tab_rect_local(&self.layout, i);
                let br = bw * 0.5;
                let is_active = *item == tab;
                let is_hover = self.hover_tab == Some(i) && !is_active;
                let (fill_col, bd_col, bd_w, ink) = match mode {
                    IslandVisualMode::Win11Dark => {
                        if is_active {
                            (
                                Some(rgba4(COLOR_TAB_ACTIVE_FILL)),
                                Some(rgba4(COLOR_TAB_ACTIVE_RIM)),
                                1.0,
                                rgba4(COLOR_TAB_ACTIVE_INK),
                            )
                        } else if is_hover {
                            (Some(rgba4(COLOR_TAB_HOVER_FILL)), None, 0.0, rgba4(vt::COLOR_INK_LIGHT_PRIMARY))
                        } else {
                            (None, None, 0.0, rgba4(vt::COLOR_INK_LIGHT_SECONDARY))
                        }
                    }
                    IslandVisualMode::Win10Fallback => {
                        if is_active {
                            (
                                Some(rgba4(COLOR_TAB_ACTIVE_FILL)),
                                Some(rgba4(COLOR_TAB_ACTIVE_RIM)),
                                1.0,
                                rgba4(COLOR_TAB_ACTIVE_INK),
                            )
                        } else if is_hover {
                            (Some(rgba4(COLOR_TAB_HOVER_FILL)), None, 0.0, rgba4(vt::COLOR_INK_LIGHT_PRIMARY))
                        } else {
                            (None, None, 0.0, rgba4(COLOR_A11Y07_WHITE_69))
                        }
                    }
                    IslandVisualMode::HighContrastDark => {
                        if is_active {
                            (
                                Some(rgba4(vt::COLOR_HC_DARK_FG)),
                                Some(focus_col),
                                vt::HC_BORDER_WIDTH_DIP,
                                rgba4(vt::COLOR_HC_DARK_BG),
                            )
                        } else if is_hover {
                            (
                                Some(rgba4(vt::COLOR_HC_DARK_BG)),
                                Some(focus_col),
                                vt::HC_BORDER_WIDTH_DIP,
                                rgba4(vt::COLOR_HC_DARK_FG),
                            )
                        } else {
                            (
                                Some(rgba4(vt::COLOR_HC_DARK_BG)),
                                Some(rgba4(vt::COLOR_HC_DARK_BORDER)),
                                1.0,
                                rgba4(vt::COLOR_HC_DARK_FG),
                            )
                        }
                    }
                    IslandVisualMode::HighContrastLight => {
                        if is_active {
                            (
                                Some(rgba4(vt::COLOR_HC_LIGHT_FG)),
                                Some(focus_col),
                                vt::HC_BORDER_WIDTH_DIP,
                                rgba4(vt::COLOR_HC_LIGHT_BG),
                            )
                        } else if is_hover {
                            (
                                Some(rgba4(vt::COLOR_HC_LIGHT_BG)),
                                Some(focus_col),
                                vt::HC_BORDER_WIDTH_DIP,
                                rgba4(vt::COLOR_HC_LIGHT_FG),
                            )
                        } else {
                            (
                                Some(rgba4(vt::COLOR_HC_LIGHT_BG)),
                                Some(rgba4(vt::COLOR_HC_LIGHT_BORDER)),
                                1.0,
                                rgba4(vt::COLOR_HC_LIGHT_FG),
                            )
                        }
                    }
                };
                if let Some(fc) = fill_col {
                    ui.fill(bx, by, bw, bh, br, fc);
                }
                if let Some(bc) = bd_col {
                    ui.outline(bx, by, bw, bh, br, bd_w, bc);
                }
                if self.keyboard_focus && is_active {
                    ui.outline(bx, by, bw, bh, br, vt::HC_FOCUS_RING_WIDTH_DIP, focus_col);
                }
                let (glyph_ch, _) = tab_meta(*item);
                ui.glyph(bx + bw * 0.5, by + bh * 0.5, glyph_ch, 11.0, ink);

                // Subtle unread badge dot on Notifications icon when unread > 0.
                if *item == IslandTabId::Notifications && self.last_summary.unread_count > 0 {
                    ui.circle(bx + bw - 4.0, by + 4.5, 2.5, rgba4(vt::COLOR_ACCENT_BLUE));
                }
            }

            // Centered compact live clock (`18:15  Sat 26 Dec`).
            let (time_s, date_s) = crate::menubar::split_clock_text(&self.clock_cached);
            let tw = ui.text_w(time_s, 11.2, 600);
            let dw = date_s.map_or(0.0, |ds| ui.text_w(ds, 10.5, 400) + 6.0);
            let total_cw = tw + dw;
            let clock_x = self.layout.anchor_cx_local_dip - total_cw * 0.5;
            ui.text_mid(clock_x, cy, time_s, 11.2, 600, time_ink, 0.0);
            if let Some(ds) = date_s {
                ui.text_mid(clock_x + tw + 6.0, cy, ds, 10.5, 400, date_ink, 110.0);
            }

            // Top-right Battery % + sleek rounded vector battery icon (BoringNotch style).
            if let Some((pct, charging)) = read_battery() {
                let bat_w = 20.0;
                let bat_h = 10.0;
                let bat_x = btn.0 - 8.0 - bat_w - 2.5;
                let bat_y = cy - bat_h * 0.5;
                let pct_s = format!("{pct}%");
                let pct_w = ui.text_w(&pct_s, 10.2, 500);
                ui.text_mid(bat_x - 5.0 - pct_w, cy, &pct_s, 10.2, 500, date_ink, 0.0);

                let frame_col = if mode.is_high_contrast() {
                    time_ink
                } else {
                    (255, 255, 255, 0x88)
                };
                let fill_col = if mode.is_high_contrast() {
                    time_ink
                } else if charging {
                    rgba4(vt::COLOR_TINT_GREEN)
                } else if pct <= 20 {
                    rgba4(vt::COLOR_BADGE_RED)
                } else {
                    (245, 245, 247, 0xE6)
                };
                ui.outline(bat_x, bat_y, bat_w, bat_h, 2.5, 1.0, frame_col);
                ui.fill(bat_x + bat_w + 1.0, cy - 2.0, 1.6, 4.0, 0.8, frame_col);
                let inner_max = (bat_w - 4.0).max(1.0);
                let fill_w = (inner_max * (pct as f32 / 100.0)).clamp(1.5, inner_max);
                ui.fill(bat_x + 2.0, bat_y + 2.0, fill_w, bat_h - 4.0, 1.0, fill_col);
            }

            // Compact circular collapse chevron button at far right (`24 × 24`).
            let (btn_bg, btn_bd, btn_ink) = match mode {
                IslandVisualMode::Win11Dark | IslandVisualMode::Win10Fallback => {
                    let bg = if self.hover_collapse_btn || self.hover_header {
                        rgba4(COLOR_COLLAPSE_BTN_HOVER)
                    } else {
                        rgba4(COLOR_COLLAPSE_BTN_BG)
                    };
                    let ink = if self.hover_collapse_btn || self.hover_header {
                        time_ink
                    } else {
                        date_ink
                    };
                    (bg, Some(rgba4(COLOR_COLLAPSE_BTN_RIM)), ink)
                }
                IslandVisualMode::HighContrastDark => {
                    if self.hover_collapse_btn || self.hover_header {
                        (rgba4(vt::COLOR_HC_DARK_FG), Some(focus_col), rgba4(vt::COLOR_HC_DARK_BG))
                    } else {
                        (
                            rgba4(vt::COLOR_HC_DARK_BG),
                            Some(rgba4(vt::COLOR_HC_DARK_BORDER)),
                            rgba4(vt::COLOR_HC_DARK_FG),
                        )
                    }
                }
                IslandVisualMode::HighContrastLight => {
                    if self.hover_collapse_btn || self.hover_header {
                        (
                            rgba4(vt::COLOR_HC_LIGHT_FG),
                            Some(focus_col),
                            rgba4(vt::COLOR_HC_LIGHT_BG),
                        )
                    } else {
                        (
                            rgba4(vt::COLOR_HC_LIGHT_BG),
                            Some(rgba4(vt::COLOR_HC_LIGHT_BORDER)),
                            rgba4(vt::COLOR_HC_LIGHT_FG),
                        )
                    }
                }
            };
            let btn_r = btn.2 * 0.5;
            ui.fill(btn.0, btn.1, btn.2, btn.3, btn_r, btn_bg);
            if let Some(bd) = btn_bd {
                ui.outline(btn.0, btn.1, btn.2, btn.3, btn_r, 1.0, bd);
            }
            ui.glyph(btn.0 + btn.2 * 0.5, btn.1 + btn.3 * 0.5, '\u{E70E}', 9.5, btn_ink);
        }

        // 2. Active 4-tab content box (360 x 220 DIP nominal, origin (44, 66)).
        let cx = self.layout.content_x_local_dip;
        let cy = self.layout.content_y_local_dip;
        let cw = self.layout.content_w_dip;
        let ch = self.layout.content_h_dip;
        let content_mouse = self.mouse_local.and_then(|(mx, my)| {
            if mx >= cx && mx < cx + cw && my >= cy && my < cy + ch {
                Some((mx - cx, my - cy))
            } else {
                None
            }
        });
        let content_ctx = IslandRenderCtx {
            s,
            ox: cx,
            oy: cy,
            w: cw,
            h: ch,
            mouse: content_mouse,
            pressed: self.pressed_local.is_some(),
            mode,
            reduce_motion: self.reduce_motion,
        };
        let mut content_spots = Vec::new();
        {
            let mut ui = IslandUi::new(&mut pm, content_ctx, &mut content_spots);
            self.host.draw(tab, &mut ui, &content_ctx);
        }

        self.content_cache = Some(pm);
        self.content_dirty = false;
    }

    fn render_steady(&mut self) {
        if self.hwnd.0.is_null() {
            return;
        }
        self.render_frame(1.0);
    }

    fn render_frame(&mut self, p: f32) {
        if self.hwnd.0.is_null() {
            return;
        }
        let p = p.clamp(0.0, 1.0);
        let (expanding, from_w, reduce_motion) = match self.fsm.state() {
            IslandState::Expanding {
                from_w,
                reduce_motion,
                ..
            } => (true, from_w, reduce_motion),
            IslandState::Collapsing {
                to_w,
                reduce_motion,
                ..
            } => (false, to_w, reduce_motion),
            IslandState::Expanded { .. } => (true, self.collapsed_w_dip, false),
            _ => (false, self.collapsed_w_dip, false),
        };
        let is_steady = matches!(self.fsm.state(), IslandState::Expanded { .. });
        let (e, content_alpha, window_alpha) = if is_steady {
            (1.0, 1.0, 255u8)
        } else if reduce_motion {
            // ReduceMotion: 150 ms pure cross-fade at fixed 416 x 300 DIP (zero scale).
            (1.0, 1.0, (p * 255.0).round().clamp(0.0, 255.0) as u8)
        } else {
            let e = if expanding {
                island_layout::expand_easing(p)
            } else {
                // e = 1 - c = p^3 so lerp(from_w, outer_w, e) shrinks as p: 1 -> 0.
                island_layout::collapse_easing(p)
            };
            (e, island_layout::content_fade_opacity(p, expanding), 255u8)
        };

        let frame = island_layout::interpolate_notch(
            from_w,
            self.layout.outer_w_dip,
            self.layout.outer_h_dip,
            e,
        );
        let x0_local = island_layout::anim_notch_x0_local(&self.layout, frame.outer_w);
        let s = self.dpi;
        let (pw, ph) = self.surface_size_px();

        self.ensure_shadow_cache();
        if content_alpha > 0.005 || is_steady {
            self.ensure_content_cache();
        }
        let collapsed_alpha = if !is_steady && !reduce_motion && p < 0.25 {
            1.0 - p / 0.25
        } else {
            0.0
        };
        if collapsed_alpha > 0.005 {
            self.ensure_collapsed_clock_cache(from_w);
        }

        if self.hwnd.0.is_null() {
            HIT_STATE.with(|c| {
                let mut hs = c.get();
                hs.visible = false;
                c.set(hs);
            });
            return;
        }
        let mut pm = match self.frame_pm.take().filter(|p| p.width() == pw && p.height() == ph) {
            Some(mut p) => {
                p.fill(tiny_skia::Color::TRANSPARENT);
                p
            }
            None => {
                let Some(p) = Pixmap::new(pw, ph) else {
                    HIT_STATE.with(|c| {
                        let mut hs = c.get();
                        hs.visible = false;
                        c.set(hs);
                    });
                    return;
                };
                p
            }
        };

        // 1. Cached drop shadow (disabled in High Contrast; zero blur per animation frame).
        if !self.mode.is_high_contrast() && frame.shadow_alpha > 0.01 {
            if let Some((_, sh_pm, sx, sy)) = self.shadow_cache.as_ref() {
                if is_steady || (e >= 0.999) {
                    gfx::blit_over(&mut pm.as_mut(), sh_pm, *sx, *sy);
                } else {
                    let scale_x = (frame.outer_w / self.layout.outer_w_dip).max(0.05);
                    let scale_y = (frame.h / self.layout.outer_h_dip).max(0.05);
                    let ax = self.layout.anchor_cx_local_dip * s;
                    let tf = Transform::from_row(
                        scale_x,
                        0.0,
                        0.0,
                        scale_y,
                        ax + (*sx as f32 - ax) * scale_x,
                        *sy as f32 * scale_y,
                    );
                    let pp = PixmapPaint {
                        opacity: frame.shadow_alpha,
                        quality: FilterQuality::Bilinear,
                        ..Default::default()
                    };
                    pm.draw_pixmap(0, 0, sh_pm.as_ref(), &pp, tf, None);
                }
            }
        }

        // 2. Single closed cubic-Bezier notch path (clear shadow underneath before translucent fill).
        let Some(path) = island_layout::build_notch_path(
            x0_local * s,
            0.0,
            frame.body_w * s,
            frame.h * s,
            frame.r * s,
            frame.s * s,
        ) else {
            self.frame_pm = Some(pm);
            HIT_STATE.with(|c| {
                let mut hs = c.get();
                hs.visible = false;
                c.set(hs);
            });
            return;
        };
        let mut clear = Paint::default();
        clear.blend_mode = BlendMode::Clear;
        clear.anti_alias = true;
        pm.fill_path(&path, &clear, FillRule::Winding, Transform::identity(), None);

        if self.mode.is_high_contrast() {
            let (fill_rgba, rim_rgba, rim_w_px) = match self.mode {
                IslandVisualMode::HighContrastDark => (
                    vt::COLOR_HC_DARK_BG,
                    vt::COLOR_HC_DARK_BORDER,
                    (vt::HC_BORDER_WIDTH_DIP * s).max(1.0),
                ),
                _ => (
                    vt::COLOR_HC_LIGHT_BG,
                    vt::COLOR_HC_LIGHT_BORDER,
                    (vt::HC_BORDER_WIDTH_DIP * s).max(1.0),
                ),
            };
            let mut fill_paint = Paint::default();
            fill_paint.set_color(rgba(rgba4(fill_rgba)));
            fill_paint.anti_alias = true;
            pm.fill_path(&path, &fill_paint, FillRule::Winding, Transform::identity(), None);

            // 3. Cached content (clipped to animated path during motion; direct blit_over when steady).
            if collapsed_alpha > 0.005 {
                if let Some(cp) = self.collapsed_clock_cache.as_ref() {
                    let cx = ((self.layout.anchor_cx_local_dip * s) - cp.width() as f32 * 0.5)
                        .round() as i32;
                    let pp = PixmapPaint {
                        opacity: collapsed_alpha,
                        ..Default::default()
                    };
                    pm.draw_pixmap(cx, 0, cp.as_ref(), &pp, Transform::identity(), None);
                }
            }
            if content_alpha > 0.005 {
                if let Some(content) = self.content_cache.as_ref() {
                    if is_steady || (e >= 0.999 && content_alpha >= 0.999) {
                        gfx::blit_over(&mut pm.as_mut(), content, 0, 0);
                    } else {
                        let mut mask = self
                            .clip_mask
                            .take()
                            .filter(|m| m.width() == pw && m.height() == ph)
                            .or_else(|| Mask::new(pw, ph));
                        if let Some(m) = mask.as_mut() {
                            m.clear();
                            m.fill_path(&path, FillRule::Winding, true, Transform::identity());
                        }
                        let pp = PixmapPaint {
                            opacity: content_alpha,
                            ..Default::default()
                        };
                        pm.draw_pixmap(0, 0, content.as_ref(), &pp, Transform::identity(), mask.as_ref());
                        self.clip_mask = mask;
                    }
                }
            }

            // 4. High Contrast rim hairline (steps 3–9 only, omitting top edge y = 0).
            if let Some(rim) = island_layout::build_notch_rim_inset_path(
                x0_local * s,
                0.0,
                frame.body_w * s,
                frame.h * s,
                frame.r * s,
                frame.s * s,
                rim_w_px * 0.5,
            ) {
                let mut rp = Paint::default();
                rp.set_color(rgba(rgba4(rim_rgba)));
                rp.anti_alias = true;
                pm.stroke_path(
                    &rim,
                    &rp,
                    &Stroke {
                        width: rim_w_px,
                        ..Default::default()
                    },
                    Transform::identity(),
                    None,
                );
            }
        } else {
            paint_glossy_doff_fill(
                &mut pm,
                &path,
                x0_local * s,
                frame.outer_w * s,
                frame.h * s,
                s,
                self.hover_header,
                0.0,
                false,
            );

            // 3. Cached content (clipped to animated path during motion; direct blit_over when steady).
            if collapsed_alpha > 0.005 {
                if let Some(cp) = self.collapsed_clock_cache.as_ref() {
                    let cx = ((self.layout.anchor_cx_local_dip * s) - cp.width() as f32 * 0.5)
                        .round() as i32;
                    let pp = PixmapPaint {
                        opacity: collapsed_alpha,
                        ..Default::default()
                    };
                    pm.draw_pixmap(cx, 0, cp.as_ref(), &pp, Transform::identity(), None);
                }
            }
            if content_alpha > 0.005 {
                if let Some(content) = self.content_cache.as_ref() {
                    if is_steady || (e >= 0.999 && content_alpha >= 0.999) {
                        gfx::blit_over(&mut pm.as_mut(), content, 0, 0);
                    } else {
                        let mut mask = self
                            .clip_mask
                            .take()
                            .filter(|m| m.width() == pw && m.height() == ph)
                            .or_else(|| Mask::new(pw, ph));
                        if let Some(m) = mask.as_mut() {
                            m.clear();
                            m.fill_path(&path, FillRule::Winding, true, Transform::identity());
                        }
                        let pp = PixmapPaint {
                            opacity: content_alpha,
                            ..Default::default()
                        };
                        pm.draw_pixmap(0, 0, content.as_ref(), &pp, Transform::identity(), mask.as_ref());
                        self.clip_mask = mask;
                    }
                }
            }

            // 4. Glossy Doff dual-tone glass rim (inner dark bevel + outer specular gradient).
            paint_glossy_doff_rim(
                &mut pm,
                x0_local * s,
                frame.body_w * s,
                frame.h * s,
                frame.r * s,
                frame.s * s,
                vt::hairline_px(s),
                self.hover_header,
            );
        }

        // 5. Present via UpdateLayeredWindow (ULW_ALPHA) & update WM_NCHITTEST state.
        let win_x = self.origin_px.0 + (self.layout.surface_x_dip * s).round() as i32;
        let win_y = self.origin_px.1;
        if self.surface.as_ref().is_none_or(|sf| sf.w != pw || sf.h != ph) {
            self.surface = Surface::new(pw, ph);
        }
        if let Some(sf) = self.surface.as_mut() {
            sf.bytes().copy_from_slice(pm.data());
            sf.present_alpha(self.hwnd, win_x, win_y, window_alpha);
        }
        self.frame_pm = Some(pm);
        HIT_STATE.set(HitState {
            hwnd: self.hwnd.0 as isize,
            visible: self.fsm.state().is_overlay_visible(),
            click_through: self.click_through,
            win_x_px: win_x,
            win_y_px: win_y,
            dpi: s,
            x0_local_dip: x0_local,
            body_w_dip: frame.body_w,
            h_dip: frame.h,
            r_dip: frame.r,
            s_dip: frame.s,
        });
    }
}
