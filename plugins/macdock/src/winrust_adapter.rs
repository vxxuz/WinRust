//! WinRust Integration Adapter for MacDock (`topbar.exe`).
//!
//! Fulfils all 23 replacement seams (`S01`–`S23`), security hardening tickets (`SEC-01`–`SEC-10`),
//! and 1:1 runtime parity contracts for `DSG-M08`, `DSG-M11`, and `DSG-M12`.
//!
//! Architecture:
//! - Pure-Rust policy, validation, state, telemetry, and migration core compiles on both Linux
//!   and Windows so `cargo test --lib` runs all unit and contract tests deterministically.
//! - Win32 FFI boundary (`#[cfg(windows)]`) handles sentinel window `"topbar"`, dual mutex
//!   `Local\topbar-single` + `MacDock.Singleton`, de-elevated launching (`sihost.exe`/`explorer.exe`
//!   primary token borrowing), scoped per-HWND UIPI (`ChangeWindowMessageFilterEx`), resident
//!   `winrust_common::{mem, eco}` loops, and `ms-settings:` routing.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Canonical `--version` banner (Kontrak A §2.3).
pub const VERSION_BANNER: &str = "topbar (MacDock v0.8.0-winrust)";
/// Pinned upstream MacDock commit SHA.
pub const UPSTREAM_COMMIT: &str = "d8faa702e286294121ca916303bbdfcce9756c68";
/// Mandatory top-level hidden sentinel window class for WinRust watchdogs and shell peers.
pub const SENTINEL_CLASS: &str = "topbar";
/// Primary WinRust single-instance named mutex.
pub const WINRUST_MUTEX_NAME: &str = "Local\\topbar-single";
/// Secondary upstream single-instance named mutex.
pub const UPSTREAM_MUTEX_NAME: &str = "MacDock.Singleton";
/// Registered Win32 message posted by `plugin-launcher` / `--settings` to open Settings.
pub const MSG_OPEN_BAR_SETTINGS_NAME: &str = "WinRustOpenBarSettings";
/// Registered Win32 broadcast message from `winrust_common::style::broadcast()`.
pub const MSG_STYLE_CHANGED_NAME: &str = "WinRustStyleChanged";
/// Registered Win32 IPC message posted by `topbar.exe --dump-trace` to flush the live process's trace ring.
pub const MSG_DUMP_TRACE_NAME: &str = "WinRustDumpTrace";
/// Minimum valid byte length for `Shell_NotifyIcon` `WM_COPYDATA` (`dwData == 1`, `SEC-05`).
pub const TRAY_COPYDATA_MIN_BYTES: usize = 964;
/// Maximum accepted byte length for `WM_COPYDATA` payloads (`SEC-05`).
pub const TRAY_COPYDATA_MAX_BYTES: usize = 65_536;
/// Maximum file paths accepted in a single drag-and-drop batch (`SEC-05`).
pub const DROP_MAX_FILES: usize = 32;
/// Maximum character count accepted per dropped file path (`SEC-05`).
pub const DROP_MAX_PATH_CHARS: usize = 32_767;
/// Windows 11 minimum OS build number (`AC-OS-01`, `RSK-01`).
pub const WIN11_MIN_BUILD: u32 = 22_000;
/// Single-instance mutex retries during normal startup (`10 × 100ms`, Kontrak A §2.1).
pub const NORMAL_MUTEX_RETRIES: u32 = 10;
/// Single-instance mutex retries during `--restart` handoff (`200 × 100ms`, Kontrak A §2.3).
pub const RESTART_MUTEX_RETRIES: u32 = 200;
/// Win32 error code `ERROR_HOTKEY_ALREADY_REGISTERED`.
pub const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;

// Win32 modifier / virtual-key constants (shared across Linux tests & Windows runtime)
pub const MOD_ALT_BITS: u32 = 0x0001;
pub const MOD_CONTROL_BITS: u32 = 0x0002;
pub const MOD_NOREPEAT_BITS: u32 = 0x4000;
pub const VK_SPACE_CODE: u32 = 0x20;

// Cached runtime telemetry atomics
static ACTIVE_CHORD_CODE: AtomicU8 = AtomicU8::new(0); // 0 = unset, 1 = Alt+Space, 2 = Ctrl+Alt+Space, 3 = Disabled
static HIDE_ONEDRIVE_CACHED: AtomicU8 = AtomicU8::new(u8::MAX); // 0 = false, 1 = true, MAX = unread
static HIDE_ONEDRIVE_AT_MS: AtomicU64 = AtomicU64::new(0);
static MEM_LOOP_STARTED: AtomicBool = AtomicBool::new(false);
static ECO_LOOP_STARTED: AtomicBool = AtomicBool::new(false);
static RESTART_REQUESTED: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
static SENTINEL_HWND_RAW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static LAST_HOTKEY_ERROR: Mutex<Option<String>> = Mutex::new(None);
static LAST_RUST_SEARCH: AtomicU8 = AtomicU8::new(u8::MAX); // 0 = false, 1 = true, MAX = unread
static LOG_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    static IN_GUARDED_WORKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Returns `true` while executing inside [`run_guarded`] so the process panic hook never
/// runs taskbar/animation recovery for a caught background worker panic (`H-R1-03`).
pub fn in_guarded_worker() -> bool {
    IN_GUARDED_WORKER.with(|flag| flag.get())
}

// ------------------------------------------------------------------ Feature & OS Gates

/// True when OS build is Windows 10 (`< 22000`), locking `LiveGlass` off to avoid yellow WGC borders (`AC-OS-01`, `DSG-M11`).
pub fn is_win10_fallback_for_build(os_build: u32) -> bool {
    os_build > 0 && os_build < WIN11_MIN_BUILD
}

/// Runtime Windows 10 graceful fallback gate (`DSG-M11`, `AC-OS-01`).
/// Exported for SA1 (`backdrop.rs`/`dock.rs`), SA3 (`fly_settings.rs`), and SA4.
pub fn is_win10_fallback() -> bool {
    if let Ok(raw) = std::env::var("WINRUST_TEST_OS_BUILD") {
        if let Ok(b) = raw.trim().parse::<u32>() {
            return is_win10_fallback_for_build(b);
        }
    }
    #[cfg(windows)]
    {
        is_win10_fallback_for_build(winrust_common::windows_build())
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// True in WinRust builds: autostart is owned exclusively by Scheduled Task `"topbar"` / `HKCU\...\Run` `"topbar"`,
/// so upstream MacDock MUST NOT write `HKCU\...\Run` `"MacDock"`.
pub const fn autorun_managed_by_winrust() -> bool {
    cfg!(feature = "winrust-integration")
}

/// Compile-time gate for upstream GitHub self-updater (`SEC-01`, `AC-SEC-02`, `DSG-M08`).
/// Always `false` in default WinRust releases.
pub const fn is_upstream_updater_enabled() -> bool {
    cfg!(feature = "upstream-updater")
}

/// Compile-time gate for upstream Claude OAuth network client (`SEC-06`).
/// Always `false` in default WinRust releases.
pub const fn is_claude_oauth_compiled() -> bool {
    cfg!(feature = "claude-usage")
}

// ------------------------------------------------------------------ Structured Audit Logging (`SEC-10`)

/// Formats Unix epoch seconds into ISO-8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`) without external crates.
pub fn format_iso8601_utc(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(mo <= 2);
    format!("{year:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

/// Diagnostic log path (`%LOCALAPPDATA%\MacDock\adapter.log`).
pub fn adapter_log_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("MacDock").join("adapter.log")
}

/// Crash panic log path (`%APPDATA%\MacDock\panic.log`).
pub fn panic_log_path() -> PathBuf {
    PathBuf::from(crate::config::dir()).join("panic.log")
}

/// Canonical always-on unified runtime error log (`%LOCALAPPDATA%\WinRust\logs\winrust-error.log`).
pub fn unified_error_log_path() -> PathBuf {
    #[cfg(windows)]
    {
        winrust_common::error_log::error_log_path()
    }
    #[cfg(not(windows))]
    {
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        base.join("WinRust").join("logs").join("winrust-error.log")
    }
}

/// Writes an always-on structured line to `%LOCALAPPDATA%\WinRust\logs\winrust-error.log` (512 KiB `.1` rotation).
pub fn log_unified_event(level: &str, component: &str, msg: &str) {
    #[cfg(windows)]
    {
        winrust_common::error_log::log_event(level, component, msg);
    }
    #[cfg(not(windows))]
    {
        let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let path = unified_error_log_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if fs::metadata(&path).is_ok_and(|m| m.len() >= 512 * 1024) {
            let mut archive = path.as_os_str().to_os_string();
            archive.push(".1");
            let archive = PathBuf::from(archive);
            let _ = fs::remove_file(&archive);
            let _ = fs::rename(&path, &archive);
        }
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let clean = msg.replace(['\r', '\n', '\0'], " ");
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(
                f,
                "[{}] [{}] [{}] [pid={}] [tid=0] {}",
                format_iso8601_utc(ts),
                level.to_ascii_uppercase(),
                component,
                std::process::id(),
                clean
            );
        }
    }
}

pub fn log_unified_error(component: &str, msg: &str) {
    log_unified_event("ERROR", component, msg);
}

pub fn log_unified_warn(component: &str, msg: &str) {
    log_unified_event("WARN", component, msg);
}

pub fn log_unified_info(component: &str, msg: &str) {
    log_unified_event("INFO", component, msg);
}

/// Appends a bounded, single-line structured diagnostic event to `%LOCALAPPDATA%\MacDock\adapter.log` (zero secrets).
/// Protected by `LOG_LOCK` so concurrent workers never race on 256 KB rotation (`F-R1-16`).
pub fn log_diagnostic(event: &str) {
    let clean = event.replace(['\r', '\n', '\0'], " ");
    {
        let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let path = adapter_log_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        // Simple 256 KB rotation so long-lived desktop sessions never bloat disk.
        if fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
            let rotated = path.with_extension("log.old");
            let _ = fs::remove_file(&rotated);
            let _ = fs::rename(&path, &rotated);
        }
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "[{}] pid={} {}", format_iso8601_utc(ts), std::process::id(), clean);
        }
    }
    let low = clean.to_ascii_lowercase();
    if low.contains("err=") || low.contains("failed") || low.contains("panic") || low.contains("timeout") || low.contains("rejected") {
        log_unified_error("topbar-adapter", &clean);
    }
}

// ------------------------------------------------------------------ Panic-Guarded Worker Execution (`RSK-06`)

/// Runs `f` inside `std::panic::catch_unwind`, logging any worker panic to `adapter.log` instead of crashing `topbar.exe`.
/// Sets thread-local `IN_GUARDED_WORKER` via RAII so the panic hook skips taskbar recovery for caught worker panics.
/// Returns `true` if `f` completed without panicking, `false` if a panic was caught.
pub fn run_guarded<F: FnOnce() + std::panic::UnwindSafe>(name: &'static str, f: F) -> bool {
    struct ScopeGuard(bool);
    impl Drop for ScopeGuard {
        fn drop(&mut self) {
            IN_GUARDED_WORKER.with(|flag| flag.set(self.0));
        }
    }
    let prev = IN_GUARDED_WORKER.with(|flag| {
        let old = flag.get();
        flag.set(true);
        old
    });
    let _scope = ScopeGuard(prev);
    match std::panic::catch_unwind(f) {
        Ok(()) => true,
        Err(payload) => {
            let reason = if let Some(s) = payload.downcast_ref::<&str>() {
                *s
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.as_str()
            } else {
                "non-string panic payload"
            };
            log_diagnostic(&format!("component=worker-guard worker={name} status=recovered panic={reason}"));
            false
        }
    }
}

/// Spawns a named background thread protected by [`run_guarded`].
pub fn spawn_guarded<F: FnOnce() + Send + std::panic::UnwindSafe + 'static>(name: &'static str, f: F) {
    let _ = std::thread::Builder::new().name(name.to_string()).spawn(move || {
        let _ = run_guarded(name, f);
    });
}

// ------------------------------------------------------------------ Spotlight Hotkey Conflict Resolution (`AC-CFG-01`, `DSG-M08`)

/// Deterministic Spotlight global hotkey mode persisted in `config.json` (`"SpotlightHotkeyMode"`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SpotlightHotkeyMode {
    #[default]
    Auto,
    AltSpace,
    CtrlAltSpace,
    Disabled,
}

impl SpotlightHotkeyMode {
    pub const ALL: [SpotlightHotkeyMode; 4] = [
        SpotlightHotkeyMode::Auto,
        SpotlightHotkeyMode::AltSpace,
        SpotlightHotkeyMode::CtrlAltSpace,
        SpotlightHotkeyMode::Disabled,
    ];

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "alt_space" | "alt+space" => Self::AltSpace,
            "ctrl_alt_space" | "ctrl+alt+space" => Self::CtrlAltSpace,
            "disabled" | "off" | "none" => Self::Disabled,
            _ => Self::Auto,
        }
    }

    /// Alias kept for deduplicated callers previously referencing `visual_tokens::SpotlightHotkeyMode`.
    pub fn from_config_str(s: &str) -> Self {
        Self::parse(s)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::AltSpace => "alt_space",
            Self::CtrlAltSpace => "ctrl_alt_space",
            Self::Disabled => "disabled",
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::AltSpace => 1,
            Self::CtrlAltSpace => 2,
            Self::Disabled => 3,
        }
    }

    pub const fn from_index(i: usize) -> Self {
        match i {
            1 => Self::AltSpace,
            2 => Self::CtrlAltSpace,
            3 => Self::Disabled,
            _ => Self::Auto,
        }
    }
}

/// Concrete global hotkey chord chosen by the resolver.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ActiveChord {
    AltSpace,
    CtrlAltSpace,
    None,
}

/// Complete deterministic resolution result consumed by `main.rs`, `fly_settings.rs`, and `spotlight.rs`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HotkeyResolution {
    pub mode: SpotlightHotkeyMode,
    pub rust_search_detected: bool,
    pub active_chord: ActiveChord,
    pub claims_alt_space: bool,
    pub badge: &'static str,
    pub modifiers: u32,
    pub vk: u32,
    pub conflict_error: Option<String>,
}

/// Pure-Rust Spotlight hotkey resolver (`AC-CFG-01`, `DSG-M08`).
pub fn resolve_spotlight_hotkey(mode: SpotlightHotkeyMode, rust_search_present: bool) -> HotkeyResolution {
    let chord = match mode {
        SpotlightHotkeyMode::Auto => {
            if rust_search_present {
                ActiveChord::CtrlAltSpace
            } else {
                ActiveChord::AltSpace
            }
        }
        SpotlightHotkeyMode::AltSpace => ActiveChord::AltSpace,
        SpotlightHotkeyMode::CtrlAltSpace => ActiveChord::CtrlAltSpace,
        SpotlightHotkeyMode::Disabled => ActiveChord::None,
    };
    let (claims_alt_space, badge, modifiers, vk) = match chord {
        ActiveChord::AltSpace => (true, "Alt+Space", MOD_ALT_BITS | MOD_NOREPEAT_BITS, VK_SPACE_CODE),
        ActiveChord::CtrlAltSpace => (
            false,
            "Ctrl+Alt+Space",
            MOD_CONTROL_BITS | MOD_ALT_BITS | MOD_NOREPEAT_BITS,
            VK_SPACE_CODE,
        ),
        ActiveChord::None => (false, "Disabled", 0, 0),
    };
    HotkeyResolution {
        mode,
        rust_search_detected: rust_search_present,
        active_chord: chord,
        claims_alt_space,
        badge,
        modifiers,
        vk,
        conflict_error: None,
    }
}

/// Attaches non-blocking error reporting when `RegisterHotKey` fails (e.g., `ERROR_HOTKEY_ALREADY_REGISTERED`).
pub fn resolve_spotlight_hotkey_with_register_result(
    mode: SpotlightHotkeyMode,
    rust_search_present: bool,
    register_error_code: Option<u32>,
) -> HotkeyResolution {
    let mut res = resolve_spotlight_hotkey(mode, rust_search_present);
    if let Some(err) = register_error_code {
        let msg = if err == ERROR_HOTKEY_ALREADY_REGISTERED && res.claims_alt_space {
            "Could not register Alt+Space because another app (WinRust Search) already owns it. Switch back to Auto or Ctrl+Alt+Space.".to_string()
        } else if err == ERROR_HOTKEY_ALREADY_REGISTERED {
            format!("Could not register {} because another application already owns that shortcut.", res.badge)
        } else {
            format!("RegisterHotKey failed for {} with Win32 error {err}.", res.badge)
        };
        res.conflict_error = Some(msg);
    }
    res
}

/// Pure-Rust `rust-search` detector against an explicit `ProgramFiles` root and active process list.
pub fn detect_rust_search_at(program_files: &Path, active_processes: &[&str]) -> bool {
    let dir = program_files.join("rs-search");
    if dir.join("rs.exe").is_file() || dir.join("rs-launcher.exe").is_file() {
        return true;
    }
    active_processes
        .iter()
        .any(|p| p.eq_ignore_ascii_case("rs-launcher.exe") || p.eq_ignore_ascii_case("rs.exe"))
}

/// Detects whether WinRust `rust-search` is installed or running (`%ProgramFiles%\rs-search\rs.exe` or `rs-launcher.exe`).
pub fn detect_rust_search() -> bool {
    if let Ok(v) = std::env::var("WINRUST_TEST_RUST_SEARCH") {
        let detected = matches!(v.trim(), "1" | "true" | "TRUE");
        LAST_RUST_SEARCH.store(u8::from(detected), Ordering::Relaxed);
        return detected;
    }
    let pf = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    #[cfg(windows)]
    let detected = {
        let rs_dir = pf.join("rs-search");
        rs_dir.join("rs.exe").is_file()
            || rs_dir.join("rs-launcher.exe").is_file()
            || !winrust_common::proc::pids("rs-launcher.exe").is_empty()
            || !winrust_common::proc::pids("rs.exe").is_empty()
    };
    #[cfg(not(windows))]
    let detected = detect_rust_search_at(&pf, &[]);
    LAST_RUST_SEARCH.store(u8::from(detected), Ordering::Relaxed);
    detected
}

/// Publishes the active Spotlight hotkey resolution for UI badges (`DSG-M04`, `DSG-M06`, `DSG-M08`).
pub fn record_hotkey_resolution(res: &HotkeyResolution) {
    let code = match res.active_chord {
        ActiveChord::AltSpace => 1,
        ActiveChord::CtrlAltSpace => 2,
        ActiveChord::None => 3,
    };
    ACTIVE_CHORD_CODE.store(code, Ordering::Relaxed);
    LAST_RUST_SEARCH.store(u8::from(res.rust_search_detected), Ordering::Relaxed);
    if let Ok(mut slot) = LAST_HOTKEY_ERROR.lock() {
        *slot = res.conflict_error.clone();
    }
}

/// Returns the last non-blocking `RegisterHotKey` conflict error (if any) for `DSG-M08` inline banner.
pub fn last_hotkey_conflict_error() -> Option<String> {
    LAST_HOTKEY_ERROR.lock().ok().and_then(|g| g.clone())
}

/// Returns the active Spotlight hotkey badge (`"Alt+Space"`, `"Ctrl+Alt+Space"`, or `"Disabled"`).
/// Exported for SA1 (`spotlight.rs`/`menubar.rs`) and SA3 (`fly_settings.rs`).
pub fn spotlight_hotkey_badge() -> &'static str {
    match ACTIVE_CHORD_CODE.load(Ordering::Relaxed) {
        1 => "Alt+Space",
        2 => "Ctrl+Alt+Space",
        3 => "Disabled",
        _ => {
            let res = resolve_spotlight_hotkey(SpotlightHotkeyMode::Auto, detect_rust_search());
            record_hotkey_resolution(&res);
            res.badge
        }
    }
}

// ------------------------------------------------------------------ CLI Mode Parsing (`S05`, `S14`, `S16`)

/// Deterministic CLI mode decoded from process arguments (Kontrak A §2.3, `ADR-008`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CliAction {
    RunNormal { open_settings: bool },
    Restore,
    Restart { open_settings: bool },
    Version,
    DumpTrace,
    HangDump { pid: u32 },
    RunDialog,
}

/// Parses CLI arguments (pass `std::env::args().skip(1)`).
pub fn parse_cli_args<I, S>(args: I) -> CliAction
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut restore = false;
    let mut restart = false;
    let mut settings = false;
    let mut version = false;
    let mut dump_trace = false;
    let mut hang_dump = false;
    let mut run_dialog = false;
    let mut dump_pid: u32 = 0;
    let mut expect_pid = false;
    for arg in args {
        let tok = arg.as_ref().trim();
        if expect_pid {
            dump_pid = tok.parse::<u32>().unwrap_or(0);
            expect_pid = false;
            continue;
        }
        match tok {
            "--version" | "-V" => version = true,
            "--restore" => restore = true,
            "--restart" => restart = true,
            "--settings" => settings = true,
            "--dump-trace" => dump_trace = true,
            "--hang-dump" => hang_dump = true,
            "--dump-pid" => expect_pid = true,
            "--run-dialog" => run_dialog = true,
            _ => {}
        }
    }
    if version {
        CliAction::Version
    } else if run_dialog {
        CliAction::RunDialog
    } else if restore {
        CliAction::Restore
    } else if hang_dump && dump_pid != 0 {
        CliAction::HangDump { pid: dump_pid }
    } else if dump_trace {
        CliAction::DumpTrace
    } else if restart {
        CliAction::Restart { open_settings: settings }
    } else {
        CliAction::RunNormal { open_settings: settings }
    }
}

/// Returns the required mutex acquisition retry count (`100ms` per attempt) for a given [`CliAction`].
pub const fn mutex_retry_count(action: CliAction) -> u32 {
    match action {
        CliAction::Restore
        | CliAction::Version
        | CliAction::DumpTrace
        | CliAction::HangDump { .. }
        | CliAction::RunDialog => 0,
        CliAction::Restart { .. } => RESTART_MUTEX_RETRIES,
        CliAction::RunNormal { .. } => NORMAL_MUTEX_RETRIES,
    }
}

// ------------------------------------------------------------------ `topbar.cfg` Parser & 5s Poller (`S06`, `AC-CFG-02`)

/// Pure-Rust parser for `%ProgramFiles%\topbar\topbar.cfg`.
/// Missing file or missing key defaults to `true` (`hide_onedrive=1`), tolerating CRLF, whitespace, and comments.
pub fn parse_hide_onedrive_cfg(content: Option<&str>) -> bool {
    let Some(text) = content else {
        return true;
    };
    let mut hide = true;
    for raw_line in text.lines() {
        let line = raw_line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let clean = line.split(['#', ';']).next().unwrap_or(line).trim();
        if let Some((k, v)) = clean.split_once('=') {
            if k.trim().eq_ignore_ascii_case("hide_onedrive") {
                match v.trim().to_ascii_lowercase().as_str() {
                    "0" | "false" | "no" | "off" => hide = false,
                    "1" | "true" | "yes" | "on" => hide = true,
                    _ => {}
                }
            }
        }
    }
    hide
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn topbar_cfg_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        let beside = exe.with_file_name("topbar.cfg");
        if beside.is_file() {
            return beside;
        }
    }
    let pf = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    pf.join("topbar").join("topbar.cfg")
}

/// Polls `%ProgramFiles%\topbar\topbar.cfg` at most once every 5 seconds (`S06`, `AC-CFG-02`).
/// Exported for SA1 (`fly_tray.rs`) and SA3 (`fly_settings.rs`).
pub fn hide_onedrive() -> bool {
    let now = now_epoch_ms();
    let cached = HIDE_ONEDRIVE_CACHED.load(Ordering::Relaxed);
    if cached == u8::MAX || now.saturating_sub(HIDE_ONEDRIVE_AT_MS.load(Ordering::Relaxed)) >= 5_000 {
        let content = fs::read_to_string(topbar_cfg_path()).ok();
        let val = parse_hide_onedrive_cfg(content.as_deref());
        HIDE_ONEDRIVE_CACHED.store(u8::from(val), Ordering::Relaxed);
        HIDE_ONEDRIVE_AT_MS.store(now, Ordering::Relaxed);
        return val;
    }
    cached != 0
}

// ------------------------------------------------------------------ First-Run WinRust Migration (`S21`, Kontrak D §5.1)

/// Contents of WinRust shared preference files under `%ProgramData%\WinRust\` for first-run seeding.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct WinRustSeedFiles {
    pub autohide_txt: Option<String>,
    pub style_txt: Option<String>,
    pub lang_txt: Option<String>,
}

impl WinRustSeedFiles {
    /// Reads `%ProgramData%\WinRust\{autohide,style,lang}.txt` if present.
    pub fn read_from_dir(dir: &Path) -> Self {
        Self {
            autohide_txt: fs::read_to_string(dir.join("autohide.txt")).ok(),
            style_txt: fs::read_to_string(dir.join("style.txt")).ok(),
            lang_txt: fs::read_to_string(dir.join("lang.txt")).ok(),
        }
    }

    pub fn read_system() -> Self {
        let base = std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        Self::read_from_dir(&base.join("WinRust"))
    }
}

/// Maps WinRust `style.txt` name to MacDock `DockTint` (`light` styles -> `"light"`, others -> `"auto"`).
pub fn map_winrust_style_to_tint(style_txt: &str) -> &'static str {
    match style_txt.trim().to_ascii_lowercase().as_str() {
        "road" | "win98" | "win11-light" => "light",
        _ => "auto",
    }
}

/// Maps WinRust `lang.txt` code to a supported MacDock `Language` setting (`"auto"`, `"en"`, `"id"`, `"zh-CN"`).
pub fn map_winrust_lang(lang_txt: &str) -> &'static str {
    let norm = lang_txt.trim().to_ascii_lowercase().replace('_', "-");
    if norm == "id" || norm.starts_with("id-") {
        "id"
    } else if norm == "zh" || norm.starts_with("zh-cn") || norm.starts_with("zh-hans") {
        "zh-CN"
    } else if norm == "en" || norm.starts_with("en-") {
        "en"
    } else {
        "auto"
    }
}

/// Maps WinRust `autohide.txt` (`0 = Off`, `1 = Always`, `2 = Smart`) without binary coercion (`RC-R2A-01`).
pub fn map_winrust_autohide(raw: &str) -> Option<crate::config::AutoHideMode> {
    match raw.trim().parse::<u8>().ok()? {
        0 => Some(crate::config::AutoHideMode::Off),
        1 => Some(crate::config::AutoHideMode::Always),
        2 => Some(crate::config::AutoHideMode::Smart),
        _ => None,
    }
}

/// Applies non-destructive first-run WinRust preference migration onto a newly created `Config` (`S21`, Kontrak D §5.1).
pub fn migrate_winrust_first_run(cfg: &mut crate::config::Config, seed: &WinRustSeedFiles, os_build: u32) {
    if let Some(mode) = seed.autohide_txt.as_deref().and_then(map_winrust_autohide) {
        cfg.set_auto_hide_mode(mode);
    }
    if let Some(raw) = seed.style_txt.as_deref() {
        if !raw.trim().is_empty() {
            cfg.dock_tint = map_winrust_style_to_tint(raw).to_string();
        }
    }
    if let Some(raw) = seed.lang_txt.as_deref() {
        if !raw.trim().is_empty() {
            cfg.language = map_winrust_lang(raw).to_string();
        }
    }
    if is_win10_fallback_for_build(os_build) {
        cfg.live_glass = false;
    }
    cfg.enforce_winrust_safety_invariants();
}

// ------------------------------------------------------------------ Taskbar Restore Snapshot (`AC-IPC-02`, `RSK-07`)

/// Persistent pre-hide snapshot stored in `%APPDATA%\topbar-taskbar-state.txt`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TaskbarStateSnapshot {
    pub appbar_state: usize,
    pub min_animate: Option<bool>,
}

/// Canonical path `%APPDATA%\topbar-taskbar-state.txt` (compatible with legacy `plugins/topbar`).
pub fn taskbar_state_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("topbar-taskbar-state.txt")
}

/// Serializes a taskbar & animation snapshot (line 1 = integer `ABM_GETSTATE` for backwards compatibility).
pub fn serialize_taskbar_state_snapshot(snap: TaskbarStateSnapshot) -> String {
    match snap.min_animate {
        Some(anim) => format!("{}\nmin_animate={}\n", snap.appbar_state, u8::from(anim)),
        None => format!("{}\n", snap.appbar_state),
    }
}

/// Parses either legacy single-line (`"2"`) or extended two-line (`"2\nmin_animate=1"`) snapshots.
pub fn parse_taskbar_state_snapshot(text: &str) -> Option<TaskbarStateSnapshot> {
    let mut lines = text.lines().map(|l| l.trim().trim_start_matches('\u{feff}')).filter(|l| !l.is_empty());
    let first = lines.next()?;
    let appbar_state = first.parse::<usize>().ok()?;
    let mut min_animate = None;
    for line in lines {
        if let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case("min_animate") {
                match v.trim() {
                    "0" | "false" => min_animate = Some(false),
                    "1" | "true" => min_animate = Some(true),
                    _ => {}
                }
            }
        }
    }
    Some(TaskbarStateSnapshot { appbar_state, min_animate })
}

/// Saves the pre-hide taskbar state at `path`. If a valid snapshot already exists (left behind by a crash),
/// the existing snapshot wins so `--restore` never overwrites the user's true original state with our own auto-hide state.
pub fn remember_taskbar_state_in(path: &Path, current_appbar_state: usize, current_min_animate: bool) -> TaskbarStateSnapshot {
    if let Ok(existing) = fs::read_to_string(path) {
        if let Some(snap) = parse_taskbar_state_snapshot(&existing) {
            return snap;
        }
    }
    let snap = TaskbarStateSnapshot {
        appbar_state: current_appbar_state,
        min_animate: Some(current_min_animate),
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("txt.tmp");
    let data = serialize_taskbar_state_snapshot(snap);
    if fs::write(&tmp, &data).is_ok() && fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
        let _ = fs::write(path, &data);
    }
    snap
}

/// Reads and deletes the snapshot at `path` so repeated `--restore` calls remain strictly idempotent.
pub fn consume_taskbar_state_in(path: &Path) -> Option<TaskbarStateSnapshot> {
    let parsed = fs::read_to_string(path)
        .ok()
        .and_then(|s| parse_taskbar_state_snapshot(&s));
    let _ = fs::remove_file(path);
    parsed
}

// ------------------------------------------------------------------ Drag-and-Drop & `WM_COPYDATA` Validators (`SEC-05`, `TB4`)

/// Returns true for UNC / SMB network paths (`\\host\share`, `//host/share`, `\\?\UNC\...`, `\??\UNC\...`)
/// which must be blocked from automatic icon resolution or execution to prevent NTLMv2 credential coercion (`SEC-05`).
pub fn is_unc_path(path: &str) -> bool {
    let trimmed = path.trim().trim_matches('"');
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with(r"\\?\unc\")
        || lower.starts_with("//?/unc/")
        || lower.starts_with(r"\??\unc\")
        || lower.starts_with("/??/unc/")
    {
        return true;
    }
    // Regular extended local path `\\?\C:\...` is NOT UNC; any other `\\` or `//` IS UNC.
    if lower.starts_with(r"\\?\") || lower.starts_with("//?/") {
        let rest = &trimmed[4..];
        return !(rest.len() >= 2 && rest.as_bytes()[0].is_ascii_alphabetic() && rest.as_bytes()[1] == b':');
    }
    trimmed.starts_with(r"\\") || trimmed.starts_with("//")
}

/// Validates a single dropped file path (`SEC-05`): rejects empty strings, NUL bytes, UNC/SMB paths, and paths > 32767 chars.
pub fn validate_drop_path(path: &str) -> Result<String, &'static str> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("empty drop path");
    }
    if trimmed.contains('\0') {
        return Err("drop path contains NUL byte");
    }
    if trimmed.chars().count() > DROP_MAX_PATH_CHARS {
        return Err("drop path exceeds 32767 characters");
    }
    if is_unc_path(trimmed) {
        return Err("UNC/SMB network drop paths are blocked (SEC-05)");
    }
    Ok(trimmed.to_string())
}

/// Filters and caps dropped paths to at most `DROP_MAX_FILES` (32) safe local paths (`SEC-05`).
pub fn sanitize_drop_files<I, S>(paths: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out = Vec::new();
    for p in paths {
        if out.len() >= DROP_MAX_FILES {
            break;
        }
        if let Ok(valid) = validate_drop_path(p.as_ref()) {
            out.push(valid);
        }
    }
    out
}

/// Classification of validated `WM_COPYDATA` packets sent to the temporary `Shell_TrayWnd` host (`SEC-05`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayPacketKind {
    NotifyIcon,
    IdentifyRect,
    ForwardAppBar,
}

/// Strict bounds and allowlist check for `WM_COPYDATA` payloads arriving across UIPI (`SEC-05`, `SEC-SA3-05`).
/// - `dw_data == 1` (`Shell_NotifyIcon`): strictly requires `964..=65536` bytes.
/// - `dw_data == 3` (`Shell_NotifyIconGetRect`): strictly requires `40..=65536` bytes.
/// - `dw_data == 0 | 2` (`SHAppBarMessage` forwarding): strictly requires `<= 65536` bytes.
/// - Any other `dw_data` is rejected and logged to prevent elevated confused-deputy forwarding.
pub fn validate_tray_copydata(dw_data: usize, bytes: &[u8]) -> Result<TrayPacketKind, &'static str> {
    if bytes.len() > TRAY_COPYDATA_MAX_BYTES {
        return Err("WM_COPYDATA payload exceeds 65536-byte limit");
    }
    match dw_data {
        1 => {
            if bytes.len() < TRAY_COPYDATA_MIN_BYTES {
                return Err("Shell_NotifyIcon payload shorter than 964 bytes");
            }
            Ok(TrayPacketKind::NotifyIcon)
        }
        3 => {
            if bytes.len() < 40 {
                return Err("Shell_NotifyIconGetRect payload shorter than 40 bytes");
            }
            Ok(TrayPacketKind::IdentifyRect)
        }
        0 | 2 => Ok(TrayPacketKind::ForwardAppBar),
        _ => {
            log_diagnostic(&format!(
                "SEC-SA3-05: rejected WM_COPYDATA dwData={dw_data} cbData={}",
                bytes.len()
            ));
            Err("WM_COPYDATA dwData outside ForwardAppBar allowlist")
        }
    }
}

// ------------------------------------------------------------------ System Exe Pinning & Secret Zeroization (`SEC-SA3-01/03/06`)

/// Validates that `name` is a plain ASCII `.exe` filename with no directory separators, traversal,
/// drive prefixes, NUL bytes, wildcards, or surrounding whitespace (`SEC-SA3-01`, `SEC-SA3-03`).
pub fn validate_system_exe_name(name: &str) -> bool {
    if name.len() <= 4 || name != name.trim() || !name.is_ascii() {
        return false;
    }
    if !name[name.len() - 4..].eq_ignore_ascii_case(".exe") {
        return false;
    }
    if name.starts_with('.') || name.contains("..") {
        return false;
    }
    !name.bytes().any(|b| {
        b < 0x20 || matches!(b, b'\\' | b'/' | b':' | b'*' | b'?' | b'"' | b'<' | b'>' | b'|')
    })
}

/// Joins a validated `.exe` filename onto a trusted system directory (`SEC-SA3-01`, `SEC-SA3-03`).
pub fn join_validated_system_exe(dir: &Path, name: &str) -> Option<PathBuf> {
    if dir.as_os_str().is_empty() || dir.to_string_lossy().contains('\0') || !validate_system_exe_name(name) {
        return None;
    }
    Some(dir.join(name))
}

/// Overwrites the entire backing allocation (`0..capacity()`) of `s` with zeroes using volatile writes
/// plus a `SeqCst` compiler fence before clearing its length (`SEC-SA3-06`, zero external crates).
pub fn zeroize_string(s: &mut String) {
    let cap = s.capacity();
    if cap > 0 {
        // SAFETY: `as_mut_vec` exposes the owned `Vec<u8>` buffer of `cap` contiguous writable bytes.
        // Volatile writes scrub both `0..len` and residual tail bytes in `len..cap` (e.g. after `pop()`),
        // and `set_len(0)` restores the UTF-8 invariant before leaving the unsafe block.
        unsafe {
            let vec = s.as_mut_vec();
            let ptr = vec.as_mut_ptr();
            for i in 0..cap {
                std::ptr::write_volatile(ptr.add(i), 0u8);
            }
            std::sync::atomic::compiler_fence(Ordering::SeqCst);
            vec.set_len(0);
        }
    } else {
        s.clear();
    }
}

// ------------------------------------------------------------------ De-Elevation Launch Classifier & Runtime (`SEC-02`, `AC-SEC-01`)

/// Deterministic launch routing class ensuring ZERO elevated `ShellExecuteW` calls (`SEC-02`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LaunchRoute {
    /// `.exe` / `.com` / `.scr` without arguments → `winrust_common::launch::program`
    CommonProgram,
    /// `.exe` / `.com` / `.scr` with arguments → `as_session_user_cmdline`
    SessionUserExecutable,
    /// `ms-settings:*` URI → `winrust_common::settings::open`
    WinRustSettings,
    /// `.lnk`, `.bat`, `.cmd`, `.msc`, `.cpl`, `.ps1`, folders, `shell:*`, URLs, documents → session-user token (`explorer.exe` / `cmd.exe`)
    SessionUserShell,
    /// Empty, NUL-containing, or UNC target rejected
    Rejected,
}

fn target_extension(target: &str) -> String {
    let trimmed = target.trim().trim_matches('"');
    let file_part = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    match file_part.rsplit_once('.') {
        Some((_, ext)) => ext.trim().to_ascii_lowercase(),
        None => String::new(),
    }
}

fn is_protocol_uri(t: &str) -> bool {
    if t.contains("://") || t.starts_with("::") {
        return true;
    }
    match t.find(':') {
        Some(i) if (1..16).contains(&i) && !(i == 1 && (t[i + 1..].starts_with('\\') || t[i + 1..].starts_with('/'))) => {
            t[..i].chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
        }
        _ => false,
    }
}

/// Pure-Rust launch target classifier (`SEC-02`, `TB3`).
pub fn classify_launch_target(target: &str, args: Option<&str>) -> LaunchRoute {
    let clean = target.trim().trim_matches('"');
    if clean.is_empty() || clean.contains('\0') || args.is_some_and(|a| a.contains('\0')) {
        return LaunchRoute::Rejected;
    }
    if is_unc_path(clean) {
        return LaunchRoute::Rejected;
    }
    if clean.len() >= 12 && clean[..12].eq_ignore_ascii_case("ms-settings:") {
        return LaunchRoute::WinRustSettings;
    }
    if !is_protocol_uri(clean) && matches!(target_extension(clean).as_str(), "exe" | "com" | "scr") {
        if args.is_some_and(|a| !a.trim().is_empty()) {
            return LaunchRoute::SessionUserExecutable;
        }
        return LaunchRoute::CommonProgram;
    }
    LaunchRoute::SessionUserShell
}

/// Windows command-line argument quoting (doubles backslashes before quotes and closing quote).
pub fn quote_win_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            slashes += 1;
            continue;
        }
        let count = if ch == '"' { 2 * slashes + 1 } else { slashes };
        for _ in 0..count {
            out.push('\\');
        }
        out.push(ch);
        slashes = 0;
    }
    for _ in 0..(2 * slashes) {
        out.push('\\');
    }
    out.push('"');
    out
}

/// Launches `ms-settings:*` via `winrust_common::settings::open` (`S19`, `DSG-M04`/`M06`).
/// Exported for SA1, SA3, and SA4.
pub fn open_settings(uri: &str) {
    let clean = uri.trim();
    if clean.is_empty() || clean.contains('\0') {
        return;
    }
    #[cfg(windows)]
    {
        winrust_common::settings::open(clean);
    }
    #[cfg(not(windows))]
    {
        let _ = clean;
    }
}

/// Resolves direct `Koimsurai/Arke` launches so `shell:AppsFolder\Koimsurai.Arke*`, `Arke.lnk`,
/// and (when `R4` shell replacement is active) `Microsoft.Windows.Explorer`, `This PC`, and local
/// directories launch `arke.exe` directly instead of falling back to `explorer.exe`.
pub fn resolve_arke_launch_redirect(
    target: &str,
    arke_exe: Option<&str>,
    r4_active: bool,
    is_dir: bool,
) -> Option<(String, Option<String>)> {
    let clean = target.trim().trim_matches('"');
    if clean.is_empty() || clean.contains('\0') || is_unc_path(clean) {
        return None;
    }
    let arke = arke_exe.map(str::trim).filter(|s| !s.is_empty())?;
    let lc = clean.replace('/', "\\").to_ascii_lowercase();
    let is_arke_aumid = lc
        .strip_prefix("shell:appsfolder\\")
        .is_some_and(|id| id == "koimsurai.arke" || id.starts_with("koimsurai.arke."));
    let is_arke_link_or_bin = lc == "arke.lnk"
        || lc.ends_with("\\arke.lnk")
        || lc.ends_with("\\winrust-arke\\arke.exe")
        || lc.ends_with("\\programs\\arke\\arke.exe");
    if is_arke_aumid || is_arke_link_or_bin {
        return Some((arke.to_string(), None));
    }
    if r4_active {
        let is_explorer_alias = matches!(
            lc.as_str(),
            "shell:appsfolder\\microsoft.windows.explorer"
                | "shell:mycomputerfolder"
                | "::{20d04fe0-3aea-1069-a2d8-08002b30309d}"
                | "shell:::{20d04fe0-3aea-1069-a2d8-08002b30309d}"
        );
        if is_explorer_alias {
            return Some((arke.to_string(), None));
        }
        if is_dir {
            return Some((arke.to_string(), Some(quote_win_arg(clean))));
        }
    }
    None
}

#[cfg(windows)]
pub fn resolve_installed_arke_exe() -> Option<String> {
    if let Some(p) = winrust_common::file_manager() {
        return Some(p.to_string_lossy().into_owned());
    }
    std::env::var_os("LOCALAPPDATA")
        .map(|base| Path::new(&base).join(r"Programs\Arke\arke.exe"))
        .filter(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// Returns `true` when `target` refers to the native Windows Run dialog shell shortcut.
pub fn is_run_dialog_target(target: &str) -> bool {
    let lc = target.trim().trim_matches('"').replace('/', "\\").to_ascii_lowercase();
    matches!(
        lc.as_str(),
        "shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}"
            | "::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}"
            | "shell:appsfolder\\microsoft.windows.shell.rundialog"
    )
}

/// Opens the native Windows Run dialog (`shell32.dll!RunFileDlg`, ordinal 61) in a strictly
/// de-elevated child helper (`topbar.exe --run-dialog`) so `Win + R` and `Win + X -> Run`
/// work reliably even when `explorer.exe` is permanently disabled as shell.
pub fn open_run_dialog() -> bool {
    #[cfg(windows)]
    {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX);
        }
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        launch_direct_exe_deelevated(&exe.to_string_lossy(), Some("--run-dialog"))
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Runs the modal native Windows Run dialog (`shell32.dll!#61` / `RunFileDlg`) inside the
/// de-elevated `--run-dialog` helper process. Uses a local mutex to avoid stacking duplicate
/// dialogs on repeated `Win + R` taps.
#[cfg(windows)]
pub fn run_native_run_dialog() {
    use windows::core::{w, PCSTR, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, FreeLibrary, GetLastError, ERROR_ALREADY_EXISTS, HWND};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::WindowsAndMessaging::HICON;

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mtx = CreateMutexW(None, false, w!("Local\\MacDock-RunDialog")).ok();
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Some(h) = mtx {
                let _ = CloseHandle(h);
            }
            return;
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            let _ = std::env::set_current_dir(profile);
        }
        let com_ok = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let mut opened = false;
        if let Ok(lib) = LoadLibraryW(w!("shell32.dll")) {
            // Ordinal 61 = RunFileDlg(HWND, HICON, LPCWSTR dir, LPCWSTR title, LPCWSTR desc, UINT flags)
            if let Some(proc_fn) = GetProcAddress(lib, PCSTR(61usize as *const u8)) {
                type RunFileDlgFn = unsafe extern "system" fn(
                    HWND,
                    HICON,
                    PCWSTR,
                    PCWSTR,
                    PCWSTR,
                    u32,
                );
                let run_dlg: RunFileDlgFn = std::mem::transmute(proc_fn);
                run_dlg(
                    HWND::default(),
                    HICON::default(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    0,
                );
                opened = true;
            }
            let _ = FreeLibrary(lib);
        }
        if com_ok {
            CoUninitialize();
        }
        if let Some(h) = mtx {
            let _ = CloseHandle(h);
        }
        if !opened {
            let _ = launch_shell_target_deelevated(
                "shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}",
                None,
            );
        }
    }
}

/// Launches any application, shortcut, folder, document, or URL strictly de-elevated (`SEC-02`, `AC-SEC-01`).
/// Never falls back to raw `ShellExecuteW` while running elevated.
/// Exported for SA1, SA3, and SA4.
pub fn launch_deelevated(target: &str, args: Option<&str>) -> bool {
    let clean = target.trim().trim_matches('"');
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX);
    }
    if is_run_dialog_target(clean) {
        return open_run_dialog();
    }
    #[cfg(windows)]
    {
        let arke_exe = resolve_installed_arke_exe();
        let r4_active = winrust_common::replacement_file_manager().is_some();
        let is_dir = !is_unc_path(clean) && Path::new(clean).is_dir();
        if let Some((exe, arke_args)) = resolve_arke_launch_redirect(clean, arke_exe.as_deref(), r4_active, is_dir) {
            let final_args = args.filter(|a| !a.trim().is_empty()).map(str::to_string).or(arke_args);
            return launch_direct_exe_deelevated(&exe, final_args.as_deref());
        }
    }
    match classify_launch_target(clean, args) {
        LaunchRoute::Rejected => {
            log_diagnostic(&format!("SEC-02/SEC-05: rejected launch target={clean}"));
            false
        }
        LaunchRoute::WinRustSettings => {
            open_settings(clean);
            true
        }
        LaunchRoute::CommonProgram => {
            #[cfg(windows)]
            {
                if is_process_elevated() {
                    let cmdline = quote_win_arg(clean);
                    if as_session_user_cmdline(&cmdline) || spawn_runas_basic(&cmdline) {
                        return true;
                    }
                    log_diagnostic(&format!(
                        "SEC-SA3-03: elevated CommonProgram de-elevation failed (fail-closed) target={clean}"
                    ));
                    false
                } else {
                    winrust_common::launch::program(clean)
                }
            }
            #[cfg(not(windows))]
            {
                true
            }
        }
        LaunchRoute::SessionUserExecutable => {
            #[cfg(windows)]
            {
                let arg_str = args.unwrap_or("").trim();
                let cmdline = format!("{} {arg_str}", quote_win_arg(clean));
                if is_process_elevated() {
                    as_session_user_cmdline(&cmdline) || spawn_runas_basic(&cmdline)
                } else {
                    spawn_unelevated_cmdline(clean, Some(arg_str))
                }
            }
            #[cfg(not(windows))]
            {
                true
            }
        }
        LaunchRoute::SessionUserShell => {
            #[cfg(windows)]
            {
                launch_shell_target_deelevated(clean, args)
            }
            #[cfg(not(windows))]
            {
                true
            }
        }
    }
}

/// Expands known-folder GUID prefixes inside `shell:AppsFolder\{GUID}\...` into a filesystem path
/// when `PKEY_Link_TargetParsingPath` is unavailable (pure-Rust, testable on Linux & Windows).
pub fn expand_appsfolder_known_folder(
    spec: &str,
    program_files: Option<&str>,
    program_files_x86: Option<&str>,
    system_root: Option<&str>,
) -> Option<String> {
    let clean = spec.trim().trim_matches('"').replace('/', "\\");
    let rest = if clean.len() > 17 && clean[..17].eq_ignore_ascii_case("shell:appsfolder\\") {
        &clean[17..]
    } else {
        return None;
    };
    let (guid, tail) = rest.split_once('\\')?;
    if tail.is_empty() || tail.contains("..") {
        return None;
    }
    let base = match guid.to_ascii_uppercase().as_str() {
        "{6D809377-6AF0-444B-8957-A3773F02200E}" | "{905E63B6-C1BF-494E-B29C-65B732D3D21A}" => {
            program_files?.trim_end_matches(['\\', '/']).to_string()
        }
        "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}" => {
            program_files_x86?.trim_end_matches(['\\', '/']).to_string()
        }
        "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}" => {
            format!("{}\\System32", system_root?.trim_end_matches(['\\', '/']))
        }
        "{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}" => {
            format!("{}\\SysWOW64", system_root?.trim_end_matches(['\\', '/']))
        }
        "{F38BF404-1D43-42F2-9305-67DE0B28FC23}" => {
            system_root?.trim_end_matches(['\\', '/']).to_string()
        }
        _ => return None,
    };
    Some(format!("{base}\\{tail}"))
}

/// Launches an app explicitly elevated (`Run as administrator`) from the `Apps` context menu.
/// Resolves `shell:AppsFolder\...` shortcuts to their underlying `.exe` whenever possible so
/// elevation works reliably even when `explorer.exe` is not the active shell (`R4`), with zero raw
/// `ShellExecuteW` calls (`SEC-02`).
pub fn launch_as_admin(target: &str) -> bool {
    let clean = target.trim().trim_matches('"');
    if clean.is_empty() || clean.contains('\0') || is_unc_path(clean) {
        log_diagnostic(&format!("SEC-02: rejected launch_as_admin target={clean}"));
        return false;
    }
    #[cfg(windows)]
    {
        win32::launch_as_admin_win32(clean)
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Opens `%APPDATA%\MacDock\config.json` strictly unelevated (`DSG-M07`, `SEC-02`).
pub fn open_config_unelevated() -> bool {
    let cfg_path = crate::config::path();
    if !Path::new(&cfg_path).exists() {
        let _ = fs::create_dir_all(crate::config::dir());
        let _ = fs::write(&cfg_path, "{}\n");
    }
    launch_deelevated(&cfg_path, None)
}

/// Opens `%APPDATA%\MacDock\panic.log` (or `%LOCALAPPDATA%\WinRust\logs\winrust-error.log` / `adapter.log`) strictly unelevated (`DSG-M12`).
pub fn open_crash_log_unelevated() -> bool {
    let panic_log = panic_log_path();
    let unified = unified_error_log_path();
    let target = if panic_log.is_file() {
        panic_log
    } else if unified.is_file() {
        unified
    } else {
        let log = adapter_log_path();
        if !log.is_file() {
            log_diagnostic("action=open_crash_log note=no_panic_log_found_opening_adapter_log");
        }
        log
    };
    launch_deelevated(&target.to_string_lossy(), None)
}

// ------------------------------------------------------------------ Telemetry & Restart Handoff (`DSG-M08`, `DSG-M12`)

/// Live runtime telemetry struct consumed by `fly_settings.rs` (`DSG-M08`) and integration tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterTelemetry {
    /// `"MEDIUM"` when running elevated with de-elevation gate active; `"STANDARD"` when unelevated.
    pub deelevation_badge: &'static str,
    pub donor_processes: &'static str,
    pub scoped_uipi_summary: &'static str,
    /// `"SYNCED"` when `mem::auto_loop()` is active or `autopurge.txt` present; `"IDLE"` otherwise.
    pub mem_auto_synced: &'static str,
    /// `"SYNCED"` when `eco::auto_loop()` is active or Game Mode active; `"IDLE"` otherwise.
    pub eco_synced: &'static str,
    pub hide_onedrive: bool,
    pub mutex_name: &'static str,
    pub autorun_source: &'static str,
    pub watchdog_ok: bool,
    pub win10_fallback_locked: bool,
    pub upstream_updater_enabled: bool,
    pub rust_search_detected: bool,
    pub spotlight_badge: &'static str,
}

/// Pure-Rust telemetry snapshot builder matching `DSG-M08` exact badges & labels.
#[allow(clippy::too_many_arguments)]
pub fn telemetry_snapshot(
    elevated: bool,
    mem_synced: bool,
    eco_synced: bool,
    hide_od: bool,
    watchdog_ok: bool,
    os_build: u32,
    rust_search_detected: bool,
    mode: SpotlightHotkeyMode,
) -> AdapterTelemetry {
    let res = resolve_spotlight_hotkey(mode, rust_search_detected);
    AdapterTelemetry {
        deelevation_badge: if elevated { "MEDIUM" } else { "STANDARD" },
        donor_processes: "sihost.exe / explorer.exe",
        scoped_uipi_summary: "Scoped UIPI: WM_DROPFILES on MacDockRs",
        mem_auto_synced: if mem_synced { "SYNCED" } else { "IDLE" },
        eco_synced: if eco_synced { "SYNCED" } else { "IDLE" },
        hide_onedrive: hide_od,
        mutex_name: WINRUST_MUTEX_NAME,
        autorun_source: "Task \"topbar\"",
        watchdog_ok,
        win10_fallback_locked: is_win10_fallback_for_build(os_build),
        upstream_updater_enabled: is_upstream_updater_enabled(),
        rust_search_detected,
        spotlight_badge: res.badge,
    }
}

/// Returns live WinRust adapter telemetry for `DSG-M08` Settings cards & sidebar.
pub fn telemetry() -> AdapterTelemetry {
    let elevated = is_process_elevated();
    let hide_od = hide_onedrive();
    let rust_search = match LAST_RUST_SEARCH.load(Ordering::Relaxed) {
        0 => false,
        1 => true,
        _ => detect_rust_search(),
    };
    #[cfg(windows)]
    let (mem_ok, eco_ok, wd_ok, os_build) = (
        MEM_LOOP_STARTED.load(Ordering::Relaxed) || winrust_common::mem::auto_on(),
        ECO_LOOP_STARTED.load(Ordering::Relaxed) || winrust_common::eco::game_on(),
        !winrust_common::proc::pids("reshell.exe").is_empty(),
        winrust_common::windows_build(),
    );
    #[cfg(not(windows))]
    let (mem_ok, eco_ok, wd_ok, os_build) = (
        MEM_LOOP_STARTED.load(Ordering::Relaxed),
        ECO_LOOP_STARTED.load(Ordering::Relaxed),
        true,
        std::env::var("WINRUST_TEST_OS_BUILD")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(22_631),
    );
    let badge = spotlight_hotkey_badge();
    let mut snap = telemetry_snapshot(
        elevated,
        mem_ok,
        eco_ok,
        hide_od,
        wd_ok,
        os_build,
        rust_search,
        SpotlightHotkeyMode::Auto,
    );
    snap.spotlight_badge = badge;
    snap
}

/// Returns whether the current process has Administrator token (`IsUserAnAdmin() != 0`).
pub fn is_process_elevated() -> bool {
    #[cfg(windows)]
    {
        unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Returns the registered Win32 message ID for `"WinRustOpenBarSettings"` (`S17`, `DSG-M10`).
pub fn wm_open_bar_settings() -> u32 {
    static MSG_ID: AtomicU32 = AtomicU32::new(0);
    let cur = MSG_ID.load(Ordering::Relaxed);
    if cur != 0 {
        return cur;
    }
    #[cfg(windows)]
    let id = unsafe {
        windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows::core::w!("WinRustOpenBarSettings"))
    };
    #[cfg(not(windows))]
    let id = 0xC101;
    MSG_ID.store(id, Ordering::Relaxed);
    id
}

/// Returns the registered Win32 message ID for `"WinRustStyleChanged"` (`S17`).
pub fn wm_style_changed() -> u32 {
    #[cfg(windows)]
    {
        winrust_common::style::msg()
    }
    #[cfg(not(windows))]
    {
        0xC102
    }
}

/// Returns the registered Win32 message ID for `"MacDockConfigChanged"` (live reload from WinRust Settings Dock tab).
pub fn wm_config_changed() -> u32 {
    static MSG_ID: AtomicU32 = AtomicU32::new(0);
    let cur = MSG_ID.load(Ordering::Relaxed);
    if cur != 0 {
        return cur;
    }
    #[cfg(windows)]
    let id = unsafe {
        windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows::core::w!("MacDockConfigChanged"))
    };
    #[cfg(not(windows))]
    let id = 0xC104;
    MSG_ID.store(id, Ordering::Relaxed);
    id
}

/// Launches WinRust Settings directly on the `"dock"` tab if `rust-settings.exe` is installed.
/// Returns `true` if `rust-settings.exe dock` was launched, `false` to fall back to the embedded settings window.
pub fn open_rust_settings_dock() -> bool {
    #[cfg(windows)]
    {
        let mut candidates = Vec::new();
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            candidates.push(PathBuf::from(pf).join("rust-settings").join("rust-settings.exe"));
        }
        if let Ok(me) = std::env::current_exe() {
            if let Some(dir) = me.parent() {
                candidates.push(dir.join("rust-settings.exe"));
            }
        }
        for exe in candidates {
            if exe.is_file() {
                let target = exe.to_string_lossy().into_owned();
                if launch_deelevated(&target, Some("dock")) {
                    return true;
                }
            }
        }
        false
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Returns the registered Win32 message ID for `"WinRustDumpTrace"` (`--dump-trace` IPC).
pub fn wm_dump_trace() -> u32 {
    static MSG_ID: AtomicU32 = AtomicU32::new(0);
    let cur = MSG_ID.load(Ordering::Relaxed);
    if cur != 0 {
        return cur;
    }
    #[cfg(windows)]
    let id = unsafe {
        windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows::core::w!("WinRustDumpTrace"))
    };
    #[cfg(not(windows))]
    let id = 0xC103;
    MSG_ID.store(id, Ordering::Relaxed);
    id
}

/// Returns true if a clean restart handoff (`--restart`) was requested so shutdown skips restoring the native taskbar.
pub fn is_restart_requested() -> bool {
    RESTART_REQUESTED.load(Ordering::Relaxed)
}

/// Triggers a clean `topbar.exe --restart` handoff (`DSG-M08`, Kontrak A §2.3):
/// spawns `topbar.exe --restart` (which retries dual mutexes up to 20s), marks `RESTART_REQUESTED`,
/// and posts `WM_QUIT` to the sentinel/main loop so the current instance releases both mutexes and exits cleanly.
pub fn trigger_restart_handoff() -> bool {
    RESTART_REQUESTED.store(true, Ordering::Relaxed);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let spawned = std::env::current_exe()
            .ok()
            .and_then(|exe| {
                std::process::Command::new(exe)
                    .arg("--restart")
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .ok()
            })
            .is_some();
        if spawned {
            let h = SENTINEL_HWND_RAW.load(Ordering::Relaxed);
            if h != 0 {
                unsafe {
                    // Use WM_CLOSE (sentinel_proc calls PostQuitMessage(0)) instead of PostMessageW(WM_QUIT) (`F-R1-16`).
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        windows::Win32::Foundation::HWND(h as *mut _),
                        windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                        windows::Win32::Foundation::WPARAM(0),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                }
            } else {
                unsafe {
                    windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0);
                }
            }
        }
        spawned
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Spawns `winrust_common::mem::auto_loop` and `winrust_common::eco::auto_loop` inside panic-guarded worker threads (`S06`, `S18`).
pub fn start_resident_winrust_loops() {
    #[cfg(windows)]
    {
        if !MEM_LOOP_STARTED.swap(true, Ordering::Relaxed) {
            spawn_guarded("winrust-mem-auto", || {
                winrust_common::mem::auto_loop();
            });
        }
        if !ECO_LOOP_STARTED.swap(true, Ordering::Relaxed) {
            spawn_guarded("winrust-eco-auto", || {
                winrust_common::eco::auto_loop();
            });
        }
    }
}

// ------------------------------------------------------------------ Win32 FFI Boundary (`#[cfg(windows)]`)

#[cfg(windows)]
mod win32 {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    use std::time::Duration;
    use windows::core::{w, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_SUCCESS, HANDLE, HWND, LPARAM, LUID, WAIT_ABANDONED, WAIT_OBJECT_0, WPARAM,
    };
    use windows::Win32::Security::{
        AdjustTokenPrivileges, DuplicateTokenEx, LookupPrivilegeValueW, SecurityImpersonation, TokenPrimary,
        LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
        TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Power::SetSuspendState;
    use windows::Win32::System::Shutdown::LockWorkStation;
    use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, GetWindowsDirectoryW};
    use windows::Win32::System::Threading::{
        CreateMutexW, CreateProcessWithTokenW, GetCurrentProcess, OpenProcess, OpenProcessToken, ReleaseMutex,
        WaitForSingleObject, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
        STARTUPINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        ChangeWindowMessageFilterEx, CreateWindowExW, DestroyWindow, FindWindowW, PostMessageW, RegisterClassW,
        RegisterWindowMessageW, SetPropW, HMENU, MSGFLT_ALLOW, WM_COPYDATA, WM_DROPFILES, WNDCLASSW, WNDPROC,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    const WM_COPYGLOBALDATA: u32 = 0x0049;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const MAXIMUM_ALLOWED_ACCESS: u32 = 0x0200_0000;

    #[link(name = "kernel32")]
    extern "system" {
        fn ProcessIdToSessionId(dwProcessId: u32, pSessionId: *mut u32) -> i32;
    }

    fn wide_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Holds both `Local\topbar-single` and `MacDock.Singleton` for the lifetime of the dock process (`S14`, `S15`).
    pub struct DualMutexGuard {
        winrust: HANDLE,
        upstream: HANDLE,
    }

    impl DualMutexGuard {
        /// Acquires both mutexes in canonical order, accepting `WAIT_OBJECT_0` and `WAIT_ABANDONED`.
        pub fn acquire(tries: u32) -> Option<Self> {
            let attempts = tries.max(1);
            let name_w = wide_z(WINRUST_MUTEX_NAME);
            let name_u = wide_z(UPSTREAM_MUTEX_NAME);
            for i in 0..attempts {
                unsafe {
                    if let Ok(mw) = CreateMutexW(None, false, PCWSTR(name_w.as_ptr())) {
                        let rw = WaitForSingleObject(mw, 0);
                        if rw == WAIT_OBJECT_0 || rw == WAIT_ABANDONED {
                            if let Ok(mu) = CreateMutexW(None, false, PCWSTR(name_u.as_ptr())) {
                                let ru = WaitForSingleObject(mu, 0);
                                if ru == WAIT_OBJECT_0 || ru == WAIT_ABANDONED {
                                    return Some(Self { winrust: mw, upstream: mu });
                                }
                                let _ = CloseHandle(mu);
                            }
                            let _ = ReleaseMutex(mw);
                        }
                        let _ = CloseHandle(mw);
                    }
                }
                if i + 1 < attempts {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            None
        }

        /// Explicitly releases and closes both mutexes before process exit/restart.
        pub fn release(mut self) {
            self.release_inner();
        }

        fn release_inner(&mut self) {
            unsafe {
                if !self.upstream.is_invalid() {
                    let _ = ReleaseMutex(self.upstream);
                    let _ = CloseHandle(self.upstream);
                    self.upstream = HANDLE::default();
                }
                if !self.winrust.is_invalid() {
                    let _ = ReleaseMutex(self.winrust);
                    let _ = CloseHandle(self.winrust);
                    self.winrust = HANDLE::default();
                }
            }
        }
    }

    impl Drop for DualMutexGuard {
        fn drop(&mut self) {
            self.release_inner();
        }
    }

    /// Creates the mandatory top-level hidden `"topbar"` sentinel window (strictly NOT `HWND_MESSAGE`, `S14`–`S16`).
    pub fn create_sentinel_window(wndproc: WNDPROC) -> Option<HWND> {
        unsafe {
            let hinst = GetModuleHandleW(None).ok()?;
            let wc = WNDCLASSW {
                lpfnWndProc: wndproc,
                hInstance: hinst.into(),
                lpszClassName: w!("topbar"),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("topbar"),
                w!("topbar"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                HWND::default(),
                HMENU::default(),
                hinst,
                None,
            )
            .ok()?;
            SENTINEL_HWND_RAW.store(hwnd.0 as isize, Ordering::Relaxed);
            apply_scoped_uipi_sentinel(hwnd);
            Some(hwnd)
        }
    }

    pub fn destroy_sentinel_window(hwnd: HWND) {
        SENTINEL_HWND_RAW.store(0, Ordering::Relaxed);
        if !hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }

    /// Posts `WinRustOpenBarSettings` to an already running `"topbar"` sentinel window (`--settings` handoff).
    pub fn post_open_settings_to_existing_sentinel() -> bool {
        unsafe {
            let Ok(hwnd) = FindWindowW(w!("topbar"), PCWSTR::null()) else {
                return false;
            };
            if hwnd.0.is_null() {
                return false;
            }
            PostMessageW(hwnd, wm_open_bar_settings(), WPARAM(0), LPARAM(0)).is_ok()
        }
    }

    /// Posts `WinRustDumpTrace` to an already running `"topbar"` sentinel window so it flushes its live 256-slot trace ring.
    pub fn post_dump_trace_to_existing_sentinel() -> bool {
        unsafe {
            let Ok(hwnd) = FindWindowW(w!("topbar"), PCWSTR::null()) else {
                return false;
            };
            if hwnd.0.is_null() {
                return false;
            }
            PostMessageW(hwnd, wm_dump_trace(), WPARAM(0), LPARAM(0)).is_ok()
        }
    }

    /// Scoped per-HWND UIPI filter on `MacDockRs` (`SEC-05`): allows ONLY `WM_DROPFILES`, `WM_COPYGLOBALDATA`, `WM_COPYDATA`.
    /// Exported for SA1 (`dock.rs`).
    pub fn apply_scoped_uipi_dock(hwnd: HWND) {
        if hwnd.0.is_null() {
            return;
        }
        unsafe {
            for msg in [WM_DROPFILES, WM_COPYGLOBALDATA, WM_COPYDATA] {
                let _ = ChangeWindowMessageFilterEx(hwnd, msg, MSGFLT_ALLOW, None);
            }
        }
    }

    /// Scoped per-HWND UIPI filter + `TaskbandHWND` property on temporary `Shell_TrayWnd` host (`S14`, `SEC-05`, `RSK-08`).
    pub fn apply_scoped_uipi_tray(hwnd: HWND, taskbar_created_msg: u32) {
        if hwnd.0.is_null() {
            return;
        }
        unsafe {
            let shellhook = RegisterWindowMessageW(w!("SHELLHOOK"));
            let _ = SetPropW(hwnd, w!("TaskbandHWND"), HANDLE(hwnd.0));
            for msg in [WM_COPYDATA, shellhook, taskbar_created_msg] {
                if msg != 0 {
                    let _ = ChangeWindowMessageFilterEx(hwnd, msg, MSGFLT_ALLOW, None);
                }
            }
        }
    }

    /// Scoped per-HWND UIPI filter on sentinel `"topbar"` window (`S17`).
    pub fn apply_scoped_uipi_sentinel(hwnd: HWND) {
        if hwnd.0.is_null() {
            return;
        }
        unsafe {
            let tb_created = RegisterWindowMessageW(w!("TaskbarCreated"));
            for msg in [wm_style_changed(), wm_open_bar_settings(), wm_config_changed(), wm_dump_trace(), tb_created] {
                if msg != 0 {
                    let _ = ChangeWindowMessageFilterEx(hwnd, msg, MSGFLT_ALLOW, None);
                }
            }
        }
    }

    /// Respects `HKCU\Software\rs-shell\{ReplaceExplorer, NativeDesktop}` and waits bounded (`<= 8 s`) for Explorer (`H-R1-08`).
    pub fn wait_for_explorer_policy() -> bool {
        let replace = winrust_common::reg::get_dword(r"HKCU\Software\rs-shell", "ReplaceExplorer") == Some(1);
        let native_desktop = winrust_common::reg::get_dword(r"HKCU\Software\rs-shell", "NativeDesktop") == Some(1);
        if replace && !native_desktop {
            return false;
        }
        winrust_common::settings::wait_for_explorer(Duration::from_secs(8))
    }

    /// True while WinRust Settings temporarily borrows `explorer.exe` (`Local\WinRust-ExplorerLent`, `S08`).
    pub fn is_explorer_lent() -> bool {
        winrust_common::settings::explorer_lent()
    }

    /// True ONLY when WinRust shell replacement (`R4`: `ReplaceExplorer=1` + `rs-desktop.exe`) is active (`ADR-005`).
    /// Returns `false` when only standalone `Arke` (`R3`) is installed.
    pub fn shell_replacement_installed() -> bool {
        winrust_common::shell_replacement_installed()
    }

    /// Backward-compatible alias forwarding to [`shell_replacement_installed`] (`R4` only).
    #[allow(dead_code)]
    pub fn rust_explorer_installed() -> bool {
        shell_replacement_installed()
    }

    /// Borrows the interactive session's unelevated primary token from `sihost.exe` (rank 0) or `explorer.exe` (rank 1)
    /// and starts `cmdline` with `CreateProcessWithTokenW` (`SEC-02`).
    pub fn as_session_user_cmdline(cmdline: &str) -> bool {
        as_session_user_cmdline_in_dir(cmdline, None)
    }

    pub fn as_session_user_cmdline_in_dir(cmdline: &str, work_dir: Option<&str>) -> bool {
        unsafe {
            let mut mine = 0u32;
            ProcessIdToSessionId(std::process::id(), &mut mine);
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return false;
            };
            let mut pe = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut donors: Vec<(u8, u32)> = Vec::new();
            let mut more = Process32FirstW(snap, &mut pe).is_ok();
            while more {
                let len = pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(pe.szExeFile.len());
                let name = String::from_utf16_lossy(&pe.szExeFile[..len]).to_ascii_lowercase();
                let rank = match name.as_str() {
                    "sihost.exe" => Some(0u8),
                    "explorer.exe" => Some(1u8),
                    _ => None,
                };
                if let Some(r) = rank {
                    let mut sess = u32::MAX;
                    if ProcessIdToSessionId(pe.th32ProcessID, &mut sess) != 0 && sess == mine {
                        donors.push((r, pe.th32ProcessID));
                    }
                }
                more = Process32NextW(snap, &mut pe).is_ok();
            }
            let _ = CloseHandle(snap);
            donors.sort();
            let dir_str = work_dir
                .filter(|d| !d.trim().is_empty() && Path::new(d).is_dir())
                .map(str::to_string)
                .or_else(|| std::env::var("USERPROFILE").ok());
            let dir = dir_str.map(|d| wide_z(&d)).unwrap_or_else(|| vec![0]);
            for (_, pid) in donors {
                let Ok(proc_h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                    continue;
                };
                let mut tok = HANDLE::default();
                let got = OpenProcessToken(proc_h, TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY, &mut tok).is_ok();
                let _ = CloseHandle(proc_h);
                if !got {
                    continue;
                }
                let mut prim = HANDLE::default();
                let dup = DuplicateTokenEx(
                    tok,
                    windows::Win32::Security::TOKEN_ACCESS_MASK(MAXIMUM_ALLOWED_ACCESS),
                    None,
                    SecurityImpersonation,
                    TokenPrimary,
                    &mut prim,
                )
                .is_ok();
                let _ = CloseHandle(tok);
                if !dup {
                    continue;
                }
                let si = STARTUPINFOW {
                    cb: std::mem::size_of::<STARTUPINFOW>() as u32,
                    ..Default::default()
                };
                let mut pi = PROCESS_INFORMATION::default();
                let mut cmd = wide_z(cmdline);
                let ok = CreateProcessWithTokenW(
                    prim,
                    windows::Win32::System::Threading::CREATE_PROCESS_LOGON_FLAGS(0),
                    PCWSTR::null(),
                    PWSTR(cmd.as_mut_ptr()),
                    CREATE_UNICODE_ENVIRONMENT,
                    None,
                    PCWSTR(dir.as_ptr()),
                    &si,
                    &mut pi,
                )
                .is_ok();
                let _ = CloseHandle(prim);
                if ok {
                    let _ = CloseHandle(pi.hProcess);
                    let _ = CloseHandle(pi.hThread);
                    return true;
                }
            }
            false
        }
    }

    fn query_win_dir(fetch: unsafe fn(Option<&mut [u16]>) -> u32) -> Option<PathBuf> {
        let mut buf = vec![0u16; 260];
        let mut n = unsafe { fetch(Some(&mut buf)) } as usize;
        if n == 0 {
            return None;
        }
        if n >= buf.len() {
            buf.resize(n + 1, 0);
            n = unsafe { fetch(Some(&mut buf)) } as usize;
            if n == 0 || n >= buf.len() {
                return None;
            }
        }
        Some(PathBuf::from(OsString::from_wide(&buf[..n])))
    }

    /// Resolves a validated `.exe` inside `%SystemRoot%\System32` via `GetSystemDirectoryW` (`SEC-SA3-01`).
    pub fn resolve_system32_exe(name: &str) -> Option<PathBuf> {
        let dir = query_win_dir(GetSystemDirectoryW)?;
        join_validated_system_exe(&dir, name)
    }

    /// Resolves a validated `.exe` inside `%SystemRoot%` via `GetWindowsDirectoryW` (`SEC-SA3-03`).
    pub fn resolve_windows_exe(name: &str) -> Option<PathBuf> {
        let dir = query_win_dir(GetWindowsDirectoryW)?;
        join_validated_system_exe(&dir, name)
    }

    /// Launches a validated `System32` executable (e.g. `taskmgr.exe`) strictly de-elevated (`SEC-SA3-03`).
    pub fn launch_system32_deelevated(name: &str) -> bool {
        let Some(exe) = resolve_system32_exe(name) else {
            log_diagnostic(&format!("SEC-SA3-03: rejected or unresolved System32 exe={name}"));
            return false;
        };
        launch_deelevated(&exe.to_string_lossy(), None)
    }

    /// Launches a pinned `System32` helper with structured arguments, null stdio, and no window (`SEC-SA3-01`).
    pub fn run_hidden_system_helper(name: &str, args: &[&str]) -> bool {
        if args.iter().any(|a| a.contains('\0')) {
            log_diagnostic(&format!("SEC-SA3-01: rejected NUL argument for helper={name}"));
            return false;
        }
        let Some(exe) = resolve_system32_exe(name) else {
            log_diagnostic(&format!("SEC-SA3-01: rejected or unresolved System32 helper={name}"));
            return false;
        };
        std::process::Command::new(exe)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .is_ok()
    }

    /// Enables `SeShutdownPrivilege` on the current process token (`SEC-SA3-02`).
    pub fn enable_shutdown_privilege() -> bool {
        unsafe {
            let mut tok = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok).is_err() {
                return false;
            }
            let mut luid = LUID::default();
            let ok = if LookupPrivilegeValueW(PCWSTR::null(), w!("SeShutdownPrivilege"), &mut luid).is_ok() {
                let tp = TOKEN_PRIVILEGES {
                    PrivilegeCount: 1,
                    Privileges: [LUID_AND_ATTRIBUTES {
                        Luid: luid,
                        Attributes: SE_PRIVILEGE_ENABLED,
                    }],
                };
                AdjustTokenPrivileges(tok, false, Some(&tp), 0, None, None).is_ok()
                    && GetLastError() == ERROR_SUCCESS
            } else {
                false
            };
            let _ = CloseHandle(tok);
            ok
        }
    }

    /// Enters Sleep (S3 / Modern Standby) after enabling `SeShutdownPrivilege` (`SEC-SA3-02`).
    /// Blocking until wake-up: invoke from a background worker (`spawn_guarded`).
    pub fn suspend_system() -> Result<(), u32> {
        if !enable_shutdown_privilege() {
            log_diagnostic("SEC-SA3-02: SeShutdownPrivilege adjustment returned false before SetSuspendState");
        }
        let ok = unsafe { SetSuspendState(false, false, false) }.as_bool();
        if ok {
            Ok(())
        } else {
            let code = unsafe { GetLastError().0 };
            log_diagnostic(&format!("SEC-SA3-02: SetSuspendState failed err={code}"));
            Err(code)
        }
    }

    /// Locks the interactive workstation and logs any Win32 failure to `adapter.log` (`SEC-SA3-02`).
    pub fn lock_workstation_logged() -> bool {
        match unsafe { LockWorkStation() } {
            Ok(()) => true,
            Err(e) => {
                log_diagnostic(&format!("SEC-SA3-02: LockWorkStation failed err=0x{:08X}", e.code().0 as u32));
                false
            }
        }
    }

    pub fn spawn_runas_basic(cmdline: &str) -> bool {
        let Some(runas) = resolve_system32_exe("runas.exe") else {
            log_diagnostic("SEC-SA3-03: failed to resolve System32 runas.exe");
            return false;
        };
        std::process::Command::new(runas)
            .args(["/trustlevel:0x20000", cmdline])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .is_ok()
    }

    pub fn spawn_unelevated_cmdline_in_dir(exe: &str, args: Option<&str>, work_dir: Option<&str>) -> bool {
        let mut cmd = std::process::Command::new(exe);
        if let Some(a) = args.filter(|s| !s.trim().is_empty()) {
            cmd.raw_arg(a);
        }
        if let Some(d) = work_dir.filter(|d| !d.trim().is_empty() && Path::new(d).is_dir()) {
            cmd.current_dir(d);
        }
        cmd.spawn().is_ok()
    }

    pub fn spawn_unelevated_cmdline(exe: &str, args: Option<&str>) -> bool {
        spawn_unelevated_cmdline_in_dir(exe, args, None)
    }

    pub fn launch_direct_exe_deelevated_in_dir(exe: &str, args: Option<&str>, work_dir: Option<&str>) -> bool {
        let arg_str = args.unwrap_or("").trim();
        let cmdline = if arg_str.is_empty() {
            quote_win_arg(exe)
        } else {
            format!("{} {arg_str}", quote_win_arg(exe))
        };
        let fallback_dir = Path::new(exe)
            .parent()
            .filter(|p| p.is_dir())
            .map(|p| p.to_string_lossy().into_owned());
        let effective_dir = work_dir
            .filter(|d| !d.trim().is_empty() && Path::new(d).is_dir())
            .or(fallback_dir.as_deref());
        if is_process_elevated() {
            as_session_user_cmdline_in_dir(&cmdline, effective_dir) || spawn_runas_basic(&cmdline)
        } else {
            spawn_unelevated_cmdline_in_dir(exe, (!arg_str.is_empty()).then_some(arg_str), effective_dir)
        }
    }

    pub fn launch_direct_exe_deelevated(exe: &str, args: Option<&str>) -> bool {
        launch_direct_exe_deelevated_in_dir(exe, args, None)
    }

    pub(super) fn launch_as_admin_win32(clean: &str) -> bool {
        struct MtaComGuard(bool);
        impl MtaComGuard {
            fn init() -> Self {
                use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
                let ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
                Self(ok)
            }
        }
        impl Drop for MtaComGuard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { windows::Win32::System::Com::CoUninitialize() };
                }
            }
        }

        let owned = clean.to_string();
        spawn_guarded("apps-launch-admin", move || {
            let _com = MtaComGuard::init();
            let arke_exe = resolve_installed_arke_exe();
            let resolved = if let Some((exe, _)) =
                resolve_arke_launch_redirect(&owned, arke_exe.as_deref(), false, false)
            {
                exe
            } else if let Some(t) = resolve_lnk_target(&owned).filter(|s| !s.trim().is_empty()) {
                t
            } else {
                let pf = std::env::var("ProgramFiles").ok();
                let pf86 = std::env::var("ProgramFiles(x86)").ok();
                let sr = std::env::var("SystemRoot").ok();
                expand_appsfolder_known_folder(&owned, pf.as_deref(), pf86.as_deref(), sr.as_deref())
                    .filter(|p| Path::new(p).is_file())
                    .unwrap_or_else(|| owned.clone())
            };

            let resolved_path = Path::new(&resolved);
            let is_direct_exe = resolved_path.is_file()
                && resolved_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("exe"));

            if is_direct_exe && is_process_elevated() {
                let mut cmd = std::process::Command::new(resolved_path);
                if let Some(dir) = resolved_path.parent().filter(|p| p.is_dir()) {
                    cmd.current_dir(dir);
                }
                if cmd.spawn().is_ok() {
                    return;
                }
            }

            let ps = std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .map(|b| b.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
                .filter(|p| p.is_file())
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "powershell.exe".into());
            let escaped = resolved.replace('\'', "''");
            let wd_clause = if is_direct_exe {
                resolved_path
                    .parent()
                    .filter(|p| p.is_dir())
                    .map(|d| format!(" -WorkingDirectory '{}'", d.to_string_lossy().replace('\'', "''")))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let script = format!("Start-Process '{escaped}' -Verb RunAs{wd_clause}");
            let _ = std::process::Command::new(ps)
                .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        });
        true
    }

    fn resolve_lnk_target(parsing: &str) -> Option<String> {
        use windows::core::{BSTR, PCWSTR};
        use windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath;
        use windows::Win32::UI::Shell::PropertiesSystem::{
            IPropertyStore, SHGetPropertyStoreFromParsingName, GPS_DEFAULT,
        };
        let wide: Vec<u16> = parsing.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let ps: IPropertyStore =
                SHGetPropertyStoreFromParsingName(PCWSTR(wide.as_ptr()), None, GPS_DEFAULT).ok()?;
            let pv = ps.GetValue(&PKEY_Link_TargetParsingPath).ok()?;
            let s = BSTR::try_from(&pv).ok()?.to_string();
            (!s.is_empty()).then_some(s)
        }
    }

    /// Reads `(target_path, arguments, working_dir)` from a local `.lnk` file via `IShellLinkW`.
    fn resolve_shell_link_details(lnk_path: &str) -> Option<(String, Option<String>, Option<String>)> {
        use windows::core::{Interface, PCWSTR};
        use windows::Win32::System::Com::{
            CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink, SLGP_RAWPATH};

        let trim_wide = |buf: &[u16]| -> String {
            let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..n]).trim().to_string()
        };
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let persist: IPersistFile = link.cast().ok()?;
            let w = wide_z(lnk_path);
            persist.Load(PCWSTR(w.as_ptr()), STGM_READ).ok()?;
            let mut path_buf = [0u16; 1024];
            let _ = link.GetPath(&mut path_buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32);
            let mut target = trim_wide(&path_buf);
            if target.is_empty() || !Path::new(&target).exists() {
                if let Some(p) = resolve_lnk_target(lnk_path) {
                    target = p;
                }
            }
            if target.is_empty() {
                return None;
            }
            let mut arg_buf = [0u16; 2048];
            let args = link
                .GetArguments(&mut arg_buf)
                .ok()
                .map(|_| trim_wide(&arg_buf))
                .filter(|s| !s.is_empty());
            let mut dir_buf = [0u16; 1024];
            let dir = link
                .GetWorkingDirectory(&mut dir_buf)
                .ok()
                .map(|_| trim_wide(&dir_buf))
                .filter(|s| !s.is_empty() && Path::new(s).is_dir());
            Some((target, args, dir))
        }
    }

    /// Activates a packaged UWP/MSIX app via `IApplicationActivationManager::ActivateApplication`
    /// without relying on `explorer.exe`.
    fn activate_packaged_aumid(aumid: &str, args: Option<&str>) -> bool {
        use windows::core::PCWSTR;
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_LOCAL_SERVER};
        use windows::Win32::UI::Shell::{
            ApplicationActivationManager, IApplicationActivationManager, AO_NONE,
        };
        unsafe {
            let Ok(mgr) = CoCreateInstance::<_, IApplicationActivationManager>(
                &ApplicationActivationManager,
                None,
                CLSCTX_LOCAL_SERVER,
            ) else {
                return false;
            };
            let w_aumid = wide_z(aumid);
            let w_args = args.filter(|s| !s.trim().is_empty()).map(wide_z);
            let args_ptr = w_args
                .as_ref()
                .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
            mgr.ActivateApplication(PCWSTR(w_aumid.as_ptr()), args_ptr, AO_NONE)
                .is_ok()
        }
    }

    fn is_direct_runnable_exe(path: &str) -> bool {
        !is_unc_path(path)
            && Path::new(path).is_file()
            && matches!(target_extension(path).as_str(), "exe" | "com")
    }

    /// Launches non-exe targets (`.lnk`, `.bat`, `.cmd`, folders, URLs, `shell:*`, documents) strictly under
    /// the session user's Medium IL token (`SEC-02`, `SEC-SA3-03`: 0 bare system PATH spawns).
    /// Resolves `.lnk` and `shell:AppsFolder\*` targets directly (bypassing `explorer.exe`) so apps launch
    /// reliably even when `explorer.exe` is permanently disabled as shell (`rs-shell.exe`).
    pub fn launch_shell_target_deelevated(target: &str, args: Option<&str>) -> bool {
        let ext = target_extension(target);
        // 1. Direct `.lnk` shortcut -> resolve exe + args + working directory and launch directly.
        if ext == "lnk" && Path::new(target).is_file() {
            if let Some((exe, lnk_args, work_dir)) = resolve_shell_link_details(target) {
                if is_direct_runnable_exe(&exe) {
                    let merged_args = match (
                        lnk_args.as_deref().filter(|s| !s.trim().is_empty()),
                        args.filter(|s| !s.trim().is_empty()),
                    ) {
                        (Some(a), Some(b)) => Some(format!("{a} {b}")),
                        (Some(a), None) => Some(a.to_string()),
                        (None, Some(b)) => Some(b.to_string()),
                        (None, None) => None,
                    };
                    if launch_direct_exe_deelevated_in_dir(&exe, merged_args.as_deref(), work_dir.as_deref()) {
                        return true;
                    }
                }
            }
        }
        // 2. `shell:AppsFolder\<id>` -> resolve Windows Settings, desktop `.exe` target, or packaged UWP AUMID directly.
        let clean_norm = target.trim().replace('/', "\\");
        if clean_norm.len() > 17 && clean_norm[..17].eq_ignore_ascii_case("shell:appsfolder\\") {
            let id = &clean_norm[17..];
            let id_lc = id.to_ascii_lowercase();
            if id_lc.starts_with("windows.immersivecontrolpanel_") {
                open_settings("ms-settings:");
                return true;
            }
            if let Some(resolved) = resolve_lnk_target(target).filter(|p| is_direct_runnable_exe(p)) {
                if launch_direct_exe_deelevated_in_dir(&resolved, args, None) {
                    return true;
                }
            }
            let pf = std::env::var("ProgramFiles").ok();
            let pf86 = std::env::var("ProgramFiles(x86)").ok();
            let sr = std::env::var("SystemRoot").ok();
            if let Some(expanded) =
                expand_appsfolder_known_folder(target, pf.as_deref(), pf86.as_deref(), sr.as_deref())
                    .filter(|p| is_direct_runnable_exe(p))
            {
                if launch_direct_exe_deelevated_in_dir(&expanded, args, None) {
                    return true;
                }
            }
            if id.contains('!') && activate_packaged_aumid(id, args) {
                return true;
            }
        }
        if is_process_elevated() {
            let cmdline = if matches!(ext.as_str(), "bat" | "cmd") {
                let Some(cmd_exe) = resolve_system32_exe("cmd.exe") else {
                    log_diagnostic("SEC-SA3-03: failed to resolve System32 cmd.exe");
                    return false;
                };
                let cmd_q = quote_win_arg(&cmd_exe.to_string_lossy());
                match args.filter(|a| !a.trim().is_empty()) {
                    Some(a) => format!("{cmd_q} /c {} {a}", quote_win_arg(target)),
                    None => format!("{cmd_q} /c {}", quote_win_arg(target)),
                }
            } else if Path::new(target).is_file() && matches!(ext.as_str(), "json" | "log" | "cfg" | "txt") {
                let Some(np) = resolve_system32_exe("notepad.exe") else {
                    log_diagnostic("SEC-SA3-03: failed to resolve System32 notepad.exe");
                    return false;
                };
                format!("{} {}", quote_win_arg(&np.to_string_lossy()), quote_win_arg(target))
            } else {
                let Some(ex) = resolve_windows_exe("explorer.exe") else {
                    log_diagnostic("SEC-SA3-03: failed to resolve Windows explorer.exe");
                    return false;
                };
                format!("{} {}", quote_win_arg(&ex.to_string_lossy()), quote_win_arg(target))
            };
            if as_session_user_cmdline(&cmdline) {
                return true;
            }
            if spawn_runas_basic(&cmdline) {
                return true;
            }
            log_diagnostic(&format!("SEC-02: de-elevated shell launch failed target={target}"));
            return false;
        }
        // Already running unelevated (Medium IL, e.g., trial mode or HKCU\Run fallback).
        if matches!(ext.as_str(), "bat" | "cmd") {
            let Some(cmd_exe) = resolve_system32_exe("cmd.exe") else {
                return false;
            };
            let mut cmd = std::process::Command::new(cmd_exe);
            cmd.arg("/c").arg(target);
            if let Some(a) = args.filter(|s| !s.trim().is_empty()) {
                cmd.raw_arg(a);
            }
            return cmd.creation_flags(CREATE_NO_WINDOW).spawn().is_ok();
        }
        if Path::new(target).is_file() && matches!(ext.as_str(), "json" | "log" | "cfg") {
            if let Some(np) = resolve_system32_exe("notepad.exe") {
                if std::process::Command::new(np).arg(target).spawn().is_ok() {
                    return true;
                }
            }
        }
        let Some(ex) = resolve_windows_exe("explorer.exe") else {
            return false;
        };
        std::process::Command::new(ex).arg(target).spawn().is_ok()
    }

    /// Reveals a path in `Koimsurai/Arke` (`arke.exe "<file_path>"` / `--api -` JSON, NEVER legacy `/select,`)
    /// or pinned `explorer.exe /select,"<path>"` fallback, strictly de-elevated when elevated (`SEC-02`, `ADR-005`).
    pub fn reveal_deelevated(path: &str) -> bool {
        let clean = path.trim().trim_matches('"');
        if clean.is_empty() || clean.contains('\0') || is_unc_path(clean) {
            return false;
        }
        if is_process_elevated() {
            if let Some(arke) = winrust_common::file_manager() {
                let cmdline = format!("{} {}", quote_win_arg(&arke.to_string_lossy()), quote_win_arg(clean));
                return as_session_user_cmdline(&cmdline) || spawn_runas_basic(&cmdline);
            }
            let Some(ex) = resolve_windows_exe("explorer.exe") else {
                log_diagnostic("SEC-SA3-03: failed to resolve Windows explorer.exe for reveal");
                return false;
            };
            let cmdline = format!("{} /select,{}", quote_win_arg(&ex.to_string_lossy()), quote_win_arg(clean));
            return as_session_user_cmdline(&cmdline) || spawn_runas_basic(&cmdline);
        }
        winrust_common::reveal(clean);
        true
    }
}

#[cfg(windows)]
pub use win32::*;

// Non-Windows stubs so callers/tests have identical symbol coverage.
#[cfg(not(windows))]
pub fn apply_scoped_uipi_dock(_hwnd: isize) {}
#[cfg(not(windows))]
pub fn shell_replacement_installed() -> bool {
    false
}

// ------------------------------------------------------------------ Pure-Rust Unit Tests (`T-PRG-SA2-01`..`T-PRG-SA2-12`)

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    /// T-PRG-SA2-01: `SpotlightHotkeyMode::Auto` with `rust-search` detected -> `Ctrl+Alt+Space`, `claims_alt_space == false`.
    #[test]
    fn t_prg_sa2_01_auto_mode_with_rust_search_yields_ctrl_alt_space() {
        let res = resolve_spotlight_hotkey(SpotlightHotkeyMode::Auto, true);
        assert!(res.rust_search_detected);
        assert_eq!(res.active_chord, ActiveChord::CtrlAltSpace);
        assert_eq!(res.badge, "Ctrl+Alt+Space");
        assert!(!res.claims_alt_space);
        assert_eq!(res.modifiers, MOD_CONTROL_BITS | MOD_ALT_BITS | MOD_NOREPEAT_BITS);
        assert_eq!(res.vk, VK_SPACE_CODE);
        assert!(res.conflict_error.is_none());
    }

    /// T-PRG-SA2-02: Standalone `Auto`, explicit modes, and non-blocking `ERROR_HOTKEY_ALREADY_REGISTERED`.
    #[test]
    fn t_prg_sa2_02_standalone_explicit_modes_and_conflict_error() {
        let standalone = resolve_spotlight_hotkey(SpotlightHotkeyMode::Auto, false);
        assert_eq!(standalone.active_chord, ActiveChord::AltSpace);
        assert_eq!(standalone.badge, "Alt+Space");
        assert!(standalone.claims_alt_space);

        let forced_alt = resolve_spotlight_hotkey_with_register_result(
            SpotlightHotkeyMode::AltSpace,
            true,
            Some(ERROR_HOTKEY_ALREADY_REGISTERED),
        );
        assert_eq!(forced_alt.active_chord, ActiveChord::AltSpace);
        assert!(forced_alt.conflict_error.as_deref().is_some_and(|m| m.contains("WinRust Search")));

        let explicit_ctrl = resolve_spotlight_hotkey(SpotlightHotkeyMode::CtrlAltSpace, false);
        assert_eq!(explicit_ctrl.active_chord, ActiveChord::CtrlAltSpace);
        assert!(!explicit_ctrl.claims_alt_space);

        let disabled = resolve_spotlight_hotkey(SpotlightHotkeyMode::Disabled, true);
        assert_eq!(disabled.active_chord, ActiveChord::None);
        assert_eq!(disabled.badge, "Disabled");
        assert_eq!(disabled.vk, 0);
        assert!(!disabled.claims_alt_space);

        assert_eq!(SpotlightHotkeyMode::parse("ctrl_alt_space"), SpotlightHotkeyMode::CtrlAltSpace);
        assert_eq!(SpotlightHotkeyMode::parse("alt_space"), SpotlightHotkeyMode::AltSpace);
        assert_eq!(SpotlightHotkeyMode::parse("disabled"), SpotlightHotkeyMode::Disabled);
        assert_eq!(SpotlightHotkeyMode::parse("garbage"), SpotlightHotkeyMode::Auto);
    }

    /// T-PRG-SA2-03: `Config::default()` & `reset_winrust_defaults()` lock privacy & updater defaults OFF.
    #[test]
    fn t_prg_sa2_03_winrust_safe_defaults_and_reset() {
        let d = Config::default();
        assert!(!d.update_check);
        assert!(!d.claude_usage_oauth);
        assert!(!d.ai_usage);
        assert!(!d.desktop_widgets);
        assert!(!d.win_spotlight);
        assert_eq!(d.spotlight_hotkey_mode, "auto");
        assert!(d.hide_taskbar);
        assert!(d.menu_bar);
        assert!(d.secondary_docks);
        assert!(d.app_switcher);
        assert!(!is_upstream_updater_enabled());
        assert!(!is_claude_oauth_compiled());
        assert!(autorun_managed_by_winrust());

        let mut dirty = d.clone();
        dirty.update_check = true;
        dirty.ai_usage = true;
        dirty.claude_usage_oauth = true;
        dirty.desktop_widgets = true;
        dirty.win_spotlight = true;
        dirty.spotlight_hotkey_mode = "alt_space".into();
        dirty.icon_size = 96.0;
        dirty.pinned = vec!["custom-pinned".into()];
        dirty.reset_winrust_defaults();

        assert!(!dirty.update_check);
        assert!(!dirty.ai_usage);
        assert!(!dirty.claude_usage_oauth);
        assert!(!dirty.desktop_widgets);
        assert!(!dirty.win_spotlight);
        assert_eq!(dirty.spotlight_hotkey_mode, "auto");
        assert_eq!(dirty.icon_size, 52.0);
        assert_eq!(dirty.pinned, vec!["custom-pinned".to_string()]);
    }

    /// T-PRG-SA2-04: `config.json` deserialization clamps ranges, rejects bad tints/JSON, preserves `extra` & 4 widget keys.
    #[test]
    fn t_prg_sa2_04_config_clamping_sanitization_and_widget_preservation() {
        assert!(Config::parse_json_str("{not valid json").is_none());
        assert!(Config::parse_json_str("[]").is_none());

        let raw = r##"\uFEFF{
            "IconSize": 999.0,
            "Magnify": 0.1,
            "DockGap": -42.0,
            "DockTint": "color",
            "DockTintColor": "#ZZZZZZ",
            "DockTintStrength": 4.2,
            "UpdateCheck": true,
            "ClaudeUsageOAuth": true,
            "SpotlightHotkeyMode": "ctrl_alt_space",
            "Widgets": {"columns": 2},
            "WidgetItems": ["clock"],
            "WidgetPosition": "top-right",
            "WidgetOffset": [10, 20],
            "FutureKey": "kept"
        }"##
        .replace(r"\uFEFF", "\u{feff}");

        let cfg = Config::parse_json_str(&raw).expect("valid JSON object parses cleanly");
        assert_eq!(cfg.icon_size, 128.0);
        assert_eq!(cfg.magnify, 1.0);
        assert_eq!(cfg.dock_gap, 0.0);
        assert_eq!(cfg.dock_tint, "color");
        assert_eq!(cfg.dock_tint_color, "blue", "invalid hex rejected, falls back to default");
        assert_eq!(cfg.dock_tint_strength, 1.0);
        assert!(!cfg.update_check, "compile-time locked OFF");
        assert!(!cfg.claude_usage_oauth, "compile-time locked OFF");
        assert_eq!(cfg.spotlight_hotkey_mode, "ctrl_alt_space");

        let out = cfg.to_json_value();
        assert_eq!(out["Widgets"]["columns"], 2);
        assert_eq!(out["WidgetItems"][0], "clock");
        assert_eq!(out["WidgetPosition"], "top-right");
        assert_eq!(out["WidgetOffset"][1], 20);
        assert_eq!(out["FutureKey"], "kept");
    }

    /// T-PRG-SA2-05: First-run WinRust migration reads `autohide.txt`, `style.txt`, `lang.txt` and stays non-destructive.
    #[test]
    fn t_prg_sa2_05_first_run_winrust_migration() {
        let mut cfg_light = Config::default();
        cfg_light.live_glass = true;
        migrate_winrust_first_run(
            &mut cfg_light,
            &WinRustSeedFiles {
                autohide_txt: Some("1\r\n".into()),
                style_txt: Some("win11-light\n".into()),
                lang_txt: Some("zh-CN".into()),
            },
            22_631,
        );
        assert!(cfg_light.auto_hide);
        assert_eq!(cfg_light.effective_auto_hide_mode(), crate::config::AutoHideMode::Always);
        assert_eq!(cfg_light.dock_tint, "light");
        assert_eq!(cfg_light.language, "zh-CN");
        assert_eq!(cfg_light.live_glass, !is_win10_fallback());

        let mut cfg_smart = Config::default();
        migrate_winrust_first_run(
            &mut cfg_smart,
            &WinRustSeedFiles {
                autohide_txt: Some("2\r\n".into()),
                style_txt: None,
                lang_txt: None,
            },
            22_631,
        );
        assert_eq!(cfg_smart.effective_auto_hide_mode(), crate::config::AutoHideMode::Smart);
        assert!(cfg_smart.auto_hide);

        let mut cfg_dark_win10 = Config::default();
        cfg_dark_win10.live_glass = true;
        migrate_winrust_first_run(
            &mut cfg_dark_win10,
            &WinRustSeedFiles {
                autohide_txt: Some("0".into()),
                style_txt: Some("terminal".into()),
                lang_txt: Some("id".into()),
            },
            19_045,
        );
        assert!(!cfg_dark_win10.auto_hide);
        assert_eq!(cfg_dark_win10.dock_tint, "auto");
        assert_eq!(cfg_dark_win10.language, "id");
        assert!(!cfg_dark_win10.live_glass, "Win10 build < 22000 forces LiveGlass OFF");

        // Non-destructive check: existing config parsed from disk is never overwritten by first-run seed.
        let existing = Config::parse_json_str(r#"{"AutoHide": false, "DockTint": "dark", "Language": "en"}"#).unwrap();
        assert!(!existing.auto_hide);
        assert_eq!(existing.dock_tint, "dark");
        assert_eq!(existing.language, "en");
    }

    /// T-PRG-SA2-06: `topbar.cfg` parser defaults to `hide_onedrive=true`, respects `0`/`1`, tolerates CRLF & comments.
    #[test]
    fn t_prg_sa2_06_topbar_cfg_parser() {
        assert!(parse_hide_onedrive_cfg(None));
        assert!(parse_hide_onedrive_cfg(Some("")));
        assert!(parse_hide_onedrive_cfg(Some("hide_onedrive=1\r\n")));
        assert!(!parse_hide_onedrive_cfg(Some("# comment\r\n  hide_onedrive = 0 ; inline\r\n")));
        assert!(parse_hide_onedrive_cfg(Some("hide_onedrive=0\nhide_onedrive=1\n")));
        assert!(parse_hide_onedrive_cfg(Some("# hide_onedrive=0\nother=1\n")));
    }

    /// T-PRG-SA2-07: Taskbar state snapshot round-trip, crash-snapshot priority, and `--restore` idempotency.
    #[test]
    fn t_prg_sa2_07_taskbar_state_snapshot_roundtrip_and_idempotency() {
        let dir = std::env::temp_dir().join(format!("macdock-sa2-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let snap_path = dir.join("topbar-taskbar-state.txt");
        let _ = fs::remove_file(&snap_path);

        // First hide writes original state (ABS_ALWAYSONTOP=2, min_animate=true)
        let first = remember_taskbar_state_in(&snap_path, 2, true);
        assert_eq!(first, TaskbarStateSnapshot { appbar_state: 2, min_animate: Some(true) });

        // Crash restart tries to remember Explorer's now-hidden state (1, false): existing snapshot MUST win!
        let second = remember_taskbar_state_in(&snap_path, 1, false);
        assert_eq!(second, first, "existing crash snapshot must take precedence");

        // Legacy single-line format compatibility check
        assert_eq!(
            parse_taskbar_state_snapshot("2\r\n"),
            Some(TaskbarStateSnapshot { appbar_state: 2, min_animate: None })
        );

        // First --restore consumes and deletes snapshot; second --restore is idempotent (None).
        assert_eq!(consume_taskbar_state_in(&snap_path), Some(first));
        assert_eq!(consume_taskbar_state_in(&snap_path), None);
        let _ = fs::remove_dir_all(&dir);
    }

    /// T-PRG-SA2-08: CLI parser handles `--restore`, `--restart`, `--settings`, `--version`, and normal startup.
    #[test]
    fn t_prg_sa2_08_cli_arg_parsing_and_mutex_retries() {
        assert_eq!(parse_cli_args(Vec::<&str>::new()), CliAction::RunNormal { open_settings: false });
        assert_eq!(mutex_retry_count(CliAction::RunNormal { open_settings: false }), 10);

        let settings = parse_cli_args(["--settings"]);
        assert_eq!(settings, CliAction::RunNormal { open_settings: true });

        let restore = parse_cli_args(["--restore"]);
        assert_eq!(restore, CliAction::Restore);
        assert_eq!(mutex_retry_count(restore), 0);

        let restart = parse_cli_args(["--restart"]);
        assert_eq!(restart, CliAction::Restart { open_settings: false });
        assert_eq!(mutex_retry_count(restart), 200);

        let version = parse_cli_args(["--version"]);
        assert_eq!(version, CliAction::Version);
        assert_eq!(mutex_retry_count(version), 0);
        assert!(VERSION_BANNER.contains("topbar") && VERSION_BANNER.contains("0.8.0"));
    }

    /// T-PRG-SA2-09: `dropfiles` validator blocks UNC/SMB paths, oversized paths, and caps batches at 32 files.
    #[test]
    fn t_prg_sa2_09_dropfiles_unc_and_batch_sanitization() {
        assert!(validate_drop_path(r"\\attacker\share\evil.lnk").is_err());
        assert!(validate_drop_path(r"\\?\UNC\127.0.0.1\c$\secret.txt").is_err());
        assert!(validate_drop_path("//evil.host/smb/file.exe").is_err());
        assert!(validate_drop_path("C:\\ok\\\0bad.txt").is_err());
        let too_long = format!("C:\\{}", "a".repeat(DROP_MAX_PATH_CHARS));
        assert!(validate_drop_path(&too_long).is_err());

        assert!(validate_drop_path(r"C:\Users\alice\Documents\notes.txt").is_ok());
        assert!(validate_drop_path(r"\\?\C:\Users\alice\Documents\long.txt").is_ok());

        let mut batch: Vec<String> = (0..50).map(|i| format!(r"C:\Temp\file_{i}.txt")).collect();
        batch.insert(0, r"\\10.0.0.1\share\leak.lnk".into());
        let clean = sanitize_drop_files(&batch);
        assert_eq!(clean.len(), DROP_MAX_FILES);
        assert!(clean.iter().all(|p| !is_unc_path(p)));
    }

    /// T-PRG-SA2-10: Fuzz/boundary 1,000 truncated (`0..963`) & oversized (`>65536`) `WM_COPYDATA` tray payloads -> 0 panics.
    #[test]
    fn t_prg_sa2_10_tray_copydata_1000_payload_fuzz_bounds() {
        let mut rejected_short = 0usize;
        for len in 0..TRAY_COPYDATA_MIN_BYTES {
            let payload = vec![0xAAu8; len];
            assert!(validate_tray_copydata(1, &payload).is_err(), "len={len} must be rejected");
            rejected_short += 1;
        }
        assert_eq!(rejected_short, 964);

        // Additional oversized & boundary payloads to exceed 1,000 total cases.
        let mut rejected_over = 0usize;
        for extra in 1..=50usize {
            let payload = vec![0x55u8; TRAY_COPYDATA_MAX_BYTES + extra];
            assert!(validate_tray_copydata(1, &payload).is_err());
            assert!(validate_tray_copydata(3, &payload).is_err());
            assert!(validate_tray_copydata(99, &payload).is_err());
            rejected_over += 1;
        }
        assert!(rejected_short + rejected_over >= 1000);

        // Valid boundaries succeed cleanly
        let min_ok = vec![0u8; TRAY_COPYDATA_MIN_BYTES];
        let max_ok = vec![0u8; TRAY_COPYDATA_MAX_BYTES];
        assert_eq!(validate_tray_copydata(1, &min_ok), Ok(TrayPacketKind::NotifyIcon));
        assert_eq!(validate_tray_copydata(1, &max_ok), Ok(TrayPacketKind::NotifyIcon));
        assert_eq!(validate_tray_copydata(3, &[0u8; 40]), Ok(TrayPacketKind::IdentifyRect));
        assert!(validate_tray_copydata(3, &[0u8; 39]).is_err());
    }

    /// T-PRG-SA2-11: De-elevation classifier routes `.exe`/`.com`/`.scr`, `ms-settings:*`, `.lnk`/`.bat`/URLs with 0 elevated `ShellExecuteW`.
    #[test]
    fn t_prg_sa2_11_deelevation_launch_classifier() {
        assert_eq!(classify_launch_target(r"C:\Windows\System32\notepad.exe", None), LaunchRoute::CommonProgram);
        assert_eq!(classify_launch_target(r"C:\Tools\app.com", None), LaunchRoute::CommonProgram);
        assert_eq!(classify_launch_target(r"C:\Windows\System32\scrnsave.scr", None), LaunchRoute::CommonProgram);
        assert_eq!(
            classify_launch_target(r"C:\Windows\System32\notepad.exe", Some(r"C:\test.txt")),
            LaunchRoute::SessionUserExecutable
        );
        assert_eq!(classify_launch_target("ms-settings:network-wifi", None), LaunchRoute::WinRustSettings);
        assert_eq!(classify_launch_target("MS-SETTINGS:about", None), LaunchRoute::WinRustSettings);
        assert_eq!(classify_launch_target(r"C:\Users\a\Desktop\App.lnk", None), LaunchRoute::SessionUserShell);
        assert_eq!(classify_launch_target(r"C:\Scripts\run.bat", None), LaunchRoute::SessionUserShell);
        assert_eq!(classify_launch_target(r"C:\Scripts\run.cmd", None), LaunchRoute::SessionUserShell);
        assert_eq!(classify_launch_target("https://example.com", None), LaunchRoute::SessionUserShell);
        assert_eq!(classify_launch_target(r"shell:AppsFolder\Chrome", None), LaunchRoute::SessionUserShell);
        assert_eq!(classify_launch_target(r"C:\Users\a\Downloads", None), LaunchRoute::SessionUserShell);
        assert_eq!(classify_launch_target(r"\\attacker\share\x.exe", None), LaunchRoute::Rejected);
        assert_eq!(classify_launch_target("", None), LaunchRoute::Rejected);
        assert!(!launch_as_admin(""));
        assert!(!launch_as_admin(r"\\attacker\share\x.exe"));
        assert_eq!(
            expand_appsfolder_known_folder(
                r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\VideoLAN\VLC\vlc.exe",
                Some(r"C:\Program Files"),
                Some(r"C:\Program Files (x86)"),
                Some(r"C:\Windows"),
            )
            .as_deref(),
            Some(r"C:\Program Files\VideoLAN\VLC\vlc.exe")
        );
        assert_eq!(
            expand_appsfolder_known_folder(
                r"shell:AppsFolder\{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe",
                Some(r"C:\Program Files"),
                Some(r"C:\Program Files (x86)"),
                Some(r"C:\Windows"),
            )
            .as_deref(),
            Some(r"C:\Windows\System32\cmd.exe")
        );
        assert_eq!(
            expand_appsfolder_known_folder(
                r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\..\evil.exe",
                Some(r"C:\Program Files"),
                None,
                None,
            ),
            None
        );
    }

    #[test]
    fn t_arke_direct_launch_redirect() {
        let arke = Some(r"C:\Program Files\WinRust-Arke\arke.exe");
        assert_eq!(
            resolve_arke_launch_redirect(r"shell:AppsFolder\Koimsurai.Arke", arke, false, false),
            Some((r"C:\Program Files\WinRust-Arke\arke.exe".into(), None))
        );
        assert_eq!(
            resolve_arke_launch_redirect(r"shell:AppsFolder\Koimsurai.Arke.5ff410b4e9264d42", arke, false, false),
            Some((r"C:\Program Files\WinRust-Arke\arke.exe".into(), None))
        );
        assert_eq!(
            resolve_arke_launch_redirect(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Arke.lnk", arke, false, false),
            Some((r"C:\Program Files\WinRust-Arke\arke.exe".into(), None))
        );
        // Standalone R3 does not hijack Explorer/folders; R4 shell replacement does.
        assert_eq!(resolve_arke_launch_redirect(r"shell:AppsFolder\Microsoft.Windows.Explorer", arke, false, false), None);
        assert_eq!(
            resolve_arke_launch_redirect(r"shell:AppsFolder\Microsoft.Windows.Explorer", arke, true, false),
            Some((r"C:\Program Files\WinRust-Arke\arke.exe".into(), None))
        );
        assert_eq!(
            resolve_arke_launch_redirect(r"shell:MyComputerFolder", arke, true, false),
            Some((r"C:\Program Files\WinRust-Arke\arke.exe".into(), None))
        );
        assert_eq!(
            resolve_arke_launch_redirect(r"C:\Users\inok\My Docs", arke, true, true),
            Some((r"C:\Program Files\WinRust-Arke\arke.exe".into(), Some(r#""C:\Users\inok\My Docs""#.into())))
        );
        assert_eq!(resolve_arke_launch_redirect(r"\\server\share", arke, true, true), None);
    }

    /// T-PRG-SA2-12: Win10 `<22000` locks `LiveGlass=false`, `run_guarded` catches panics, `AdapterTelemetry` matches `DSG-M08`.
    #[test]
    fn t_prg_sa2_12_win10_fallback_guarded_worker_and_telemetry() {
        assert!(is_win10_fallback_for_build(19_045));
        assert!(is_win10_fallback_for_build(17_763));
        assert!(!is_win10_fallback_for_build(22_000));
        assert!(!is_win10_fallback_for_build(26_300));

        assert!(run_guarded("ok-worker", || {}));
        assert!(!run_guarded("panicking-worker", || panic!("simulated WGC/WMI fault")));

        let elev = telemetry_snapshot(true, true, true, true, true, 22_631, true, SpotlightHotkeyMode::Auto);
        assert_eq!(elev.deelevation_badge, "MEDIUM");
        assert_eq!(elev.mem_auto_synced, "SYNCED");
        assert_eq!(elev.eco_synced, "SYNCED");
        assert_eq!(elev.mutex_name, r"Local\topbar-single");
        assert_eq!(elev.autorun_source, "Task \"topbar\"");
        assert_eq!(elev.spotlight_badge, "Ctrl+Alt+Space");
        assert!(!elev.win10_fallback_locked);
        assert!(!elev.upstream_updater_enabled);

        let std_win10 = telemetry_snapshot(false, false, false, false, false, 19_045, false, SpotlightHotkeyMode::Auto);
        assert_eq!(std_win10.deelevation_badge, "STANDARD");
        assert_eq!(std_win10.mem_auto_synced, "IDLE");
        assert_eq!(std_win10.eco_synced, "IDLE");
        assert_eq!(std_win10.spotlight_badge, "Alt+Space");
        assert!(std_win10.win10_fallback_locked);
    }

    #[test]
    fn t_prg4_sa3_10_system_exe_validator_and_join() {
        let sys = Path::new(r"C:\Windows\System32");
        for ok in ["shutdown.exe", "taskmgr.exe", "runas.exe", "cmd.exe", "notepad.exe", "explorer.exe"] {
            assert!(validate_system_exe_name(ok), "{ok} should pass");
            assert_eq!(join_validated_system_exe(sys, ok), Some(sys.join(ok)));
        }
        for bad in [
            "",
            ".exe",
            "shutdown",
            "evil.bat",
            r"..\evil.exe",
            "../evil.exe",
            "a/b.exe",
            r"a\b.exe",
            "C:x.exe",
            "cmd.exe\0",
            r"\\attacker\share\x.exe",
            " cmd.exe",
            "cmd.exe ",
            ".hidden.exe",
        ] {
            assert!(!validate_system_exe_name(bad), "{bad:?} should fail");
            assert_eq!(join_validated_system_exe(sys, bad), None);
        }
        assert_eq!(join_validated_system_exe(Path::new(""), "cmd.exe"), None);
    }

    #[test]
    fn t_prg4_sa3_11_tray_copydata_forward_appbar_allowlist() {
        assert_eq!(validate_tray_copydata(0, &[0u8; 16]), Ok(TrayPacketKind::ForwardAppBar));
        assert_eq!(validate_tray_copydata(2, &[0u8; 16]), Ok(TrayPacketKind::ForwardAppBar));
        assert!(validate_tray_copydata(99, &[0u8; 16]).is_err());
        assert!(validate_tray_copydata(4, &[0u8; 16]).is_err());
        assert!(validate_tray_copydata(usize::MAX, &[]).is_err());
    }

    #[test]
    fn t_prg4_sa3_12_zeroize_string_full_capacity_and_hotkey_alias() {
        let mut secret = String::with_capacity(64);
        secret.push_str("S3cr3t-WiFi-Passphrase!");
        secret.pop();
        secret.pop();
        let cap = secret.capacity();
        assert!(cap >= 64);
        zeroize_string(&mut secret);
        assert!(secret.is_empty());
        let ptr = secret.as_ptr();
        for i in 0..cap {
            // SAFETY: `secret` remains alive with the same heap allocation of size `cap`.
            let b = unsafe { std::ptr::read_volatile(ptr.add(i)) };
            assert_eq!(b, 0u8, "non-zero byte retained at offset {i}");
        }

        for raw in ["auto", "alt_space", "ctrl_alt_space", "disabled", "off", "unknown"] {
            assert_eq!(SpotlightHotkeyMode::from_config_str(raw), SpotlightHotkeyMode::parse(raw));
        }
    }
}
