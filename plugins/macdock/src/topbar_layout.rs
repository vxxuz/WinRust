//! Pure-Rust 3-zone top-bar layout solver and Genie anchor lookup.
//!
//! Uses `isize` window handles (no `windows::*` dependency) so layout math,
//! `+N` overflow placement, and narrow-screen clock clamping are unit-tested
//! directly on Linux via `cargo test --lib`.

/// Top-bar height in DIP (matches `visual_tokens::MENUBAR_HEIGHT_DIP`).
pub const H: f64 = 30.0;
/// Outer horizontal margin in DIP (`visual_tokens::MENUBAR_SIDE_MARGIN_DIP`).
pub const SIDE: f64 = 10.0;
/// Half-gap between adjacent right-zone slots in DIP (`visual_tokens::MENUBAR_GAP_DIP`).
pub const GAP: f64 = 1.0;
/// Minimum horizontal clearance between the left/center and center/right zones in DIP.
pub const ZONE_GAP: f64 = 12.0;
/// Running-app icon width and height in DIP.
pub const APP_ICON: f64 = 18.0;
/// Running-app clickable slot width in DIP.
pub const APP_SLOT_W: f64 = 28.0;
/// Horizontal gap between consecutive running-app slots (and `+N` chip) in DIP.
pub const APP_GAP: f64 = 2.0;
/// Minimum width of the `+N` overflow chip in DIP.
pub const OVERFLOW_MIN_W: f64 = 30.0;
/// Canonical right-zone slot widths (`min3`: `Chevron -> Cc -> Power`).
pub const CHEVRON_SLOT_W: f64 = 29.0;
pub const CC_SLOT_W: f64 = 35.0;
pub const POWER_SLOT_W: f64 = 32.0;
/// Liquid Glass capsule geometry tokens (`v3.1.0`, `M-D1`, `M-D2`, `CEO-DIR-2026-12-17-TRANSPARENT`).
pub const CAPSULE_Y: f64 = 1.0;
pub const CAPSULE_H: f64 = 28.0;
pub const CAPSULE_R: f64 = 8.0;
pub const CAPSULE_PAD_X: f64 = 4.0;
/// Guaranteed horizontal clearance between either capsule edge and the Dynamic Island notch shoulder.
pub const CAPSULE_MIN_NOTCH_CLEARANCE: f64 = ZONE_GAP - CAPSULE_PAD_X;

/// How running windows are projected onto top-bar left-zone slots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TopBarGroupingMode {
    /// Default (`ADR-04`): one slot icon per running top-level `HWND`.
    #[default]
    PerWindow,
    /// One slot icon per application group key.
    Grouped,
}

/// Target slot rectangle in primary-monitor-local DIP, flush with `y = 0.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TopBarAnchor {
    /// `(x, y, w, h)` in DIP (`y = 0.0`, `h = 30.0`).
    pub rect_dip: (f64, f64, f64, f64),
    /// `true` when the target window currently lives inside the `+N` overflow chip.
    pub overflowed: bool,
}

/// Logical item kind placed by [`compute_topbar_layout`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopBarLayoutItem {
    Running(usize),
    Overflow(usize),
    /// Center zone slot (hosts `MenuBar`'s `Item::Island` collapsed notch with
    /// `clock_w = notch_outer_w` in `172.0..=200.0 DIP`; variant name retained
    /// for pure-Rust test and `parity_capture` compatibility).
    Clock,
    Right(usize),
}

/// Positioned top-bar slot in primary-monitor-local DIP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TopBarSlot {
    pub item: TopBarLayoutItem,
    pub x: f64,
    pub w: f64,
}

/// Output of [`compute_topbar_layout`].
#[derive(Clone, Debug, PartialEq)]
pub struct TopBarLayout {
    pub slots: Vec<TopBarSlot>,
    pub visible_apps: usize,
    pub overflow_count: usize,
    pub clock_x: f64,
    pub left_max_x: f64,
    pub right_min_x: f64,
}

/// Width of `n` consecutive running-app slots in DIP (without outer margins).
pub fn strip_width(n: usize) -> f64 {
    if n == 0 {
        0.0
    } else {
        n as f64 * APP_SLOT_W + (n - 1) as f64 * APP_GAP
    }
}

/// Solves deterministic 3-zone top-bar geometry:
/// - Right zone: `right_widths` ordered left-to-right (e.g. `[29.0, 35.0, 32.0]`),
///   anchored so the rightmost slot ends at `screen_w - SIDE - GAP`.
/// - Center zone: `Clock` (Dynamic Island collapsed notch `Item::Island`,
///   `clock_w = notch_outer_w` including both `12.0 DIP` shoulders) centered on `screen_w`,
///   clamped left of `right_min_x - ZONE_GAP` and at least `SIDE`.
/// - Left zone: up to `app_count` running-app slots starting at `SIDE`, with a trailing
///   `+N` overflow chip when `strip_width(app_count) > left_max_x - SIDE` (omitted only
///   when even the chip itself would collide with the clock).
pub fn compute_topbar_layout<F>(
    screen_w: f64,
    clock_w: f64,
    right_widths: &[f64],
    app_count: usize,
    mut overflow_w_fn: F,
) -> TopBarLayout
where
    F: FnMut(usize) -> f64,
{
    let right_w: f64 = right_widths.iter().map(|w| w + 2.0 * GAP).sum();
    let right_min_x = if right_widths.is_empty() {
        screen_w - SIDE
    } else {
        screen_w - SIDE - right_w + GAP
    };

    let ideal_cx = (screen_w - clock_w) / 2.0;
    let clock_x = ideal_cx.min(right_min_x - ZONE_GAP - clock_w).max(SIDE);
    let left_max_x = (clock_x - ZONE_GAP).max(SIDE);
    let avail = (left_max_x - SIDE).max(0.0);

    let mut slots = Vec::with_capacity(app_count + 1 + right_widths.len());
    let (visible_apps, overflow_count, overflow_slot_w) = if app_count == 0 {
        (0, 0, None)
    } else if strip_width(app_count) <= avail + 1e-9 {
        (app_count, 0, None)
    } else {
        let mut chosen = (0, app_count, None);
        for vis in (0..app_count).rev() {
            let ov = app_count - vis;
            let ov_w = overflow_w_fn(ov).max(OVERFLOW_MIN_W);
            let need = strip_width(vis) + if vis > 0 { APP_GAP } else { 0.0 } + ov_w;
            if need <= avail + 1e-9 {
                chosen = (vis, ov, Some(ov_w));
                break;
            }
        }
        chosen
    };

    for i in 0..visible_apps {
        let x = SIDE + i as f64 * (APP_SLOT_W + APP_GAP);
        slots.push(TopBarSlot {
            item: TopBarLayoutItem::Running(i),
            x,
            w: APP_SLOT_W,
        });
    }
    if let Some(ov_w) = overflow_slot_w {
        let x = SIDE + strip_width(visible_apps) + if visible_apps > 0 { APP_GAP } else { 0.0 };
        slots.push(TopBarSlot {
            item: TopBarLayoutItem::Overflow(overflow_count),
            x,
            w: ov_w,
        });
    }

    slots.push(TopBarSlot {
        item: TopBarLayoutItem::Clock,
        x: clock_x,
        w: clock_w,
    });

    let mut rx = screen_w - SIDE;
    let mut right_slots = Vec::with_capacity(right_widths.len());
    for (idx, &w) in right_widths.iter().enumerate().rev() {
        rx -= w + GAP;
        right_slots.push(TopBarSlot {
            item: TopBarLayoutItem::Right(idx),
            x: rx,
            w,
        });
        rx -= GAP;
    }
    right_slots.reverse();
    slots.extend(right_slots);

    TopBarLayout {
        slots,
        visible_apps,
        overflow_count,
        clock_x,
        left_max_x,
        right_min_x,
    }
}

/// Resolves the top-bar anchor rectangle for `target` within `hwnds` (ordered
/// identically to the running-app snapshot consumed by [`compute_topbar_layout`]).
pub fn find_anchor_for_hwnd(layout: &TopBarLayout, hwnds: &[isize], target: isize) -> Option<TopBarAnchor> {
    let pos = hwnds.iter().position(|&h| h == target)?;
    if pos < layout.visible_apps {
        let slot = layout.slots.iter().find(|s| s.item == TopBarLayoutItem::Running(pos))?;
        Some(TopBarAnchor {
            rect_dip: (slot.x, 0.0, slot.w, H),
            overflowed: false,
        })
    } else {
        let slot = layout.slots.iter().find(|s| matches!(s.item, TopBarLayoutItem::Overflow(_)))?;
        Some(TopBarAnchor {
            rect_dip: (slot.x, 0.0, slot.w, H),
            overflowed: true,
        })
    }
}

/// Fallback anchor rectangle on the primary top bar when a newly created window
/// minimizes before the next snapshot refresh adds its slot.
pub fn running_strip_fallback_dip(layout: &TopBarLayout) -> (f64, f64, f64, f64) {
    if let Some(ov) = layout.slots.iter().find(|s| matches!(s.item, TopBarLayoutItem::Overflow(_))) {
        return (ov.x, 0.0, ov.w, H);
    }
    if let Some(last) = layout.slots.iter().rev().find(|s| matches!(s.item, TopBarLayoutItem::Running(_))) {
        let next_x = last.x + last.w + APP_GAP;
        if next_x + APP_SLOT_W <= layout.left_max_x + 1e-9 {
            return (next_x, 0.0, APP_SLOT_W, H);
        }
        return (last.x, 0.0, last.w, H);
    }
    (SIDE, 0.0, APP_SLOT_W, H)
}

/// Computes the left-zone Liquid Glass capsule rectangle `(x, y, w, h)` in DIP (`M-D2`).
/// Returns `None` when no running-app or `+N` overflow slot is present (`running_count == 0`).
pub fn left_capsule_rect_dip(layout: &TopBarLayout) -> Option<(f64, f64, f64, f64)> {
    let mut min_x = f64::INFINITY;
    let mut max_end = f64::NEG_INFINITY;
    for s in &layout.slots {
        if matches!(s.item, TopBarLayoutItem::Running(_) | TopBarLayoutItem::Overflow(_)) {
            min_x = min_x.min(s.x);
            max_end = max_end.max(s.x + s.w);
        }
    }
    if !min_x.is_finite() || max_end <= min_x {
        return None;
    }
    let x0 = (min_x - CAPSULE_PAD_X).max(0.0);
    let x1 = max_end + CAPSULE_PAD_X;
    Some((x0, CAPSULE_Y, x1 - x0, CAPSULE_H))
}

/// Computes the right-zone Liquid Glass capsule rectangle `(x, y, w, h)` in DIP (`M-D1`).
/// At `1440` DIP with `min3`, evaluates to exact `(1325.0, 1.0, 108.0, 28.0)`.
pub fn right_capsule_rect_dip(layout: &TopBarLayout) -> Option<(f64, f64, f64, f64)> {
    let mut min_x = f64::INFINITY;
    let mut max_end = f64::NEG_INFINITY;
    for s in &layout.slots {
        if matches!(s.item, TopBarLayoutItem::Right(_)) {
            min_x = min_x.min(s.x);
            max_end = max_end.max(s.x + s.w);
        }
    }
    if !min_x.is_finite() || max_end <= min_x {
        return None;
    }
    let x0 = (min_x - CAPSULE_PAD_X).max(0.0);
    let x1 = max_end + CAPSULE_PAD_X;
    Some((x0, CAPSULE_Y, x1 - x0, CAPSULE_H))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN3: [f64; 3] = [CHEVRON_SLOT_W, CC_SLOT_W, POWER_SLOT_W];

    fn assert_no_overlap(layout: &TopBarLayout) {
        let mut ordered = layout.slots.clone();
        ordered.sort_by(|a, b| a.x.total_cmp(&b.x));
        for pair in ordered.windows(2) {
            assert!(
                pair[0].x + pair[0].w <= pair[1].x + 1e-9,
                "overlap between {:?} and {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn topbar_3zone_8_breakpoints() {
        // (sw, clock_x, left_max, right_min, max_no_ov, vis_at_20, ov_at_20, gap_at_20)
        let table = [
            (1920.0, 890.0, 878.0, 1809.0, 29, 20, 0, 282.0),
            (1440.0, 650.0, 638.0, 1329.0, 21, 20, 0, 42.0),
            (1366.0, 613.0, 601.0, 1255.0, 19, 18, 2, 33.0),
            (1280.0, 570.0, 558.0, 1169.0, 18, 17, 3, 20.0),
            (1024.0, 442.0, 430.0, 913.0, 14, 13, 7, 12.0),
            (910.0, 385.0, 373.0, 799.0, 12, 11, 9, 15.0),
            (800.0, 330.0, 318.0, 689.0, 10, 9, 11, 20.0),
            (640.0, 250.0, 238.0, 529.0, 7, 6, 14, 30.0),
        ];
        for (sw, exp_cx, exp_lmax, exp_rmin, exp_max_no_ov, exp_vis, exp_ov, exp_gap) in table {
            let l_max = compute_topbar_layout(sw, 140.0, &MIN3, exp_max_no_ov, |_| OVERFLOW_MIN_W);
            assert_eq!(l_max.overflow_count, 0, "sw={sw} max_no_ov={exp_max_no_ov}");
            let l_over = compute_topbar_layout(sw, 140.0, &MIN3, exp_max_no_ov + 1, |_| OVERFLOW_MIN_W);
            assert!(l_over.overflow_count > 0, "sw={sw} should overflow at {}", exp_max_no_ov + 1);

            let l20 = compute_topbar_layout(sw, 140.0, &MIN3, 20, |_| OVERFLOW_MIN_W);
            assert!((l20.clock_x - exp_cx).abs() <= 1e-9, "sw={sw} clock_x={}", l20.clock_x);
            assert!((l20.left_max_x - exp_lmax).abs() <= 1e-9, "sw={sw} left_max={}", l20.left_max_x);
            assert!((l20.right_min_x - exp_rmin).abs() <= 1e-9, "sw={sw} right_min={}", l20.right_min_x);
            assert_eq!(l20.visible_apps, exp_vis, "sw={sw} vis");
            assert_eq!(l20.overflow_count, exp_ov, "sw={sw} ov");
            let left_end = l20
                .slots
                .iter()
                .filter(|s| matches!(s.item, TopBarLayoutItem::Running(_) | TopBarLayoutItem::Overflow(_)))
                .map(|s| s.x + s.w)
                .fold(SIDE, f64::max);
            let gap = l20.clock_x - left_end;
            assert!((gap - exp_gap).abs() <= 1e-9, "sw={sw} gap={gap} != {exp_gap}");
            assert!(gap >= ZONE_GAP - 1e-9);
            assert_no_overlap(&l20);
        }

        // Exact 1440 DIP right-zone coordinates (DSG4-M01)
        let l1440 = compute_topbar_layout(1440.0, 140.0, &MIN3, 6, |_| OVERFLOW_MIN_W);
        let right: Vec<_> = l1440
            .slots
            .iter()
            .filter(|s| matches!(s.item, TopBarLayoutItem::Right(_)))
            .collect();
        assert_eq!(right.len(), 3);
        assert_eq!((right[0].x, right[0].w), (1329.0, 29.0));
        assert_eq!((right[1].x, right[1].w), (1360.0, 35.0));
        assert_eq!((right[2].x, right[2].w), (1397.0, 32.0));
    }

    #[test]
    fn topbar_extreme_narrow_clamping() {
        // Full 5-item right zone at 640 DIP with 170 DIP clock (ZH 12h): clock shifts left to 192.0
        let full = [67.0, 84.0, 29.0, 35.0, 32.0];
        let l_full = compute_topbar_layout(640.0, 170.0, &full, 20, |_| OVERFLOW_MIN_W);
        assert!((l_full.right_min_x - 374.0).abs() <= 1e-9);
        assert!((l_full.clock_x - 192.0).abs() <= 1e-9);
        assert!((l_full.left_max_x - 180.0).abs() <= 1e-9);
        assert_eq!((l_full.visible_apps, l_full.overflow_count), (4, 16));
        assert_no_overlap(&l_full);

        // Extreme narrow where avail < overflow_w: overflow chip is omitted, never collides with clock
        let l_tiny = compute_topbar_layout(300.0, 140.0, &MIN3, 5, |_| 34.0);
        assert_eq!(l_tiny.visible_apps, 0);
        assert_eq!(l_tiny.overflow_count, 5);
        assert!(!l_tiny.slots.iter().any(|s| matches!(s.item, TopBarLayoutItem::Overflow(_))));
        assert!(l_tiny.clock_x + 140.0 <= l_tiny.right_min_x - ZONE_GAP + 1e-9);
        assert_no_overlap(&l_tiny);
    }

    #[test]
    fn icon_rect_for_visible_overflow_and_missing() {
        let hwnds: Vec<isize> = (100..120).collect();
        let layout = compute_topbar_layout(1366.0, 140.0, &MIN3, hwnds.len(), |n| {
            if n >= 10 { 34.0 } else { 30.0 }
        });
        // 18 visible, 2 overflowed
        let first = find_anchor_for_hwnd(&layout, &hwnds, 100).unwrap();
        assert_eq!(first, TopBarAnchor { rect_dip: (10.0, 0.0, 28.0, 30.0), overflowed: false });

        let second = find_anchor_for_hwnd(&layout, &hwnds, 101).unwrap();
        assert_eq!(second, TopBarAnchor { rect_dip: (40.0, 0.0, 28.0, 30.0), overflowed: false });

        let ov = find_anchor_for_hwnd(&layout, &hwnds, 118).unwrap();
        assert!(ov.overflowed);
        assert_eq!(ov.rect_dip, (10.0 + strip_width(18) + APP_GAP, 0.0, 30.0, 30.0));

        assert_eq!(find_anchor_for_hwnd(&layout, &hwnds, 999), None);

        // Fallback when strip has room returns next slot; when empty returns SIDE
        let empty = compute_topbar_layout(1440.0, 140.0, &MIN3, 0, |_| OVERFLOW_MIN_W);
        assert_eq!(running_strip_fallback_dip(&empty), (10.0, 0.0, 28.0, 30.0));
        let partial = compute_topbar_layout(1440.0, 140.0, &MIN3, 2, |_| OVERFLOW_MIN_W);
        assert_eq!(running_strip_fallback_dip(&partial), (70.0, 0.0, 28.0, 30.0));
    }

    #[test]
    fn t_prg4_sa2_11_island_notch_10_breakpoints_and_widths() {
        // 8 MIN3 breakpoints at nominal 184.0 DIP + 172.0 (min) & 200.0 (max)
        // matching `dsg4_sa1-topbar-notch-motion-spec.md` §1.4 & `rnd4_sa2` §4.2.
        let nom_table = [
            // (sw, clock_x, left_max, right_min, right_gap, max_no_ov, vis, ov, left_gap)
            (1920.0, 868.0, 856.0, 1809.0, 757.0, 28, 20, 0, 260.0),
            (1440.0, 628.0, 616.0, 1329.0, 517.0, 20, 20, 0, 20.0),
            (1366.0, 591.0, 579.0, 1255.0, 480.0, 19, 17, 3, 41.0),
            (1280.0, 548.0, 536.0, 1169.0, 437.0, 17, 16, 4, 28.0),
            (1024.0, 420.0, 408.0, 913.0, 309.0, 13, 12, 8, 20.0),
            (910.0, 363.0, 351.0, 799.0, 252.0, 11, 10, 10, 23.0),
            (800.0, 308.0, 296.0, 689.0, 197.0, 9, 8, 12, 28.0),
            (640.0, 228.0, 216.0, 529.0, 117.0, 6, 5, 15, 38.0),
        ];
        for (sw, exp_cx, exp_lmax, exp_rmin, exp_rgap, exp_max, exp_vis, exp_ov, exp_lgap) in
            nom_table
        {
            let l_max = compute_topbar_layout(sw, 184.0, &MIN3, exp_max, |_| OVERFLOW_MIN_W);
            assert_eq!(l_max.overflow_count, 0, "sw={sw} max_no_ov={exp_max}");
            let l_over = compute_topbar_layout(sw, 184.0, &MIN3, exp_max + 1, |_| OVERFLOW_MIN_W);
            assert!(l_over.overflow_count > 0, "sw={sw} should overflow");

            let l20 = compute_topbar_layout(sw, 184.0, &MIN3, 20, |_| OVERFLOW_MIN_W);
            assert!((l20.clock_x - exp_cx).abs() <= 1e-9, "sw={sw} cx={}", l20.clock_x);
            assert!((l20.left_max_x - exp_lmax).abs() <= 1e-9, "sw={sw} lmax");
            assert!((l20.right_min_x - exp_rmin).abs() <= 1e-9, "sw={sw} rmin");
            assert!(((l20.right_min_x - (l20.clock_x + 184.0)) - exp_rgap).abs() <= 1e-9);
            assert_eq!((l20.visible_apps, l20.overflow_count), (exp_vis, exp_ov), "sw={sw}");
            let left_end = l20
                .slots
                .iter()
                .filter(|s| matches!(s.item, TopBarLayoutItem::Running(_) | TopBarLayoutItem::Overflow(_)))
                .map(|s| s.x + s.w)
                .fold(SIDE, f64::max);
            assert!(((l20.clock_x - left_end) - exp_lgap).abs() <= 1e-9, "sw={sw} lgap");
            assert_no_overlap(&l20);

            // Sweep min (172.0), nominal (184.0), and max (200.0) DIP widths.
            for nw in [172.0, 184.0, 200.0] {
                let lw = compute_topbar_layout(sw, nw, &MIN3, 20, |_| OVERFLOW_MIN_W);
                let lend = lw
                    .slots
                    .iter()
                    .filter(|s| matches!(s.item, TopBarLayoutItem::Running(_) | TopBarLayoutItem::Overflow(_)))
                    .map(|s| s.x + s.w)
                    .fold(SIDE, f64::max);
                assert!(lw.clock_x - lend >= ZONE_GAP - 1e-9, "sw={sw} nw={nw} lgap");
                assert!(lw.right_min_x - (lw.clock_x + nw) >= ZONE_GAP - 1e-9, "sw={sw} nw={nw} rgap");
                assert_no_overlap(&lw);
            }
        }

        // Exact 1440 DIP right-zone slots remain untouched (1329 / 1360 / 1397).
        let l1440 = compute_topbar_layout(1440.0, 184.0, &MIN3, 6, |_| OVERFLOW_MIN_W);
        let right: Vec<_> = l1440
            .slots
            .iter()
            .filter(|s| matches!(s.item, TopBarLayoutItem::Right(_)))
            .collect();
        assert_eq!((right[0].x, right[0].w), (1329.0, 29.0));
        assert_eq!((right[1].x, right[1].w), (1360.0, 35.0));
        assert_eq!((right[2].x, right[2].w), (1397.0, 32.0));

        // Rows 9 & 10: narrow 640 DIP with 5-item right zone [67, 84, 29, 35, 32].
        let full = [67.0, 84.0, 29.0, 35.0, 32.0];
        for (nw, exp_cx, exp_lmax, exp_vis, exp_ov, exp_lgap) in [
            (184.0, 178.0, 166.0, 4, 16, 18.0),
            (200.0, 162.0, 150.0, 3, 17, 32.0),
        ] {
            let l = compute_topbar_layout(640.0, nw, &full, 20, |_| OVERFLOW_MIN_W);
            assert!((l.right_min_x - 374.0).abs() <= 1e-9);
            assert!((l.clock_x - exp_cx).abs() <= 1e-9, "nw={nw} cx={}", l.clock_x);
            assert!((l.left_max_x - exp_lmax).abs() <= 1e-9, "nw={nw} lmax");
            assert!(((l.right_min_x - (l.clock_x + nw)) - ZONE_GAP).abs() <= 1e-9);
            assert_eq!((l.visible_apps, l.overflow_count), (exp_vis, exp_ov), "nw={nw}");
            let lend = l
                .slots
                .iter()
                .filter(|s| matches!(s.item, TopBarLayoutItem::Running(_) | TopBarLayoutItem::Overflow(_)))
                .map(|s| s.x + s.w)
                .fold(SIDE, f64::max);
            assert!(((l.clock_x - lend) - exp_lgap).abs() <= 1e-9, "nw={nw} lgap");
            assert_no_overlap(&l);
        }
    }

    #[test]
    fn capsule_rects_8_breakpoints_zero_notch_collision() {
        // Exact 1440 DIP min3 right capsule parity against design-tokens.json v3.1.0 & M-D1
        let l1440_empty = compute_topbar_layout(1440.0, 184.0, &MIN3, 0, |_| OVERFLOW_MIN_W);
        assert_eq!(left_capsule_rect_dip(&l1440_empty), None, "left capsule omitted when running_count == 0");
        let r1440 = right_capsule_rect_dip(&l1440_empty).expect("right capsule present");
        assert_eq!(r1440, (1325.0, 1.0, 108.0, 28.0));

        let breakpoints = [1920.0, 1440.0, 1366.0, 1280.0, 1024.0, 910.0, 800.0, 640.0];
        for sw in breakpoints {
            for nw in [172.0, 184.0, 200.0] {
                for apps in [0usize, 1, 6, 20] {
                    let layout = compute_topbar_layout(sw, nw, &MIN3, apps, |_| OVERFLOW_MIN_W);
                    let r_cap = right_capsule_rect_dip(&layout).expect("right capsule");
                    assert_eq!((r_cap.1, r_cap.3), (CAPSULE_Y, CAPSULE_H));
                    assert!(
                        r_cap.0 - (layout.clock_x + nw) >= CAPSULE_MIN_NOTCH_CLEARANCE - 1e-9,
                        "sw={sw} nw={nw} right capsule collides with notch"
                    );
                    if apps == 0 {
                        assert_eq!(left_capsule_rect_dip(&layout), None);
                    } else if let Some(l_cap) = left_capsule_rect_dip(&layout) {
                        assert_eq!((l_cap.0, l_cap.1, l_cap.3), (6.0, CAPSULE_Y, CAPSULE_H));
                        assert!(
                            layout.clock_x - (l_cap.0 + l_cap.2) >= CAPSULE_MIN_NOTCH_CLEARANCE - 1e-9,
                            "sw={sw} nw={nw} apps={apps} left capsule collides with notch"
                        );
                    }
                }
            }
        }
    }
}
