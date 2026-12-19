//! Safety net for topbar: if the bar process is gone while the real taskbar is still hidden (crash, kill, bad boot),
//! the user would have no taskbar at all. reshell is already running from the Run key, so it watches: first
//! `topbar.exe --restore` (the taskbar is back at once), then it starts the bar again. A bar that keeps dying is given up
//! after `MAX_RESTARTS` tries in a row, so a bar that crashes on start cannot loop forever; the taskbar then stays.
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HWND},
    System::Threading::{OpenMutexW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId, IsWindowVisible},
};

const MAX_RESTARTS: u32 = 3;
const STABLE_CHECKS: u32 = 12; // ~60 s of a running bar: it was a one-off crash, the tries start over
const TOPBAR_MUTEX: &str = "Local\\topbar-single";
const SYNCHRONIZE_ACCESS: u32 = 0x0010_0000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Normalizes a Windows path for case-insensitive comparison, stripping any `\\?\` verbatim prefix.
fn normalize_win_path(path: &str) -> String {
    let trimmed = path.trim().trim_matches('"');
    let without_prefix = trimmed
        .strip_prefix(r"\\?\")
        .or_else(|| trimmed.strip_prefix("//?/"))
        .unwrap_or(trimmed);
    without_prefix.replace('/', "\\").to_ascii_lowercase()
}

/// Pure-Rust SEC-08 verifier: returns true only when `image_path` matches `%ProgramFiles%\topbar\topbar.exe`.
fn is_trusted_topbar_image(image_path: &str, program_files: &str) -> bool {
    let pf = program_files.trim().trim_end_matches(['\\', '/']);
    if pf.is_empty() || image_path.trim().is_empty() {
        return false;
    }
    let expected = normalize_win_path(&format!(r"{pf}\topbar\topbar.exe"));
    normalize_win_path(image_path) == expected
}

/// Pure-Rust verifier for `Shell_TrayWnd` ownership: prefers the real `explorer.exe` taskbar over any temporary host.
fn is_explorer_image(image_path: &str) -> bool {
    let norm = normalize_win_path(image_path);
    norm.ends_with(r"\explorer.exe") && (norm.contains(r":\windows\explorer.exe") || norm.starts_with(r"c:\windows\"))
}

/// Evaluates whether a candidate `"topbar"` window handle belongs to the authentic topbar process.
/// - `Some(path)` from `QueryFullProcessImageNameW`: accepted strictly if `is_trusted_topbar_image`.
/// - `None` with `access_denied == true`: accepted only when `Local\topbar-single` mutex also exists
///   (covers hardened systems where Limited-IL watchdog cannot query High-IL image paths, while
///   still rejecting Medium-IL spoofing processes whose image path is always queryable).
fn verify_topbar_candidate(image_path: Option<&str>, access_denied: bool, mutex_present: bool, program_files: &str) -> bool {
    match image_path {
        Some(path) => is_trusted_topbar_image(path, program_files),
        None => access_denied && mutex_present,
    }
}

fn program_files_dir() -> String {
    std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into())
}

fn query_process_image(pid: u32) -> (Option<String>, bool) {
    if pid == 0 {
        return (None, false);
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return (None, GetLastError() == ERROR_ACCESS_DENIED);
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(h);
        if !ok || len == 0 {
            return (None, false);
        }
        (Some(String::from_utf16_lossy(&buf[..len as usize])), false)
    }
}

fn topbar_mutex_present() -> bool {
    unsafe {
        let h = OpenMutexW(SYNCHRONIZE_ACCESS, 0, wide(TOPBAR_MUTEX).as_ptr());
        if h.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        CloseHandle(h);
        true
    }
}

/// SEC-08: enumerates all top-level `"topbar"` windows and returns true only if at least one
/// belongs to the authentic `%ProgramFiles%\topbar\topbar.exe` binary (immune to class spoofing).
fn find_authentic_topbar() -> bool {
    let cls = wide("topbar");
    let pf = program_files_dir();
    let mut hwnd: HWND = std::ptr::null_mut();
    loop {
        hwnd = unsafe { FindWindowExW(std::ptr::null_mut(), hwnd, cls.as_ptr(), std::ptr::null()) };
        if hwnd.is_null() {
            return false;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        let (img, denied) = query_process_image(pid);
        let mutex_ok = if img.is_none() && denied { topbar_mutex_present() } else { false };
        if verify_topbar_candidate(img.as_deref(), denied, mutex_ok, &pf) {
            return true;
        }
    }
}

/// Finds Explorer's real `Shell_TrayWnd`, ignoring any temporary tray host owned by another process.
fn find_explorer_tray() -> HWND {
    let cls = wide("Shell_TrayWnd");
    let mut hwnd: HWND = std::ptr::null_mut();
    let mut fallback: HWND = std::ptr::null_mut();
    loop {
        hwnd = unsafe { FindWindowExW(std::ptr::null_mut(), hwnd, cls.as_ptr(), std::ptr::null()) };
        if hwnd.is_null() {
            return fallback;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        let (img, _) = query_process_image(pid);
        if img.as_deref().is_some_and(is_explorer_image) {
            return hwnd;
        }
        if fallback.is_null() && img.is_none() {
            fallback = hwnd;
        }
    }
}

/// Formats Unix seconds into ISO-8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`) without external crates.
fn iso8601_utc(unix_secs: u64) -> String {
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

/// Appends a structured diagnostic audit line to `%LOCALAPPDATA%\MacDock\adapter.log` (SEC-10).
fn log_event(event: &str) {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else { return };
    let dir = PathBuf::from(base).join("MacDock");
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("adapter.log");
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let clean = event.replace(['\r', '\n'], " ");
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{}] component=reshell-watchdog pid={} {}", iso8601_utc(ts), std::process::id(), clean);
    }
    let lvl = if clean.contains("circuit_breaker") || clean.contains("recover") { "WARN" } else { "INFO" };
    winrust_common::error_log::log_event(lvl, "reshell-watchdog", &clean);
}

fn expected_topbar_exe() -> Option<PathBuf> {
    let pf = PathBuf::from(program_files_dir()).join(r"topbar\topbar.exe");
    if pf.is_file() {
        return Some(pf);
    }
    std::env::current_exe().ok().map(|exe| exe.with_file_name("topbar.exe")).filter(|p| Path::new(p).is_file())
}

/// Broken = no bar, and a taskbar that exists but is hidden.
fn broken(bar_up: bool, tray_present: bool, tray_visible: bool) -> bool {
    !bar_up && tray_present && !tray_visible
}

#[derive(Debug, PartialEq, Eq)]
enum Act {
    Nothing,
    /// Bring the taskbar back, then start the bar again.
    Recover,
}

#[derive(Default)]
struct Guard {
    strikes: u32,
    restarts: u32,
    stable: u32,
}

impl Guard {
    /// One look (every 5 s): what to do now.
    fn step(&mut self, bar_up: bool, broke: bool) -> Act {
        self.stable = if bar_up { self.stable + 1 } else { 0 };
        if self.stable >= STABLE_CHECKS {
            self.restarts = 0;
        }
        self.strikes = if broke { self.strikes + 1 } else { 0 };
        // two checks in a row (~10 s): a bar that is only just starting must not be "restored" under its feet
        if self.strikes == 2 && self.restarts < MAX_RESTARTS {
            self.restarts += 1;
            self.strikes = 0;
            return Act::Recover;
        }
        Act::Nothing
    }
}

pub fn run() {
    let mut g = Guard::default();
    let mut circuit_logged = false;
    loop {
        thread::sleep(Duration::from_secs(5));
        let bar_up = find_authentic_topbar();
        let tray = find_explorer_tray();
        let tray_present = !tray.is_null();
        let tray_visible = tray_present && unsafe { IsWindowVisible(tray) } != 0;
        let broke = broken(bar_up, tray_present, tray_visible);
        if g.step(bar_up, broke) == Act::Recover {
            circuit_logged = false;
            log_event(&format!("action=recover attempt={}/{} reason=bar_absent_taskbar_hidden", g.restarts, MAX_RESTARTS));
            if let Some(topbar) = expected_topbar_exe() {
                let _ = Command::new(&topbar).arg("--restore").creation_flags(0x0800_0000).status();
                let _ = Command::new(&topbar).creation_flags(0x0800_0000).spawn(); // detached: the bar outlives this call
            }
        } else if broke && g.restarts >= MAX_RESTARTS && !circuit_logged {
            circuit_logged = true;
            log_event("action=circuit_breaker_open state=safe_degraded_taskbar_restored");
            if let Some(topbar) = expected_topbar_exe() {
                let _ = Command::new(&topbar).arg("--restore").creation_flags(0x0800_0000).status();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_bar_gone_and_taskbar_hidden_is_broken() {
        assert!(broken(false, true, false));
        assert!(!broken(true, true, false)); // bar running: taskbar is meant to be hidden
        assert!(!broken(false, true, true)); // taskbar already back
        assert!(!broken(false, false, false)); // explorer restarting
    }

    #[test]
    fn recovers_after_two_broken_checks() {
        let mut g = Guard::default();
        assert_eq!(g.step(false, true), Act::Nothing);
        assert_eq!(g.step(false, true), Act::Recover);
    }

    #[test]
    fn a_bar_that_keeps_crashing_is_given_up() {
        let mut g = Guard::default();
        let mut recovered = 0;
        for _ in 0..40 {
            // the bar starts, dies at once: broken again
            if g.step(false, true) == Act::Recover {
                recovered += 1;
            }
        }
        assert_eq!(recovered, MAX_RESTARTS);
    }

    #[test]
    fn a_stable_bar_gives_the_tries_back() {
        let mut g = Guard::default();
        for _ in 0..4 {
            g.step(false, true);
        }
        assert_eq!(g.restarts, 2);
        for _ in 0..STABLE_CHECKS {
            g.step(true, false);
        }
        assert_eq!(g.restarts, 0);
    }

    #[test]
    fn sec08_rejects_spoofed_topbar_image_paths() {
        let pf = r"C:\Program Files";
        assert!(is_trusted_topbar_image(r"C:\Program Files\topbar\topbar.exe", pf));
        assert!(is_trusted_topbar_image(r"\\?\c:\program files\topbar\TOPBAR.EXE", pf));
        assert!(!is_trusted_topbar_image(r"C:\Users\victim\AppData\Local\Temp\topbar.exe", pf));
        assert!(!is_trusted_topbar_image(r"C:\Users\victim\Downloads\fake.exe", pf));
        assert!(!is_trusted_topbar_image(r"C:\Program Files\topbar\other.exe", pf));
        assert!(!is_trusted_topbar_image("", pf));
    }

    #[test]
    fn sec08_candidate_verification_handles_spoof_and_elevated_fallback() {
        let pf = r"C:\Program Files";
        // Genuine image path -> trusted
        assert!(verify_topbar_candidate(Some(r"C:\Program Files\topbar\topbar.exe"), false, false, pf));
        // Medium-IL spoofed process (even if attacker holds mutex) -> rejected
        assert!(!verify_topbar_candidate(Some(r"C:\Temp\spoof.exe"), false, true, pf));
        // Elevated process with access denied + Local\topbar-single held -> trusted
        assert!(verify_topbar_candidate(None, true, true, pf));
        // Access denied without Local\topbar-single mutex -> rejected
        assert!(!verify_topbar_candidate(None, true, false, pf));
        // Explorer tray ownership check
        assert!(is_explorer_image(r"C:\Windows\explorer.exe"));
        assert!(!is_explorer_image(r"C:\Program Files\topbar\topbar.exe"));
    }

    #[test]
    fn sec10_iso8601_timestamp_formats_epoch_and_modern_dates() {
        assert_eq!(iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601_utc(1_765_819_430), "2025-12-15T17:23:50Z");
    }
}
