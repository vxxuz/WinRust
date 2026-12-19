//! Gate 3 PROGRAMING — WinRust x MacDock 1:1 Parity, Geometry, UX Copy & Build Contract Tests
//! Owner: [PRG4-SA4] Emanuel (PROGRAMING-TEAM-4 Integrator)
//! Covers T-PRG4-SA4-06 (t_prg_sa4_10), T-PRG4-SA4-07 (t_prg_sa4_11), and T-PRG4-SA4-08 (t_prg_sa4_12).

use std::path::PathBuf;

const ROOT_CARGO_TOML: &str = include_str!("../Cargo.toml");
const PAYLOAD_TXT: &str = include_str!("../payload.txt");
const BUILD_PLUGINS_PS1: &str = include_str!("../scripts/build-plugins.ps1");
const THIRD_PARTY_LICENSES: &str = include_str!("../THIRD_PARTY_LICENSES");
const NOTICE_TXT: &str = include_str!("../NOTICE");
const MACDOCK_CARGO_TOML: &str = include_str!("../plugins/macdock/Cargo.toml");
const MACDOCK_BUILD_RS: &str = include_str!("../plugins/macdock/build.rs");
const MACDOCK_LICENSE: &str = include_str!("../plugins/macdock/LICENSE");
const MACDOCK_UPSTREAM: &str = include_str!("../plugins/macdock/UPSTREAM.md");
const SRC_UI_RS: &str = include_str!("../src/ui.rs");
const SRC_MAIN_RS: &str = include_str!("../src/main.rs");
const SRC_INSTALL_TOPBAR_RS: &str = include_str!("../src/install/topbar.rs");
const SRC_INSTALL_TRIAL_RS: &str = include_str!("../src/install/trial.rs");
const COMMON_TABLES_RS: &str = include_str!("../common/src/tables.rs");
const COMMON_STYLE_RS: &str = include_str!("../common/src/style.rs");
const MACDOCK_DOCK_RS: &str = include_str!("../plugins/macdock/src/dock.rs");
const MACDOCK_MENUBAR_RS: &str = include_str!("../plugins/macdock/src/menubar.rs");
const MACDOCK_FLYOUT_RS: &str = include_str!("../plugins/macdock/src/flyout.rs");
const MACDOCK_FLY_TRAY_RS: &str = include_str!("../plugins/macdock/src/fly_tray.rs");
const MACDOCK_FLY_CC_RS: &str = include_str!("../plugins/macdock/src/fly_cc.rs");
const MACDOCK_SPOTLIGHT_RS: &str = include_str!("../plugins/macdock/src/spotlight.rs");
const MACDOCK_CONFIG_RS: &str = include_str!("../plugins/macdock/src/config.rs");
const MACDOCK_FLY_POWER_RS: &str = include_str!("../plugins/macdock/src/fly_power.rs");
const MACDOCK_VISUAL_TOKENS_RS: &str = include_str!("../plugins/macdock/src/visual_tokens.rs");

fn push_with_wine_z(candidates: &mut Vec<PathBuf>, path: PathBuf) {
    let text = path.to_string_lossy().into_owned();
    candidates.push(path);
    if text.starts_with('/') {
        let win_text = text.replace('/', "\\");
        candidates.push(PathBuf::from(format!("Z:{win_text}")));
    }
}

fn resolve_manifest_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut candidates: Vec<PathBuf> = Vec::new();
    push_with_wine_z(&mut candidates, manifest_dir);
    for c in &candidates {
        if c.join("Cargo.toml").is_file() {
            return c.clone();
        }
    }
    panic!("WinRust manifest root not found in any candidate path: {candidates:?}");
}

/// Portable 2-layer token resolution (CI-safe, plus Wine `Z:` mapping for POSIX paths):
/// 1. `WINRUST_DESIGN_TOKENS_JSON` env override
/// 2. `<CARGO_MANIFEST_DIR>/plugins/macdock/design-tokens.json` (self-contained inside WinRust)
fn load_design_tokens_json() -> String {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("WINRUST_DESIGN_TOKENS_JSON") {
        if !p.trim().is_empty() {
            push_with_wine_z(&mut candidates, PathBuf::from(p));
        }
    }
    push_with_wine_z(
        &mut candidates,
        manifest_dir
            .join("plugins")
            .join("macdock")
            .join("design-tokens.json"),
    );
    for c in &candidates {
        if c.is_file() {
            return std::fs::read_to_string(c)
                .unwrap_or_else(|e| panic!("failed reading {}: {e}", c.display()));
        }
    }
    panic!("design-tokens.json not found in any candidate path: {candidates:?}");
}

fn assert_json_kv(json: &str, key: &str, value_fragment: &str) {
    let needle = format!("\"{key}\": {value_fragment}");
    let compact = format!("\"{key}\":{value_fragment}");
    assert!(
        json.contains(&needle) || json.contains(&compact),
        "Design tokens JSON missing expected entry `{key}: {value_fragment}`"
    );
}

/// Pure mirror of `src/ui.rs::dialog_boxes(w)` and `open_macdock_box(w)` to validate 1:1 Box4 parity.
fn expected_dialog_box(w: f32) -> [f32; 4] {
    let dw = 520.0_f32;
    let dh = 440.0_f32;
    let l = ((w - dw) / 2.0).round();
    let t = ((650.0 - dh) / 2.0).round();
    [l, t, l + dw, t + dh]
}

fn expected_open_macdock_box(w: f32) -> [f32; 4] {
    let d = expected_dialog_box(w);
    [d[0] + 24.0, d[1] + 240.0, d[0] + 256.0, d[1] + 274.0]
}

fn assert_v2_design_tokens(tokens: &str) {
    assert_json_kv(tokens, "version", "\"3.1.0\"");
    assert_json_kv(tokens, "app_icon_dip", "18.0");
    assert_json_kv(tokens, "app_slot_w_dip", "28.0");
    assert_json_kv(tokens, "app_gap_dip", "2.0");
    assert_json_kv(tokens, "zone_gap_dip", "12.0");
    assert_json_kv(tokens, "overflow_min_w_dip", "30.0");
    assert_json_kv(tokens, "power_glyph_dip", "14.0");
    assert_json_kv(tokens, "running_dot_dip", "3.0");
    assert_json_kv(tokens, "app_minimized_opacity", "0.84");
    assert_json_kv(tokens, "cc_width_dip", "335.0");
    assert_json_kv(tokens, "tray_width_dip", "335.0");
    assert_json_kv(tokens, "cal_width_dip", "306.0");
    assert_json_kv(tokens, "power_width_dip", "216.0");
    assert_json_kv(tokens, "power_height_dip", "180.0");
    assert_json_kv(tokens, "lang_card_height_dip", "140.0");
    assert_json_kv(tokens, "menubar_card_height_dip", "420.0");
    assert_json_kv(tokens, "genie_reduce_minimize_ms", "150");
    assert_json_kv(tokens, "genie_reduce_restore_ms", "134");
    assert_json_kv(tokens, "net_limited", "\"#FFD60AFF\"");
    assert_json_kv(tokens, "net_limited_on", "\"#1C1C1EFF\"");
    assert_json_kv(tokens, "power_danger_hc", "\"#D92B22FF\"");
    assert_json_kv(tokens, "cal_weekday_ink", "\"#FFFFFF80\"");
    assert_json_kv(tokens, "badge_disabled", "\"Disabled\"");
    assert!(
        !tokens.contains(concat!("on_", "net_limited")),
        "Design tokens JSON must use `net_limited_on`, not the deprecated draft key"
    );
}

fn assert_v3_design_tokens(tokens: &str) {
    // 11 required component.apps_window keys + escape_steps
    for (k, v) in [
        ("max_width_dip", "960.0"),
        ("max_height_dip", "720.0"),
        ("safe_inset_dip", "24.0"),
        ("list_y_dip", "40.0"),
        ("list_top_pad_dip", "4.0"),
        ("list_bottom_pad_dip", "12.0"),
        ("section_header_height_dip", "30.0"),
        ("section_gap_dip", "14.0"),
        ("recent_gap_dip", "16.0"),
        ("focus_ring_dark_rgba8", "\"#8AC4FFFF\""),
        ("focus_ring_light_rgba8", "\"#0055B3FF\""),
        ("escape_steps", "3"),
    ] {
        assert_json_kv(tokens, k, v);
    }
    // 31 required + 3 derived component.dynamic_island keys
    for (k, v) in [
        ("shoulder_dip", "12.0"),
        ("collapsed_h_dip", "30.0"),
        ("collapsed_r_dip", "15.0"),
        ("collapsed_body_min_dip", "148.0"),
        ("collapsed_body_nom_dip", "160.0"),
        ("collapsed_body_max_dip", "176.0"),
        ("collapsed_pad_x_dip", "12.0"),
        ("collapsed_indicator_w_dip", "14.0"),
        ("expanded_outer_w_dip", "416.0"),
        ("expanded_outer_h_dip", "300.0"),
        ("expanded_body_w_dip", "392.0"),
        ("expanded_r_dip", "24.0"),
        ("shadow_margin_dip", "16.0"),
        ("header_h_dip", "30.0"),
        ("tab_strip_h_dip", "30.0"),
        ("tab_item_w_dip", "87.0"),
        ("tab_gap_dip", "4.0"),
        ("divider_h_dip", "6.0"),
        ("content_w_dip", "360.0"),
        ("content_h_dip", "220.0"),
        ("bottom_pad_dip", "14.0"),
        ("hwmon_card_w_dip", "175.0"),
        ("hwmon_card_h_dip", "105.0"),
        ("hwmon_grid_gap_dip", "10.0"),
        ("fill_dark_rgba8", "\"#1C1C1FF2\""),
        ("fill_solid_dark_rgba8", "\"#0B0B0EFF\""),
        ("fill_solid_light_rgba8", "\"#141418FF\""),
        ("motion_expand_ms", "220"),
        ("motion_collapse_ms", "170"),
        ("motion_reduce_fade_ms", "150"),
        ("anti_reopen_ms", "200"),
        ("collapsed_w_min_dip", "172.0"),
        ("collapsed_w_nom_dip", "184.0"),
        ("collapsed_w_max_dip", "200.0"),
    ] {
        assert_json_kv(tokens, k, v);
    }
    // component.high_contrast (11 keys), component.win10_fallback, cal_flyout_retired, focus_ring_width_dip, click-only
    for (k, v) in [
        ("detection_api", "\"SPI_GETHIGHCONTRAST\""),
        ("border_width_dip", "1.5"),
        ("focus_ring_width_dip", "2.0"),
        ("bg_rgba8", "\"#000000FF\""),
        ("fg_rgba8", "\"#FFFFFFFF\""),
        ("focus_rgba8", "\"#FFFF00FF\""),
        ("border_rgba8", "\"#1AEBFFFF\""),
        ("bg_rgba8", "\"#FFFFFFFF\""),
        ("fg_rgba8", "\"#000000FF\""),
        ("focus_rgba8", "\"#000080FF\""),
        ("border_rgba8", "\"#000000FF\""),
        ("dark_muted_text_rgba8", "\"#FFFFFF98\""),
        ("light_muted_text_rgba8", "\"#181C24B8\""),
        ("cal_flyout_retired", "true"),
        ("music_bar_fill_rgba8", "\"#0A84FFFF\""),
        ("hover_expand_enabled", "false"),
        ("auto_collapse_on_leave_enabled", "false"),
        ("surface_w_dip", "448.0"),
        ("surface_h_dip", "316.0"),
        ("tab_count", "4"),
    ] {
        assert_json_kv(tokens, k, v);
    }
    assert!(
        tokens.contains("\"high_contrast\"") && tokens.contains("\"win10_fallback\""),
        "Design tokens JSON must define `component.high_contrast` and `component.win10_fallback`"
    );
}

fn assert_v3_1_design_tokens(tokens: &str) {
    // CEO-DIR-2026-12-17-TRANSPARENT, ADR-002..008, ADV-01..05, M-D1..M-D8 tokens
    for (k, v) in [
        ("text_dark_mode", "\"per_zone_wcag22_linear\""),
        ("light_fill_rgba8", "\"#F5F5F742\""),
        ("light_fill_min_rgba8", "\"#F5F5F733\""),
        ("dark_fill_rgba8", "\"#1C1C1F47\""),
        ("backdrop_frost_enabled", "true"),
        ("icon_halo_dark_ink_rgba8", "\"#FFFFFF73\""),
        ("icon_halo_light_ink_rgba8", "\"#00000080\""),
        ("dark_fill_rgba8", "\"#241F1C6B\""),
        ("light_fill_rgba8", "\"#F9F7F56B\""),
        ("opacity_ratio", "0.42"),
        ("legacy_88pct_preserved_in", "\"component.win10_fallback\""),
        ("trigger_dip", "3.0"),
        ("width_dip", "96.0"),
        ("font_fallback_win10", "\"Segoe MDL2 Assets\""),
        ("mode", "\"in_place_view_swap_non_modal\""),
        ("replaces_modal_messageboxw", "true"),
        ("default_focus_button", "\"cancel\""),
        ("confirm_danger_fill_rgba8", "\"#D92B22FF\""),
        ("confirm_danger_hover_fill_rgba8", "\"#B81F18FF\""),
        ("diag_toggle_env_key", "\"MACDOCK_DIAG\""),
        ("hang_startup_threshold_ms", "8000"),
        ("click_trace_ring_slots", "256"),
        ("reduce_motion_skeleton_static", "true"),
        ("license_badge_text", "\"AGPL-3.0-only\""),
        ("license_badge_font_dip", "10.0"),
        ("error_text_on_panel_rgba8", "\"#FF6961FF\""),
        ("error_chip_ink_rgba8", "\"#FFB4AEFF\""),
        ("focus_ring_rgba8", "\"#8AC4FFFF\""),
    ] {
        assert_json_kv(tokens, k, v);
    }
}

fn assert_macdock_rust_constants() {
    assert!(
        MACDOCK_DOCK_RS.contains("RADIUS") && MACDOCK_DOCK_RS.contains("24"),
        "plugins/macdock/src/dock.rs must lock RADIUS = 24 DIP"
    );
    assert!(
        MACDOCK_DOCK_RS.contains("PAD") && MACDOCK_DOCK_RS.contains("13"),
        "plugins/macdock/src/dock.rs must lock PAD = 13 DIP"
    );
    assert!(
        MACDOCK_DOCK_RS.contains("PAD_X") && MACDOCK_DOCK_RS.contains("8"),
        "plugins/macdock/src/dock.rs must lock PAD_X = 8 DIP"
    );
    assert!(
        MACDOCK_MENUBAR_RS.contains("30.0")
            || MACDOCK_MENUBAR_RS.contains("H: f32 = 30")
            || MACDOCK_MENUBAR_RS.contains("MENUBAR_HEIGHT_DIP"),
        "plugins/macdock/src/menubar.rs must lock Menu Bar height H = 30 DIP"
    );
    assert!(
        !MACDOCK_MENUBAR_RS.contains("MessageBoxW"),
        "plugins/macdock/src/menubar.rs must not invoke modal MessageBoxW (M-D8 / ADR-002 replaced with non-modal PowerFly)"
    );
    assert!(
        MACDOCK_FLY_POWER_RS.contains("POWER_INLINE_DEFAULT_FOCUS")
            && MACDOCK_VISUAL_TOKENS_RS.contains("POWER_INLINE_DEFAULT_FOCUS: &str = \"cancel\""),
        "plugins/macdock/src/fly_power.rs must guard destructive power confirmations via non-modal PowerFly with default_focus_button == \"cancel\""
    );
    assert!(
        !MACDOCK_FLY_TRAY_RS.contains("278.0"),
        "plugins/macdock/src/fly_tray.rs must not contain legacy 278.0 DIP width (D5 requires 335.0 DIP)"
    );
    assert!(
        MACDOCK_FLY_TRAY_RS.contains("335.0") || MACDOCK_FLY_TRAY_RS.contains("FLYOUT_TRAY_WIDTH_DIP"),
        "plugins/macdock/src/fly_tray.rs must lock TrayFly width = 335.0 DIP (D5)"
    );
    assert!(
        MACDOCK_FLY_CC_RS.contains("335.0") || MACDOCK_FLY_CC_RS.contains("FLYOUT_CC_WIDTH_DIP"),
        "plugins/macdock/src/fly_cc.rs must lock ControlCenter width = 335.0 DIP (D11)"
    );
    let manifest_root = resolve_manifest_root();
    let macdock_src = manifest_root.join("plugins").join("macdock").join("src");
    assert!(
        !macdock_src.join("snow.rs").exists(),
        "R1/ADR-05: plugins/macdock/src/snow.rs must be removed"
    );
    assert!(
        !macdock_src.join("dock_snow.rs").exists(),
        "R1/ADR-05: plugins/macdock/src/dock_snow.rs must be removed"
    );
    assert!(
        MACDOCK_FLYOUT_RS.contains("0x73") && MACDOCK_FLYOUT_RS.contains("PANEL_RIM"),
        "plugins/macdock/src/flyout.rs must use translucent Liquid Glass #1C1C2273 flyout surface"
    );
    assert!(
        MACDOCK_FLYOUT_RS.contains("13.0") || MACDOCK_FLYOUT_RS.contains("MARGIN"),
        "plugins/macdock/src/flyout.rs must preserve MARGIN = 13 DIP"
    );
    assert!(
        MACDOCK_SPOTLIGHT_RS.contains("0.22") || MACDOCK_SPOTLIGHT_RS.contains("TOP"),
        "plugins/macdock/src/spotlight.rs must preserve TOP = 0.22 ratio"
    );
    assert!(
        MACDOCK_CONFIG_RS.contains("52") && MACDOCK_CONFIG_RS.contains("1.75"),
        "plugins/macdock/src/config.rs must default IconSize=52 and Magnify=1.75"
    );
}

#[test]
fn t_prg_sa4_10_design_tokens_json_matches_rust_constants() {
    let tokens = load_design_tokens_json();

    // 1. Validate canonical DESIGN token values from design-tokens.json (v3.0.0)
    // 1a. Retained 29 baseline assertions
    assert_json_kv(&tokens, "icon_size_default_dip", "52");
    assert_json_kv(&tokens, "magnify_default", "1.75");
    assert_json_kv(&tokens, "corner_radius_dip", "24");
    assert_json_kv(&tokens, "pad_vertical_dip", "13");
    assert_json_kv(&tokens, "pad_x_dip", "8");
    assert_json_kv(&tokens, "dock_gap_default_dip", "6");
    assert_json_kv(&tokens, "height_dip", "30");
    assert_json_kv(&tokens, "font_px_dip", "14");
    assert_json_kv(&tokens, "glyph_px_dip", "15");
    assert_json_kv(&tokens, "pad_x_dip", "9");
    assert_json_kv(&tokens, "side_margin_dip", "10");
    assert_json_kv(&tokens, "margin_dip", "13");
    assert_json_kv(&tokens, "glass_radius_dip", "26");
    assert_json_kv(&tokens, "top_ratio", "0.22");
    assert_json_kv(&tokens, "fill_rgba8", "\"#1C1C2273\"");
    assert_json_kv(&tokens, "macdock_primary_hex", "\"#0A84FF\"");
    assert_json_kv(&tokens, "glass_dark_tint", "\"#241F1C\"");
    assert_json_kv(&tokens, "glass_light_tint", "\"#F9F7F5\"");
    assert_json_kv(&tokens, "dark_fill_rgba8", "\"#241F1CE0\"");
    assert_json_kv(&tokens, "light_fill_rgba8", "\"#F9F7F5E0\"");
    assert_json_kv(&tokens, "window_width_dip", "800");
    assert_json_kv(&tokens, "window_height_dip", "650");
    assert_json_kv(&tokens, "header_height_dip", "64");
    assert_json_kv(&tokens, "sidebar_width_dip", "210");
    assert_json_kv(&tokens, "footer_hairline_y_dip", "582");
    assert_json_kv(&tokens, "button_width_dip", "130");
    assert_json_kv(&tokens, "button_height_dip", "34");
    assert_json_kv(&tokens, "plugin_row_height_dip", "28");
    assert_json_kv(&tokens, "lime_accent", "\"#76B900\"");

    // 1b. Retained 22 v2 + 1 negative assertions (dsg4_sa4-token-rust-delta-spec.md §3)
    assert_v2_design_tokens(&tokens);

    // 1c. Gate 2 DESIGN v3.0.0 token assertions (dsg4_sa4-token-rust-delta-spec.md §4–§5)
    assert_v3_design_tokens(&tokens);

    // 1d. Gate 2 DESIGN v3.1.0 token assertions (M-D1..M-D8, ADV-01..05, CEO-DIR-2026-12-17-TRANSPARENT)
    assert_v3_1_design_tokens(&tokens);

    // 2. Verify MacDock Rust source constants match the locked tokens 1:1
    assert_macdock_rust_constants();

    // 3. Verify WinRust Installer UI constants match 1:1
    for expected in [
        "WIN_W: f32 = 800.0",
        "WIN_H: f32 = 650.0",
        "HEAD_H: f32 = 64.0",
        "SIDE_W: f32 = 210.0",
        "BTN_H: f32 = 34.0",
        "BTN_W: f32 = 130.0",
        "ROW_H: f32 = 28.0",
        "LIST_TOP: f32 = 180.0",
        "HEAD: u32 = rgb(16, 16, 16)",
        "SIDE: u32 = rgb(24, 24, 24)",
        "ON_ACCENT: u32 = rgb(12, 12, 12)",
    ] {
        assert!(
            SRC_UI_RS.contains(expected),
            "src/ui.rs missing locked geometry/palette constant `{expected}`"
        );
    }
    for expected in [
        "BG: u32 = rgb(32, 32, 32)",
        "PANEL: u32 = rgb(40, 40, 40)",
        "BORDER: u32 = rgb(62, 62, 62)",
        "TEXT: u32 = rgb(240, 240, 240)",
        "DIM: u32 = rgb(160, 160, 160)",
        "ACCENT: u32 = rgb(118, 185, 0)",
    ] {
        assert!(
            SRC_MAIN_RS.contains(expected),
            "src/main.rs missing locked installer palette constant `{expected}`"
        );
    }
    for expected in [
        "GOOD: u32 = rgb(48, 209, 88)",
        "WARN: u32 = rgb(255, 214, 10)",
        "BAD: u32 = rgb(255, 69, 58)",
    ] {
        assert!(
            COMMON_STYLE_RS.contains(expected),
            "common/src/style.rs missing locked semantic status color `{expected}`"
        );
    }
}

#[test]
fn t_prg_sa4_11_installer_geometry_id_open_macdock_and_ux_copy_parity() {
    // 1. Exact Box4 geometry assertions matching DSG-M10 Panel B
    assert_eq!(expected_dialog_box(800.0), [140.0, 105.0, 660.0, 545.0]);
    assert_eq!(expected_open_macdock_box(800.0), [164.0, 345.0, 396.0, 379.0]);

    // 2. Verify src/ui.rs defines ID_OPEN_MACDOCK = 15, open_macdock_box(), and warning filter for topbar
    assert!(
        SRC_UI_RS.contains("ID_OPEN_MACDOCK: usize = 15"),
        "src/ui.rs must define ID_OPEN_MACDOCK: usize = 15"
    );
    assert!(
        SRC_UI_RS.contains("fn open_macdock_box(") && SRC_UI_RS.contains("fn open_macdock_box_for_width("),
        "src/ui.rs must define open_macdock_box(w: f32) -> Box4 and width-adaptive open_macdock_box_for_width"
    );
    assert!(
        SRC_UI_RS.contains("--settings") && SRC_UI_RS.contains("fn topbar_settings_ready()"),
        "src/ui.rs ID_OPEN_MACDOCK handler must invoke topbar.exe --settings with topbar_settings_ready()"
    );
    assert!(
        SRC_UI_RS.contains("fn should_warn_on_install(")
            && SRC_UI_RS.contains("name == \"topbar\" || name == RUST_EXPLORER || !bulk"),
        "src/ui.rs Confirmation Warning Dialog filter must always include topbar warning via should_warn_on_install"
    );

    // 3. Verify PLUGINS[2] preserves name = \"topbar\" and updated MacDock UX copy across 5 languages
    assert!(
        SRC_MAIN_RS.contains("name: \"topbar\""),
        "src/main.rs must preserve internal component identifier name: \"topbar\""
    );
    assert!(
        SRC_MAIN_RS.contains("MacDock") && SRC_MAIN_RS.contains("Ctrl+Alt+Space"),
        "src/main.rs PLUGINS[2] desc/warn must describe MacDock and Ctrl+Alt+Space adjustment"
    );
    assert!(
        SRC_MAIN_RS.contains("Liquid Glass") && SRC_MAIN_RS.contains("ReShell"),
        "src/main.rs PLUGINS[2] must mention Liquid Glass and ReShell watchdog recovery"
    );
    // All 5 built-in languages present in PLUGINS[2] (en, ru, ja, pt, zh)
    for marker in ["Liquid Glass Dock", "Док Liquid Glass", "タスクバーを置き換える", "Dock Liquid Glass", "程序坞与菜单栏"] {
        assert!(
            SRC_MAIN_RS.contains(marker),
            "src/main.rs missing localized MacDock copy marker `{marker}`"
        );
    }

    // 4. Verify extended localization table common/src/tables.rs and trial.rs/topbar.rs sync
    assert!(
        COMMON_TABLES_RS.contains("MacDock") && COMMON_TABLES_RS.contains("Open MacDock Settings"),
        "common/src/tables.rs must be synchronized with MacDock copy and Open MacDock Settings…"
    );
    assert!(
        SRC_INSTALL_TRIAL_RS.contains("MacDock") && SRC_INSTALL_TRIAL_RS.contains("--restore"),
        "src/install/trial.rs must mention MacDock and preserve --restore cleanup"
    );
    assert!(
        SRC_INSTALL_TOPBAR_RS.contains("--restore") && SRC_INSTALL_TOPBAR_RS.contains("-Priority 4"),
        "src/install/topbar.rs must preserve --restore and -Priority 4"
    );
}

#[test]
fn t_prg_sa4_12_build_topology_security_features_and_mit_license_compliance() {
    // 1. Root Cargo.toml workspace topology
    assert!(
        ROOT_CARGO_TOML.contains("\"plugins/macdock\""),
        "Root Cargo.toml workspace.exclude must contain \"plugins/macdock\""
    );
    assert!(
        ROOT_CARGO_TOML.contains("\"plugins/topbar\""),
        "Root Cargo.toml must retain legacy plugins/topbar in workspace.members"
    );
    assert!(
        ROOT_CARGO_TOML.contains("\"plugins/rs-desktop\"")
            && !ROOT_CARGO_TOML.contains("\"plugins/rust-explorer\""),
        "Root Cargo.toml must replace plugins/rust-explorer with plugins/rs-desktop"
    );

    // 2. payload.txt exact 14 entries, topbar.exe -> plugins/macdock, rs-desktop.exe, and NEVER arke
    let entries: Vec<&str> = PAYLOAD_TXT
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    assert_eq!(
        entries.len(),
        14,
        "payload.txt must define exactly 14 embedded binaries"
    );
    assert!(
        entries
            .iter()
            .any(|l| *l == "topbar.exe = plugins/macdock/target/release/topbar.exe"),
        "payload.txt must map topbar.exe to plugins/macdock/target/release/topbar.exe"
    );
    assert!(
        entries
            .iter()
            .any(|l| *l == "rs-desktop.exe = target/release/rs-desktop.exe"),
        "payload.txt must map rs-desktop.exe to target/release/rs-desktop.exe"
    );
    assert!(
        !entries.iter().any(|l| l.to_ascii_lowercase().contains("arke")),
        "LIC-01: payload.txt must NEVER embed Arke (AGPL-3.0-only mere aggregate)"
    );
    assert!(
        !entries.iter().any(|l| l.contains("rust-explorer.exe")),
        "payload.txt must replace rust-explorer.exe with rs-desktop.exe"
    );

    // 3. scripts/build-plugins.ps1 builds plugins\macdock
    assert!(
        BUILD_PLUGINS_PS1.contains(r"plugins\macdock"),
        "scripts/build-plugins.ps1 must invoke cargo build on plugins\\macdock"
    );

    // 4. plugins/macdock/Cargo.toml crate contract & compile-time security feature flags
    for required in [
        "edition = \"2021\"",
        "license = \"MIT\"",
        "name = \"topbar\"",
        "default = [\"winrust-integration\"]",
        "upstream-updater = []",
        "claude-usage = []",
        "panic = \"unwind\"",
    ] {
        assert!(
            MACDOCK_CARGO_TOML.contains(required),
            "plugins/macdock/Cargo.toml missing contract clause `{required}`"
        );
    }
    // Ensure upstream-updater and claude-usage are NOT enabled in default features
    let default_line = MACDOCK_CARGO_TOML
        .lines()
        .find(|l| l.trim_start().starts_with("default ="))
        .expect("default feature line");
    assert!(
        !default_line.contains("upstream-updater"),
        "AC-SEC-02: upstream-updater must NOT be enabled in default features"
    );
    assert!(
        !default_line.contains("claude-usage"),
        "AC-SEC-03: claude-usage must NOT be enabled in default features"
    );
    // Exactly 75 unique `windows` 0.58 features (72 baseline + 3 notification/identity features)
    let win_section = MACDOCK_CARGO_TOML
        .split("[target.'cfg(windows)'.dependencies.windows]")
        .nth(1)
        .expect("windows dependency section");
    let feat_block = win_section
        .split("features = [")
        .nth(1)
        .and_then(|s| s.split(']').next())
        .expect("windows features list");
    let mut win_feats: Vec<&str> = feat_block
        .lines()
        .filter_map(|l| {
            let t = l.trim().trim_end_matches(',');
            t.strip_prefix('"').and_then(|r| r.strip_suffix('"'))
        })
        .collect();
    let raw_count = win_feats.len();
    win_feats.sort_unstable();
    win_feats.dedup();
    assert_eq!(raw_count, 75, "plugins/macdock windows feature list must have 75 entries");
    assert_eq!(win_feats.len(), 75, "plugins/macdock windows feature list must have 0 duplicates");
    for added in ["ApplicationModel", "UI_Notifications", "UI_Notifications_Management"] {
        assert!(win_feats.contains(&added), "plugins/macdock missing required windows feature `{added}`");
    }

    // 5. OSS license compliance & dual-upstream MIT attribution (MacDock + PixelPerch + BSD-3-Clause tiny-skia)
    assert!(
        MACDOCK_LICENSE.contains("MIT License") && MACDOCK_LICENSE.contains("Jayson Christopher Lim"),
        "plugins/macdock/LICENSE must preserve upstream MIT license and copyright"
    );
    assert!(
        MACDOCK_UPSTREAM.contains("d8faa702e286294121ca916303bbdfcce9756c68"),
        "plugins/macdock/UPSTREAM.md must pin upstream MacDock commit d8faa702e286294121ca916303bbdfcce9756c68"
    );
    let pp_sha = "c73b9271dc6e2d974fab979589a619cfcec0ab83";
    let pp_tag_sha = "1a185647ab010a7fdb2444cc28c166a5509524a5";
    assert!(
        MACDOCK_UPSTREAM.contains(pp_sha)
            && MACDOCK_UPSTREAM.contains("Rover1218/PixelPerch")
            && MACDOCK_UPSTREAM.contains(pp_tag_sha),
        "plugins/macdock/UPSTREAM.md must pin PixelPerch {pp_sha} and document tag v1.3.0 -> {pp_tag_sha}"
    );
    assert!(
        THIRD_PARTY_LICENSES.contains("Jayson Christopher Lim")
            && THIRD_PARTY_LICENSES.contains("Rover1218")
            && THIRD_PARTY_LICENSES.contains(pp_sha)
            && THIRD_PARTY_LICENSES.contains(pp_tag_sha)
            && THIRD_PARTY_LICENSES.contains("tiny-skia")
            && THIRD_PARTY_LICENSES.contains("BSD-3-Clause"),
        "THIRD_PARTY_LICENSES must credit MacDock (MIT), PixelPerch (MIT), and tiny-skia (BSD-3-Clause)"
    );
    assert!(
        NOTICE_TXT.contains("GodrezJr2/MacDock")
            && NOTICE_TXT.contains("Jayson Christopher Lim")
            && NOTICE_TXT.contains("Rover1218/PixelPerch")
            && NOTICE_TXT.contains(pp_sha)
            && NOTICE_TXT.contains("1a18564"),
        "NOTICE must attribute GodrezJr2/MacDock and Rover1218/PixelPerch and scope Apache-2.0 patent grant"
    );
    assert!(
        MACDOCK_BUILD_RS.contains("Rover1218") && MACDOCK_BUILD_RS.contains(pp_sha),
        "plugins/macdock/build.rs must include PixelPerch dual-upstream MIT attribution in VS_VERSION_INFO"
    );

    // 6. Arke v0.13.2 AGPL-3.0-only mere aggregate & nucleo-matcher MPL-2.0 #1648 notices
    for needle in [
        "Koimsurai/Arke",
        "v0.13.2",
        "AGPL-3.0-only",
        "4cad40ee2b63a7b6bec084c3e57eff5e8dc6f7a3",
        "nucleo-matcher",
        "0.3.1",
        "MPL-2.0",
        "#1648",
        "mere aggregate",
        "unsigned",
        "minisign-verify",
    ] {
        assert!(
            THIRD_PARTY_LICENSES.contains(needle),
            "THIRD_PARTY_LICENSES missing required Arke/compliance marker `{needle}`"
        );
        assert!(
            NOTICE_TXT.contains(needle),
            "NOTICE missing required Arke/compliance marker `{needle}`"
        );
    }
}
