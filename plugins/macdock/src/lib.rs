//! Pure-Rust & Win32-bounded library surface for `macdock-winrust` (`topbar.exe`).
//!
//! Exposes 17 cross-platform modules for `winrust-macdock-fix-arke-explorer` (`v3.1.0`, `M-D1`–`M-D8`):
//! - `apps_model`: Grouped `Apps` taxonomy, DPI layout, 2D ragged-row navigation,
//!   culling, and 3-step `Escape` FSM (`R1`).
//! - `config`: Hardened `%APPDATA%\MacDock\config.json` schema (`AutoHideMode` 3-mode + `extra`),
//!   legacy pruning, WinRust safe defaults, and first-run migration.
//! - `diag_trace`: Lock-free 256-slot zero-alloc PII-free click & interaction trace ring (`ADR-008`).
//! - `fly_power`: Power menu flyout pure-Rust state & inline non-modal confirmation model (`M-D8`, `ADV-03`).
//! - `flyout_anchor`: Multi-monitor & taskbar-aware flyout anchor geometry.
//! - `genie_math`: Bidirectional upward/downward Genie mesh & easing math.
//! - `i18n`: Trilingual (`en`, `id`, `zh-CN`) translation table & clock formatter.
//! - `island_cal_model`: Pure-Rust fixed 6×7 calendar date grid arithmetic.
//! - `island_fsm`: Click-only Dynamic Island 6-state FSM, async timeout precedence & canonical host contract (`M-D4`).
//! - `island_hwmon_model`: Hardware Monitor snapshot, `DriveSelector`, & byte formatter.
//! - `island_layout`: Notch cubic-Bezier path, easing, hit-test, & responsive layout.
//! - `island_media_model`: Media session selection, position interpolation, & art retry.
//! - `island_notif_model`: In-memory notification store, access state, & AUMID guard.
//! - `net_model`: Control Center network tile 14-state + BUSY/VPN view model.
//! - `topbar_layout`: 3-zone top menu bar slot, grouping, and overflow math.
//! - `visual_tokens`: 1:1 `design-tokens.json` v3.1.0 constants (`CEO-DIR-2026-12-17-TRANSPARENT`),
//!   WCAG 2.2 luminance helpers, vector `min3` geometry, and offscreen `tiny-skia` renderers.
//! - `winrust_adapter`: WinRust integration seams, Spotlight hotkey policy, Arke reveal routing,
//!   and Windows 10 fallback contracts.

#![recursion_limit = "256"]

pub mod apps_model;
pub mod backdrop_math;
pub mod config;
pub mod diag_trace;
pub mod fly_power;
pub mod fly_winx;
pub mod flyout_anchor;
pub mod genie_math;
pub mod i18n;
pub mod island_cal_model;
pub mod island_fsm;
pub mod island_hwmon_model;
pub mod island_layout;
pub mod island_media_model;
pub mod island_notif_model;
pub mod net_model;
pub mod topbar_layout;
pub mod visual_tokens;
pub mod winrust_adapter;
pub mod workarea;
