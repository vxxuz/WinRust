//! Unified event-driven GSMTC media service (`island-media`) shared across Dynamic Island
//! `Tab #1 / Music = 0`, Control Center (`fly_cc.rs`), and Desktop Widgets (`widget_data.rs`).
//!
//! Selective adaptation from `Rover1218/PixelPerch` 1.3.0 (`src/music/session.rs`, MIT) using
//! `windows 0.58.0` / `edition 2021` idioms (bounded `await_winrt_op`, `EventRegistrationToken` removal on `Drop`,
//! single-worker `mpsc::recv_timeout` late-art retry with zero per-click thread spawning, and
//! `u64` `<= 4 MiB` thumbnail validation before narrowing to `u32`).

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use windows::core::Interface;
use windows::Foundation::{EventRegistrationToken, IAsyncOperation, TypedEventHandler};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionMediaProperties as MediaProperties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, GetTickCount64};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::flyout::WM_FLY_DATA;
use crate::hang::{await_winrt_op, ComGuard, WinRtWaitErr};
use crate::island_fsm::{ISLAND_MASK_MUSIC, ISLAND_MASK_SUMMARY};
use crate::island_media_model::{
    art_retry_due, artist_and_album, choose_art, pick_session, seek_target_ticks, valid_art_size,
    MediaMeta, MusicAction, SessionState, ART_RETRIES, ART_RETRY_MS, MAX_ART_BYTES, TICKS_PER_MS,
};
use crate::net_model::lock_unpoisoned;
use crate::winrust_adapter::spawn_guarded;

// Unified with `crate::visual_tokens` (`v3.1.0`)
const ISLAND_TIMEOUT_MEDIA_MS: u32 = crate::visual_tokens::ISLAND_TIMEOUT_MEDIA_MS;
const STATUS_LOADING: u8 = 0;
const STATUS_READY: u8 = 1;
const STATUS_TIMED_OUT: u8 = 2;

/// Async status of the GSMTC media service for `M-D4` Dynamic Island Music tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaStatus {
    Loading,
    Ready,
    TimedOut,
}

/// Expanded Dynamic Island Music tab subscriber bit.
pub const SUB_ISLAND: u32 = 1 << 0;
/// Control Center Now Playing card subscriber bit.
pub const SUB_CC: u32 = 1 << 1;
/// Desktop Now Playing widget subscriber bit.
pub const SUB_WIDGET: u32 = 1 << 2;
/// Collapsed notch summary (`media_playing`) subscriber bit (skips thumbnail decoding alone).
pub const SUB_SUMMARY: u32 = 1 << 3;

const ART_SUB_MASK: u32 = SUB_ISLAND | SUB_CC | SUB_WIDGET;
const ART_DECODE_MAX_PX: u32 = 256;
const POST_ACTION_REFRESH_MS: u64 = 250;

/// Immutable media snapshot shared with UI consumers.
#[derive(Clone, Debug, Default)]
pub struct MediaSnapshot {
    pub app_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub can_seek: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    /// `GetTickCount64` timestamp corresponding to `position_ms`.
    pub updated_at_ms: u64,
    pub rate: f64,
    /// Monotonically incremented whenever `art` changes.
    pub art_revision: u64,
    pub art: Option<Arc<Pixmap>>,
}

impl MediaSnapshot {
    /// Extracts platform-independent metadata/timeline fields for pure-Rust interpolation.
    pub fn meta(&self) -> MediaMeta {
        MediaMeta {
            app_id: self.app_id.clone(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            playing: self.playing,
            can_seek: self.can_seek,
            position_ms: self.position_ms,
            duration_ms: self.duration_ms,
            updated_at_ms: self.updated_at_ms,
            rate: self.rate,
        }
    }

    fn same_fields(&self, other: &Self) -> bool {
        self.app_id == other.app_id
            && self.title == other.title
            && self.artist == other.artist
            && self.album == other.album
            && self.playing == other.playing
            && self.can_seek == other.can_seek
            && self.position_ms == other.position_ms
            && self.duration_ms == other.duration_ms
            && self.updated_at_ms == other.updated_at_ms
            && self.rate.to_bits() == other.rate.to_bits()
            && self.art_revision == other.art_revision
            && self.art.is_some() == other.art.is_some()
    }
}

enum Cmd {
    Refresh,
    Action(MusicAction),
    Stop,
}

/// Coalesced `Sync` wake wrapper around `mpsc::Sender` for WinRT `TypedEventHandler` callbacks.
struct RefreshWake {
    pending: AtomicBool,
    tx: Mutex<Sender<Cmd>>,
}

impl RefreshWake {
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

static SUBS: AtomicU32 = AtomicU32::new(0);
static PAUSED: AtomicBool = AtomicBool::new(false);
static GEN: AtomicU64 = AtomicU64::new(0);
static WORKER_GEN: AtomicU64 = AtomicU64::new(0);
static STATUS: AtomicU8 = AtomicU8::new(STATUS_LOADING);
static CC_HWND: AtomicIsize = AtomicIsize::new(0);
static WIDGET_HWND: AtomicIsize = AtomicIsize::new(0);
static LATEST: Mutex<Option<Arc<MediaSnapshot>>> = Mutex::new(None);
static WORKER: Mutex<Option<(u64, Sender<Cmd>)>> = Mutex::new(None);

/// Returns the current GSMTC worker lifecycle state (`Loading` / `Ready` / `TimedOut`) for `M-D4`.
pub fn status() -> MediaStatus {
    match STATUS.load(Ordering::Acquire) {
        STATUS_READY => MediaStatus::Ready,
        STATUS_TIMED_OUT => MediaStatus::TimedOut,
        _ => MediaStatus::Loading,
    }
}

/// Retries connecting/refreshing GSMTC after timeout or idle (`M-D4` Retry/Refresh CTA).
pub fn retry() {
    STATUS.store(STATUS_LOADING, Ordering::Release);
    let sent = {
        let slot = lock_unpoisoned(&WORKER);
        slot.as_ref().is_some_and(|(_, tx)| tx.send(Cmd::Refresh).is_ok())
    };
    if !sent {
        let _ = lock_unpoisoned(&WORKER).take();
        sync_worker();
    }
    notify_consumers(false, true);
}

/// Resolves an AUMID to a friendly display name strictly on a dedicated STA helper thread
/// (never calling Shell COM `SHCreateItemFromParsingName` from this MTA worker).
fn sta_friendly_name(aumid: &str) -> String {
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    static STA_TX: OnceLock<mpsc::SyncSender<(String, mpsc::SyncSender<String>)>> = OnceLock::new();

    if aumid.is_empty() {
        return String::new();
    }
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = lock_unpoisoned(cache).get(aumid).cloned() {
        return hit;
    }
    let tx = STA_TX.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<(String, mpsc::SyncSender<String>)>(16);
        let _ = std::thread::Builder::new()
            .name("media-sta-name".into())
            .spawn(move || {
                crate::winrust_adapter::run_guarded("media-sta-name", || {
                    let _com = ComGuard::init_sta();
                    while let Ok((id, reply)) = rx.recv() {
                        let resolved = crate::shell::friendly_name(None, Some(&id), &id);
                        let _ = reply.try_send(resolved);
                    }
                });
            });
        tx
    });
    let (reply_tx, reply_rx) = mpsc::sync_channel::<String>(1);
    let resolved = if tx.try_send((aumid.to_string(), reply_tx)).is_ok() {
        reply_rx
            .recv_timeout(Duration::from_millis(500))
            .unwrap_or_else(|_| aumid.to_string())
    } else {
        aumid.to_string()
    };
    let mut map = lock_unpoisoned(cache);
    if map.len() >= 64 {
        map.clear();
    }
    map.insert(aumid.to_string(), resolved.clone());
    resolved
}

/// Registers or clears a consumer subscription bit, starting or stopping the worker as needed.
pub fn set_subscribed(bit: u32, on: bool) {
    let prev = if on {
        SUBS.fetch_or(bit, Ordering::AcqRel)
    } else {
        SUBS.fetch_and(!bit, Ordering::AcqRel)
    };
    let next = if on { prev | bit } else { prev & !bit };
    sync_worker();
    if on && (prev & ART_SUB_MASK) == 0 && (next & ART_SUB_MASK) != 0 {
        if let Some((_, tx)) = lock_unpoisoned(&WORKER).as_ref() {
            let _ = tx.send(Cmd::Refresh);
        }
    }
}

/// Pauses or resumes the worker when a fullscreen application is active.
pub fn set_paused(on: bool) {
    let prev = PAUSED.swap(on, Ordering::AcqRel);
    if prev != on {
        sync_worker();
    }
}

/// Sets the Control Center flyout `HWND` notified via `WM_FLY_DATA` (`0` to detach).
pub fn set_cc_notify(hwnd: isize) {
    CC_HWND.store(hwnd, Ordering::Release);
}

/// Sets the desktop widgets `HWND` notified via `WM_WIDGET_DATA` (`0` to detach).
pub fn set_widget_notify(hwnd: isize) {
    WIDGET_HWND.store(hwnd, Ordering::Release);
}

/// Returns the latest shared media snapshot and its monotonic generation counter.
pub fn latest() -> (Option<Arc<MediaSnapshot>>, u64) {
    let snap = lock_unpoisoned(&LATEST).clone();
    (snap, GEN.load(Ordering::Acquire))
}

/// Queues a transport action onto the single `island-media` worker (non-blocking, zero spawn).
pub fn send(action: MusicAction) {
    if let Some((_, tx)) = lock_unpoisoned(&WORKER).as_ref() {
        let _ = tx.send(Cmd::Action(action));
    }
}

/// Signals the worker to exit cleanly and releases all subscriber bits and notify targets.
pub fn shutdown() {
    SUBS.store(0, Ordering::Release);
    CC_HWND.store(0, Ordering::Release);
    WIDGET_HWND.store(0, Ordering::Release);
    if let Some((_, tx)) = lock_unpoisoned(&WORKER).take() {
        let _ = tx.send(Cmd::Stop);
    }
}

fn sync_worker() {
    let want = SUBS.load(Ordering::Acquire) != 0 && !PAUSED.load(Ordering::Acquire);
    let mut slot = lock_unpoisoned(&WORKER);
    if want && slot.is_none() {
        let (tx, rx) = mpsc::channel();
        let wake = RefreshWake::new(tx.clone());
        let gen = WORKER_GEN.fetch_add(1, Ordering::AcqRel) + 1;
        STATUS.store(STATUS_LOADING, Ordering::Release);
        *slot = Some((gen, tx));
        drop(slot);
        spawn_guarded(
            "island-media",
            AssertUnwindSafe(move || run_worker(gen, rx, wake)),
        );
    } else if !want {
        if let Some((_, tx)) = slot.take() {
            let _ = tx.send(Cmd::Stop);
        }
    }
}

struct Tracked {
    session: Session,
    id: String,
    playing: bool,
    last_active_ms: u64,
    tokens: [Option<EventRegistrationToken>; 3],
}

impl Tracked {
    fn unsubscribe(&mut self) {
        if let Some(t) = self.tokens[0].take() {
            let _ = self.session.RemoveMediaPropertiesChanged(t);
        }
        if let Some(t) = self.tokens[1].take() {
            let _ = self.session.RemovePlaybackInfoChanged(t);
        }
        if let Some(t) = self.tokens[2].take() {
            let _ = self.session.RemoveTimelinePropertiesChanged(t);
        }
    }
}

struct WorkerState {
    manager: Manager,
    sessions_tok: Option<EventRegistrationToken>,
    current_tok: Option<EventRegistrationToken>,
    sessions: Vec<Tracked>,
    shown: Option<(Session, i64, u64)>,
    art_key: Option<(String, String)>,
    art_hash: Option<u64>,
    art_before_hash: Option<u64>,
    art_tries: u8,
    art_revision: u64,
    art: Option<Arc<Pixmap>>,
    last_sent: Option<Arc<MediaSnapshot>>,
    last_playing: bool,
}

impl Drop for WorkerState {
    fn drop(&mut self) {
        for t in &mut self.sessions {
            t.unsubscribe();
        }
        self.sessions.clear();
        if let Some(tok) = self.sessions_tok.take() {
            let _ = self.manager.RemoveSessionsChanged(tok);
        }
        if let Some(tok) = self.current_tok.take() {
            let _ = self.manager.RemoveCurrentSessionChanged(tok);
        }
    }
}

fn now_ms() -> u64 {
    // SAFETY: `GetTickCount64` has no preconditions and returns monotonic uptime milliseconds.
    unsafe { GetTickCount64() }
}

fn datetime_to_tick_ms(universal: i64) -> u64 {
    // SAFETY: `GetSystemTimeAsFileTime` returns the current UTC `FILETIME` by value.
    let ft = unsafe { GetSystemTimeAsFileTime() };
    let now_ft = ((ft.dwHighDateTime as i64) << 32) | (ft.dwLowDateTime as i64);
    let now = now_ms();
    if universal <= 0 || universal > now_ft {
        return now;
    }
    now.saturating_sub(((now_ft - universal) / TICKS_PER_MS) as u64)
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish().max(1)
}

fn run_worker(gen: u64, rx: Receiver<Cmd>, wake: Arc<RefreshWake>) {
    struct WorkerSlotGuard(u64);
    impl Drop for WorkerSlotGuard {
        fn drop(&mut self) {
            let mut slot = lock_unpoisoned(&WORKER);
            if slot.as_ref().is_some_and(|(g, _)| *g == self.0) {
                slot.take();
            }
        }
    }
    let _slot_guard = WorkerSlotGuard(gen);
    let _com = ComGuard::init_mta();

    let Ok(op) = Manager::RequestAsync() else {
        STATUS.store(STATUS_READY, Ordering::Release);
        notify_consumers(false, true);
        return;
    };
    let manager = match await_winrt_op(&op, ISLAND_TIMEOUT_MEDIA_MS) {
        Ok(m) => {
            STATUS.store(STATUS_READY, Ordering::Release);
            m
        }
        Err(WinRtWaitErr::TimedOut) => {
            STATUS.store(STATUS_TIMED_OUT, Ordering::Release);
            notify_consumers(false, true);
            return;
        }
        Err(WinRtWaitErr::Failed(_)) => {
            STATUS.store(STATUS_READY, Ordering::Release);
            notify_consumers(false, true);
            return;
        }
    };
    let w1 = Arc::clone(&wake);
    let sessions_tok = manager
        .SessionsChanged(&TypedEventHandler::new(move |_, _| {
            w1.trigger();
            Ok(())
        }))
        .ok();
    let w2 = Arc::clone(&wake);
    let current_tok = manager
        .CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            w2.trigger();
            Ok(())
        }))
        .ok();

    let initial_sent = lock_unpoisoned(&LATEST).clone();
    let initial_playing = initial_sent.as_ref().is_some_and(|s| s.playing);
    let mut st = WorkerState {
        manager,
        sessions_tok,
        current_tok,
        sessions: Vec::new(),
        shown: None,
        art_key: None,
        art_hash: None,
        art_before_hash: None,
        art_tries: 0,
        art_revision: 0,
        art: None,
        last_sent: initial_sent,
        last_playing: initial_playing,
    };

    let mut next_deadline = refresh(&mut st, &wake, false);

    loop {
        let got = match next_deadline {
            Some(deadline) => {
                let wait = deadline.saturating_duration_since(Instant::now());
                rx.recv_timeout(wait)
            }
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match got {
            Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Cmd::Refresh) => {
                wake.clear_pending();
                if let Some(d) = refresh(&mut st, &wake, false) {
                    next_deadline = Some(match next_deadline {
                        Some(cur) if cur < d => cur,
                        _ => d,
                    });
                }
            }
            Ok(Cmd::Action(action)) => {
                apply_action(&st, action);
                let soon = Instant::now() + Duration::from_millis(POST_ACTION_REFRESH_MS);
                next_deadline = Some(match next_deadline {
                    Some(cur) if cur < soon => cur,
                    _ => soon,
                });
            }
            Err(RecvTimeoutError::Timeout) => {
                next_deadline = refresh(&mut st, &wake, true);
            }
        }
    }
}

fn apply_action(st: &WorkerState, action: MusicAction) {
    let Some((session, start_ticks, duration_ms)) = st.shown.as_ref() else {
        return;
    };
    let op = match action {
        MusicAction::PlayPause => session.TryTogglePlayPauseAsync(),
        MusicAction::Next => session.TrySkipNextAsync(),
        MusicAction::Prev => session.TrySkipPreviousAsync(),
        MusicAction::Seek(frac) => {
            let target = seek_target_ticks(*start_ticks, *duration_ms, frac);
            session.TryChangePlaybackPositionAsync(target)
        }
    };
    if let Ok(op) = op {
        let _ = await_winrt_op(&op, ISLAND_TIMEOUT_MEDIA_MS);
    }
}

fn subscribe_session(session: &Session, wake: &Arc<RefreshWake>) -> [Option<EventRegistrationToken>; 3] {
    let w1 = Arc::clone(wake);
    let w2 = Arc::clone(wake);
    let w3 = Arc::clone(wake);
    [
        session
            .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                w1.trigger();
                Ok(())
            }))
            .ok(),
        session
            .PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                w2.trigger();
                Ok(())
            }))
            .ok(),
        session
            .TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                w3.trigger();
                Ok(())
            }))
            .ok(),
    ]
}

fn is_playing(session: &Session) -> bool {
    session
        .GetPlaybackInfo()
        .and_then(|p| p.PlaybackStatus())
        .is_ok_and(|s| s == PlaybackStatus::Playing)
}

fn refresh(st: &mut WorkerState, wake: &Arc<RefreshWake>, is_retry_tick: bool) -> Option<Instant> {
    let now = now_ms();
    let list: Vec<Session> = st
        .manager
        .GetSessions()
        .map(|v| v.into_iter().collect())
        .unwrap_or_default();
    let mut old = std::mem::take(&mut st.sessions);
    let mut kept = Vec::with_capacity(list.len());
    for session in list {
        let tracked = match old.iter().position(|t| t.session == session) {
            Some(i) => old.swap_remove(i),
            None => Tracked {
                id: session
                    .SourceAppUserModelId()
                    .map(|h| h.to_string_lossy())
                    .unwrap_or_default(),
                tokens: subscribe_session(&session, wake),
                session,
                playing: false,
                last_active_ms: now,
            },
        };
        kept.push(tracked);
    }
    for gone in &mut old {
        gone.unsubscribe();
    }
    for t in &mut kept {
        let playing = is_playing(&t.session);
        if playing && !t.playing {
            t.last_active_ms = now;
        }
        t.playing = playing;
    }
    st.sessions = kept;

    let current = st
        .manager
        .GetCurrentSession()
        .ok()
        .and_then(|s| st.sessions.iter().position(|t| t.session == s));
    let current_id = current.map(|i| st.sessions[i].id.clone());
    let states: Vec<SessionState> = st
        .sessions
        .iter()
        .map(|t| SessionState {
            id: t.id.clone(),
            playing: t.playing,
            last_active_ms: t.last_active_ms,
        })
        .collect();
    let pick = pick_session(&states, current_id.as_deref()).map(|i| {
        if !states[i].playing {
            current.unwrap_or(i)
        } else {
            i
        }
    });

    let want_art = (SUBS.load(Ordering::Acquire) & ART_SUB_MASK) != 0;
    let snap = pick.and_then(|i| read_snapshot(st, i, want_art, is_retry_tick));
    if snap.is_none() {
        st.shown = None;
        st.art_key = None;
        st.art_hash = None;
        st.art_before_hash = None;
        st.art = None;
        st.art_tries = 0;
    }

    let retry_deadline = if snap.is_some() && want_art && art_retry_due(st.art_tries) {
        Some(Instant::now() + Duration::from_millis(ART_RETRY_MS))
    } else {
        None
    };

    let changed = match (&st.last_sent, &snap) {
        (None, None) => false,
        (Some(a), Some(b)) => !a.same_fields(b),
        _ => true,
    };
    let playing_now = snap.as_ref().is_some_and(|s| s.playing);
    let summary_changed = playing_now != st.last_playing;
    if changed {
        let arc = snap.map(Arc::new);
        *lock_unpoisoned(&LATEST) = arc.clone();
        GEN.fetch_add(1, Ordering::AcqRel);
        st.last_sent = arc;
        st.last_playing = playing_now;
        notify_consumers(summary_changed, true);
    } else if summary_changed {
        st.last_playing = playing_now;
        notify_consumers(true, false);
    }
    retry_deadline
}

fn read_snapshot(
    st: &mut WorkerState,
    idx: usize,
    want_art: bool,
    is_retry_tick: bool,
) -> Option<MediaSnapshot> {
    let tracked = &st.sessions[idx];
    let op = tracked.session.TryGetMediaPropertiesAsync().ok()?;
    let props = match await_winrt_op(&op, ISLAND_TIMEOUT_MEDIA_MS) {
        Ok(p) => {
            STATUS.store(STATUS_READY, Ordering::Release);
            p
        }
        Err(WinRtWaitErr::TimedOut) => {
            STATUS.store(STATUS_TIMED_OUT, Ordering::Release);
            return None;
        }
        Err(WinRtWaitErr::Failed(_)) => return None,
    };
    let title = props.Title().map(|h| h.to_string_lossy()).unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let raw_artist = props.Artist().map(|h| h.to_string_lossy()).unwrap_or_default();
    let raw_album = props.AlbumTitle().map(|h| h.to_string_lossy()).unwrap_or_default();
    let (mut artist, album) = artist_and_album(&tracked.id, &raw_artist, &raw_album);
    if artist.is_empty() {
        artist = sta_friendly_name(&tracked.id);
    }

    let info = tracked.session.GetPlaybackInfo().ok();
    let rate = info
        .as_ref()
        .and_then(|p| p.PlaybackRate().ok())
        .and_then(|r| r.Value().ok())
        .unwrap_or(1.0);
    let (start_ticks, position_ms, duration_ms, updated_at_ms) =
        match tracked.session.GetTimelineProperties() {
            Ok(tl) => {
                let start = tl.StartTime().map(|d| d.Duration).unwrap_or(0);
                let end = tl.EndTime().map(|d| d.Duration).unwrap_or(0);
                let pos = tl.Position().map(|d| d.Duration).unwrap_or(0);
                let upd = tl.LastUpdatedTime().map(|d| d.UniversalTime).unwrap_or(0);
                (
                    start,
                    (pos.saturating_sub(start).max(0) / TICKS_PER_MS) as u64,
                    (end.saturating_sub(start).max(0) / TICKS_PER_MS) as u64,
                    datetime_to_tick_ms(upd),
                )
            }
            Err(_) => (0, 0, 0, now_ms()),
        };
    let can_seek = duration_ms > 0
        && info
            .as_ref()
            .and_then(|p| p.Controls().ok())
            .and_then(|c| c.IsPlaybackPositionEnabled().ok())
            .unwrap_or(false);

    let playing = tracked.playing;
    let app_id = tracked.id.clone();
    st.shown = Some((tracked.session.clone(), start_ticks, duration_ms));

    let key = (title.clone(), artist.clone());
    if st.art_key.as_ref() != Some(&key) {
        st.art_before_hash = st.art_hash.take().or(st.art_before_hash.take());
        st.art = None;
        st.art_key = Some(key);
        st.art_tries = 0;
        st.art_revision = st.art_revision.wrapping_add(1);
    }

    if want_art && st.art_tries <= ART_RETRIES {
        if is_retry_tick && st.art_tries < ART_RETRIES {
            st.art_tries += 1;
        }
        let settled = st.art_tries >= ART_RETRIES;
        let read_bytes = read_thumbnail(&props);
        let read_hash = read_bytes.as_deref().map(hash_bytes);
        let chosen = choose_art(read_hash, st.art_hash, st.art_before_hash.as_ref(), settled);
        if chosen != st.art_hash {
            if let (Some(h), Some(bytes)) = (chosen, read_bytes.as_deref()) {
                if let Some(pm) = crate::gfx::image_bytes(bytes, ART_DECODE_MAX_PX) {
                    st.art = Some(Arc::new(pm));
                    st.art_hash = Some(h);
                    st.art_revision = st.art_revision.wrapping_add(1);
                    if st.art_before_hash != Some(h) {
                        st.art_tries = ART_RETRIES + 1;
                    }
                }
            }
        }
        if settled && st.art_tries == ART_RETRIES {
            st.art_tries = ART_RETRIES + 1;
        }
    }

    Some(MediaSnapshot {
        app_id,
        title,
        artist,
        album,
        playing,
        can_seek,
        position_ms,
        duration_ms,
        updated_at_ms,
        rate,
        art_revision: st.art_revision,
        art: st.art.clone(),
    })
}

fn read_thumbnail(props: &MediaProperties) -> Option<Vec<u8>> {
    let open_op = props.Thumbnail().ok()?.OpenReadAsync().ok()?;
    let stream = await_winrt_op(&open_op, ISLAND_TIMEOUT_MEDIA_MS).ok()?;
    let size: u64 = stream.Size().ok()?;
    let bounded = valid_art_size(size)?;
    let input = stream.GetInputStreamAt(0).ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    let load_op: IAsyncOperation<u32> = reader.LoadAsync(bounded).ok()?.cast().ok()?;
    let loaded = await_winrt_op(&load_op, ISLAND_TIMEOUT_MEDIA_MS).ok()?;
    if loaded == 0 || (loaded as u64) > MAX_ART_BYTES {
        return None;
    }
    let mut buf = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut buf).ok()?;
    Some(buf)
}

fn notify_consumers(summary_changed: bool, content_changed: bool) {
    let subs = SUBS.load(Ordering::Acquire);
    let mut mask = 0u32;
    if content_changed && (subs & SUB_ISLAND) != 0 {
        mask |= ISLAND_MASK_MUSIC;
    }
    if summary_changed && (subs & (SUB_ISLAND | SUB_SUMMARY)) != 0 {
        mask |= ISLAND_MASK_SUMMARY;
    }
    if mask != 0 {
        crate::island::notify_data(mask);
    }
    if content_changed && (subs & SUB_CC) != 0 {
        post_empty(CC_HWND.load(Ordering::Acquire), WM_FLY_DATA);
    }
    if content_changed && (subs & SUB_WIDGET) != 0 {
        post_empty(
            WIDGET_HWND.load(Ordering::Acquire),
            crate::widget_data::WM_WIDGET_DATA,
        );
    }
}

fn post_empty(raw_hwnd: isize, msg: u32) {
    if raw_hwnd != 0 {
        // SAFETY: `PostMessageW` is thread-safe; an already-destroyed `HWND` simply returns an error.
        unsafe {
            let _ = PostMessageW(HWND(raw_hwnd as *mut _), msg, WPARAM(0), LPARAM(0));
        }
    }
}
