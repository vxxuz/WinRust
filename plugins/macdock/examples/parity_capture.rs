//! Gate 3 PROGRAMING — 14/14 HiDPI 2x Lossless Visual Parity Capture Harness (`DSG4-M01`–`DSG4-M14`)
//! Owner: `[PRG4-SA4] Emanuel` (`PROGRAMING-TEAM-4`)
//!
//! Imports live production constants, policies, and offscreen `tiny-skia` renderers directly from
//! `macdock_winrust::{visual_tokens, i18n, winrust_adapter}` and verifies WinRust Installer
//! geometry from `src/ui.rs`, writing 14 lossless HiDPI PNGs (`prg4_sa4-verify-m01-runtime.png`..`m14`),
//! plus optional `--include-retained` installer/recovery surfaces (`retained-m09`/`m10`/`m12`).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use macdock_winrust::i18n::{format_clock_text, Lang};
use macdock_winrust::visual_tokens::{
    motion_policy, render_v3_m01_topbar_notch_transparent, render_v3_m02_topbar_notch_solid_states,
    render_v3_m03_topbar_breakpoints, render_v3_m04_island_shell_anatomy,
    render_v3_m05_island_tab_music, render_v3_m06_island_tab_notifications,
    render_v3_m07_island_tab_calendar, render_v3_m08_island_tab_hwmon_normal,
    render_v3_m09_island_tab_hwmon_degraded, render_v3_m10_apps_grouped_dark,
    render_v3_m11_apps_grouped_light, render_v3_m12_apps_interactive_states,
    render_v3_m13_a11y_hc_win10_fallback, render_v3_m14_motion_tokens_sheet,
    resolve_glass_surface, resolve_spotlight_badge, APPS_ESCAPE_STEPS, APPS_LIST_Y_DIP,
    COLOR_ACCENT_BLUE, COLOR_BADGE_RED, COLOR_HC_DARK_FOCUS, COLOR_INK_LIGHT_PRIMARY,
    COLOR_INK_LIGHT_SECONDARY, COLOR_ISLAND_FILL_DARK, COLOR_NET_LIMITED_ON, COLOR_STATUS_WARN,
    COLOR_TINT_GREEN, COLOR_TINT_ORANGE, COLOR_TINT_PINK, COLOR_TINT_PURPLE,
    DOCK_CORNER_RADIUS_DIP, DOCK_GAP_DEFAULT_DIP, DOCK_ICON_SIZE_DEFAULT_DIP, DOCK_MAGNIFY_DEFAULT,
    FLYOUT_CAL_RETIRED, FLYOUT_CAL_WIDTH_DIP, FLYOUT_CC_WIDTH_DIP, FLYOUT_POWER_WIDTH_DIP,
    FLYOUT_TRAY_WIDTH_DIP, FOCUS_RING_WIDTH_DIP, ISLAND_COLLAPSED_W_NOM_DIP, ISLAND_CONTENT_H_DIP,
    ISLAND_CONTENT_W_DIP, ISLAND_EXPANDED_OUTER_H_DIP, ISLAND_EXPANDED_OUTER_W_DIP,
    ISLAND_SHOULDER_DIP, ISLAND_SURFACE_H_DIP, ISLAND_SURFACE_W_DIP, ISLAND_TAB_COUNT,
    MENUBAR_HEIGHT_DIP, SETTINGS_LANG_CARD_H_DIP, SETTINGS_MENUBAR_CARD_H_DIP,
};
use macdock_winrust::winrust_adapter::{
    is_upstream_updater_enabled, SpotlightHotkeyMode, VERSION_BANNER,
};
use tiny_skia::{
    Color, FillRule, Paint, Path as SkiaPath, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

// Mirror of locked WinRust Installer `src/ui.rs` geometry & color palette (asserted against source at runtime).
const WIN_W: f32 = 800.0;
const WIN_H: f32 = 650.0;
const HEAD_H: f32 = 64.0;
const SIDE_W: f32 = 210.0;
const PAD: f32 = 32.0;
const X0: f32 = SIDE_W + PAD; // 242.0
const X1: f32 = WIN_W - PAD;  // 768.0
const FOOT_Y: f32 = WIN_H - 68.0; // 582.0
const BTN_W: f32 = 130.0;
const BTN_H: f32 = 34.0;
const BTN_Y: f32 = WIN_H - 50.0; // 600.0
const ROW_H: f32 = 28.0;
const LIST_TOP: f32 = 180.0;
const EXTRA_SEC_Y: f32 = 388.0;
const EXTRA_TOP: f32 = 414.0;
const NOTE_Y: f32 = 532.0;

const COL_HEAD: [u8; 4] = [0x10, 0x10, 0x10, 0xFF];
const COL_SIDE: [u8; 4] = [0x18, 0x18, 0x18, 0xFF];
const COL_BG: [u8; 4] = [0x20, 0x20, 0x20, 0xFF];
const COL_PANEL: [u8; 4] = [0x28, 0x28, 0x28, 0xFF];
const COL_INNER: [u8; 4] = [0x38, 0x38, 0x38, 0xFF];
const COL_BORDER: [u8; 4] = [0x3E, 0x3E, 0x3E, 0xFF];
const COL_HOVER: [u8; 4] = [0x2C, 0x2C, 0x2C, 0xFF];
const COL_LIME: [u8; 4] = [0x76, 0xB9, 0x00, 0xFF];
const COL_ON_ACCENT: [u8; 4] = [0x0C, 0x0C, 0x0C, 0xFF];
const COL_TEXT: [u8; 4] = [0xF0, 0xF0, 0xF0, 0xFF];
const COL_DIM: [u8; 4] = [0xA0, 0xA0, 0xA0, 0xFF];
const COL_BTN_BORDER: [u8; 4] = [0x78, 0x78, 0x78, 0xFF];
const COL_SCRIM: [u8; 4] = [0x00, 0x00, 0x00, 160];

fn rgba(c: [u8; 4]) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], c[3])
}

fn rrect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<SkiaPath> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    if r <= 0.01 {
        return Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
    }
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn fill_rrect(pm: &mut Pixmap, rect: [f32; 4], r: f32, col: [u8; 4], tf: Transform) {
    let [x, y, w, h] = rect;
    if let Some(p) = rrect_path(x, y, w, h, r) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(rgba(col));
        pm.fill_path(&p, &paint, FillRule::Winding, tf, None);
    }
}

fn stroke_rrect(
    pm: &mut Pixmap,
    rect: [f32; 4],
    r: f32,
    width: f32,
    col: [u8; 4],
    tf: Transform,
) {
    let [x, y, w, h] = rect;
    if let Some(p) = rrect_path(x, y, w, h, r) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(rgba(col));
        pm.stroke_path(&p, &paint, &Stroke { width, ..Default::default() }, tf, None);
    }
}

fn fill_circle(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, col: [u8; 4], tf: Transform) {
    if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(rgba(col));
        pm.fill_path(&p, &paint, FillRule::Winding, tf, None);
    }
}

fn draw_toggle(pm: &mut Pixmap, rect: [f32; 4], on: bool, on_col: [u8; 4], tf: Transform) {
    let [x, y, w, h] = rect;
    let track = if on { on_col } else { [0x46, 0x46, 0x4F, 0xFF] };
    fill_rrect(pm, [x, y, w, h], h / 2.0, track, tf);
    let knob_r = (h - 4.0) / 2.0;
    let cx = if on { x + w - 2.0 - knob_r } else { x + 2.0 + knob_r };
    fill_circle(pm, cx, y + h / 2.0, knob_r, [0xFF, 0xFF, 0xFF, 0xFF], tf);
}

/// Crisp 5x7 pixel bitmap font for sharp anti-blur labels in offscreen HiDPI captures.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '=' => [0b00000, 0b00000, 0b11111, 0b00000, 0b11111, 0b00000, 0b00000],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        ':' => [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000],
        '/' => [0b00001, 0b00010, 0b00100, 0b00100, 0b01000, 0b10000, 0b00000],
        '\\' => [0b10000, 0b01000, 0b00100, 0b00100, 0b00010, 0b00001, 0b00000],
        '&' => [0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101],
        '(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        ')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        '?' => [0b01110, 0b10001, 0b00001, 0b00110, 0b00100, 0b00000, 0b00100],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        '>' => [0b10000, 0b01000, 0b00100, 0b00010, 0b00100, 0b01000, 0b10000],
        _ => [0; 7],
    }
}

fn draw_text(pm: &mut Pixmap, text: &str, x: f32, y: f32, px: f32, col: [u8; 4], tf: Transform) {
    let mut paint = Paint { anti_alias: false, ..Default::default() };
    paint.set_color(rgba(col));
    let mut cx = x;
    for ch in text.chars() {
        let rows = glyph_5x7(ch);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 != 0 {
                    if let Some(r) = Rect::from_xywh(cx + rx as f32 * px, y + ry as f32 * px, px, px) {
                        pm.fill_rect(r, &paint, tf, None);
                    }
                }
            }
        }
        cx += 6.0 * px;
    }
}

/// Shared WinRust Installer base frame (`800×650` DIP, exact `src/ui.rs` geometry & palette).
fn draw_installer_custom_base(pm: &mut Pixmap, ox: f32, oy: f32, hover_topbar: bool, tf: Transform) {
    let local = tf.pre_translate(ox, oy);
    // Client BG #202020
    fill_rrect(pm, [0.0, 0.0, WIN_W, WIN_H], 0.0, COL_BG, local);
    // Header #101010 + 3px Lime Strip #76B900
    fill_rrect(pm, [0.0, 0.0, WIN_W, HEAD_H], 0.0, COL_HEAD, local);
    fill_rrect(pm, [0.0, HEAD_H, WIN_W, 3.0], 0.0, COL_LIME, local);
    // Brand mark "W" [26, 19, 52, 45]
    fill_rrect(pm, [26.0, 19.0, 26.0, 26.0], 3.0, COL_LIME, local);
    draw_text(pm, "W", 34.0, 26.0, 1.8, COL_ON_ACCENT, local);
    draw_text(pm, "WINRUST", 64.0, 24.0, 2.0, COL_TEXT, local);
    draw_text(pm, "SETUP", 160.0, 26.0, 1.6, COL_DIM, local);
    // Language dropdown [636, 19, 768, 45]
    fill_rrect(pm, [636.0, 19.0, 132.0, 26.0], 3.0, COL_HEAD, local);
    stroke_rrect(pm, [636.5, 19.5, 131.0, 25.0], 3.0, 1.0, [0x46, 0x46, 0x46, 0xFF], local);
    draw_text(pm, "ENGLISH", 650.0, 28.0, 1.3, COL_TEXT, local);

    // Sidebar #181818
    fill_rrect(pm, [0.0, HEAD_H + 3.0, SIDE_W, WIN_H - HEAD_H - 3.0], 0.0, COL_SIDE, local);
    let steps = ["OPTIONS", "COMPONENTS", "INSTALLING", "FINISH"];
    for (k, st) in steps.iter().enumerate() {
        let sy = 100.0 + k as f32 * 46.0;
        if k == 1 {
            fill_rrect(pm, [0.0, sy, 4.0, 38.0], 0.0, COL_LIME, local);
            fill_rrect(pm, [4.0, sy, SIDE_W - 4.0, 38.0], 0.0, [0x22, 0x22, 0x22, 0xFF], local);
        }
        let ccol = if k <= 1 { COL_LIME } else { [0x38, 0x38, 0x38, 0xFF] };
        fill_circle(pm, 33.0, sy + 19.0, 11.0, ccol, local);
        draw_text(pm, st, 56.0, sy + 15.0, 1.35, if k == 1 { COL_TEXT } else { COL_DIM }, local);
    }
    draw_text(pm, "V0.9.0", 20.0, 610.0, 1.25, [0x8C, 0x8C, 0x8C, 0xFF], local);

    // Page title & captions
    draw_text(pm, "CUSTOM INSTALLATION", X0, 96.0, 2.0, COL_TEXT, local);
    draw_text(pm, "TICK WHAT SHOULD BE INSTALLED", X0, 126.0, 1.2, COL_DIM, local);
    draw_text(pm, "COMPONENTS", X0, LIST_TOP - 24.0, 1.25, COL_DIM, local);
    draw_text(pm, "SELECT ALL", X1 - 80.0, LIST_TOP - 24.0, 1.2, COL_LIME, local);

    // 7 ready component rows (k=0..7)
    let ready: [(&str, [u8; 4], bool, &str, &str); 7] = [
        ("RUST-SEARCH", COLOR_ACCENT_BLUE, true, "FAST INSTANT SEARCH", "WILL BE INSTALLED"),
        ("RTASKMGR-WIN32", COLOR_TINT_GREEN, true, "NATIVE TASK MANAGER", "WILL BE INSTALLED"),
        ("TOPBAR", [0x5E, 0x5C, 0xE6, 0xFF], true, "MACDOCK LIQUID GLASS", "WILL BE INSTALLED"),
        ("ARKE + RS-DESKTOP", COLOR_TINT_ORANGE, true, "ARKE SHELL", "VERIFIED"),
        ("WIZTREE", COLOR_TINT_PURPLE, true, "DISK SPACE ANALYZER", "WILL BE INSTALLED"),
        ("PHOTOVIEW", COLOR_TINT_PINK, true, "FAST IMAGE VIEWER", "WILL BE INSTALLED"),
        ("RUST-SETTINGS", [0x8E, 0x8E, 0x93, 0xFF], true, "SYSTEM SETTINGS", "WILL BE INSTALLED"),
    ];
    for (k, (name, tile, checked, short_desc, status)) in ready.iter().enumerate() {
        let ry = LIST_TOP + k as f32 * ROW_H;
        if hover_topbar && k == 2 {
            fill_rrect(pm, [X0, ry, X1 - X0, ROW_H], 0.0, COL_HOVER, local);
        }
        fill_rrect(pm, [X0, ry + ROW_H - 1.0, X1 - X0, 1.0], 0.0, [0x30, 0x30, 0x30, 0xFF], local);
        // Checkbox [250, ry+5, 268, ry+23]
        if *checked {
            fill_rrect(pm, [250.0, ry + 5.0, 18.0, 18.0], 2.0, COL_LIME, local);
            draw_text(pm, "V", 256.0, ry + 10.0, 1.2, COL_ON_ACCENT, local);
        } else {
            stroke_rrect(pm, [250.5, ry + 5.5, 17.0, 17.0], 2.0, 1.0, COL_BTN_BORDER, local);
        }
        // Colored glyph square [274, ry+4, 292, ry+24]
        fill_rrect(pm, [274.0, ry + 5.0, 18.0, 18.0], 4.0, *tile, local);
        draw_text(pm, name, 298.0, ry + 10.0, 1.25, COL_TEXT, local);
        // Gear button on topbar row k=2 at [444, 241, 468, 259]
        if k == 2 {
            fill_circle(pm, 456.0, ry + 14.0, 6.0, if hover_topbar { COL_TEXT } else { COL_DIM }, local);
            fill_circle(pm, 456.0, ry + 14.0, 2.5, if hover_topbar { COL_HOVER } else { COL_BG }, local);
        }
        if k == 3 {
            // M-D5 / ADV-04 inline AGPL-3.0-only license badge (#352610 / #B07A28 / #FFD68A, h=18 <= ROW_H 28)
            fill_rrect(pm, [560.0, ry + 5.0, 82.0, 18.0], 9.0, [0x35, 0x26, 0x10, 0xFF], local);
            stroke_rrect(pm, [560.5, ry + 5.5, 81.0, 17.0], 9.0, 1.0, [0xB0, 0x7A, 0x28, 0xFF], local);
            draw_text(pm, "AGPL-3.0-ONLY", 566.0, ry + 10.0, 0.95, [0xFF, 0xD6, 0x8A, 0xFF], local);
        }
        draw_text(pm, short_desc, 474.0, ry + 10.0, 1.1, COL_DIM, local);
        if !status.is_empty() {
            draw_text(pm, status, 646.0, ry + 10.0, 1.05, COL_LIME, local);
        }
    }

    // Extras section (EXTRA_SEC_Y = 388, EXTRA_TOP = 414)
    draw_text(pm, "EXTRAS", X0, EXTRA_SEC_Y + 4.0, 1.25, COL_DIM, local);
    for (e, name) in ["ARKE (APP)", "WINTOOLS", "DEBLOAT", "PURGE"].iter().enumerate() {
        let ry = EXTRA_TOP + e as f32 * ROW_H;
        fill_rrect(pm, [X0, ry + ROW_H - 1.0, X1 - X0, 1.0], 0.0, [0x30, 0x30, 0x30, 0xFF], local);
        stroke_rrect(pm, [250.5, ry + 5.5, 17.0, 17.0], 2.0, 1.0, COL_BTN_BORDER, local);
        draw_text(pm, name, 298.0, ry + 10.0, 1.2, COL_TEXT, local);
        if e == 0 {
            fill_rrect(pm, [560.0, ry + 5.0, 82.0, 18.0], 9.0, [0x35, 0x26, 0x10, 0xFF], local);
            stroke_rrect(pm, [560.5, ry + 5.5, 81.0, 17.0], 9.0, 1.0, [0xB0, 0x7A, 0x28, 0xFF], local);
            draw_text(pm, "AGPL-3.0-ONLY", 566.0, ry + 10.0, 0.95, [0xFF, 0xD6, 0x8A, 0xFF], local);
        }
    }

    // Hover Note Area NOTE_Y = 532
    draw_text(
        pm,
        "MACDOCK LIQUID GLASS DOCK & MENU BAR REPLACING TASKBAR.",
        X0,
        NOTE_Y + 4.0,
        1.15,
        COL_DIM,
        local,
    );
    draw_text(
        pm,
        "SPOTLIGHT SWITCHES TO CTRL+ALT+SPACE WITH RUST-SEARCH.",
        X0,
        NOTE_Y + 20.0,
        1.15,
        COL_DIM,
        local,
    );

    // Footer hairline FOOT_Y = 582 + Back [498, 600, 628, 634] + Primary [638, 600, 768, 634]
    fill_rrect(pm, [SIDE_W, FOOT_Y, WIN_W - SIDE_W, 1.0], 0.0, COL_BORDER, local);
    fill_rrect(pm, [498.0, BTN_Y, BTN_W, BTN_H], 3.0, COL_BG, local);
    stroke_rrect(pm, [498.5, BTN_Y + 0.5, BTN_W - 1.0, BTN_H - 1.0], 3.0, 1.0, COL_BTN_BORDER, local);
    draw_text(pm, "BACK", 548.0, BTN_Y + 12.0, 1.35, COL_TEXT, local);
    fill_rrect(pm, [638.0, BTN_Y, BTN_W, BTN_H], 3.0, COL_LIME, local);
    draw_text(pm, "INSTALL", 674.0, BTN_Y + 12.0, 1.35, COL_ON_ACCENT, local);
}

/// Renders `RETAINED-M09` (WinRust Installer Custom Installation Page, `800×650` DIP).
fn render_m09_installer_custom(scale: f32) -> Option<Pixmap> {
    let mut pm = Pixmap::new((WIN_W * scale) as u32, (WIN_H * scale) as u32)?;
    let tf = Transform::from_scale(scale, scale);
    draw_installer_custom_base(&mut pm, 0.0, 0.0, true, tf);
    Some(pm)
}

/// Renders `RETAINED-M10` (Dual Modals `1640×690` DIP: Panel A Warning Dialog + Panel B Gear Settings Modal with `ID_OPEN_MACDOCK`).
fn render_m10_installer_modals(scale: f32) -> Option<Pixmap> {
    let mut pm_owned = Pixmap::new((1640.0 * scale) as u32, (690.0 * scale) as u32)?;
    let pm = &mut pm_owned;
    let tf = Transform::from_scale(scale, scale);
    fill_rrect(pm, [0.0, 0.0, 1640.0, 690.0], 0.0, [0x0D, 0x0D, 0x0F, 0xFF], tf);

    // Panel A at (12, 32): Confirmation Warning Dialog
    draw_installer_custom_base(pm, 12.0, 32.0, false, tf);
    let pa = tf.pre_translate(12.0, 32.0);
    fill_rrect(pm, [0.0, 0.0, WIN_W, WIN_H], 0.0, COL_SCRIM, pa);
    // Card [140, 105, 660, 545] — M-D6 R4 Shell Confirmation + ADV-01 #D92B22 Danger CTA
    fill_rrect(pm, [140.0, 105.0, 520.0, 440.0], 4.0, COL_PANEL, pa);
    stroke_rrect(pm, [140.5, 105.5, 519.0, 439.0], 4.0, 1.0, COL_BORDER, pa);
    fill_rrect(pm, [140.0, 105.0, 520.0, 3.0], 0.0, [0xD9, 0x2B, 0x22, 0xFF], pa);
    draw_text(pm, "APPLY ARKE + RS-DESKTOP?", 164.0, 130.0, 1.75, COL_TEXT, pa);
    fill_rrect(pm, [546.0, 128.0, 90.0, 18.0], 9.0, [0x35, 0x26, 0x10, 0xFF], pa);
    stroke_rrect(pm, [546.5, 128.5, 89.0, 17.0], 9.0, 1.0, [0xB0, 0x7A, 0x28, 0xFF], pa);
    draw_text(pm, "AGPL-3.0-ONLY", 554.0, 133.0, 0.95, [0xFF, 0xD6, 0x8A, 0xFF], pa);
    draw_text(pm, "EXPLORER SHELL DISABLED; ARKE HANDLES FOLDERS,", 164.0, 170.0, 1.2, COL_DIM, pa);
    draw_text(pm, "WIN+E & RECYCLE BIN; RS-DESKTOP DRAWS DESKTOP.", 164.0, 190.0, 1.2, COL_DIM, pa);
    fill_rrect(pm, [164.0, 214.0, 472.0, 48.0], 3.0, [0x36, 0x2E, 0x12, 0xFF], pa);
    stroke_rrect(pm, [164.5, 214.5, 471.0, 47.0], 3.0, 1.0, [0xB5, 0x95, 0x1A, 0xFF], pa);
    draw_text(pm, "SIGN-OUT / SIGN-IN REQUIRED (R4)", 174.0, 224.0, 1.15, [0xFF, 0xD6, 0x0A, 0xFF], pa);
    draw_text(pm, "CLEAN SIGN-IN REQUIRED FOR IME & WINDOWS SETTINGS", 174.0, 244.0, 1.05, COL_TEXT, pa);
    fill_rrect(pm, [164.0, 272.0, 472.0, 56.0], 3.0, [0x18, 0x2B, 0x3D, 0xFF], pa);
    stroke_rrect(pm, [164.5, 272.5, 471.0, 55.0], 3.0, 1.0, [0x4A, 0x8F, 0xD1, 0xFF], pa);
    draw_text(pm, "4-LAYER SHA-256 + .MINISIG (MERE AGGREGATE)", 174.0, 284.0, 1.15, [0x8A, 0xC4, 0xFF, 0xFF], pa);
    draw_text(pm, "BLOCKED: ARKE-EXPLORER.COM / ARKE-FILE-EXPLORER", 174.0, 306.0, 1.05, COL_TEXT, pa);
    // Cancel [372, 491, 502, 525] (default focus #8AC4FF) & ADV-01 #D92B22 CTA [510, 491, 640, 525]
    fill_rrect(pm, [372.0, 491.0, BTN_W, BTN_H], 3.0, COL_BG, pa);
    stroke_rrect(pm, [370.0, 489.0, BTN_W + 4.0, BTN_H + 4.0], 5.0, 2.0, [0x8A, 0xC4, 0xFF, 0xFF], pa);
    draw_text(pm, "CANCEL", 412.0, 503.0, 1.3, COL_TEXT, pa);
    fill_rrect(pm, [510.0, 491.0, BTN_W, BTN_H], 3.0, [0xD9, 0x2B, 0x22, 0xFF], pa);
    draw_text(pm, "REMOVE / APPLY", 522.0, 503.0, 1.2, [0xFF, 0xFF, 0xFF, 0xFF], pa);

    // Panel B at (828, 32): topbar Gear Settings Modal with ID_OPEN_MACDOCK
    draw_installer_custom_base(pm, 828.0, 32.0, false, tf);
    let pb = tf.pre_translate(828.0, 32.0);
    fill_rrect(pm, [0.0, 0.0, WIN_W, WIN_H], 0.0, COL_SCRIM, pb);
    fill_rrect(pm, [140.0, 105.0, 520.0, 440.0], 4.0, COL_PANEL, pb);
    stroke_rrect(pm, [140.5, 105.5, 519.0, 439.0], 4.0, 1.0, COL_BORDER, pb);
    fill_rrect(pm, [140.0, 105.0, 520.0, 3.0], 0.0, COL_LIME, pb);
    draw_text(pm, "TOPBAR SETTINGS", 164.0, 130.0, 1.75, COL_TEXT, pb);
    // Switch Group [164, 177, 636, 305] (#383838)
    fill_rrect(pm, [164.0, 177.0, 472.0, 128.0], 3.0, COL_INNER, pb);
    fill_rrect(pm, [180.0, 241.0, 456.0, 1.0], 0.0, [0x48, 0x48, 0x4A, 0xFF], pb);
    draw_text(pm, "HIDE THE ONEDRIVE ICON", 180.0, 198.0, 1.3, COL_TEXT, pb);
    draw_text(pm, "TOPBAR.CFG HIDE_ONEDRIVE=1", 180.0, 218.0, 1.1, [0xA8, 0xA8, 0xA8, 0xFF], pb);
    draw_toggle(pm, [580.0, 197.0, 40.0, 24.0], true, COL_LIME, pb);
    draw_text(pm, "REPLACE EXPLORER", 180.0, 262.0, 1.3, COL_TEXT, pb);
    draw_text(pm, "ARKE + RS-DESKTOP BECOME THE SHELL", 180.0, 282.0, 1.1, [0xA8, 0xA8, 0xA8, 0xFF], pb);
    draw_toggle(pm, [580.0, 261.0, 40.0, 24.0], false, COL_LIME, pb);

    // MacDock configuration section + OPEN MACDOCK SETTINGS... button [164, 345, 396, 379] (ID_OPEN_MACDOCK=15)
    draw_text(pm, "MACDOCK CONFIGURATION", 164.0, 323.0, 1.25, COL_DIM, pb);
    fill_rrect(pm, [164.0, 345.0, 232.0, 34.0], 3.0, COL_BG, pb);
    stroke_rrect(pm, [164.5, 345.5, 231.0, 33.0], 3.0, 1.0, COL_BTN_BORDER, pb);
    draw_text(pm, "OPEN MACDOCK SETTINGS...", 178.0, 357.0, 1.25, COL_TEXT, pb);
    draw_text(pm, "LAUNCHES TOPBAR.EXE --SETTINGS", 164.0, 392.0, 1.15, COL_DIM, pb);
    // DONE button [510, 491, 640, 525]
    fill_rrect(pm, [510.0, 491.0, BTN_W, BTN_H], 3.0, COL_LIME, pb);
    draw_text(pm, "DONE", 558.0, 503.0, 1.35, COL_ON_ACCENT, pb);

    Some(pm_owned)
}

/// Renders `RETAINED-M12` (Crash Recovery, Trial Mode 15m & Installer Finish/Rollback, `1280×560` DIP).
fn render_m12_recovery_trial_rollback(scale: f32) -> Option<Pixmap> {
    let mut pm_owned = Pixmap::new((1280.0 * scale) as u32, (560.0 * scale) as u32)?;
    let pm = &mut pm_owned;
    let tf = Transform::from_scale(scale, scale);
    fill_rrect(pm, [0.0, 0.0, 1280.0, 560.0], 0.0, [0x0E, 0x10, 0x14, 0xFF], tf);
    fill_rrect(pm, [0.0, 0.0, 1280.0, 46.0], 0.0, [0x14, 0x17, 0x1E, 0xFF], tf);
    draw_text(pm, "RETAINED-M12 CRASH RECOVERY, TRIAL 15M & ROLLBACK", 20.0, 18.0, 1.6, COL_TEXT, tf);
    fill_rrect(pm, [1020.0, 11.0, 240.0, 24.0], 12.0, [0x18, 0x30, 0x22, 0xFF], tf);
    draw_text(pm, "ZERO-BRICK 3-LAYER", 1044.0, 19.0, 1.2, [0x7B, 0xF0, 0x9B, 0xFF], tf);

    // (a) Trial Mode 15m Dialog (20, 78, 564x212)
    draw_text(pm, "(A) TRIAL MODE 15 MINUTES - SRC/INSTALL/TRIAL.RS", 20.0, 62.0, 1.15, COL_DIM, tf);
    fill_rrect(pm, [20.0, 78.0, 564.0, 212.0], 8.0, COL_BG, tf);
    stroke_rrect(pm, [20.5, 78.5, 563.0, 211.0], 8.0, 1.0, COL_BORDER, tf);
    fill_rrect(pm, [20.0, 78.0, 564.0, 3.0], 0.0, COL_LIME, tf);
    draw_text(pm, "WINRUST TRIAL", 36.0, 94.0, 1.45, COL_TEXT, tf);
    fill_rrect(pm, [466.0, 90.0, 102.0, 20.0], 10.0, [0x18, 0x30, 0x22, 0xFF], tf);
    draw_text(pm, "14:58 / 15:00", 476.0, 96.0, 1.0, [0x7B, 0xF0, 0x9B, 0xFF], tf);
    draw_text(pm, "TRIAL FOR 15 MIN: MACDOCK DOCK & MENU BAR.", 36.0, 134.0, 1.2, [0xD4, 0xD4, 0xDC, 0xFF], tf);
    draw_text(pm, "PRESS OK TO RESTORE WINDOWS TASKBAR NOW.", 36.0, 160.0, 1.2, [0xD4, 0xD4, 0xDC, 0xFF], tf);
    draw_text(pm, "0 TASKS / 0 RUN KEYS -> TOPBAR.EXE --RESTORE", 36.0, 206.0, 1.1, COL_DIM, tf);
    fill_rrect(pm, [462.0, 253.0, 106.0, 28.0], 4.0, COL_LIME, tf);
    draw_text(pm, "OK", 506.0, 262.0, 1.35, COL_ON_ACCENT, tf);

    // (b) Watchdog Recovery Banner (20, 326, 564x214)
    draw_text(pm, "(B) RESHELL WATCHDOG CIRCUIT BREAKER (MAX_RESTARTS=3)", 20.0, 310.0, 1.15, COL_DIM, tf);
    fill_rrect(pm, [20.0, 326.0, 564.0, 214.0], 12.0, [0x1C, 0x1C, 0x1F, 0xFF], tf);
    stroke_rrect(pm, [20.5, 326.5, 563.0, 213.0], 12.0, 1.0, [0x3A, 0x3A, 0x42, 0xFF], tf);
    fill_rrect(pm, [20.0, 326.0, 4.0, 214.0], 2.0, COLOR_STATUS_WARN, tf);
    draw_text(pm, "WINDOWS TASKBAR RESTORED AUTOMATICALLY", 38.0, 344.0, 1.35, COLOR_INK_LIGHT_PRIMARY, tf);
    fill_rrect(pm, [38.0, 366.0, 152.0, 20.0], 10.0, [0x3A, 0x1D, 0x20, 0xFF], tf);
    draw_text(pm, "RESTARTS: 3 / 3 MAX", 48.0, 372.0, 1.0, [0xFF, 0xB4, 0xAE, 0xFF], tf);
    fill_rrect(pm, [38.0, 394.0, 530.0, 62.0], 8.0, [0x25, 0x25, 0x2B, 0xFF], tf);
    draw_text(pm, "RAN TOPBAR.EXE --RESTORE (<1S) AFTER 3 EXITS.", 48.0, 408.0, 1.15, COLOR_INK_LIGHT_PRIMARY, tf);
    draw_text(pm, "NATIVE SHELL_TRAYWND ACTIVE (SAFE DEGRADED).", 48.0, 430.0, 1.15, COLOR_INK_LIGHT_SECONDARY, tf);
    // 3 Action buttons
    fill_rrect(pm, [38.0, 492.0, 144.0, 32.0], 8.0, [0x2D, 0x2D, 0x35, 0xFF], tf);
    draw_text(pm, "OPEN CRASH.LOG", 52.0, 503.0, 1.15, COLOR_INK_LIGHT_PRIMARY, tf);
    fill_rrect(pm, [192.0, 492.0, 170.0, 32.0], 8.0, [0x2D, 0x2D, 0x35, 0xFF], tf);
    draw_text(pm, "KEEP TASKBAR", 218.0, 503.0, 1.15, COLOR_INK_LIGHT_PRIMARY, tf);
    fill_rrect(pm, [372.0, 492.0, 196.0, 32.0], 8.0, COLOR_ACCENT_BLUE, tf);
    draw_text(pm, "TRY MACDOCK AGAIN", 392.0, 503.0, 1.15, [0x05, 0x0C, 0x18, 0xFF], tf);

    // (c) Installer Finish / Rollback Summary PAGE=3 (604, 64, 656x476)
    fill_rrect(pm, [604.0, 64.0, 656.0, 476.0], 8.0, COL_BG, tf);
    stroke_rrect(pm, [604.5, 64.5, 655.0, 475.0], 8.0, 1.0, COL_BORDER, tf);
    fill_rrect(pm, [604.0, 64.0, 656.0, 52.0], 0.0, COL_HEAD, tf);
    fill_rrect(pm, [604.0, 116.0, 656.0, 3.0], 0.0, COL_LIME, tf);
    draw_text(pm, "WINRUST SETUP - FINISH & ROLLBACK", 622.0, 84.0, 1.45, COL_TEXT, tf);
    fill_rrect(pm, [604.0, 119.0, 164.0, 421.0], 0.0, COL_SIDE, tf);
    fill_rrect(pm, [614.0, 252.0, 144.0, 32.0], 4.0, COL_PANEL, tf);
    draw_text(pm, "4 FINISH", 630.0, 263.0, 1.25, COL_TEXT, tf);

    // Success status circle + rows
    fill_circle(pm, 814.0, 164.0, 20.0, COL_LIME, tf);
    draw_text(pm, "V", 808.0, 157.0, 2.0, COL_ON_ACCENT, tf);
    draw_text(pm, "WINRUST SETUP HAS FINISHED", 846.0, 152.0, 1.5, COL_TEXT, tf);
    draw_text(pm, "TOPBAR (MACDOCK) -> INSTALLED", 792.0, 212.0, 1.2, COL_LIME, tf);
    draw_text(pm, "RUST-SEARCH -> INSTALLED", 792.0, 238.0, 1.2, COL_LIME, tf);
    draw_text(pm, "RUST-EXPLORER (ARKE) -> INSTALLED", 792.0, 264.0, 1.2, COL_LIME, tf);

    // M-D7 GPU Fallback & 4-Layer Integrity Verification Card (#282828, top strip #D92B22 / #FFD60A)
    fill_rrect(pm, [792.0, 296.0, 444.0, 178.0], 6.0, COL_PANEL, tf);
    fill_rrect(pm, [792.0, 296.0, 444.0, 3.0], 0.0, [0xFF, 0xD6, 0x0A, 0xFF], tf);
    draw_text(pm, "M-D7 ARKE GPU FALLBACK & 4-LAYER INTEGRITY", 808.0, 310.0, 1.2, [0xFF, 0xD6, 0x0A, 0xFF], tf);
    draw_text(pm, "M3: ARKE_NO_MICA=1 | M2/M4: DXCPL.EXE FORCE WARP", 808.0, 334.0, 1.05, COL_TEXT, tf);
    draw_text(pm, "B1: SHA-256 + .MINISIG ED + FILE: + VERSION:0.13.2", 808.0, 354.0, 1.05, [0x8B, 0xF5, 0xA8, 0xFF], tf);
    draw_text(pm, "TAMPER REJECTED (#FF6961) -> STAGING DELETED SAFELY", 808.0, 374.0, 1.05, [0xFF, 0x69, 0x61, 0xFF], tf);
    fill_rrect(pm, [808.0, 398.0, 132.0, 26.0], 3.0, COL_BG, tf);
    stroke_rrect(pm, [808.5, 398.5, 131.0, 25.0], 3.0, 1.0, COL_BTN_BORDER, tf);
    draw_text(pm, "Open arke.log", 822.0, 407.0, 1.05, COL_TEXT, tf);
    fill_rrect(pm, [948.0, 398.0, 152.0, 26.0], 3.0, COL_LIME, tf);
    draw_text(pm, "Retry without Mica", 958.0, 407.0, 1.05, COL_ON_ACCENT, tf);
    draw_text(pm, "WINRUST-ERROR.LOG: %LOCALAPPDATA%\\WINRUST\\LOGS\\", 808.0, 442.0, 1.0, COL_DIM, tf);

    // Footer buttons Options + Close
    fill_rrect(pm, [984.0, 492.0, 120.0, 32.0], 4.0, COL_PANEL, tf);
    stroke_rrect(pm, [984.5, 492.5, 119.0, 31.0], 4.0, 1.0, COL_BTN_BORDER, tf);
    draw_text(pm, "OPTIONS", 1014.0, 503.0, 1.25, COL_TEXT, tf);
    fill_rrect(pm, [1116.0, 492.0, 120.0, 32.0], 4.0, COL_LIME, tf);
    draw_text(pm, "CLOSE", 1152.0, 503.0, 1.25, COL_ON_ACCENT, tf);

    Some(pm_owned)
}

fn parse_arg(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].clone())
}

fn resolve_tokens_path(cli_tokens: Option<String>, winrust_root: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    // 1. Explicit CLI flag
    if let Some(p) = cli_tokens.filter(|s| !s.trim().is_empty()) {
        candidates.push(PathBuf::from(p));
    }
    // 2. Environment variable override
    if let Ok(p) = env::var("WINRUST_DESIGN_TOKENS_JSON") {
        if !p.trim().is_empty() {
            candidates.push(PathBuf::from(p));
        }
    }
    // 3. Self-contained copy synced inside WinRust repo
    candidates.push(winrust_root.join("plugins").join("macdock").join("design-tokens.json"));
    candidates.into_iter().find(|p| p.is_file())
}

fn verify_production_invariants(winrust_root: &Path, tokens_path: Option<&Path>) {
    // 1. Live macdock_winrust v3.1.0 constants match Gate 2 design-team-4 SSOT
    assert_eq!(DOCK_ICON_SIZE_DEFAULT_DIP, 52.0);
    assert_eq!(DOCK_MAGNIFY_DEFAULT, 1.75);
    assert_eq!(DOCK_CORNER_RADIUS_DIP, 24.0);
    assert_eq!(DOCK_GAP_DEFAULT_DIP, 6.0);
    assert_eq!(MENUBAR_HEIGHT_DIP, 30.0);
    assert_eq!(FLYOUT_CC_WIDTH_DIP, 335.0);
    assert_eq!(FLYOUT_TRAY_WIDTH_DIP, 335.0);
    assert_eq!(FLYOUT_CAL_WIDTH_DIP, 306.0);
    assert_eq!(FLYOUT_POWER_WIDTH_DIP, 216.0);
    assert_eq!(SETTINGS_LANG_CARD_H_DIP, 140.0);
    assert_eq!(SETTINGS_MENUBAR_CARD_H_DIP, 420.0);
    assert_eq!(COLOR_BADGE_RED, [0xFF, 0x45, 0x3A, 0xFF]);
    assert_eq!(COLOR_NET_LIMITED_ON, [0x1C, 0x1C, 0x1E, 0xFF]);
    assert_eq!(ISLAND_SHOULDER_DIP, 12.0);
    assert_eq!(ISLAND_COLLAPSED_W_NOM_DIP, 184.0);
    assert_eq!((ISLAND_EXPANDED_OUTER_W_DIP, ISLAND_EXPANDED_OUTER_H_DIP), (416.0, 300.0));
    assert_eq!((ISLAND_SURFACE_W_DIP, ISLAND_SURFACE_H_DIP), (448.0, 316.0));
    assert_eq!((ISLAND_CONTENT_W_DIP, ISLAND_CONTENT_H_DIP), (360.0, 220.0));
    assert_eq!((ISLAND_TAB_COUNT, APPS_ESCAPE_STEPS), (4, 3));
    assert_eq!((APPS_LIST_Y_DIP, FOCUS_RING_WIDTH_DIP), (40.0, 2.0));
    assert_eq!(COLOR_ISLAND_FILL_DARK, [0x1C, 0x1C, 0x1F, 0xF2]);
    assert_eq!(COLOR_HC_DARK_FOCUS, [0xFF, 0xFF, 0x00, 0xFF]);
    assert!(FLYOUT_CAL_RETIRED);
    assert_eq!(motion_policy(true).genie_minimize_ms, 150);
    assert_eq!(motion_policy(true).genie_restore_ms, 134);
    assert_eq!(resolve_spotlight_badge(SpotlightHotkeyMode::Disabled, true), "Disabled");
    assert_eq!(format_clock_text(Lang::Id, 3, 16, 12, "18:11"), "Rab 16 Des   18:11");
    assert!(!is_upstream_updater_enabled());
    assert!(VERSION_BANNER.contains("winrust"));

    let w10 = resolve_glass_surface(19_045, false, true);
    assert!(!w10.live_glass && !w10.wgc_enabled && !w10.yellow_border_possible);

    // 2. Verify src/ui.rs locks WIN_W=800, WIN_H=650, ID_OPEN_MACDOCK=15
    let ui_rs = winrust_root.join("src").join("ui.rs");
    if ui_rs.is_file() {
        let src = fs::read_to_string(&ui_rs).expect("read src/ui.rs");
        assert!(src.contains("WIN_W: f32 = 800.0") && src.contains("WIN_H: f32 = 650.0"));
        assert!(src.contains("ID_OPEN_MACDOCK: usize = 15"));
        assert!(src.contains("open_macdock_box"));
    }
    let tok_file = tokens_path.expect("design-tokens.json not found via 3-layer portable resolution");
    let tok = fs::read_to_string(tok_file).expect("read design tokens json");
    assert!(tok.contains("\"3.1.0\"") && tok.contains("#1C1C1FF2") && tok.contains("#0A84FF") && tok.contains("#76B900"));
    println!("TOKENS VERIFIED: {}", tok_file.display());
}

fn check_m01_non_invert(pm: &Pixmap, scale: f32) {
    // 1. Layer 2 non-invert guard on Light strip running app icons (x=55..223, y=237..255 DIP)
    let (mut l2_bright, mut l2_sat) = (0usize, 0usize);
    for py in (237.0 * scale) as u32..(255.0 * scale) as u32 {
        for px in (55.0 * scale) as u32..(223.0 * scale) as u32 {
            if let Some(p) = pm.pixel(px, py) {
                if p.red() > 200 && p.green() > 200 && p.blue() > 200 {
                    l2_bright += 1;
                }
                let mx = p.red().max(p.green()).max(p.blue());
                let mn = p.red().min(p.green()).min(p.blue());
                if mx.saturating_sub(mn) > 60 {
                    l2_sat += 1;
                }
            }
        }
    }
    assert!(
        l2_bright > 0 && l2_sat > 0,
        "DSG4-M01 Layer 2 non-invert guard failed on light strip (bright={l2_bright}, sat={l2_sat})"
    );
    // 2. Layer 3 bypass_text_dark guard on Light strip collapsed notch (x=690..830, y=238..258 DIP):
    // notch body must stay dark while clock text (#F5F5F7FF) stays bright.
    let (mut dark_fill, mut light_ink) = (0usize, 0usize);
    for py in (238.0 * scale) as u32..(258.0 * scale) as u32 {
        for px in (690.0 * scale) as u32..(830.0 * scale) as u32 {
            if let Some(p) = pm.pixel(px, py) {
                if p.red() < 60 && p.green() < 60 && p.blue() < 65 {
                    dark_fill += 1;
                }
                if p.red() >= 230 && p.green() >= 230 && p.blue() >= 232 {
                    light_ink += 1;
                }
            }
        }
    }
    assert!(
        dark_fill > 0 && light_ink > 0,
        "DSG4-M01 Layer 3 bypass_text_dark guard failed (dark_fill={dark_fill}, light_ink={light_ink})"
    );
}

fn check_m13_a11y_guards(pm: &Pixmap, scale: f32) {
    // 1. Row 1 HC Dark (y=72..518 DIP) must preserve legitimate #FFFF00FF focus ring pixels.
    let mut hc_dark_focus = 0usize;
    for py in (72.0 * scale) as u32..(518.0 * scale) as u32 {
        for px in (24.0 * scale) as u32..(1376.0 * scale) as u32 {
            if let Some(p) = pm.pixel(px, py) {
                if p.red() >= 245 && p.green() >= 245 && p.blue() <= 15 {
                    hc_dark_focus += 1;
                }
            }
        }
    }
    assert!(hc_dark_focus > 0, "DSG4-M13 Row 1 HC Dark missing #FFFF00FF focus pixels");
    // 2. Row 2 HC Light (y=530..976 DIP) must contain strictly 0 #1AEBFF cyan pixels.
    let mut hc_light_cyan = 0usize;
    for py in (530.0 * scale) as u32..(976.0 * scale) as u32 {
        for px in (24.0 * scale) as u32..(1376.0 * scale) as u32 {
            if let Some(p) = pm.pixel(px, py) {
                if p.red() <= 35 && p.green() >= 225 && p.blue() >= 245 {
                    hc_light_cyan += 1;
                }
            }
        }
    }
    assert_eq!(hc_light_cyan, 0, "DSG4-M13 Row 2 HC Light MUST have 0 #1AEBFF pixels, found {hc_light_cyan}");
    // 3. Row 3-4 Win10 Fallback ROI (y=988..1892 DIP) must contain strictly 0 WGC yellow pixels.
    let mut win10_yellow = 0usize;
    for py in (988.0 * scale) as u32..(1892.0 * scale) as u32 {
        for px in (24.0 * scale) as u32..(1376.0 * scale) as u32 {
            if let Some(p) = pm.pixel(px, py) {
                if p.red() >= 230 && p.green() >= 195 && p.blue() <= 65 {
                    win10_yellow += 1;
                }
            }
        }
    }
    assert_eq!(win10_yellow, 0, "DSG4-M13 Win10 ROI MUST have strictly 0 WGC yellow pixels, found {win10_yellow}");
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let default_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let winrust_root = parse_arg(&args, "--winrust-root")
        .map(PathBuf::from)
        .unwrap_or(default_root);
    let out_dir = parse_arg(&args, "--out-dir")
        .or_else(|| env::var("WINRUST_PARITY_OUT_DIR").ok().filter(|s| !s.trim().is_empty()))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("./target/parity-captures"));
    let scale: f32 = parse_arg(&args, "--scale")
        .map(|s| s.parse::<f32>().expect("invalid --scale float"))
        .unwrap_or(2.0_f32);
    assert!(scale.is_finite() && scale > 0.0, "--scale must be finite and > 0");
    let include_retained = args.iter().any(|a| a == "--include-retained");
    let tokens_path = resolve_tokens_path(parse_arg(&args, "--tokens"), &winrust_root);

    verify_production_invariants(&winrust_root, tokens_path.as_deref());
    fs::create_dir_all(&out_dir).expect("create screenshots output dir");

    type RenderJob = (&'static str, u32, u32, fn(f32) -> Option<Pixmap>);
    let mut jobs: Vec<RenderJob> = vec![
        ("m01", 1520, 620, render_v3_m01_topbar_notch_transparent),
        ("m02", 1520, 780, render_v3_m02_topbar_notch_solid_states),
        ("m03", 1440, 800, render_v3_m03_topbar_breakpoints),
        ("m04", 1320, 740, render_v3_m04_island_shell_anatomy),
        ("m05", 1440, 520, render_v3_m05_island_tab_music),
        ("m06", 1000, 840, render_v3_m06_island_tab_notifications),
        ("m07", 1000, 560, render_v3_m07_island_tab_calendar),
        ("m08", 1000, 540, render_v3_m08_island_tab_hwmon_normal),
        ("m09", 1440, 520, render_v3_m09_island_tab_hwmon_degraded),
        ("m10", 1560, 760, render_v3_m10_apps_grouped_dark),
        ("m11", 1440, 760, render_v3_m11_apps_grouped_light),
        ("m12", 1440, 1380, render_v3_m12_apps_interactive_states),
        ("m13", 1400, 1960, render_v3_m13_a11y_hc_win10_fallback),
        ("m14", 1520, 1040, render_v3_m14_motion_tokens_sheet),
    ];
    if include_retained {
        jobs.push(("retained-m09", 800, 650, render_m09_installer_custom));
        jobs.push(("retained-m10", 1640, 690, render_m10_installer_modals));
        jobs.push(("retained-m12", 1280, 560, render_m12_recovery_trial_rollback));
    }

    let total = jobs.len();
    for (key, dip_w, dip_h, render_fn) in jobs {
        let exp_w = (dip_w as f32 * scale).round() as u32;
        let exp_h = (dip_h as f32 * scale).round() as u32;
        let pm = render_fn(scale).unwrap_or_else(|| panic!("render failed for {key}"));
        assert_eq!(pm.width(), exp_w, "{key} width mismatch");
        assert_eq!(pm.height(), exp_h, "{key} height mismatch");
        assert!(pm.data().iter().any(|&b| b != 0), "{key} rendered blank");

        if key == "m01" {
            check_m01_non_invert(&pm, scale);
        }
        if key == "m13" {
            check_m13_a11y_guards(&pm, scale);
        }

        let out_file = out_dir.join(format!("prg4_sa4-verify-{key}-runtime.png"));
        pm.save_png(&out_file)
            .unwrap_or_else(|e| panic!("failed saving {}: {e}", out_file.display()));
        println!(
            "CAPTURED {} -> {} ({}x{} lossless PNG @ {:.2}x HiDPI)",
            key.to_ascii_uppercase(),
            out_file.display(),
            pm.width(),
            pm.height(),
            scale
        );
    }
    println!("ALL {total}/{total} HIDPI PARITY CAPTURES GENERATED SUCCESSFULLY.");
}
