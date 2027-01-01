//! Hide in Tray: keeps running apps reachable by hiding their top-level windows.
//!
//! The app process stays alive (and its own tray icon, if any, keeps working); MacDock tracks
//! the hidden windows so the Dock / menu bar and Dynamic Island can restore them without
//! restarting the application. State is RAM-only and pruned whenever a window disappears or
//! becomes visible again.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, ShowWindow, ShowWindowAsync,
    SW_HIDE, SW_RESTORE, SW_SHOW,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayAppEntry {
    pub key: String,
    pub name: String,
    pub title: String,
    pub pid: u32,
    pub hwnds: Vec<isize>,
}

fn store() -> &'static Mutex<Vec<TrayAppEntry>> {
    static STORE: OnceLock<Mutex<Vec<TrayAppEntry>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Vec::new()))
}

static PRIMARY_DOCK: AtomicIsize = AtomicIsize::new(0);

pub fn set_primary_dock(hwnd: HWND) {
    PRIMARY_DOCK.store(hwnd.0 as isize, Ordering::Release);
}

fn lock_store() -> std::sync::MutexGuard<'static, Vec<TrayAppEntry>> {
    store().lock().unwrap_or_else(|e| e.into_inner())
}

fn prune_with(
    list: &mut Vec<TrayAppEntry>,
    alive: impl Fn(isize) -> bool,
    visible: impl Fn(isize) -> bool,
) -> bool {
    let before = list.len();
    list.retain(|entry| {
        let mut any_alive = false;
        for &h in &entry.hwnds {
            if alive(h) {
                any_alive = true;
                // Restored externally (e.g. the app's own tray icon): no longer ours to hold.
                if visible(h) {
                    return false;
                }
            }
        }
        any_alive
    });
    list.len() != before
}

/// Removes entries whose windows are gone or were restored by the app itself.
pub fn prune() -> bool {
    let mut list = lock_store();
    prune_with(
        &mut list,
        |h| unsafe { IsWindow(HWND(h as *mut _)).as_bool() },
        |h| unsafe { IsWindowVisible(HWND(h as *mut _)).as_bool() },
    )
}

fn notify_changed() {
    let h = PRIMARY_DOCK.load(Ordering::Acquire);
    if h != 0 {
        crate::push(crate::Ev::Dock(
            HWND(h as *mut _),
            crate::dock::DockEv::Refresh,
        ));
    }
    crate::island::notify_data(crate::island_fsm::ISLAND_MASK_NOTIFICATIONS | crate::island_fsm::ISLAND_MASK_SUMMARY);
}

fn is_own_or_shell_window(hwnd: HWND) -> bool {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 || pid == std::process::id() {
        return true;
    }
    let mut cls = [0u16; 64];
    let n = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd, &mut cls) } as usize;
    let class = String::from_utf16_lossy(&cls[..n]);
    matches!(
        class.as_str(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
    )
}

/// True when the app has at least one real top-level window that can be hidden to the tray.
pub fn supports_hide(hwnds: &[isize]) -> bool {
    hwnds.iter().any(|&h| {
        let hwnd = HWND(h as *mut _);
        unsafe {
            IsWindow(hwnd).as_bool()
                && IsWindowVisible(hwnd).as_bool()
                && !is_own_or_shell_window(hwnd)
        }
    })
}

/// Hides every visible window of an app and records it in the tray list.
/// Returns `false` when no hideable window was present.
pub fn hide_app(
    key: &str,
    name: &str,
    title: &str,
    pid: u32,
    hwnds: &[isize],
) -> bool {
    let mut hidden = Vec::new();
    for &h in hwnds {
        let hwnd = HWND(h as *mut _);
        unsafe {
            if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
                continue;
            }
            if is_own_or_shell_window(hwnd) {
                continue;
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            hidden.push(h);
        }
    }
    if hidden.is_empty() {
        return false;
    }
    {
        let mut list = lock_store();
        let key = if let Some(existing) = list
            .iter()
            .find(|e| e.key == key || e.hwnds.iter().any(|h| hidden.contains(h)))
        {
            existing.key.clone()
        } else {
            key.to_string()
        };
        list.retain(|e| e.key != key && !e.hwnds.iter().any(|h| hidden.contains(h)));
        list.insert(
            0,
            TrayAppEntry {
                key,
                name: name.to_string(),
                title: title.to_string(),
                pid,
                hwnds: hidden,
            },
        );
    }
    notify_changed();
    true
}

fn show_hidden_window(hwnd: HWND) {
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
    }
}

/// Restores an app's hidden windows and brings the first one to the foreground.
pub fn restore_app(key: &str) -> bool {
    let entry = {
        let mut list = lock_store();
        let Some(pos) = list.iter().position(|e| e.key == key) else {
            return false;
        };
        list.remove(pos)
    };
    let mut front = None;
    for &h in &entry.hwnds {
        let hwnd = HWND(h as *mut _);
        if unsafe { IsWindow(hwnd).as_bool() } {
            show_hidden_window(hwnd);
            if front.is_none() {
                front = Some(hwnd);
            }
        }
    }
    if let Some(h) = front {
        crate::shell::activate(h);
    }
    notify_changed();
    front.is_some()
}

/// Restores the app at `idx` in the current snapshot.
pub fn restore_index(idx: usize) -> bool {
    let key = snapshot().get(idx).map(|e| e.key.clone());
    key.is_some_and(|k| restore_app(&k))
}

/// Restores every hidden app and clears the tray list.
pub fn restore_all() -> usize {
    let entries = {
        let mut list = lock_store();
        std::mem::take(&mut *list)
    };
    let mut restored = 0usize;
    let mut front = None;
    for entry in &entries {
        let mut any = false;
        for &h in &entry.hwnds {
            let hwnd = HWND(h as *mut _);
            if unsafe { IsWindow(hwnd).as_bool() } {
                show_hidden_window(hwnd);
                any = true;
                if front.is_none() {
                    front = Some(hwnd);
                }
            }
        }
        if any {
            restored += 1;
        }
    }
    if let Some(h) = front {
        crate::shell::activate(h);
    }
    if restored > 0 {
        notify_changed();
    }
    restored
}

/// Snapshot of apps hidden in the tray, pruned of closed/restored windows.
pub fn snapshot() -> Vec<TrayAppEntry> {
    let mut list = lock_store();
    prune_with(
        &mut list,
        |h| unsafe { IsWindow(HWND(h as *mut _)).as_bool() },
        |h| unsafe { IsWindowVisible(HWND(h as *mut _)).as_bool() },
    );
    list.clone()
}

pub fn count() -> usize {
    snapshot().len()
}

pub fn contains(key: &str) -> bool {
    snapshot().iter().any(|e| e.key == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, hwnds: &[isize]) -> TrayAppEntry {
        TrayAppEntry {
            key: key.into(),
            name: key.into(),
            title: String::new(),
            pid: 1,
            hwnds: hwnds.to_vec(),
        }
    }

    #[test]
    fn prune_drops_closed_and_externally_restored_entries() {
        let mut list = vec![entry("a", &[1]), entry("b", &[2]), entry("c", &[3, 4])];
        // 1 closed; 2 still hidden; 3 gone and 4 still hidden; none visible -> pruned only closed.
        let changed = prune_with(&mut list, |h| h != 1 && h != 3, |_| false);
        assert!(changed);
        assert_eq!(list.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), ["b", "c"]);
        // 4 becomes visible (app restored itself) -> c dropped.
        let changed = prune_with(&mut list, |_| true, |h| h == 4);
        assert!(changed);
        assert_eq!(list.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn prune_keeps_hidden_entries() {
        let mut list = vec![entry("a", &[10])];
        assert!(!prune_with(&mut list, |_| true, |_| false));
        assert_eq!(list.len(), 1);
    }
}
