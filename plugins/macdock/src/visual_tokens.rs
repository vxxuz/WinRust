//! 1:1 Visual Design Tokens, Layout Math, Fallback Policies & Offscreen Renderers
//! (`DSG4-M01`–`DSG4-M14`) for `macdock-winrust` (`topbar.exe`).
//!
//! Single Source of Truth (`winrust-macdock-fix-arke-explorer`, Gate 2 `design-team-4`):
//! - `design-team-4/final/dsg4_sa1-design-tokens.json` (`v3.1.0`, 3-layer, `CEO-DIR-2026-12-17-TRANSPARENT`)
//! - `design-team-4/final/dsg4_sa1-design-system-delta-spec.md` (`ADR-001`–`ADR-008`)
//! - `design-team-4/final/dsg4_sa1-topbar-vector-and-wcag-spec.md` (`M-D1`, `M-D2`)
//! - `design-team-4/final/dsg4_sa2-interaction-and-motion-spec.md` (`M-D3a`, `M-D3b`, `M-D4`, `M-D8`)
//! - `design-team-4/final/dsg4_sa3-installer-arke-ui-and-states-spec.md` (`M-D5`–`M-D7`)
//! - `design-team-4/final/dsg4_sa4-delta-to-rust-mapping.md` (`ADV-02`, `ADV-03`, `ADV-05`)
//! - `design-team-4/final/dsg4_sa4-wcag-geometry-copy-audit.md`
//!
//! Pure Rust, zero Win32 dependency — testable directly via `cargo test --lib` on Linux
//! and Windows MSVC, and consumable by `examples/parity_capture.rs` (`[PRG4-SA4]`).

use std::collections::HashMap;

use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder,
    Pixmap, Point, Rect, SpreadMode, Stroke, StrokeDash, Transform,
};

use crate::genie_math::{shape_with_dir, smooth, smoother, GenieDir, R};
use crate::i18n::{format_clock_text, Lang};
use crate::island_layout::{
    build_notch_path, build_notch_rim_inset_path, collapse_easing, expand_easing,
    interpolate_notch, point_in_notch,
};

#[allow(unused_imports)]
pub use crate::winrust_adapter::{parse_hide_onedrive_cfg, SpotlightHotkeyMode};

// 92 LOCKED Canonical Core Design Tokens (retained in design-tokens.json v3.0.0)

/// Core Dock & Liquid Glass geometry tokens (DIP).
pub const DOCK_ICON_SIZE_DEFAULT_DIP: f32 = 52.0;
pub const DOCK_ICON_SIZE_MIN_DIP: f32 = 16.0;
pub const DOCK_ICON_SIZE_MAX_DIP: f32 = 128.0;
pub const DOCK_MAGNIFY_DEFAULT: f32 = 1.75;
pub const DOCK_MAGNIFY_MIN: f32 = 1.0;
pub const DOCK_MAGNIFY_MAX: f32 = 3.0;
pub const DOCK_MAGNIFY_FOCUS_DIP: f32 = 91.0;
pub const DOCK_MAGNIFY_INFLUENCE_RADIUS: f32 = 2.5;
pub const DOCK_PAD_VERTICAL_DIP: f32 = 13.0;
pub const DOCK_PAD_X_DIP: f32 = 8.0;
pub const DOCK_CORNER_RADIUS_DIP: f32 = 24.0;
pub const DOCK_GAP_DEFAULT_DIP: f32 = 6.0;
pub const DOCK_GAP_MIN_DIP: f32 = 0.0;
pub const DOCK_GAP_MAX_DIP: f32 = 24.0;
pub const DOCK_ICON_SPACING_DIP: f32 = 6.0;
pub const DOCK_SQUIRCLE_RATIO: f32 = 0.2237;
pub const DOCK_SQUIRCLE_AT_52_DIP: f32 = 11.6;
pub const DOCK_PLATE_HEIGHT_AT_52_DIP: f32 = 78.0;
pub const DOCK_DIVIDER_WIDTH_DIP: f32 = 1.0;
pub const DOCK_DIVIDER_HEIGHT_DIP: f32 = 40.0;
pub const DOCK_RUNNING_DOT_DIP: f32 = 4.0;
pub const DOCK_BADGE_HEIGHT_DIP: f32 = 18.0;
pub const DOCK_TOOLTIP_HEIGHT_DIP: f32 = 26.0;
pub const DOCK_TOOLTIP_RADIUS_DIP: f32 = 13.0;
pub const DOCK_TOOLTIP_PAD_X_DIP: f32 = 12.0;
pub const DOCK_TOOLTIP_OFFSET_DIP: f32 = 12.0;
pub const DOCK_FAN_DWELL_MS: u32 = 400;
pub const DOCK_FAN_CARD_WIDTH_DIP: f32 = 176.0;
pub const DOCK_FAN_CARD_HEIGHT_DIP: f32 = 118.0;
pub const DOCK_FAN_CARD_RADIUS_DIP: f32 = 12.0;
pub const DOCK_FAN_CLOSE_DIAMETER_DIP: f32 = 18.0;
pub const DOCK_FAN_ANGLES_DEG: [f32; 3] = [-10.0, 0.0, 10.0];
pub const DOCK_AUTO_HIDE_TRIGGER_DIP: f32 = 3.0;
pub const DOCK_AUTO_HIDE_DELAY_MS: u32 = 350;
pub const DOCK_AUTO_HIDE_SLIDE_MS: u32 = 220;
pub const SECONDARY_MONITOR_HAS_MENUBAR: bool = false;

/// Menu Bar geometry tokens (DIP, primary monitor only).
pub const MENUBAR_PRIMARY_MONITOR_ONLY: bool = true;
pub const MENUBAR_HEIGHT_DIP: f32 = 30.0;
pub const MENUBAR_FONT_PX_DIP: f32 = 14.0;
pub const MENUBAR_GLYPH_PX_DIP: f32 = 15.0;
pub const MENUBAR_PAD_X_DIP: f32 = 9.0;
pub const MENUBAR_GAP_DIP: f32 = 1.0;
pub const MENUBAR_SIDE_MARGIN_DIP: f32 = 10.0;
pub const MENUBAR_HOVER_PILL_H_DIP: f32 = 24.0;
pub const MENUBAR_HOVER_PILL_R_DIP: f32 = 5.0;

/// Flyout, Control Center, Tray & Spotlight geometry tokens (DIP).
pub const FLYOUT_MARGIN_DIP: f32 = 13.0;
pub const FLYOUT_PANEL_RADIUS_DIP: f32 = 18.0;
pub const FLYOUT_GLASS_RADIUS_DIP: f32 = 26.0;
pub const FLYOUT_CC_WIDTH_DIP: f32 = 335.0;
pub const FLYOUT_CC_HEIGHT_DIP: f32 = 490.0;
pub const FLYOUT_TRAY_WIDTH_DIP: f32 = 335.0;
pub const FLYOUT_TRAY_HEIGHT_DIP: f32 = 320.0;
pub const SPOTLIGHT_TOP_RATIO: f32 = 0.22;
pub const SPOTLIGHT_GLASS_RADIUS_DIP: f32 = 26.0;
pub const SPOTLIGHT_WIDTH_DIP: f32 = 566.0;
pub const SPOTLIGHT_INPUT_HEIGHT_DIP: f32 = 62.0;
pub const SPOTLIGHT_MAX_HEIGHT_DIP: f32 = 494.0;
pub const APPS_WINDOW_WIDTH_DIP: f32 = 584.0;
pub const APPS_WINDOW_HEIGHT_DIP: f32 = 560.0;

/// Motion durations (ms).
pub const MOTION_GENIE_MINIMIZE_MS: u32 = 560;
pub const MOTION_GENIE_RESTORE_MS: u32 = 500;
pub const MOTION_PANEL_IN_MS: u32 = 170;
pub const MOTION_GLASS_IN_MS: u32 = 420;
pub const MOTION_FAN_OPEN_MS: u32 = 180;
pub const MOTION_REDUCE_FADE_MS: u32 = 150;

/// Canonical RGBA8 color tokens `[R, G, B, A]`.
pub const COLOR_ACCENT_BLUE: [u8; 4] = [0x0A, 0x84, 0xFF, 0xFF];
pub const COLOR_TINT_PURPLE: [u8; 4] = [0xBF, 0x5A, 0xF2, 0xFF];
pub const COLOR_TINT_PINK: [u8; 4] = [0xFF, 0x37, 0x5F, 0xFF];
pub const COLOR_TINT_ORANGE: [u8; 4] = [0xFF, 0x9F, 0x0A, 0xFF];
pub const COLOR_TINT_GREEN: [u8; 4] = [0x30, 0xD1, 0x58, 0xFF];
pub const COLOR_STATUS_WARN: [u8; 4] = [0xFF, 0xD6, 0x0A, 0xFF];
pub const COLOR_BADGE_RED: [u8; 4] = [0xFF, 0x45, 0x3A, 0xFF];
pub const COLOR_BADGE_RED_HC: [u8; 4] = [0xD9, 0x2B, 0x22, 0xFF];
pub const COLOR_FLYOUT_FILL: [u8; 4] = [0x1C, 0x1C, 0x22, 0x73];
pub const COLOR_MENUBAR_SOLID_DARK: [u8; 4] = [0x1C, 0x1C, 0x1F, 0xFF];
pub const COLOR_MENUBAR_SOLID_LIGHT: [u8; 4] = [0xF5, 0xF5, 0xF7, 0xFF];
pub const COLOR_GLASS_DARK_TINT: [u8; 4] = [0x24, 0x1F, 0x1C, 0x59];
pub const COLOR_GLASS_LIGHT_TINT: [u8; 4] = [0xF9, 0xF7, 0xF5, 0x59];
pub const COLOR_WIN10_FALLBACK_DARK: [u8; 4] = [0x24, 0x1F, 0x1C, 0xE0];
pub const COLOR_WIN10_FALLBACK_LIGHT: [u8; 4] = [0xF9, 0xF7, 0xF5, 0xE0];
pub const COLOR_WIN10_HAIRLINE_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x38]; // 0.22
pub const COLOR_WIN10_HAIRLINE_LIGHT: [u8; 4] = [0x00, 0x00, 0x00, 0x29]; // 0.16
pub const COLOR_SPECULAR_TOP_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x6B]; // 0.42
pub const COLOR_SPECULAR_TOP_LIGHT: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xC7]; // 0.78
pub const COLOR_DOT_DARK_IDLE: [u8; 4] = [0xF5, 0xF5, 0xF7, 0xFF];
pub const COLOR_DOT_LIGHT_IDLE: [u8; 4] = [0x1C, 0x1C, 0x1E, 0xFF];
pub const COLOR_DOT_FOCUSED: [u8; 4] = COLOR_ACCENT_BLUE;
pub const COLOR_INK_LIGHT_PRIMARY: [u8; 4] = [0xF5, 0xF5, 0xF7, 0xFF];
pub const COLOR_INK_LIGHT_SECONDARY: [u8; 4] = [0xAE, 0xAE, 0xB2, 0xFF];
pub const COLOR_INK_DARK_PRIMARY: [u8; 4] = [0x1C, 0x1C, 0x1E, 0xFF];

/// Windows 11 first RTM build number (`RtlGetVersion().dwBuildNumber >= 22000`).
pub const WIN11_MIN_BUILD: u32 = 22000;

/// Canonical active-filter banner text for System Tray Flyout (`DSG4-M03`, 68 chars).
pub const TRAY_FILTER_BANNER_TEXT: &str =
    "Filter Aktif: OneDrive Disembunyikan · topbar.cfg -> hide_onedrive=1";

// 58 Retained v2 Delta Tokens (consolidated in design-tokens.json v3.0.0; dsg4_sa4-token-rust-delta-spec.md §3)

/// 3-zone top menu bar running-app & right-zone tokens (`DSG4-M01`, `DSG4-M02`).
pub const MENUBAR_APP_ICON_DIP: f32 = 18.0;
pub const MENUBAR_APP_SLOT_W_DIP: f32 = 28.0;
pub const MENUBAR_APP_ICON_PAD_X_DIP: f32 = 5.0;
pub const MENUBAR_APP_ICON_Y_DIP: f32 = 5.0;
pub const MENUBAR_APP_GAP_DIP: f32 = 2.0;
pub const MENUBAR_APP_PITCH_DIP: f32 = 30.0;
pub const MENUBAR_ZONE_GAP_DIP: f32 = 12.0;
pub const MENUBAR_OVERFLOW_MIN_W_DIP: f32 = 30.0;
pub const MENUBAR_RUNNING_DOT_DIP: f32 = 3.0;
pub const MENUBAR_RUNNING_DOT_CY_DIP: f32 = 27.0;
pub const MENUBAR_APP_MINIMIZED_OPACITY: f32 = 0.84;
pub const MENUBAR_APP_MINIMIZED_ALPHA: u8 = 214; // 0xD6
pub const MENUBAR_POWER_GLYPH_DIP: f32 = 14.0;
pub const MENUBAR_POWER_SLOT_W_DIP: f32 = 32.0;
pub const MENUBAR_CHEVRON_SLOT_W_DIP: f32 = 29.0;
pub const MENUBAR_CC_SLOT_W_DIP: f32 = 35.0;
pub const MENUBAR_BAT_LOW_DOT_DIP: f32 = 5.0;
pub const MENUBAR_BAT_LOW_HALO_DIP: f32 = 1.0;

/// Flyout, TrayFly, Control Center, CalFly & PowerFly tokens (`D4`, `D5`, `D11`, `MD-05`).
pub const FLYOUT_TRAY_CELL_W_DIP: f32 = 56.0;
pub const FLYOUT_TRAY_CELL_H_DIP: f32 = 38.0;
pub const FLYOUT_TRAY_BANNER_H_DIP: f32 = 38.0;
pub const FLYOUT_CC_SLIDER_W_DIP: f32 = 269.0;
pub const FLYOUT_CAL_WIDTH_DIP: f32 = 306.0;
pub const FLYOUT_POWER_WIDTH_DIP: f32 = 216.0;
pub const FLYOUT_POWER_HEIGHT_DIP: f32 = 180.0;
pub const FLYOUT_POWER_PANEL_W_DIP: f32 = 190.0;
pub const FLYOUT_POWER_PANEL_H_DIP: f32 = 154.0;
pub const FLYOUT_POWER_PAD_DIP: f32 = 8.0;
pub const FLYOUT_POWER_ROW_H_DIP: f32 = 32.0;
pub const FLYOUT_POWER_ROW_R_DIP: f32 = 8.0;
pub const FLYOUT_POWER_DIV_SLOT_H_DIP: f32 = 10.0;
pub const FLYOUT_POWER_DIV_H_DIP: f32 = 1.0;
pub const FLYOUT_BORDER_COLOR: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x2A];
pub const FLYOUT_CC_TILE_RADIUS_DIP: f32 = 12.0;
pub const FLYOUT_CC_SLIDER_H_DIP: f32 = 26.0;
pub const FLYOUT_CC_SLIDER_R_DIP: f32 = 13.0;

/// Settings card height tokens (`DSG4-M09`).
pub const SETTINGS_LANG_CARD_H_DIP: f32 = 140.0;
pub const SETTINGS_MENUBAR_CARD_H_DIP: f32 = 420.0;
pub const SETTINGS_MENUBAR_BAT_ROW_H_DIP: f32 = 48.0;

/// Motion delta tokens (`ADR-03`, `DSG4-M04`).
pub const MOTION_GENIE_REDUCE_MIN_MS: u32 = 150;
pub const MOTION_GENIE_REDUCE_RES_MS: u32 = 134;
pub const MOTION_PANEL_OUT_MS: u32 = 140;

/// Semantic WCAG 2.2 AA & status color delta tokens (RGBA8 `[R, G, B, A]`).
pub const COLOR_CAL_WEEKDAY_INK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x80];
pub const COLOR_POWER_DIVIDER: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x1A];
pub const COLOR_ACCENT_BLUE_IDLE: [u8; 4] = [0x0A, 0x84, 0xFF, 0xD8];
pub const COLOR_ACCENT_BLUE_HOVER_HC: [u8; 4] = [0x00, 0x66, 0xCC, 0xFF];
pub const COLOR_INK_ON_ACCENT_DEEP: [u8; 4] = [0x05, 0x0C, 0x18, 0xFF];
pub const COLOR_NET_ETHERNET: [u8; 4] = COLOR_ACCENT_BLUE;
pub const COLOR_NET_LIMITED: [u8; 4] = COLOR_STATUS_WARN;
pub const COLOR_NET_LIMITED_ON: [u8; 4] = COLOR_INK_DARK_PRIMARY;
pub const COLOR_NET_DUAL_WIFI_ON: [u8; 4] = COLOR_TINT_GREEN;
pub const COLOR_NET_DUAL_WIFI_OFF: [u8; 4] = [0x63, 0x63, 0x66, 0xFF];
pub const COLOR_BAT_LOW_DOT_DARK: [u8; 4] = COLOR_BADGE_RED;
pub const COLOR_BAT_LOW_DOT_LIGHT: [u8; 4] = COLOR_BADGE_RED_HC;
pub const COLOR_POWER_DANGER: [u8; 4] = COLOR_BADGE_RED;
pub const COLOR_POWER_DANGER_HC: [u8; 4] = COLOR_BADGE_RED_HC;
pub const COLOR_POWER_DANGER_INK: [u8; 4] = [0xFF, 0xB4, 0xAE, 0xFF];
pub const COLOR_POWER_DANGER_HOVER_BG: [u8; 4] = [0x38, 0x1E, 0x21, 0xFF];

// 78 v3.0.0 Delta Tokens (dsg4_sa4-token-rust-delta-spec.md §4–§5: 77 explicit + ISLAND_SURFACE_H_DIP)

/// High Contrast Dark/Light tokens (`component.high_contrast`, `DSG4-M13`).
pub const HC_DETECTION_API: &str = "SPI_GETHIGHCONTRAST";
pub const HC_BORDER_WIDTH_DIP: f32 = 1.5;
pub const HC_FOCUS_RING_WIDTH_DIP: f32 = 2.0;
pub const COLOR_HC_DARK_BG: [u8; 4] = [0x00, 0x00, 0x00, 0xFF];
pub const COLOR_HC_DARK_FG: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xFF];
pub const COLOR_HC_DARK_FOCUS: [u8; 4] = [0xFF, 0xFF, 0x00, 0xFF];
pub const COLOR_HC_DARK_BORDER: [u8; 4] = [0x1A, 0xEB, 0xFF, 0xFF];
pub const COLOR_HC_LIGHT_BG: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xFF];
pub const COLOR_HC_LIGHT_FG: [u8; 4] = [0x00, 0x00, 0x00, 0xFF];
pub const COLOR_HC_LIGHT_FOCUS: [u8; 4] = [0x00, 0x00, 0x80, 0xFF];
pub const COLOR_HC_LIGHT_BORDER: [u8; 4] = [0x00, 0x00, 0x00, 0xFF];

/// Grouped Apps window tokens (`component.apps_window`, `DSG4-M10`–`DSG4-M12`).
pub const APPS_ESCAPE_STEPS: u8 = 3;
pub const APPS_WINDOW_MAX_WIDTH_DIP: f32 = 960.0;
pub const APPS_WINDOW_MAX_HEIGHT_DIP: f32 = 720.0;
pub const APPS_WINDOW_SAFE_INSET_DIP: f32 = 24.0;
pub const APPS_LIST_Y_DIP: f32 = 40.0;
pub const APPS_LIST_TOP_PAD_DIP: f32 = 4.0;
pub const APPS_LIST_BOTTOM_PAD_DIP: f32 = 12.0;
pub const APPS_SECTION_HEADER_H_DIP: f32 = 30.0;
pub const APPS_SECTION_GAP_DIP: f32 = 14.0;
pub const APPS_RECENT_GAP_DIP: f32 = 16.0;
pub const COLOR_APPS_FOCUS_RING_DARK: [u8; 4] = [0x8A, 0xC4, 0xFF, 0xFF];
pub const COLOR_APPS_FOCUS_RING_LIGHT: [u8; 4] = [0x00, 0x55, 0xB3, 0xFF];

/// Dynamic Island shell, geometry, fill & motion tokens (`component.dynamic_island`, `DSG4-M01`–`DSG4-M09`, `M14`).
pub const ISLAND_SHOULDER_DIP: f32 = 12.0;
pub const ISLAND_COLLAPSED_H_DIP: f32 = 30.0;
pub const ISLAND_COLLAPSED_R_DIP: f32 = 15.0;
pub const ISLAND_COLLAPSED_BODY_MIN_DIP: f32 = 148.0;
pub const ISLAND_COLLAPSED_BODY_NOM_DIP: f32 = 160.0;
pub const ISLAND_COLLAPSED_BODY_MAX_DIP: f32 = 176.0;
pub const ISLAND_COLLAPSED_PAD_X_DIP: f32 = 12.0;
pub const ISLAND_COLLAPSED_INDICATOR_W_DIP: f32 = 14.0;
pub const ISLAND_EXPANDED_OUTER_W_DIP: f32 = 416.0;
pub const ISLAND_EXPANDED_OUTER_H_DIP: f32 = 300.0;
pub const ISLAND_EXPANDED_BODY_W_DIP: f32 = 392.0;
pub const ISLAND_EXPANDED_R_DIP: f32 = 24.0;
pub const ISLAND_SHADOW_MARGIN_DIP: f32 = 16.0;
pub const ISLAND_HEADER_H_DIP: f32 = 30.0;
pub const ISLAND_TAB_STRIP_H_DIP: f32 = 30.0;
pub const ISLAND_TAB_ITEM_W_DIP: f32 = 87.0;
pub const ISLAND_TAB_GAP_DIP: f32 = 4.0;
pub const ISLAND_DIVIDER_H_DIP: f32 = 6.0;
pub const ISLAND_CONTENT_W_DIP: f32 = 360.0;
pub const ISLAND_CONTENT_H_DIP: f32 = 220.0;
pub const ISLAND_BOTTOM_PAD_DIP: f32 = 14.0;
pub const ISLAND_HWMON_CARD_W_DIP: f32 = 175.0;
pub const ISLAND_HWMON_CARD_H_DIP: f32 = 105.0;
pub const ISLAND_HWMON_GRID_GAP_DIP: f32 = 10.0;
pub const COLOR_ISLAND_FILL_DARK: [u8; 4] = [0x1C, 0x1C, 0x1F, 0xF2];
pub const COLOR_ISLAND_FILL_SOLID_DARK: [u8; 4] = [0x0B, 0x0B, 0x0E, 0xFF];
pub const COLOR_ISLAND_FILL_SOLID_LIGHT: [u8; 4] = [0x14, 0x14, 0x18, 0xFF];
pub const MOTION_ISLAND_EXPAND_MS: u32 = 220;
pub const MOTION_ISLAND_COLLAPSE_MS: u32 = 170;
pub const MOTION_ISLAND_REDUCE_FADE_MS: u32 = 150;
pub const ISLAND_ANTI_REOPEN_MS: u64 = 200;
pub const ISLAND_COLLAPSED_W_MIN_DIP: f32 = 172.0;
pub const ISLAND_COLLAPSED_W_NOM_DIP: f32 = 184.0;
pub const ISLAND_COLLAPSED_W_MAX_DIP: f32 = 200.0;

/// WCAG 2.2 AA remediation, Win10 fallback, shell & 4-tab sub-key tokens (`v3.0.0`).
pub const FOCUS_RING_WIDTH_DIP: f32 = 2.0;
pub const COLOR_APPS_EMPTY_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xB0];
pub const COLOR_APPS_EMPTY_LIGHT: [u8; 4] = [0x18, 0x1C, 0x24, 0xB0];
pub const COLOR_APPS_COUNT_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xB0];
pub const COLOR_APPS_COUNT_LIGHT: [u8; 4] = [0x18, 0x1C, 0x24, 0xB8];
pub const COLOR_APPS_FOCUS_FILL_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x24];
pub const COLOR_APPS_FOCUS_FILL_LIGHT: [u8; 4] = [0x18, 0x1C, 0x24, 0x24];
pub const COLOR_APPS_GLASS_DARK: [u8; 4] = [0x18, 0x1B, 0x20, 0x73];
pub const COLOR_APPS_GLASS_LIGHT: [u8; 4] = [0xF8, 0xF9, 0xFC, 0x6B];
pub const COLOR_WIN10_MUTED_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x98];
pub const COLOR_WIN10_MUTED_LIGHT: [u8; 4] = [0x18, 0x1C, 0x24, 0xB8];
pub const COLOR_ISLAND_TEXT_MUTED: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x98];
pub const COLOR_ISLAND_CAL_AWAY: [u8; 4] = [0x8A, 0xC4, 0xFF, 0xFF];
pub const COLOR_ISLAND_CTA_HOVER: [u8; 4] = [0x00, 0x55, 0xB3, 0xFF];
pub const COLOR_ISLAND_BAR_TRACK: [u8; 4] = [0x00, 0x00, 0x00, 0x73];
pub const ISLAND_BEZIER_KAPPA: f32 = 0.552_284_75;
pub const ISLAND_SURFACE_W_DIP: f32 = 448.0;
pub const ISLAND_SURFACE_H_DIP: f32 = 316.0;
pub const ISLAND_TAB_COUNT: usize = 4;
pub const ISLAND_BUFFER_DROP_IDLE_MS: u64 = 30_000;
pub const FLYOUT_CAL_RETIRED: bool = true;

// v3.1.0 Delta Tokens (ADR-001..ADR-008, CEO-DIR-2026-12-17-TRANSPARENT, M-D1..M-D8)

/// WCAG 2.2 linear relative luminance threshold & hysteresis (`semantic.a11y.wcag_luminance_*`).
pub const WCAG_LUMINANCE_EQ: f32 = 0.179_129;
pub const WCAG_LUMINANCE_HYSTERESIS: f32 = 0.03;
pub const WCAG_DARK_TEXT_ENTER_GT: f32 = 0.21;
pub const WCAG_LIGHT_TEXT_ENTER_LT: f32 = 0.15;

/// Top bar Liquid Glass capsule geometry, tints, specular/bevel & 1.0 DIP halo (`M-D1`, `M-D2`).
pub const MENUBAR_CAPSULE_Y_DIP: f32 = 1.0;
pub const MENUBAR_CAPSULE_H_DIP: f32 = 28.0;
pub const MENUBAR_CAPSULE_R_DIP: f32 = 8.0;
pub const MENUBAR_CAPSULE_PAD_X_DIP: f32 = 4.0;
pub const MENUBAR_CAPSULE_BORDER_W_DIP: f32 = 1.0;
pub const COLOR_MENUBAR_CAPSULE_DARK: [u8; 4] = [0x1C, 0x1C, 0x1F, 0x47];
pub const COLOR_MENUBAR_CAPSULE_LIGHT: [u8; 4] = [0xF5, 0xF5, 0xF7, 0x42];
pub const COLOR_MENUBAR_CAPSULE_LIGHT_MIN: [u8; 4] = [0xF5, 0xF5, 0xF7, 0x33];
pub const COLOR_MENUBAR_CAPSULE_BORDER_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x38];
pub const COLOR_MENUBAR_CAPSULE_BORDER_LIGHT: [u8; 4] = [0x00, 0x00, 0x00, 0x24];
pub const COLOR_MENUBAR_CAPSULE_SPEC_LIGHT: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x7A];
pub const COLOR_MENUBAR_CAPSULE_SPEC_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x66];
pub const COLOR_MENUBAR_CAPSULE_BEVEL_LIGHT: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x26];
pub const COLOR_MENUBAR_CAPSULE_BEVEL_DARK: [u8; 4] = [0x00, 0x00, 0x00, 0x33];
pub const COLOR_MENUBAR_HALO_DARK_INK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x73];
pub const COLOR_MENUBAR_HALO_LIGHT_INK: [u8; 4] = [0x00, 0x00, 0x00, 0x80];
pub const MENUBAR_HALO_RADIUS_DIP: f32 = 1.0;

/// Top bar left-zone running-apps tokens (`M-D2`, `ADV-02`).
pub const MENUBAR_APP_MINIMIZED_DOT_ALPHA: u8 = 214; // 0xD6
pub const COLOR_PILL_IDLE_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x0F];
pub const COLOR_PILL_IDLE_LIGHT: [u8; 4] = [0x00, 0x00, 0x00, 0x08];
pub const COLOR_PILL_MINIMIZED_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x1A];
pub const COLOR_PILL_MINIMIZED_LIGHT: [u8; 4] = [0x00, 0x00, 0x00, 0x10];
pub const COLOR_PILL_MINIMIZED_BORDER_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x66];
pub const COLOR_PILL_MINIMIZED_BORDER_LIGHT: [u8; 4] = [0x1C, 0x1C, 0x1E, 0x8C];
pub const MENUBAR_PILL_MINIMIZED_DASH_DIP: [f32; 2] = [2.0, 1.5];
pub const COLOR_DOT_FOCUSED_DARK_AA: [u8; 4] = [0x8A, 0xC4, 0xFF, 0xFF];
pub const COLOR_DOT_FOCUSED_LIGHT_AA: [u8; 4] = [0x00, 0x55, 0xB3, 0xFF];
pub const COLOR_DOT_ATTENTION_DARK_AA: [u8; 4] = [0xFF, 0x9F, 0x0A, 0xFF];
pub const COLOR_DOT_ATTENTION_LIGHT_AA: [u8; 4] = [0xA8, 0x4A, 0x00, 0xFF];
pub const COLOR_DOT_DARK_MINIMIZED_V31: [u8; 4] = [0xF5, 0xF5, 0xF7, 0xD6];
pub const COLOR_DOT_LIGHT_MINIMIZED_V31: [u8; 4] = [0x1C, 0x1C, 0x1E, 0xD6];
pub const COLOR_APP_OUTLINE_LIGHT: [u8; 4] = [0x1C, 0x1C, 0x1E, 0xB3];
pub const COLOR_APP_OUTLINE_DARK: [u8; 4] = [0x00, 0x00, 0x00, 0x59];
pub const COLOR_PILL_HC_DARK_FG_FILL: [u8; 4] = [0x00, 0x00, 0x00, 0xFF];
pub const COLOR_PILL_HC_DARK_FG_BORDER: [u8; 4] = [0x1A, 0xEB, 0xFF, 0xFF];
pub const COLOR_PILL_HC_LIGHT_FG_FILL: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xFF];
pub const COLOR_PILL_HC_LIGHT_FG_BORDER: [u8; 4] = [0x00, 0x00, 0x80, 0xFF];
pub const COLOR_OVERFLOW_FILL_LIGHT: [u8; 4] = [0x00, 0x00, 0x00, 0x10];
pub const COLOR_OVERFLOW_FILL_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x1A];
pub const COLOR_OVERFLOW_BORDER_LIGHT: [u8; 4] = [0x1C, 0x1C, 0x1E, 0x8C];
pub const COLOR_OVERFLOW_BORDER_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x66];

/// Top bar right-zone vector `min3` geometry & focus tokens (`M-D1`).
pub const MENUBAR_VECTOR_GRID_DIP: f32 = 16.0;
pub const MENUBAR_STROKE_REF_DIP: f32 = 1.5;
pub const MENUBAR_CHEVRON_STROKE_DIP: f32 = 2.0;
pub const MENUBAR_CC_STROKE_DIP: f32 = 1.2;
pub const MENUBAR_POWER_STROKE_DIP: f32 = 1.6;
pub const MENUBAR_MAX_INK_RATIO_VS_CHEVRON: f32 = 2.5;
pub const COLOR_RIGHT_FOCUS_FILL_LIGHT: [u8; 4] = [0x18, 0x1C, 0x24, 0x24];
pub const COLOR_RIGHT_FOCUS_FILL_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x24];
pub const COLOR_RIGHT_FOCUS_RING_LIGHT: [u8; 4] = [0x00, 0x55, 0xB3, 0xFF];
pub const COLOR_RIGHT_FOCUS_RING_DARK: [u8; 4] = [0x8A, 0xC4, 0xFF, 0xFF];

/// Dock auto-hide edge handle & 42% Liquid Glass fallback tokens (`M-D3a`, `M-D3b`, `ADR-003`, `ADV-05`).
pub const DOCK_STARTUP_PEEK_GRACE_MS: u32 = 2000;
pub const DOCK_AUTO_HIDE_TRIGGER_MIN_PX: i32 = 4;
pub const DOCK_EDGE_HANDLE_W_DIP: f32 = 96.0;
pub const DOCK_EDGE_HANDLE_H_DIP: f32 = 2.0;
pub const DOCK_EDGE_HANDLE_R_DIP: f32 = 1.0;
pub const DOCK_EDGE_HANDLE_BOTTOM_DIP: f32 = 2.0;
pub const DOCK_EDGE_POLL_IDLE_MS: u32 = 60;
pub const DOCK_EDGE_POLL_NEAR_MS: u32 = 32;
pub const COLOR_DOCK_EDGE_DARK_FILL: [u8; 4] = [0xF5, 0xF5, 0xF7, 0xFF];
pub const COLOR_DOCK_EDGE_DARK_HALO: [u8; 4] = [0x1C, 0x1C, 0x1F, 0xCC];
pub const COLOR_DOCK_EDGE_LIGHT_FILL: [u8; 4] = [0x1C, 0x1C, 0x1E, 0xFF];
pub const COLOR_DOCK_EDGE_LIGHT_HALO: [u8; 4] = [0xF5, 0xF5, 0xF7, 0xCC];
pub const COLOR_DOCK_EDGE_HOVER_FILL: [u8; 4] = [0x8A, 0xC4, 0xFF, 0xFF];
pub const COLOR_DOCK_EDGE_HOVER_HALO: [u8; 4] = [0x1C, 0x1C, 0x1F, 0xE6];
pub const COLOR_DOCK_FALLBACK_LIQUID_DARK: [u8; 4] = [0x24, 0x1F, 0x1C, 0x6B];
pub const COLOR_DOCK_FALLBACK_LIQUID_LIGHT: [u8; 4] = [0xF9, 0xF7, 0xF5, 0x6B];
pub const COLOR_DOCK_FALLBACK_HAIRLINE_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x4D];
pub const COLOR_DOCK_FALLBACK_HAIRLINE_LIGHT: [u8; 4] = [0x00, 0x00, 0x00, 0x2E];
pub const COLOR_DOCK_FALLBACK_SPEC_DARK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x66];
pub const COLOR_DOCK_FALLBACK_SPEC_LIGHT: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x80];
pub const DOCK_PRESERVE_ASYNC_FROST_WHEN_WGC_OFF: bool = true;

/// Dynamic Island async-state timeouts & surface tokens (`M-D4`, consumed by `SA1`/`SA4`).
pub const ISLAND_TIMEOUT_MEDIA_MS: u32 = 3000;
pub const ISLAND_TIMEOUT_NOTIF_MS: u32 = 3000;
pub const ISLAND_TIMEOUT_WMI_MS: u32 = 3000;
pub const ISLAND_TIMEOUT_RADIO_MS: u32 = 5000;
pub const ISLAND_TIMEOUT_WIFI_SCAN_MS: u32 = 10_000;
pub const ISLAND_TIMEOUT_WIFI_CONN_MS: u32 = 15_000;
pub const COLOR_ISLAND_SKELETON_FILL: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x26];
pub const COLOR_ISLAND_SKELETON_HIGHLIGHT: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x3D];
pub const COLOR_ISLAND_SKELETON_BORDER: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x59];
pub const ISLAND_SKELETON_RADIUS_DIP: f32 = 6.0;
pub const COLOR_ISLAND_SPINNER_ARC: [u8; 4] = [0x8A, 0xC4, 0xFF, 0xFF];
pub const COLOR_ISLAND_SPINNER_TRACK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x26];
pub const ISLAND_SPINNER_SIZE_DIP: f32 = 18.0;
pub const ISLAND_SPINNER_STROKE_DIP: f32 = 2.0;
pub const COLOR_ISLAND_TIMEOUT_BG: [u8; 4] = [0x36, 0x2B, 0x0C, 0xFF];
pub const COLOR_ISLAND_TIMEOUT_BORDER: [u8; 4] = [0xFF, 0xD6, 0x0A, 0xA6];
pub const COLOR_ISLAND_TIMEOUT_TITLE: [u8; 4] = [0xFF, 0xE6, 0x6D, 0xFF];
pub const COLOR_ISLAND_UNAVAIL_BG: [u8; 4] = [0x16, 0x26, 0x38, 0xFF];
pub const COLOR_ISLAND_UNAVAIL_BORDER: [u8; 4] = [0x3B, 0x9E, 0xFF, 0xFF];
pub const COLOR_ISLAND_UNAVAIL_TITLE: [u8; 4] = [0xE8, 0xF2, 0xFF, 0xFF];
pub const COLOR_ISLAND_UNAVAIL_BODY: [u8; 4] = [0x9A, 0xCC, 0xFF, 0xFF];
pub const COLOR_ISLAND_RETRY_FILL: [u8; 4] = [0x00, 0x66, 0xCC, 0xFF];
pub const COLOR_ISLAND_RETRY_HOVER_FILL: [u8; 4] = [0x00, 0x55, 0xB3, 0xFF];
pub const COLOR_ISLAND_RETRY_INK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xFF];
pub const ISLAND_ASYNC_CARD_RADIUS_DIP: f32 = 10.0;

/// PowerFly non-modal inline confirmation & status AA tokens (`M-D8`, `ADV-03`, consumed by `SA1`/`SA4`).
pub const POWER_INLINE_BTN_W_DIP: f32 = 79.0;
pub const POWER_INLINE_BTN_H_DIP: f32 = 32.0;
pub const POWER_INLINE_BTN_R_DIP: f32 = 8.0;
pub const POWER_INLINE_BTN_GAP_DIP: f32 = 8.0;
pub const POWER_INLINE_DEFAULT_FOCUS: &str = "cancel";
pub const COLOR_POWER_INLINE_CANCEL_FILL: [u8; 4] = [0x2E, 0x2E, 0x35, 0xFF];
pub const COLOR_POWER_INLINE_CANCEL_HOVER: [u8; 4] = [0x38, 0x38, 0x42, 0xFF];
pub const COLOR_POWER_INLINE_CANCEL_BORDER: [u8; 4] = [0x76, 0x76, 0x84, 0xFF];
pub const COLOR_POWER_INLINE_DANGER_FILL: [u8; 4] = [0xD9, 0x2B, 0x22, 0xFF];
pub const COLOR_POWER_INLINE_DANGER_HOVER: [u8; 4] = [0xB8, 0x1F, 0x18, 0xFF];
pub const COLOR_POWER_INLINE_DANGER_INK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xFF];
pub const COLOR_POWER_INLINE_ERROR_BG: [u8; 4] = [0x38, 0x1E, 0x21, 0xFF];
pub const COLOR_POWER_INLINE_ERROR_BORDER: [u8; 4] = [0xFF, 0x45, 0x3A, 0xFF];
pub const COLOR_POWER_INLINE_ERROR_TITLE: [u8; 4] = [0xFF, 0xB4, 0xAE, 0xFF];
pub const COLOR_POWER_INLINE_RETRY_FILL: [u8; 4] = [0x00, 0x66, 0xCC, 0xFF];
pub const COLOR_POWER_INLINE_FOCUS_RING: [u8; 4] = [0x8A, 0xC4, 0xFF, 0xFF];
pub const COLOR_DANGER_TEXT_ON_PANEL: [u8; 4] = [0xFF, 0x69, 0x61, 0xFF];
pub const COLOR_AMBER_INK_OPAQUE: [u8; 4] = [0xFF, 0xD6, 0x8A, 0xFF];

/// Settings Diagnostics & Watchdog tokens (`M-D8`, `ADR-001`, consumed by `SA1`/`SA4`).
pub const SETTINGS_DIAG_PANE_INDEX: usize = 1;
pub const SETTINGS_DIAG_CARD_RECT_DIP: [f32; 4] = [232.0, 562.0, 620.0, 76.0];
pub const SETTINGS_DIAG_CARD_RADIUS_DIP: f32 = 12.0;
pub const SETTINGS_DIAG_BTN_H_DIP: f32 = 28.0;
pub const SETTINGS_DIAG_BTN_R_DIP: f32 = 7.0;
pub const SETTINGS_DIAG_ENV_KEY: &str = "MACDOCK_DIAG";
pub const COLOR_SETTINGS_DIAG_CARD_BG: [u8; 4] = [0x24, 0x24, 0x29, 0xFF];
pub const COLOR_SETTINGS_DIAG_CARD_BORDER: [u8; 4] = [0x3A, 0x3A, 0x42, 0xFF];
pub const COLOR_SETTINGS_DIAG_SUBTITLE_INK: [u8; 4] = [0xB2, 0xB2, 0xBC, 0xFF];
pub const COLOR_SETTINGS_DIAG_OK_BG: [u8; 4] = [0x18, 0x30, 0x22, 0xFF];
pub const COLOR_SETTINGS_DIAG_OK_BORDER: [u8; 4] = [0x30, 0xD1, 0x58, 0xA6];
pub const COLOR_SETTINGS_DIAG_OK_INK: [u8; 4] = [0x7B, 0xF0, 0x9B, 0xFF];
pub const COLOR_SETTINGS_DIAG_WARN_BG: [u8; 4] = [0x36, 0x2B, 0x0C, 0xFF];
pub const COLOR_SETTINGS_DIAG_WARN_BORDER: [u8; 4] = [0xFF, 0xD6, 0x0A, 0xA6];
pub const COLOR_SETTINGS_DIAG_WARN_INK: [u8; 4] = [0xFF, 0xE6, 0x6D, 0xFF];
pub const COLOR_SETTINGS_DIAG_ERR_BG: [u8; 4] = [0x38, 0x1E, 0x21, 0xFF];
pub const COLOR_SETTINGS_DIAG_ERR_BORDER: [u8; 4] = [0xFF, 0x45, 0x3A, 0xB3];
pub const COLOR_SETTINGS_DIAG_ERR_INK: [u8; 4] = [0xFF, 0xB4, 0xAE, 0xFF];
pub const COLOR_SETTINGS_DIAG_LOAD_BG: [u8; 4] = [0x1C, 0x27, 0x36, 0xFF];
pub const COLOR_SETTINGS_DIAG_LOAD_BORDER: [u8; 4] = [0x3B, 0x9E, 0xFF, 0xA6];
pub const COLOR_SETTINGS_DIAG_LOAD_INK: [u8; 4] = [0x9A, 0xCC, 0xFF, 0xFF];
pub const COLOR_SETTINGS_DIAG_BTN_BG: [u8; 4] = [0x2E, 0x2E, 0x35, 0xFF];
pub const COLOR_SETTINGS_DIAG_BTN_HOVER: [u8; 4] = [0x38, 0x38, 0x42, 0xFF];
pub const COLOR_SETTINGS_DIAG_BTN_BORDER: [u8; 4] = [0x76, 0x76, 0x84, 0xFF];
pub const COLOR_SETTINGS_DIAG_BTN_INK: [u8; 4] = [0xF5, 0xF5, 0xF7, 0xFF];
pub const HANG_BREADCRUMB_SLOTS: usize = 16;
pub const HANG_PING_TIMEOUT_MS: u32 = 1500;
pub const HANG_STARTUP_THRESHOLD_MS: u32 = 8000;
pub const HANG_DUMP_COOLDOWN_S: u32 = 60;
pub const CLICK_TRACE_RING_SLOTS: usize = 256;
pub const RESHELL_MAX_RESTARTS: u32 = 3;

// v3.1.0 Pure-Rust Shared Runtime Helpers (WCAG 2.2, BGRA, Vector min3, Dock Fallback & Icon Cache)

/// Converts an RGBA8 design token `[R, G, B, A]` into premultiplied BGRA bytes `[Bp, Gp, Rp, A]`
/// matching Windows 32-bpp DIB `Surface` layout (`pm(ch, a) = (ch * a + 127) / 255`).
pub const fn rgba8_to_bgra_premultiplied(rgba: [u8; 4]) -> [u8; 4] {
    let a = rgba[3] as u16;
    let bp = ((rgba[2] as u16 * a + 127) / 255) as u8;
    let gp = ((rgba[1] as u16 * a + 127) / 255) as u8;
    let rp = ((rgba[0] as u16 * a + 127) / 255) as u8;
    [bp, gp, rp, rgba[3]]
}

/// Converts an RGBA8 token `[R, G, B, A]` into a `tiny_skia::Color` with `R <-> B` swapped for
/// Windows 32-bpp BGRA DIB surfaces.
pub fn rgba8_to_bgra_color(rgba: [u8; 4]) -> Color {
    Color::from_rgba8(rgba[2], rgba[1], rgba[0], rgba[3])
}

/// Converts an RGBA8 token `[R, G, B, _]` with an overridden alpha byte into a BGRA-swapped `Color`.
pub fn rgba8_to_bgra_color_alpha(rgba: [u8; 4], alpha: u8) -> Color {
    Color::from_rgba8(rgba[2], rgba[1], rgba[0], alpha)
}

/// Exact WCAG 2.2 sRGB channel linearization (`c <= 0.04045 ? c/12.92 : ((c+0.055)/1.055)^2.4`).
pub fn srgb_channel_linear(u: u8) -> f64 {
    let c = u as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Exact WCAG 2.2 relative luminance `L = 0.2126*R + 0.7152*G + 0.0722*B` in `[0.0, 1.0]`.
pub fn wcag_relative_luminance_rgb(r: u8, g: u8, b: u8) -> f64 {
    0.2126 * srgb_channel_linear(r)
        + 0.7152 * srgb_channel_linear(g)
        + 0.0722 * srgb_channel_linear(b)
}

/// Decides `dark_text` for a top-bar zone using WCAG 2.2 linear luminance with hysteresis
/// (`> 0.21` enters dark ink, `< 0.15` enters light ink, otherwise preserves `prev` or splits at `L_eq`).
pub fn wcag_zone_dark_text_hysteresis(luma: f64, prev: Option<bool>) -> bool {
    if luma > WCAG_DARK_TEXT_ENTER_GT as f64 {
        true
    } else if luma < WCAG_LIGHT_TEXT_ENTER_LT as f64 {
        false
    } else {
        prev.unwrap_or(luma >= WCAG_LUMINANCE_EQ as f64)
    }
}

/// Computes mean WCAG 2.2 linear relative luminance over `[x0..x1, y0..y1]` of a BGRA pixel buffer
/// (`d[0]=B, d[1]=G, d[2]=R`).
pub fn wcag_sample_bgra_zone_luma(
    bgra: &[u8],
    width: usize,
    height: usize,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
) -> Option<f64> {
    if width == 0 || height == 0 || bgra.len() < width.saturating_mul(height).saturating_mul(4) {
        return None;
    }
    let sx0 = x0.min(width);
    let sx1 = x1.min(width);
    let sy0 = y0.min(height);
    let sy1 = y1.min(height);
    if sx0 >= sx1 || sy0 >= sy1 {
        return None;
    }
    let step_x = if sx1 - sx0 >= 8 { 4 } else { 1 };
    let step_y = if sy1 - sy0 >= 4 { 2 } else { 1 };
    let (mut sum, mut n) = (0.0f64, 0u64);
    let mut y = sy0;
    while y < sy1 {
        let mut x = sx0;
        while x < sx1 {
            let i = (y * width + x) * 4;
            let (b, g, r) = (bgra[i], bgra[i + 1], bgra[i + 2]);
            sum += wcag_relative_luminance_rgb(r, g, b);
            n += 1;
            x += step_x;
        }
        y += step_y;
    }
    (n > 0).then(|| sum / n as f64)
}

/// Computes mean straight `[R, G, B]` over `[x0..x1, y0..y1]` of a BGRA pixel buffer.
pub fn sample_bgra_zone_mean_rgb(
    bgra: &[u8],
    width: usize,
    height: usize,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
) -> Option<[u8; 3]> {
    if width == 0 || height == 0 || bgra.len() < width.saturating_mul(height).saturating_mul(4) {
        return None;
    }
    let sx0 = x0.min(width);
    let sx1 = x1.min(width);
    let sy0 = y0.min(height);
    let sy1 = y1.min(height);
    if sx0 >= sx1 || sy0 >= sy1 {
        return None;
    }
    let step_x = if sx1 - sx0 >= 8 { 4 } else { 1 };
    let step_y = if sy1 - sy0 >= 4 { 2 } else { 1 };
    let (mut sr, mut sg, mut sb, mut n) = (0u64, 0u64, 0u64, 0u64);
    let mut y = sy0;
    while y < sy1 {
        let mut x = sx0;
        while x < sx1 {
            let i = (y * width + x) * 4;
            sb += bgra[i] as u64;
            sg += bgra[i + 1] as u64;
            sr += bgra[i + 2] as u64;
            n += 1;
            x += step_x;
        }
        y += step_y;
    }
    (n > 0).then(|| [(sr / n) as u8, (sg / n) as u8, (sb / n) as u8])
}

/// Physical-pixel auto-hide bottom trigger strip height (`ADR-003`, `max(4, round(3.0 * scale))`).
pub fn auto_hide_trigger_px(scale: f64) -> i32 {
    let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    ((DOCK_AUTO_HIDE_TRIGGER_DIP as f64 * s).round() as i32).max(DOCK_AUTO_HIDE_TRIGGER_MIN_PX)
}

/// Physical-pixel near-bottom band height used to switch `TIMER_EDGE` from `60 ms` to `32 ms`.
pub fn auto_hide_near_band_px(scale: f64) -> i32 {
    let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    ((32.0 * s).round() as i32).max(auto_hide_trigger_px(s) * 4)
}

/// Source-over composites a straight RGBA8 foreground color over an opaque RGB background.
pub fn source_over_rgb_rgba8(fg_rgba: [u8; 4], bg_rgb: [u8; 3]) -> [u8; 3] {
    let a = fg_rgba[3] as f64 / 255.0;
    let inv = 1.0 - a;
    let mix = |f: u8, b: u8| ((a * f as f64 + inv * b as f64).round().clamp(0.0, 255.0)) as u8;
    [
        mix(fg_rgba[0], bg_rgb[0]),
        mix(fg_rgba[1], bg_rgb[1]),
        mix(fg_rgba[2], bg_rgb[2]),
    ]
}

/// Determines whether a dock running dot should use dark ink (`#1C1C1E`) over BGRA `surface_bgra`,
/// mitigating `ADV-05` when the 42% transparent fallback plate renders without `glass_layer`/`frost`.
pub fn dot_dark_on_with_fallback(
    surface_bgra: &[u8],
    dims: (usize, usize),
    center: (i32, i32),
    radius: i32,
    fallback_wall_rgb: Option<[u8; 3]>,
    fallback_plate_rgba: Option<[u8; 4]>,
) -> bool {
    if let (Some(plate), Some(wall)) = (fallback_plate_rgba, fallback_wall_rgb) {
        let comp = source_over_rgb_rgba8(plate, wall);
        return wcag_relative_luminance_rgb(comp[0], comp[1], comp[2]) >= WCAG_LUMINANCE_EQ as f64;
    }
    let (width, height) = dims;
    let (cx, cy) = center;
    let (w, h) = (width as i32, height as i32);
    if w > 0 && h > 0 && surface_bgra.len() >= width.saturating_mul(height).saturating_mul(4) {
        let (mut luma_sum, mut n) = (0.0f64, 0u64);
        for y in (cy - radius).max(0)..=(cy + radius).min(h - 1) {
            for x in (cx - radius).max(0)..=(cx + radius).min(w - 1) {
                let i = (y * w + x) as usize * 4;
                let a = surface_bgra[i + 3] as f64;
                if a >= 128.0 {
                    let b = ((surface_bgra[i] as f64 / a) * 255.0).round().clamp(0.0, 255.0) as u8;
                    let g = ((surface_bgra[i + 1] as f64 / a) * 255.0).round().clamp(0.0, 255.0) as u8;
                    let r = ((surface_bgra[i + 2] as f64 / a) * 255.0).round().clamp(0.0, 255.0) as u8;
                    luma_sum += wcag_relative_luminance_rgb(r, g, b);
                    n += 1;
                }
            }
        }
        if n > 0 {
            return (luma_sum / n as f64) >= WCAG_LUMINANCE_EQ as f64;
        }
    }
    fallback_wall_rgb
        .map(|rgb| wcag_relative_luminance_rgb(rgb[0], rgb[1], rgb[2]) >= WCAG_LUMINANCE_EQ as f64)
        .unwrap_or(false)
}

/// Returns `true` if every pixel in `pm` has `alpha == 0` (blank icon rejection for `ADR-003`).
pub fn pixmap_is_all_alpha_zero(pm: &Pixmap) -> bool {
    pm.data().as_chunks::<4>().0.iter().all(|px| px[3] == 0)
}

/// TTL-bounded negative icon cache (`5 s` cooldown, max `3` retries per key, `ADR-003`).
#[derive(Clone, Debug, Default)]
pub struct NegativeIconCache {
    entries: HashMap<String, (u8, u64)>,
}

impl NegativeIconCache {
    pub const TTL_MS: u64 = 5_000;
    pub const MAX_RETRIES: u8 = 3;

    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` when icon extraction for `key` should currently be skipped (within TTL or exhausted).
    pub fn should_skip(&self, key: &str, now_ms: u64) -> bool {
        let Some(&(failures, last_fail_ms)) = self.entries.get(key) else {
            return false;
        };
        failures >= Self::MAX_RETRIES || now_ms.saturating_sub(last_fail_ms) < Self::TTL_MS
    }

    /// Records a failed extraction attempt at `now_ms`.
    pub fn record_failure(&mut self, key: String, now_ms: u64) {
        let entry = self.entries.entry(key).or_insert((0, now_ms));
        entry.0 = entry.0.saturating_add(1).min(Self::MAX_RETRIES);
        entry.1 = now_ms;
    }

    /// Clears negative state after a successful extraction.
    pub fn clear(&mut self, key: &str) {
        self.entries.remove(key);
    }

    /// Current failure count for `key` (`0` if absent).
    pub fn failures(&self, key: &str) -> u8 {
        self.entries.get(key).map(|&(f, _)| f).unwrap_or(0)
    }
}

/// Draws a rounded-rectangle path on `[x, y, w, h]` with radius `r` in physical coordinates.
fn vector_rrect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = r * ISLAND_BEZIER_KAPPA;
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

/// Pure `tiny-skia` vector renderer for top-bar `Chevron` (`M-D1`, `16×16` DIP grid, stroke `2.0`, halo `3.4`).
pub fn draw_topbar_vector_chevron(
    pm: &mut Pixmap,
    ox: f32,
    oy: f32,
    dpi: f32,
    ink: Color,
    halo: Option<Color>,
) {
    let mut pb = PathBuilder::new();
    pb.move_to((ox + 1.0) * dpi, (oy + 11.75) * dpi);
    pb.line_to((ox + 8.0) * dpi, (oy + 3.75) * dpi);
    pb.line_to((ox + 15.0) * dpi, (oy + 11.75) * dpi);
    let Some(path) = pb.finish() else { return };
    if let Some(hc) = halo {
        let mut hp = Paint { anti_alias: true, ..Default::default() };
        hp.set_color(hc);
        let hs = Stroke {
            width: 3.4 * dpi,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        pm.stroke_path(&path, &hp, &hs, Transform::identity(), None);
    }
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    paint.set_color(ink);
    let stroke = Stroke {
        width: MENUBAR_CHEVRON_STROKE_DIP * dpi,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

/// Pure `tiny-skia` vector renderer for top-bar `Cc` (`M-D1`, `16×16` DIP grid, stroke `1.2`, halo `2.5`).
pub fn draw_topbar_vector_cc(
    pm: &mut Pixmap,
    ox: f32,
    oy: f32,
    dpi: f32,
    ink: Color,
    halo: Option<Color>,
) {
    let pills = [
        (1.1f32, 1.9f32, 13.8f32, 4.5f32, 2.25f32, 3.85f32, 4.15f32),
        (1.1f32, 9.6f32, 13.8f32, 4.5f32, 2.25f32, 12.15f32, 11.85f32),
    ];
    let mut ink_paint = Paint { anti_alias: true, ..Default::default() };
    ink_paint.set_color(ink);
    let ink_stroke = Stroke {
        width: MENUBAR_CC_STROKE_DIP * dpi,
        ..Default::default()
    };
    let halo_paint = halo.map(|hc| {
        let mut p = Paint { anti_alias: true, ..Default::default() };
        p.set_color(hc);
        p
    });
    let halo_stroke = Stroke {
        width: 2.5 * dpi,
        ..Default::default()
    };
    for (px, py, pw, ph, pr, kx, ky) in pills {
        if let Some(p) = vector_rrect_path((ox + px) * dpi, (oy + py) * dpi, pw * dpi, ph * dpi, pr * dpi) {
            if let Some(ref hp) = halo_paint {
                pm.stroke_path(&p, hp, &halo_stroke, Transform::identity(), None);
            }
            pm.stroke_path(&p, &ink_paint, &ink_stroke, Transform::identity(), None);
        }
        if let Some(knob) = PathBuilder::from_circle((ox + kx) * dpi, (oy + ky) * dpi, 1.4 * dpi) {
            pm.fill_path(&knob, &ink_paint, FillRule::Winding, Transform::identity(), None);
        }
    }
}

/// Pure `tiny-skia` vector renderer for top-bar `Power` (`M-D1`, `16×16` DIP grid, stroke `1.6`, halo `3.0`).
pub fn draw_topbar_vector_power(
    pm: &mut Pixmap,
    ox: f32,
    oy: f32,
    dpi: f32,
    ink: Color,
    halo: Option<Color>,
) {
    let mut pb = PathBuilder::new();
    pb.move_to((ox + 12.0659) * dpi, (oy + 4.8841) * dpi);
    pb.cubic_to(
        (ox + 14.3114) * dpi, (oy + 7.1297) * dpi,
        (ox + 14.3114) * dpi, (oy + 10.7703) * dpi,
        (ox + 12.0659) * dpi, (oy + 13.0159) * dpi,
    );
    pb.cubic_to(
        (ox + 9.8203) * dpi, (oy + 15.2614) * dpi,
        (ox + 6.1797) * dpi, (oy + 15.2614) * dpi,
        (ox + 3.9341) * dpi, (oy + 13.0159) * dpi,
    );
    pb.cubic_to(
        (ox + 1.6886) * dpi, (oy + 10.7703) * dpi,
        (ox + 1.6886) * dpi, (oy + 7.1297) * dpi,
        (ox + 3.9341) * dpi, (oy + 4.8841) * dpi,
    );
    pb.move_to((ox + 8.0) * dpi, (oy + 1.25) * dpi);
    pb.line_to((ox + 8.0) * dpi, (oy + 7.35) * dpi);
    let Some(path) = pb.finish() else { return };
    if let Some(hc) = halo {
        let mut hp = Paint { anti_alias: true, ..Default::default() };
        hp.set_color(hc);
        let hs = Stroke {
            width: 3.0 * dpi,
            line_cap: LineCap::Round,
            ..Default::default()
        };
        pm.stroke_path(&path, &hp, &hs, Transform::identity(), None);
    }
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    paint.set_color(ink);
    let stroke = Stroke {
        width: MENUBAR_POWER_STROKE_DIP * dpi,
        line_cap: LineCap::Round,
        ..Default::default()
    };
    pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

/// Pure `tiny-skia` vector renderer for top-bar fallback app icon (`U+E737`, `M-D2`, `16×16` DIP grid).
pub fn draw_topbar_vector_fallback_window(
    pm: &mut Pixmap,
    ox: f32,
    oy: f32,
    dpi: f32,
    ink: Color,
    halo: Option<Color>,
) {
    let frame = vector_rrect_path(
        (ox + 1.75) * dpi,
        (oy + 2.25) * dpi,
        12.5 * dpi,
        11.5 * dpi,
        2.25 * dpi,
    );
    let mut tb = PathBuilder::new();
    tb.move_to((ox + 1.75) * dpi, (oy + 5.75) * dpi);
    tb.line_to((ox + 14.25) * dpi, (oy + 5.75) * dpi);
    let titlebar = tb.finish();

    if let Some(hc) = halo {
        let mut hp = Paint { anti_alias: true, ..Default::default() };
        hp.set_color(hc);
        if let Some(ref f) = frame {
            let hs = Stroke {
                width: 2.7 * dpi,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            pm.stroke_path(f, &hp, &hs, Transform::identity(), None);
        }
    }
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    paint.set_color(ink);
    if let Some(ref f) = frame {
        let fs = Stroke {
            width: 1.5 * dpi,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        pm.stroke_path(f, &paint, &fs, Transform::identity(), None);
    }
    if let Some(ref t) = titlebar {
        let ts = Stroke {
            width: 1.25 * dpi,
            line_cap: LineCap::Round,
            ..Default::default()
        };
        pm.stroke_path(t, &paint, &ts, Transform::identity(), None);
    }
    for cx in [4.0f32, 6.0f32] {
        if let Some(dot) = PathBuilder::from_circle((ox + cx) * dpi, (oy + 4.0) * dpi, 0.65 * dpi) {
            pm.fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }
}

// Cosine Magnification, Squircle & Multi-DPI Math

/// Cosine-bell magnification curve:
/// `S(d) = S0 * [1 + (M - 1) * 0.5 * (1 + cos(pi * d / R))]` for `|d| < R`, else `S0`.
pub fn magnified_icon_size_dip(
    dist_icons: f32,
    base_size_dip: f32,
    magnify: f32,
    radius_icons: f32,
) -> f32 {
    let d = dist_icons.abs();
    let m = magnify.clamp(DOCK_MAGNIFY_MIN, DOCK_MAGNIFY_MAX);
    if radius_icons <= 0.0 || d >= radius_icons || m <= 1.0 {
        return base_size_dip;
    }
    let bell = 0.5 * (1.0 + (std::f32::consts::PI * d / radius_icons).cos());
    base_size_dip * (1.0 + (m - 1.0) * bell)
}

/// Squircle continuous corner radius (`r = 0.2237 * S`).
pub fn squircle_radius_dip(icon_size_dip: f32) -> f32 {
    icon_size_dip * DOCK_SQUIRCLE_RATIO
}

/// Deterministic `PER_MONITOR_AWARE_V2` DIP-to-physical-px conversion (`round(dip * dpi / 96.0)`).
pub fn dip_to_px(dip: f32, dpi: u32) -> u32 {
    (dip * (dpi as f32 / 96.0)).round().max(0.0) as u32
}

/// Crisp pixel-aligned hairline stroke width (never `< 1.0` physical px).
pub fn hairline_px(scale_factor: f32) -> f32 {
    scale_factor.max(1.0)
}

/// Architectural invariant: Menu Bar exists ONLY on the primary monitor.
pub const fn monitor_has_menubar(is_primary: bool) -> bool {
    is_primary && MENUBAR_PRIMARY_MONITOR_ONLY
}

// Windows 10 Graceful Visual Fallback Policy (DSG4-M10)

/// Resolved dock glass material tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassTier {
    /// Windows 11 (build >= 22000) with borderless WGC Live Glass active.
    Win11LiveGlass,
    /// Windows 10 (build < 22000) or `NO_BORDERLESS` graceful frosted fallback (0 yellow border).
    Win10FrostedFallback,
}

/// Concrete glass surface parameters applied by `dock.rs` and `backdrop.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlassSurfaceSpec {
    pub tier: GlassTier,
    pub live_glass: bool,
    pub wgc_enabled: bool,
    pub fill_rgba: [u8; 4],
    pub hairline_rgba: [u8; 4],
    pub yellow_border_possible: bool,
}

/// Resolves whether Live Glass (WGC) or Win10 Frosted Fallback (`#241F1CE0` / `#F9F7F5E0`) applies.
pub const fn resolve_glass_surface(
    os_build: u32,
    no_borderless: bool,
    dark_mode: bool,
) -> GlassSurfaceSpec {
    if os_build < WIN11_MIN_BUILD || no_borderless {
        GlassSurfaceSpec {
            tier: GlassTier::Win10FrostedFallback,
            live_glass: false,
            wgc_enabled: false,
            fill_rgba: if dark_mode {
                COLOR_WIN10_FALLBACK_DARK
            } else {
                COLOR_WIN10_FALLBACK_LIGHT
            },
            hairline_rgba: if dark_mode {
                COLOR_WIN10_HAIRLINE_DARK
            } else {
                COLOR_WIN10_HAIRLINE_LIGHT
            },
            yellow_border_possible: false,
        }
    } else {
        GlassSurfaceSpec {
            tier: GlassTier::Win11LiveGlass,
            live_glass: true,
            wgc_enabled: true,
            fill_rgba: if dark_mode {
                COLOR_GLASS_DARK_TINT
            } else {
                COLOR_GLASS_LIGHT_TINT
            },
            hairline_rgba: if dark_mode {
                COLOR_SPECULAR_TOP_DARK
            } else {
                COLOR_SPECULAR_TOP_LIGHT
            },
            yellow_border_possible: false,
        }
    }
}

// System Tray OneDrive Filter, Spotlight Badge & ReduceMotion Policies

/// Returns `true` when a notification-area icon belongs to Microsoft OneDrive.
pub fn is_onedrive_tray_item(name_or_exe: &str, tooltip: &str) -> bool {
    let name_l = name_or_exe.to_ascii_lowercase();
    let tip_l = tooltip.to_ascii_lowercase();
    name_l.contains("onedrive") || tip_l.contains("onedrive")
}

/// Formats the System Tray Flyout header badge (`"N aktif · M disaring"` when filtered).
pub fn tray_filter_badge(visible_count: usize, filtered_count: usize) -> String {
    if filtered_count > 0 {
        format!("{visible_count} aktif · {filtered_count} disaring")
    } else {
        format!("{visible_count} aktif")
    }
}

/// Resolves the active Spotlight hotkey badge shown on Spotlight Capsule and Settings (`DSG4-M09`).
pub const fn resolve_spotlight_badge(
    mode: SpotlightHotkeyMode,
    rust_search_installed: bool,
) -> &'static str {
    match mode {
        SpotlightHotkeyMode::Auto => {
            if rust_search_installed {
                "Ctrl+Alt+Space"
            } else {
                "Alt+Space"
            }
        }
        SpotlightHotkeyMode::AltSpace => "Alt+Space",
        SpotlightHotkeyMode::CtrlAltSpace => "Ctrl+Alt+Space",
        SpotlightHotkeyMode::Disabled => "Disabled",
    }
}

/// Resolved animation timings honoring `ReduceMotion` (`design-tokens.json` v3.0.0, `ADR-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MotionPolicy {
    pub genie_minimize_ms: u32,
    pub genie_restore_ms: u32,
    pub panel_in_ms: u32,
    pub glass_in_ms: u32,
    pub fan_open_ms: u32,
    pub auto_hide_slide_ms: u32,
    pub launch_bounce: bool,
}

pub const fn motion_policy(reduce_motion: bool) -> MotionPolicy {
    if reduce_motion {
        MotionPolicy {
            genie_minimize_ms: MOTION_GENIE_REDUCE_MIN_MS,
            genie_restore_ms: MOTION_GENIE_REDUCE_RES_MS,
            panel_in_ms: 0,
            glass_in_ms: MOTION_REDUCE_FADE_MS,
            fan_open_ms: 0,
            auto_hide_slide_ms: 0,
            launch_bounce: false,
        }
    } else {
        MotionPolicy {
            genie_minimize_ms: MOTION_GENIE_MINIMIZE_MS,
            genie_restore_ms: MOTION_GENIE_RESTORE_MS,
            panel_in_ms: MOTION_PANEL_IN_MS,
            glass_in_ms: MOTION_GLASS_IN_MS,
            fan_open_ms: MOTION_FAN_OPEN_MS,
            auto_hide_slide_ms: DOCK_AUTO_HIDE_SLIDE_MS,
            launch_bounce: true,
        }
    }
}

// Shared Offscreen tiny-skia Primitives & Crisp 5x7 Bitmap Text

const COL_WHITE: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xFF];
const COL_FOCUS_RING: [u8; 4] = [0x8A, 0xC4, 0xFF, 0xFF];
const COL_CARD_DARK: [u8; 4] = [0x11, 0x16, 0x22, 0xFF];
const COL_SLATE_300: [u8; 4] = [0xCB, 0xD5, 0xE1, 0xFF];
const COL_SLATE_400: [u8; 4] = [0x94, 0xA3, 0xB8, 0xFF];
const COL_SKY_400: [u8; 4] = [0x38, 0xBD, 0xF8, 0xFF];
const COL_TILE_DARK: [u8; 4] = [0x2E, 0x2E, 0x31, 0xFF];
const COL_SETTINGS_CARD: [u8; 4] = [0x24, 0x24, 0x29, 0xFF];
const COL_SETTINGS_BORDER: [u8; 4] = [0x3A, 0x3A, 0x42, 0xFF];

fn rgba_color(c: [u8; 4]) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], c[3])
}

fn with_alpha(c: [u8; 4], alpha: f32) -> [u8; 4] {
    [c[0], c[1], c[2], (c[3] as f32 * alpha.clamp(0.0, 1.0)).round() as u8]
}

fn rrect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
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

fn fill_rrect(pm: &mut Pixmap, rect: [f32; 4], r: f32, rgba: [u8; 4], tf: Transform) {
    if let Some(p) = rrect_path(rect[0], rect[1], rect[2], rect[3], r) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(rgba_color(rgba));
        pm.fill_path(&p, &paint, FillRule::Winding, tf, None);
    }
}

fn stroke_rrect(pm: &mut Pixmap, rect: [f32; 4], r: f32, width: f32, rgba: [u8; 4], tf: Transform) {
    if let Some(p) = rrect_path(rect[0], rect[1], rect[2], rect[3], r) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(rgba_color(rgba));
        pm.stroke_path(&p, &paint, &Stroke { width, ..Default::default() }, tf, None);
    }
}

fn stroke_rrect_dashed(pm: &mut Pixmap, rect: [f32; 4], r: f32, width: f32, dash: [f32; 2], rgba: [u8; 4], tf: Transform) {
    if let Some(p) = rrect_path(rect[0], rect[1], rect[2], rect[3], r) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(rgba_color(rgba));
        let stroke = Stroke { width, dash: StrokeDash::new(dash.to_vec(), 0.0), ..Default::default() };
        pm.stroke_path(&p, &paint, &stroke, tf, None);
    }
}

fn fill_grad_rrect(pm: &mut Pixmap, rect: [f32; 4], r: f32, stops: &[(f32, [u8; 4])], diag: bool, tf: Transform) {
    let [x, y, w, h] = rect;
    let end = if diag { Point::from_xy(x + w, y + h) } else { Point::from_xy(x, y + h) };
    let gs: Vec<GradientStop> = stops.iter().map(|&(pos, c)| GradientStop::new(pos, rgba_color(c))).collect();
    if let (Some(p), Some(grad)) = (rrect_path(x, y, w, h, r), LinearGradient::new(Point::from_xy(x, y), end, gs, SpreadMode::Pad, Transform::identity())) {
        let paint = Paint { anti_alias: true, shader: grad, ..Default::default() };
        pm.fill_path(&p, &paint, FillRule::Winding, tf, None);
    }
}

fn fill_circle(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, rgba: [u8; 4], tf: Transform) {
    if let Some(p) = PathBuilder::from_circle(cx, cy, r.max(0.1)) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(rgba_color(rgba));
        pm.fill_path(&p, &paint, FillRule::Winding, tf, None);
    }
}

fn stroke_circle(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, width: f32, rgba: [u8; 4], tf: Transform) {
    if let Some(p) = PathBuilder::from_circle(cx, cy, r.max(0.1)) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(rgba_color(rgba));
        pm.stroke_path(&p, &paint, &Stroke { width, ..Default::default() }, tf, None);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_line(pm: &mut Pixmap, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, rgba: [u8; 4], tf: Transform) {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    if let Some(p) = pb.finish() {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(rgba_color(rgba));
        pm.stroke_path(&p, &paint, &Stroke { width, line_cap: LineCap::Round, ..Default::default() }, tf, None);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_arc(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, a0_deg: f32, a1_deg: f32, width: f32, rgba: [u8; 4], tf: Transform) {
    let mut pb = PathBuilder::new();
    let steps = 14usize;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = (a0_deg + (a1_deg - a0_deg) * t).to_radians();
        let (px, py) = (cx + r * a.cos(), cy + r * a.sin());
        if i == 0 { pb.move_to(px, py); } else { pb.line_to(px, py); }
    }
    if let Some(p) = pb.finish() {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(rgba_color(rgba));
        pm.stroke_path(&p, &paint, &Stroke { width, line_cap: LineCap::Round, ..Default::default() }, tf, None);
    }
}

fn draw_canvas_bg(pm: &mut Pixmap, w: f32, h: f32, tf: Transform) {
    fill_grad_rrect(pm, [0.0, 0.0, w, h], 0.0, &[(0.0, [0x0B, 0x0F, 0x19, 0xFF]), (1.0, [0x11, 0x18, 0x27, 0xFF])], true, tf);
}

fn draw_wallpaper(pm: &mut Pixmap, rect: [f32; 4], r: f32, dark: bool, tf: Transform) {
    let stops: &[(f32, [u8; 4])] = if dark {
        &[(0.0, [0x0D, 0x13, 0x22, 0xFF]), (0.5, [0x19, 0x25, 0x3D, 0xFF]), (1.0, [0x11, 0x16, 0x24, 0xFF])]
    } else {
        &[(0.0, [0xD9, 0xE6, 0xF5, 0xFF]), (0.5, [0xEE, 0xF1, 0xF7, 0xFF]), (1.0, [0xDF, 0xE5, 0xEE, 0xFF])]
    };
    fill_grad_rrect(pm, rect, r, stops, true, tf);
}

fn draw_flyout_panel(pm: &mut Pixmap, rect: [f32; 4], tf: Transform) {
    let [x, y, w, h] = rect;
    fill_rrect(pm, [x - 2.0, y + 5.0, w + 4.0, h + 2.0], FLYOUT_PANEL_RADIUS_DIP + 2.0, [0, 0, 0, 0x58], tf);
    fill_rrect(pm, rect, FLYOUT_PANEL_RADIUS_DIP, COLOR_FLYOUT_FILL, tf);
    stroke_rrect(pm, [x + 0.5, y + 0.5, w - 1.0, h - 1.0], FLYOUT_PANEL_RADIUS_DIP - 0.5, 1.0, FLYOUT_BORDER_COLOR, tf);
}

fn draw_toggle(pm: &mut Pixmap, rect: [f32; 4], on: bool, tf: Transform) {
    let [x, y, w, h] = rect;
    fill_rrect(pm, rect, h / 2.0, if on { COLOR_ACCENT_BLUE } else { [0x46, 0x46, 0x4F, 0xFF] }, tf);
    let kr = (h - 4.0) / 2.0;
    let cx = if on { x + w - 2.0 - kr } else { x + 2.0 + kr };
    fill_circle(pm, cx, y + h / 2.0, kr, COL_WHITE, tf);
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0E],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x0E, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x01, 0x0E],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '=' => [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '/' => [0x01, 0x02, 0x04, 0x04, 0x08, 0x10, 0x00],
        '&' => [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '?' => [0x0E, 0x11, 0x01, 0x06, 0x04, 0x00, 0x04],
        '%' => [0x19, 0x1A, 0x02, 0x04, 0x08, 0x0B, 0x13],
        '^' => [0x04, 0x0A, 0x11, 0x00, 0x00, 0x00, 0x00],
        '<' => [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
        '>' => [0x10, 0x08, 0x04, 0x02, 0x04, 0x08, 0x10],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        '·' => [0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00],
        '×' => [0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x00],
        '…' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x15, 0x00],
        '~' => [0x00, 0x08, 0x15, 0x02, 0x00, 0x00, 0x00],
        '°' => [0x06, 0x09, 0x06, 0x00, 0x00, 0x00, 0x00],
        _ => [0; 7],
    }
}

fn text_width(text: &str, px: f32) -> f32 {
    let n = text.chars().count();
    if n == 0 { 0.0 } else { (n as f32 * 6.0 - 1.0) * px }
}

fn draw_text(pm: &mut Pixmap, text: &str, x: f32, y: f32, px: f32, col: [u8; 4], tf: Transform) {
    let mut paint = Paint { anti_alias: false, ..Default::default() };
    paint.set_color(rgba_color(col));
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

fn draw_text_center(pm: &mut Pixmap, text: &str, cx: f32, cy: f32, px: f32, col: [u8; 4], tf: Transform) {
    draw_text(pm, text, cx - text_width(text, px) / 2.0, cy - 3.5 * px, px, col, tf);
}

fn draw_text_right(pm: &mut Pixmap, text: &str, rx: f32, y: f32, px: f32, col: [u8; 4], tf: Transform) {
    draw_text(pm, text, rx - text_width(text, px), y, px, col, tf);
}

/// Full-color 18x18 Layer 2 app icon (NEVER inverted on light top bar strips).
fn draw_app_icon_18(pm: &mut Pixmap, x: f32, y: f32, kind: usize, alpha: f32, tf: Transform) {
    let (top, bot) = match kind % 8 {
        0 => ([0x34, 0xD3, 0x99, 0xFF], [0x15, 0x80, 0x3D, 0xFF]), // Terminal
        1 => ([0xFF, 0x7A, 0x2F, 0xFF], [0xE6, 0x39, 0x00, 0xFF]), // Brave
        2 => ([0x60, 0xA5, 0xFA, 0xFF], [0x25, 0x63, 0xEB, 0xFF]), // Files
        3 => ([0x38, 0xBD, 0xF8, 0xFF], [0xC0, 0x84, 0xFC, 0xFF]), // Antigravity
        4 => ([0x14, 0xB8, 0xA6, 0xFF], [0x0E, 0x74, 0x90, 0xFF]), // VBox
        5 => ([0x38, 0xBD, 0xF8, 0xFF], [0x02, 0x84, 0xC7, 0xFF]), // VS Code
        6 => ([0xFB, 0x71, 0x85, 0xFF], [0xE1, 0x1D, 0x48, 0xFF]), // Music
        _ => ([0x38, 0xBD, 0xF8, 0xFF], [0x0A, 0x84, 0xFF, 0xFF]), // Mail
    };
    fill_grad_rrect(pm, [x, y, MENUBAR_APP_ICON_DIP, MENUBAR_APP_ICON_DIP], 4.0, &[(0.0, with_alpha(top, alpha)), (1.0, with_alpha(bot, alpha))], true, tf);
    let w = with_alpha(COL_WHITE, alpha);
    match kind % 8 {
        0 => {
            draw_line(pm, x + 4.5, y + 6.0, x + 8.0, y + 9.0, 1.5, w, tf);
            draw_line(pm, x + 8.0, y + 9.0, x + 4.5, y + 12.0, 1.5, w, tf);
            draw_line(pm, x + 9.5, y + 12.0, x + 13.5, y + 12.0, 1.5, w, tf);
        }
        1 => {
            fill_rrect(pm, [x + 4.5, y + 4.5, 9.0, 9.0], 2.5, w, tf);
            fill_rrect(pm, [x + 6.5, y + 6.5, 5.0, 5.0], 1.2, with_alpha([0xE6, 0x39, 0x00, 0xFF], alpha), tf);
        }
        2 => {
            fill_rrect(pm, [x + 3.5, y + 5.0, 5.5, 3.0], 1.0, w, tf);
            fill_rrect(pm, [x + 3.5, y + 7.0, 11.0, 6.5], 1.5, w, tf);
        }
        4 => {
            fill_rrect(pm, [x + 9.0, y + 2.0, 7.0, 14.0], 2.0, with_alpha([0xEA, 0x58, 0x0C, 0xFF], alpha), tf);
            stroke_rrect(pm, [x + 4.5, y + 4.5, 9.0, 9.0], 1.5, 1.4, w, tf);
        }
        _ => {
            draw_line(pm, x + 5.0, y + 13.0, x + 9.0, y + 4.5, 1.6, w, tf);
            draw_line(pm, x + 9.0, y + 4.5, x + 13.0, y + 13.0, 1.6, w, tf);
            draw_line(pm, x + 6.5, y + 10.0, x + 11.5, y + 10.0, 1.4, w, tf);
        }
    }
}

fn draw_wifi_glyph(pm: &mut Pixmap, cx: f32, cy: f32, col: [u8; 4], slashed: bool, tf: Transform) {
    let base = if slashed { with_alpha(col, 0.35) } else { col };
    draw_arc(pm, cx, cy + 3.5, 8.8, 225.0, 315.0, 1.6, base, tf);
    draw_arc(pm, cx, cy + 3.5, 5.2, 225.0, 315.0, 1.6, base, tf);
    fill_circle(pm, cx, cy + 4.2, 1.45, base, tf);
    if slashed {
        draw_line(pm, cx - 5.8, cy - 5.8, cx + 5.8, cy + 5.8, 1.6, col, tf);
    }
}

fn draw_eth_glyph(pm: &mut Pixmap, cx: f32, cy: f32, col: [u8; 4], tf: Transform) {
    stroke_rrect(pm, [cx - 3.0, cy - 6.0, 6.0, 4.2], 0.8, 1.3, col, tf);
    draw_line(pm, cx, cy - 1.8, cx, cy + 1.2, 1.3, col, tf);
    draw_line(pm, cx - 5.2, cy + 1.2, cx + 5.2, cy + 1.2, 1.3, col, tf);
    draw_line(pm, cx - 5.2, cy + 1.2, cx - 5.2, cy + 3.0, 1.3, col, tf);
    draw_line(pm, cx + 5.2, cy + 1.2, cx + 5.2, cy + 3.0, 1.3, col, tf);
    fill_rrect(pm, [cx - 7.2, cy + 3.0, 4.0, 3.0], 0.6, col, tf);
    fill_rrect(pm, [cx + 3.2, cy + 3.0, 4.0, 3.0], 0.6, col, tf);
}

fn draw_chevron_up(pm: &mut Pixmap, cx: f32, cy: f32, col: [u8; 4], tf: Transform) {
    draw_line(pm, cx - 3.8, cy + 1.8, cx, cy - 2.0, 1.6, col, tf);
    draw_line(pm, cx, cy - 2.0, cx + 3.8, cy + 1.8, 1.6, col, tf);
}

fn draw_cc_glyph(pm: &mut Pixmap, cx: f32, cy: f32, col: [u8; 4], tf: Transform) {
    stroke_rrect(pm, [cx - 6.5, cy - 5.0, 13.0, 4.2], 2.1, 1.2, col, tf);
    fill_circle(pm, cx - 4.0, cy - 2.9, 1.3, col, tf);
    stroke_rrect(pm, [cx - 6.5, cy + 0.8, 13.0, 4.2], 2.1, 1.2, col, tf);
    fill_circle(pm, cx + 4.0, cy + 2.9, 1.3, col, tf);
}

fn draw_power_glyph(pm: &mut Pixmap, cx: f32, cy: f32, col: [u8; 4], tf: Transform) {
    draw_arc(pm, cx, cy + 0.4, 5.4, -45.0, 225.0, 1.6, col, tf);
    draw_line(pm, cx, cy - 6.2, cx, cy - 0.8, 1.6, col, tf);
}

fn draw_min3_right(pm: &mut Pixmap, sw: f32, sy: f32, dark: bool, low_bat: bool, tf: Transform) {
    let ink = if dark { COLOR_INK_LIGHT_PRIMARY } else { COLOR_INK_DARK_PRIMARY };
    let pwr_cx = sw - MENUBAR_SIDE_MARGIN_DIP - MENUBAR_POWER_SLOT_W_DIP / 2.0 - 1.0;
    let cc_cx = pwr_cx - 35.5;
    let ch_cx = cc_cx - 34.0;
    let cy = sy + MENUBAR_HEIGHT_DIP / 2.0;
    draw_chevron_up(pm, ch_cx, cy, ink, tf);
    draw_cc_glyph(pm, cc_cx, cy, ink, tf);
    draw_power_glyph(pm, pwr_cx, cy, ink, tf);
    if low_bat {
        let (dx, dy) = (cc_cx + 9.0, sy + 6.5);
        let (dot_c, halo_c) = if dark {
            (COLOR_BAT_LOW_DOT_DARK, COLOR_MENUBAR_SOLID_DARK)
        } else {
            (COLOR_BAT_LOW_DOT_LIGHT, COLOR_MENUBAR_SOLID_LIGHT)
        };
        fill_circle(pm, dx, dy, MENUBAR_BAT_LOW_DOT_DIP / 2.0 + MENUBAR_BAT_LOW_HALO_DIP, halo_c, tf);
        fill_circle(pm, dx, dy, MENUBAR_BAT_LOW_DOT_DIP / 2.0, dot_c, tf);
    }
}

fn draw_dock_plate(pm: &mut Pixmap, rect: [f32; 4], spec: GlassSurfaceSpec, dark: bool, tf: Transform) {
    let [x, y, w, h] = rect;
    fill_rrect(pm, [x - 2.0, y + 6.0, w + 4.0, h + 2.0], DOCK_CORNER_RADIUS_DIP + 2.0, [0, 0, 0, if dark { 0x55 } else { 0x28 }], tf);
    fill_rrect(pm, rect, DOCK_CORNER_RADIUS_DIP, spec.fill_rgba, tf);
    if spec.live_glass {
        let a = if dark { 0x24 } else { 0x60 };
        fill_grad_rrect(pm, [x, y, w, h * 0.45], DOCK_CORNER_RADIUS_DIP, &[(0.0, [255, 255, 255, a]), (1.0, [255, 255, 255, 0])], false, tf);
    }
    stroke_rrect(pm, [x + 0.5, y + 0.5, w - 1.0, h - 1.0], DOCK_CORNER_RADIUS_DIP - 0.5, 1.0, spec.hairline_rgba, tf);
}

#[allow(clippy::too_many_arguments)]
fn draw_dock_squircle_icon(pm: &mut Pixmap, x: f32, y: f32, size: f32, top: [u8; 4], bot: [u8; 4], running: bool, focused: bool, dark: bool, plate_bottom: f32, tf: Transform) {
    let r = squircle_radius_dip(size);
    fill_rrect(pm, [x, y + 2.0, size, size], r, [0, 0, 0, 0x45], tf);
    fill_grad_rrect(pm, [x, y, size, size], r, &[(0.0, top), (1.0, bot)], false, tf);
    stroke_rrect(pm, [x + 0.5, y + 0.5, size - 1.0, size - 1.0], r - 0.5, 0.75, [255, 255, 255, 0x42], tf);
    fill_rrect(pm, [x + size * 0.25, y + size * 0.25, size * 0.50, size * 0.50], r * 0.45, [255, 255, 255, 0x30], tf);
    if running {
        let dot_col = if focused { COLOR_DOT_FOCUSED } else if dark { COLOR_DOT_DARK_IDLE } else { COLOR_DOT_LIGHT_IDLE };
        fill_circle(pm, x + size / 2.0, plate_bottom - 5.0, DOCK_RUNNING_DOT_DIP / 2.0, dot_col, tf);
    }
}

// Offscreen Renderers DSG4-M01 .. DSG4-M04 (1:1 SVG Coordinates)

/// Renders `DSG4-M01` — Top Bar 3-Zone (`1440×260` DIP, 4 surface strips).
pub fn render_m01_topbar_3zone(scale: f32) -> Option<Pixmap> {
    let (w, h) = (1440.0f32, 260.0f32);
    let mut pm = Pixmap::new((w * scale).round() as u32, (h * scale).round() as u32)?;
    let tf = Transform::from_scale(scale, scale);
    fill_rrect(&mut pm, [0.0, 0.0, w, h], 0.0, [0x0B, 0x0F, 0x17, 0xFF], tf);
    fill_rrect(&mut pm, [0.0, 0.0, w, 22.0], 0.0, [0x12, 0x18, 0x24, 0xFF], tf);
    draw_text(&mut pm, "DSG4-M01 TOP BAR 3-ZONE (1440X260 DIP)", 14.0, 7.0, 1.1, COL_SLATE_300, tf);

    let clock = format_clock_text(Lang::Id, 3, 16, 12, "18:11");
    let icons = [0usize, 1, 2, 3, 4, 4]; // #4 & #5 identical VBox instances (PerWindow)
    let strips: [(f32, bool, bool, bool, [u8; 4], &str); 4] = [
        (38.0, true, false, false, [0x24, 0x1F, 0x1C, 0x96], "1. DARK TRANSLUCENT"),
        (90.0, false, false, true, [0xF9, 0xF7, 0xF5, 0xAD], "2. LIGHT TRANSLUCENT (LOW BAT)"),
        (142.0, true, true, true, COLOR_MENUBAR_SOLID_DARK, "3. DARK SOLID (LOW BAT)"),
        (194.0, false, true, false, COLOR_MENUBAR_SOLID_LIGHT, "4. LIGHT SOLID"),
    ];
    for (sy, dark, solid, low_bat, fill, label) in strips {
        draw_text(&mut pm, label, 12.0, sy - 10.0, 0.9, COL_SLATE_400, tf);
        if solid {
            fill_rrect(&mut pm, [0.0, sy + MENUBAR_HEIGHT_DIP, w, 6.0], 0.0, if dark { [0x25, 0x29, 0x32, 0xFF] } else { [0xE3, 0xE6, 0xEC, 0xFF] }, tf);
        } else {
            draw_wallpaper(&mut pm, [0.0, sy, w, 36.0], 0.0, dark, tf);
        }
        fill_rrect(&mut pm, [0.0, sy, w, MENUBAR_HEIGHT_DIP], 0.0, fill, tf);
        let hair = if dark { [255, 255, 255, 0x1F] } else { [0, 0, 0, 0x1F] };
        fill_rrect(&mut pm, [0.0, sy + 29.0, w, 1.0], 0.0, hair, tf);

        for (i, &kind) in icons.iter().enumerate() {
            let sx = MENUBAR_SIDE_MARGIN_DIP + i as f32 * MENUBAR_APP_PITCH_DIP;
            if i == 0 {
                let pill = if dark { [255, 255, 255, 0x22] } else { [0, 0, 0, 0x12] };
                fill_rrect(&mut pm, [sx, sy + 3.0, MENUBAR_APP_SLOT_W_DIP, MENUBAR_HOVER_PILL_H_DIP], MENUBAR_HOVER_PILL_R_DIP, pill, tf);
            }
            let alpha = if i == 2 { MENUBAR_APP_MINIMIZED_OPACITY } else { 1.0 };
            draw_app_icon_18(&mut pm, sx + MENUBAR_APP_ICON_PAD_X_DIP, sy + MENUBAR_APP_ICON_Y_DIP, kind, alpha, tf);
            let dot_c = if i == 0 { COLOR_DOT_FOCUSED } else if dark { COLOR_DOT_DARK_IDLE } else { COLOR_DOT_LIGHT_IDLE };
            fill_circle(&mut pm, sx + MENUBAR_APP_SLOT_W_DIP / 2.0, sy + MENUBAR_RUNNING_DOT_CY_DIP, MENUBAR_RUNNING_DOT_DIP / 2.0, dot_c, tf);
        }
        let ink = if dark { COLOR_INK_LIGHT_PRIMARY } else { COLOR_INK_DARK_PRIMARY };
        draw_text_center(&mut pm, &clock, w / 2.0, sy + 14.5, 1.35, ink, tf);
        draw_min3_right(&mut pm, w, sy, dark, low_bat, tf);
    }
    fill_rrect(&mut pm, [0.0, 232.0, w, 28.0], 0.0, [0x10, 0x15, 0x20, 0xFF], tf);
    draw_text(&mut pm, "LAYER 1 MONO GLYPHS · LAYER 2 FULL-COLOR ICONS (NO INVERT ON LIGHT) · RIGHT MIN3: ^ CC PWR", 14.0, 242.0, 1.0, COL_SLATE_400, tf);
    Some(pm)
}

/// Renders `DSG4-M02` — Running Apps States, Popups & Breakpoint Strips (`1920×380` DIP).
pub fn render_m02_running_apps_overflow(scale: f32) -> Option<Pixmap> {
    let (w, h) = (1920.0f32, 380.0f32);
    let mut pm = Pixmap::new((w * scale).round() as u32, (h * scale).round() as u32)?;
    let tf = Transform::from_scale(scale, scale);
    fill_rrect(&mut pm, [0.0, 0.0, w, h], 0.0, [0x0B, 0x0F, 0x17, 0xFF], tf);
    draw_text(&mut pm, "DSG4-M02 RUNNING APPS STATES, OVERFLOW & BREAKPOINTS (1920X380 DIP)", 16.0, 10.0, 1.15, COL_SLATE_300, tf);

    let cards = [
        ([16.0, 30.0, 744.0, 170.0], "A. SLOT STATES & 2.8X ANATOMY"),
        ([776.0, 30.0, 340.0, 170.0], "B. OVERFLOW +N POPUP"),
        ([1132.0, 30.0, 360.0, 170.0], "C. CONTEXT MENU"),
        ([1508.0, 30.0, 396.0, 170.0], "D. TOOLTIP & FORMULA"),
    ];
    for (r, title) in cards {
        fill_rrect(&mut pm, r, 10.0, COL_CARD_DARK, tf);
        stroke_rrect(&mut pm, r, 10.0, 1.0, [255, 255, 255, 0x1A], tf);
        draw_text(&mut pm, title, r[0] + 12.0, r[1] + 10.0, 1.05, COL_SKY_400, tf);
    }
    // Card A: dark & light mini strips + 2.8x anatomy box
    for (row, dark) in [(0usize, true), (1, false)] {
        let ry = 66.0 + row as f32 * 56.0;
        fill_rrect(&mut pm, [32.0, ry, 420.0, 30.0], 6.0, if dark { COLOR_MENUBAR_SOLID_DARK } else { COLOR_MENUBAR_SOLID_LIGHT }, tf);
        for i in 0..5 {
            let sx = 46.0 + i as f32 * 76.0;
            if i == 1 || i == 2 {
                let a = if i == 1 { 0x16 } else { 0x26 };
                fill_rrect(&mut pm, [sx, ry + 3.0, 28.0, 24.0], 5.0, if dark { [255, 255, 255, a] } else { [0, 0, 0, a] }, tf);
            }
            if i == 4 {
                stroke_rrect(&mut pm, [sx - 1.0, ry + 2.0, 30.0, 26.0], 6.0, 1.5, COL_FOCUS_RING, tf);
            }
            draw_app_icon_18(&mut pm, sx + 5.0, ry + 5.0, i, if i == 3 { 0.68 } else { 1.0 }, tf);
            fill_circle(&mut pm, sx + 14.0, ry + 27.0, 1.5, if i == 2 { COLOR_DOT_FOCUSED } else if dark { COLOR_DOT_DARK_IDLE } else { COLOR_DOT_LIGHT_IDLE }, tf);
        }
    }
    fill_rrect(&mut pm, [488.0, 58.0, 250.0, 122.0], 8.0, [0x1C, 0x1C, 0x1F, 0xFF], tf);
    stroke_rrect(&mut pm, [560.0, 74.0, 78.4, 84.0], 6.0, 1.0, COL_SKY_400, tf);
    draw_text(&mut pm, "28X30 DIP", 650.0, 94.0, 0.95, COL_SLATE_300, tf);
    draw_text(&mut pm, "ICON 18X18", 650.0, 112.0, 0.95, COL_SLATE_300, tf);
    draw_text(&mut pm, "DOT 3.0", 650.0, 130.0, 0.95, COL_SLATE_300, tf);

    // Card B: overflow popup
    fill_rrect(&mut pm, [820.0, 62.0, 220.0, 118.0], 10.0, [0x2A, 0x2A, 0x2E, 0xEE], tf);
    stroke_rrect(&mut pm, [820.0, 62.0, 220.0, 118.0], 10.0, 1.0, FLYOUT_BORDER_COLOR, tf);
    for (i, name) in ["MUSIC", "MAIL", "NOTES", "VBOX VM 2"].iter().enumerate() {
        let iy = 72.0 + i as f32 * 25.0;
        if i == 1 { fill_rrect(&mut pm, [826.0, iy - 2.0, 208.0, 22.0], 5.0, COLOR_ACCENT_BLUE, tf); }
        draw_text(&mut pm, name, 840.0, iy + 5.0, 1.0, COL_WHITE, tf);
    }
    // Card C: context menu
    fill_rrect(&mut pm, [1180.0, 62.0, 220.0, 118.0], 10.0, [0x2A, 0x2A, 0x2E, 0xEE], tf);
    for (i, name) in ["RESTORE", "MINIMIZE", "MAXIMIZE", "CLOSE"].iter().enumerate() {
        let iy = 72.0 + i as f32 * 25.0;
        if i == 3 { fill_rrect(&mut pm, [1186.0, iy - 2.0, 208.0, 22.0], 5.0, COLOR_POWER_DANGER_HOVER_BG, tf); }
        draw_text(&mut pm, name, 1196.0, iy + 5.0, 1.0, if i == 3 { COLOR_POWER_DANGER_INK } else { COL_WHITE }, tf);
    }
    // Card D: tooltip & formula
    fill_rrect(&mut pm, [1540.0, 68.0, 240.0, 28.0], 14.0, [0x1C, 0x1C, 0x1F, 0xF2], tf);
    stroke_rrect(&mut pm, [1540.0, 68.0, 240.0, 28.0], 14.0, 1.0, FLYOUT_BORDER_COLOR, tf);
    draw_text(&mut pm, "VISUAL STUDIO CODE", 1564.0, 78.0, 1.0, COL_WHITE, tf);
    draw_text(&mut pm, "PITCH = 28 + 2 = 30 DIP", 1540.0, 116.0, 1.0, COL_SLATE_300, tf);
    draw_text(&mut pm, "LEFT_MAX = CLOCK_X - 12", 1540.0, 136.0, 1.0, COL_SLATE_300, tf);
    draw_text(&mut pm, "OVERFLOW >= 30 DIP", 1540.0, 156.0, 1.0, COL_SLATE_300, tf);

    // 3 exact 1:1 breakpoint strips: E1 (1920), E2 (1366 Light), E3 (1024 Dark Translucent)
    let clock = format_clock_text(Lang::Id, 3, 16, 12, "18:11");
    let bps: [(f32, f32, usize, usize, bool, &str); 3] = [
        (1920.0, 224.0, 20, 0, true, "E1 1920 DIP · 20+0"),
        (1366.0, 276.0, 18, 2, false, "E2 1366 DIP · 18+2"),
        (1024.0, 328.0, 13, 7, true, "E3 1024 DIP · 13+7"),
    ];
    for (sw, sy, vis, ov, dark, lbl) in bps {
        draw_text(&mut pm, lbl, 10.0, sy - 10.0, 0.9, COL_SLATE_400, tf);
        let fill = if !dark { COLOR_MENUBAR_SOLID_LIGHT } else if sw < 1200.0 { [0x24, 0x1F, 0x1C, 0x96] } else { COLOR_MENUBAR_SOLID_DARK };
        if sw < 1200.0 { draw_wallpaper(&mut pm, [0.0, sy, sw, 30.0], 0.0, true, tf); }
        fill_rrect(&mut pm, [0.0, sy, sw, 30.0], 0.0, fill, tf);
        for i in 0..vis {
            let sx = MENUBAR_SIDE_MARGIN_DIP + i as f32 * MENUBAR_APP_PITCH_DIP;
            draw_app_icon_18(&mut pm, sx + 5.0, sy + 5.0, i, 1.0, tf);
            fill_circle(&mut pm, sx + 14.0, sy + 27.0, 1.5, if i == 0 { COLOR_DOT_FOCUSED } else if dark { COLOR_DOT_DARK_IDLE } else { COLOR_DOT_LIGHT_IDLE }, tf);
        }
        if ov > 0 {
            let ox = MENUBAR_SIDE_MARGIN_DIP + vis as f32 * MENUBAR_APP_PITCH_DIP;
            let pill = if dark { [255, 255, 255, 0x22] } else { [0, 0, 0, 0x14] };
            fill_rrect(&mut pm, [ox, sy + 3.0, MENUBAR_OVERFLOW_MIN_W_DIP, 24.0], 6.0, pill, tf);
            draw_text_center(&mut pm, &format!("+{ov}"), ox + 15.0, sy + 15.0, 1.0, if dark { COL_WHITE } else { COLOR_INK_DARK_PRIMARY }, tf);
        }
        draw_text_center(&mut pm, &clock, sw / 2.0, sy + 14.5, 1.25, if dark { COLOR_INK_LIGHT_PRIMARY } else { COLOR_INK_DARK_PRIMARY }, tf);
        draw_min3_right(&mut pm, sw, sy, dark, false, tf);
    }
    Some(pm)
}

/// Renders `DSG4-M03` — CalFly (`306` DIP) & TrayFly (`335` DIP) (`1200×540` DIP).
pub fn render_m03_calendar_trayfly(scale: f32) -> Option<Pixmap> {
    let (w, h) = (1200.0f32, 540.0f32);
    let mut pm = Pixmap::new((w * scale).round() as u32, (h * scale).round() as u32)?;
    let tf = Transform::from_scale(scale, scale);
    draw_canvas_bg(&mut pm, w, h, tf);
    draw_text(&mut pm, "DSG4-M03 CALFLY (306 DIP) & TRAYFLY (335 DIP, D5)", 24.0, 22.0, 1.35, COL_WHITE, tf);

    // Left card + CalFly (outer 115,85,306,402; panel 128,98,280,376)
    fill_rrect(&mut pm, [24.0, 62.0, 488.0, 460.0], 14.0, COL_CARD_DARK, tf);
    stroke_rrect(&mut pm, [24.0, 62.0, 488.0, 460.0], 14.0, 1.0, [255, 255, 255, 0x1A], tf);
    stroke_rrect_dashed(&mut pm, [115.0, 85.0, FLYOUT_CAL_WIDTH_DIP, 402.0], 22.0, 1.0, [4.0, 3.0], [0x38, 0xBD, 0xF8, 0x55], tf);
    draw_flyout_panel(&mut pm, [128.0, 98.0, 280.0, 376.0], tf);
    draw_text(&mut pm, "WEDNESDAY, 16 DEC 2026", 144.0, 114.0, 1.0, [255, 255, 255, 0xF2], tf);
    fill_rrect(&mut pm, [142.0, 134.0, 252.0, 1.0], 0.0, [255, 255, 255, 0x1A], tf);
    draw_text(&mut pm, "DECEMBER 2026", 146.0, 148.0, 1.15, [255, 255, 255, 0xF2], tf);
    draw_text(&mut pm, "<  >", 352.0, 148.0, 1.15, [255, 255, 255, 0xC8], tf);
    for (i, d) in ["S", "M", "T", "W", "T", "F", "S"].iter().enumerate() {
        draw_text_center(&mut pm, d, 142.0 + i as f32 * 36.0 + 18.0, 180.0, 1.0, COLOR_CAL_WEEKDAY_INK, tf);
    }
    // 42 cells: Dec 2026 starts Tuesday (col 2); Nov has 30 days
    for cell in 0..42usize {
        let (col, row) = (cell % 7, cell / 7);
        let d = cell as i32 - 2 + 1;
        let (num, inside) = if d < 1 { (30 + d, false) } else if d > 31 { (d - 31, false) } else { (d, true) };
        let (cx, cy) = (142.0 + col as f32 * 36.0 + 18.0, 200.0 + row as f32 * 32.0 + 16.0);
        let is_today = inside && d == 16;
        if is_today {
            // R-C6 audited 1:1 exception: #0A84FF circle + #FFFFFF text
            fill_circle(&mut pm, cx, cy, 13.0, COLOR_ACCENT_BLUE, tf);
        }
        let col_ink = if is_today { COL_WHITE } else if !inside { [255, 255, 255, 0x48] } else if col == 0 || col == 6 { [255, 255, 255, 0x98] } else { [255, 255, 255, 0xE6] };
        draw_text_center(&mut pm, &num.to_string(), cx, cy, 1.0, col_ink, tf);
    }
    fill_rrect(&mut pm, [142.0, 398.0, 252.0, 1.0], 0.0, [255, 255, 255, 0x1A], tf);
    draw_text(&mut pm, "NOTIFICATIONS", 150.0, 412.0, 1.0, [255, 255, 255, 0xE6], tf);
    draw_text(&mut pm, "DATE & TIME SETTINGS...", 150.0, 440.0, 1.0, [255, 255, 255, 0xE6], tf);

    // Right card + TrayFly (outer 772,85,335,160; panel 785,98,309,134)
    fill_rrect(&mut pm, [532.0, 62.0, 644.0, 214.0], 14.0, COL_CARD_DARK, tf);
    stroke_rrect(&mut pm, [532.0, 62.0, 644.0, 214.0], 14.0, 1.0, [255, 255, 255, 0x1A], tf);
    fill_rrect(&mut pm, [548.0, 104.0, 206.0, 154.0], 10.0, [0x0D, 0x13, 0x20, 0xFF], tf);
    draw_text(&mut pm, "D5 RECONCILED", 560.0, 118.0, 1.0, COL_SKY_400, tf);
    draw_text(&mut pm, "OUTER: 335 DIP", 560.0, 140.0, 0.95, COL_SLATE_300, tf);
    draw_text(&mut pm, "PANEL: 309 DIP", 560.0, 158.0, 0.95, COL_SLATE_300, tf);
    draw_text(&mut pm, "CELL:  56X38 DIP", 560.0, 176.0, 0.95, COL_SLATE_300, tf);
    draw_text(&mut pm, "BANNER: 38 DIP", 560.0, 194.0, 0.95, COL_SLATE_300, tf);

    stroke_rrect_dashed(&mut pm, [772.0, 85.0, FLYOUT_TRAY_WIDTH_DIP, 160.0], 22.0, 1.0, [4.0, 3.0], [0x38, 0xBD, 0xF8, 0x55], tf);
    draw_flyout_panel(&mut pm, [785.0, 98.0, 309.0, 134.0], tf);
    draw_text(&mut pm, "BACKGROUND APPS", 799.0, 114.0, 0.95, [255, 255, 255, 0xF2], tf);
    draw_text_right(&mut pm, &tray_filter_badge(5, 1).to_ascii_uppercase(), 1080.0, 114.0, 0.85, [255, 255, 255, 0x98], tf);
    for i in 0..5usize {
        let cx = 799.0 + i as f32 * FLYOUT_TRAY_CELL_W_DIP;
        if i == 3 {
            fill_rrect(&mut pm, [cx + 2.0, 134.0, FLYOUT_TRAY_CELL_W_DIP - 4.0, FLYOUT_TRAY_CELL_H_DIP], 8.0, [255, 255, 255, 0x24], tf);
        }
        draw_app_icon_18(&mut pm, cx + 19.0, 144.0, i + 1, 1.0, tf);
    }
    // Amber 2-line OneDrive banner (bh = 38 DIP)
    fill_rrect(&mut pm, [799.0, 178.0, 281.0, FLYOUT_TRAY_BANNER_H_DIP], 8.0, [0xFF, 0x9F, 0x0A, 0x26], tf);
    stroke_rrect(&mut pm, [799.0, 178.0, 281.0, FLYOUT_TRAY_BANNER_H_DIP], 8.0, 1.0, COLOR_TINT_ORANGE, tf);
    draw_text(&mut pm, "FILTER AKTIF: ONEDRIVE DISEMBUNYIKAN", 808.0, 186.0, 0.82, [0xFF, 0xD6, 0x8A, 0xF2], tf);
    draw_text(&mut pm, "TOPBAR.CFG -> HIDE_ONEDRIVE=1", 808.0, 200.0, 0.82, [0xFF, 0xD6, 0x8A, 0xF2], tf);

    // 3 state insets + Lang::Id proof
    for (i, title) in ["LOADING...", "EMPTY TRAY", "UNHOSTED"].iter().enumerate() {
        let ix = 532.0 + i as f32 * 220.0;
        fill_rrect(&mut pm, [ix, 306.0, 204.0, 140.0], 12.0, COL_CARD_DARK, tf);
        stroke_rrect(&mut pm, [ix, 306.0, 204.0, 140.0], 12.0, 1.0, [255, 255, 255, 0x18], tf);
        draw_text_center(&mut pm, title, ix + 102.0, 376.0, 1.0, COL_SLATE_300, tf);
    }
    fill_rrect(&mut pm, [532.0, 470.0, 309.0, 44.0], 10.0, COLOR_FLYOUT_FILL, tf);
    draw_text(&mut pm, "RABU, 16 DESEMBER 2026 (ID)", 548.0, 488.0, 0.95, COL_WHITE, tf);
    Some(pm)
}

fn draw_genie_mesh(pm: &mut Pixmap, vp: [f32; 4], mon: R, win: R, icon: R, p: f64, top_c: [u8; 4], bot_c: [u8; 4], tf: Transform) {
    let rows = shape_with_dir(win, icon, p, GenieDir::Up);
    let sx = vp[2] / mon.w as f32;
    let sy = vp[3] / mon.h as f32;
    let map = |x: f64, y: f64| (vp[0] + (x - mon.x) as f32 * sx, vp[1] + (y - mon.y) as f32 * sy);
    let mut pb = PathBuilder::new();
    for (i, &(l, _, y)) in rows.iter().enumerate() {
        let (px, py) = map(l, y);
        if i == 0 { pb.move_to(px, py); } else { pb.line_to(px, py); }
    }
    for &(_, r, y) in rows.iter().rev() {
        let (px, py) = map(r, y);
        pb.line_to(px, py);
    }
    pb.close();
    if let (Some(path), Some(grad)) = (
        pb.finish(),
        LinearGradient::new(
            Point::from_xy(vp[0], vp[1]),
            Point::from_xy(vp[0], vp[1] + vp[3]),
            vec![GradientStop::new(0.0, rgba_color(top_c)), GradientStop::new(1.0, rgba_color(bot_c))],
            SpreadMode::Pad,
            Transform::identity(),
        ),
    ) {
        let paint = Paint { anti_alias: true, shader: grad, ..Default::default() };
        pm.fill_path(&path, &paint, FillRule::Winding, tf, None);
        let mut st = Paint { anti_alias: true, ..Default::default() };
        st.set_color(rgba_color([0x7C, 0xC4, 0xFF, 0xCC]));
        pm.stroke_path(&path, &st, &Stroke { width: 1.0, ..Default::default() }, tf, None);
    }
    if p >= 0.99 {
        let (ix, iy) = map(icon.x + icon.w / 2.0, icon.y + icon.h / 2.0);
        stroke_circle(pm, ix, iy, 6.0, 1.5, COLOR_ACCENT_BLUE, tf);
    }
}

/// Renders `DSG4-M04` — Upward Genie Keyframes calling `genie_math::shape_with_dir` (`1600×900` DIP).
pub fn render_m04_upward_genie_keyframes(scale: f32) -> Option<Pixmap> {
    let (w, h) = (1600.0f32, 900.0f32);
    let mut pm = Pixmap::new((w * scale).round() as u32, (h * scale).round() as u32)?;
    let tf = Transform::from_scale(scale, scale);
    draw_canvas_bg(&mut pm, w, h, tf);
    draw_text(&mut pm, "DSG4-M04 UPWARD GENIE KEYFRAMES (GENIE_MATH::SHAPE_WITH_DIR)", 30.0, 28.0, 1.5, COL_WHITE, tf);

    let mon1 = R { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 };
    let win1 = R { x: 560.0, y: 220.0, w: 800.0, h: 600.0 };
    let ico1 = R { x: 46.0, y: 0.0, w: 28.0, h: 30.0 };
    for (i, p) in [0.00f64, 0.35, 0.70, 1.00].iter().enumerate() {
        let cx = 30.0 + i as f32 * 390.0;
        fill_rrect(&mut pm, [cx, 88.0, 370.0, 342.0], 12.0, COL_CARD_DARK, tf);
        stroke_rrect(&mut pm, [cx, 88.0, 370.0, 342.0], 12.0, 1.0, [255, 255, 255, 0x1A], tf);
        draw_text(&mut pm, &format!("KF{}  P = {:.2}", i + 1, p), cx + 14.0, 104.0, 1.2, COL_SKY_400, tf);
        let vp = [cx + 13.0, 132.0, 344.0, 193.5];
        draw_wallpaper(&mut pm, vp, 6.0, true, tf);
        // Idle bottom dock
        fill_rrect(&mut pm, [vp[0] + 102.0, vp[1] + 175.0, 140.0, 14.0], 4.5, COLOR_GLASS_DARK_TINT, tf);
        // Genie warp mesh drawn BEFORE top bar so MenuBar.hwnd stays in front (z_after)
        draw_genie_mesh(&mut pm, vp, mon1, win1, ico1, *p, [0x2B, 0x3A, 0x55, 0xF0], [0x1A, 0x22, 0x33, 0xF0], tf);
        // Mini top bar H=10 DIP
        fill_rrect(&mut pm, [vp[0], vp[1], vp[2], 10.0], 0.0, COLOR_MENUBAR_SOLID_DARK, tf);
        fill_rrect(&mut pm, [vp[0] + 8.0, vp[1] + 2.0, 6.0, 6.0], 1.5, COLOR_ACCENT_BLUE, tf);
        draw_text(&mut pm, &format!("SQUEEZE={:.2} SLIDE={:.2}", smooth(*p / 0.45), smoother((*p - 0.22) / 0.78)), cx + 14.0, 346.0, 0.95, COL_SLATE_300, tf);
    }

    // Bottom cards: easing curves, ReduceMotion table, Z-order, priority, multi-monitor inset
    for (r, title) in [
        ([30.0, 446.0, 496.0, 222.0], "EASING: SMOOTH (C1) / SMOOTHER (C2)"),
        ([30.0, 682.0, 496.0, 188.0], "REDUCEMOTION (ADR-03): 150MS / 134MS"),
        ([546.0, 446.0, 468.0, 222.0], "Z-ORDER: MENUBAR ABOVE GENIE"),
        ([546.0, 682.0, 468.0, 188.0], "TARGET PRIORITY: SLOT > OVERFLOW > TOP"),
        ([1034.0, 446.0, 536.0, 424.0], "MULTI-MONITOR SECONDARY (-1920,-1080)"),
    ] {
        fill_rrect(&mut pm, r, 12.0, COL_CARD_DARK, tf);
        stroke_rrect(&mut pm, r, 12.0, 1.0, [255, 255, 255, 0x1A], tf);
        draw_text(&mut pm, title, r[0] + 14.0, r[1] + 14.0, 1.05, COL_SKY_400, tf);
    }
    // Plot smooth & smoother curves
    let (gx, gy, gw, gh) = (64.0, 490.0, 428.0, 146.0);
    stroke_rrect(&mut pm, [gx, gy, gw, gh], 0.0, 1.0, [255, 255, 255, 0x22], tf);
    for s in 0..40 {
        let (t0, t1) = (s as f64 / 40.0, (s + 1) as f64 / 40.0);
        draw_line(&mut pm, gx + t0 as f32 * gw, gy + (1.0 - smooth(t0 / 0.45) as f32) * gh, gx + t1 as f32 * gw, gy + (1.0 - smooth(t1 / 0.45) as f32) * gh, 2.0, COLOR_ACCENT_BLUE, tf);
        draw_line(&mut pm, gx + t0 as f32 * gw, gy + (1.0 - smoother((t0 - 0.22) / 0.78) as f32) * gh, gx + t1 as f32 * gw, gy + (1.0 - smoother((t1 - 0.22) / 0.78) as f32) * gh, 2.0, COLOR_TINT_GREEN, tf);
    }
    draw_text(&mut pm, "NORMAL: MIN 560MS / RES 500MS", 48.0, 736.0, 1.05, COL_SLATE_300, tf);
    draw_text(&mut pm, "REDUCE: MIN 150MS / RES 134MS", 48.0, 764.0, 1.05, COLOR_TINT_GREEN, tf);
    // Secondary monitor viewport inset
    let vp2 = [1062.0, 500.0, 480.0, 270.0];
    fill_grad_rrect(&mut pm, vp2, 6.0, &[(0.0, [0x14, 0x18, 0x2B, 0xFF]), (1.0, [0x13, 0x19, 0x26, 0xFF])], true, tf);
    let mon2 = R { x: -1920.0, y: -1080.0, w: 1920.0, h: 1080.0 };
    let win2 = R { x: -1700.0, y: -900.0, w: 1200.0, h: 750.0 };
    let ico2 = R { x: -1121.0, y: -1080.0, w: 42.0, h: 45.0 };
    draw_genie_mesh(&mut pm, vp2, mon2, win2, ico2, 0.35, [0x22, 0x44, 0x4B, 0xF0], [0x15, 0x28, 0x30, 0xF0], tf);
    draw_text(&mut pm, "NO MENUBAR ON SECONDARY · P=0.35", 1062.0, 790.0, 1.0, COL_SLATE_300, tf);
    Some(pm)
}

// Offscreen Renderers DSG4-M05 .. DSG4-M10 (1:1 SVG Coordinates)

/// Renders `DSG4-M05` — Control Center (`335×490` DIP, `D11`, `MD-05`) & `S01`–`S14` + `BUSY`/`VPN` (`1440×820` DIP).
pub fn render_m05_cc_network_tile(scale: f32) -> Option<Pixmap> {
    let (w, h) = (1440.0f32, 820.0f32);
    let mut pm = Pixmap::new((w * scale).round() as u32, (h * scale).round() as u32)?;
    let tf = Transform::from_scale(scale, scale);
    draw_canvas_bg(&mut pm, w, h, tf);
    draw_text(&mut pm, "DSG4-M05 CONTROL CENTER (335X490 DIP) & NETWORK TILE MATRIX (S01-S14)", 24.0, 22.0, 1.35, COL_WHITE, tf);

    // Left Control Center showcase card
    fill_rrect(&mut pm, [24.0, 62.0, 408.0, 526.0], 14.0, COL_CARD_DARK, tf);
    stroke_rrect(&mut pm, [24.0, 62.0, 408.0, 526.0], 14.0, 1.0, [255, 255, 255, 0x1A], tf);
    stroke_rrect_dashed(&mut pm, [57.0, 85.0, FLYOUT_CC_WIDTH_DIP, FLYOUT_CC_HEIGHT_DIP], 22.0, 0.9, [4.0, 3.0], [0xF5, 0x9E, 0x0B, 0x44], tf);
    stroke_rrect_dashed(&mut pm, [57.0, 85.0, FLYOUT_CC_WIDTH_DIP, 422.0], 22.0, 1.0, [4.0, 3.0], [0x38, 0xBD, 0xF8, 0x44], tf);
    draw_flyout_panel(&mut pm, [70.0, 98.0, 309.0, 396.0], tf);

    let tile_bg = [255, 255, 255, 0x14];
    let tr = FLYOUT_CC_TILE_RADIUS_DIP;
    // Left tall connectivity tile + right Dark Mode & Power Mode tiles
    fill_rrect(&mut pm, [80.0, 108.0, 140.5, 112.0], tr, tile_bg, tf);
    fill_circle(&mut pm, 104.0, 134.0, 14.0, COLOR_NET_ETHERNET, tf);
    draw_eth_glyph(&mut pm, 104.0, 134.0, COL_WHITE, tf);
    draw_text(&mut pm, "ETHERNET", 126.0, 124.0, 0.95, COL_WHITE, tf);
    draw_text(&mut pm, "CONNECTED", 126.0, 138.0, 0.85, [255, 255, 255, 0x99], tf);
    fill_circle(&mut pm, 104.0, 190.0, 14.0, COLOR_ACCENT_BLUE, tf);
    draw_text_center(&mut pm, "B", 104.0, 190.0, 1.05, COL_WHITE, tf);
    draw_text(&mut pm, "BLUETOOTH", 126.0, 180.0, 0.95, COL_WHITE, tf);
    draw_text(&mut pm, "ON", 126.0, 194.0, 0.85, [255, 255, 255, 0x99], tf);

    fill_rrect(&mut pm, [228.5, 108.0, 140.5, 52.0], tr, tile_bg, tf);
    fill_circle(&mut pm, 252.5, 134.0, 14.0, COLOR_ACCENT_BLUE, tf);
    draw_text(&mut pm, "DARK MODE", 274.0, 124.0, 0.9, COL_WHITE, tf);
    draw_text(&mut pm, "ON", 274.0, 138.0, 0.85, [255, 255, 255, 0x99], tf);

    fill_rrect(&mut pm, [228.5, 168.0, 140.5, 52.0], tr, tile_bg, tf);
    fill_circle(&mut pm, 252.5, 194.0, 14.0, [255, 255, 255, 0x30], tf);
    draw_text(&mut pm, "POWER MODE", 274.0, 184.0, 0.88, COL_WHITE, tf);
    draw_text(&mut pm, "BALANCED", 274.0, 198.0, 0.82, [255, 255, 255, 0x99], tf);

    // Display & Sound sliders (MD-05: w=269, h=26, r=13)
    for (ty, label, fill_w) in [(228.0f32, "DISPLAY", 210.68f32), (306.0, "SOUND", 166.94)] {
        fill_rrect(&mut pm, [80.0, ty, 289.0, 70.0], tr, tile_bg, tf);
        draw_text(&mut pm, label, 92.0, ty + 14.0, 0.95, COL_WHITE, tf);
        fill_rrect(&mut pm, [90.0, ty + 34.0, FLYOUT_CC_SLIDER_W_DIP, FLYOUT_CC_SLIDER_H_DIP], FLYOUT_CC_SLIDER_R_DIP, [255, 255, 255, 0x30], tf);
        fill_rrect(&mut pm, [90.0, ty + 34.0, fill_w, FLYOUT_CC_SLIDER_H_DIP], FLYOUT_CC_SLIDER_R_DIP, COL_WHITE, tf);
    }
    // Now Playing tile
    fill_rrect(&mut pm, [80.0, 384.0, 289.0, 60.0], tr, tile_bg, tf);
    fill_grad_rrect(&mut pm, [92.0, 396.0, 36.0, 36.0], 8.0, &[(0.0, [0x3B, 0x82, 0xF6, 0xFF]), (1.0, [0xA8, 0x55, 0xF7, 0xFF])], true, tf);
    draw_text(&mut pm, "NOW PLAYING", 138.0, 404.0, 0.95, COL_WHITE, tf);
    draw_text(&mut pm, "SAMPLE TRACK", 138.0, 420.0, 0.85, [255, 255, 255, 0x99], tf);

    // Footer buttons (idle #0A84FFD8 = 4.60:1 AA)
    fill_rrect(&mut pm, [80.0, 452.0, 140.5, 32.0], 10.0, [255, 255, 255, 0x13], tf);
    draw_text_center(&mut pm, "SYSTEM SETTINGS", 150.25, 468.0, 0.82, [255, 255, 255, 0xF2], tf);
    fill_rrect(&mut pm, [228.5, 452.0, 140.5, 32.0], 10.0, COLOR_ACCENT_BLUE_IDLE, tf);
    draw_text_center(&mut pm, "MACDOCK SETTINGS", 298.75, 468.0, 0.8, COL_WHITE, tf);

    // Budget zoom box
    fill_rrect(&mut pm, [24.0, 616.0, 408.0, 184.0], 12.0, COL_CARD_DARK, tf);
    stroke_rrect(&mut pm, [24.0, 616.0, 408.0, 184.0], 12.0, 1.0, [255, 255, 255, 0x1A], tf);
    draw_text(&mut pm, "D11 WIDTH BUDGET (335 DIP)", 40.0, 634.0, 1.0, COL_SKY_400, tf);
    draw_text(&mut pm, "PANEL 309 · CW 289 · COL 140.5", 40.0, 662.0, 0.95, COL_SLATE_300, tf);
    draw_text(&mut pm, "SLIDER 269X26 (R=13) · TILE R=12", 40.0, 684.0, 0.95, COL_SLATE_300, tf);
    draw_text(&mut pm, "BORDER #FFFFFF2A (MD-05)", 40.0, 706.0, 0.95, COL_SLATE_300, tf);
    draw_text(&mut pm, "TEXT MAX 83.5 DIP · D12 12.05:1", 40.0, 728.0, 0.95, COLOR_TINT_GREEN, tf);

    // 4x4 matrix: S01..S14 + BUSY + VPN (code, title, sub, is_eth, slashed, circ_col, glyph_col, sub_dot)
    const OFF_CIRC: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x30];
    type NetCard = (&'static str, &'static str, &'static str, bool, bool, [u8; 4], [u8; 4], Option<[u8; 4]>);
    let cells: [NetCard; 16] = [
        ("S01", "ETHERNET", "CONNECTED", true, false, COLOR_NET_ETHERNET, COL_WHITE, None),
        ("S02", "ETHERNET", "WI-FI OFF", true, false, COLOR_NET_ETHERNET, COL_WHITE, Some(COLOR_NET_DUAL_WIFI_OFF)),
        ("S03", "ETHERNET", "WI-FI ON", true, false, COLOR_NET_ETHERNET, COL_WHITE, Some(COLOR_NET_DUAL_WIFI_ON)),
        ("S04", "ETHERNET", "WI-FI: HOME", true, false, COLOR_NET_ETHERNET, COL_WHITE, Some(COLOR_NET_DUAL_WIFI_ON)),
        ("S05", "ETHERNET", "NO INTERNET", true, false, COLOR_NET_LIMITED, COLOR_NET_LIMITED_ON, None),
        ("S06", "ETHERNET", "NO INTERNET", true, false, COLOR_NET_LIMITED, COLOR_NET_LIMITED_ON, Some(COLOR_NET_DUAL_WIFI_OFF)),
        ("S07", "WI-FI", "CAFE", false, false, COLOR_ACCENT_BLUE, COL_WHITE, None),
        ("S08", "ETHERNET", "NO INTERNET", true, false, COLOR_NET_LIMITED, COLOR_NET_LIMITED_ON, Some(COLOR_NET_DUAL_WIFI_ON)),
        ("S09", "WI-FI", "OFFICE", false, false, COLOR_ACCENT_BLUE, COL_WHITE, None),
        ("S10", "WI-FI", "NO INTERNET", false, false, COLOR_NET_LIMITED, COLOR_NET_LIMITED_ON, None),
        ("S11", "WI-FI", "NOT CONNECTED", false, false, COLOR_ACCENT_BLUE, COL_WHITE, None),
        ("S12", "WI-FI", "OFF", false, true, OFF_CIRC, COL_WHITE, None),
        ("S13", "ETHERNET", "DISCONNECTED", true, false, OFF_CIRC, [255, 255, 255, 0x80], None),
        ("S14", "NETWORK", "UNAVAILABLE", false, true, OFF_CIRC, COL_WHITE, None),
        ("BUSY", "WI-FI", "TURNING ON...", false, false, [0x0A, 0x84, 0xFF, 0x99], COL_WHITE, None),
        ("VPN", "WI-FI", "OFFICE", false, false, COLOR_ACCENT_BLUE, COL_WHITE, None),
    ];
    for (idx, &(code, title, sub, is_eth, slashed, circ, glyph, subdot)) in cells.iter().enumerate() {
        let (col, row) = (idx % 4, idx / 4);
        let (x, y) = (456.0 + col as f32 * 243.0, 92.0 + row as f32 * 164.0);
        fill_rrect(&mut pm, [x, y, 231.0, 152.0], 11.0, COL_CARD_DARK, tf);
        stroke_rrect(&mut pm, [x, y, 231.0, 152.0], 11.0, 1.0, if idx >= 14 { [0x63, 0x66, 0xF1, 0x66] } else { [255, 255, 255, 0x1A] }, tf);
        fill_rrect(&mut pm, [x + 8.0, y + 8.0, 36.0, 18.0], 4.0, [255, 255, 255, 0x16], tf);
        draw_text_center(&mut pm, code, x + 26.0, y + 17.0, 0.9, COL_SKY_400, tf);
        fill_rrect(&mut pm, [x + 39.25, y + 25.0, 152.5, 62.0], 14.0, COLOR_FLYOUT_FILL, tf);
        fill_rrect(&mut pm, [x + 45.25, y + 30.0, 140.5, 52.0], tr, COL_TILE_DARK, tf);
        let (ccx, ccy) = (x + 69.25, y + 56.0);
        fill_circle(&mut pm, ccx, ccy, 14.0, circ, tf);
        if is_eth {
            draw_eth_glyph(&mut pm, ccx, ccy, glyph, tf);
        } else {
            draw_wifi_glyph(&mut pm, ccx, ccy + 0.5, glyph, slashed, tf);
        }
        if let Some(sd) = subdot {
            fill_circle(&mut pm, ccx + 10.0, ccy + 10.0, 5.2, COLOR_MENUBAR_SOLID_DARK, tf);
            fill_circle(&mut pm, ccx + 10.0, ccy + 10.0, 4.0, sd, tf);
        }
        if code == "VPN" {
            stroke_circle(&mut pm, ccx, ccy, 16.5, 0.9, [0x38, 0xBD, 0xF8, 0x80], tf);
        }
        draw_text(&mut pm, title, x + 92.25, y + 45.0, 0.9, [255, 255, 255, 0xF2], tf);
        draw_text(&mut pm, sub, x + 92.25, y + 60.0, 0.78, [255, 255, 255, 0x99], tf);
        draw_text(&mut pm, &format!("STATE {code}"), x + 10.0, y + 108.0, 0.85, COL_SLATE_300, tf);
    }
    fill_rrect(&mut pm, [456.0, 748.0, 960.0, 52.0], 10.0, [0x0D, 0x13, 0x20, 0xFF], tf);
    draw_text(&mut pm, "PRIORITY: INTERNET > CONSTRAINED > LOCAL > NONE · LAN TIE-BREAK · VPN 53/131 IGNORED", 470.0, 768.0, 0.95, COL_SKY_400, tf);
    Some(pm)
}

/// Renders `DSG4-M06` — Control Center `Page::Network`, `Page::Power` & Ethernet-only inset (`960×660` DIP).
pub fn render_m06_cc_network_power_pages(scale: f32) -> Option<Pixmap> {
    let (w, h) = (960.0f32, 660.0f32);
    let mut pm = Pixmap::new((w * scale).round() as u32, (h * scale).round() as u32)?;
    let tf = Transform::from_scale(scale, scale);
    draw_canvas_bg(&mut pm, w, h, tf);
    draw_text(&mut pm, "DSG4-M06 PAGE::NETWORK & PAGE::POWER (960X660 DIP)", 24.0, 20.0, 1.3, COL_WHITE, tf);

    // A: Page::Network
    stroke_rrect_dashed(&mut pm, [21.0, 59.0, FLYOUT_CC_WIDTH_DIP, 440.0], 22.0, 1.0, [4.0, 3.0], [0x38, 0xBD, 0xF8, 0x55], tf);
    draw_flyout_panel(&mut pm, [34.0, 72.0, 309.0, 414.0], tf);
    draw_text(&mut pm, "<  NETWORK", 48.0, 88.0, 1.1, COL_WHITE, tf);
    fill_rrect(&mut pm, [44.0, 114.0, 289.0, 48.0], 10.0, [255, 255, 255, 0x12], tf);
    fill_circle(&mut pm, 68.0, 138.0, 12.0, COLOR_NET_ETHERNET, tf);
    draw_eth_glyph(&mut pm, 68.0, 138.0, COL_WHITE, tf);
    draw_text(&mut pm, "ETHERNET · CONNECTED", 88.0, 134.0, 0.9, COL_WHITE, tf);
    fill_rrect(&mut pm, [278.0, 129.0, 42.0, 18.0], 9.0, [0x63, 0x66, 0xF1, 0x44], tf);
    draw_text_center(&mut pm, "VPN", 299.0, 138.0, 0.85, [0xA5, 0xB4, 0xFC, 0xFF], tf);

    draw_text(&mut pm, "WI-FI", 48.0, 180.0, 1.0, COL_WHITE, tf);
    draw_toggle(&mut pm, [292.0, 174.0, 38.0, 20.0], true, tf);
    for (i, ssid) in ["OFFICE-5G", "CAFE-GUEST", "HOME-MESH"].iter().enumerate() {
        let ry = 210.0 + i as f32 * 44.0;
        fill_rrect(&mut pm, [44.0, ry, 289.0, 36.0], 8.0, [255, 255, 255, if i == 0 { 0x1C } else { 0x0C }], tf);
        draw_wifi_glyph(&mut pm, 66.0, ry + 18.0, COL_WHITE, false, tf);
        draw_text(&mut pm, ssid, 88.0, ry + 14.0, 0.95, COL_WHITE, tf);
    }
    // Expanded password field + Join button (hover HC #0066CC)
    fill_rrect(&mut pm, [88.0, 324.0, 175.0, 28.0], 7.0, [255, 255, 255, 0x18], tf);
    stroke_rrect(&mut pm, [88.0, 324.0, 175.0, 28.0], 7.0, 1.5, COL_FOCUS_RING, tf);
    draw_text(&mut pm, "PASSWORD", 98.0, 334.0, 0.9, [255, 255, 255, 0x66], tf);
    fill_rrect(&mut pm, [269.0, 324.0, 56.0, 28.0], 7.0, COLOR_ACCENT_BLUE_HOVER_HC, tf);
    draw_text_center(&mut pm, "JOIN", 297.0, 338.0, 0.95, COL_WHITE, tf);
    draw_text(&mut pm, "NETWORK SETTINGS...", 48.0, 456.0, 0.95, COL_SLATE_300, tf);

    // Middle spec cards
    for (y, h_c, title) in [(72.0f32, 180.0f32, "NETWORK PAGE SPEC"), (268.0, 160.0, "ZEROIZE PASSWORD"), (444.0, 160.0, "POWER BATTERY ADR-01")] {
        fill_rrect(&mut pm, [374.0, y, 212.0, h_c], 12.0, COL_CARD_DARK, tf);
        stroke_rrect(&mut pm, [374.0, y, 212.0, h_c], 12.0, 1.0, [255, 255, 255, 0x1A], tf);
        draw_text(&mut pm, title, 386.0, y + 14.0, 0.9, COL_SKY_400, tf);
    }

    // B: Page::Power
    stroke_rrect_dashed(&mut pm, [604.0, 57.0, FLYOUT_CC_WIDTH_DIP, 366.0], 22.0, 1.0, [4.0, 3.0], [0x38, 0xBD, 0xF8, 0x55], tf);
    draw_flyout_panel(&mut pm, [617.0, 70.0, 309.0, 340.0], tf);
    draw_text(&mut pm, "<  POWER MODE", 631.0, 86.0, 1.1, COL_WHITE, tf);
    fill_rrect(&mut pm, [627.0, 116.0, 289.0, 84.0], 12.0, [255, 255, 255, 0x12], tf);
    draw_text(&mut pm, "18%", 642.0, 130.0, 2.2, COLOR_TINT_ORANGE, tf);
    draw_text(&mut pm, "LOW · ON BATTERY", 700.0, 138.0, 0.95, COLOR_TINT_ORANGE, tf);
    fill_rrect(&mut pm, [642.0, 174.0, 258.0, 10.0], 5.0, [255, 255, 255, 0x20], tf);
    fill_rrect(&mut pm, [642.0, 174.0, 46.0, 10.0], 5.0, COLOR_TINT_ORANGE, tf);
    for (i, mode) in ["EFFICIENCY", "BALANCED", "PERFORMANCE"].iter().enumerate() {
        let ry = 212.0 + i as f32 * 38.0;
        fill_rrect(&mut pm, [627.0, ry, 289.0, 32.0], 8.0, if i == 1 { COLOR_ACCENT_BLUE } else { [255, 255, 255, 0x10] }, tf);
        draw_text(&mut pm, mode, 642.0, ry + 12.0, 0.95, COL_WHITE, tf);
    }
    fill_rrect(&mut pm, [627.0, 336.0, 289.0, 36.0], 8.0, [0xFF, 0x9F, 0x0A, 0x26], tf);
    draw_text(&mut pm, "ENERGY SAVER ACTIVE", 640.0, 350.0, 0.9, [0xFF, 0xD6, 0x8A, 0xFF], tf);

    // C: Ethernet-only inset (no Wi-Fi switch)
    stroke_rrect_dashed(&mut pm, [604.0, 438.0, FLYOUT_CC_WIDTH_DIP, 215.0], 22.0, 1.0, [4.0, 3.0], [0x38, 0xBD, 0xF8, 0x55], tf);
    draw_flyout_panel(&mut pm, [617.0, 451.0, 309.0, 189.0], tf);
    draw_text(&mut pm, "<  NETWORK (NO WI-FI)", 631.0, 468.0, 1.0, COL_WHITE, tf);
    fill_rrect(&mut pm, [627.0, 498.0, 289.0, 84.0], 10.0, [255, 255, 255, 0x10], tf);
    draw_text(&mut pm, "WI-FI ADAPTER NOT DETECTED.", 642.0, 524.0, 0.85, COL_SLATE_300, tf);
    draw_text(&mut pm, "USING ETHERNET", 642.0, 544.0, 0.85, COL_SLATE_400, tf);
    Some(pm)
}

/// Renders `DSG4-M07` — `fly_power` (`216×180` DIP), `MB_DEFBUTTON2` confirm dialogs & `menu::bar_popup` (`1200×560` DIP).
pub fn render_m07_power_flyout_confirm(scale: f32) -> Option<Pixmap> {
    let (w, h) = (1200.0f32, 560.0f32);
    let mut pm = Pixmap::new((w * scale).round() as u32, (h * scale).round() as u32)?;
    let tf = Transform::from_scale(scale, scale);
    draw_canvas_bg(&mut pm, w, h, tf);
    draw_text(&mut pm, "DSG4-M07 FLY_POWER (216X180 DIP), CONFIRM & BAR_POPUP", 28.0, 26.0, 1.35, COL_WHITE, tf);

    // Panel A: fly_power
    fill_rrect(&mut pm, [28.0, 78.0, 318.0, 452.0], 14.0, COL_CARD_DARK, tf);
    stroke_rrect(&mut pm, [28.0, 78.0, 318.0, 452.0], 14.0, 1.0, [255, 255, 255, 0x1A], tf);
    draw_text(&mut pm, "A. FLY_POWER (D4)", 44.0, 96.0, 1.05, COL_SKY_400, tf);
    stroke_rrect_dashed(&mut pm, [112.0, 151.0, FLYOUT_POWER_WIDTH_DIP, FLYOUT_POWER_HEIGHT_DIP], 22.0, 1.0, [4.0, 3.0], [0x38, 0xBD, 0xF8, 0x55], tf);
    draw_flyout_panel(&mut pm, [125.0, 164.0, FLYOUT_POWER_PANEL_W_DIP, FLYOUT_POWER_PANEL_H_DIP], tf);
    let rx = 125.0 + FLYOUT_POWER_PAD_DIP;
    let rw = FLYOUT_POWER_PANEL_W_DIP - 2.0 * FLYOUT_POWER_PAD_DIP;
    let y0 = 164.0 + FLYOUT_POWER_PAD_DIP;
    draw_text(&mut pm, "LOCK SCREEN", rx + 12.0, y0 + 12.0, 0.95, [255, 255, 255, 0xF2], tf);
    fill_rrect(&mut pm, [rx, y0 + FLYOUT_POWER_ROW_H_DIP, rw, FLYOUT_POWER_ROW_H_DIP], FLYOUT_POWER_ROW_R_DIP, [255, 255, 255, 0x1F], tf);
    draw_text(&mut pm, "SLEEP", rx + 12.0, y0 + 44.0, 0.95, COL_WHITE, tf);
    let div_y = y0 + 2.0 * FLYOUT_POWER_ROW_H_DIP;
    fill_rrect(&mut pm, [rx + 6.0, div_y + FLYOUT_POWER_DIV_SLOT_H_DIP / 2.0, rw - 12.0, FLYOUT_POWER_DIV_H_DIP], 0.0, COLOR_POWER_DIVIDER, tf);
    let y2 = div_y + FLYOUT_POWER_DIV_SLOT_H_DIP;
    fill_rrect(&mut pm, [rx, y2, rw, FLYOUT_POWER_ROW_H_DIP], FLYOUT_POWER_ROW_R_DIP, COLOR_POWER_DANGER_HOVER_BG, tf);
    stroke_rrect(&mut pm, [rx - 1.5, y2 - 1.5, rw + 3.0, FLYOUT_POWER_ROW_H_DIP + 3.0], FLYOUT_POWER_ROW_R_DIP + 1.5, 2.0, COL_FOCUS_RING, tf);
    draw_text(&mut pm, "RESTART...", rx + 12.0, y2 + 12.0, 0.95, COLOR_POWER_DANGER_INK, tf);
    draw_text(&mut pm, "SHUT DOWN...", rx + 12.0, y2 + FLYOUT_POWER_ROW_H_DIP + 12.0, 0.95, COLOR_POWER_DANGER_INK, tf);

    // Panel B: 2 confirmation dialogs (MB_DEFBUTTON2)
    fill_rrect(&mut pm, [360.0, 78.0, 480.0, 452.0], 14.0, COL_CARD_DARK, tf);
    stroke_rrect(&mut pm, [360.0, 78.0, 480.0, 452.0], 14.0, 1.0, [255, 255, 255, 0x1A], tf);
    draw_text(&mut pm, "B. CONFIRM DIALOGS (MB_DEFBUTTON2)", 378.0, 94.0, 1.0, COL_SKY_400, tf);
    for (dy, q, act) in [(114.0f32, "RESTART NOW?", "RESTART"), (286.0, "SHUT DOWN NOW?", "SHUT DOWN")] {
        fill_rrect(&mut pm, [378.0, dy, 444.0, 156.0], 12.0, [0x22, 0x22, 0x28, 0xFF], tf);
        stroke_rrect(&mut pm, [378.0, dy, 444.0, 156.0], 12.0, 1.0, [255, 255, 255, 0x24], tf);
        fill_circle(&mut pm, 412.0, dy + 48.0, 16.0, COLOR_POWER_DANGER, tf);
        draw_power_glyph(&mut pm, 412.0, dy + 48.0, COL_WHITE, tf);
        draw_text(&mut pm, q, 442.0, dy + 42.0, 1.25, COL_WHITE, tf);
        // Destructive button (#D92B22, 4.86:1 AA) + Default Cancel (#005FB8 + focus ring)
        fill_rrect(&mut pm, [560.0, dy + 104.0, 114.0, 32.0], 7.0, COLOR_POWER_DANGER_HC, tf);
        draw_text_center(&mut pm, act, 617.0, dy + 120.0, 1.0, COL_WHITE, tf);
        fill_rrect(&mut pm, [686.0, dy + 104.0, 114.0, 32.0], 7.0, [0x00, 0x5F, 0xB8, 0xFF], tf);
        stroke_rrect(&mut pm, [684.0, dy + 102.0, 118.0, 36.0], 9.0, 2.0, COL_FOCUS_RING, tf);
        draw_text_center(&mut pm, "CANCEL", 743.0, dy + 120.0, 1.0, COL_WHITE, tf);
    }

    // Panel C: menu::bar_popup
    fill_rrect(&mut pm, [854.0, 78.0, 318.0, 452.0], 14.0, COL_CARD_DARK, tf);
    stroke_rrect(&mut pm, [854.0, 78.0, 318.0, 452.0], 14.0, 1.0, [255, 255, 255, 0x1A], tf);
    draw_text(&mut pm, "C. MENU::BAR_POPUP", 872.0, 96.0, 1.05, COL_SKY_400, tf);
    fill_rrect(&mut pm, [895.0, 162.0, 236.0, 172.0], 10.0, [0x2A, 0x2A, 0x2E, 0xEE], tf);
    stroke_rrect(&mut pm, [895.0, 162.0, 236.0, 172.0], 10.0, 1.0, FLYOUT_BORDER_COLOR, tf);
    let entries = ["ABOUT THIS PC", "SYSTEM SETTINGS...", "MACDOCK SETTINGS...", "SHOW TRAY ICONS", "LOCK SCREEN", "SLEEP", "QUIT MACDOCK"];
    for (i, e) in entries.iter().enumerate() {
        let ey = 170.0 + i as f32 * 22.0;
        if i == 6 {
            fill_rrect(&mut pm, [901.0, ey - 2.0, 224.0, 22.0], 6.0, COLOR_ACCENT_BLUE, tf);
        }
        draw_text(&mut pm, e, 912.0, ey + 4.0, 0.9, COL_WHITE, tf);
    }
    Some(pm)
}

/// Renders `DSG4-M08` — Hybrid Dock Default (`1440×240` DIP, Dark/Light split, 11 exact `52×52` icons).
pub fn render_m08_dock_hybrid_default(scale: f32) -> Option<Pixmap> {
    let (w, h) = (1440.0f32, 240.0f32);
    let mut pm = Pixmap::new((w * scale).round() as u32, (h * scale).round() as u32)?;
    let tf = Transform::from_scale(scale, scale);
    draw_wallpaper(&mut pm, [0.0, 0.0, 720.0, h], 0.0, true, tf);
    draw_wallpaper(&mut pm, [720.0, 0.0, 720.0, h], 0.0, false, tf);

    let offsets: [f32; 11] = [8.0, 66.0, 124.0, 182.0, 240.0, 306.0, 364.0, 422.0, 488.0, 546.0, 604.0];
    let palette: [([u8; 4], [u8; 4]); 11] = [
        ([0x38, 0xBD, 0xF8, 0xFF], [0xA8, 0x55, 0xF7, 0xFF]), // apps
        ([0x60, 0xA5, 0xFA, 0xFF], [0x1D, 0x4E, 0xD8, 0xFF]), // files
        ([0x38, 0xBD, 0xF8, 0xFF], [0x0A, 0x84, 0xFF, 0xFF]), // browser
        ([0x27, 0x27, 0x2A, 0xFF], [0x11, 0x11, 0x14, 0xFF]), // terminal
        ([0x38, 0xBD, 0xF8, 0xFF], [0x03, 0x69, 0xA1, 0xFF]), // vscode
        ([0xF5, 0x9E, 0x0B, 0xFF], [0xD9, 0x77, 0x06, 0xFF]), // notes
        ([0xFF, 0x5C, 0x7A, 0xFF], [0xE1, 0x1D, 0x48, 0xFF]), // music
        ([0x8E, 0x8E, 0x93, 0xFF], [0x3A, 0x3A, 0x3C, 0xFF]), // settings
        ([0x1E, 0x29, 0x3B, 0xFF], [0x0F, 0x17, 0x2A, 0xFF]), // batteries
        ([0x38, 0xBD, 0xF8, 0xFF], [0x00, 0x55, 0xCC, 0xFF]), // downloads
        ([0xCB, 0xD5, 0xE1, 0xFF], [0x64, 0x74, 0x8B, 0xFF]), // trash
    ];
    for (px, dark) in [(28.0f32, true), (748.0f32, false)] {
        let spec = resolve_glass_surface(22_631, false, dark);
        draw_dock_plate(&mut pm, [px, 86.0, 664.0, DOCK_PLATE_HEIGHT_AT_52_DIP], spec, dark, tf);
        let div_c = if dark { [255, 255, 255, 0x38] } else { [0, 0, 0, 0x28] };
        fill_rrect(&mut pm, [px + 298.5, 105.0, DOCK_DIVIDER_WIDTH_DIP, DOCK_DIVIDER_HEIGHT_DIP], 0.0, div_c, tf);
        fill_rrect(&mut pm, [px + 480.5, 105.0, DOCK_DIVIDER_WIDTH_DIP, DOCK_DIVIDER_HEIGHT_DIP], 0.0, div_c, tf);
        let pb = 86.0 + DOCK_PLATE_HEIGHT_AT_52_DIP;
        for (i, &ox) in offsets.iter().enumerate() {
            let running = (1..=4).contains(&i);
            draw_dock_squircle_icon(&mut pm, px + ox, 99.0, DOCK_ICON_SIZE_DEFAULT_DIP, palette[i].0, palette[i].1, running, i == 2, dark, pb, tf);
        }
        draw_text(&mut pm, if dark { "DSG4-M08 DARK · 11X 52 DIP · 664X78" } else { "DSG4-M08 LIGHT · 5 PIN | 3 REC | 3 TAIL" }, px, 28.0, 1.15, if dark { COL_WHITE } else { COLOR_INK_DARK_PRIMARY }, tf);
    }
    fill_rrect(&mut pm, [719.5, 0.0, 1.0, h], 0.0, [0x80, 0x80, 0x80, 0x66], tf);
    Some(pm)
}

/// Renders `DSG4-M09` — Settings Delta (`Tab 4 140`, `Tab 1 Disabled`, `Tab 2 420`) (`1280×800` DIP).
pub fn render_m09_settings_delta(scale: f32) -> Option<Pixmap> {
    let (w, h) = (1280.0f32, 800.0f32);
    let mut pm = Pixmap::new((w * scale).round() as u32, (h * scale).round() as u32)?;
    let tf = Transform::from_scale(scale, scale);
    draw_canvas_bg(&mut pm, w, h, tf);
    draw_text(&mut pm, "DSG4-M09 SETTINGS DELTA (TAB 4 140 · TAB 1 · TAB 2 420)", 26.0, 26.0, 1.4, COL_WHITE, tf);

    // Panel A: Tab 4 Language & Font (620x140 @ 0.86x = 533.2x120.4)
    fill_rrect(&mut pm, [26.0, 78.0, 604.0, 360.0], 14.0, COL_CARD_DARK, tf);
    stroke_rrect(&mut pm, [26.0, 78.0, 604.0, 360.0], 14.0, 1.0, [255, 255, 255, 0x1A], tf);
    draw_text(&mut pm, "A. TAB 4 LANGUAGE & FONT (H = 140 DIP)", 42.0, 100.0, 1.1, COL_SKY_400, tf);
    fill_rrect(&mut pm, [42.0, 166.0, 533.2, SETTINGS_LANG_CARD_H_DIP * 0.86], 10.3, COL_SETTINGS_CARD, tf);
    stroke_rrect(&mut pm, [42.0, 166.0, 533.2, SETTINGS_LANG_CARD_H_DIP * 0.86], 10.3, 1.0, COL_SETTINGS_BORDER, tf);
    draw_text(&mut pm, "LANGUAGE", 58.0, 184.0, 0.95, COL_WHITE, tf);
    draw_text(&mut pm, "INTERFACE FONT", 58.0, 222.0, 0.95, COL_WHITE, tf);
    draw_text(&mut pm, "ALL APPS", 58.0, 260.0, 0.95, COL_WHITE, tf);
    fill_rrect(&mut pm, [355.04, 252.0, 99.76, 24.08], 5.16, COLOR_ACCENT_BLUE, tf);
    fill_rrect(&mut pm, [458.24, 252.0, 99.76, 24.08], 5.16, [0x18, 0x18, 0x1C, 0xFF], tf);
    draw_text_center(&mut pm, "APPS WINDOW", 404.9, 264.0, 0.78, COLOR_INK_ON_ACCENT_DEEP, tf);
    draw_text_center(&mut pm, "FULL SCREEN", 508.1, 264.0, 0.78, COL_SLATE_300, tf);
    stroke_rrect(&mut pm, [353.32, 250.28, 206.4, 27.52], 6.8, 2.0, COL_FOCUS_RING, tf);
    stroke_rrect_dashed(&mut pm, [42.0, 286.4, 533.2, 30.96], 6.0, 1.0, [4.0, 3.0], [0xFF, 0x45, 0x3A, 0x88], tf);
    draw_text(&mut pm, "REMOVED -36 DIP (R1)", 58.0, 298.0, 0.85, COLOR_POWER_DANGER_INK, tf);
    fill_rrect(&mut pm, [42.0, 336.0, 572.0, 86.0], 10.0, [0x0D, 0x13, 0x20, 0xFF], tf);
    draw_text(&mut pm, "FOCUS TAB 4: LANG -> FONT -> ALL APPS -> RESET -> CONFIG", 56.0, 372.0, 0.9, COL_SLATE_300, tf);

    // Panel C: Tab 1 WinRust Integration (Disabled badge + intact Managed Updates card)
    fill_rrect(&mut pm, [26.0, 452.0, 604.0, 320.0], 14.0, COL_CARD_DARK, tf);
    stroke_rrect(&mut pm, [26.0, 452.0, 604.0, 320.0], 14.0, 1.0, [255, 255, 255, 0x1A], tf);
    draw_text(&mut pm, "C. TAB 1 SPOTLIGHT BADGE & UPDATES", 42.0, 468.0, 1.05, COL_SKY_400, tf);
    fill_rrect(&mut pm, [42.0, 490.0, 533.2, 101.48], 10.3, COL_SETTINGS_CARD, tf);
    stroke_rrect(&mut pm, [42.0, 490.0, 533.2, 101.48], 10.3, 1.0, COL_SETTINGS_BORDER, tf);
    draw_text(&mut pm, "SPOTLIGHT HOTKEY MODE", 58.0, 504.0, 0.9, COL_SLATE_300, tf);
    let badge = resolve_spotlight_badge(SpotlightHotkeyMode::Disabled, true);
    fill_rrect(&mut pm, [463.4, 557.94, 89.44, 18.92], 4.30, COLOR_ACCENT_BLUE, tf);
    stroke_rrect(&mut pm, [461.4, 555.94, 93.44, 22.92], 6.5, 1.6, [0x7B, 0xF0, 0x9B, 0xFF], tf);
    draw_text_center(&mut pm, &badge.to_ascii_uppercase(), 508.12, 567.4, 0.85, COLOR_INK_ON_ACCENT_DEEP, tf);
    fill_rrect(&mut pm, [42.0, 615.48, 533.2, 67.08], 10.3, [0x1A, 0x29, 0x20, 0xFF], tf);
    draw_text(&mut pm, "WINRUST MANAGED UPDATES", 58.0, 632.0, 0.95, COL_WHITE, tf);
    fill_rrect(&mut pm, [310.0, 628.0, 118.0, 18.0], 9.0, COLOR_TINT_GREEN, tf);
    draw_text_center(&mut pm, "ED25519 VERIFIED", 369.0, 637.0, 0.78, [0x05, 0x17, 0x0B, 0xFF], tf);
    fill_rrect(&mut pm, [436.0, 628.0, 120.0, 18.0], 9.0, [0x23, 0x33, 0x2A, 0xFF], tf);
    draw_text_center(&mut pm, "UPDATECHECK=OFF", 496.0, 637.0, 0.78, [0x8B, 0xF5, 0xA8, 0xFF], tf);

    // Panel B: Tab 2 Menu Bar & Flyouts (620x420 @ 0.86x = 533.2x361.2)
    fill_rrect(&mut pm, [650.0, 78.0, 604.0, 694.0], 14.0, COL_CARD_DARK, tf);
    stroke_rrect(&mut pm, [650.0, 78.0, 604.0, 694.0], 14.0, 1.0, [255, 255, 255, 0x1A], tf);
    draw_text(&mut pm, "B. TAB 2 MENU BAR & FLYOUTS (H = 420 DIP)", 666.0, 100.0, 1.1, COL_SKY_400, tf);
    fill_rrect(&mut pm, [666.0, 132.0, 533.2, SETTINGS_MENUBAR_CARD_H_DIP * 0.86], 10.3, COL_SETTINGS_CARD, tf);
    stroke_rrect(&mut pm, [666.0, 132.0, 533.2, SETTINGS_MENUBAR_CARD_H_DIP * 0.86], 10.3, 1.0, COL_SETTINGS_BORDER, tf);
    fill_rrect(&mut pm, [668.0, 204.24, 529.2, SETTINGS_MENUBAR_BAT_ROW_H_DIP * 0.86], 6.0, [0x0A, 0x84, 0xFF, 0x22], tf);
    let rows = ["MENU BAR", "SOLID MENU BAR", "BATTERY PERCENTAGE", "TRAY ICONS", "HIDE TASKBAR", "SHOW RECENTS", "WINDOW FAN", "DOWNLOADS STACK", "WIRELESS BATTERIES", "NOTIFICATION BADGES"];
    let mut ry = 135.44f32;
    for (i, label) in rows.iter().enumerate() {
        let rh = if i == 2 { SETTINGS_MENUBAR_BAT_ROW_H_DIP * 0.86 } else { 34.4 };
        draw_text(&mut pm, label, 682.0, ry + if i == 2 { 9.0 } else { 13.0 }, 0.9, COL_WHITE, tf);
        if i == 2 {
            draw_text(&mut pm, "SHOWN IN CONTROL CENTER", 682.0, ry + 24.0, 0.78, [0xA6, 0xA6, 0xB0, 0xFF], tf);
        }
        draw_toggle(&mut pm, [1152.0, ry + (rh - 17.2) / 2.0, 32.68, 17.2], i != 1 && i != 2, tf);
        ry += rh;
    }
    fill_rrect(&mut pm, [666.0, 505.24, 172.0, 25.8], 7.0, [0x2E, 0x2E, 0x35, 0xFF], tf);
    draw_text_center(&mut pm, "EDIT WIDGETS...", 752.0, 518.1, 0.85, COL_WHITE, tf);
    Some(pm)
}

/// Renders `DSG4-M10` — Widgets (`164×164`) & Win10 Frosted Fallback (`1280×540` DIP, STRICT 0 yellow px).
pub fn render_m10_widgets_win10_fallback(scale: f32) -> Option<Pixmap> {
    let (w, h) = (1280.0f32, 540.0f32);
    let mut pm = Pixmap::new((w * scale).round() as u32, (h * scale).round() as u32)?;
    let tf = Transform::from_scale(scale, scale);
    draw_canvas_bg(&mut pm, w, h, tf);
    draw_text(&mut pm, "DSG4-M10 WIDGETS & WIN10 FALLBACK (0 YELLOW WGC PX)", 28.0, 26.0, 1.35, COL_WHITE, tf);

    // Top widgets strip
    fill_rrect(&mut pm, [28.0, 74.0, 1224.0, 230.0], 14.0, COL_CARD_DARK, tf);
    stroke_rrect(&mut pm, [28.0, 74.0, 1224.0, 230.0], 14.0, 1.0, [255, 255, 255, 0x1A], tf);
    for tx in [56.0f32, 256.0, 456.0] {
        fill_rrect(&mut pm, [tx, 108.0, 164.0, 164.0], 26.0, [0x24, 0x28, 0x34, 0xE8], tf);
        stroke_rrect(&mut pm, [tx, 108.0, 164.0, 164.0], 26.0, 1.0, [255, 255, 255, 0x24], tf);
    }
    // Tile 1: Calendar Dec 2026 (dot 16 = #D92B22, 25 plain)
    draw_text(&mut pm, "DECEMBER", 72.0, 124.0, 0.95, COLOR_BADGE_RED_HC, tf);
    for (i, d) in ["S", "M", "T", "W", "T", "F", "S"].iter().enumerate() {
        draw_text_center(&mut pm, d, 78.0 + i as f32 * 20.0, 144.0, 0.8, COLOR_CAL_WEEKDAY_INK, tf);
    }
    for day in 1..=31usize {
        let cell = 2 + day - 1;
        let (cx, cy) = (78.0 + (cell % 7) as f32 * 20.0, 160.0 + (cell / 7) as f32 * 18.0);
        if day == 16 {
            fill_circle(&mut pm, cx, cy, 8.0, COLOR_BADGE_RED_HC, tf);
        }
        draw_text_center(&mut pm, &day.to_string(), cx, cy, 0.72, COL_WHITE, tf);
    }
    // Tile 2: Countdown empty
    draw_text(&mut pm, "COUNTDOWN", 272.0, 126.0, 0.95, COL_SKY_400, tf);
    draw_text(&mut pm, "SET A DATE IN", 272.0, 162.0, 0.9, COL_SLATE_300, tf);
    draw_text(&mut pm, "EDIT WIDGETS", 272.0, 180.0, 0.9, COL_SLATE_300, tf);
    // Tile 3: Countdown filled ("EVENT" 75)
    draw_text(&mut pm, "EVENT", 472.0, 126.0, 0.95, COLOR_TINT_GREEN, tf);
    draw_text(&mut pm, "75", 472.0, 156.0, 4.2, COL_WHITE, tf);
    draw_text(&mut pm, "DAYS TO GO", 472.0, 218.0, 0.9, COL_SLATE_300, tf);
    draw_text(&mut pm, "1 MAR 2027", 472.0, 236.0, 0.85, COL_SLATE_400, tf);
    // Inspector panel
    fill_rrect(&mut pm, [660.0, 96.0, 566.0, 186.0], 12.0, [0x0D, 0x13, 0x20, 0xFF], tf);
    draw_text(&mut pm, "EDIT WIDGETS INSPECTOR", 680.0, 116.0, 1.05, COL_SKY_400, tf);
    draw_text(&mut pm, "LABEL: EVENT", 680.0, 148.0, 1.0, COL_WHITE, tf);
    draw_text(&mut pm, "DATE:  2027-03-01", 680.0, 174.0, 1.0, COL_WHITE, tf);
    draw_text(&mut pm, "ENTER MM-DD TO REPEAT EVERY YEAR", 680.0, 206.0, 0.9, COL_SLATE_300, tf);

    // Bottom Win10 Frosted Fallback (Dark & Light)
    for (bx, dark, title) in [(28.0f32, true, "WIN10 DARK (#241F1CE0)"), (650.0, false, "WIN10 LIGHT (#F9F7F5E0)")] {
        draw_wallpaper(&mut pm, [bx, 318.0, 602.0, 196.0], 14.0, dark, tf);
        let spec = resolve_glass_surface(19_045, true, dark);
        draw_text(&mut pm, title, bx + 16.0, 330.0, 1.0, if dark { COL_WHITE } else { COLOR_INK_DARK_PRIMARY }, tf);
        // Top bar H=30 DIP
        fill_rrect(&mut pm, [bx + 16.0, 352.0, 570.0, MENUBAR_HEIGHT_DIP], 6.0, spec.fill_rgba, tf);
        stroke_rrect(&mut pm, [bx + 16.5, 352.5, 569.0, 29.0], 5.5, 1.0, spec.hairline_rgba, tf);
        // Dock H=78 DIP (cool/non-yellow icon tints)
        draw_dock_plate(&mut pm, [bx + 57.0, 398.0, 488.0, DOCK_PLATE_HEIGHT_AT_52_DIP], spec, dark, tf);
        let dock_cols = [COLOR_ACCENT_BLUE, COLOR_TINT_PURPLE, COLOR_TINT_GREEN, COLOR_BADGE_RED, COL_SKY_400, COLOR_TINT_PINK, [0x64, 0x74, 0x8B, 0xFF]];
        for (i, &c) in dock_cols.iter().enumerate() {
            draw_dock_squircle_icon(&mut pm, bx + 80.0 + i as f32 * 64.0, 411.0, DOCK_ICON_SIZE_DEFAULT_DIP, c, [c[0] / 2, c[1] / 2, c[2] / 2, 0xFF], i < 3, i == 0, dark, 476.0, tf);
        }
    }
    Some(pm)
}

// Offscreen Renderers v3.0.0 — DSG4-M01 .. DSG4-M14 (1:1 SVG ViewBox & Layout)

#[derive(Clone, Copy)]
enum V3IslandTheme {
    Win11,
    Win10,
    HcDark,
    HcLight,
}

fn v3_island_palette(t: V3IslandTheme) -> ([u8; 4], [u8; 4], f32, [u8; 4], [u8; 4], [u8; 4], [u8; 4]) {
    // (fill, rim, rim_w, fg, sec, muted_nested, card_fill)
    match t {
        V3IslandTheme::Win11 => (
            COLOR_ISLAND_FILL_DARK, [0xFF, 0xFF, 0xFF, 0x24], 1.0,
            COLOR_INK_LIGHT_PRIMARY, COLOR_INK_LIGHT_SECONDARY, COLOR_ISLAND_TEXT_MUTED, [0xFF, 0xFF, 0xFF, 0x14],
        ),
        V3IslandTheme::Win10 => (
            COLOR_WIN10_FALLBACK_DARK, COLOR_WIN10_HAIRLINE_DARK, 1.0,
            COLOR_INK_LIGHT_PRIMARY, COLOR_INK_LIGHT_SECONDARY, COLOR_APPS_EMPTY_DARK, [0xFF, 0xFF, 0xFF, 0x14],
        ),
        V3IslandTheme::HcDark => (
            COLOR_HC_DARK_BG, COLOR_HC_DARK_BORDER, HC_BORDER_WIDTH_DIP,
            COLOR_HC_DARK_FG, COLOR_HC_DARK_FG, COLOR_HC_DARK_FG, COLOR_HC_DARK_BG,
        ),
        V3IslandTheme::HcLight => (
            COLOR_HC_LIGHT_BG, COLOR_HC_LIGHT_BORDER, HC_BORDER_WIDTH_DIP,
            COLOR_HC_LIGHT_FG, COLOR_HC_LIGHT_FG, COLOR_HC_LIGHT_FG, COLOR_HC_LIGHT_BG,
        ),
    }
}

fn v3_sheet_init(w: f32, h: f32, bg: [u8; 4], hdr: [u8; 4], tag: &str, title: &str, scale: f32) -> Option<(Pixmap, Transform)> {
    let mut pm = Pixmap::new((w * scale).round() as u32, (h * scale).round() as u32)?;
    let tf = Transform::from_scale(scale, scale);
    fill_rrect(&mut pm, [0.0, 0.0, w, h], 0.0, bg, tf);
    fill_rrect(&mut pm, [0.0, 0.0, w, 64.0], 0.0, hdr, tf);
    draw_line(&mut pm, 0.0, 64.0, w, 64.0, 1.0, [0x22, 0x2A, 0x3A, 0xFF], tf);
    fill_rrect(&mut pm, [24.0, 18.0, 96.0, 26.0], 6.0, [0x17, 0x25, 0x3D, 0xFF], tf);
    stroke_rrect(&mut pm, [24.5, 18.5, 95.0, 25.0], 6.0, 1.0, COLOR_APPS_FOCUS_RING_DARK, tf);
    draw_text_center(&mut pm, tag, 72.0, 31.0, 1.4, COLOR_APPS_FOCUS_RING_DARK, tf);
    draw_text(&mut pm, title, 136.0, 22.0, 1.8, COLOR_INK_LIGHT_PRIMARY, tf);
    draw_text(&mut pm, "TOKENS V3.0.0 · 1:1 DIP · WCAG 2.2 AA", 136.0, 42.0, 1.05, COL_SLATE_400, tf);
    Some((pm, tf))
}

#[allow(clippy::too_many_arguments)]
fn draw_v3_notch(
    pm: &mut Pixmap,
    x0: f32,
    y0: f32,
    bw: f32,
    h: f32,
    r: f32,
    fill: [u8; 4],
    rim: [u8; 4],
    rim_w: f32,
    shadow: bool,
    tf: Transform,
) {
    if shadow {
        if let Some(sp) = build_notch_path(x0 - 3.0, y0 + 5.0, bw + 6.0, h + 4.0, r + 2.0, ISLAND_SHOULDER_DIP) {
            let mut paint = Paint { anti_alias: true, ..Default::default() };
            paint.set_color(rgba_color([0x00, 0x00, 0x00, 0x5C]));
            pm.fill_path(&sp, &paint, FillRule::Winding, tf, None);
        }
    }
    if let Some(p) = build_notch_path(x0, y0, bw, h, r, ISLAND_SHOULDER_DIP) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(rgba_color(fill));
        pm.fill_path(&p, &paint, FillRule::Winding, tf, None);
    }
    if rim[3] > 0 && rim_w > 0.0 {
        if let Some(rp) = build_notch_rim_inset_path(x0, y0, bw, h, r, ISLAND_SHOULDER_DIP, rim_w * 0.5) {
            let mut paint = Paint { anti_alias: true, ..Default::default() };
            paint.set_color(rgba_color(rim));
            pm.stroke_path(&rp, &paint, &Stroke { width: rim_w, ..Default::default() }, tf, None);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_v3_collapsed_notch(
    pm: &mut Pixmap,
    x0: f32,
    y0: f32,
    outer_w: f32,
    fill: [u8; 4],
    rim: [u8; 4],
    rim_w: f32,
    fg: [u8; 4],
    sec: [u8; 4],
    dot: Option<[u8; 4]>,
    focus: Option<[u8; 4]>,
    tf: Transform,
) {
    let bw = outer_w - 2.0 * ISLAND_SHOULDER_DIP;
    draw_v3_notch(pm, x0, y0, bw, ISLAND_COLLAPSED_H_DIP, ISLAND_COLLAPSED_R_DIP, fill, rim, rim_w, false, tf);
    if let Some(fc) = focus {
        if let Some(fp) = build_notch_rim_inset_path(x0, y0, bw, ISLAND_COLLAPSED_H_DIP, ISLAND_COLLAPSED_R_DIP, ISLAND_SHOULDER_DIP, FOCUS_RING_WIDTH_DIP * 0.5) {
            let mut paint = Paint { anti_alias: true, ..Default::default() };
            paint.set_color(rgba_color(fc));
            pm.stroke_path(&fp, &paint, &Stroke { width: FOCUS_RING_WIDTH_DIP, ..Default::default() }, tf, None);
        }
    }
    let mut tx = x0 + ISLAND_SHOULDER_DIP + ISLAND_COLLAPSED_PAD_X_DIP;
    if let Some(dc) = dot {
        fill_circle(pm, tx + 3.0, y0 + 15.0, 3.0, dc, tf);
        tx += 10.0;
    }
    let t_px = if outer_w <= 174.0 { 1.2 } else { 1.35 };
    let d_px = if outer_w <= 174.0 { 1.0 } else { 1.15 };
    let gap_x = if outer_w <= 174.0 { 56.0 } else { 64.0 };
    draw_text(pm, "6:44 PM", tx, y0 + 10.5, t_px, fg, tf);
    draw_text(pm, "WED 16 DEC", tx + gap_x, y0 + 11.2, d_px, sec, tf);
}

#[allow(clippy::too_many_arguments)]
fn draw_v3_island_shell(
    pm: &mut Pixmap,
    active_tab: usize,
    theme: V3IslandTheme,
    stage_bg: bool,
    tf: Transform,
) {
    if stage_bg {
        fill_rrect(pm, [0.0, 0.0, ISLAND_SURFACE_W_DIP, ISLAND_SURFACE_H_DIP], 10.0, [0x0E, 0x13, 0x1D, 0xFF], tf);
    }
    let (fill, rim, rim_w, fg, sec, muted, _) = v3_island_palette(theme);
    let hc = matches!(theme, V3IslandTheme::HcDark | V3IslandTheme::HcLight);
    draw_v3_notch(
        pm, ISLAND_SHADOW_MARGIN_DIP, 0.0, ISLAND_EXPANDED_BODY_W_DIP,
        ISLAND_EXPANDED_OUTER_H_DIP, ISLAND_EXPANDED_R_DIP, fill, rim, rim_w, !hc, tf,
    );
    let grip = if hc { fg } else { [0xFF, 0xFF, 0xFF, 0x38] };
    fill_rrect(pm, [208.0, 13.0, 32.0, 4.0], 2.0, grip, tf);
    draw_text(pm, "6:44 PM", 44.0, 10.5, 1.35, fg, tf);
    draw_text(pm, "WED 16 DEC", 108.0, 11.2, 1.15, sec, tf);
    draw_chevron_up(pm, 390.0, 15.0, sec, tf);

    let strip_bg = if hc { fill } else { [0xFF, 0xFF, 0xFF, 0x0F] };
    fill_rrect(pm, [44.0, 30.0, ISLAND_CONTENT_W_DIP, ISLAND_TAB_STRIP_H_DIP], 8.0, strip_bg, tf);
    let labels = ["MUSIC", "NOTIFS", "CALENDAR", "HARDWARE"];
    let focus_c = match theme {
        V3IslandTheme::HcDark => COLOR_HC_DARK_FOCUS,
        V3IslandTheme::HcLight => COLOR_HC_LIGHT_FOCUS,
        _ => COLOR_APPS_FOCUS_RING_DARK,
    };
    for (i, label) in labels.iter().enumerate() {
        let bx = 44.0 + i as f32 * (ISLAND_TAB_ITEM_W_DIP + ISLAND_TAB_GAP_DIP);
        let active = i == active_tab;
        if active {
            let af = if hc { fg } else { [0xFF, 0xFF, 0xFF, 0x24] };
            fill_rrect(pm, [bx, 30.0, ISLAND_TAB_ITEM_W_DIP, ISLAND_TAB_STRIP_H_DIP], 8.0, af, tf);
            if hc {
                stroke_rrect(pm, [bx + 1.0, 31.0, ISLAND_TAB_ITEM_W_DIP - 2.0, 28.0], 8.0, HC_FOCUS_RING_WIDTH_DIP, focus_c, tf);
            }
        } else if hc {
            stroke_rrect(pm, [bx + 0.75, 30.75, ISLAND_TAB_ITEM_W_DIP - 1.5, 28.5], 8.0, HC_BORDER_WIDTH_DIP, rim, tf);
        }
        let ink = if active {
            if hc { fill } else { COL_WHITE }
        } else if matches!(theme, V3IslandTheme::Win10) {
            muted
        } else {
            sec
        };
        draw_text_center(pm, label, bx + ISLAND_TAB_ITEM_W_DIP * 0.5, 45.0, 1.08, ink, tf);
    }
    let div_c = if hc { rim } else { COLOR_POWER_DIVIDER };
    draw_line(pm, 44.0, 63.0, 404.0, 63.0, 1.0, div_c, tf);
}

fn draw_v3_tab_music(pm: &mut Pixmap, mode: u8, tf: Transform) {
    let ct = tf.pre_translate(44.0, 66.0);
    if mode == 2 {
        fill_circle(pm, 180.0, 84.0, 26.0, [0xFF, 0xFF, 0xFF, 0x14], ct);
        draw_text_center(pm, "NOTHING PLAYING", 180.0, 128.0, 1.35, COLOR_INK_LIGHT_SECONDARY, ct);
        fill_rrect(pm, [8.0, 160.0, 344.0, 4.0], 2.0, [0xFF, 0xFF, 0xFF, 0x0F], ct);
        fill_circle(pm, 180.0, 188.0, 16.0, [0xFF, 0xFF, 0xFF, 0x14], ct);
        return;
    }
    fill_grad_rrect(pm, [8.0, 18.0, 72.0, 72.0], 10.0, &[(0.0, COLOR_ACCENT_BLUE), (1.0, COLOR_TINT_PURPLE)], true, ct);
    stroke_rrect(pm, [8.5, 18.5, 71.0, 71.0], 10.0, 1.0, [0xFF, 0xFF, 0xFF, 0x24], ct);
    draw_text(pm, "MIDNIGHT SYNTH", 94.0, 28.0, 1.45, COLOR_INK_LIGHT_PRIMARY, ct);
    draw_text(pm, "SYNTHETIC ARTIST", 94.0, 49.0, 1.2, COLOR_INK_LIGHT_SECONDARY, ct);
    draw_text(pm, "LOCAL SESSION ALBUM", 94.0, 67.0, 1.05, COLOR_ISLAND_TEXT_MUTED, ct);
    fill_rrect(pm, [8.0, 118.0, 344.0, 4.0], 2.0, COLOR_ISLAND_BAR_TRACK, ct);
    stroke_rrect(pm, [8.5, 118.5, 343.0, 3.0], 2.0, 1.0, COLOR_POWER_DIVIDER, ct);
    let frac = if mode == 0 { 0.42 } else { 0.68 };
    fill_rrect(pm, [8.0, 118.0, 344.0 * frac, 4.0], 2.0, COLOR_ACCENT_BLUE, ct);
    if mode == 1 {
        fill_circle(pm, 8.0 + 344.0 * frac, 120.0, 6.0, COL_WHITE, ct);
        stroke_circle(pm, 8.0 + 344.0 * frac, 120.0, 6.0, 1.5, COLOR_ACCENT_BLUE, ct);
    }
    draw_text(pm, if mode == 0 { "1:28" } else { "2:19" }, 8.0, 134.0, 1.0, COLOR_INK_LIGHT_SECONDARY, ct);
    draw_text_right(pm, "3:26", 352.0, 134.0, 1.0, COLOR_INK_LIGHT_SECONDARY, ct);
    fill_circle(pm, 124.0, 180.0, 16.0, [0xFF, 0xFF, 0xFF, 0x14], ct);
    draw_text_center(pm, "<<", 124.0, 180.0, 1.1, COLOR_INK_LIGHT_PRIMARY, ct);
    fill_circle(pm, 180.0, 180.0, 20.0, COLOR_ACCENT_BLUE, ct);
    draw_text_center(pm, if mode == 0 { "II" } else { ">" }, 180.0, 180.0, 1.6, COLOR_INK_ON_ACCENT_DEEP, ct);
    fill_circle(pm, 236.0, 180.0, 16.0, [0xFF, 0xFF, 0xFF, 0x14], ct);
    draw_text_center(pm, ">>", 236.0, 180.0, 1.1, COLOR_INK_LIGHT_PRIMARY, ct);
}

fn draw_v3_tab_notif(pm: &mut Pixmap, mode: u8, tf: Transform) {
    let ct = tf.pre_translate(44.0, 66.0);
    if mode == 2 {
        draw_text(pm, "NOTIFICATIONS", 4.0, 10.0, 1.25, COLOR_INK_LIGHT_PRIMARY, ct);
        fill_rrect(pm, [104.0, 6.0, 22.0, 16.0], 8.0, [0xFF, 0xFF, 0xFF, 0x1F], ct);
        draw_text_center(pm, "2", 115.0, 14.0, 1.0, COLOR_INK_LIGHT_PRIMARY, ct);
        draw_text_right(pm, "CLEAR ALL", 348.0, 10.0, 1.1, COLOR_ISLAND_CAL_AWAY, ct);
        for (i, (app, body)) in [("SYSTEM", "SAMPLE UPDATE READY"), ("MAIL", "SYNTHETIC DIGEST")].iter().enumerate() {
            let ry = 40.0 + i as f32 * 58.0;
            fill_rrect(pm, [0.0, ry, 350.0, 46.0], 10.0, [0xFF, 0xFF, 0xFF, 0x14], ct);
            stroke_rrect(pm, [0.5, ry + 0.5, 349.0, 45.0], 10.0, 1.0, [0xFF, 0xFF, 0xFF, 0x1F], ct);
            draw_text(pm, app, 12.0, ry + 10.0, 1.15, COLOR_INK_LIGHT_PRIMARY, ct);
            draw_text(pm, body, 12.0, ry + 27.0, 1.0, COLOR_ISLAND_TEXT_MUTED, ct);
            fill_rrect(pm, [318.0, ry + 11.0, 24.0, 24.0], 6.0, [0xFF, 0xFF, 0xFF, 0x14], ct);
            draw_text_center(pm, "×", 330.0, ry + 23.0, 1.2, COLOR_INK_LIGHT_PRIMARY, ct);
        }
        return;
    }
    if mode == 3 {
        fill_circle(pm, 180.0, 86.0, 26.0, [0xFF, 0xFF, 0xFF, 0x14], ct);
        draw_text_center(pm, "NO NOTIFICATIONS", 180.0, 130.0, 1.3, COLOR_INK_LIGHT_SECONDARY, ct);
        return;
    }
    let ic = if mode == 1 { COLOR_TINT_ORANGE } else { COLOR_INK_LIGHT_SECONDARY };
    fill_circle(pm, 180.0, 68.0, 24.0, [0xFF, 0xFF, 0xFF, 0x14], ct);
    draw_text_center(pm, if mode == 1 { "!" } else { "I" }, 180.0, 68.0, 2.0, ic, ct);
    let msg = if mode == 1 { "NOTIFICATION ACCESS DENIED" } else { "REQUIRES PACKAGE IDENTITY" };
    draw_text_center(pm, msg, 180.0, 114.0, 1.2, COLOR_INK_LIGHT_PRIMARY, ct);
    fill_rrect(pm, [10.0, 140.0, 160.0, 28.0], 8.0, COLOR_ACCENT_BLUE_HOVER_HC, ct);
    draw_text_center(pm, "NOTIF SETTINGS…", 90.0, 154.0, 1.0, COL_WHITE, ct);
    fill_rrect(pm, [178.0, 140.0, 172.0, 28.0], 8.0, [0xFF, 0xFF, 0xFF, 0x1F], ct);
    stroke_rrect(pm, [178.5, 140.5, 171.0, 27.0], 8.0, 1.0, FLYOUT_BORDER_COLOR, ct);
    draw_text_center(pm, "ACTION CENTER", 264.0, 154.0, 1.0, COLOR_INK_LIGHT_PRIMARY, ct);
}

fn draw_v3_tab_cal(pm: &mut Pixmap, away: bool, tf: Transform) {
    let ct = tf.pre_translate(44.0, 66.0);
    if away {
        fill_rrect(pm, [6.0, 0.0, 116.0, 24.0], 6.0, [0xFF, 0xFF, 0xFF, 0x14], ct);
        draw_text(pm, "JANUARY 2027", 14.0, 8.0, 1.2, COLOR_ISLAND_CAL_AWAY, ct);
    } else {
        draw_text(pm, "DECEMBER 2026", 12.0, 8.0, 1.25, COLOR_INK_LIGHT_PRIMARY, ct);
    }
    fill_rrect(pm, [296.0, 0.0, 24.0, 24.0], 6.0, [0xFF, 0xFF, 0xFF, 0x14], ct);
    draw_text_center(pm, "<", 308.0, 12.0, 1.2, COLOR_INK_LIGHT_PRIMARY, ct);
    fill_rrect(pm, [324.0, 0.0, 24.0, 24.0], 6.0, [0xFF, 0xFF, 0xFF, 0x14], ct);
    draw_text_center(pm, ">", 336.0, 12.0, 1.2, COLOR_INK_LIGHT_PRIMARY, ct);
    for (c, wd) in ["S", "M", "T", "W", "T", "F", "S"].iter().enumerate() {
        draw_text_center(pm, wd, 12.0 + c as f32 * 48.0 + 24.0, 33.0, 1.1, COLOR_ISLAND_TEXT_MUTED, ct);
    }
    let start_wd = if away { 5i32 } else { 2i32 };
    let days = 31i32;
    let prev_days = if away { 31i32 } else { 30i32 };
    for idx in 0..42i32 {
        let (r, c) = (idx / 7, idx % 7);
        let cx = 12.0 + c as f32 * 48.0 + 24.0;
        let cy = 42.0 + r as f32 * 24.0 + 12.0;
        let d = idx - start_wd + 1;
        let (num, in_m) = if d < 1 { (prev_days + d, false) } else if d > days { (d - days, false) } else { (d, true) };
        let is_today = !away && in_m && num == 16;
        if is_today {
            fill_circle(pm, cx, cy, 10.5, COLOR_ACCENT_BLUE, ct);
        }
        let ink = if is_today {
            COLOR_INK_ON_ACCENT_DEEP
        } else if !in_m {
            [0xFF, 0xFF, 0xFF, 0x70]
        } else if c == 0 || c == 6 {
            COLOR_INK_LIGHT_SECONDARY
        } else {
            COLOR_INK_LIGHT_PRIMARY
        };
        draw_text_center(pm, &num.to_string(), cx, cy, 1.1, ink, ct);
    }
    fill_rrect(pm, [12.0, 191.0, 336.0, 1.0], 0.0, COLOR_POWER_DIVIDER, ct);
    draw_text(pm, "DATE & TIME SETTINGS…", 12.0, 204.0, 1.1, COLOR_INK_LIGHT_PRIMARY, ct);
    draw_text_right(pm, ">", 346.0, 204.0, 1.1, COLOR_INK_LIGHT_SECONDARY, ct);
}

#[allow(clippy::too_many_arguments)]
fn draw_v3_hwmon_card(
    pm: &mut Pixmap,
    rect: [f32; 4],
    title: &str,
    hero: &str,
    sub: &str,
    frac: Option<f32>,
    bar_col: [u8; 4],
    hint: Option<&str>,
    highlight_disk: bool,
    theme: V3IslandTheme,
    ct: Transform,
) {
    let [x, y, w, h] = rect;
    let (_, rim, rim_w, fg, sec, muted, card_fill) = v3_island_palette(theme);
    let hc = matches!(theme, V3IslandTheme::HcDark | V3IslandTheme::HcLight);
    fill_rrect(pm, rect, 12.0, card_fill, ct);
    let bd = if highlight_disk && !hc { [0xFF, 0x9F, 0x0A, 0x8C] } else if hc { rim } else { [0xFF, 0xFF, 0xFF, 0x1F] };
    stroke_rrect(pm, [x + 0.5, y + 0.5, w - 1.0, h - 1.0], 12.0, if hc { rim_w } else { 1.0 }, bd, ct);
    let lbl_c = if matches!(theme, V3IslandTheme::Win10) { muted } else { sec };
    draw_text(pm, title, x + 12.0, y + 14.0, 1.15, lbl_c, ct);
    if hint.is_some() {
        fill_rrect(pm, [x + 145.0, y + 10.0, 20.0, 20.0], 5.0, [0xFF, 0xFF, 0xFF, if hc { 0x00 } else { 0x14 }], ct);
        draw_text_center(pm, "~", x + 155.0, y + 20.0, 1.1, lbl_c, ct);
    }
    draw_text(pm, hero, x + 12.0, y + 36.0, 2.2, if hero == "N/A" { sec } else { fg }, ct);
    draw_text(pm, sub, x + 12.0, y + 62.0, 1.05, muted, ct);
    let track_c = if hc { card_fill } else { COLOR_ISLAND_BAR_TRACK };
    fill_rrect(pm, [x + 12.0, y + 79.0, 151.0, 6.0], 3.0, track_c, ct);
    stroke_rrect(pm, [x + 12.5, y + 79.5, 150.0, 5.0], 3.0, 1.0, if hc { rim } else { COLOR_POWER_DIVIDER }, ct);
    if let Some(f) = frac {
        let fw = 151.0 * f.clamp(0.0, 1.0);
        if fw > 0.5 {
            fill_rrect(pm, [x + 12.0, y + 79.0, fw, 6.0], 3.0, bar_col, ct);
        }
    }
    if let Some(ht) = hint {
        draw_text(pm, ht, x + 12.0, y + 91.0, 0.9, muted, ct);
    }
}

fn draw_v3_tab_hwmon(pm: &mut Pixmap, variant: u8, theme: V3IslandTheme, tf: Transform) {
    let ct = tf.pre_translate(44.0, 66.0);
    let (cw, ch, gap) = (ISLAND_HWMON_CARD_W_DIP, ISLAND_HWMON_CARD_H_DIP, ISLAND_HWMON_GRID_GAP_DIP);
    let (c_cpu, c_gpu, c_ram, c_dsk) = match theme {
        V3IslandTheme::HcDark => (COLOR_HC_DARK_FOCUS, COLOR_HC_DARK_BORDER, COLOR_HC_DARK_FG, COLOR_HC_DARK_FOCUS),
        V3IslandTheme::HcLight => (COLOR_HC_LIGHT_FOCUS, COLOR_HC_LIGHT_FG, COLOR_HC_LIGHT_FOCUS, COLOR_HC_LIGHT_FG),
        _ => (COLOR_ACCENT_BLUE, COLOR_TINT_PURPLE, COLOR_TINT_GREEN, COLOR_TINT_ORANGE),
    };
    let (cpu, gpu, ram, dsk) = match variant {
        0 => (("24%", "58°C", Some(0.24), c_cpu), ("12%", "46°C", Some(0.12), c_gpu), ("52%", "8.4 GB / 16 GB", Some(0.52), c_ram), ("DISK C:", "10%", "100 GB / 1 TB", Some(0.10), c_dsk, Some("CLICK TO SWITCH DRIVE"), false)),
        1 => (("24%", "58°C", Some(0.24), c_cpu), ("12%", "46°C", Some(0.12), c_gpu), ("52%", "8.4 GB / 16 GB", Some(0.52), c_ram), ("DISK D:", "62%", "1.1 TB / 1.8 TB", Some(0.62), c_dsk, Some("CLICK TO SWITCH DRIVE"), true)),
        2 => (("18%", "N/A", Some(0.18), c_cpu), ("N/A", "N/A", None, c_gpu), ("82%", "13.1 GB / 16 GB", Some(0.82), COLOR_STATUS_WARN), ("DISK E:", "92%", "460 GB / 500 GB", Some(0.92), COLOR_BADGE_RED, Some("CLICK TO SWITCH DRIVE"), false)),
        3 => (("22%", "54°C", Some(0.22), c_cpu), ("8%", "41°C", Some(0.08), c_gpu), ("44%", "7 GB / 16 GB", Some(0.44), c_ram), ("DISK C:", "38%", "190 GB / 500 GB", Some(0.38), c_dsk, None, false)),
        _ => (("15%", "N/A", Some(0.15), c_cpu), ("N/A", "N/A", None, c_gpu), ("36%", "5.8 GB / 16 GB", Some(0.36), c_ram), ("DISK --", "N/A", "NO DRIVES", None, c_dsk, None, false)),
    };
    draw_v3_hwmon_card(pm, [0.0, 0.0, cw, ch], "CPU", cpu.0, cpu.1, cpu.2, cpu.3, None, false, theme, ct);
    draw_v3_hwmon_card(pm, [cw + gap, 0.0, cw, ch], "GPU", gpu.0, gpu.1, gpu.2, gpu.3, None, false, theme, ct);
    draw_v3_hwmon_card(pm, [0.0, ch + gap, cw, ch], "RAM", ram.0, ram.1, ram.2, ram.3, None, false, theme, ct);
    draw_v3_hwmon_card(pm, [cw + gap, ch + gap, cw, ch], dsk.0, dsk.1, dsk.2, dsk.3, dsk.4, dsk.5, dsk.6, theme, ct);
}

#[derive(Clone, Copy)]
enum V3AppsTheme {
    Dark,
    Light,
    HcDark,
    HcLight,
    Win10Dark,
    Win10Light,
}

#[allow(clippy::too_many_arguments)]
fn draw_v3_apps_panel(
    pm: &mut Pixmap,
    pw: f32,
    ph: f32,
    cols: usize,
    theme: V3AppsTheme,
    state: u8, // 0=grouped, 1=focus+rmb, 2=search, 3=loading, 4=empty
    tf: Transform,
) {
    let hc = matches!(theme, V3AppsTheme::HcDark | V3AppsTheme::HcLight);
    let (bg, bd, bd_w, fg, hdr, cnt, empty, div, foc_ring, foc_fill, sb) = match theme {
        V3AppsTheme::Dark => (COLOR_APPS_GLASS_DARK, [0xFF, 0xFF, 0xFF, 0x24], 1.0, [0xFF, 0xFF, 0xFF, 0xF0], [0xFF, 0xFF, 0xFF, 0xD9], COLOR_APPS_COUNT_DARK, COLOR_APPS_EMPTY_DARK, [0xFF, 0xFF, 0xFF, 0x1F], COLOR_APPS_FOCUS_RING_DARK, COLOR_APPS_FOCUS_FILL_DARK, [0xFF, 0xFF, 0xFF, 0x38]),
        V3AppsTheme::Light => (COLOR_APPS_GLASS_LIGHT, [0x18, 0x1C, 0x24, 0x24], 1.0, [0x18, 0x1C, 0x24, 0xF0], [0x18, 0x1C, 0x24, 0xD9], COLOR_APPS_COUNT_LIGHT, COLOR_APPS_EMPTY_LIGHT, [0x18, 0x1C, 0x24, 0x1F], COLOR_APPS_FOCUS_RING_LIGHT, COLOR_APPS_FOCUS_FILL_LIGHT, [0x18, 0x1C, 0x24, 0x3D]),
        V3AppsTheme::Win10Dark => (COLOR_WIN10_FALLBACK_DARK, COLOR_WIN10_HAIRLINE_DARK, 1.0, [0xFF, 0xFF, 0xFF, 0xF0], [0xFF, 0xFF, 0xFF, 0xD9], COLOR_APPS_COUNT_DARK, COLOR_APPS_EMPTY_DARK, [0xFF, 0xFF, 0xFF, 0x1F], COLOR_APPS_FOCUS_RING_DARK, COLOR_APPS_FOCUS_FILL_DARK, [0xFF, 0xFF, 0xFF, 0x38]),
        V3AppsTheme::Win10Light => (COLOR_WIN10_FALLBACK_LIGHT, COLOR_WIN10_HAIRLINE_LIGHT, 1.0, [0x18, 0x1C, 0x24, 0xF0], [0x18, 0x1C, 0x24, 0xD9], COLOR_APPS_COUNT_LIGHT, COLOR_APPS_EMPTY_LIGHT, [0x18, 0x1C, 0x24, 0x1F], COLOR_APPS_FOCUS_RING_LIGHT, COLOR_APPS_FOCUS_FILL_LIGHT, [0x18, 0x1C, 0x24, 0x3D]),
        V3AppsTheme::HcDark => (COLOR_HC_DARK_BG, COLOR_HC_DARK_BORDER, HC_BORDER_WIDTH_DIP, COLOR_HC_DARK_FG, COLOR_HC_DARK_FG, COLOR_HC_DARK_FG, COLOR_HC_DARK_FG, COLOR_HC_DARK_BORDER, COLOR_HC_DARK_FOCUS, COLOR_HC_DARK_BG, COLOR_HC_DARK_BORDER),
        V3AppsTheme::HcLight => (COLOR_HC_LIGHT_BG, COLOR_HC_LIGHT_BORDER, HC_BORDER_WIDTH_DIP, COLOR_HC_LIGHT_FG, COLOR_HC_LIGHT_FG, COLOR_HC_LIGHT_FG, COLOR_HC_LIGHT_FG, COLOR_HC_LIGHT_BORDER, COLOR_HC_LIGHT_FOCUS, COLOR_HC_LIGHT_BG, COLOR_HC_LIGHT_BORDER),
    };
    if !hc {
        fill_rrect(pm, [-4.0, 6.0, pw + 8.0, ph + 4.0], FLYOUT_GLASS_RADIUS_DIP + 2.0, [0, 0, 0, 0x52], tf);
    }
    fill_rrect(pm, [0.0, 0.0, pw, ph], FLYOUT_GLASS_RADIUS_DIP, bg, tf);
    stroke_rrect(pm, [0.75, 0.75, pw - 1.5, ph - 1.5], FLYOUT_GLASS_RADIUS_DIP, bd_w, bd, tf);
    let ct = tf.pre_translate(16.0, 12.0);
    let cw = pw - 32.0;
    let ch = ph - 24.0;
    // Header y=0..31 (HEAD_LINE=31, LIST_Y=40, 0 filter chips)
    draw_text(pm, "A", 4.0, 8.0, 1.8, hdr, ct);
    let title = match state { 2 => "TERM", 4 => "ZZZNOAPP", _ => "APPLICATIONS" };
    draw_text(pm, title, 30.0, 8.0, 1.6, fg, ct);
    for dx in [8.0, 13.0, 18.0] {
        fill_circle(pm, cw - 26.0 + dx, 14.0, 1.3, hdr, ct);
    }
    fill_rrect(pm, [0.0, 31.0, cw, 1.0], 0.0, div, ct);
    if state == 3 || state == 4 {
        let msg = if state == 3 { "LOADING APPS…" } else { "NO RESULTS" };
        draw_text_center(pm, msg, cw * 0.5, APPS_LIST_Y_DIP + (ch - APPS_LIST_Y_DIP) * 0.45, 1.5, empty, ct);
        return;
    }
    let cell_w = cw / cols as f32;
    let sections: &[(&str, usize, usize)] = if state == 2 {
        &[("SEARCH RESULTS", 2, 0)]
    } else if ph <= 420.0 {
        &[("RECENT", 3, 0), ("WINDOWS SYSTEM", 5, 3)]
    } else {
        &[("RECENT", 3, 0), ("WINDOWS SYSTEM", 7, 3), ("WINDOWS TOOLS", 4, 10)]
    };
    let mut cy = APPS_LIST_Y_DIP + APPS_LIST_TOP_PAD_DIP;
    let mut global_idx = 0usize;
    let names = ["TERMINAL", "FILES", "SETTINGS", "EXPLORER", "NOTEPAD", "CALC", "PAINT", "CMD", "POWERSHELL", "TASKMGR", "DEFRAG", "DISK", "EVENT", "REGEDIT"];
    let palette = [COLOR_TINT_GREEN, COLOR_ACCENT_BLUE, COLOR_TINT_PURPLE, COLOR_TINT_ORANGE, COLOR_TINT_PINK, COL_SKY_400];
    for (si, (sname, count, off)) in sections.iter().enumerate() {
        if si > 0 {
            let gap = if si == 1 && state != 2 { APPS_RECENT_GAP_DIP } else { APPS_SECTION_GAP_DIP };
            fill_rrect(pm, [0.0, cy + gap * 0.5, cw, 1.0], 0.0, div, ct);
            cy += gap;
        }
        if cy + APPS_SECTION_HEADER_H_DIP > ch - 4.0 { break; }
        draw_text(pm, sname, 2.0, cy + 10.0, 1.25, hdr, ct);
        draw_text_right(pm, &count.to_string(), cw - 2.0, cy + 11.0, 1.1, cnt, ct);
        cy += APPS_SECTION_HEADER_H_DIP;
        let rows = count.div_ceil(cols);
        for r in 0..rows {
            if cy + 72.0 > ch { break; }
            for c in 0..cols {
                let k = r * cols + c;
                if k >= *count { break; }
                let x = c as f32 * cell_w;
                let focused = (state == 1 || hc) && global_idx == 1;
                if focused {
                    fill_rrect(pm, [x + 4.0, cy - 1.0, cell_w - 8.0, 86.0], 10.0, foc_fill, ct);
                    stroke_rrect(pm, [x + 4.0, cy - 1.0, cell_w - 8.0, 86.0], 10.0, FOCUS_RING_WIDTH_DIP, foc_ring, ct);
                }
                let ic = if hc { fg } else { palette[(*off + k) % palette.len()] };
                let ix = x + (cell_w - 46.0) * 0.5;
                fill_rrect(pm, [ix, cy + 4.0, 46.0, 46.0], 10.0, ic, ct);
                draw_text_center(pm, names[(*off + k) % names.len()], x + cell_w * 0.5, cy + 62.0, 1.0, fg, ct);
                global_idx += 1;
            }
            cy += 88.0;
        }
    }
    let sb_c = if state == 1 { [0xFF, 0xFF, 0xFF, 0x66] } else { sb };
    fill_rrect(pm, [cw + 6.0, APPS_LIST_Y_DIP + 8.0, 4.0, 96.0], 2.0, sb_c, ct);
    if state == 1 {
        fill_rrect(pm, [196.0, 118.0, 196.0, 68.0], 10.0, [0x2A, 0x2A, 0x2E, 0xEE], ct);
        stroke_rrect(pm, [196.5, 118.5, 195.0, 67.0], 10.0, 1.0, [0xFF, 0xFF, 0xFF, 0x2A], ct);
        fill_rrect(pm, [202.0, 124.0, 184.0, 26.0], 6.0, COLOR_ISLAND_CTA_HOVER, ct);
        draw_text(pm, "OPEN", 214.0, 133.0, 1.15, COL_WHITE, ct);
        fill_rrect(pm, [206.0, 153.0, 176.0, 1.0], 0.0, COLOR_POWER_DIVIDER, ct);
        draw_text(pm, "KEEP IN DOCK", 214.0, 162.0, 1.15, COLOR_INK_LIGHT_PRIMARY, ct);
    }
}

/// Renders `DSG4-M01` (`1520×620` DIP) — Top Bar 3-Zone + Collapsed Notch (Transparent Dark & Light).
pub fn render_v3_m01_topbar_notch_transparent(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(
        1520.0, 620.0, [0x0D, 0x10, 0x17, 0xFF], [0x12, 0x16, 0x20, 0xFF],
        "DSG4-M01", "TOP BAR 3-ZONE + COLLAPSED NOTCH (TRANSPARENT)", scale,
    )?;
    for (sy, dark, lbl) in [(96.0, true, "DARK TRANSPARENT (LAYER 3 BYPASS)"), (232.0, false, "LIGHT TRANSPARENT (NOTCH REMAINS DARK)")] {
        draw_text(&mut pm, lbl, 40.0, sy - 14.0, 1.0, COL_SLATE_300, tf);
        draw_wallpaper(&mut pm, [40.0, sy, 1440.0, 96.0], 8.0, dark, tf);
        let st = tf.pre_translate(40.0, sy);
        let bar_c = if dark { [0x24, 0x1F, 0x1C, 0x62] } else { [0xF9, 0xF7, 0xF5, 0x6B] };
        fill_rrect(&mut pm, [0.0, 0.0, 1440.0, MENUBAR_HEIGHT_DIP], 0.0, bar_c, st);
        for i in 0..6 {
            draw_app_icon_18(&mut pm, 15.0 + i as f32 * 30.0, 5.0, i, 1.0, st);
            fill_circle(&mut pm, 24.0 + i as f32 * 30.0, 27.0, 1.5, if i == 0 { COLOR_DOT_FOCUSED } else if dark { COLOR_DOT_DARK_IDLE } else { COLOR_DOT_LIGHT_IDLE }, st);
        }
        draw_min3_right(&mut pm, 1440.0, 0.0, dark, false, st);
        draw_v3_collapsed_notch(&mut pm, 628.0, 0.0, ISLAND_COLLAPSED_W_NOM_DIP, COLOR_ISLAND_FILL_DARK, [0xFF, 0xFF, 0xFF, 0x24], 1.0, COLOR_INK_LIGHT_PRIMARY, COLOR_INK_LIGHT_SECONDARY, None, None, st);
    }
    fill_rrect(&mut pm, [40.0, 352.0, 860.0, 226.0], 12.0, [0x15, 0x19, 0x23, 0xFF], tf);
    draw_text(&mut pm, "3X ZOOM ANATOMY (S = 12.0, R = 15.0, BW = 160.0)", 64.0, 372.0, 1.15, COL_SLATE_300, tf);
    draw_wallpaper(&mut pm, [64.0, 408.0, 812.0, 154.0], 8.0, true, tf);
    let zt = tf.pre_translate(194.0, 408.0).pre_scale(3.0, 3.0);
    draw_v3_collapsed_notch(&mut pm, 0.0, 0.0, ISLAND_COLLAPSED_W_NOM_DIP, COLOR_ISLAND_FILL_DARK, [0xFF, 0xFF, 0xFF, 0x38], 0.5, COLOR_INK_LIGHT_PRIMARY, COLOR_INK_LIGHT_SECONDARY, None, None, zt);
    fill_rrect(&mut pm, [920.0, 352.0, 560.0, 226.0], 12.0, [0x15, 0x19, 0x23, 0xFF], tf);
    draw_text(&mut pm, "4-LAYER RENDER PIPELINE", 944.0, 372.0, 1.15, COL_SLATE_300, tf);
    for (i, line) in ["L3: DYNAMIC ISLAND (BYPASS TEXT_DARK)", "L2: FULL-COLOR APP ICONS", "L1: MONOCHROME CHROME (INVERTS LIGHT)", "L0: BASE + SOLID_MIX + HOVER PILLS"].iter().enumerate() {
        let ry = 408.0 + i as f32 * 36.0;
        fill_rrect(&mut pm, [944.0, ry, 512.0, 30.0], 6.0, if i == 0 { [0x16, 0x24, 0x3A, 0xFF] } else { [0x1A, 0x1F, 0x2C, 0xFF] }, tf);
        draw_text(&mut pm, line, 960.0, ry + 10.0, 1.1, if i == 0 { COLOR_APPS_FOCUS_RING_DARK } else { COL_SLATE_300 }, tf);
    }
    Some(pm)
}

/// Renders `DSG4-M02` (`1520×780` DIP) — Solid Modes, Win10 Fallback & 6 State Cards.
pub fn render_v3_m02_topbar_notch_solid_states(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(
        1520.0, 780.0, [0x0D, 0x10, 0x17, 0xFF], [0x12, 0x16, 0x20, 0xFF],
        "DSG4-M02", "TOP BAR NOTCH — SOLID, WIN10 & INTERACTIVE STATES", scale,
    )?;
    let strips = [
        (96.0, COLOR_MENUBAR_SOLID_DARK, COLOR_ISLAND_FILL_SOLID_DARK, [0xFF, 0xFF, 0xFF, 0x26], true, "SOLID DARK (#0B0B0EFF OVER #1C1C1FFF)"),
        (178.0, COLOR_MENUBAR_SOLID_LIGHT, COLOR_ISLAND_FILL_SOLID_LIGHT, [0xFF, 0xFF, 0xFF, 0x24], false, "SOLID LIGHT (#141418FF OVER #F5F5F7FF)"),
        (260.0, COLOR_WIN10_FALLBACK_DARK, COLOR_WIN10_FALLBACK_DARK, COLOR_WIN10_HAIRLINE_DARK, true, "WIN10 FALLBACK DARK (#241F1CE0)"),
        (342.0, COLOR_WIN10_FALLBACK_LIGHT, COLOR_WIN10_FALLBACK_DARK, COLOR_WIN10_HAIRLINE_DARK, false, "WIN10 FALLBACK LIGHT (#F9F7F5E0)"),
    ];
    for (sy, bar_c, n_fill, n_rim, dark, lbl) in strips {
        draw_text(&mut pm, lbl, 40.0, sy - 14.0, 1.0, COL_SLATE_300, tf);
        let st = tf.pre_translate(40.0, sy);
        fill_rrect(&mut pm, [0.0, 0.0, 1440.0, 52.0], 6.0, [0x22, 0x28, 0x36, 0xFF], st);
        fill_rrect(&mut pm, [0.0, 0.0, 1440.0, MENUBAR_HEIGHT_DIP], 0.0, bar_c, st);
        for i in 0..5 { draw_app_icon_18(&mut pm, 15.0 + i as f32 * 30.0, 5.0, i, 1.0, st); }
        draw_min3_right(&mut pm, 1440.0, 0.0, dark, false, st);
        draw_v3_collapsed_notch(&mut pm, 628.0, 0.0, ISLAND_COLLAPSED_W_NOM_DIP, n_fill, n_rim, 1.0, COLOR_INK_LIGHT_PRIMARY, COLOR_INK_LIGHT_SECONDARY, None, None, st);
    }
    let cards: [(&str, f32, [u8; 4], Option<[u8; 4]>, Option<[u8; 4]>); 6] = [
        ("IDLE (RIM #FFFFFF24)", 184.0, [0xFF, 0xFF, 0xFF, 0x24], None, None),
        ("HOVER (RIM #FFFFFF38, 0 PILL)", 184.0, [0xFF, 0xFF, 0xFF, 0x38], None, None),
        ("FOCUS (2.0 DIP #8AC4FFFF)", 184.0, [0xFF, 0xFF, 0xFF, 0x24], None, Some(COLOR_APPS_FOCUS_RING_DARK)),
        ("MEDIA PLAYING (DOT #30D158)", 200.0, [0xFF, 0xFF, 0xFF, 0x24], Some(COLOR_TINT_GREEN), None),
        ("UNREAD NOTIF (DOT #FF9F0A)", 200.0, [0xFF, 0xFF, 0xFF, 0x24], Some(COLOR_TINT_ORANGE), None),
        ("WIDTH CAP (172 / 184 / 200)", 172.0, [0xFF, 0xFF, 0xFF, 0x38], None, None),
    ];
    for (i, (title, ow, rim, dot, foc)) in cards.iter().enumerate() {
        let cx = 40.0 + (i % 3) as f32 * 487.0;
        let cy = 440.0 + (i / 3) as f32 * 162.0;
        fill_rrect(&mut pm, [cx, cy, 466.0, 146.0], 10.0, [0x15, 0x19, 0x23, 0xFF], tf);
        draw_text(&mut pm, title, cx + 16.0, cy + 16.0, 1.05, COL_SLATE_300, tf);
        fill_rrect(&mut pm, [cx + 16.0, cy + 50.0, 434.0, 82.0], 6.0, [0x1B, 0x21, 0x2E, 0xFF], tf);
        let nx = cx + 233.0 - (*ow * 1.8) * 0.5;
        let ct = tf.pre_translate(nx, cy + 50.0).pre_scale(1.8, 1.8);
        draw_v3_collapsed_notch(&mut pm, 0.0, 0.0, *ow, COLOR_ISLAND_FILL_DARK, *rim, 1.0, COLOR_INK_LIGHT_PRIMARY, COLOR_INK_LIGHT_SECONDARY, *dot, *foc, ct);
    }
    Some(pm)
}

/// Renders `DSG4-M03` (`1440×800` DIP) — Top Bar Narrow Breakpoints Matrix.
pub fn render_v3_m03_topbar_breakpoints(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(
        1440.0, 800.0, [0x0D, 0x10, 0x17, 0xFF], [0x12, 0x16, 0x20, 0xFF],
        "DSG4-M03", "TOP BAR BREAKPOINTS MATRIX (MIN3 + 5-ITEM)", scale,
    )?;
    let rows: [(f32, f32, f32, usize, usize, &str); 6] = [
        (1280.0, 184.0, 548.0, 16, 4, "1280 DIP · MIN3 · NOTCH 184 · VIS 16 · +4 · GAP 28"),
        (1024.0, 184.0, 420.0, 12, 8, "1024 DIP · MIN3 · NOTCH 184 · VIS 12 · +8 · GAP 20"),
        (800.0, 184.0, 308.0, 8, 12, "800 DIP · MIN3 · NOTCH 184 · VIS 8 · +12 · GAP 28"),
        (640.0, 184.0, 228.0, 5, 15, "640 DIP · MIN3 · NOTCH 184 · VIS 5 · +15 · GAP 38"),
        (640.0, 184.0, 178.0, 4, 16, "640 DIP · 5-ITEM · NOTCH 184 CLAMPED · +16 · GAP 18"),
        (640.0, 200.0, 162.0, 3, 17, "640 DIP · 5-ITEM · NOTCH 200 MAX CLAMPED · +17 · GAP 32"),
    ];
    for (ri, (sw, nw, cx, vis, ov, lbl)) in rows.iter().enumerate() {
        let ry = 102.0 + ri as f32 * 72.0;
        draw_text(&mut pm, lbl, 40.0, ry - 12.0, 1.0, COL_SLATE_300, tf);
        let st = tf.pre_translate(40.0, ry);
        fill_rrect(&mut pm, [0.0, 0.0, *sw, MENUBAR_HEIGHT_DIP], 0.0, [0x24, 0x1F, 0x1C, 0xFF], st);
        for i in 0..*vis { draw_app_icon_18(&mut pm, 15.0 + i as f32 * 30.0, 5.0, i, 1.0, st); }
        let ov_x = 10.0 + *vis as f32 * 30.0;
        fill_rrect(&mut pm, [ov_x, 4.0, 30.0, 22.0], 5.0, [0xFF, 0xFF, 0xFF, 0x1A], st);
        draw_text_center(&mut pm, &format!("+{ov}"), ov_x + 15.0, 15.0, 1.0, COLOR_INK_LIGHT_PRIMARY, st);
        draw_v3_collapsed_notch(&mut pm, *cx, 0.0, *nw, COLOR_ISLAND_FILL_DARK, [0xFF, 0xFF, 0xFF, 0x24], 1.0, COLOR_INK_LIGHT_PRIMARY, COLOR_INK_LIGHT_SECONDARY, None, None, st);
        draw_min3_right(&mut pm, *sw, 0.0, true, false, st);
    }
    fill_rrect(&mut pm, [40.0, 528.0, 1360.0, 232.0], 10.0, [0x15, 0x19, 0x23, 0xFF], tf);
    draw_text(&mut pm, "10/10 BREAKPOINTS VERIFIED: LEFT_GAP >= 12.0 DIP · RIGHT_GAP >= 12.0 DIP · 0 OVERLAP", 64.0, 554.0, 1.25, COLOR_TINT_GREEN, tf);
    Some(pm)
}

/// Renders `DSG4-M04` (`1320×740` DIP) — Expanded Shell Anatomy & Analytical Hit-Test Map.
pub fn render_v3_m04_island_shell_anatomy(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(
        1320.0, 740.0, [0x0D, 0x10, 0x17, 0xFF], [0x12, 0x16, 0x20, 0xFF],
        "DSG4-M04", "DYNAMIC ISLAND EXPANDED SHELL ANATOMY", scale,
    )?;
    fill_rrect(&mut pm, [40.0, 80.0, 764.0, 620.0], 12.0, [0x15, 0x19, 0x23, 0xFF], tf);
    draw_text(&mut pm, "SURFACE 448×316 · OUTER 416×300 · CONTENT 360×220 (1.4X)", 64.0, 102.0, 1.15, COL_SLATE_300, tf);
    draw_wallpaper(&mut pm, [72.0, 178.0, 675.2, 482.4], 8.0, true, tf);
    let st = tf.pre_translate(96.0, 178.0).pre_scale(1.4, 1.4);
    draw_v3_island_shell(&mut pm, 0, V3IslandTheme::Win11, false, st);
    stroke_rrect_dashed(&mut pm, [44.0, 66.0, 360.0, 220.0], 6.0, 1.0, [4.0, 3.0], COLOR_APPS_FOCUS_RING_DARK, st);
    draw_text_center(&mut pm, "CONTENT SLOT 360×220 DIP", 224.0, 176.0, 1.35, COLOR_APPS_FOCUS_RING_DARK, st);
    // Hit-test map sampled via live island_layout::point_in_notch
    fill_rrect(&mut pm, [820.0, 80.0, 460.0, 304.0], 12.0, [0x15, 0x19, 0x23, 0xFF], tf);
    draw_text(&mut pm, "HIT-TEST MAP (POINT_IN_NOTCH)", 844.0, 102.0, 1.15, COL_SLATE_300, tf);
    let step = 4.0f32;
    let ht = tf.pre_translate(860.0, 136.0).pre_scale(0.62, 0.62);
    for iy in 0..79 {
        for ix in 0..112 {
            let sx = ix as f32 * step;
            let sy = iy as f32 * step;
            let inside = point_in_notch(sx - 16.0, sy, 392.0, 300.0, 24.0, 12.0);
            let col = if inside { [0x30, 0xD1, 0x58, 0x66] } else { [0xFF, 0x45, 0x3A, 0x44] };
            fill_rrect(&mut pm, [sx, sy, step, step], 0.0, col, ht);
        }
    }
    draw_text(&mut pm, "HTCLIENT", 960.0, 224.0, 1.25, COLOR_TINT_GREEN, tf);
    draw_text(&mut pm, "HTTRANSPARENT", 864.0, 344.0, 1.0, COLOR_BADGE_RED, tf);
    fill_rrect(&mut pm, [820.0, 400.0, 460.0, 300.0], 12.0, [0x15, 0x19, 0x23, 0xFF], tf);
    draw_text(&mut pm, "HEADER 30 + TABS 30 + DIV 6 + CONTENT 220 + PAD 14 = 300", 844.0, 430.0, 0.95, COL_SLATE_300, tf);
    Some(pm)
}

/// Renders `DSG4-M05` (`1440×520` DIP) — Tab #1 / Music = 0 (Playing, Paused/Seek, Empty).
pub fn render_v3_m05_island_tab_music(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(1440.0, 520.0, [0x0A, 0x0D, 0x14, 0xFF], [0x0B, 0x0B, 0x0E, 0xFF], "DSG4-M05", "TAB #1 / MUSIC = 0", scale)?;
    for (i, (px, lbl)) in [(24.0, "PLAYING"), (496.0, "PAUSED / SEEK HOVER"), (968.0, "EMPTY STATE")].iter().enumerate() {
        draw_text(&mut pm, lbl, *px, 90.0, 1.05, COL_SLATE_300, tf);
        let pt = tf.pre_translate(*px, 108.0);
        draw_v3_island_shell(&mut pm, 0, V3IslandTheme::Win11, true, pt);
        draw_v3_tab_music(&mut pm, i as u8, pt);
    }
    Some(pm)
}

/// Renders `DSG4-M06` (`1000×840` DIP) — Tab #2 / Notifications = 1 (Option A).
pub fn render_v3_m06_island_tab_notifications(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(1000.0, 840.0, [0x0A, 0x0D, 0x14, 0xFF], [0x0B, 0x0B, 0x0E, 0xFF], "DSG4-M06", "TAB #2 / NOTIFICATIONS = 1", scale)?;
    let panels = [(28.0, 98.0, 0u8, "NOIDENTITY (DEFAULT)"), (524.0, 98.0, 1, "DENIED"), (28.0, 446.0, 2, "ALLOWED (POPULATED)"), (524.0, 446.0, 3, "ALLOWED (EMPTY)")];
    for (px, py, mode, lbl) in panels {
        draw_text(&mut pm, lbl, px, py - 14.0, 1.0, COL_SLATE_300, tf);
        let pt = tf.pre_translate(px, py);
        draw_v3_island_shell(&mut pm, 1, V3IslandTheme::Win11, true, pt);
        draw_v3_tab_notif(&mut pm, mode, pt);
    }
    fill_rrect(&mut pm, [28.0, 770.0, 944.0, 52.0], 8.0, [0x0B, 0x0B, 0x0E, 0xFF], tf);
    draw_text(&mut pm, "PENDING: REUSE LOADING… · UNSPECIFIED: REUSE NOTIFICATIONS + UNAVAILABLE + 1 CTA · 0 SELF-SIGNED CERT", 44.0, 792.0, 1.0, COL_SLATE_400, tf);
    Some(pm)
}

/// Renders `DSG4-M07` (`1000×560` DIP) — Tab #3 / Calendar = 2 (6×7 Local).
pub fn render_v3_m07_island_tab_calendar(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(1000.0, 560.0, [0x0A, 0x0D, 0x14, 0xFF], [0x0B, 0x0B, 0x0E, 0xFF], "DSG4-M07", "TAB #3 / CALENDAR = 2 (6×7)", scale)?;
    for (px, away, lbl) in [(28.0, false, "CURRENT MONTH (TODAY 16)"), (524.0, true, "AWAY MONTH (JAN 2027)")] {
        draw_text(&mut pm, lbl, px, 84.0, 1.0, COL_SLATE_300, tf);
        let pt = tf.pre_translate(px, 98.0);
        draw_v3_island_shell(&mut pm, 2, V3IslandTheme::Win11, true, pt);
        draw_v3_tab_cal(&mut pm, away, pt);
    }
    Some(pm)
}

/// Renders `DSG4-M08` (`1000×540` DIP) — Tab #4 / HardwareMonitor = 3 (Normal 2×2).
pub fn render_v3_m08_island_tab_hwmon_normal(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(1000.0, 540.0, [0x0A, 0x0D, 0x14, 0xFF], [0x0B, 0x0B, 0x0E, 0xFF], "DSG4-M08", "TAB #4 / HARDWAREMONITOR = 3", scale)?;
    for (px, var, lbl) in [(24.0, 0u8, "DISK C: (DEFAULT)"), (528.0, 1, "DISK D: (AFTER CLICK CYCLE)")] {
        draw_text(&mut pm, lbl, px, 84.0, 1.0, COL_SLATE_300, tf);
        let pt = tf.pre_translate(px, 98.0);
        draw_v3_island_shell(&mut pm, 3, V3IslandTheme::Win11, true, pt);
        draw_v3_tab_hwmon(&mut pm, var, V3IslandTheme::Win11, pt);
    }
    Some(pm)
}

/// Renders `DSG4-M09` (`1440×520` DIP) — Tab #4 / HardwareMonitor = 3 (Degraded & Thresholds).
pub fn render_v3_m09_island_tab_hwmon_degraded(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(1440.0, 520.0, [0x0A, 0x0D, 0x14, 0xFF], [0x0B, 0x0B, 0x0E, 0xFF], "DSG4-M09", "HWMON DEGRADED & THRESHOLDS", scale)?;
    for (px, var, lbl) in [(24.0, 2u8, "VM / N/A + WARN 82% / DANGER 92%"), (496.0, 3, "SINGLE DRIVE (NO CYCLE ICON)"), (968.0, 4, "NO DRIVES (DISK --)")] {
        draw_text(&mut pm, lbl, px, 90.0, 1.0, COL_SLATE_300, tf);
        let pt = tf.pre_translate(px, 108.0);
        draw_v3_island_shell(&mut pm, 3, V3IslandTheme::Win11, true, pt);
        draw_v3_tab_hwmon(&mut pm, var, V3IslandTheme::Win11, pt);
    }
    Some(pm)
}

/// Renders `DSG4-M10` (`1560×760` DIP) — Grouped Apps Menu Dark Glass (5-col & 7-col).
pub fn render_v3_m10_apps_grouped_dark(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(1560.0, 760.0, [0x08, 0x0B, 0x12, 0xFF], [0x0B, 0x0F, 0x17, 0xFF], "DSG4-M10", "GROUPED APPS MENU — DARK GLASS", scale)?;
    draw_wallpaper(&mut pm, [24.0, 76.0, 618.0, 608.0], 14.0, true, tf);
    draw_text(&mut pm, "584×560 DIP · 5 COLS · 0 CHIPS", 41.0, 88.0, 1.0, COL_SLATE_300, tf);
    draw_v3_apps_panel(&mut pm, 584.0, 560.0, 5, V3AppsTheme::Dark, 0, tf.pre_translate(41.0, 108.0));
    draw_wallpaper(&mut pm, [742.0, 76.0, 794.0, 608.0], 14.0, true, tf);
    draw_text(&mut pm, "768×560 DIP · 7 COLS · 0 CHIPS", 755.0, 88.0, 1.0, COL_SLATE_300, tf);
    draw_v3_apps_panel(&mut pm, 768.0, 560.0, 7, V3AppsTheme::Dark, 0, tf.pre_translate(755.0, 108.0));
    fill_rrect(&mut pm, [648.0, 139.0, 88.0, 16.0], 4.0, [0x10, 0x18, 0x27, 0xFF], tf);
    draw_text_center(&mut pm, "HEAD_LINE 31", 692.0, 147.0, 0.85, COLOR_APPS_FOCUS_RING_DARK, tf);
    fill_rrect(&mut pm, [648.0, 162.0, 88.0, 22.0], 4.0, [0x0E, 0x20, 0x17, 0xFF], tf);
    draw_text_center(&mut pm, "LIST_Y 40", 692.0, 173.0, 0.85, COLOR_TINT_GREEN, tf);
    Some(pm)
}

/// Renders `DSG4-M11` (`1440×760` DIP) — Grouped Apps Menu Light Glass & Worst-Case Contrast.
pub fn render_v3_m11_apps_grouped_light(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(1440.0, 760.0, [0x08, 0x0B, 0x12, 0xFF], [0x0B, 0x0F, 0x17, 0xFF], "DSG4-M11", "GROUPED APPS MENU — LIGHT GLASS", scale)?;
    draw_wallpaper(&mut pm, [28.0, 76.0, 628.0, 606.0], 14.0, false, tf);
    draw_text(&mut pm, "BRIGHT WALLPAPER", 50.0, 88.0, 1.0, COLOR_INK_DARK_PRIMARY, tf);
    draw_v3_apps_panel(&mut pm, 584.0, 560.0, 5, V3AppsTheme::Light, 0, tf.pre_translate(50.0, 108.0));
    fill_rrect(&mut pm, [784.0, 76.0, 628.0, 606.0], 14.0, [0x00, 0x00, 0x00, 0xFF], tf);
    draw_text(&mut pm, "DARK WORST-CASE (#000000)", 806.0, 88.0, 1.0, COL_SLATE_300, tf);
    draw_v3_apps_panel(&mut pm, 584.0, 560.0, 5, V3AppsTheme::Light, 0, tf.pre_translate(806.0, 108.0));
    Some(pm)
}

/// Renders `DSG4-M12` (`1440×1380` DIP) — Grouped Apps Interactive States (2×2 + Escape FSM).
pub fn render_v3_m12_apps_interactive_states(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(1440.0, 1380.0, [0x08, 0x0B, 0x12, 0xFF], [0x0B, 0x0F, 0x17, 0xFF], "DSG4-M12", "APPS INTERACTIVE STATES & ESCAPE FSM", scale)?;
    let cells = [
        (28.0, 74.0, 70.0, 100.0, V3AppsTheme::Dark, 1u8, "1. FOCUS + RMB POPUP + SCROLLBAR"),
        (744.0, 74.0, 786.0, 100.0, V3AppsTheme::Dark, 2, "2. LIVE SEARCH FLAT GRID"),
        (28.0, 686.0, 70.0, 712.0, V3AppsTheme::Dark, 3, "3. LOADING (#FFFFFFB0)"),
        (744.0, 686.0, 786.0, 712.0, V3AppsTheme::Light, 4, "4. EMPTY LIGHT WORST-CASE (#181C24B0)"),
    ];
    for (bx, by, px, py, th, st, lbl) in cells {
        fill_rrect(&mut pm, [bx, by, 668.0, 594.0], 14.0, [0x0D, 0x13, 0x20, 0xFF], tf);
        draw_text(&mut pm, lbl, bx + 18.0, by + 12.0, 1.0, COL_SLATE_300, tf);
        draw_v3_apps_panel(&mut pm, 584.0, 560.0, 5, th, st, tf.pre_translate(px, py));
    }
    fill_rrect(&mut pm, [28.0, 1288.0, 1384.0, 80.0], 10.0, [0x0F, 0x15, 0x20, 0xFF], tf);
    draw_text(&mut pm, "ESCAPE_STEPS: 3   QUERYACTIVE -> FOCUSIDLE -> UNFOCUSED -> CLOSED", 48.0, 1322.0, 1.35, COLOR_APPS_FOCUS_RING_DARK, tf);
    Some(pm)
}

/// Renders `DSG4-M13` (`1400×1960` DIP) — Accessibility: High Contrast (Dark/Light) & Win10 Fallback.
pub fn render_v3_m13_a11y_hc_win10_fallback(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(1400.0, 1960.0, [0x08, 0x0B, 0x12, 0xFF], [0x0B, 0x0F, 0x17, 0xFF], "DSG4-M13", "HIGH CONTRAST & WINDOWS 10 FALLBACK", scale)?;
    let rows = [
        (72.0, [0x0D, 0x10, 0x17, 0xFF], "ROW 1 · HIGH CONTRAST DARK", V3AppsTheme::HcDark, V3IslandTheme::HcDark, COLOR_HC_DARK_BG, COLOR_HC_DARK_BORDER, HC_BORDER_WIDTH_DIP, COLOR_HC_DARK_FG, Some(COLOR_HC_DARK_FOCUS)),
        (530.0, [0x15, 0x1B, 0x24, 0xFF], "ROW 2 · HIGH CONTRAST LIGHT (0 #1AEBFF)", V3AppsTheme::HcLight, V3IslandTheme::HcLight, COLOR_HC_LIGHT_BG, COLOR_HC_LIGHT_BORDER, HC_BORDER_WIDTH_DIP, COLOR_HC_LIGHT_FG, Some(COLOR_HC_LIGHT_FOCUS)),
        (988.0, [0x0D, 0x12, 0x1B, 0xFF], "ROW 3 · WIN10 FALLBACK DARK (A11Y-07 #FFFFFFB0)", V3AppsTheme::Win10Dark, V3IslandTheme::Win10, COLOR_WIN10_FALLBACK_DARK, COLOR_WIN10_HAIRLINE_DARK, 1.0, COLOR_INK_LIGHT_PRIMARY, None),
        (1446.0, [0x0D, 0x12, 0x1B, 0xFF], "ROW 4 · WIN10 FALLBACK LIGHT (0 WGC YELLOW)", V3AppsTheme::Win10Light, V3IslandTheme::Win10, COLOR_WIN10_FALLBACK_DARK, COLOR_WIN10_HAIRLINE_DARK, 1.0, COLOR_INK_LIGHT_PRIMARY, None),
    ];
    for (ry, rbg, lbl, at, it, nf, nr, nrw, nfg, nfoc) in rows {
        fill_rrect(&mut pm, [24.0, ry, 1352.0, 446.0], 10.0, rbg, tf);
        stroke_rrect(&mut pm, [24.5, ry + 0.5, 1351.0, 445.0], 10.0, 1.0, [0x2A, 0x3A, 0x54, 0xFF], tf);
        draw_text(&mut pm, lbl, 38.0, ry + 10.0, 1.05, COL_SLATE_300, tf);
        draw_v3_apps_panel(&mut pm, 584.0, 408.0, 5, at, 0, tf.pre_translate(42.0, ry + 30.0));
        let itf = tf.pre_translate(646.0, ry + 14.0);
        draw_v3_island_shell(&mut pm, 3, it, false, itf);
        draw_v3_tab_hwmon(&mut pm, 0, it, itf);
        draw_v3_collapsed_notch(&mut pm, 1096.0, ry + 48.0, ISLAND_COLLAPSED_W_NOM_DIP, nf, nr, nrw, nfg, nfg, None, nfoc, tf);
    }
    fill_rrect(&mut pm, [24.0, 1904.0, 1352.0, 46.0], 8.0, [0x0F, 0x15, 0x20, 0xFF], tf);
    draw_text(&mut pm, "REDUCEMOTION: APPS & ISLAND 150 MS CROSS-FADE · WGC_ENABLED: FALSE ON WIN10", 44.0, 1922.0, 1.15, COL_SLATE_300, tf);
    Some(pm)
}

/// Renders `DSG4-M14` (`1520×1040` DIP) — Motion Curves, Keyframes & Token Swatch Sheet.
pub fn render_v3_m14_motion_tokens_sheet(scale: f32) -> Option<Pixmap> {
    let (mut pm, tf) = v3_sheet_init(1520.0, 1040.0, [0x0D, 0x10, 0x17, 0xFF], [0x12, 0x16, 0x20, 0xFF], "DSG4-M14", "MOTION CURVES, A1 HANDOFF & TOKENS", scale)?;
    fill_rrect(&mut pm, [40.0, 80.0, 710.0, 266.0], 12.0, [0x15, 0x19, 0x23, 0xFF], tf);
    draw_text(&mut pm, "EXPAND 220 MS / COLLAPSE 170 MS / REDUCEMOTION 150 MS", 64.0, 98.0, 1.1, COL_SLATE_300, tf);
    fill_rrect(&mut pm, [92.0, 124.0, 590.0, 152.0], 4.0, [0x0F, 0x13, 0x1C, 0xFF], tf);
    for i in 0..60 {
        let p0 = i as f32 / 60.0;
        let p1 = (i + 1) as f32 / 60.0;
        draw_line(&mut pm, 92.0 + p0 * 590.0, 276.0 - expand_easing(p0) * 144.0, 92.0 + p1 * 590.0, 276.0 - expand_easing(p1) * 144.0, 2.2, COLOR_ACCENT_BLUE, tf);
        draw_line(&mut pm, 92.0 + p0 * 590.0, 276.0 - collapse_easing(1.0 - p0) * 144.0, 92.0 + p1 * 590.0, 276.0 - collapse_easing(1.0 - p1) * 144.0, 2.2, COLOR_TINT_PURPLE, tf);
    }
    fill_rrect(&mut pm, [770.0, 80.0, 710.0, 266.0], 12.0, [0x15, 0x19, 0x23, 0xFF], tf);
    draw_text(&mut pm, "INTERPOLATED KEYFRAMES (S = 12.0 CONST)", 794.0, 98.0, 1.1, COL_SLATE_300, tf);
    for (i, p) in [0.0f32, 0.33, 0.66, 1.0].iter().enumerate() {
        let fr = interpolate_notch(184.0, 416.0, 300.0, expand_easing(*p));
        let kx = 810.0 + i as f32 * 165.0;
        let kt = tf.pre_translate(kx, 140.0).pre_scale(0.32, 0.32);
        draw_v3_notch(&mut pm, (416.0 - fr.outer_w) * 0.5, 0.0, fr.body_w, fr.h, fr.r, COLOR_ISLAND_FILL_DARK, [0xFF, 0xFF, 0xFF, 0x38], 3.0, false, kt);
    }
    fill_rrect(&mut pm, [40.0, 364.0, 1440.0, 206.0], 12.0, [0x15, 0x19, 0x23, 0xFF], tf);
    draw_text(&mut pm, "OPTION A1 HANDOFF: EXPAND SW_SHOW -> CLEAR L3 | COLLAPSE REDRAW L3 -> SW_HIDE", 64.0, 400.0, 1.3, COLOR_TINT_GREEN, tf);
    fill_rrect(&mut pm, [40.0, 588.0, 1440.0, 228.0], 12.0, [0x15, 0x19, 0x23, 0xFF], tf);
    let swatches = [
        ("ISLAND", COLOR_ISLAND_FILL_DARK), ("SOLID D", COLOR_ISLAND_FILL_SOLID_DARK), ("SOLID L", COLOR_ISLAND_FILL_SOLID_LIGHT),
        ("APPS D", COLOR_APPS_GLASS_DARK), ("APPS L", COLOR_APPS_GLASS_LIGHT), ("FOC D", COLOR_APPS_FOCUS_RING_DARK),
        ("FOC L", COLOR_APPS_FOCUS_RING_LIGHT), ("HC D BD", COLOR_HC_DARK_BORDER), ("HC D FOC", COLOR_HC_DARK_FOCUS),
        ("HC L FOC", COLOR_HC_LIGHT_FOCUS), ("WIN10 D", COLOR_WIN10_FALLBACK_DARK), ("WIN10 L", COLOR_WIN10_FALLBACK_LIGHT),
    ];
    for (i, (name, col)) in swatches.iter().enumerate() {
        let sx = 64.0 + i as f32 * 116.0;
        fill_rrect(&mut pm, [sx, 636.0, 100.0, 72.0], 8.0, *col, tf);
        stroke_rrect(&mut pm, [sx + 0.5, 636.5, 99.0, 71.0], 8.0, 1.0, [0xFF, 0xFF, 0xFF, 0x33], tf);
        draw_text_center(&mut pm, name, sx + 50.0, 728.0, 0.95, COL_SLATE_300, tf);
    }
    Some(pm)
}

// Unit Tests (T-PRG4-SA4)

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_parity() {
        // Locked v1 core + v2 retained + v3.0.0 delta constants against design-tokens.json
        assert_eq!(DOCK_ICON_SIZE_DEFAULT_DIP, 52.0);
        assert_eq!(DOCK_MAGNIFY_DEFAULT, 1.75);
        assert_eq!(DOCK_CORNER_RADIUS_DIP, 24.0);
        assert_eq!(DOCK_PAD_VERTICAL_DIP, 13.0);
        assert_eq!(DOCK_PAD_X_DIP, 8.0);
        assert_eq!(DOCK_GAP_DEFAULT_DIP, 6.0);
        assert_eq!(DOCK_PLATE_HEIGHT_AT_52_DIP, 78.0);
        assert!((squircle_radius_dip(52.0) - 11.6324).abs() < 0.01);
        assert_eq!(MENUBAR_HEIGHT_DIP, 30.0);
        assert_eq!(MENUBAR_FONT_PX_DIP, 14.0);
        assert_eq!(MENUBAR_GLYPH_PX_DIP, 15.0);
        assert_eq!(MENUBAR_PAD_X_DIP, 9.0);
        assert_eq!(MENUBAR_GAP_DIP, 1.0);
        assert_eq!(MENUBAR_SIDE_MARGIN_DIP, 10.0);
        assert_eq!(MENUBAR_APP_ICON_DIP, 18.0);
        assert_eq!(MENUBAR_APP_SLOT_W_DIP, 28.0);
        assert_eq!(MENUBAR_APP_GAP_DIP, 2.0);
        assert_eq!(MENUBAR_APP_PITCH_DIP, 30.0);
        assert_eq!(MENUBAR_ZONE_GAP_DIP, 12.0);
        assert_eq!(MENUBAR_OVERFLOW_MIN_W_DIP, 30.0);
        assert_eq!(MENUBAR_RUNNING_DOT_DIP, 3.0);
        assert_eq!(MENUBAR_RUNNING_DOT_CY_DIP, 27.0);
        assert_eq!(MENUBAR_APP_MINIMIZED_OPACITY, 0.84);
        assert_eq!(MENUBAR_APP_MINIMIZED_ALPHA, 214);
        assert_eq!(MENUBAR_APP_MINIMIZED_DOT_ALPHA, 214);
        assert_eq!(DOCK_AUTO_HIDE_TRIGGER_DIP, 3.0);
        assert_eq!(MENUBAR_POWER_GLYPH_DIP, 14.0);
        assert_eq!(MENUBAR_POWER_SLOT_W_DIP, 32.0);
        assert_eq!(MENUBAR_CHEVRON_SLOT_W_DIP, 29.0);
        assert_eq!(MENUBAR_CC_SLOT_W_DIP, 35.0);
        assert_eq!(FLYOUT_MARGIN_DIP, 13.0);
        assert_eq!(FLYOUT_PANEL_RADIUS_DIP, 18.0);
        assert_eq!(FLYOUT_CC_WIDTH_DIP, 335.0);
        assert_eq!(FLYOUT_CC_SLIDER_W_DIP, 269.0);
        assert_eq!(FLYOUT_TRAY_WIDTH_DIP, 335.0);
        assert_eq!(FLYOUT_TRAY_CELL_W_DIP, 56.0);
        assert_eq!(FLYOUT_TRAY_CELL_H_DIP, 38.0);
        assert_eq!(FLYOUT_TRAY_BANNER_H_DIP, 38.0);
        assert_eq!(FLYOUT_CAL_WIDTH_DIP, 306.0);
        assert_eq!(FLYOUT_POWER_WIDTH_DIP, 216.0);
        assert_eq!(FLYOUT_POWER_HEIGHT_DIP, 180.0);
        assert_eq!(FLYOUT_POWER_PANEL_W_DIP, 190.0);
        assert_eq!(FLYOUT_POWER_PANEL_H_DIP, 154.0);
        assert_eq!(FLYOUT_BORDER_COLOR, [0xFF, 0xFF, 0xFF, 0x2A]);
        assert_eq!(FLYOUT_CC_TILE_RADIUS_DIP, 12.0);
        assert_eq!(FLYOUT_CC_SLIDER_H_DIP, 26.0);
        assert_eq!(FLYOUT_CC_SLIDER_R_DIP, 13.0);
        assert_eq!(SETTINGS_LANG_CARD_H_DIP, 140.0);
        assert_eq!(SETTINGS_MENUBAR_CARD_H_DIP, 420.0);
        assert_eq!(SETTINGS_MENUBAR_BAT_ROW_H_DIP, 48.0);
        assert_eq!(MOTION_GENIE_REDUCE_MIN_MS, 150);
        assert_eq!(MOTION_GENIE_REDUCE_RES_MS, 134);
        assert_eq!(MOTION_PANEL_OUT_MS, 140);
        assert_eq!(SPOTLIGHT_TOP_RATIO, 0.22);
        assert_eq!(SPOTLIGHT_GLASS_RADIUS_DIP, 26.0);
        assert_eq!(COLOR_FLYOUT_FILL, [0x1C, 0x1C, 0x22, 0x73]);
        assert_eq!(COLOR_ACCENT_BLUE, [0x0A, 0x84, 0xFF, 0xFF]);
        assert_eq!(COLOR_ACCENT_BLUE_IDLE, [0x0A, 0x84, 0xFF, 0xD8]);
        assert_eq!(COLOR_ACCENT_BLUE_HOVER_HC, [0x00, 0x66, 0xCC, 0xFF]);
        assert_eq!(COLOR_CAL_WEEKDAY_INK, [0xFF, 0xFF, 0xFF, 0x80]);
        assert_eq!(COLOR_NET_LIMITED, [0xFF, 0xD6, 0x0A, 0xFF]);
        assert_eq!(COLOR_NET_LIMITED_ON, COLOR_INK_DARK_PRIMARY);
        assert_eq!(COLOR_BADGE_RED, [0xFF, 0x45, 0x3A, 0xFF]);
        assert_eq!(COLOR_BADGE_RED_HC, [0xD9, 0x2B, 0x22, 0xFF]);
        assert_eq!(COLOR_POWER_DANGER_HC, COLOR_BADGE_RED_HC);
        assert_eq!(COLOR_POWER_DANGER_INK, [0xFF, 0xB4, 0xAE, 0xFF]);
        assert_eq!(COLOR_POWER_DANGER_HOVER_BG, [0x38, 0x1E, 0x21, 0xFF]);
        assert_eq!(COLOR_GLASS_DARK_TINT, [0x24, 0x1F, 0x1C, 0x59]);
        assert_eq!(COLOR_GLASS_LIGHT_TINT, [0xF9, 0xF7, 0xF5, 0x59]);
        assert_eq!(TRAY_FILTER_BANNER_TEXT.chars().count(), 68);

        // v3.0.0 delta constants (78 pub const) + island_layout / island_fsm mirror parity
        assert_eq!(HC_DETECTION_API, "SPI_GETHIGHCONTRAST");
        assert_eq!((HC_BORDER_WIDTH_DIP, HC_FOCUS_RING_WIDTH_DIP, FOCUS_RING_WIDTH_DIP), (1.5, 2.0, 2.0));
        assert_eq!((COLOR_HC_DARK_BG, COLOR_HC_DARK_FG, COLOR_HC_DARK_FOCUS, COLOR_HC_DARK_BORDER), ([0, 0, 0, 255], [255, 255, 255, 255], [255, 255, 0, 255], [0x1A, 0xEB, 0xFF, 255]));
        assert_eq!((COLOR_HC_LIGHT_BG, COLOR_HC_LIGHT_FG, COLOR_HC_LIGHT_FOCUS, COLOR_HC_LIGHT_BORDER), ([255, 255, 255, 255], [0, 0, 0, 255], [0, 0, 0x80, 255], [0, 0, 0, 255]));
        assert_eq!(APPS_ESCAPE_STEPS, 3);
        assert_eq!((APPS_WINDOW_MAX_WIDTH_DIP, APPS_WINDOW_MAX_HEIGHT_DIP, APPS_WINDOW_SAFE_INSET_DIP), (960.0, 720.0, 24.0));
        assert_eq!((APPS_LIST_Y_DIP, APPS_LIST_TOP_PAD_DIP, APPS_LIST_BOTTOM_PAD_DIP, APPS_SECTION_HEADER_H_DIP, APPS_SECTION_GAP_DIP, APPS_RECENT_GAP_DIP), (40.0, 4.0, 12.0, 30.0, 14.0, 16.0));
        assert_eq!((COLOR_APPS_FOCUS_RING_DARK, COLOR_APPS_FOCUS_RING_LIGHT), ([0x8A, 0xC4, 0xFF, 0xFF], [0x00, 0x55, 0xB3, 0xFF]));
        assert_eq!((COLOR_APPS_EMPTY_DARK, COLOR_APPS_EMPTY_LIGHT, COLOR_APPS_COUNT_DARK, COLOR_APPS_COUNT_LIGHT), ([0xFF, 0xFF, 0xFF, 0xB0], [0x18, 0x1C, 0x24, 0xB0], [0xFF, 0xFF, 0xFF, 0xB0], [0x18, 0x1C, 0x24, 0xB8]));
        assert_eq!((COLOR_APPS_FOCUS_FILL_DARK, COLOR_APPS_FOCUS_FILL_LIGHT, COLOR_APPS_GLASS_DARK, COLOR_APPS_GLASS_LIGHT), ([0xFF, 0xFF, 0xFF, 0x24], [0x18, 0x1C, 0x24, 0x24], [0x18, 0x1B, 0x20, 0x73], [0xF8, 0xF9, 0xFC, 0x6B]));
        assert_eq!((COLOR_WIN10_MUTED_DARK, COLOR_WIN10_MUTED_LIGHT, COLOR_ISLAND_TEXT_MUTED), ([0xFF, 0xFF, 0xFF, 0x98], [0x18, 0x1C, 0x24, 0xB8], [0xFF, 0xFF, 0xFF, 0x98]));
        assert_eq!((COLOR_ISLAND_FILL_DARK, COLOR_ISLAND_FILL_SOLID_DARK, COLOR_ISLAND_FILL_SOLID_LIGHT), ([0x1C, 0x1C, 0x1F, 0xF2], [0x0B, 0x0B, 0x0E, 0xFF], [0x14, 0x14, 0x18, 0xFF]));
        assert_eq!((COLOR_ISLAND_CAL_AWAY, COLOR_ISLAND_CTA_HOVER, COLOR_ISLAND_BAR_TRACK), ([0x8A, 0xC4, 0xFF, 0xFF], [0x00, 0x55, 0xB3, 0xFF], [0x00, 0x00, 0x00, 0x73]));
        assert_eq!((ISLAND_HWMON_CARD_W_DIP, ISLAND_HWMON_CARD_H_DIP, ISLAND_HWMON_GRID_GAP_DIP), (175.0, 105.0, 10.0));
        assert!(FLYOUT_CAL_RETIRED);
        use crate::island_layout as il;
        assert_eq!((ISLAND_SHOULDER_DIP, ISLAND_COLLAPSED_H_DIP, ISLAND_COLLAPSED_R_DIP), (il::SHOULDER_DIP, il::COLLAPSED_H_DIP, il::COLLAPSED_R_DIP));
        assert_eq!((ISLAND_COLLAPSED_BODY_MIN_DIP, ISLAND_COLLAPSED_BODY_NOM_DIP, ISLAND_COLLAPSED_BODY_MAX_DIP), (il::COLLAPSED_BODY_MIN_DIP, il::COLLAPSED_BODY_NOM_DIP, il::COLLAPSED_BODY_MAX_DIP));
        assert_eq!((ISLAND_COLLAPSED_W_MIN_DIP, ISLAND_COLLAPSED_W_NOM_DIP, ISLAND_COLLAPSED_W_MAX_DIP), (il::COLLAPSED_W_MIN_DIP, il::COLLAPSED_W_NOM_DIP, il::COLLAPSED_W_MAX_DIP));
        assert_eq!((ISLAND_COLLAPSED_PAD_X_DIP, ISLAND_COLLAPSED_INDICATOR_W_DIP), (il::COLLAPSED_PAD_X_DIP, il::COLLAPSED_INDICATOR_W_DIP));
        assert_eq!((ISLAND_EXPANDED_OUTER_W_DIP, ISLAND_EXPANDED_OUTER_H_DIP, ISLAND_EXPANDED_BODY_W_DIP, ISLAND_EXPANDED_R_DIP), (il::EXPANDED_OUTER_W_DIP, il::EXPANDED_OUTER_H_DIP, il::EXPANDED_BODY_W_DIP, il::EXPANDED_R_DIP));
        assert_eq!((ISLAND_SHADOW_MARGIN_DIP, ISLAND_SURFACE_W_DIP, ISLAND_SURFACE_H_DIP), (il::SHADOW_MARGIN_DIP, il::SURFACE_W_DIP, il::SURFACE_H_DIP));
        assert_eq!((ISLAND_HEADER_H_DIP, ISLAND_TAB_STRIP_H_DIP, ISLAND_TAB_ITEM_W_DIP, ISLAND_TAB_GAP_DIP, ISLAND_DIVIDER_H_DIP), (il::HEADER_H_DIP, il::TAB_STRIP_H_DIP, il::TAB_ITEM_W_DIP, il::TAB_GAP_DIP, il::DIVIDER_H_DIP));
        assert_eq!((ISLAND_CONTENT_W_DIP, ISLAND_CONTENT_H_DIP, ISLAND_BOTTOM_PAD_DIP, ISLAND_BEZIER_KAPPA), (il::CONTENT_W_DIP, il::CONTENT_H_DIP, il::BOTTOM_PAD_DIP, il::BEZIER_KAPPA));
        assert_eq!(ISLAND_TAB_COUNT, il::TAB_COUNT);
        use crate::island_fsm as ifsm;
        assert_eq!((MOTION_ISLAND_EXPAND_MS, MOTION_ISLAND_COLLAPSE_MS, MOTION_ISLAND_REDUCE_FADE_MS), (ifsm::EXPAND_MS, ifsm::COLLAPSE_MS, ifsm::REDUCE_FADE_MS));
        assert_eq!((ISLAND_ANTI_REOPEN_MS, ISLAND_BUFFER_DROP_IDLE_MS), (ifsm::ANTI_REOPEN_MS, ifsm::BUFFER_DROP_IDLE_MS));
    }

    #[test]
    fn magnification_and_dpi() {
        assert_eq!(magnified_icon_size_dip(0.0, 52.0, 1.75, 2.5).round() as u32, 91);
        assert_eq!(magnified_icon_size_dip(1.0, 52.0, 1.75, 2.5).round() as u32, 78);
        assert_eq!(magnified_icon_size_dip(2.0, 52.0, 1.75, 2.5).round() as u32, 56);
        assert_eq!(magnified_icon_size_dip(2.5, 52.0, 1.75, 2.5).round() as u32, 52);
        assert_eq!(magnified_icon_size_dip(4.0, 52.0, 1.75, 2.5).round() as u32, 52);

        assert_eq!([96, 120, 144, 192].map(|dpi| dip_to_px(52.0, dpi)), [52, 65, 78, 104]);
        assert_eq!([96, 120, 144, 192].map(|dpi| dip_to_px(30.0, dpi)), [30, 38, 45, 60]);
        assert_eq!([96, 120, 144, 192].map(|dpi| dip_to_px(24.0, dpi)), [24, 30, 36, 48]);
        assert_eq!(hairline_px(1.0), 1.0);
        assert_eq!(hairline_px(0.75), 1.0);

        assert!(monitor_has_menubar(true));
        assert!(!monitor_has_menubar(false));
        const { assert!(!SECONDARY_MONITOR_HAS_MENUBAR) };
    }

    #[test]
    fn win10_fallback() {
        let w10_dark = resolve_glass_surface(19_045, false, true);
        assert_eq!(w10_dark.tier, GlassTier::Win10FrostedFallback);
        assert!(!w10_dark.live_glass && !w10_dark.wgc_enabled && !w10_dark.yellow_border_possible);
        assert_eq!(w10_dark.fill_rgba, [0x24, 0x1F, 0x1C, 0xE0]);
        assert_eq!(w10_dark.hairline_rgba, COLOR_WIN10_HAIRLINE_DARK);

        let w10_light = resolve_glass_surface(19_045, false, false);
        assert!(!w10_light.live_glass && !w10_light.wgc_enabled);
        assert_eq!(w10_light.fill_rgba, [0xF9, 0xF7, 0xF5, 0xE0]);
        assert_eq!(w10_light.hairline_rgba, COLOR_WIN10_HAIRLINE_LIGHT);

        let w11_noborder = resolve_glass_surface(22_631, true, true);
        assert_eq!(w11_noborder.tier, GlassTier::Win10FrostedFallback);
        assert!(!w11_noborder.wgc_enabled);

        let w11_ok = resolve_glass_surface(22_631, false, true);
        assert_eq!(w11_ok.tier, GlassTier::Win11LiveGlass);
        assert!(w11_ok.live_glass && w11_ok.wgc_enabled);
        assert_eq!(w11_ok.fill_rgba, COLOR_GLASS_DARK_TINT);
    }

    #[test]
    fn tray_onedrive_filter() {
        assert!(parse_hide_onedrive_cfg(None));
        assert!(parse_hide_onedrive_cfg(Some("hide_onedrive=1\n")));
        assert!(parse_hide_onedrive_cfg(Some("# comment\nother=0\n")));
        assert!(!parse_hide_onedrive_cfg(Some("hide_onedrive=0\n")));
        assert!(is_onedrive_tray_item("OneDrive.exe", ""));
        assert!(is_onedrive_tray_item("sync.exe", "OneDrive - Personal (Up to date)"));
        assert!(!is_onedrive_tray_item("Discord.exe", "Discord"));
        assert_eq!(tray_filter_badge(5, 1), "5 aktif · 1 disaring");
        assert_eq!(tray_filter_badge(6, 0), "6 aktif");
        assert!(TRAY_FILTER_BANNER_TEXT.contains("hide_onedrive=1"));
    }

    #[test]
    fn onedrive_cfg_dedup_bom_and_semicolon() {
        assert!(!parse_hide_onedrive_cfg(Some("\u{feff}hide_onedrive=0 ; inline comment\n")));
        assert!(!parse_hide_onedrive_cfg(Some("; full comment\nhide_onedrive = false # trailing\n")));
        assert!(!parse_hide_onedrive_cfg(Some("hide_onedrive=off\n")));
        assert!(!parse_hide_onedrive_cfg(Some("hide_onedrive=no\n")));
        assert!(parse_hide_onedrive_cfg(Some("\u{feff}hide_onedrive=true ; keep hidden\n")));
        assert!(parse_hide_onedrive_cfg(Some("hide_onedrive=yes\n")));
        assert!(parse_hide_onedrive_cfg(Some("hide_onedrive=on\n")));
    }

    #[test]
    fn spotlight_badge_and_reduce_motion() {
        assert_eq!(resolve_spotlight_badge(SpotlightHotkeyMode::Auto, true), "Ctrl+Alt+Space");
        assert_eq!(resolve_spotlight_badge(SpotlightHotkeyMode::Auto, false), "Alt+Space");
        assert_eq!(resolve_spotlight_badge(SpotlightHotkeyMode::AltSpace, true), "Alt+Space");
        assert_eq!(resolve_spotlight_badge(SpotlightHotkeyMode::CtrlAltSpace, false), "Ctrl+Alt+Space");
        assert_eq!(resolve_spotlight_badge(SpotlightHotkeyMode::Disabled, true), "Disabled");
        assert_eq!(SpotlightHotkeyMode::parse("ctrl_alt_space"), SpotlightHotkeyMode::CtrlAltSpace);

        let std_m = motion_policy(false);
        assert_eq!(std_m.genie_minimize_ms, 560);
        assert_eq!(std_m.genie_restore_ms, 500);
        assert_eq!(std_m.panel_in_ms, 170);
        assert_eq!(std_m.glass_in_ms, 420);
        assert!(std_m.launch_bounce);

        let red_m = motion_policy(true);
        assert_eq!(red_m.genie_minimize_ms, 150);
        assert_eq!(red_m.genie_restore_ms, 134);
        assert_eq!(red_m.panel_in_ms, 0);
        assert_eq!(red_m.glass_in_ms, 150);
        assert!(!red_m.launch_bounce);
    }

    #[test]
    fn render_surface_smoke() {
        type RenderCase = (&'static str, (u32, u32), fn(f32) -> Option<Pixmap>);
        let cases: [RenderCase; 10] = [
            ("DSG4-M01", (1440, 260), render_m01_topbar_3zone),
            ("DSG4-M02", (1920, 380), render_m02_running_apps_overflow),
            ("DSG4-M03", (1200, 540), render_m03_calendar_trayfly),
            ("DSG4-M04", (1600, 900), render_m04_upward_genie_keyframes),
            ("DSG4-M05", (1440, 820), render_m05_cc_network_tile),
            ("DSG4-M06", (960, 660), render_m06_cc_network_power_pages),
            ("DSG4-M07", (1200, 560), render_m07_power_flyout_confirm),
            ("DSG4-M08", (1440, 240), render_m08_dock_hybrid_default),
            ("DSG4-M09", (1280, 800), render_m09_settings_delta),
            ("DSG4-M10", (1280, 540), render_m10_widgets_win10_fallback),
        ];
        for (name, (ew, eh), f) in cases {
            for scale in [1.0f32, 2.0f32] {
                let pm = f(scale).unwrap_or_else(|| panic!("{name} failed at scale {scale}"));
                assert_eq!(pm.width(), (ew as f32 * scale).round() as u32, "{name} width");
                assert_eq!(pm.height(), (eh as f32 * scale).round() as u32, "{name} height");
                assert!(pm.data().iter().any(|&b| b != 0), "{name} blank surface");
                if name == "DSG4-M01" {
                    // Layer 2 non-invert guard on both Light strips (y=95..113 & y=199..217 DIP)
                    for (y0, y1) in [(95.0f32, 113.0f32), (199.0, 217.0)] {
                        let (mut bright, mut saturated) = (0usize, 0usize);
                        for py in (y0 * scale) as u32..(y1 * scale) as u32 {
                            for px in (15.0 * scale) as u32..(183.0 * scale) as u32 {
                                if let Some(p) = pm.pixel(px, py) {
                                    if p.red() > 200 && p.green() > 200 && p.blue() > 200 {
                                        bright += 1;
                                    }
                                    let mx = p.red().max(p.green()).max(p.blue());
                                    let mn = p.red().min(p.green()).min(p.blue());
                                    if mx.saturating_sub(mn) > 60 {
                                        saturated += 1;
                                    }
                                }
                            }
                        }
                        assert!(bright > 0 && saturated > 0, "DSG4-M01 light strip icon Layer 2 non-invert guard failed at y={y0}");
                    }
                }
                if name == "DSG4-M10" {
                    let yellow = pm
                        .pixels()
                        .iter()
                        .filter(|p| p.red() >= 230 && p.green() >= 195 && p.blue() <= 65)
                        .count();
                    assert_eq!(yellow, 0, "DSG4-M10 must have strictly 0 WGC yellow pixels, found {yellow}");
                }
            }
        }
    }

    #[test]
    fn render_v3_surface_smoke() {
        type RenderCase = (&'static str, (u32, u32), fn(f32) -> Option<Pixmap>);
        let cases: [RenderCase; 14] = [
            ("DSG4-M01", (1520, 620), render_v3_m01_topbar_notch_transparent),
            ("DSG4-M02", (1520, 780), render_v3_m02_topbar_notch_solid_states),
            ("DSG4-M03", (1440, 800), render_v3_m03_topbar_breakpoints),
            ("DSG4-M04", (1320, 740), render_v3_m04_island_shell_anatomy),
            ("DSG4-M05", (1440, 520), render_v3_m05_island_tab_music),
            ("DSG4-M06", (1000, 840), render_v3_m06_island_tab_notifications),
            ("DSG4-M07", (1000, 560), render_v3_m07_island_tab_calendar),
            ("DSG4-M08", (1000, 540), render_v3_m08_island_tab_hwmon_normal),
            ("DSG4-M09", (1440, 520), render_v3_m09_island_tab_hwmon_degraded),
            ("DSG4-M10", (1560, 760), render_v3_m10_apps_grouped_dark),
            ("DSG4-M11", (1440, 760), render_v3_m11_apps_grouped_light),
            ("DSG4-M12", (1440, 1380), render_v3_m12_apps_interactive_states),
            ("DSG4-M13", (1400, 1960), render_v3_m13_a11y_hc_win10_fallback),
            ("DSG4-M14", (1520, 1040), render_v3_m14_motion_tokens_sheet),
        ];
        for (name, (ew, eh), f) in cases {
            let pm = f(1.0).unwrap_or_else(|| panic!("{name} failed at 1.0x"));
            assert_eq!((pm.width(), pm.height()), (ew, eh), "{name} dimensions");
            assert!(pm.data().iter().any(|&b| b != 0), "{name} blank surface");
        }
    }

    #[test]
    fn tokens_v3_1_parity() {
        // Legacy compatibility locks (0 regressions)
        assert_eq!(MENUBAR_POWER_GLYPH_DIP, 14.0);
        assert_eq!(COLOR_WIN10_FALLBACK_DARK, [0x24, 0x1F, 0x1C, 0xE0]);
        assert_eq!(COLOR_WIN10_FALLBACK_LIGHT, [0xF9, 0xF7, 0xF5, 0xE0]);
        assert_eq!(COLOR_GLASS_DARK_TINT, [0x24, 0x1F, 0x1C, 0x59]);
        assert_eq!(COLOR_GLASS_LIGHT_TINT, [0xF9, 0xF7, 0xF5, 0x59]);

        // v3.1.0 WCAG 2.2 luminance & hysteresis
        assert!((WCAG_LUMINANCE_EQ - 0.179_129).abs() < 1e-6);
        assert_eq!((WCAG_LUMINANCE_HYSTERESIS, WCAG_DARK_TEXT_ENTER_GT, WCAG_LIGHT_TEXT_ENTER_LT), (0.03, 0.21, 0.15));

        // v3.1.0 Liquid Glass capsules & 1.0 DIP halo
        assert_eq!(
            (MENUBAR_CAPSULE_Y_DIP, MENUBAR_CAPSULE_H_DIP, MENUBAR_CAPSULE_R_DIP, MENUBAR_CAPSULE_PAD_X_DIP, MENUBAR_CAPSULE_BORDER_W_DIP),
            (1.0, 28.0, 8.0, 4.0, 1.0)
        );
        assert_eq!(COLOR_MENUBAR_CAPSULE_DARK, [0x1C, 0x1C, 0x1F, 0x47]);
        assert_eq!(COLOR_MENUBAR_CAPSULE_LIGHT, [0xF5, 0xF5, 0xF7, 0x42]);
        assert_eq!(COLOR_MENUBAR_CAPSULE_LIGHT_MIN, [0xF5, 0xF5, 0xF7, 0x33]);
        assert_eq!(COLOR_MENUBAR_CAPSULE_BORDER_DARK, [0xFF, 0xFF, 0xFF, 0x38]);
        assert_eq!(COLOR_MENUBAR_CAPSULE_BORDER_LIGHT, [0x00, 0x00, 0x00, 0x24]);
        assert_eq!(COLOR_MENUBAR_CAPSULE_SPEC_LIGHT, [0xFF, 0xFF, 0xFF, 0x7A]);
        assert_eq!(COLOR_MENUBAR_CAPSULE_SPEC_DARK, [0xFF, 0xFF, 0xFF, 0x66]);
        assert_eq!(COLOR_MENUBAR_CAPSULE_BEVEL_LIGHT, [0xFF, 0xFF, 0xFF, 0x26]);
        assert_eq!(COLOR_MENUBAR_CAPSULE_BEVEL_DARK, [0x00, 0x00, 0x00, 0x33]);
        assert_eq!((COLOR_MENUBAR_HALO_DARK_INK, COLOR_MENUBAR_HALO_LIGHT_INK, MENUBAR_HALO_RADIUS_DIP), ([0xFF, 0xFF, 0xFF, 0x73], [0x00, 0x00, 0x00, 0x80], 1.0));

        // v3.1.0 Left zone & Right zone min3
        assert_eq!(MENUBAR_PILL_MINIMIZED_DASH_DIP, [2.0, 1.5]);
        assert_eq!((COLOR_DOT_FOCUSED_DARK_AA, COLOR_DOT_FOCUSED_LIGHT_AA), ([0x8A, 0xC4, 0xFF, 0xFF], [0x00, 0x55, 0xB3, 0xFF]));
        assert_eq!((COLOR_DOT_ATTENTION_DARK_AA, COLOR_DOT_ATTENTION_LIGHT_AA), ([0xFF, 0x9F, 0x0A, 0xFF], [0xA8, 0x4A, 0x00, 0xFF]));
        assert_eq!((COLOR_DOT_DARK_MINIMIZED_V31, COLOR_DOT_LIGHT_MINIMIZED_V31), ([0xF5, 0xF5, 0xF7, 0xD6], [0x1C, 0x1C, 0x1E, 0xD6]));
        assert_eq!((COLOR_APP_OUTLINE_LIGHT, COLOR_APP_OUTLINE_DARK), ([0x1C, 0x1C, 0x1E, 0xB3], [0x00, 0x00, 0x00, 0x59]));
        assert_eq!((MENUBAR_VECTOR_GRID_DIP, MENUBAR_STROKE_REF_DIP, MENUBAR_CHEVRON_STROKE_DIP, MENUBAR_CC_STROKE_DIP, MENUBAR_POWER_STROKE_DIP, MENUBAR_MAX_INK_RATIO_VS_CHEVRON), (16.0, 1.5, 2.0, 1.2, 1.6, 2.5));

        // v3.1.0 Dock edge handle & 42% fallback
        assert_eq!((DOCK_STARTUP_PEEK_GRACE_MS, DOCK_AUTO_HIDE_TRIGGER_MIN_PX, DOCK_EDGE_POLL_IDLE_MS, DOCK_EDGE_POLL_NEAR_MS), (2000, 4, 60, 32));
        assert_eq!((DOCK_EDGE_HANDLE_W_DIP, DOCK_EDGE_HANDLE_H_DIP, DOCK_EDGE_HANDLE_R_DIP, DOCK_EDGE_HANDLE_BOTTOM_DIP), (96.0, 2.0, 1.0, 2.0));
        assert_eq!((COLOR_DOCK_FALLBACK_LIQUID_DARK, COLOR_DOCK_FALLBACK_LIQUID_LIGHT), ([0x24, 0x1F, 0x1C, 0x6B], [0xF9, 0xF7, 0xF5, 0x6B]));
        assert!(DOCK_PRESERVE_ASYNC_FROST_WHEN_WGC_OFF);

        // v3.1.0 SA1 contracts (Island async, PowerFly inline confirm, Settings diagnostics)
        assert_eq!((ISLAND_TIMEOUT_MEDIA_MS, ISLAND_TIMEOUT_NOTIF_MS, ISLAND_TIMEOUT_WMI_MS, ISLAND_TIMEOUT_RADIO_MS, ISLAND_TIMEOUT_WIFI_SCAN_MS, ISLAND_TIMEOUT_WIFI_CONN_MS), (3000, 3000, 3000, 5000, 10_000, 15_000));
        assert_eq!((POWER_INLINE_BTN_W_DIP, POWER_INLINE_BTN_H_DIP, POWER_INLINE_BTN_R_DIP, POWER_INLINE_BTN_GAP_DIP, POWER_INLINE_DEFAULT_FOCUS), (79.0, 32.0, 8.0, 8.0, "cancel"));
        assert_eq!((COLOR_DANGER_TEXT_ON_PANEL, COLOR_AMBER_INK_OPAQUE), ([0xFF, 0x69, 0x61, 0xFF], [0xFF, 0xD6, 0x8A, 0xFF]));
        assert_eq!((SETTINGS_DIAG_PANE_INDEX, SETTINGS_DIAG_CARD_RECT_DIP, SETTINGS_DIAG_ENV_KEY), (1, [232.0, 562.0, 620.0, 76.0], "MACDOCK_DIAG"));
        assert_eq!((HANG_BREADCRUMB_SLOTS, HANG_PING_TIMEOUT_MS, HANG_STARTUP_THRESHOLD_MS, HANG_DUMP_COOLDOWN_S, CLICK_TRACE_RING_SLOTS, RESHELL_MAX_RESTARTS), (16, 1500, 8000, 60, 256, 3));
    }

    #[test]
    fn rgba8_to_bgra_premultiplied_canonical_samples() {
        assert_eq!(rgba8_to_bgra_premultiplied(COLOR_INK_DARK_PRIMARY), [0x1E, 0x1C, 0x1C, 0xFF]);
        assert_eq!(rgba8_to_bgra_premultiplied(COLOR_MENUBAR_CAPSULE_LIGHT), [0x40, 0x3F, 0x3F, 0x42]);
        assert_eq!(rgba8_to_bgra_premultiplied(COLOR_MENUBAR_CAPSULE_LIGHT_MIN), [0x31, 0x31, 0x31, 0x33]);
        assert_eq!(rgba8_to_bgra_premultiplied(COLOR_MENUBAR_CAPSULE_DARK), [0x09, 0x08, 0x08, 0x47]);
        assert_eq!(rgba8_to_bgra_premultiplied(COLOR_DOCK_FALLBACK_LIQUID_DARK), [0x0C, 0x0D, 0x0F, 0x6B]);
        assert_eq!(rgba8_to_bgra_premultiplied(COLOR_DOCK_FALLBACK_LIQUID_LIGHT), [0x67, 0x68, 0x68, 0x6B]);
        assert_eq!(rgba8_to_bgra_premultiplied(COLOR_DOT_LIGHT_MINIMIZED_V31), [0x19, 0x17, 0x17, 0xD6]);
        assert_eq!(rgba8_to_bgra_premultiplied(COLOR_DOT_DARK_MINIMIZED_V31), [0xCF, 0xCE, 0xCE, 0xD6]);
        assert_eq!(rgba8_to_bgra_premultiplied(COLOR_DOT_FOCUSED_LIGHT_AA), [0xB3, 0x55, 0x00, 0xFF]);
        assert_eq!(rgba8_to_bgra_premultiplied(COLOR_DOT_FOCUSED_DARK_AA), [0xFF, 0xC4, 0x8A, 0xFF]);
        assert_eq!(rgba8_to_bgra_premultiplied(COLOR_DOT_ATTENTION_LIGHT_AA), [0x00, 0x4A, 0xA8, 0xFF]);
        assert_eq!(rgba8_to_bgra_premultiplied(COLOR_DANGER_TEXT_ON_PANEL), [0x61, 0x69, 0xFF, 0xFF]);
        assert_eq!(rgba8_to_bgra_premultiplied(COLOR_POWER_INLINE_DANGER_FILL), [0x22, 0x2B, 0xD9, 0xFF]);
    }

    #[test]
    fn wcag_22_18_wallpaper_samples_and_hysteresis() {
        // 18 representative wallpaper RGB samples covering light, dark, dead zone, boundaries, and saturated colors.
        let samples: [(&str, (u8, u8, u8), Option<bool>, bool); 18] = [
            ("pure_black", (0, 0, 0), None, false),
            ("pure_white", (255, 255, 255), None, true),
            ("dark_vm_0d1322", (13, 19, 34), None, false),
            ("light_vm_right", (133, 171, 196), None, true),
            ("light_vm_left", (137, 173, 200), None, true),
            ("dead_zone_150", (150, 150, 150), None, true),
            ("dead_zone_158", (158, 158, 158), None, true),
            ("dead_zone_slate_blue", (120, 160, 190), None, true),
            ("lower_hyst_108", (108, 108, 108), Some(true), false),
            ("upper_hyst_127", (127, 127, 127), Some(false), true),
            ("hold_mid_118_from_dark", (118, 118, 118), Some(false), false),
            ("hold_mid_118_from_light", (118, 118, 118), Some(true), true),
            ("win10_blue_hold_dark", (0, 120, 215), Some(false), false),
            ("win10_blue_hold_light", (0, 120, 215), Some(true), true),
            ("solid_blue", (0, 0, 255), Some(true), false),
            ("solid_red", (255, 0, 0), Some(false), true),
            ("solid_green", (0, 255, 0), Some(false), true),
            ("navy_deep", (20, 35, 70), Some(true), false),
        ];
        for (name, (r, g, b), prev, expected) in samples {
            let luma = wcag_relative_luminance_rgb(r, g, b);
            let got = wcag_zone_dark_text_hysteresis(luma, prev);
            assert_eq!(got, expected, "sample {name} rgb=({r},{g},{b}) L={luma:.6} prev={prev:?}");
        }

        // Split wallpaper BGRA buffer: left half dark #0D1322, right half light #85ABC4
        let (w, h) = (160usize, 30usize);
        let mut bgra = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                if x < w / 2 {
                    bgra[i..i + 4].copy_from_slice(&[0x22, 0x13, 0x0D, 0xFF]);
                } else {
                    bgra[i..i + 4].copy_from_slice(&[0xC4, 0xAB, 0x85, 0xFF]);
                }
            }
        }
        let l_left = wcag_sample_bgra_zone_luma(&bgra, w, h, 0, w / 2, 0, h).unwrap();
        let l_right = wcag_sample_bgra_zone_luma(&bgra, w, h, w / 2, w, 0, h).unwrap();
        assert!(!wcag_zone_dark_text_hysteresis(l_left, None), "left dark zone should use light text");
        assert!(wcag_zone_dark_text_hysteresis(l_right, None), "right light zone should use dark text");
    }

    #[test]
    fn vector_min3_ink_ratio_4_dpi() {
        let ink = Color::from_rgba8(0x1C, 0x1C, 0x1E, 0xFF);
        let measure = |dpi: f32, draw: fn(&mut Pixmap, f32, f32, f32, Color, Option<Color>)| -> (f64, usize) {
            let side = (20.0 * dpi).round() as u32;
            let mut pm = Pixmap::new(side, side).unwrap();
            draw(&mut pm, 2.0, 2.0, dpi, ink, None);
            let mut alpha_sum = 0.0f64;
            let mut px_ge_64 = 0usize;
            for px in pm.data().chunks_exact(4) {
                let a = px[3];
                alpha_sum += a as f64 / 255.0;
                if a >= 64 {
                    px_ge_64 += 1;
                }
            }
            (alpha_sum, px_ge_64)
        };
        for dpi in [1.0f32, 1.25, 1.5, 2.0] {
            let (ch_sum, ch_64) = measure(dpi, draw_topbar_vector_chevron);
            let (cc_sum, cc_64) = measure(dpi, draw_topbar_vector_cc);
            let (pw_sum, pw_64) = measure(dpi, draw_topbar_vector_power);
            let (fb_sum, fb_64) = measure(dpi, draw_topbar_vector_fallback_window);
            assert!(ch_sum > 20.0 && fb_sum > 40.0 && fb_64 > 40, "dpi={dpi} blank icon");
            let cc_ratio_sum = cc_sum / ch_sum;
            let cc_ratio_64 = cc_64 as f64 / ch_64 as f64;
            let pw_ratio_sum = pw_sum / ch_sum;
            let pw_ratio_64 = pw_64 as f64 / ch_64 as f64;
            assert!(
                cc_ratio_sum <= MENUBAR_MAX_INK_RATIO_VS_CHEVRON as f64,
                "dpi={dpi} Cc/Chevron alpha_sum ratio {cc_ratio_sum:.3} > 2.5"
            );
            assert!(
                cc_ratio_64 <= MENUBAR_MAX_INK_RATIO_VS_CHEVRON as f64,
                "dpi={dpi} Cc/Chevron px>=64 ratio {cc_ratio_64:.3} > 2.5"
            );
            assert!(
                pw_ratio_sum <= MENUBAR_MAX_INK_RATIO_VS_CHEVRON as f64,
                "dpi={dpi} Power/Chevron alpha_sum ratio {pw_ratio_sum:.3} > 2.5"
            );
            assert!(
                pw_ratio_64 <= MENUBAR_MAX_INK_RATIO_VS_CHEVRON as f64,
                "dpi={dpi} Power/Chevron px>=64 ratio {pw_ratio_64:.3} > 2.5"
            );
        }
    }

    #[test]
    fn auto_hide_trigger_4_dpi() {
        assert_eq!(auto_hide_trigger_px(1.0), 4);
        assert_eq!(auto_hide_trigger_px(1.25), 4);
        assert_eq!(auto_hide_trigger_px(1.5), 5);
        assert_eq!(auto_hide_trigger_px(2.0), 6);
        assert_eq!(auto_hide_trigger_px(0.0), 4);
        assert!(auto_hide_near_band_px(1.0) >= 16);
    }

    #[test]
    fn dot_dark_on_fallback_42_adv05() {
        // Surface containing only the 42% dark fallback plate (#241F1C6B, alpha 107 < 128)
        let (w, h) = (32usize, 32usize);
        let mut bgra = vec![0u8; w * h * 4];
        let pm_plate = rgba8_to_bgra_premultiplied(COLOR_DOCK_FALLBACK_LIQUID_DARK);
        for px in bgra.chunks_exact_mut(4) {
            px.copy_from_slice(&pm_plate);
        }
        // Over pure white #FFFFFF, 42% dark plate composites to light gray (L ~ 0.356 >= 0.179) -> dark dot!
        assert!(dot_dark_on_with_fallback(
            &bgra,
            (w, h),
            (16, 16),
            4,
            Some([255, 255, 255]),
            Some(COLOR_DOCK_FALLBACK_LIQUID_DARK),
        ));
        // Over dark #0D1322, 42% dark plate stays dark (L ~ 0.0085 < 0.179) -> light dot!
        assert!(!dot_dark_on_with_fallback(
            &bgra,
            (w, h),
            (16, 16),
            4,
            Some([0x0D, 0x13, 0x22]),
            Some(COLOR_DOCK_FALLBACK_LIQUID_DARK),
        ));
        // Over dark #0D1322, 42% light plate composites to L ~ 0.173 < 0.179 -> light dot!
        assert!(!dot_dark_on_with_fallback(
            &bgra,
            (w, h),
            (16, 16),
            4,
            Some([0x0D, 0x13, 0x22]),
            Some(COLOR_DOCK_FALLBACK_LIQUID_LIGHT),
        ));
        // Over light #FFFFFF, 42% light plate stays bright -> dark dot!
        assert!(dot_dark_on_with_fallback(
            &bgra,
            (w, h),
            (16, 16),
            4,
            Some([255, 255, 255]),
            Some(COLOR_DOCK_FALLBACK_LIQUID_LIGHT),
        ));
    }

    #[test]
    fn negative_icon_cache_ttl_and_alpha_zero_reject() {
        let blank = Pixmap::new(16, 16).unwrap();
        assert!(pixmap_is_all_alpha_zero(&blank));
        let mut non_blank = Pixmap::new(16, 16).unwrap();
        non_blank.data_mut()[3] = 1;
        assert!(!pixmap_is_all_alpha_zero(&non_blank));

        let mut cache = NegativeIconCache::new();
        assert!(!cache.should_skip("app_a", 1_000));
        cache.record_failure("app_a".into(), 1_000);
        assert_eq!(cache.failures("app_a"), 1);
        assert!(cache.should_skip("app_a", 3_000));
        assert!(cache.should_skip("app_a", 5_999));
        // After 5 s TTL expires, retry is permitted (up to 3 total attempts)
        assert!(!cache.should_skip("app_a", 6_000));
        cache.record_failure("app_a".into(), 6_000);
        assert!(!cache.should_skip("app_a", 11_000));
        cache.record_failure("app_a".into(), 11_000);
        assert_eq!(cache.failures("app_a"), 3);
        // After 3 failures, stays skipped until cleared
        assert!(cache.should_skip("app_a", 100_000));
        cache.clear("app_a");
        assert!(!cache.should_skip("app_a", 100_000));
    }
}
