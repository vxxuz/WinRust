//! Pure-Rust geometry and strip-mesh math for the Genie minimize/restore warp.
//!
//! Kept free of `windows::*` imports so `cargo test --lib` can verify all
//! upward/downward invariants directly on Linux hosts as well as Windows.

/// Number of vertical strips in the Genie mesh (`ROWS + 1 = 129` row edges,
/// `(ROWS + 1) * 2 = 258` GPU vertices).
pub const ROWS: usize = 128;

/// Axis-aligned rectangle in physical screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct R {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl R {
    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub fn grow(&self, m: f64) -> R {
        R {
            x: self.x - m,
            y: self.y - m,
            w: self.w + 2.0 * m,
            h: self.h + 2.0 * m,
        }
    }

    pub fn union(&self, o: &R) -> R {
        let (l, t) = (self.x.min(o.x), self.y.min(o.y));
        R {
            x: l,
            y: t,
            w: self.right().max(o.right()) - l,
            h: self.bottom().max(o.bottom()) - t,
        }
    }
}

/// Vertical suction direction for the Genie warp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenieDir {
    /// Legacy direction: pull downward into a bottom dock icon.
    Down,
    /// Upward direction: pull upward into a top-bar running-app slot or
    /// secondary monitor top edge.
    Up,
}

/// Cubic Hermite smoothstep (C1), clamped to `[0.0, 1.0]`.
pub fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Quintic Perlin smootherstep (C2), clamped to `[0.0, 1.0]`.
pub fn smoother(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

/// Computes `(left, right, y)` for each of the `ROWS + 1` horizontal mesh edges
/// in physical screen pixels.
///
/// `p = 0.0` is the unwarped window; `p = 1.0` collapses every row into `icon`.
/// Row `y` coordinates are guaranteed monotonically non-decreasing (preserving
/// `v = 0` top to `v = 1` bottom for both CPU rasterizer and GPU HLSL shader).
pub fn shape_with_dir(win: R, icon: R, p: f64, dir: GenieDir) -> Vec<(f64, f64, f64)> {
    let squeeze = smooth(p / 0.45);
    let slide = smoother((p - 0.22) / 0.78);
    let (travel, funnel) = match dir {
        GenieDir::Down => (icon.bottom() - win.y, (icon.y - win.y).max(1.0)),
        GenieDir::Up => ((win.bottom() - icon.y).max(0.0), (win.bottom() - icon.bottom()).max(1.0)),
    };
    (0..=ROWS)
        .map(|i| {
            let v = i as f64 / ROWS as f64;
            let (y, f) = match dir {
                GenieDir::Down => {
                    let y = (win.y + win.h * v + travel * slide).min(icon.bottom());
                    (y, smooth((y - win.y) / funnel))
                }
                GenieDir::Up => {
                    let y = (win.y + win.h * v - travel * slide).max(icon.y);
                    (y, smooth((win.bottom() - y) / funnel))
                }
            };
            let l = win.x + (icon.x - win.x) * f * squeeze;
            let r = win.right() + (icon.right() - win.right()) * f * squeeze;
            (l, r, y)
        })
        .collect()
}

/// Win32 `WPF_RESTORETOMAXIMIZED` (`0x0002`) flag inside `WINDOWPLACEMENT.flags`.
pub const WPF_RESTORETOMAXIMIZED_FLAG: u32 = 0x0002;

/// Returns `true` when a minimized window was maximized before minimizing and must be restored
/// with `SW_SHOWMAXIMIZED` (idempotent) instead of `SW_RESTORE`.
pub const fn should_restore_maximized(placement_flags: u32) -> bool {
    (placement_flags & WPF_RESTORETOMAXIMIZED_FLAG) != 0
}

/// Deduplicates a `minimized` restore list (back-to-front order) and reports whether `front`
/// is already covered so callers never queue a second async `SW_RESTORE` that un-maximizes it.
pub fn dedup_restore_order(minimized: &[isize], front: isize) -> (Vec<isize>, bool) {
    let mut out = Vec::with_capacity(minimized.len());
    let mut front_included = false;
    for &h in minimized.iter().rev() {
        if h == 0 || out.contains(&h) {
            continue;
        }
        if h == front {
            front_included = true;
        }
        out.push(h);
    }
    (out, front_included)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANON_WIN: R = R { x: 560.0, y: 220.0, w: 800.0, h: 600.0 };
    const CANON_ICON: R = R { x: 46.0, y: 0.0, w: 28.0, h: 30.0 };

    fn assert_finite_and_monotonic(rows: &[(f64, f64, f64)], min_y: f64) {
        assert_eq!(rows.len(), ROWS + 1);
        for (i, &(l, r, y)) in rows.iter().enumerate() {
            assert!(l.is_finite() && r.is_finite() && y.is_finite(), "non-finite at row {i}: ({l}, {r}, {y})");
            assert!(y >= min_y - 1e-12, "row {i} y={y} < min_y={min_y}");
            if i > 0 {
                assert!(y >= rows[i - 1].2 - 1e-12, "non-monotonic at row {i}: {} < {}", y, rows[i - 1].2);
            }
        }
    }

    #[test]
    fn upward_identity_at_p0() {
        let rows = shape_with_dir(CANON_WIN, CANON_ICON, 0.0, GenieDir::Up);
        assert_eq!(rows.len(), ROWS + 1);
        for (i, &(l, r, y)) in rows.iter().enumerate() {
            let expected_y = CANON_WIN.y + CANON_WIN.h * (i as f64 / ROWS as f64);
            assert!((l - CANON_WIN.x).abs() <= 1e-9);
            assert!((r - CANON_WIN.right()).abs() <= 1e-9);
            assert!((y - expected_y).abs() <= 1e-9);
        }
    }

    #[test]
    fn upward_collapses_at_p1() {
        let rows = shape_with_dir(CANON_WIN, CANON_ICON, 1.0, GenieDir::Up);
        assert_eq!(rows.len(), ROWS + 1);
        for &(l, r, y) in &rows {
            assert!((l - CANON_ICON.x).abs() <= 1e-9);
            assert!((r - CANON_ICON.right()).abs() <= 1e-9);
            assert!((y - CANON_ICON.y).abs() <= 1e-9);
        }
    }

    #[test]
    fn upward_monotonic_and_finite_all_p() {
        for step in 0..=1000 {
            let p = step as f64 / 1000.0;
            let rows = shape_with_dir(CANON_WIN, CANON_ICON, p, GenieDir::Up);
            assert_finite_and_monotonic(&rows, CANON_ICON.y);
        }
        // Keyframe checks matching DSG4-M04 (win 560,220,800,600 -> icon 46,0,28,30)
        let kf35 = shape_with_dir(CANON_WIN, CANON_ICON, 0.35, GenieDir::Up);
        assert!((kf35[0].0 - 159.2).abs() < 0.2);
        assert!((kf35[0].1 - 357.1).abs() < 0.2);
        assert!((kf35[0].2 - 190.9).abs() < 0.2);
        assert!((kf35[ROWS].2 - 790.9).abs() < 0.2);

        let kf70 = shape_with_dir(CANON_WIN, CANON_ICON, 0.70, GenieDir::Up);
        assert!((kf70[0].2 - 0.0).abs() <= 1e-9);
        assert!((kf70[ROWS / 2].2 - 0.0).abs() <= 1e-9);
        assert!((kf70[ROWS].0 - 134.7).abs() < 0.2);
        assert!((kf70[ROWS].1 - 296.0).abs() < 0.2);
        assert!((kf70[ROWS].2 - 238.8).abs() < 0.2);

        let collapsed_70 = kf70.iter().filter(|r| (r.2 - 0.0).abs() <= 1e-9).count();
        assert_eq!(collapsed_70, 78);

        // Tail (i = 128) crosses y = 30.0 near p = 0.8686
        let tail_cross = shape_with_dir(CANON_WIN, CANON_ICON, 0.8686, GenieDir::Up)[ROWS].2;
        assert!((tail_cross - 30.0).abs() < 0.5, "tail_cross={tail_cross}");
    }

    #[test]
    fn upward_overlap_margin_and_degenerate() {
        let cases = [
            // Maximized directly under top bar
            R { x: 0.0, y: 30.0, w: 1920.0, h: 1050.0 },
            // GPU shadow margin (w.grow(34.0)) extending slightly above y = 0
            R { x: 66.0, y: -4.0, w: 868.0, h: 668.0 },
            // Overlapping top bar
            R { x: 100.0, y: 10.0, w: 800.0, h: 600.0 },
            // Degenerate: win.bottom() == icon.bottom()
            R { x: 100.0, y: -50.0, w: 200.0, h: 80.0 },
            // Degenerate: win.bottom() < icon.bottom()
            R { x: 100.0, y: -50.0, w: 200.0, h: 60.0 },
            // Degenerate: win completely above icon
            R { x: 100.0, y: -500.0, w: 800.0, h: 400.0 },
            // Zero-height window
            R { x: 200.0, y: 400.0, w: 300.0, h: 0.0 },
        ];
        for win in cases {
            for &p in &[0.0, 0.1, 0.35, 0.5, 0.75, 1.0] {
                let rows = shape_with_dir(win, CANON_ICON, p, GenieDir::Up);
                assert_finite_and_monotonic(&rows, CANON_ICON.y);
            }
            let end = shape_with_dir(win, CANON_ICON, 1.0, GenieDir::Up);
            assert!(end.iter().all(|r| (r.2 - CANON_ICON.y).abs() <= 1e-9));
        }
    }

    #[test]
    fn upward_secondary_negative_mixed_dpi_and_downward_legacy() {
        // Secondary monitor (-1920, -1080, 1920x1080) @ 1.5x
        let sec_win = R { x: -1700.0, y: -900.0, w: 1200.0, h: 750.0 };
        let sec_icon = R { x: -1121.0, y: -1080.0, w: 42.0, h: 45.0 };
        let start = shape_with_dir(sec_win, sec_icon, 0.0, GenieDir::Up);
        assert!((start[0].2 - -900.0).abs() <= 1e-9);
        assert!((start[ROWS].2 - -150.0).abs() <= 1e-9);
        for step in 0..=100 {
            let rows = shape_with_dir(sec_win, sec_icon, step as f64 / 100.0, GenieDir::Up);
            assert_finite_and_monotonic(&rows, sec_icon.y);
        }
        let end = shape_with_dir(sec_win, sec_icon, 1.0, GenieDir::Up);
        for &(l, r, y) in &end {
            assert!((l - -1121.0).abs() <= 1e-9);
            assert!((r - -1079.0).abs() <= 1e-9);
            assert!((y - -1080.0).abs() <= 1e-9);
        }

        // Downward legacy formula exact parity
        let dock_icon = R { x: 934.0, y: 1016.0, w: 52.0, h: 52.0 };
        for &p in &[0.0, 0.22, 0.35, 0.6, 0.9, 1.0] {
            let rows = shape_with_dir(CANON_WIN, dock_icon, p, GenieDir::Down);
            let squeeze = smooth(p / 0.45);
            let slide = smoother((p - 0.22) / 0.78);
            let travel = dock_icon.bottom() - CANON_WIN.y;
            let funnel = (dock_icon.y - CANON_WIN.y).max(1.0);
            for (i, &(l, r, y)) in rows.iter().enumerate() {
                let v = i as f64 / ROWS as f64;
                let ey = (CANON_WIN.y + CANON_WIN.h * v + travel * slide).min(dock_icon.bottom());
                let ef = smooth((ey - CANON_WIN.y) / funnel);
                let el = CANON_WIN.x + (dock_icon.x - CANON_WIN.x) * ef * squeeze;
                let er = CANON_WIN.right() + (dock_icon.right() - CANON_WIN.right()) * ef * squeeze;
                assert!((l - el).abs() <= 1e-12);
                assert!((r - er).abs() <= 1e-12);
                assert!((y - ey).abs() <= 1e-12);
            }
        }
    }

    #[test]
    fn maximized_restore_uses_maximized_flag_and_dedups_front() {
        assert!(should_restore_maximized(WPF_RESTORETOMAXIMIZED_FLAG));
        assert!(should_restore_maximized(0x0001 | WPF_RESTORETOMAXIMIZED_FLAG));
        assert!(!should_restore_maximized(0));
        assert!(!should_restore_maximized(0x0001));

        let (order, front_in) = dedup_restore_order(&[101, 202, 101, 0], 101);
        assert_eq!(order, vec![101, 202]);
        assert!(front_in);

        let (order2, front_in2) = dedup_restore_order(&[202], 101);
        assert_eq!(order2, vec![202]);
        assert!(!front_in2);
    }
}
