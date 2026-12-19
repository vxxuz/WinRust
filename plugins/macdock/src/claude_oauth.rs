//! Compile-time gated Claude OAuth client (`SEC-06`) & shared HTTPS WinHTTP transport.
//!
//! In default WinRust builds (`claude-usage` feature OFF), all code referencing local Claude
//! credential files and Anthropic OAuth endpoints is compiled out completely.

use std::ffi::c_void;
use std::path::Path;

use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

pub struct Window {
    pub label: &'static str,
    pub window_min: i64,
    pub used: f64,
    pub resets_at: i64,
}

#[cfg(not(feature = "claude-usage"))]
pub fn fetch(_home: &Path, _now: i64) -> Result<Vec<Window>, String> {
    Err("Claude OAuth usage is disabled in WinRust builds.".into())
}

#[cfg(feature = "claude-usage")]
pub fn fetch(home: &Path, now: i64) -> Result<Vec<Window>, String> {
    use serde_json::Value;
    let creds = std::fs::read_to_string(home.join(".claude").join(".credentials.json"))
        .map_err(|_| crate::i18n::t("no Claude Code login").to_string())?;
    let v: Value = serde_json::from_str(&creds).map_err(|_| crate::i18n::t("unreadable credentials").to_string())?;
    let o = &v["claudeAiOauth"];
    let token = o["accessToken"].as_str().ok_or(crate::i18n::t("no OAuth token (API key login?)"))?;
    if o["expiresAt"].as_i64().is_some_and(|ms| ms / 1000 <= now) {
        return Err(crate::i18n::t("login expired; open Claude Code to renew it").into());
    }
    let (status, body) = get(
        "api.anthropic.com",
        "/api/oauth/usage",
        &format!("Authorization: Bearer {token}\r\nanthropic-beta: oauth-2025-04-20\r\nAccept: application/json"),
    )?;
    if status == 401 || status == 403 {
        return Err(crate::i18n::t("login rejected; open Claude Code to renew it").into());
    }
    if status == 429 {
        return Err(crate::i18n::t("rate limited, retrying later").into());
    }
    if status != 200 {
        return Err(crate::i18n::fmt!("usage endpoint answered {status}", "用量服务返回状态码 {status}"));
    }
    parse(&body)
}

#[cfg(feature = "claude-usage")]
pub fn parse(body: &str) -> Result<Vec<Window>, String> {
    use serde_json::Value;
    let v: Value = serde_json::from_str(body).map_err(|_| crate::i18n::t("unexpected answer").to_string())?;
    let mut out = Vec::new();
    for (key, label, min) in [
        ("five_hour", "5-hour", 300),
        ("seven_day", "Weekly", 10080),
        ("seven_day_opus", "Weekly Opus", 10080),
        ("seven_day_sonnet", "Weekly Sonnet", 10080),
    ] {
        let w = &v[key];
        if let Some(used) = w["utilization"].as_f64() {
            let resets_at = w["resets_at"].as_str().and_then(crate::ai_usage::parse_iso).unwrap_or(0);
            out.push(Window { label, window_min: min, used, resets_at });
        }
    }
    if out.is_empty() {
        return Err(crate::i18n::t("no limits in the answer").into());
    }
    Ok(out)
}

struct H(*mut c_void);
impl Drop for H {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// HTTPS GET with WinHTTP (system proxy settings, 10 s timeouts). Returns (status, body).
pub(crate) fn get(host: &str, path: &str, headers: &str) -> Result<(u32, String), String> {
    let (status, body) = get_bytes(host, path, headers, 1 << 20)?;
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}

/// The same GET, the body as bytes and at most `limit` of them.
pub(crate) fn get_bytes(host: &str, path: &str, headers: &str, limit: usize) -> Result<(u32, Vec<u8>), String> {
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (host_w, path_w) = (wide(host), wide(path));
    let hdr: Vec<u16> = headers.encode_utf16().collect();
    unsafe {
        let s = H(WinHttpOpen(w!("MacDock"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if s.0.is_null() {
            return Err(crate::i18n::t("network unavailable").into());
        }
        let _ = WinHttpSetTimeouts(s.0, 10_000, 10_000, 10_000, 10_000);
        let c = H(WinHttpConnect(s.0, PCWSTR(host_w.as_ptr()), 443, 0));
        if c.0.is_null() {
            return Err(crate::i18n::fmt!("can't reach {host}", "无法连接 {host}"));
        }
        let r = H(WinHttpOpenRequest(c.0, w!("GET"), PCWSTR(path_w.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if r.0.is_null() {
            return Err(crate::i18n::t("request failed").into());
        }
        WinHttpSendRequest(r.0, Some(&hdr), None, 0, 0, 0).map_err(|_| crate::i18n::t("offline").to_string())?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|_| crate::i18n::t("no answer").to_string())?;
        let mut status = 0u32;
        let mut len = 4u32;
        WinHttpQueryHeaders(
            r.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(|_| crate::i18n::t("bad answer").to_string())?;
        let mut body = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut n = 0u32;
            if WinHttpReadData(r.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut n).is_err() {
                return Err(crate::i18n::t("the download broke off").into());
            }
            if n == 0 {
                break;
            }
            body.extend_from_slice(&buf[..n as usize]);
            if body.len() > limit {
                return Err(crate::i18n::t("answer too large").into());
            }
        }
        Ok((status, body))
    }
}
