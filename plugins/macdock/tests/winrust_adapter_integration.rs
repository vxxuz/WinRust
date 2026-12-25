//! Gate 3 PROGRAMING — MacDock WinRust Adapter, Privacy Defaults & Security Integration Tests
//! Owner: [PRG4-SA3] Debora (PROGRAMING-TEAM-4)
//! Preserves T-PRG-SA4-13 and T-PRG-SA4-14 across AC-IPC-01..03, AC-SEC-01..02, AC-CFG-01..02, AC-OS-01,
//! and verifies Gate 3 `net_model`, `fly_power`, `flyout_anchor`, and `SEC-SA3-01..06` contracts.

use std::fs;
use std::path::PathBuf;

use macdock_winrust::config::{
    tint_rgb, Config, DOCK_GAP, ICON_SIZE, MAGNIFY, SUPPORTED_LANGUAGES, TINTS, TINT_COLORS,
};
use macdock_winrust::winrust_adapter::{
    autorun_managed_by_winrust, classify_launch_target, consume_taskbar_state_in,
    detect_rust_search_at, is_claude_oauth_compiled, is_unc_path, is_upstream_updater_enabled,
    is_win10_fallback_for_build, map_winrust_lang, map_winrust_style_to_tint,
    migrate_winrust_first_run, mutex_retry_count, parse_cli_args, parse_hide_onedrive_cfg,
    parse_taskbar_state_snapshot, remember_taskbar_state_in, resolve_spotlight_hotkey,
    resolve_spotlight_hotkey_with_register_result, run_guarded, sanitize_drop_files,
    serialize_taskbar_state_snapshot, telemetry_snapshot, validate_drop_path,
    validate_tray_copydata, ActiveChord, CliAction, LaunchRoute, SpotlightHotkeyMode,
    TaskbarStateSnapshot, TrayPacketKind, WinRustSeedFiles, DROP_MAX_FILES,
    ERROR_HOTKEY_ALREADY_REGISTERED, NORMAL_MUTEX_RETRIES, RESTART_MUTEX_RETRIES, SENTINEL_CLASS,
    TRAY_COPYDATA_MAX_BYTES, TRAY_COPYDATA_MIN_BYTES, UPSTREAM_COMMIT, UPSTREAM_MUTEX_NAME,
    VERSION_BANNER, WIN11_MIN_BUILD, WINRUST_MUTEX_NAME,
};

fn unique_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "macdock-sa4-int-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

#[test]
fn t_prg_sa4_13_winrust_privacy_and_security_defaults_contract() {
    // 1. Compile-time security gates (AC-SEC-02 / SEC-01 / SEC-06)
    assert!(
        !is_upstream_updater_enabled(),
        "upstream-updater feature MUST be disabled by default in WinRust releases"
    );
    assert!(
        !is_claude_oauth_compiled(),
        "claude-usage OAuth network feature MUST be disabled by default in WinRust releases"
    );
    assert!(
        autorun_managed_by_winrust(),
        "WinRust build MUST delegate autostart solely to Task 'topbar' (0 duplicate HKCU\\Run\\MacDock)"
    );

    // 2. Config::default() safe WinRust defaults & locked visual baseline
    let cfg = Config::default();
    assert!(!cfg.update_check, "UpdateCheck must default to false");
    assert!(!cfg.ai_usage, "AiUsage must default to false");
    assert!(!cfg.claude_usage_oauth, "ClaudeUsageOAuth must default to false");
    assert!(!cfg.desktop_widgets, "DesktopWidgets must default to false");
    assert!(!cfg.win_spotlight, "WinKeySpotlight must default to false (protects ReShell Win+1..3)");
    assert_eq!(cfg.spotlight_hotkey_mode, "auto");
    assert!(cfg.hide_taskbar, "HideTaskbar must default to true");
    assert!(cfg.menu_bar, "MenuBar must default to true");
    assert!(cfg.secondary_docks, "SecondaryDocks must default to true");
    assert!(cfg.app_switcher, "AppSwitcher must default to true");
    assert!(cfg.icon_tiles, "IconTiles must default to true");
    assert_eq!(cfg.icon_size, 52.0);
    assert_eq!(cfg.magnify, 1.75);
    assert_eq!(cfg.dock_gap, 6.0);
    assert_eq!(cfg.launchpad_style, "apps");

    // 3. Slider ranges, tint palette & supported languages match DSG-M07 spec
    assert_eq!(ICON_SIZE, (16.0, 128.0));
    assert_eq!(MAGNIFY, (1.0, 3.0));
    assert_eq!(DOCK_GAP, (0.0, 24.0));
    assert_eq!(TINTS, ["none", "auto", "dark", "light", "color"]);
    assert_eq!(SUPPORTED_LANGUAGES, ["auto", "en", "id", "zh-CN"]);
    assert_eq!(TINT_COLORS.len(), 5);
    assert_eq!(tint_rgb("blue"), Some((0x0A, 0x84, 0xFF)));
    assert_eq!(tint_rgb("purple"), Some((0xBF, 0x5A, 0xF2)));
    assert_eq!(tint_rgb("pink"), Some((0xFF, 0x37, 0x5F)));
    assert_eq!(tint_rgb("orange"), Some((0xFF, 0x9F, 0x0A)));
    assert_eq!(tint_rgb("green"), Some((0x30, 0xD1, 0x58)));

    // 4. Parsing hostile/tampered config JSON enforces WinRust safety invariants & clamps ranges
    let mut tampered = Config::parse_json_str(
        r#"{
            "UpdateCheck": true,
            "ClaudeUsageOAuth": true,
            "IconSize": 999.0,
            "Magnify": 10.0,
            "DockGap": -5.0,
            "SpotlightHotkeyMode": "invalid_value",
            "Pinned": ["C:\\Windows\\explorer.exe", "macdock:apps"],
            "Widgets": {"Custom": true}
        }"#,
    )
    .expect("parse valid config JSON");
    tampered.enforce_winrust_safety_invariants();
    assert!(!tampered.update_check, "enforce_winrust_safety_invariants must lock UpdateCheck=false");
    assert!(!tampered.claude_usage_oauth, "enforce_winrust_safety_invariants must lock ClaudeUsageOAuth=false");
    assert_eq!(tampered.icon_size, 128.0);
    assert_eq!(tampered.magnify, 3.0);
    assert_eq!(tampered.dock_gap, 0.0);
    assert_eq!(tampered.spotlight_hotkey_mode, "auto");

    // 5. Reset All restores safe WinRust defaults while preserving pinned apps & unknown widget keys
    tampered.ai_usage = true;
    tampered.desktop_widgets = true;
    tampered.icon_size = 96.0;
    tampered.reset_winrust_defaults();
    assert_eq!(tampered.icon_size, 52.0);
    assert!(!tampered.ai_usage);
    assert!(!tampered.desktop_widgets);
    assert!(!tampered.update_check);
    assert_eq!(tampered.pinned, vec!["C:\\Windows\\explorer.exe", "macdock:apps"]);
    let serialized = tampered.to_json_value();
    assert_eq!(serialized["UpdateCheck"], false);
    assert_eq!(serialized["SpotlightHotkeyMode"], "auto");
    assert!(serialized.get("Widgets").is_some(), "unknown/widget keys must survive Reset All");
}

#[test]
fn t_prg_sa4_14_adapter_ipc_hotkey_cfg_uipi_deelevation_and_win10_fallback() {
    // 1. AC-IPC-01 / Kontrak A: sentinel window class, dual mutexes, version banner, CLI parsing
    assert_eq!(SENTINEL_CLASS, "topbar");
    assert_eq!(WINRUST_MUTEX_NAME, "Local\\topbar-single");
    assert_eq!(UPSTREAM_MUTEX_NAME, "MacDock.Singleton");
    assert!(VERSION_BANNER.contains("MacDock v0.8.0-winrust"));
    assert_eq!(UPSTREAM_COMMIT, "d8faa702e286294121ca916303bbdfcce9756c68");

    assert_eq!(parse_cli_args(["--version"]), CliAction::Version);
    assert_eq!(parse_cli_args(["--restore"]), CliAction::Restore);
    assert_eq!(
        parse_cli_args(["--restart"]),
        CliAction::Restart { open_settings: false }
    );
    assert_eq!(
        parse_cli_args(["--settings"]),
        CliAction::RunNormal { open_settings: true }
    );
    assert_eq!(mutex_retry_count(CliAction::Restore), 0);
    assert_eq!(mutex_retry_count(CliAction::Version), 0);
    assert_eq!(
        mutex_retry_count(CliAction::RunNormal { open_settings: false }),
        NORMAL_MUTEX_RETRIES
    );
    assert_eq!(
        mutex_retry_count(CliAction::Restart { open_settings: false }),
        RESTART_MUTEX_RETRIES
    );

    // 2. AC-CFG-01: Spotlight 4-mode hotkey conflict resolution with rust-search detection
    let fake_pf = unique_temp_dir("pf");
    assert!(!detect_rust_search_at(&fake_pf, &["explorer.exe"]));
    assert!(detect_rust_search_at(&fake_pf, &["rs-launcher.exe"]));
    fs::create_dir_all(fake_pf.join("rs-search")).unwrap();
    fs::write(fake_pf.join("rs-search").join("rs.exe"), b"MZ").unwrap();
    assert!(detect_rust_search_at(&fake_pf, &[]));
    let _ = fs::remove_dir_all(&fake_pf);

    let auto_conflict = resolve_spotlight_hotkey(SpotlightHotkeyMode::Auto, true);
    assert_eq!(auto_conflict.active_chord, ActiveChord::CtrlAltSpace);
    assert!(!auto_conflict.claims_alt_space);
    assert_eq!(auto_conflict.badge, "Ctrl+Alt+Space");

    let auto_standalone = resolve_spotlight_hotkey(SpotlightHotkeyMode::Auto, false);
    assert_eq!(auto_standalone.active_chord, ActiveChord::AltSpace);
    assert!(auto_standalone.claims_alt_space);
    assert_eq!(auto_standalone.badge, "Alt+Space");

    let forced_err = resolve_spotlight_hotkey_with_register_result(
        SpotlightHotkeyMode::AltSpace,
        true,
        Some(ERROR_HOTKEY_ALREADY_REGISTERED),
    );
    assert!(
        forced_err
            .conflict_error
            .as_deref()
            .is_some_and(|m| m.contains("WinRust Search") && m.contains("Ctrl+Alt+Space")),
        "forced Alt+Space busy error must produce non-blocking guidance"
    );

    let disabled = resolve_spotlight_hotkey(SpotlightHotkeyMode::Disabled, true);
    assert_eq!(disabled.active_chord, ActiveChord::None);
    assert_eq!(disabled.badge, "Disabled");

    // 3. AC-CFG-02: topbar.cfg parser & first-run WinRust migration
    assert!(parse_hide_onedrive_cfg(None), "missing topbar.cfg defaults hide_onedrive=1");
    assert!(parse_hide_onedrive_cfg(Some("hide_onedrive=1\r\n")));
    assert!(!parse_hide_onedrive_cfg(Some("# comment\nhide_onedrive = 0\n")));
    assert_eq!(map_winrust_style_to_tint("win11-light"), "light");
    assert_eq!(map_winrust_style_to_tint("win11-dark"), "auto");
    assert_eq!(map_winrust_lang("id-ID"), "id");
    assert_eq!(map_winrust_lang("zh-CN"), "zh-CN");
    assert_eq!(map_winrust_lang("en-US"), "en");

    let mut migrated = Config::default();
    let seed = WinRustSeedFiles {
        autohide_txt: Some("1\n".into()),
        style_txt: Some("win11-light\n".into()),
        lang_txt: Some("id\n".into()),
    };
    migrate_winrust_first_run(&mut migrated, &seed, 19_045);
    assert!(migrated.auto_hide);
    assert_eq!(migrated.dock_tint, "light");
    assert_eq!(migrated.language, "id");
    assert!(!migrated.live_glass, "Win10 build 19045 must lock LiveGlass=false on migration");

    // 4. AC-IPC-02 / AC-IPC-03: Idempotent taskbar restore snapshot round-trip
    let snap_dir = unique_temp_dir("snap");
    let snap_file = snap_dir.join("topbar-taskbar-state.txt");
    let first = remember_taskbar_state_in(&snap_file, 2, true);
    assert_eq!(first, TaskbarStateSnapshot { appbar_state: 2, min_animate: Some(true) });
    // Calling remember again (e.g., crash respawn) MUST preserve original snapshot (2), not overwrite with 1
    let second = remember_taskbar_state_in(&snap_file, 1, false);
    assert_eq!(second.appbar_state, 2);
    let raw = serialize_taskbar_state_snapshot(first);
    assert_eq!(parse_taskbar_state_snapshot(&raw), Some(first));
    assert_eq!(consume_taskbar_state_in(&snap_file), Some(first));
    assert_eq!(consume_taskbar_state_in(&snap_file), None, "second --restore consume must be idempotent");
    let _ = fs::remove_dir_all(&snap_dir);

    // 5. AC-SEC-01 / SEC-02 / SEC-05: De-elevation launch routing, UNC drop block & WM_COPYDATA bounds
    assert_eq!(classify_launch_target(r"C:\Windows\notepad.exe", None), LaunchRoute::CommonProgram);
    assert_eq!(
        classify_launch_target(r"C:\Windows\notepad.exe", Some("notes.txt")),
        LaunchRoute::SessionUserExecutable
    );
    assert_eq!(classify_launch_target("ms-settings:display", None), LaunchRoute::WinRustSettings);
    assert_eq!(
        classify_launch_target("https://example.com", None),
        LaunchRoute::SessionUserShell
    );
    assert_eq!(classify_launch_target(r"\\attacker\share\evil.exe", None), LaunchRoute::Rejected);
    assert!(is_unc_path(r"\\evil\share\payload.lnk"));
    assert!(is_unc_path(r"\\?\UNC\evil\share\a"));
    assert!(!is_unc_path(r"\\?\C:\Windows\notepad.exe"));
    assert!(validate_drop_path(r"\\evil\share\a.txt").is_err());
    assert!(validate_drop_path("bad\0path").is_err());
    assert!(validate_drop_path(r"C:\Users\inok\doc.txt").is_ok());
    let many: Vec<String> = (0..50).map(|i| format!(r"C:\Temp\file_{i}.txt")).collect();
    assert_eq!(sanitize_drop_files(many).len(), DROP_MAX_FILES);

    assert!(validate_tray_copydata(1, &vec![0u8; TRAY_COPYDATA_MIN_BYTES - 1]).is_err());
    assert_eq!(
        validate_tray_copydata(1, &vec![0u8; TRAY_COPYDATA_MIN_BYTES]),
        Ok(TrayPacketKind::NotifyIcon)
    );
    assert!(validate_tray_copydata(1, &vec![0u8; TRAY_COPYDATA_MAX_BYTES + 1]).is_err());

    // 6. Panic guard (`catch_unwind`) recovers worker panics without terminating process
    assert!(run_guarded("sa4-ok-worker", || {}));
    assert!(!run_guarded("sa4-panic-worker", || panic!("simulated WGC device lost")));

    // 7. AC-OS-01: Windows 10 graceful fallback & DSG-M08 telemetry snapshot
    assert!(is_win10_fallback_for_build(19_045));
    assert!(!is_win10_fallback_for_build(WIN11_MIN_BUILD));
    assert!(!is_win10_fallback_for_build(22_631));

    let tel = telemetry_snapshot(
        true,
        true,
        true,
        true,
        true,
        22_631,
        true,
        SpotlightHotkeyMode::Auto,
    );
    assert_eq!(tel.deelevation_badge, "MEDIUM");
    assert_eq!(tel.mem_auto_synced, "SYNCED");
    assert_eq!(tel.eco_synced, "SYNCED");
    assert!(tel.hide_onedrive);
    assert_eq!(tel.mutex_name, "Local\\topbar-single");
    assert_eq!(tel.autorun_source, "Task \"topbar\"");
    assert!(!tel.upstream_updater_enabled);
    assert_eq!(tel.spotlight_badge, "Ctrl+Alt+Space");
}

#[test]
fn t_prg4_sa3_13_network_power_anchor_and_security_contracts() {
    use macdock_winrust::fly_power::{
        PowerFocus, PowerMenuAction, POWER_CONTENT_H_DIP, POWER_OUTER_H_DIP, POWER_OUTER_W_DIP, POWER_PAD_DIP,
        POWER_PANEL_H_DIP, POWER_PANEL_W_DIP,
    };
    use macdock_winrust::flyout_anchor::{resolve_flyout_anchor, AnchorAlign, FlyoutAnchor};
    use macdock_winrust::net_model::{
        aggregate_profiles, classify_net_tile, DualWifiDot, LinkLevel, NetDotAction, NetTileCircle, RadioHwState,
        RawNetProfile,
    };
    use macdock_winrust::winrust_adapter::{
        join_validated_system_exe, record_hotkey_resolution, spotlight_hotkey_badge, validate_system_exe_name,
        zeroize_string,
    };
    use std::path::Path;

    // 1. SEC-SA3-01/03: pinned system exe validator
    let sys32 = Path::new(r"C:\Windows\System32");
    assert!(validate_system_exe_name("shutdown.exe"));
    assert!(validate_system_exe_name("taskmgr.exe"));
    assert_eq!(join_validated_system_exe(sys32, "explorer.exe"), Some(sys32.join("explorer.exe")));
    assert_eq!(join_validated_system_exe(sys32, r"..\cmd.exe"), None);
    assert_eq!(join_validated_system_exe(sys32, "cmd.exe\0"), None);
    assert_eq!(join_validated_system_exe(sys32, r"\\evil\share\a.exe"), None);

    // 2. SEC-SA3-05: ForwardAppBar allowlist (0 | 2 accepted; 99 small payload rejected)
    assert_eq!(validate_tray_copydata(0, &[1u8; 8]), Ok(TrayPacketKind::ForwardAppBar));
    assert_eq!(validate_tray_copydata(2, &[2u8; 8]), Ok(TrayPacketKind::ForwardAppBar));
    assert!(validate_tray_copydata(99, &[3u8; 16]).is_err());

    // 3. SEC-SA3-06: zeroize_string overwrites full capacity including tail after pop()
    let mut pw = String::with_capacity(48);
    pw.push_str("TopSecretWifiKey");
    pw.pop();
    let cap = pw.capacity();
    zeroize_string(&mut pw);
    assert!(pw.is_empty());
    let ptr = pw.as_ptr();
    for i in 0..cap {
        assert_eq!(unsafe { std::ptr::read_volatile(ptr.add(i)) }, 0u8);
    }

    // 4. SpotlightHotkeyMode::from_config_str & Disabled badge
    assert_eq!(SpotlightHotkeyMode::from_config_str("disabled"), SpotlightHotkeyMode::Disabled);
    let disabled_res = resolve_spotlight_hotkey(SpotlightHotkeyMode::Disabled, false);
    record_hotkey_resolution(&disabled_res);
    assert_eq!(spotlight_hotkey_badge(), "Disabled");

    // 5. net_model end-to-end: dual-NIC tie-break, VPN-over-Wi-Fi, D12 dark glyph
    let snap_vpn = aggregate_profiles(
        &[
            RawNetProfile {
                if_type: 71,
                is_wlan: true,
                is_wwan: false,
                level: LinkLevel::Internet,
                is_internet_default: false,
                ssid: Some("Office".into()),
                profile_name: None,
                signal_bars: 5,
            },
            RawNetProfile {
                if_type: 131,
                is_wlan: false,
                is_wwan: false,
                level: LinkLevel::Internet,
                is_internet_default: true,
                ssid: None,
                profile_name: Some("WireGuard".into()),
                signal_bars: 0,
            },
        ],
        RadioHwState::On,
    );
    assert!(snap_vpn.vpn_active);
    let view_vpn = classify_net_tile(&snap_vpn);
    assert_eq!(view_vpn.scenario, "S09");
    assert_eq!(view_vpn.dot_action, NetDotAction::ToggleWifi(false));

    let snap_s06 = aggregate_profiles(
        &[RawNetProfile {
            if_type: 6,
            is_wlan: false,
            is_wwan: false,
            level: LinkLevel::Local,
            is_internet_default: false,
            ssid: None,
            profile_name: Some("Ethernet".into()),
            signal_bars: 0,
        }],
        RadioHwState::Off,
    );
    let view_s06 = classify_net_tile(&snap_s06);
    assert_eq!((view_s06.scenario, view_s06.circle, view_s06.dark_glyph, view_s06.dual_wifi_dot), ("S06", NetTileCircle::Limited, true, DualWifiDot::Off));

    // 6. fly_power D4 geometry, 4 actions, MB_DEFBUTTON2 default_cancel policy, focus navigation
    assert_eq!((POWER_OUTER_W_DIP, POWER_OUTER_H_DIP), (216.0, 180.0));
    assert_eq!((POWER_PANEL_W_DIP, POWER_PANEL_H_DIP), (190.0, 154.0));
    assert_eq!(POWER_PAD_DIP * 2.0 + POWER_CONTENT_H_DIP, 154.0);
    assert_eq!(PowerMenuAction::ALL.len(), 4);
    assert!(PowerMenuAction::Restart.policy().default_cancel);
    assert!(PowerMenuAction::ShutDown.policy().default_cancel);
    assert!(!PowerMenuAction::LockScreen.policy().requires_confirm);
    assert!(!PowerMenuAction::Sleep.policy().requires_confirm);
    let mut focus = PowerFocus::new();
    focus.handle_vk(PowerFocus::VK_END, false);
    assert_eq!(focus.handle_vk(PowerFocus::VK_RETURN, false), Some(PowerMenuAction::ShutDown));

    // 7. flyout_anchor CalFly 306 CenterX
    let cal_anchor: FlyoutAnchor = AnchorAlign::center_of(650, 790);
    assert_eq!(resolve_flyout_anchor(cal_anchor, 306, 402.0, 1440, 1.0), (567, 153.0, 13.0));
}

#[test]
fn t_prg4_sa4_island_disk_drive_and_v3_defaults_contract() {
    use macdock_winrust::config::{apply_save_key, sanitize_drive_letter};
    use serde_json::{json, Map, Value};

    let cfg = Config::default();
    assert_eq!(cfg.island_disk_drive, None);
    assert!(cfg.auto_hide);
    assert_eq!(cfg.auto_hide_mode, macdock_winrust::config::AutoHideMode::Always);
    assert!(!cfg.light_mode);
    assert_eq!(cfg.clock_format, "auto");
    assert!(!cfg.clock_seconds);
    assert!(cfg.clock_show_date);
    let obj = cfg.to_json_value();
    let map = obj.as_object().expect("config JSON object");
    assert_eq!(map.len(), 49, "v3 Config must serialize exactly 49 public fields");
    assert_eq!(map.get("IslandDiskDrive"), Some(&Value::Null));

    assert_eq!(sanitize_drive_letter("d"), Some('D'));
    assert_eq!(sanitize_drive_letter("A"), Some('A'));
    assert_eq!(sanitize_drive_letter("z"), Some('Z'));
    assert_eq!(sanitize_drive_letter(" e "), Some('E'));
    for bad in ["", "   ", "0", "9", "AB", "D:", "D:\\", "é", "中", "-"] {
        assert_eq!(sanitize_drive_letter(bad), None, "expected reject for {bad:?}");
    }

    let parsed = Config::parse_json_str(r#"{"IslandDiskDrive":"d","AppsInDock":true}"#).unwrap();
    assert_eq!(parsed.island_disk_drive, Some('D'));
    assert_eq!(parsed.to_json_value()["IslandDiskDrive"], json!("D"));

    let bad_parsed = Config::parse_json_str(r#"{"IslandDiskDrive":"C:","Seasonal":"on","Snow":true}"#).unwrap();
    assert_eq!(bad_parsed.island_disk_drive, None);
    let out = bad_parsed.to_json_value();
    assert!(out.get("Seasonal").is_none() && out.get("Snow").is_none());

    let mut save_map = Map::new();
    apply_save_key(&mut save_map, "IslandDiskDrive", json!("g"));
    assert_eq!(save_map.get("IslandDiskDrive"), Some(&json!("G")));
    apply_save_key(&mut save_map, "IslandDiskDrive", json!("12"));
    assert_eq!(save_map.get("IslandDiskDrive"), Some(&Value::Null));
}
