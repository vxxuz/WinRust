//! Native Date & Time management for WinRust Settings (replaces `ms-settings:dateandtime`).
//! Uses documented Win32 APIs (`GetLocalTime`, `SetLocalTime`, registry time zones) and Windows
//! system tools (`tzutil.exe`, `w32tm.exe`, `sc.exe`) directly without any shell or UWP Settings.
use crate::sys::{self, wide};
use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, LUID, SYSTEMTIME},
    Security::{
        AdjustTokenPrivileges, GetTokenInformation, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
        SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION, TOKEN_PRIVILEGES,
        TOKEN_QUERY, TokenElevation,
    },
    System::{
        Registry::{HKEY_LOCAL_MACHINE, REG_SZ, RegGetValueW, RegSetKeyValueW, RRF_RT_REG_BINARY},
        SystemInformation::{GetLocalTime, SetLocalTime},
        Threading::{
            GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcessToken, WaitForSingleObject,
        },
    },
    UI::{
        Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::{
            HWND_BROADCAST, SMTO_ABORTIFHUNG, SW_HIDE, SendMessageTimeoutW, WM_SETTINGCHANGE,
            WM_TIMECHANGE,
        },
    },
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const W32TIME_SVC: &str = r"SYSTEM\CurrentControlSet\Services\W32Time";
const W32TIME_PARAMS: &str = r"SYSTEM\CurrentControlSet\Services\W32Time\Parameters";
const TZ_INFO: &str = r"SYSTEM\CurrentControlSet\Control\TimeZoneInformation";
const TZ_DB: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Time Zones";

pub const NTP_SERVERS: [&str; 5] = [
    "time.windows.com",
    "pool.ntp.org",
    "time.google.com",
    "time.cloudflare.com",
    "id.pool.ntp.org",
];

pub fn local_now() -> SYSTEMTIME {
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut st) };
    st
}

pub fn date_text() -> String {
    let st = local_now();
    format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay)
}

pub fn time_text() -> String {
    let st = local_now();
    format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond)
}

fn is_leap(y: u16) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: u16, m: u16) -> u16 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap(y) { 29 } else { 28 },
        _ => 0,
    }
}

/// Parses `YYYY-MM-DD` (or `YYYY/MM/DD`), validating calendar bounds.
pub fn parse_date(s: &str) -> Option<(u16, u16, u16)> {
    let trimmed = s.trim();
    let parts: Vec<&str> = trimmed.split(['-', '/', '.']).collect();
    if parts.len() != 3 {
        return None;
    }
    let y: u16 = parts[0].parse().ok()?;
    let m: u16 = parts[1].parse().ok()?;
    let d: u16 = parts[2].parse().ok()?;
    if !(1970..=2099).contains(&y) || !(1..=12).contains(&m) {
        return None;
    }
    let max_d = days_in_month(y, m);
    (d >= 1 && d <= max_d).then_some((y, m, d))
}

/// Parses 24-hour `HH:MM` or `HH:MM:SS`.
pub fn parse_time(s: &str) -> Option<(u16, u16, u16)> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    let h: u16 = parts[0].parse().ok()?;
    let m: u16 = parts[1].parse().ok()?;
    let sec: u16 = if parts.len() == 3 { parts[2].parse().ok()? } else { 0 };
    (h <= 23 && m <= 59 && sec <= 59).then_some((h, m, sec))
}

pub fn valid_ntp_host(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty()
        && s.len() <= 128
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && !s.starts_with('-')
        && !s.starts_with('.')
}

/// Whether Windows automatic time sync (W32Time + NTP) is enabled.
pub fn auto_time_on() -> Option<bool> {
    let start = sys::dword(HKEY_LOCAL_MACHINE, W32TIME_SVC, "Start").unwrap_or(3);
    let kind = sys::string(HKEY_LOCAL_MACHINE, W32TIME_PARAMS, "Type").unwrap_or_default();
    let enabled = start != 4 && !kind.eq_ignore_ascii_case("NoSync");
    Some(enabled)
}

/// Configured primary NTP server host (without `,0x...` flags).
pub fn ntp_server() -> String {
    let raw = sys::string(HKEY_LOCAL_MACHINE, W32TIME_PARAMS, "NtpServer").unwrap_or_default();
    let first = raw.split_whitespace().next().unwrap_or("");
    let host = first.split(',').next().unwrap_or("").trim();
    if host.is_empty() {
        NTP_SERVERS[0].to_string()
    } else {
        host.to_string()
    }
}

fn read_tz_bias(subkey: &str) -> i32 {
    let mut buf = [0u8; 44];
    let mut len = buf.len() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(subkey).as_ptr(),
            wide("TZI").as_ptr(),
            RRF_RT_REG_BINARY,
            null_mut(),
            buf.as_mut_ptr() as _,
            &mut len,
        )
    };
    if rc == ERROR_SUCCESS && len >= 4 {
        i32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])
    } else {
        0
    }
}

/// All Windows time zones as `(TimeZoneKeyName, DisplayName)`, ordered from UTC-12 to UTC+14.
pub fn timezones() -> &'static [(String, String)] {
    static CACHE: OnceLock<Vec<(String, String)>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mut list: Vec<(i32, String, String)> = sys::subkeys(HKEY_LOCAL_MACHINE, TZ_DB)
            .into_iter()
            .filter_map(|id| {
                let path = format!(r"{TZ_DB}\{id}");
                let display = sys::string(HKEY_LOCAL_MACHINE, &path, "Display")?;
                let display = display.trim().to_string();
                if display.is_empty() {
                    return None;
                }
                let bias = read_tz_bias(&path);
                Some((-bias, id, display))
            })
            .collect();
        list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));
        list.into_iter().map(|(_, id, d)| (id, d)).collect()
    })
}

pub fn current_tz_id() -> String {
    sys::string(HKEY_LOCAL_MACHINE, TZ_INFO, "TimeZoneKeyName")
        .unwrap_or_default()
        .trim_end_matches('\0')
        .trim()
        .to_string()
}

pub fn current_tz_index() -> Option<usize> {
    let cur = current_tz_id();
    timezones().iter().position(|(id, _)| id.eq_ignore_ascii_case(&cur))
}

pub fn current_tz_display() -> String {
    let cur = current_tz_id();
    timezones()
        .iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(&cur))
        .map(|(_, d)| d.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| if cur.is_empty() { "?".into() } else { cur })
}

fn broadcast_time_change() {
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_TIMECHANGE,
            0,
            0,
            SMTO_ABORTIFHUNG,
            1500,
            null_mut(),
        );
        let intl = wide("Intl");
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            intl.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            1500,
            null_mut(),
        );
    }
}

fn is_elevated() -> bool {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elev: TOKEN_ELEVATION = std::mem::zeroed();
        let mut ret = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elev as *mut _ as _,
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret,
        ) != 0;
        CloseHandle(token);
        ok && elev.TokenIsElevated != 0
    }
}

fn enable_privilege(name: &str) -> bool {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut luid: LUID = std::mem::zeroed();
        let ok = LookupPrivilegeValueW(null(), wide(name).as_ptr(), &mut luid) != 0;
        if ok {
            let tp = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            AdjustTokenPrivileges(token, 0, &tp, 0, null_mut(), null_mut());
        }
        CloseHandle(token);
        ok
    }
}

fn run_hidden(exe: &str, args: &[&str]) -> bool {
    Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

fn set_hklm_string(key: &str, name: &str, val: &str) -> bool {
    let w = wide(val);
    unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            REG_SZ,
            w.as_ptr() as _,
            (w.len() * 2) as u32,
        ) == ERROR_SUCCESS
    }
}

fn quote_win_arg(arg: &str) -> String {
    if !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    for ch in arg.chars() {
        if ch == '"' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

fn run_self_elevated(args: &[&str]) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let params = args.iter().map(|a| quote_win_arg(a)).collect::<Vec<_>>().join(" ");
    let verb = wide("runas");
    let file = wide(&exe.to_string_lossy());
    let param_w = wide(&params);
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOCLOSEPROCESS;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = file.as_ptr();
    sei.lpParameters = param_w.as_ptr();
    sei.nShow = SW_HIDE;
    let mut code = 1u32;
    unsafe {
        if ShellExecuteExW(&mut sei) != 0 && !sei.hProcess.is_null() {
            WaitForSingleObject(sei.hProcess, INFINITE);
            GetExitCodeProcess(sei.hProcess, &mut code);
            CloseHandle(sei.hProcess);
        }
    }
    code == 0
}

fn apply_sync() -> bool {
    let _ = run_hidden("sc.exe", &["config", "W32Time", "start=", "demand"]);
    let _ = run_hidden("sc.exe", &["start", "W32Time"]);
    for _ in 0..10 {
        if run_hidden("w32tm.exe", &["/resync", "/force"]) {
            broadcast_time_change();
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    let ok = run_hidden("w32tm.exe", &["/resync", "/rediscover"]);
    if ok {
        broadcast_time_change();
    }
    ok
}

fn apply_auto(on: bool) -> bool {
    if on {
        let ok = set_hklm_string(W32TIME_PARAMS, "Type", "NTP");
        let _ = run_hidden("sc.exe", &["config", "W32Time", "start=", "auto"]);
        let _ = run_hidden("sc.exe", &["start", "W32Time"]);
        let _ = run_hidden("w32tm.exe", &["/config", "/syncfromflags:manual", "/update"]);
        let _ = run_hidden("w32tm.exe", &["/resync", "/nowait"]);
        ok
    } else {
        let ok = set_hklm_string(W32TIME_PARAMS, "Type", "NoSync");
        let _ = run_hidden("sc.exe", &["stop", "W32Time"]);
        let _ = run_hidden("sc.exe", &["config", "W32Time", "start=", "disabled"]);
        ok
    }
}

fn apply_ntp(host: &str) -> bool {
    if !valid_ntp_host(host) {
        return false;
    }
    let peer = format!("{host},0x9");
    let ok_reg = set_hklm_string(W32TIME_PARAMS, "NtpServer", &peer);
    let peer_arg = format!("/manualpeerlist:{peer}");
    let _ = run_hidden(
        "w32tm.exe",
        &["/config", &peer_arg, "/syncfromflags:manual", "/reliable:YES", "/update"],
    );
    if auto_time_on() == Some(true) {
        let _ = run_hidden("sc.exe", &["start", "W32Time"]);
        let _ = run_hidden("w32tm.exe", &["/resync", "/nowait"]);
    }
    ok_reg
}

fn apply_tz(id: &str) -> bool {
    if !timezones().iter().any(|(k, _)| k.eq_ignore_ascii_case(id)) {
        return false;
    }
    let ok = run_hidden("tzutil.exe", &["/s", id]);
    if ok {
        broadcast_time_change();
    }
    ok
}

fn apply_date(y: u16, m: u16, d: u16) -> bool {
    let _ = enable_privilege("SeSystemtimePrivilege");
    let mut st = local_now();
    st.wYear = y;
    st.wMonth = m;
    st.wDay = d;
    let ok = unsafe { SetLocalTime(&st) } != 0;
    if ok {
        broadcast_time_change();
    }
    ok
}

fn apply_clock(h: u16, m: u16, s: u16) -> bool {
    let _ = enable_privilege("SeSystemtimePrivilege");
    let mut st = local_now();
    st.wHour = h;
    st.wMinute = m;
    st.wSecond = s;
    st.wMilliseconds = 0;
    let ok = unsafe { SetLocalTime(&st) } != 0;
    if ok {
        broadcast_time_change();
    }
    ok
}

/// Handles elevated helper flags (`--time-sync`, `--time-auto`, `--time-ntp`, `--time-tz`, `--time-date`, `--time-clock`).
pub fn maybe_handle_cli(args: &[String]) -> Option<i32> {
    let flag = args.get(1)?.as_str();
    let val = args.get(2).map(String::as_str).unwrap_or("");
    let ok = match flag {
        "--time-sync" => apply_sync(),
        "--time-auto" => apply_auto(val == "1"),
        "--time-ntp" => apply_ntp(val),
        "--time-tz" => apply_tz(val),
        "--time-date" => parse_date(val).is_some_and(|(y, m, d)| apply_date(y, m, d)),
        "--time-clock" => parse_time(val).is_some_and(|(h, m, s)| apply_clock(h, m, s)),
        _ => return None,
    };
    Some(if ok { 0 } else { 1 })
}

pub fn set_timezone(idx: usize, done: fn(String)) {
    let Some((id, display)) = timezones().get(idx).cloned() else { return };
    std::thread::spawn(move || {
        // Standard users normally hold SeTimeZonePrivilege, so try directly first before UAC.
        let ok = if apply_tz(&id) {
            true
        } else {
            run_self_elevated(&["--time-tz", &id])
        };
        if ok {
            done(tf!("Часовой пояс: {}", "Time zone set to {}", ja: "タイムゾーン: {}", pt: "Fuso horário: {}", zh: "时区已设为 {}", display));
        } else {
            done(t!("Не удалось изменить часовой пояс", "Could not change time zone", ja: "タイムゾーンを変更できませんでした", pt: "Não foi possível alterar o fuso horário", zh: "无法更改时区").into());
        }
    });
}

pub fn set_auto_time(on: bool, done: fn(String)) {
    std::thread::spawn(move || {
        let ok = if is_elevated() {
            apply_auto(on)
        } else {
            run_self_elevated(&["--time-auto", if on { "1" } else { "0" }])
        };
        if ok {
            done(if on {
                t!("Автоматическая синхронизация времени включена", "Automatic time sync enabled", ja: "時刻の自動同期を有効にしました", pt: "Sincronização automática ativada", zh: "已开启自动时间同步").into()
            } else {
                t!("Автоматическая синхронизация времени отключена", "Automatic time sync disabled", ja: "時刻の自動同期を無効にしました", pt: "Sincronização automática desativada", zh: "已关闭自动时间同步").into()
            });
        } else {
            done(t!("Не удалось изменить синхронизацию времени (отменено)", "Could not change automatic time sync (cancelled)", ja: "自動同期を変更できませんでした", pt: "Não foi possível alterar a sincronização", zh: "无法更改自动时间同步").into());
        }
    });
}

pub fn sync_now(done: fn(String)) {
    std::thread::spawn(move || {
        let ok = if is_elevated() {
            apply_sync()
        } else {
            run_self_elevated(&["--time-sync"])
        };
        if ok {
            done(t!("Время синхронизировано", "Clock synchronized", ja: "時刻を同期しました", pt: "Relógio sincronizado", zh: "时间已同步").into());
        } else {
            done(t!("Не удалось синхронизировать время (нет сети или отменено)", "Could not sync time (offline or cancelled)", ja: "時刻を同期できませんでした", pt: "Não foi possível sincronizar o relógio", zh: "无法同步时间（离线或已取消）").into());
        }
    });
}

pub fn set_ntp_server(host: String, done: fn(String)) {
    std::thread::spawn(move || {
        let ok = if is_elevated() {
            apply_ntp(&host)
        } else {
            run_self_elevated(&["--time-ntp", &host])
        };
        if ok {
            done(tf!("Сервер времени: {}", "Time server set to {}", ja: "時刻サーバー: {}", pt: "Servidor de horário: {}", zh: "时间服务器已设为 {}", host));
        } else {
            done(t!("Не удалось изменить сервер времени", "Could not change time server", ja: "時刻サーバーを変更できませんでした", pt: "Não foi possível alterar o servidor de horário", zh: "无法更改时间服务器").into());
        }
    });
}

pub fn set_date(y: u16, m: u16, d: u16, done: fn(String)) {
    let val = format!("{y:04}-{m:02}-{d:02}");
    std::thread::spawn(move || {
        let ok = if is_elevated() {
            apply_date(y, m, d)
        } else {
            run_self_elevated(&["--time-date", &val])
        };
        if ok {
            done(tf!("Дата изменена: {}", "Date set to {}", ja: "日付を変更しました: {}", pt: "Data definida para {}", zh: "日期已设为 {}", val));
        } else {
            done(t!("Не удалось изменить дату (требуются права администратора)", "Could not change date (requires administrator)", ja: "日付を変更できませんでした", pt: "Não foi possível alterar a data", zh: "无法更改日期（需要管理员权限）").into());
        }
    });
}

pub fn set_clock(h: u16, m: u16, s: u16, done: fn(String)) {
    let val = format!("{h:02}:{m:02}:{s:02}");
    std::thread::spawn(move || {
        let ok = if is_elevated() {
            apply_clock(h, m, s)
        } else {
            run_self_elevated(&["--time-clock", &val])
        };
        if ok {
            done(tf!("Время изменено: {}", "Time set to {}", ja: "時刻を変更しました: {}", pt: "Hora definida para {}", zh: "时间已设为 {}", val));
        } else {
            done(t!("Не удалось изменить время (требуются права администратора)", "Could not change time (requires administrator)", ja: "時刻を変更できませんでした", pt: "Não foi possível alterar a hora", zh: "无法更改时间（需要管理员权限）").into());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_and_rejects_invalid_dates() {
        assert_eq!(parse_date("2026-12-26"), Some((2026, 12, 26)));
        assert_eq!(parse_date("2024/02/29"), Some((2024, 2, 29))); // leap year
        assert_eq!(parse_date("2025-02-29"), None); // not a leap year
        assert_eq!(parse_date("2026-13-01"), None);
        assert_eq!(parse_date("2026-04-31"), None);
        assert_eq!(parse_date("bad"), None);
    }

    #[test]
    fn parses_valid_and_rejects_invalid_times() {
        assert_eq!(parse_time("06:30"), Some((6, 30, 0)));
        assert_eq!(parse_time("23:59:59"), Some((23, 59, 59)));
        assert_eq!(parse_time("00:00:00"), Some((0, 0, 0)));
        assert_eq!(parse_time("24:00"), None);
        assert_eq!(parse_time("12:60"), None);
        assert_eq!(parse_time("12"), None);
    }

    #[test]
    fn validates_ntp_hosts() {
        assert!(valid_ntp_host("time.windows.com"));
        assert!(valid_ntp_host("id.pool.ntp.org"));
        assert!(!valid_ntp_host(""));
        assert!(!valid_ntp_host("time.windows.com; calc"));
        assert!(!valid_ntp_host("-bad.host"));
    }

    #[test]
    fn reads_windows_timezones_sorted() {
        let tzs = timezones();
        assert!(!tzs.is_empty());
        assert!(tzs.iter().any(|(id, _)| id == "UTC" || id == "SE Asia Standard Time"));
    }
}
