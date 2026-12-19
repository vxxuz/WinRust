//! Bounded, zero-allocation, PII-free click & interaction trace ring buffer (`ADR-008`).
//!
//! - Fixed capacity: `CLICK_TRACE_RING_SLOTS = 256` slots (lock-free seqlock per slot).
//! - Zero heap allocation on the hot path (`record`, `record_click`, `record_latency`).
//! - Strictly PII-free: every entry stores only fixed integer fields and static enum tags
//!   (never window titles, file paths, usernames, SSIDs, clipboard data, or credentials).
//! - Default OFF: gated by environment variable `MACDOCK_DIAG=1` (or runtime toggle from
//!   Settings Card 5 `DIAGNOSTICS & WATCHDOG`).
//! - Async flush writes bounded JSONL lines to `%LOCALAPPDATA%\MacDock\click-trace.jsonl`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{fence, AtomicBool, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

// Unified with `crate::visual_tokens` (`v3.1.0`)
pub const CLICK_TRACE_RING_SLOTS: usize = crate::visual_tokens::CLICK_TRACE_RING_SLOTS;
pub const ENV_MACDOCK_DIAG: &str = crate::visual_tokens::SETTINGS_DIAG_ENV_KEY;

const GATE_UNINIT: u8 = 0;
const GATE_OFF: u8 = 1;
const GATE_ON: u8 = 2;

const STATUS_IDLE: u8 = 0;
const STATUS_RECORDING: u8 = 1;
const STATUS_FLUSHED: u8 = 2;

/// Coarse trace category (fixed static ASCII tags, zero PII).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceKind {
    Click = 0,
    Key = 1,
    Focus = 2,
    AsyncTimeout = 3,
    Watchdog = 4,
    Lifecycle = 5,
}

impl TraceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::Key => "key",
            Self::Focus => "focus",
            Self::AsyncTimeout => "async_timeout",
            Self::Watchdog => "watchdog",
            Self::Lifecycle => "lifecycle",
        }
    }

    const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Click,
            1 => Self::Key,
            2 => Self::Focus,
            3 => Self::AsyncTimeout,
            4 => Self::Watchdog,
            _ => Self::Lifecycle,
        }
    }
}

/// UI surface identifier (fixed static ASCII tags, zero PII).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceId {
    Dock = 0,
    MenuBar = 1,
    DynamicIsland = 2,
    PowerFly = 3,
    Settings = 4,
    Flyout = 5,
    Apps = 6,
    Tray = 7,
    Backdrop = 8,
    Watchdog = 9,
}

impl SurfaceId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dock => "dock",
            Self::MenuBar => "menubar",
            Self::DynamicIsland => "dynamic_island",
            Self::PowerFly => "power_fly",
            Self::Settings => "settings",
            Self::Flyout => "flyout",
            Self::Apps => "apps",
            Self::Tray => "tray",
            Self::Backdrop => "backdrop",
            Self::Watchdog => "watchdog",
        }
    }

    const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Dock,
            1 => Self::MenuBar,
            2 => Self::DynamicIsland,
            3 => Self::PowerFly,
            4 => Self::Settings,
            5 => Self::Flyout,
            6 => Self::Apps,
            7 => Self::Tray,
            8 => Self::Backdrop,
            _ => Self::Watchdog,
        }
    }
}

/// Action identifier (fixed static ASCII tags, zero PII).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionTag {
    PointerDown = 0,
    PointerUp = 1,
    Open = 2,
    Close = 3,
    TabSwitch = 4,
    ConfirmSwap = 5,
    ErrorSwap = 6,
    Retry = 7,
    Timeout = 8,
    CancelCapture = 9,
    ToggleDiag = 10,
    OpenLog = 11,
    HangAlert = 12,
}

impl ActionTag {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PointerDown => "pointer_down",
            Self::PointerUp => "pointer_up",
            Self::Open => "open",
            Self::Close => "close",
            Self::TabSwitch => "tab_switch",
            Self::ConfirmSwap => "confirm_swap",
            Self::ErrorSwap => "error_swap",
            Self::Retry => "retry",
            Self::Timeout => "timeout",
            Self::CancelCapture => "cancel_capture",
            Self::ToggleDiag => "toggle_diag",
            Self::OpenLog => "open_log",
            Self::HangAlert => "hang_alert",
        }
    }

    const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::PointerDown,
            1 => Self::PointerUp,
            2 => Self::Open,
            3 => Self::Close,
            4 => Self::TabSwitch,
            5 => Self::ConfirmSwap,
            6 => Self::ErrorSwap,
            7 => Self::Retry,
            8 => Self::Timeout,
            9 => Self::CancelCapture,
            10 => Self::ToggleDiag,
            11 => Self::OpenLog,
            _ => Self::HangAlert,
        }
    }
}

/// Runtime trace status displayed in Settings Card 5 (`trace` pill).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceStatus {
    Idle,
    Recording,
    Flushed,
}

impl TraceStatus {
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Recording => "Recording",
            Self::Flushed => "Flushed",
        }
    }
}

/// One immutable, `Copy`, PII-free trace record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraceEntry {
    pub seq: u64,
    pub ts_ms: u64,
    pub kind: TraceKind,
    pub surface: SurfaceId,
    pub action: ActionTag,
    pub latency_us: u32,
    pub code: u32,
}

impl TraceEntry {
    /// Formats a valid single-line JSONL object containing strictly PII-free static keys.
    pub fn to_jsonl_line(&self) -> String {
        format!(
            "{{\"seq\":{},\"ts_ms\":{},\"kind\":\"{}\",\"surface\":\"{}\",\"action\":\"{}\",\"latency_us\":{},\"code\":{}}}",
            self.seq,
            self.ts_ms,
            self.kind.as_str(),
            self.surface.as_str(),
            self.action.as_str(),
            self.latency_us,
            self.code,
        )
    }
}

struct TraceSlot {
    /// Per-slot seqlock counter: odd = write in progress, even = committed.
    lock: AtomicU64,
    entry_seq: AtomicU64,
    ts_ms: AtomicU64,
    /// Packed `kind | (surface << 8) | (action << 16)`.
    tags: AtomicU32,
    latency_us: AtomicU32,
    code: AtomicU32,
}

impl TraceSlot {
    const fn new() -> Self {
        Self {
            lock: AtomicU64::new(0),
            entry_seq: AtomicU64::new(0),
            ts_ms: AtomicU64::new(0),
            tags: AtomicU32::new(0),
            latency_us: AtomicU32::new(0),
            code: AtomicU32::new(0),
        }
    }

    fn write(&self, entry: TraceEntry) {
        let cur = self.lock.fetch_add(1, Ordering::AcqRel);
        debug_assert_eq!(cur & 1, 0, "concurrent write to same slot");
        let packed = (entry.kind as u32)
            | ((entry.surface as u32) << 8)
            | ((entry.action as u32) << 16);
        self.entry_seq.store(entry.seq, Ordering::Relaxed);
        self.ts_ms.store(entry.ts_ms, Ordering::Relaxed);
        self.tags.store(packed, Ordering::Relaxed);
        self.latency_us.store(entry.latency_us, Ordering::Relaxed);
        self.code.store(entry.code, Ordering::Relaxed);
        self.lock.store(cur.wrapping_add(2), Ordering::Release);
    }

    fn read(&self) -> Option<TraceEntry> {
        for _ in 0..8 {
            let s1 = self.lock.load(Ordering::Acquire);
            if s1 == 0 || (s1 & 1) != 0 {
                std::hint::spin_loop();
                continue;
            }
            let seq = self.entry_seq.load(Ordering::Relaxed);
            let ts_ms = self.ts_ms.load(Ordering::Relaxed);
            let packed = self.tags.load(Ordering::Relaxed);
            let latency_us = self.latency_us.load(Ordering::Relaxed);
            let code = self.code.load(Ordering::Relaxed);
            fence(Ordering::Acquire);
            let s2 = self.lock.load(Ordering::Acquire);
            if s1 == s2 && seq > 0 {
                return Some(TraceEntry {
                    seq,
                    ts_ms,
                    kind: TraceKind::from_u8((packed & 0xFF) as u8),
                    surface: SurfaceId::from_u8(((packed >> 8) & 0xFF) as u8),
                    action: ActionTag::from_u8(((packed >> 16) & 0xFF) as u8),
                    latency_us,
                    code,
                });
            }
        }
        None
    }

    fn reset(&self) {
        let cur = self.lock.load(Ordering::Acquire);
        let next_odd = if (cur & 1) == 0 { cur.wrapping_add(1) } else { cur };
        self.lock.store(next_odd, Ordering::Release);
        self.entry_seq.store(0, Ordering::Relaxed);
        self.ts_ms.store(0, Ordering::Relaxed);
        self.tags.store(0, Ordering::Relaxed);
        self.latency_us.store(0, Ordering::Relaxed);
        self.code.store(0, Ordering::Relaxed);
        self.lock.store(0, Ordering::Release);
    }
}

/// Fixed-capacity `256`-slot FIFO ring buffer with zero heap allocations on write.
pub struct ClickTraceRing {
    slots: [TraceSlot; CLICK_TRACE_RING_SLOTS],
    /// Monotonic 1-based sequence counter (`0` = empty).
    next_seq: AtomicU64,
    /// Writer serialization spin-bit (only contends when two threads record simultaneously).
    write_busy: AtomicBool,
}

impl ClickTraceRing {
    pub const fn new() -> Self {
        Self {
            slots: [const { TraceSlot::new() }; CLICK_TRACE_RING_SLOTS],
            next_seq: AtomicU64::new(0),
            write_busy: AtomicBool::new(false),
        }
    }

    /// Appends one entry without allocating on the heap. Overwrites oldest slot once full.
    pub fn record(
        &self,
        ts_ms: u64,
        kind: TraceKind,
        surface: SurfaceId,
        action: ActionTag,
        latency_us: u32,
        code: u32,
    ) -> u64 {
        while self
            .write_busy
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            std::hint::spin_loop();
        }
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let idx = ((seq - 1) as usize) % CLICK_TRACE_RING_SLOTS;
        self.slots[idx].write(TraceEntry {
            seq,
            ts_ms,
            kind,
            surface,
            action,
            latency_us,
            code,
        });
        self.write_busy.store(false, Ordering::Release);
        seq
    }

    /// Total records written since creation/clear.
    pub fn total_written(&self) -> u64 {
        self.next_seq.load(Ordering::Acquire)
    }

    /// Current retained count (`0..=256`).
    pub fn len(&self) -> usize {
        (self.total_written() as usize).min(CLICK_TRACE_RING_SLOTS)
    }

    pub fn is_empty(&self) -> bool {
        self.total_written() == 0
    }

    /// Captures a consistent FIFO-ordered snapshot (oldest retained → newest retained).
    pub fn snapshot_ordered(&self) -> Vec<TraceEntry> {
        let mut items = Vec::with_capacity(self.len());
        for slot in &self.slots {
            if let Some(entry) = slot.read() {
                items.push(entry);
            }
        }
        items.sort_by_key(|e| e.seq);
        if items.len() > CLICK_TRACE_RING_SLOTS {
            let excess = items.len() - CLICK_TRACE_RING_SLOTS;
            items.drain(..excess);
        }
        items
    }

    /// Clears all slots and resets sequence numbering.
    pub fn clear(&self) {
        while self
            .write_busy
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            std::hint::spin_loop();
        }
        self.next_seq.store(0, Ordering::Release);
        for slot in &self.slots {
            slot.reset();
        }
        self.write_busy.store(false, Ordering::Release);
    }
}

static GLOBAL_RING: ClickTraceRing = ClickTraceRing::new();
static GATE: AtomicU8 = AtomicU8::new(GATE_UNINIT);
static STATUS: AtomicU8 = AtomicU8::new(STATUS_IDLE);
static FLUSHING: AtomicBool = AtomicBool::new(false);
static FLUSHED_COUNT: AtomicUsize = AtomicUsize::new(0);

fn parse_env_flag(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| {
        let t = v.trim();
        t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("on")
    })
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

/// Returns `true` iff `MACDOCK_DIAG=1` (or enabled at runtime via Settings Card 5).
/// Zero allocations on the steady-state fast path.
#[inline]
pub fn is_enabled() -> bool {
    match GATE.load(Ordering::Relaxed) {
        GATE_ON => true,
        GATE_OFF => false,
        _ => {
            let env_on = parse_env_flag(std::env::var(ENV_MACDOCK_DIAG).ok().as_deref());
            let next = if env_on { GATE_ON } else { GATE_OFF };
            let _ = GATE.compare_exchange(GATE_UNINIT, next, Ordering::AcqRel, Ordering::Relaxed);
            if env_on {
                let _ = STATUS.compare_exchange(
                    STATUS_IDLE,
                    STATUS_RECORDING,
                    Ordering::AcqRel,
                    Ordering::Relaxed,
                );
            }
            GATE.load(Ordering::Relaxed) == GATE_ON
        }
    }
}

/// Runtime toggle for Settings Card 5 (`DIAGNOSTICS & WATCHDOG`).
pub fn set_enabled(on: bool) {
    GATE.store(if on { GATE_ON } else { GATE_OFF }, Ordering::Release);
    if on {
        STATUS.store(STATUS_RECORDING, Ordering::Release);
    } else if FLUSHED_COUNT.load(Ordering::Relaxed) == 0 {
        STATUS.store(STATUS_IDLE, Ordering::Release);
    }
}

/// Current status pill value for Settings Card 5.
pub fn status() -> TraceStatus {
    match STATUS.load(Ordering::Acquire) {
        STATUS_RECORDING => TraceStatus::Recording,
        STATUS_FLUSHED => TraceStatus::Flushed,
        _ => TraceStatus::Idle,
    }
}

/// Hot-path trace hook: no-op (`0` allocs, single atomic load) when `MACDOCK_DIAG` is OFF.
#[inline]
pub fn record(
    kind: TraceKind,
    surface: SurfaceId,
    action: ActionTag,
    latency_us: u32,
    code: u32,
) -> Option<u64> {
    if !is_enabled() {
        return None;
    }
    let seq = GLOBAL_RING.record(unix_now_ms(), kind, surface, action, latency_us, code);
    STATUS.store(STATUS_RECORDING, Ordering::Release);
    Some(seq)
}

/// Returns a FIFO-ordered snapshot of the global ring buffer.
pub fn snapshot() -> Vec<TraceEntry> {
    GLOBAL_RING.snapshot_ordered()
}

/// Canonical output path: `%LOCALAPPDATA%\MacDock\click-trace.jsonl`.
pub fn trace_log_path() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("XDG_STATE_HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        base.join("MacDock").join("click-trace.jsonl")
    })
    .clone()
}

/// Flushes a ring snapshot atomically to `path` (bounded to at most `256` JSONL lines).
pub fn flush_ring_to_path(ring: &ClickTraceRing, path: &Path) -> std::io::Result<usize> {
    let entries = ring.snapshot_ordered();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("jsonl.tmp");
    {
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp)?;
        for entry in &entries {
            writeln!(f, "{}", entry.to_jsonl_line())?;
        }
        f.flush()?;
    }
    let _ = fs::remove_file(path);
    fs::rename(&tmp, path)?;
    Ok(entries.len())
}

/// Flushes the global ring asynchronously to `%LOCALAPPDATA%\MacDock\click-trace.jsonl`.
/// Coalesced via `FLUSHING` so concurrent requests never spawn duplicate worker threads.
pub fn flush_async() {
    if FLUSHING.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("diag-trace-flush".into())
        .spawn(|| {
            struct Reset;
            impl Drop for Reset {
                fn drop(&mut self) {
                    FLUSHING.store(false, Ordering::Release);
                }
            }
            let _reset = Reset;
            let path = trace_log_path();
            if let Ok(n) = flush_ring_to_path(&GLOBAL_RING, &path) {
                FLUSHED_COUNT.store(n, Ordering::Release);
                STATUS.store(STATUS_FLUSHED, Ordering::Release);
            }
        });
}

/// Verifies a JSONL payload contains zero disallowed PII field names.
pub fn is_pii_free_jsonl(payload: &str) -> bool {
    const FORBIDDEN: [&str; 10] = [
        "\"title\"",
        "\"window_title\"",
        "\"path\"",
        "\"filepath\"",
        "\"username\"",
        "\"user\"",
        "\"ssid\"",
        "\"password\"",
        "\"secret\"",
        "\"clipboard\"",
    ];
    !FORBIDDEN.iter().any(|k| payload.contains(k))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn t_diag_01_ring_256_fifo_overwrite() {
        let ring = ClickTraceRing::new();
        assert!(ring.is_empty());
        assert_eq!(ring.len(), 0);
        for i in 1..=400u64 {
            let seq = ring.record(
                1_700_000_000_000 + i,
                TraceKind::Click,
                SurfaceId::DynamicIsland,
                ActionTag::PointerUp,
                (i * 10) as u32,
                i as u32,
            );
            assert_eq!(seq, i);
        }
        assert_eq!(ring.total_written(), 400);
        assert_eq!(ring.len(), CLICK_TRACE_RING_SLOTS);
        let snap = ring.snapshot_ordered();
        assert_eq!(snap.len(), CLICK_TRACE_RING_SLOTS);
        assert_eq!(snap.first().unwrap().seq, 145);
        assert_eq!(snap.last().unwrap().seq, 400);
        for (idx, item) in snap.iter().enumerate() {
            assert_eq!(item.seq, 145 + idx as u64);
            assert_eq!(item.code, (145 + idx) as u32);
        }
    }

    #[test]
    fn t_diag_02_default_gating_off_and_runtime_toggle() {
        assert!(!parse_env_flag(None));
        assert!(!parse_env_flag(Some("")));
        assert!(!parse_env_flag(Some("0")));
        assert!(!parse_env_flag(Some("false")));
        assert!(parse_env_flag(Some("1")));
        assert!(parse_env_flag(Some("true")));
        assert!(parse_env_flag(Some("ON")));

        // Verify global default OFF does not record entries
        GLOBAL_RING.clear();
        GATE.store(GATE_OFF, Ordering::Release);
        STATUS.store(STATUS_IDLE, Ordering::Release);
        assert!(!is_enabled());
        assert_eq!(status(), TraceStatus::Idle);
        assert_eq!(
            record(TraceKind::Click, SurfaceId::Dock, ActionTag::PointerDown, 12, 1),
            None
        );
        assert!(GLOBAL_RING.is_empty());

        // Toggling ON activates recording immediately
        set_enabled(true);
        assert!(is_enabled());
        assert_eq!(status(), TraceStatus::Recording);
        assert_eq!(
            record(TraceKind::Click, SurfaceId::PowerFly, ActionTag::ConfirmSwap, 45, 2),
            Some(1)
        );
        assert_eq!(GLOBAL_RING.len(), 1);
        set_enabled(false);
    }

    #[test]
    fn t_diag_03_jsonl_strictly_pii_free() {
        let entry = TraceEntry {
            seq: 7,
            ts_ms: 1_760_000_000_123,
            kind: TraceKind::AsyncTimeout,
            surface: SurfaceId::DynamicIsland,
            action: ActionTag::Timeout,
            latency_us: 3_000_000,
            code: 3000,
        };
        let line = entry.to_jsonl_line();
        assert!(line.starts_with('{') && line.ends_with('}'));
        assert!(line.contains("\"kind\":\"async_timeout\""));
        assert!(line.contains("\"surface\":\"dynamic_island\""));
        assert!(line.contains("\"action\":\"timeout\""));
        assert!(line.contains("\"latency_us\":3000000"));
        assert!(is_pii_free_jsonl(&line));
    }

    #[test]
    fn t_diag_04_concurrent_writers_and_reader_zero_torn_reads() {
        let ring = Arc::new(ClickTraceRing::new());
        let mut handles = Vec::new();
        for t in 0..4u32 {
            let r = Arc::clone(&ring);
            handles.push(std::thread::spawn(move || {
                for i in 0..200u32 {
                    let code = (t << 16) | i;
                    r.record(
                        10_000 + i as u64,
                        TraceKind::Click,
                        SurfaceId::Settings,
                        ActionTag::PointerUp,
                        i,
                        code,
                    );
                }
            }));
        }
        let r_read = Arc::clone(&ring);
        let reader = std::thread::spawn(move || {
            for _ in 0..100 {
                let snap = r_read.snapshot_ordered();
                for pair in snap.windows(2) {
                    assert!(pair[0].seq < pair[1].seq);
                }
            }
        });
        for h in handles {
            h.join().unwrap();
        }
        reader.join().unwrap();
        assert_eq!(ring.total_written(), 800);
        assert_eq!(ring.len(), CLICK_TRACE_RING_SLOTS);
    }

    #[test]
    fn t_diag_05_flush_ring_writes_bounded_jsonl_atomically() {
        let ring = ClickTraceRing::new();
        for i in 0..10u32 {
            ring.record(
                1_760_000_000_000 + i as u64,
                TraceKind::Lifecycle,
                SurfaceId::Watchdog,
                ActionTag::HangAlert,
                1500,
                i,
            );
        }
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("macdock-diag-trace-test-{pid}.jsonl"));
        let written = flush_ring_to_path(&ring, &path).expect("flush should succeed");
        assert_eq!(written, 10);
        let body = fs::read_to_string(&path).expect("read back flushed jsonl");
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(lines.len(), 10);
        assert!(is_pii_free_jsonl(&body));
        let _ = fs::remove_file(&path);
    }
}
