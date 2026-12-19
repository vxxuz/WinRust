//! Pure-Rust flyout horizontal anchor resolution and edge clamping (`D8`, `ADR-10`, `DSG4-M03`).
//!
//! Computes the outer layered-window `x` position (physical px) and the opening scale-animation
//! origin `(ax, ay)` (physical px) across `100%`–`200%` `PerMonitorV2` DPI scales.

/// Shadow margin around every flyout panel (`flyout.rs::MARGIN`, `visual_tokens::FLYOUT_MARGIN_DIP`).
pub const ANCHOR_MARGIN_DIP: f32 = 13.0;
/// Minimum left screen inset in DIP.
pub const ANCHOR_INSET_LEFT_DIP: f32 = 8.0;
/// Minimum right screen inset in DIP.
pub const ANCHOR_INSET_RIGHT_DIP: f32 = 4.0;

/// Horizontal anchoring policy for `Flyout::open` (`flyout.rs`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AnchorAlign {
    /// Align the panel's left edge with `left_px`.
    Left(i32),
    /// Center the panel horizontally around `center_px` (`CalFly` under `Item::Clock`).
    Center(i32),
    /// Align the panel's right edge with `right_px` (`Tray`, `ControlCenter`, `Power`).
    Right(i32),
    /// Center the panel on the primary monitor (`Settings`, `Launchpad`, `Spotlight`).
    ScreenCentered,
}

/// Alias kept for design-spec readability (`FlyoutAnchor`).
pub type FlyoutAnchor = AnchorAlign;

impl AnchorAlign {
    /// Returns [`AnchorAlign::Center`] at the midpoint of `[left_px, right_px]` without `i32` overflow.
    pub const fn center_of(left_px: i32, right_px: i32) -> Self {
        Self::Center(((left_px as i64 + right_px as i64) / 2) as i32)
    }
}

/// Resolves `(x_outer_px, origin_x_px, origin_y_px)` for a flyout window of outer size `(win_w, total_h)`.
///
/// Matches `flyout.rs` edge clamping `[8.0 * scale, screen_w_px - win_w - 4.0 * scale]`.
pub fn resolve_flyout_anchor(
    anchor: AnchorAlign,
    win_w: i32,
    total_h: f32,
    screen_w_px: i32,
    scale: f32,
) -> (i32, f32, f32) {
    let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let margin = ANCHOR_MARGIN_DIP * s;
    let margin_px = margin as i32;
    let raw_x = match anchor {
        AnchorAlign::Left(left_px) => left_px - margin_px,
        AnchorAlign::Center(center_px) => center_px - win_w / 2,
        AnchorAlign::Right(right_px) => right_px + margin_px - win_w,
        AnchorAlign::ScreenCentered => (screen_w_px - win_w) / 2,
    };
    let min_x = (ANCHOR_INSET_LEFT_DIP * s) as i32;
    let max_x = screen_w_px - win_w - (ANCHOR_INSET_RIGHT_DIP * s) as i32;
    let x = raw_x.min(max_x).max(min_x);
    let (ax, ay) = match anchor {
        AnchorAlign::Left(_) => (margin, margin),
        AnchorAlign::Center(_) => (win_w as f32 / 2.0, margin),
        AnchorAlign::Right(_) => (win_w as f32 - margin, margin),
        AnchorAlign::ScreenCentered => (win_w as f32 / 2.0, total_h / 2.0),
    };
    (x, ax, ay)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_prg4_sa3_09_anchor_align_dpi_and_edge_clamping() {
        // Canonical CalFly 306 DIP centered under clock [650..790] on 1440 DIP @ 100% DPI.
        let anchor = AnchorAlign::center_of(650, 790);
        assert_eq!(anchor, AnchorAlign::Center(720));
        let (x, ax, ay) = resolve_flyout_anchor(anchor, 306, 402.0, 1440, 1.0);
        assert_eq!(x, 567);
        assert_eq!((ax, ay), (153.0, 13.0));

        // Check scaling across 100% / 125% / 150% / 200% DPI.
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            let sw = (1440.0 * scale).round() as i32;
            let win_w = (306.0 * scale).ceil() as i32;
            let total_h = (402.0 * scale).ceil();
            let l = (650.0 * scale).round() as i32;
            let r = (790.0 * scale).round() as i32;
            let (cx, cax, cay) = resolve_flyout_anchor(AnchorAlign::center_of(l, r), win_w, total_h, sw, scale);
            assert_eq!(cx, (l + r) / 2 - win_w / 2);
            assert!((cax - win_w as f32 / 2.0).abs() < 0.01);
            assert!((cay - 13.0 * scale).abs() < 0.01);

            // Left clamp
            let (lx, lax, lay) = resolve_flyout_anchor(AnchorAlign::Left(0), win_w, total_h, sw, scale);
            assert_eq!(lx, (8.0 * scale) as i32);
            assert!((lax - 13.0 * scale).abs() < 0.01);
            assert!((lay - 13.0 * scale).abs() < 0.01);

            // Right clamp (PowerFly 216 DIP anchored at far right 1429 DIP)
            let pw = (216.0 * scale).ceil() as i32;
            let pr = (1429.0 * scale).round() as i32;
            let (rx, rax, ray) = resolve_flyout_anchor(AnchorAlign::Right(pr), pw, 180.0 * scale, sw, scale);
            assert!(rx <= sw - pw - (4.0 * scale) as i32);
            assert!((rax - (pw as f32 - 13.0 * scale)).abs() < 0.01);
            assert!((ray - 13.0 * scale).abs() < 0.01);

            // ScreenCentered
            let (sx, sax, say) = resolve_flyout_anchor(AnchorAlign::ScreenCentered, win_w, total_h, sw, scale);
            assert_eq!(sx, (sw - win_w) / 2);
            assert!((sax - win_w as f32 / 2.0).abs() < 0.01);
            assert!((say - total_h / 2.0).abs() < 0.01);
        }

        // Overflow safety for center_of.
        assert_eq!(AnchorAlign::center_of(i32::MAX - 2, i32::MAX), AnchorAlign::Center(i32::MAX - 1));
    }
}
