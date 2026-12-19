//! Pure-Rust Dynamic Island notch geometry, easing curves, analytical hit-testing,
//! and responsive layout math (`R2`–`R3`, `ADR-03`, `ADR-04`).
//!
//! Zero `windows::*` dependency (depends only on `tiny_skia` and `std`).
//! Every numeric constant matches `dsg4_sa1-design-tokens.json` `v3.0.0` verbatim
//! and is shared by `menubar.rs`, `island.rs`, and offscreen parity renderers.

use tiny_skia::{Path, PathBuilder};

/// Concave inverse-rounded shoulder radius in DIP (`PixelPerch v1.3.0`, `ADR-03`).
pub const SHOULDER_DIP: f32 = 12.0;

/// Collapsed notch geometry (DIP, flush with `menubar::H = 30.0`).
pub const COLLAPSED_H_DIP: f32 = 30.0;
pub const COLLAPSED_R_DIP: f32 = 15.0;
pub const COLLAPSED_BODY_MIN_DIP: f32 = 148.0;
pub const COLLAPSED_BODY_NOM_DIP: f32 = 160.0;
pub const COLLAPSED_BODY_MAX_DIP: f32 = 176.0;
pub const COLLAPSED_W_MIN_DIP: f32 = 172.0;
pub const COLLAPSED_W_NOM_DIP: f32 = 184.0;
pub const COLLAPSED_W_MAX_DIP: f32 = 200.0;
pub const COLLAPSED_PAD_X_DIP: f32 = 12.0;
pub const COLLAPSED_CLOCK_GAP_DIP: f32 = 8.0;
pub const COLLAPSED_INDICATOR_W_DIP: f32 = 14.0;
pub const COLLAPSED_INDICATOR_DOT_DIP: f32 = 6.0;
pub const COLLAPSED_INNER_MAX_DIP: f32 = COLLAPSED_BODY_MAX_DIP - 2.0 * COLLAPSED_PAD_X_DIP;
pub const IDLE_FIT_MIN_SCALE: f32 = 0.85;

/// Expanded shell & surface geometry (DIP, fixed across all 4 tabs).
pub const EXPANDED_OUTER_W_DIP: f32 = 416.0;
pub const EXPANDED_OUTER_H_DIP: f32 = 300.0;
pub const EXPANDED_BODY_W_DIP: f32 = 392.0;
pub const EXPANDED_R_DIP: f32 = 24.0;
pub const EXPANDED_PAD_X_DIP: f32 = 16.0;
pub const SHADOW_MARGIN_DIP: f32 = 16.0;
pub const SURFACE_W_DIP: f32 = 448.0;
pub const SURFACE_H_DIP: f32 = 316.0;
pub const SCREEN_EDGE_MARGIN_DIP: f32 = 8.0;

/// Expanded chrome anatomy (DIP, `DSG4-M04`).
pub const HEADER_H_DIP: f32 = 30.0;
pub const GRIP_PILL_W_DIP: f32 = 32.0;
pub const GRIP_PILL_H_DIP: f32 = 4.0;
pub const GRIP_PILL_R_DIP: f32 = 2.0;
pub const COLLAPSE_BTN_W_DIP: f32 = 28.0;
pub const COLLAPSE_BTN_H_DIP: f32 = 22.0;
pub const COLLAPSE_BTN_R_DIP: f32 = 6.0;
pub const TAB_COUNT: usize = 4;
pub const TAB_STRIP_H_DIP: f32 = 30.0;
pub const TAB_ITEM_W_DIP: f32 = 87.0;
pub const TAB_GAP_DIP: f32 = 4.0;
pub const TAB_RADIUS_DIP: f32 = 8.0;
pub const DIVIDER_H_DIP: f32 = 6.0;
pub const DIVIDER_Y_DIP: f32 = 63.0;
pub const CONTENT_W_DIP: f32 = 360.0;
pub const CONTENT_H_DIP: f32 = 220.0;
pub const CONTENT_MIN_W_DIP: f32 = 320.0;
pub const CONTENT_MIN_H_DIP: f32 = 170.0;
pub const CONTENT_OX_DIP: f32 = SHADOW_MARGIN_DIP + SHOULDER_DIP + EXPANDED_PAD_X_DIP;
pub const CONTENT_OY_DIP: f32 = HEADER_H_DIP + TAB_STRIP_H_DIP + DIVIDER_H_DIP;
pub const BOTTOM_PAD_DIP: f32 = 14.0;

/// Quarter-circle cubic Bezier constant `4 * (sqrt(2) - 1) / 3`
/// (identical IEEE-754 `f32` bit pattern to `0.55228475` in `design-tokens.json` `v3.0.0`).
pub const BEZIER_KAPPA: f32 = 0.552_284_8;

/// Canonical `M-D4` async-state geometry inside the `360 × 220 DIP` Dynamic Island content slot.
pub const ASYNC_CARD_RECT_DIP: [f32; 4] = [8.0, 26.0, 344.0, 128.0];
pub const ASYNC_PRIMARY_CTA_RECT_DIP: [f32; 4] = [120.0, 166.0, 120.0, 30.0];
pub const ASYNC_DUAL_LEFT_CTA_RECT_DIP: [f32; 4] = [10.0, 166.0, 140.0, 30.0];
pub const ASYNC_DUAL_RIGHT_CTA_RECT_DIP: [f32; 4] = [158.0, 166.0, 192.0, 30.0];
pub const ASYNC_HWMON_BANNER_RECT_DIP: [f32; 4] = [0.0, 82.0, 360.0, 28.0];
pub const ASYNC_HWMON_RETRY_RECT_DIP: [f32; 4] = [284.0, 85.0, 70.0, 22.0];

/// Returns `true` iff `r = [x, y, w, h]` fits completely inside the `360 × 220 DIP` content slot.
pub const fn rect_fits_content_slot(r: [f32; 4]) -> bool {
    r[0] >= 0.0
        && r[1] >= 0.0
        && r[2] > 0.0
        && r[3] > 0.0
        && r[0] + r[2] <= CONTENT_W_DIP
        && r[1] + r[3] <= CONTENT_H_DIP
}

/// Interpolated notch contour parameters for one animation frame (DIP).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotchFrame {
    pub outer_w: f32,
    pub body_w: f32,
    pub h: f32,
    pub r: f32,
    pub s: f32,
    pub shadow_alpha: f32,
}

/// Fitted typography decision for the collapsed clock (`idle_fit`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IdleFit {
    pub scale: f32,
    pub show_date: bool,
}

/// Resolved `IslandOverlay` surface and shell coordinates in primary-monitor-local DIP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExpandedLayout {
    pub surface_x_dip: f32,
    pub outer_x_screen_dip: f32,
    pub outer_x_local_dip: f32,
    pub surface_w_dip: f32,
    pub surface_h_dip: f32,
    pub outer_w_dip: f32,
    pub body_w_dip: f32,
    pub outer_h_dip: f32,
    pub content_x_local_dip: f32,
    pub content_y_local_dip: f32,
    pub content_w_dip: f32,
    pub content_h_dip: f32,
    pub anchor_cx_local_dip: f32,
    pub clamped: bool,
}

fn clamp_radii(bw: f32, h: f32, r: f32, s: f32) -> (f32, f32) {
    let r_eff = r.clamp(0.0, (h * 0.5).min(bw * 0.5));
    let s_eff = s.clamp(0.0, (h - r_eff).max(0.0));
    (r_eff, s_eff)
}

fn valid_inputs(x0: f32, y0: f32, bw: f32, h: f32, r: f32, s: f32) -> bool {
    x0.is_finite()
        && y0.is_finite()
        && bw.is_finite()
        && h.is_finite()
        && r.is_finite()
        && s.is_finite()
        && bw > 0.0
        && h > 0.0
}

/// Builds the single closed clockwise cubic-Bezier notch `Path` (10 `PathBuilder` steps,
/// `dsg4_sa1-topbar-notch-motion-spec.md` §2.2) with zero subpixel shoulder seams.
///
/// `(x0, y0)` is the outer top-left corner (including the left concave shoulder).
pub fn build_notch_path(x0: f32, y0: f32, bw: f32, h: f32, r: f32, s: f32) -> Option<Path> {
    if !valid_inputs(x0, y0, bw, h, r, s) {
        return None;
    }
    let (r_eff, s_eff) = clamp_radii(bw, h, r, s);
    let xl0 = x0;
    let xl1 = x0 + s_eff;
    let xr1 = xl1 + bw;
    let xr0 = xr1 + s_eff;
    let yb = y0 + h;
    let ks = BEZIER_KAPPA * s_eff;
    let kr = BEZIER_KAPPA * r_eff;

    let mut pb = PathBuilder::new();
    pb.move_to(xl0, y0);
    pb.line_to(xr0, y0);
    pb.cubic_to(xr0 - ks, y0, xr1, y0 + s_eff - ks, xr1, y0 + s_eff);
    pb.line_to(xr1, yb - r_eff);
    pb.cubic_to(xr1, yb - r_eff + kr, xr1 - r_eff + kr, yb, xr1 - r_eff, yb);
    pb.line_to(xl1 + r_eff, yb);
    pb.cubic_to(xl1 + r_eff - kr, yb, xl1, yb - r_eff + kr, xl1, yb - r_eff);
    pb.line_to(xl1, y0 + s_eff);
    pb.cubic_to(xl1, y0 + s_eff - ks, xl0 + ks, y0, xl0, y0);
    pb.close();
    pb.finish()
}

/// Builds the open notch rim hairline `Path` (steps 3–9 only, omitting the top `y = y0`
/// edge so no stroke line appears flush against the top screen border).
pub fn build_notch_rim_path(x0: f32, y0: f32, bw: f32, h: f32, r: f32, s: f32) -> Option<Path> {
    if !valid_inputs(x0, y0, bw, h, r, s) {
        return None;
    }
    let (r_eff, s_eff) = clamp_radii(bw, h, r, s);
    let xl0 = x0;
    let xl1 = x0 + s_eff;
    let xr1 = xl1 + bw;
    let xr0 = xr1 + s_eff;
    let yb = y0 + h;
    let ks = BEZIER_KAPPA * s_eff;
    let kr = BEZIER_KAPPA * r_eff;

    let mut pb = PathBuilder::new();
    pb.move_to(xr0, y0);
    pb.cubic_to(xr0 - ks, y0, xr1, y0 + s_eff - ks, xr1, y0 + s_eff);
    pb.line_to(xr1, yb - r_eff);
    pb.cubic_to(xr1, yb - r_eff + kr, xr1 - r_eff + kr, yb, xr1 - r_eff, yb);
    pb.line_to(xl1 + r_eff, yb);
    pb.cubic_to(xl1 + r_eff - kr, yb, xl1, yb - r_eff + kr, xl1, yb - r_eff);
    pb.line_to(xl1, y0 + s_eff);
    pb.cubic_to(xl1, y0 + s_eff - ks, xl0 + ks, y0, xl0, y0);
    pb.finish()
}

/// Builds the open rim path shifted inward by `inset` (typically `stroke_width * 0.5`)
/// while keeping both top ear tips anchored at `y = y0`.
pub fn build_notch_rim_inset_path(
    x0: f32,
    y0: f32,
    bw: f32,
    h: f32,
    r: f32,
    s: f32,
    inset: f32,
) -> Option<Path> {
    let d = inset.max(0.0);
    build_notch_rim_path(
        x0 + d,
        y0,
        (bw - 2.0 * d).max(1.0),
        (h - d).max(1.0),
        (r - d).max(0.0),
        s,
    )
}

/// Exact analytical hit-test for `(px, py)` relative to the notch outer top-left
/// `(x in [0, bw + 2s), y in [0, h))` (`rnd4_sa2-click-only-state-motion-spec.md` §3.1).
///
/// Returns `false` in the concave empty corners beneath both ears and outside the
/// bottom rounded corners.
pub fn point_in_notch(px: f32, py: f32, bw: f32, h: f32, r: f32, s: f32) -> bool {
    if !px.is_finite() || !py.is_finite() || !valid_inputs(0.0, 0.0, bw, h, r, s) {
        return false;
    }
    let (r, s) = clamp_radii(bw, h, r, s);
    if py < 0.0 || py >= h || px < 0.0 || px >= bw + 2.0 * s {
        return false;
    }
    let bx = px - s;
    // Left concave shoulder: inside notch iff outside the cutout circle centered at (0, s).
    if bx < 0.0 {
        if py >= s {
            return false;
        }
        let dx = px;
        let dy = s - py;
        return dx * dx + dy * dy >= s * s;
    }
    // Right concave shoulder: mirror centered at (bw + 2s, s).
    if bx >= bw {
        if py >= s {
            return false;
        }
        let dx = (bw + 2.0 * s) - px;
        let dy = s - py;
        return dx * dx + dy * dy >= s * s;
    }
    // Bottom-left convex corner centered at (r, h - r).
    if bx < r && py > h - r {
        let dx = r - bx;
        let dy = py - (h - r);
        return dx * dx + dy * dy <= r * r;
    }
    // Bottom-right convex corner centered at (bw - r, h - r).
    if bx > bw - r && py > h - r {
        let dx = bx - (bw - r);
        let dy = py - (h - r);
        return dx * dx + dy * dy <= r * r;
    }
    true
}

/// Linear interpolation helper.
#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Cubic ease-out for expanding (`p: 0.0 -> 1.0`): `1 - (1 - p)^3` (zero overshoot).
pub fn expand_easing(p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    1.0 - (1.0 - p).powi(3)
}

/// Easing factor `e = 1 - c = p^3` for collapsing (`p: 1.0 -> 0.0`), where
/// `c = 1 - (1 - (1 - p))^3 = 1 - p^3` (`dsg4_sa4-handoff-parity-contract.md` §4 #1).
///
/// Passing `e` to `lerp(from_outer_w, 416.0, e)` monotonically shrinks from `416.0`
/// down to `from_outer_w` as `p` goes `1.0 -> 0.0`.
pub fn collapse_easing(p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    p.powi(3)
}

/// Interpolates the notch outer dimensions while keeping `SHOULDER_DIP = 12.0` constant.
pub fn interpolate_notch(from_outer_w: f32, to_outer_w: f32, to_h: f32, e: f32) -> NotchFrame {
    let e = e.clamp(0.0, 1.0);
    let outer_w = lerp(from_outer_w, to_outer_w, e);
    let body_w = (outer_w - 2.0 * SHOULDER_DIP).max(1.0);
    let h = lerp(COLLAPSED_H_DIP, to_h, e);
    let r = lerp(COLLAPSED_R_DIP, EXPANDED_R_DIP, e);
    NotchFrame {
        outer_w,
        body_w,
        h,
        r,
        s: SHOULDER_DIP,
        shadow_alpha: e,
    }
}

/// Tab content opacity during expand (`[0.25, 0.90]`) and collapse (`[0.85, 0.45]`).
pub fn content_fade_opacity(p: f32, expanding: bool) -> f32 {
    let p = p.clamp(0.0, 1.0);
    if expanding {
        ((p - 0.25) / (0.90 - 0.25)).clamp(0.0, 1.0)
    } else {
        ((p - 0.45) / (0.85 - 0.45)).clamp(0.0, 1.0)
    }
}

/// Computes the collapsed outer width (including both `12.0 DIP` shoulders),
/// clamped to `172.0..=200.0 DIP`.
pub fn compute_collapsed_outer_w(time_w: f32, date_w: f32, has_indicator: bool) -> f32 {
    let tw = time_w.max(0.0);
    let dw = date_w.max(0.0);
    let gap = if tw > 0.0 && dw > 0.0 {
        COLLAPSED_CLOCK_GAP_DIP
    } else {
        0.0
    };
    let ind = if has_indicator {
        COLLAPSED_INDICATOR_W_DIP
    } else {
        0.0
    };
    (tw + gap + dw + ind + 2.0 * COLLAPSED_PAD_X_DIP + 2.0 * SHOULDER_DIP)
        .clamp(COLLAPSED_W_MIN_DIP, COLLAPSED_W_MAX_DIP)
}

/// `idle_fit` fallback for localized collapsed clock strings: scale down to `0.85x`
/// when exceeding `152.0 DIP` inner budget, then drop the date to show time only.
pub fn compute_idle_fit(time_w: f32, date_w: f32, has_indicator: bool) -> IdleFit {
    let tw = time_w.max(0.0);
    let dw = date_w.max(0.0);
    let ind = if has_indicator {
        COLLAPSED_INDICATOR_W_DIP
    } else {
        0.0
    };
    let budget = (COLLAPSED_INNER_MAX_DIP - ind).max(1.0);
    let gap = if tw > 0.0 && dw > 0.0 {
        COLLAPSED_CLOCK_GAP_DIP
    } else {
        0.0
    };
    let full = tw + gap + dw;
    if dw <= 0.0 || full <= budget {
        IdleFit {
            scale: 1.0,
            show_date: dw > 0.0,
        }
    } else if full * IDLE_FIT_MIN_SCALE <= budget {
        IdleFit {
            scale: (budget / full).clamp(IDLE_FIT_MIN_SCALE, 1.0),
            show_date: true,
        }
    } else {
        let scale = if tw > budget {
            (budget / tw).clamp(IDLE_FIT_MIN_SCALE, 1.0)
        } else {
            1.0
        };
        IdleFit {
            scale,
            show_date: false,
        }
    }
}

/// Resolves the expanded `IslandOverlay` surface geometry anchored on `anchor_cx`
/// (collapsed notch midpoint in primary-monitor-local DIP), clamping cleanly on
/// narrow displays while maintaining `>= 320 × 170 DIP` content whenever `screen_w >= 392`.
pub fn compute_expanded_layout(screen_w: f32, work_h: f32, anchor_cx: f32) -> ExpandedLayout {
    let min_outer_w = CONTENT_MIN_W_DIP + 2.0 * EXPANDED_PAD_X_DIP + 2.0 * SHOULDER_DIP;
    let max_avail_w = (screen_w - 2.0 * SCREEN_EDGE_MARGIN_DIP).max(1.0);
    let outer_w_dip = if max_avail_w >= min_outer_w {
        EXPANDED_OUTER_W_DIP.min(max_avail_w)
    } else {
        max_avail_w
    };

    let min_outer_h =
        HEADER_H_DIP + TAB_STRIP_H_DIP + DIVIDER_H_DIP + CONTENT_MIN_H_DIP + BOTTOM_PAD_DIP;
    let outer_h_dip = EXPANDED_OUTER_H_DIP.min((work_h - SHADOW_MARGIN_DIP).max(min_outer_h));

    let ideal_outer_x = anchor_cx - outer_w_dip * 0.5;
    let max_outer_x = (screen_w - outer_w_dip - SCREEN_EDGE_MARGIN_DIP).max(SCREEN_EDGE_MARGIN_DIP);
    let outer_x_screen_dip = ideal_outer_x.clamp(SCREEN_EDGE_MARGIN_DIP, max_outer_x);
    let clamped = (outer_x_screen_dip - ideal_outer_x).abs() > 0.01
        || (outer_w_dip - EXPANDED_OUTER_W_DIP).abs() > 0.01
        || (outer_h_dip - EXPANDED_OUTER_H_DIP).abs() > 0.01;

    let surface_x_dip = outer_x_screen_dip - SHADOW_MARGIN_DIP;
    let surface_w_dip = outer_w_dip + 2.0 * SHADOW_MARGIN_DIP;
    let surface_h_dip = outer_h_dip + SHADOW_MARGIN_DIP;
    let body_w_dip = (outer_w_dip - 2.0 * SHOULDER_DIP).max(1.0);
    let content_x_local_dip = CONTENT_OX_DIP;
    let content_y_local_dip = CONTENT_OY_DIP;
    let content_w_dip = (body_w_dip - 2.0 * EXPANDED_PAD_X_DIP).max(1.0);
    let content_h_dip =
        (outer_h_dip - HEADER_H_DIP - TAB_STRIP_H_DIP - DIVIDER_H_DIP - BOTTOM_PAD_DIP).max(1.0);
    let anchor_cx_local_dip =
        (anchor_cx - surface_x_dip).clamp(SHADOW_MARGIN_DIP, surface_w_dip - SHADOW_MARGIN_DIP);

    ExpandedLayout {
        surface_x_dip,
        outer_x_screen_dip,
        outer_x_local_dip: SHADOW_MARGIN_DIP,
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

/// Horizontal outer-left origin (surface-local DIP) of an animated notch frame,
/// clamped inside the `[SHADOW_MARGIN_DIP, surface_w - SHADOW_MARGIN_DIP]` inner band.
pub fn anim_notch_x0_local(layout: &ExpandedLayout, frame_outer_w: f32) -> f32 {
    let max_x0 = (layout.surface_w_dip - SHADOW_MARGIN_DIP - frame_outer_w).max(SHADOW_MARGIN_DIP);
    (layout.anchor_cx_local_dip - frame_outer_w * 0.5).clamp(SHADOW_MARGIN_DIP, max_x0)
}

/// Surface-local DIP rect `(x, y, w, h)` for tab button `index` (`0..4`).
/// At nominal `content_w = 360.0`, matches `4 × 87.0 + 3 × 4.0` (`x = 44, 135, 226, 317`).
pub fn tab_button_rect_local(layout: &ExpandedLayout, index: usize) -> (f32, f32, f32, f32) {
    let total_gap = TAB_GAP_DIP * (TAB_COUNT as f32 - 1.0);
    let w = (layout.content_w_dip - total_gap) / TAB_COUNT as f32;
    let x = layout.content_x_local_dip + index as f32 * (w + TAB_GAP_DIP);
    (x, HEADER_H_DIP, w, TAB_STRIP_H_DIP)
}

/// Returns the tab index (`0..4`) containing surface-local DIP point `(x, y)`.
pub fn tab_index_at(layout: &ExpandedLayout, x_local: f32, y_local: f32) -> Option<usize> {
    if y_local < HEADER_H_DIP || y_local >= HEADER_H_DIP + TAB_STRIP_H_DIP {
        return None;
    }
    for i in 0..TAB_COUNT {
        let (tx, ty, tw, th) = tab_button_rect_local(layout, i);
        if x_local >= tx && x_local < tx + tw && y_local >= ty && y_local < ty + th {
            return Some(i);
        }
    }
    None
}

/// Surface-local DIP rect `(x, y, w, h)` for the header collapse `^` button (`(376, 4, 28, 22)` nominal).
pub fn collapse_btn_rect_local(layout: &ExpandedLayout) -> (f32, f32, f32, f32) {
    let x = layout.content_x_local_dip + layout.content_w_dip - COLLAPSE_BTN_W_DIP;
    let y = (HEADER_H_DIP - COLLAPSE_BTN_H_DIP) * 0.5;
    (x, y, COLLAPSE_BTN_W_DIP, COLLAPSE_BTN_H_DIP)
}

/// Surface-local DIP rect `(x, y, w, h)` for the centered header grip pill (`(208, 13, 32, 4)` nominal).
pub fn grip_pill_rect_local(layout: &ExpandedLayout) -> (f32, f32, f32, f32) {
    let x = (layout.surface_w_dip - GRIP_PILL_W_DIP) * 0.5;
    let y = (HEADER_H_DIP - GRIP_PILL_H_DIP) * 0.5;
    (x, y, GRIP_PILL_W_DIP, GRIP_PILL_H_DIP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{Color, FillRule, Paint, PathSegment, Pixmap, Transform};

    fn approx(a: f32, b: f32, eps: f32) {
        assert!((a - b).abs() <= eps, "expected {b} +/- {eps}, got {a}");
    }

    #[test]
    fn t_prg4_sa2_01_bezier_path_and_rim_segments() {
        for (outer_w, bw, h, r) in [
            (172.0, 148.0, 30.0, 15.0),
            (184.0, 160.0, 30.0, 15.0),
            (200.0, 176.0, 30.0, 15.0),
            (416.0, 392.0, 300.0, 24.0),
        ] {
            let p = build_notch_path(0.0, 0.0, bw, h, r, SHOULDER_DIP).unwrap();
            let segs: Vec<PathSegment> = p.segments().collect();
            assert_eq!(segs.len(), 10, "outer_w={outer_w} must have 10 segments");
            let b = p.bounds();
            approx(b.left(), 0.0, 1e-4);
            approx(b.top(), 0.0, 1e-4);
            approx(b.right(), outer_w, 1e-4);
            approx(b.bottom(), h, 1e-4);

            // Verify first cubic (right ear) and last cubic (left ear) control points match kappa.
            let ks = BEZIER_KAPPA * SHOULDER_DIP;
            match segs[2] {
                PathSegment::CubicTo(p1, p2, p3) => {
                    approx(p1.x, outer_w - ks, 1e-3);
                    approx(p1.y, 0.0, 1e-4);
                    approx(p2.x, outer_w - SHOULDER_DIP, 1e-4);
                    approx(p2.y, SHOULDER_DIP - ks, 1e-3);
                    approx(p3.x, outer_w - SHOULDER_DIP, 1e-4);
                    approx(p3.y, SHOULDER_DIP, 1e-4);
                }
                other => panic!("expected CubicTo at step 3, got {other:?}"),
            }
            assert!(matches!(segs[9], PathSegment::Close));

            // Rim has MoveTo + 7 segments (steps 3..=9) = 8 path segments, NO Close.
            let rim = build_notch_rim_path(0.0, 0.0, bw, h, r, SHOULDER_DIP).unwrap();
            let rsegs: Vec<PathSegment> = rim.segments().collect();
            assert_eq!(rsegs.len(), 8);
            assert!(matches!(rsegs[0], PathSegment::MoveTo(pt) if (pt.x - outer_w).abs() < 1e-4 && pt.y == 0.0));
            assert!(!rsegs.iter().any(|s| matches!(s, PathSegment::Close)));
        }

        // Canonical expanded-in-surface check matches dsg4_sa1-design-tokens.json verbatim.
        let exp = build_notch_path(16.0, 0.0, 392.0, 300.0, 24.0, 12.0).unwrap();
        let segs: Vec<PathSegment> = exp.segments().collect();
        match segs[2] {
            PathSegment::CubicTo(p1, p2, p3) => {
                approx(p1.x, 425.3726, 1e-3);
                approx(p2.x, 420.0, 1e-4);
                approx(p2.y, 5.3726, 1e-3);
                approx(p3.x, 420.0, 1e-4);
                approx(p3.y, 12.0, 1e-4);
            }
            _ => unreachable!(),
        }

        // Extreme / degenerate clamping.
        assert!(build_notch_path(0.0, 0.0, 100.0, 0.0, 10.0, 12.0).is_none());
        assert!(build_notch_path(0.0, 0.0, 0.0, 30.0, 10.0, 12.0).is_none());
        assert!(build_notch_path(f32::NAN, 0.0, 100.0, 30.0, 10.0, 12.0).is_none());
        let clamped = build_notch_path(0.0, 0.0, 20.0, 10.0, 99.0, 99.0).unwrap();
        // r_eff = min(5, 10) = 5, s_eff = max(10 - 5, 0) = 5 => outer_w = 20 + 10 = 30.
        approx(clamped.bounds().width(), 30.0, 1e-4);
    }

    #[test]
    fn t_prg4_sa2_02_pixmap_symmetry_across_dpi() {
        let pad = 4u32;
        for dpi in [1.0f32, 1.25, 1.5, 2.0] {
            for (bw, h, r) in [(160.0f32, 30.0f32, 15.0f32), (392.0, 300.0, 24.0)] {
                let outer_w_px = ((bw + 2.0 * SHOULDER_DIP) * dpi).round() as u32;
                let h_px = (h * dpi).round() as u32;
                let mut pm = Pixmap::new(outer_w_px + pad * 2, h_px + pad).unwrap();
                let path = build_notch_path(
                    pad as f32,
                    0.0,
                    bw * dpi,
                    h_px as f32,
                    r * dpi,
                    SHOULDER_DIP * dpi,
                )
                .unwrap();
                let mut paint = Paint::default();
                paint.set_color(Color::from_rgba8(0x1F, 0x1C, 0x1C, 0xFF));
                paint.anti_alias = true;
                pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);

                let pw = pm.width();
                let ph = pm.height();
                let data = pm.data();
                // Zero pixels with alpha > 0 outside outer_rect.
                for y in 0..ph {
                    for x in 0..pw {
                        let a = data[((y * pw + x) * 4 + 3) as usize];
                        if x < pad || x >= pad + outer_w_px || y >= h_px {
                            assert_eq!(a, 0, "leak outside rect at dpi={dpi} ({x},{y}) a={a}");
                        }
                    }
                }
                // Top edge y = 0 is flush inside the body.
                let body_l = pad + (SHOULDER_DIP * dpi).ceil() as u32 + 1;
                let body_r = pad + outer_w_px - (SHOULDER_DIP * dpi).ceil() as u32 - 1;
                for x in body_l..body_r {
                    let a = data[(x * 4 + 3) as usize];
                    assert_eq!(a, 255, "top edge gap at dpi={dpi} x={x} a={a}");
                }
                // Exact algebraic mirror symmetry of cubic Bezier control points (eps = 1e-3 px).
                let mirror_sum = 2.0 * pad as f32 + outer_w_px as f32;
                let segs: Vec<PathSegment> = path.segments().collect();
                for (r_idx, l_idx) in [(2usize, 8usize), (4usize, 6usize)] {
                    match (segs[r_idx], segs[l_idx]) {
                        (
                            PathSegment::CubicTo(rp1, rp2, rp3),
                            PathSegment::CubicTo(lp1, lp2, lp3),
                        ) => {
                            let r_start = match segs[r_idx - 1] {
                                PathSegment::LineTo(pt) | PathSegment::MoveTo(pt) => pt,
                                _ => unreachable!(),
                            };
                            approx(r_start.x + lp3.x, mirror_sum, 1e-3);
                            approx(r_start.y, lp3.y, 1e-3);
                            approx(rp1.x + lp2.x, mirror_sum, 1e-3);
                            approx(rp1.y, lp2.y, 1e-3);
                            approx(rp2.x + lp1.x, mirror_sum, 1e-3);
                            approx(rp2.y, lp1.y, 1e-3);
                            let l_start = match segs[l_idx - 1] {
                                PathSegment::LineTo(pt) => pt,
                                _ => unreachable!(),
                            };
                            approx(rp3.x + l_start.x, mirror_sum, 1e-3);
                            approx(rp3.y, l_start.y, 1e-3);
                        }
                        _ => unreachable!(),
                    }
                }
                // Rasterized horizontal symmetry: `tiny-skia` 0.11 uses an asymmetric top-left
                // 4x4 supersampler (1 step = 16/255; even `PathBuilder::from_circle` shows diff 16).
                // Expect 0 diff everywhere outside the 1-px AA edge and <= 32 (2/16) on AA pixels.
                for y in 0..h_px {
                    for dx in 0..(outer_w_px / 2) {
                        let xl = pad + dx;
                        let xr = pad + outer_w_px - 1 - dx;
                        let al = data[((y * pw + xl) * 4 + 3) as usize] as i16;
                        let ar = data[((y * pw + xr) * 4 + 3) as usize] as i16;
                        if (al == 0 || al == 255) && (ar == 0 || ar == 255) {
                            assert_eq!(al, ar, "solid/empty asymmetry dpi={dpi} y={y} dx={dx}");
                        } else {
                            assert!(
                                (al - ar).abs() <= 32,
                                "AA asymmetry dpi={dpi} y={y} dx={dx}: {al} vs {ar}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn t_prg4_sa2_03_analytical_point_in_notch() {
        let (bw, h, r, s) = (160.0, 30.0, 15.0, 12.0);
        let w = bw + 2.0 * s;
        // Empty corners beneath concave ears.
        assert!(!point_in_notch(1.0, 11.0, bw, h, r, s));
        assert!(!point_in_notch(w - 2.0, 11.0, bw, h, r, s));
        assert!(!point_in_notch(6.0, 20.0, bw, h, r, s));
        // Inside concave ears near top edge.
        assert!(point_in_notch(11.0, 0.5, bw, h, r, s));
        assert!(point_in_notch(w - 11.0, 0.5, bw, h, r, s));
        // Body interior & center.
        assert!(point_in_notch(w * 0.5, h * 0.5, bw, h, r, s));
        assert!(point_in_notch(s + 1.0, 0.0, bw, h, r, s));
        // Bottom corners: outside vs inside.
        assert!(!point_in_notch(s + 0.5, h - 0.5, bw, h, r, s));
        assert!(!point_in_notch(s + bw - 0.5, h - 0.5, bw, h, r, s));
        assert!(point_in_notch(s + r, h - 1.0, bw, h, r, s));
        assert!(point_in_notch(s + bw - r, h - 1.0, bw, h, r, s));
        // Bounds & NaN.
        assert!(!point_in_notch(-0.1, 5.0, bw, h, r, s));
        assert!(!point_in_notch(w, 5.0, bw, h, r, s));
        assert!(!point_in_notch(50.0, h, bw, h, r, s));
        assert!(!point_in_notch(f32::NAN, 5.0, bw, h, r, s));
    }

    #[test]
    fn t_prg4_sa2_04_easing_and_content_fade() {
        approx(expand_easing(0.0), 0.0, 1e-6);
        approx(expand_easing(1.0), 1.0, 1e-6);
        approx(expand_easing(0.5), 0.875, 1e-6);
        let mut prev = -1.0f32;
        for i in 0..=100 {
            let p = i as f32 / 100.0;
            let e = expand_easing(p);
            assert!(e >= prev && e <= 1.0);
            prev = e;
        }

        // Collapse: e = 1 - c = p^3 so lerp(184, 416, e) shrinks monotonically as p: 1 -> 0.
        approx(collapse_easing(1.0), 1.0, 1e-6);
        approx(collapse_easing(0.5), 0.125, 1e-6);
        approx(collapse_easing(0.0), 0.0, 1e-6);
        let mut prev_w = 417.0f32;
        for i in (0..=100).rev() {
            let p = i as f32 / 100.0;
            let f = interpolate_notch(184.0, 416.0, 300.0, collapse_easing(p));
            assert!(f.outer_w <= prev_w + 1e-5);
            approx(f.s, SHOULDER_DIP, 1e-6);
            approx(f.body_w, f.outer_w - 24.0, 1e-5);
            prev_w = f.outer_w;
        }

        // Content fade ranges.
        approx(content_fade_opacity(0.0, true), 0.0, 1e-6);
        approx(content_fade_opacity(0.25, true), 0.0, 1e-6);
        assert!(content_fade_opacity(0.575, true) > 0.49);
        approx(content_fade_opacity(0.90, true), 1.0, 1e-6);
        approx(content_fade_opacity(1.0, false), 1.0, 1e-6);
        approx(content_fade_opacity(0.85, false), 1.0, 1e-6);
        approx(content_fade_opacity(0.65, false), 0.5, 1e-5);
        approx(content_fade_opacity(0.45, false), 0.0, 1e-6);
    }

    #[test]
    fn t_prg4_sa2_05_collapsed_and_expanded_layout_clamping() {
        approx(compute_collapsed_outer_w(30.0, 20.0, false), 172.0, 1e-5);
        approx(compute_collapsed_outer_w(50.0, 78.0, false), 184.0, 1e-5);
        approx(compute_collapsed_outer_w(90.0, 110.0, true), 200.0, 1e-5);

        // idle_fit: normal -> scale-down -> time-only.
        let fit_ok = compute_idle_fit(50.0, 70.0, false);
        assert!(fit_ok.show_date && (fit_ok.scale - 1.0).abs() < 1e-6);
        let fit_scaled = compute_idle_fit(70.0, 90.0, false); // 168 * 0.85 = 142.8 <= 152
        assert!(fit_scaled.show_date && fit_scaled.scale >= IDLE_FIT_MIN_SCALE && fit_scaled.scale < 1.0);
        let fit_time = compute_idle_fit(70.0, 140.0, true);
        assert!(!fit_time.show_date);

        // Normal desktop 1440 x 900.
        let nom = compute_expanded_layout(1440.0, 900.0, 720.0);
        assert!(!nom.clamped);
        approx(nom.outer_w_dip, 416.0, 1e-5);
        approx(nom.outer_h_dip, 300.0, 1e-5);
        approx(nom.surface_w_dip, 448.0, 1e-5);
        approx(nom.surface_h_dip, 316.0, 1e-5);
        approx(nom.content_x_local_dip, 44.0, 1e-5);
        approx(nom.content_y_local_dip, 66.0, 1e-5);
        approx(nom.content_w_dip, 360.0, 1e-5);
        approx(nom.content_h_dip, 220.0, 1e-5);
        approx(nom.outer_x_screen_dip, 512.0, 1e-5);
        approx(nom.surface_x_dip, 496.0, 1e-5);
        assert_eq!(tab_button_rect_local(&nom, 0), (44.0, 30.0, 87.0, 30.0));
        assert_eq!(tab_button_rect_local(&nom, 1), (135.0, 30.0, 87.0, 30.0));
        assert_eq!(tab_button_rect_local(&nom, 2), (226.0, 30.0, 87.0, 30.0));
        assert_eq!(tab_button_rect_local(&nom, 3), (317.0, 30.0, 87.0, 30.0));
        assert_eq!(collapse_btn_rect_local(&nom), (376.0, 4.0, 28.0, 22.0));
        assert_eq!(grip_pill_rect_local(&nom), (208.0, 13.0, 32.0, 4.0));

        // Narrow display clamping keeps content >= 320 x 170 when screen_w >= 392.
        let narrow = compute_expanded_layout(400.0, 280.0, 200.0);
        assert!(narrow.clamped);
        approx(narrow.outer_w_dip, 384.0, 1e-5);
        assert!(narrow.content_w_dip >= CONTENT_MIN_W_DIP);
        assert!(narrow.content_h_dip >= CONTENT_MIN_H_DIP);

        let floor = compute_expanded_layout(392.0, 250.0, 196.0);
        approx(floor.content_w_dip, 320.0, 1e-5);
        approx(floor.content_h_dip, 170.0, 1e-5);
    }

    #[test]
    fn t_prg4_sa1_md4_async_state_rects_fit_content_slot() {
        for r in [
            ASYNC_CARD_RECT_DIP,
            ASYNC_PRIMARY_CTA_RECT_DIP,
            ASYNC_DUAL_LEFT_CTA_RECT_DIP,
            ASYNC_DUAL_RIGHT_CTA_RECT_DIP,
            ASYNC_HWMON_BANNER_RECT_DIP,
            ASYNC_HWMON_RETRY_RECT_DIP,
        ] {
            assert!(rect_fits_content_slot(r), "rect {r:?} exceeded 360x220 content slot");
        }
        assert!(ASYNC_DUAL_LEFT_CTA_RECT_DIP[0] + ASYNC_DUAL_LEFT_CTA_RECT_DIP[2] < ASYNC_DUAL_RIGHT_CTA_RECT_DIP[0]);
    }
}
