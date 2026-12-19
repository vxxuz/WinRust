//! Pure-Rust notification access state, bounded in-memory store, Windows settings filter,
//! and strict AUMID validator for Dynamic Island `Tab #2 / Notifications = 1` (`ADR-09` Opsi A).
//!
//! Selective logic adaptation from `Rover1218/PixelPerch` 1.3.0
//! (`src/notifications/{store,windows_settings,listener}.rs`, MIT). All notification content
//! stays strictly in memory (`STR-I1`: zero disk persistence, zero logging).

use std::collections::HashSet;

/// Maximum notifications retained in memory at once.
pub const MAX_NOTIF_ITEMS: usize = 100;
/// Maximum Unicode scalar values kept in a notification title.
pub const MAX_TITLE_CHARS: usize = 160;
/// Maximum Unicode scalar values kept in a notification body.
pub const MAX_BODY_CHARS: usize = 512;
/// Maximum byte length accepted for an `AppUserModelId` registry subkey lookup (`STR-S1`).
pub const MAX_APP_ID_LEN: usize = 256;
/// 100-nanosecond ticks between `1601-01-01` (WinRT `DateTime`) and `1970-01-01` (Unix).
pub const EPOCH_DIFF_TICKS: i64 = 116_444_736_000_000_000;

/// Access state of `UserNotificationListener` (`ADR-09` Opsi A).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NotifAccessState {
    /// Unpackaged Win32 process (default): zero listener thread, zero polling.
    #[default]
    NoIdentity,
    /// `RequestAccessAsync` is in flight on the MTA worker.
    Pending,
    /// Listener access granted by Windows.
    Allowed,
    /// Listener access denied by the user or policy.
    Denied,
    /// `Unspecified` or WinRT/COM initialization failure; worker exits cleanly.
    Unspecified,
}

/// Effective Windows per-app notification permission read from `HKCU` (read-only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Allowed {
    /// Disabled globally or for this app: hidden from the tab.
    Nothing,
    /// Banners off: still shown in the tab.
    ListOnly,
    /// Full toast/banner permission.
    Banner,
}

/// Resolves Windows' registry DWORDs (`None` means enabled, matching Windows semantics).
pub const fn allowed(all: Option<u32>, app: Option<u32>, banner: Option<u32>) -> Allowed {
    if matches!(all, Some(0)) || matches!(app, Some(0)) {
        Allowed::Nothing
    } else if matches!(banner, Some(0)) {
        Allowed::ListOnly
    } else {
        Allowed::Banner
    }
}

/// One in-memory toast notification. Never serialized to disk or written to logs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotifItem {
    pub id: u32,
    pub aumid: String,
    pub app: String,
    pub title: String,
    pub body: String,
    pub at_ms: i64,
}

/// Truncates `s` to at most `max_chars` Unicode scalar values without splitting UTF-8 codepoints.
pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        s.chars().take(max_chars).collect()
    }
}

/// Bounded, RAM-only store of active notifications (`<= MAX_NOTIF_ITEMS`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotifStore {
    pub items: Vec<NotifItem>,
}

impl NotifStore {
    /// Inserts or updates an item (truncating title/body and enforcing [`MAX_NOTIF_ITEMS`]).
    /// Returns `true` when a previously unseen `id` is inserted and retained.
    pub fn upsert(&mut self, mut n: NotifItem) -> bool {
        n.title = truncate_chars(&n.title, MAX_TITLE_CHARS);
        n.body = truncate_chars(&n.body, MAX_BODY_CHARS);
        if let Some(existing) = self.items.iter_mut().find(|i| i.id == n.id) {
            *existing = n;
            return false;
        }
        let inserted_id = n.id;
        self.items.push(n);
        if self.items.len() > MAX_NOTIF_ITEMS {
            self.items
                .sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then_with(|| b.id.cmp(&a.id)));
            self.items.truncate(MAX_NOTIF_ITEMS);
        }
        self.items.iter().any(|i| i.id == inserted_id)
    }

    /// Removes the notification with `id`, if present.
    pub fn remove(&mut self, id: u32) {
        self.items.retain(|i| i.id != id);
    }

    /// Clears all notifications and returns the removed IDs.
    pub fn clear(&mut self) -> Vec<u32> {
        self.items.drain(..).map(|i| i.id).collect()
    }

    /// Groups items by app display name, newest first within each group, groups ordered by newest item.
    pub fn grouped(&self) -> Vec<(String, Vec<&NotifItem>)> {
        let mut sorted: Vec<&NotifItem> = self.items.iter().collect();
        sorted.sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then_with(|| b.id.cmp(&a.id)));
        let mut out: Vec<(String, Vec<&NotifItem>)> = Vec::new();
        for item in sorted {
            match out.iter_mut().find(|(app, _)| *app == item.app) {
                Some((_, group)) => group.push(item),
                None => out.push((item.app.clone(), vec![item])),
            }
        }
        out
    }

    /// Drops items whose IDs are no longer in `current_ids`.
    pub fn sync(&mut self, current_ids: &HashSet<u32>) {
        self.items.retain(|i| current_ids.contains(&i.id));
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Returns a copy of `muted` with `app` appended if not already present (ASCII case-insensitive).
pub fn muted_with(muted: &[String], app: &str) -> Vec<String> {
    let mut out = muted.to_vec();
    if !is_muted(app, muted) {
        out.push(app.to_string());
    }
    out
}

/// Returns `true` when `app` matches an entry in `muted` (ASCII case-insensitive, exact match).
pub fn is_muted(app: &str, muted: &[String]) -> bool {
    muted.iter().any(|m| m.eq_ignore_ascii_case(app))
}

/// Strictly validates an AUMID before appending it to the read-only `HKCU` settings path (`STR-S1`).
///
/// Rejects empty strings, `len > 256`, leading/trailing whitespace or `\`, `..`, `\\`, NUL,
/// control characters, and `" < > | * ? / %`.
pub fn valid_app_id(aumid: &str) -> bool {
    if aumid.is_empty() || aumid.len() > MAX_APP_ID_LEN {
        return false;
    }
    if aumid.trim() != aumid || aumid.starts_with('\\') || aumid.ends_with('\\') {
        return false;
    }
    if aumid.contains("..") || aumid.contains("\\\\") {
        return false;
    }
    !aumid.chars().any(|c| {
        c == '\0' || c.is_control() || matches!(c, '"' | '<' | '>' | '|' | '*' | '?' | '/' | '%')
    })
}

/// Converts a WinRT `DateTime.UniversalTime` (100 ns since 1601) to Unix milliseconds.
pub const fn winrt_time_to_unix_ms(universal: i64) -> i64 {
    universal.saturating_sub(EPOCH_DIFF_TICKS) / 10_000
}

/// Splits a toast's adaptive text lines into `(title, body)`, truncated to store bounds.
pub fn split_text(lines: &[String]) -> (String, String) {
    let mut it = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty());
    let title = truncate_chars(it.next().unwrap_or_default(), MAX_TITLE_CHARS);
    let body = truncate_chars(&it.collect::<Vec<_>>().join("\n"), MAX_BODY_CHARS);
    (title, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u32, app: &str, at_ms: i64) -> NotifItem {
        NotifItem {
            id,
            aumid: format!("Example.{app}!App"),
            app: app.into(),
            title: format!("Title {id}"),
            body: format!("Body {id}"),
            at_ms,
        }
    }

    #[test]
    fn store_enforces_cap_and_char_truncation() {
        let mut s = NotifStore::default();
        for i in 0..120u32 {
            assert!(s.upsert(item(i, "App", i as i64 * 10)));
        }
        assert_eq!(s.len(), MAX_NOTIF_ITEMS);
        assert!(s.items.iter().all(|i| i.id >= 20));
        // Inserting an item older than all retained entries does not exceed cap.
        assert!(!s.upsert(item(999, "App", 0)));
        assert_eq!(s.len(), MAX_NOTIF_ITEMS);

        let long = NotifItem {
            id: 500,
            aumid: "Example.App!App".into(),
            app: "App".into(),
            title: "é".repeat(250),
            body: "中".repeat(700),
            at_ms: 9_999,
        };
        assert!(s.upsert(long));
        let stored = s.items.iter().find(|i| i.id == 500).unwrap();
        assert_eq!(stored.title.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(stored.body.chars().count(), MAX_BODY_CHARS);
    }

    #[test]
    fn store_upsert_remove_clear_grouped_sync_and_mute() {
        let mut s = NotifStore::default();
        assert!(s.upsert(item(1, "Mail", 10)));
        assert!(!s.upsert(item(1, "Mail", 10)));
        assert!(s.upsert(item(2, "Chat", 30)));
        assert!(s.upsert(item(3, "Mail", 20)));
        let g = s.grouped();
        assert_eq!(g.iter().map(|(a, _)| a.as_str()).collect::<Vec<_>>(), ["Chat", "Mail"]);
        assert_eq!(g[1].1.iter().map(|i| i.id).collect::<Vec<_>>(), [3, 1]);

        s.remove(3);
        assert_eq!(s.len(), 2);
        s.sync(&HashSet::from([2]));
        assert_eq!(s.items.iter().map(|i| i.id).collect::<Vec<_>>(), [2]);
        assert_eq!(s.clear(), vec![2]);
        assert!(s.is_empty());

        let m = muted_with(&["Mail".into()], "mail");
        assert_eq!(m, ["Mail"]);
        let m = muted_with(&m, "Calendar");
        assert!(is_muted("CALENDAR", &m));
        assert!(!is_muted("Mail Beta", &m));
    }

    #[test]
    fn allowed_matrix_matches_windows_semantics() {
        assert_eq!(allowed(None, None, None), Allowed::Banner);
        assert_eq!(allowed(Some(1), Some(1), Some(1)), Allowed::Banner);
        assert_eq!(allowed(None, None, Some(0)), Allowed::ListOnly);
        assert_eq!(allowed(None, Some(0), Some(1)), Allowed::Nothing);
        assert_eq!(allowed(Some(0), Some(1), Some(1)), Allowed::Nothing);
    }

    #[test]
    fn valid_app_id_rejects_traversal_and_illegal_chars() {
        assert!(valid_app_id("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"));
        assert!(valid_app_id("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\notepad.exe"));
        assert!(valid_app_id(&"a".repeat(MAX_APP_ID_LEN)));
        for bad in [
            "",
            " leading",
            "trailing ",
            "\\leading",
            "trailing\\",
            "a..b",
            "a\\\\b",
            "a\0b",
            "a\nb",
            "a\tb",
            "a\"b",
            "a<b",
            "a>b",
            "a|b",
            "a*b",
            "a?b",
            "a/b",
            "a%b",
        ] {
            assert!(!valid_app_id(bad), "expected reject for {bad:?}");
        }
        assert!(!valid_app_id(&"a".repeat(MAX_APP_ID_LEN + 1)));
    }

    #[test]
    fn time_and_split_text_work() {
        assert_eq!(winrt_time_to_unix_ms(EPOCH_DIFF_TICKS), 0);
        assert_eq!(winrt_time_to_unix_ms(EPOCH_DIFF_TICKS + 15_000), 1);
        let lines = ["  Hello ".into(), String::new(), "Line 1".into(), "Line 2".into()];
        assert_eq!(split_text(&lines), ("Hello".into(), "Line 1\nLine 2".into()));
        assert_eq!(split_text(&[]), (String::new(), String::new()));
        assert_eq!(NotifAccessState::default(), NotifAccessState::NoIdentity);
    }
}
