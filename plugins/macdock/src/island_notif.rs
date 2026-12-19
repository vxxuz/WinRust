//! Strict `UserNotificationListener` worker (`ADR-09` Opsi A) for Dynamic Island
//! `Tab #2 / Notifications = 1`.
//!
//! Selective adaptation from `Rover1218/PixelPerch` 1.3.0 (`src/notifications/listener.rs` &
//! `windows_settings.rs`, MIT) using `windows 0.58.0` / `edition 2021` idioms. Unpackaged Win32
//! builds stay in `NotifAccessState::NoIdentity` with zero background thread, zero polling, and
//! zero reads of `wpndatabase.db`. All notification text lives strictly in memory (`STR-I1`).

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Foundation::{EventRegistrationToken, TypedEventHandler};
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

use crate::hang::{await_winrt_op, ComGuard, WinRtWaitErr};
use crate::island_fsm::{ISLAND_MASK_NOTIFICATIONS, ISLAND_MASK_SUMMARY};
use crate::island_notif_model::{
    allowed, split_text, valid_app_id, winrt_time_to_unix_ms, Allowed, NotifAccessState, NotifItem,
    NotifStore,
};
use crate::net_model::lock_unpoisoned;
use crate::winrust_adapter::spawn_guarded;

// Unified with `crate::visual_tokens` (`v3.1.0`)
const ISLAND_TIMEOUT_NOTIF_MS: u32 = crate::visual_tokens::ISLAND_TIMEOUT_NOTIF_MS;
const POLL_MS: u64 = 3_000;
const SETTINGS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";

/// Returns `true` only when the current process runs with a signed Windows package identity.
pub fn has_package_identity() -> bool {
    let mut len = 0u32;
    // SAFETY: `len == 0` with `PWSTR::null()` queries required length without writing to memory.
    unsafe { GetCurrentPackageFullName(&mut len, PWSTR::null()) == ERROR_INSUFFICIENT_BUFFER }
}

/// Snapshot copied onto the UI thread for `Tab #2 / Notifications = 1`.
#[derive(Clone, Debug, Default)]
pub struct NotifSnapshot {
    pub state: NotifAccessState,
    pub store: NotifStore,
    /// `true` when the latest WinRT notification call hit the 3 s `ADR-001` timeout (`M-D4`).
    pub timed_out: bool,
}

enum Cmd {
    Active(bool),
    Refresh,
    Dismiss(u32),
    DismissAll,
    Stop,
}

/// Non-blocking UI-thread handle to the optional `island-notif` worker.
pub struct NotifService {
    packaged: bool,
    shared: Arc<Mutex<NotifSnapshot>>,
    cmd: Option<Sender<Cmd>>,
    active: bool,
}

impl NotifService {
    /// Creates the service; spawns zero threads when running unpackaged (`NoIdentity`).
    pub fn new() -> Self {
        let packaged = has_package_identity();
        let initial_state = if packaged {
            NotifAccessState::Pending
        } else {
            NotifAccessState::NoIdentity
        };
        let mut svc = Self {
            packaged,
            shared: Arc::new(Mutex::new(NotifSnapshot {
                state: initial_state,
                store: NotifStore::default(),
                timed_out: false,
            })),
            cmd: None,
            active: false,
        };
        if packaged {
            svc.start_worker();
        }
        svc
    }

    /// Updates whether the Notifications tab is currently visible (controls fallback poll).
    pub fn set_active(&mut self, on: bool) {
        self.active = on;
        if let Some(tx) = self.cmd.as_ref() {
            let _ = tx.send(Cmd::Active(on));
        }
    }

    /// Retries access request on reopen when a packaged process previously saw `Unspecified` or timed out.
    pub fn retry_if_unspecified(&mut self) {
        if !self.packaged {
            return;
        }
        let need_retry = {
            let snap = lock_unpoisoned(&self.shared);
            snap.state == NotifAccessState::Unspecified || snap.timed_out
        };
        if need_retry {
            self.retry();
        }
    }

    /// Explicit retry triggered by `M-D4` Timeout `"Retry"` CTA.
    pub fn retry(&mut self) {
        if !self.packaged {
            return;
        }
        self.stop_worker();
        {
            let mut snap = lock_unpoisoned(&self.shared);
            snap.state = NotifAccessState::Pending;
            snap.timed_out = false;
            snap.store.clear();
        }
        self.start_worker();
        notify_ui();
    }

    /// Dismisses a single notification in memory and on `UserNotificationListener`.
    pub fn dismiss(&mut self, id: u32) {
        if !self.packaged {
            return;
        }
        lock_unpoisoned(&self.shared).store.remove(id);
        if let Some(tx) = self.cmd.as_ref() {
            let _ = tx.send(Cmd::Dismiss(id));
        }
    }

    /// Clears all notifications in memory and on `UserNotificationListener`.
    pub fn clear_all(&mut self) {
        if !self.packaged {
            return;
        }
        lock_unpoisoned(&self.shared).store.clear();
        if let Some(tx) = self.cmd.as_ref() {
            let _ = tx.send(Cmd::DismissAll);
        }
    }

    /// Clones the current notification state and bounded store.
    pub fn snapshot(&self) -> NotifSnapshot {
        lock_unpoisoned(&self.shared).clone()
    }

    /// Returns `0` when `NoIdentity`, `Pending`, `Denied`, or `Unspecified`.
    pub fn unread_count(&self) -> u32 {
        let snap = lock_unpoisoned(&self.shared);
        if snap.state == NotifAccessState::Allowed {
            snap.store.len() as u32
        } else {
            0
        }
    }

    /// Signals the worker to exit without blocking the UI thread.
    pub fn shutdown(&mut self) {
        self.stop_worker();
    }

    fn start_worker(&mut self) {
        if !self.packaged || self.cmd.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let refresh_tx = tx.clone();
        let shared = Arc::clone(&self.shared);
        let initial_active = self.active;
        self.cmd = Some(tx);
        spawn_guarded(
            "island-notif",
            AssertUnwindSafe(move || run_worker(shared, rx, refresh_tx, initial_active)),
        );
    }

    fn stop_worker(&mut self) {
        if let Some(tx) = self.cmd.take() {
            let _ = tx.send(Cmd::Stop);
        }
    }
}

impl Drop for NotifService {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

struct ListenerTokenGuard<'a> {
    listener: &'a UserNotificationListener,
    token: Option<EventRegistrationToken>,
}

impl Drop for ListenerTokenGuard<'_> {
    fn drop(&mut self) {
        if let Some(tok) = self.token.take() {
            let _ = self.listener.RemoveNotificationChanged(tok);
        }
    }
}

fn set_terminal_state(shared: &Mutex<NotifSnapshot>, state: NotifAccessState, timed_out: bool) {
    {
        let mut snap = lock_unpoisoned(shared);
        snap.state = state;
        snap.timed_out = timed_out;
        snap.store.clear();
    }
    notify_ui();
}

struct NotifWake {
    pending: AtomicBool,
    tx: Mutex<Sender<Cmd>>,
}

impl NotifWake {
    fn new(tx: Sender<Cmd>) -> Arc<Self> {
        Arc::new(Self {
            pending: AtomicBool::new(false),
            tx: Mutex::new(tx),
        })
    }

    fn trigger(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            let _ = lock_unpoisoned(&self.tx).send(Cmd::Refresh);
        }
    }

    fn clear_pending(&self) {
        self.pending.store(false, Ordering::Release);
    }
}

fn run_worker(
    shared: Arc<Mutex<NotifSnapshot>>,
    rx: Receiver<Cmd>,
    refresh_tx: Sender<Cmd>,
    initial_active: bool,
) {
    let _com = ComGuard::init_mta();
    let Ok(listener) = UserNotificationListener::Current() else {
        set_terminal_state(&shared, NotifAccessState::Unspecified, false);
        return;
    };
    let Ok(op) = listener.RequestAccessAsync() else {
        set_terminal_state(&shared, NotifAccessState::Unspecified, false);
        return;
    };
    let status = match await_winrt_op(&op, ISLAND_TIMEOUT_NOTIF_MS) {
        Ok(s) => s,
        Err(WinRtWaitErr::TimedOut) => {
            set_terminal_state(&shared, NotifAccessState::Unspecified, true);
            return;
        }
        Err(WinRtWaitErr::Failed(_)) => {
            set_terminal_state(&shared, NotifAccessState::Unspecified, false);
            return;
        }
    };
    if status == UserNotificationListenerAccessStatus::Denied {
        set_terminal_state(&shared, NotifAccessState::Denied, false);
        return;
    }
    if status != UserNotificationListenerAccessStatus::Allowed {
        set_terminal_state(&shared, NotifAccessState::Unspecified, false);
        return;
    }

    {
        let mut snap = lock_unpoisoned(&shared);
        snap.state = NotifAccessState::Allowed;
        snap.timed_out = false;
    }
    notify_ui();

    let wake = NotifWake::new(refresh_tx);
    let wake_cb = Arc::clone(&wake);
    let handler = TypedEventHandler::new(move |_, _| {
        wake_cb.trigger();
        Ok(())
    });
    let guard = ListenerTokenGuard {
        listener: &listener,
        token: listener.NotificationChanged(&handler).ok(),
    };
    let has_events = guard.token.is_some();

    let mut active = initial_active;
    let mut last_digest = 0u64;
    sync_notifications(&listener, &shared, &mut last_digest);

    while let Some(cmd) = next_cmd(&rx, (active && !has_events).then_some(Duration::from_millis(POLL_MS))) {
        match cmd {
            Cmd::Active(on) => {
                active = on;
                if !on {
                    continue;
                }
            }
            Cmd::Dismiss(id) => {
                let _ = listener.RemoveNotification(id);
            }
            Cmd::DismissAll => {
                let _ = listener.ClearNotifications();
            }
            Cmd::Refresh => {
                wake.clear_pending();
            }
            Cmd::Stop => {}
        }
        sync_notifications(&listener, &shared, &mut last_digest);
    }
    drop(guard);
}

fn next_cmd(rx: &Receiver<Cmd>, wait: Option<Duration>) -> Option<Cmd> {
    let got = match wait {
        Some(w) => rx.recv_timeout(w),
        None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
    };
    match got {
        Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => None,
        Ok(cmd) => Some(cmd),
        Err(RecvTimeoutError::Timeout) => Some(Cmd::Refresh),
    }
}

fn sync_notifications(
    listener: &UserNotificationListener,
    shared: &Mutex<NotifSnapshot>,
    last_digest: &mut u64,
) {
    let Ok(op) = listener.GetNotificationsAsync(NotificationKinds::Toast) else {
        return;
    };
    let list = match await_winrt_op(&op, ISLAND_TIMEOUT_NOTIF_MS) {
        Ok(l) => l,
        Err(WinRtWaitErr::TimedOut) => {
            lock_unpoisoned(shared).timed_out = true;
            notify_ui();
            return;
        }
        Err(WinRtWaitErr::Failed(_)) => return,
    };
    let mut store = NotifStore::default();
    let mut ids = HashSet::new();
    for notif in list {
        if let Some(item) = to_item(&notif) {
            if settings_allowed(&item.aumid) == Allowed::Nothing {
                continue;
            }
            ids.insert(item.id);
            store.upsert(item);
        }
    }
    store.sync(&ids);
    let h = digest_items(&store.items);
    let cleared_timeout = {
        let mut snap = lock_unpoisoned(shared);
        let was_to = snap.timed_out;
        snap.timed_out = false;
        was_to
    };
    if h != *last_digest || cleared_timeout {
        *last_digest = h;
        let mut snap = lock_unpoisoned(shared);
        snap.state = NotifAccessState::Allowed;
        snap.timed_out = false;
        snap.store = store;
        drop(snap);
        notify_ui();
    }
}

fn to_item(notif: &UserNotification) -> Option<NotifItem> {
    let info = notif.AppInfo().ok()?;
    let app = info
        .DisplayInfo()
        .and_then(|d| d.DisplayName())
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let aumid = info
        .AppUserModelId()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let lines: Vec<String> = notif
        .Notification()
        .ok()?
        .Visual()
        .ok()?
        .GetBinding(&KnownNotificationBindings::ToastGeneric().ok()?)
        .and_then(|b| b.GetTextElements())
        .map(|els| {
            els.into_iter()
                .filter_map(|t| t.Text().ok())
                .map(|s| s.to_string_lossy())
                .collect()
        })
        .unwrap_or_default();
    let (title, body) = split_text(&lines);
    let at_ms = winrt_time_to_unix_ms(notif.CreationTime().ok()?.UniversalTime);
    Some(NotifItem {
        id: notif.Id().ok()?,
        aumid,
        app,
        title,
        body,
        at_ms,
    })
}

fn digest_items(items: &[NotifItem]) -> u64 {
    let mut h = DefaultHasher::new();
    for item in items {
        (item.id, &item.aumid, &item.app, &item.title, &item.body, item.at_ms).hash(&mut h);
    }
    h.finish().max(1)
}

fn read_hkcu_dword(subkey: &HSTRING, value: PCWSTR) -> Option<u32> {
    let mut out = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: Read-only `RegGetValueW` with `RRF_RT_REG_DWORD` writes at most 4 bytes into `out`.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            value,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut out as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    status.is_ok().then_some(out)
}

fn settings_allowed(aumid: &str) -> Allowed {
    let root = HSTRING::from(SETTINGS_KEY);
    let all = read_hkcu_dword(&root, w!("NOC_GLOBAL_SETTING_TOASTS_ENABLED"));
    if !valid_app_id(aumid) {
        return allowed(all, None, None);
    }
    let key = HSTRING::from(format!("{SETTINGS_KEY}\\{aumid}"));
    allowed(
        all,
        read_hkcu_dword(&key, w!("Enabled")),
        read_hkcu_dword(&key, w!("ShowBanner")),
    )
}

fn notify_ui() {
    crate::island::notify_data(ISLAND_MASK_NOTIFICATIONS | ISLAND_MASK_SUMMARY);
}
