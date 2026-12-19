//! Always-on unified runtime error and diagnostic log (`%LOCALAPPDATA%\WinRust\logs\winrust-error.log`).
//!
//! Lightweight, mutex-guarded, PII-free, single-line format with automatic size rotation (`<= 512 KiB`,
//! keeping 1 `.1` archive). Enabled by default across `topbar.exe`, `plugin-launcher.exe`, `rs-desktop.exe`,
//! `rs-shell.exe`, `reshell.exe`, and `Arke` integration helpers so runtime errors are immediately discoverable.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum active log file size before rotating to `winrust-error.log.1` (`512 KiB`).
pub const MAX_ERROR_LOG_BYTES: u64 = 512 * 1024;

static LOG_LOCK: Mutex<()> = Mutex::new(());

/// Canonical unified error log path: `%LOCALAPPDATA%\WinRust\logs\winrust-error.log`.
pub fn error_log_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("WinRust").join("logs").join("winrust-error.log")
}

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

/// Strips newlines/NULs and redacts common secret token prefixes (`Bearer`, `sk-ant-`, `ghp_`, `gho_`).
pub fn sanitize_message(msg: &str) -> String {
    let single = msg.replace(['\r', '\n', '\0'], " ");
    let mut out = Vec::new();
    let mut redact_next = false;
    for tok in single.split_whitespace() {
        if redact_next {
            out.push("[REDACTED]");
            redact_next = false;
            continue;
        }
        if tok.eq_ignore_ascii_case("Bearer") {
            out.push("Bearer");
            redact_next = true;
            continue;
        }
        if tok.starts_with("sk-ant-") || tok.starts_with("ghp_") || tok.starts_with("gho_") {
            out.push("[REDACTED]");
            continue;
        }
        out.push(tok);
    }
    out.join(" ")
}

/// Formats one canonical single-line log record:
/// `[ISO-8601-UTC] [LEVEL] [COMPONENT] [pid=...] [tid=...] <message>`
pub fn format_entry(unix_secs: u64, level: &str, component: &str, pid: u32, tid: u32, msg: &str) -> String {
    let ts = format_iso8601_utc(unix_secs);
    let lvl = level.trim().to_ascii_uppercase();
    let comp = component.trim().replace(['\r', '\n', '\0', '[', ']'], "_");
    let clean = sanitize_message(msg);
    format!("[{ts}] [{lvl}] [{comp}] [pid={pid}] [tid={tid}] {clean}")
}

fn current_tid() -> u32 {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Threading::GetCurrentThreadId()
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Rotates `path` to `<path>.1` when its size is `>= max_bytes`, preserving at most 1 archive.
pub fn rotate_if_needed(path: &Path, max_bytes: u64) {
    if fs::metadata(path).is_ok_and(|m| m.len() >= max_bytes) {
        let mut archive_os = path.as_os_str().to_os_string();
        archive_os.push(".1");
        let archive = PathBuf::from(archive_os);
        let _ = fs::remove_file(&archive);
        let _ = fs::rename(path, &archive);
    }
}

/// Appends one formatted event line to `path` under `LOG_LOCK` with automatic rotation.
pub fn write_entry_to_path(path: &Path, max_bytes: u64, level: &str, component: &str, msg: &str) {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    rotate_if_needed(path, max_bytes);
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let line = format_entry(ts, level, component, std::process::id(), current_tid(), msg);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// Logs an always-on event at `level` (`INFO` / `WARN` / `ERROR`) to `%LOCALAPPDATA%\WinRust\logs\winrust-error.log`.
pub fn log_event(level: &str, component: &str, msg: &str) {
    let path = error_log_path();
    write_entry_to_path(&path, MAX_ERROR_LOG_BYTES, level, component, msg);
}

/// Logs an always-on `ERROR` event to `%LOCALAPPDATA%\WinRust\logs\winrust-error.log`.
pub fn log_error(component: &str, msg: &str) {
    log_event("ERROR", component, msg);
}

/// Logs an always-on `WARN` event to `%LOCALAPPDATA%\WinRust\logs\winrust-error.log`.
pub fn log_warn(component: &str, msg: &str) {
    log_event("WARN", component, msg);
}

/// Logs an always-on `INFO` event (such as startup/version markers) to `%LOCALAPPDATA%\WinRust\logs\winrust-error.log`.
pub fn log_info(component: &str, msg: &str) {
    log_event("INFO", component, msg);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_entry_is_single_line_iso8601_and_redacts_secrets() {
        let line = format_entry(
            1_766_016_000,
            "error",
            "topbar",
            4242,
            9001,
            "failed\nBearer supersecret sk-ant-api123 ghp_token99\rwin32=5",
        );
        assert!(!line.contains('\n') && !line.contains('\r'));
        assert!(line.starts_with("[2025-12-18T00:00:00Z] [ERROR] [topbar] [pid=4242] [tid=9001] "));
        assert!(line.contains("Bearer [REDACTED] [REDACTED] [REDACTED] win32=5"));
        assert!(!line.contains("supersecret"));
        assert!(!line.contains("sk-ant-api123"));
        assert!(!line.contains("ghp_token99"));
    }

    #[test]
    fn rotates_to_dot_1_when_exceeding_max_bytes() {
        let dir = std::env::temp_dir().join(format!("winrust-error-log-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let log_path = dir.join("winrust-error.log");
        let archive_path = dir.join("winrust-error.log.1");

        let payload = "x".repeat(256);
        for _ in 0..4 {
            write_entry_to_path(&log_path, 512, "ERROR", "test", &payload);
        }
        assert!(log_path.is_file(), "active log must exist");
        assert!(archive_path.is_file(), "rotated .1 archive must exist");
        let active_len = fs::metadata(&log_path).unwrap().len();
        let archive_len = fs::metadata(&archive_path).unwrap().len();
        assert!(active_len > 0 && active_len <= 1024);
        assert!(archive_len >= 512);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn error_log_path_ends_with_canonical_winrust_logs_filename() {
        let p = error_log_path();
        assert_eq!(p.file_name().and_then(|s| s.to_str()), Some("winrust-error.log"));
        assert_eq!(p.parent().and_then(|d| d.file_name()).and_then(|s| s.to_str()), Some("logs"));
        assert_eq!(
            p.parent().and_then(|d| d.parent()).and_then(|d| d.file_name()).and_then(|s| s.to_str()),
            Some("WinRust")
        );
    }
}
