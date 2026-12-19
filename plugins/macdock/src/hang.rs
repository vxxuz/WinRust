//! Lock-free UI-thread hang watchdog v2 (`ADR-008`) & shared Win32/WinRT safety helpers.
//!
//! Safety guarantees (`ADR-008`, `H-R1-01`):
//! - **Zero in-process `SuspendThread` / `GetThreadContext` / `RtlVirtualUnwind` / raw `*Rsp` reads.**
//! - **Startup watchdog (`watch_startup`, `8 s`)** arms BEFORE `CreateWindowExW`, then binds via
//!   `attach_hwnd(hwnd)` (or backward-compatible `watch(hwnd)`).
//! - **16-slot lock-free seqlock ring** (`Acquire`/`Release`) on the hot path (`mark`) with zero
//!   allocations and zero Win32 `GetClassNameW` calls on stale `HWND`s.
//! - **Modal-aware `SendMessageTimeoutW`** (`SMTO_ABORTIFHUNG | SMTO_BLOCK`, `1,500 ms`):
//!   nested modal dialogs (`ChooseColorW`, popup menus) suppress false hang alarms via `ModalGuard`.
//! - **`Arc<ThreadEntry>` + monotonic `gen: u64`** registry prevents Windows TID-reuse races.
//! - **Atomic `LOG_LOCK` rotation** (`%LOCALAPPDATA%\MacDock\hang.log`, capped at `256 KiB`).
//! - **Optional out-of-process `--hang-dump`** rate-limited to `max 1 / 60 s`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{
    fence, AtomicBool, AtomicIsize, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering,
};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
#[cfg(windows)]
use std::time::Instant;

// Unified with `crate::visual_tokens` (`v3.1.0`)
pub const HANG_RING_SLOTS: usize = crate::visual_tokens::HANG_BREADCRUMB_SLOTS;
pub const HANG_STARTUP_TIMEOUT_MS: u64 = crate::visual_tokens::HANG_STARTUP_THRESHOLD_MS as u64;
pub const HANG_UI_PING_TIMEOUT_MS: u32 = crate::visual_tokens::HANG_PING_TIMEOUT_MS;
pub const HANG_DUMP_COOLDOWN_MS: u64 = crate::visual_tokens::HANG_DUMP_COOLDOWN_S as u64 * 1_000;
const HANG_LOG_MAX_BYTES: u64 = 256 * 1024;
const HANG_POLL_INTERVAL_MS: u64 = 500;

/// Phase markers written by the UI loop into the lock-free 16-slot seqlock ring.
pub const IDLE: u8 = 0;
pub const DISPATCH: u8 = 1;
pub const EVENT: u8 = 2;
pub const FRAME: u8 = 3;
pub const GENIE: u8 = 4;
pub const FLUSH: u8 = 5;
pub const MODAL: u8 = 6;
pub const STARTUP: u8 = 7;

fn phase_name(p: u8) -> &'static str {
    match p {
        IDLE => "idle",
        DISPATCH => "dispatch",
        EVENT => "event",
        FRAME => "frame",
        GENIE => "genie",
        FLUSH => "flush",
        MODAL => "modal",
        STARTUP => "startup",
        _ => "unknown",
    }
}

/// One committed snapshot read from the 16-slot seqlock ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HangMark {
    pub seq: u64,
    pub phase: u8,
    pub detail: u32,
    pub hwnd: isize,
    pub ts_ms: u64,
}

struct SeqlockSlot {
    /// Odd while writer updates fields, even when quiescent.
    seq: AtomicU64,
    phase: AtomicU8,
    detail: AtomicU32,
    hwnd: AtomicIsize,
    ts_ms: AtomicU64,
}

impl SeqlockSlot {
    const fn new() -> Self {
        Self {
            seq: AtomicU64::new(0),
            phase: AtomicU8::new(IDLE),
            detail: AtomicU32::new(0),
            hwnd: AtomicIsize::new(0),
            ts_ms: AtomicU64::new(0),
        }
    }

    fn write(&self, phase: u8, detail: u32, hwnd: isize, ts_ms: u64) {
        let s = self.seq.load(Ordering::Relaxed);
        self.seq.store(s.wrapping_add(1), Ordering::Release);
        self.phase.store(phase, Ordering::Relaxed);
        self.detail.store(detail, Ordering::Relaxed);
        self.hwnd.store(hwnd, Ordering::Relaxed);
        self.ts_ms.store(ts_ms, Ordering::Relaxed);
        self.seq.store(s.wrapping_add(2), Ordering::Release);
    }

    fn read(&self) -> Option<HangMark> {
        for _ in 0..8 {
            let s1 = self.seq.load(Ordering::Acquire);
            if s1 == 0 || (s1 & 1) != 0 {
                std::hint::spin_loop();
                continue;
            }
            let phase = self.phase.load(Ordering::Relaxed);
            let detail = self.detail.load(Ordering::Relaxed);
            let hwnd = self.hwnd.load(Ordering::Relaxed);
            let ts_ms = self.ts_ms.load(Ordering::Relaxed);
            fence(Ordering::Acquire);
            let s2 = self.seq.load(Ordering::Acquire);
            if s1 == s2 {
                return Some(HangMark { seq: s1 / 2, phase, detail, hwnd, ts_ms });
            }
        }
        None
    }
}

/// Lock-free single-writer / multi-reader 16-slot seqlock ring (`ADR-008`).
pub struct SeqlockRing {
    slots: [SeqlockSlot; HANG_RING_SLOTS],
    cursor: AtomicUsize,
}

impl SeqlockRing {
    pub const fn new() -> Self {
        Self {
            slots: [const { SeqlockSlot::new() }; HANG_RING_SLOTS],
            cursor: AtomicUsize::new(0),
        }
    }

    #[inline]
    pub fn push(&self, phase: u8, detail: u32, hwnd: isize, ts_ms: u64) {
        let idx = self.cursor.fetch_add(1, Ordering::Relaxed) % HANG_RING_SLOTS;
        self.slots[idx].write(phase, detail, hwnd, ts_ms);
    }

    /// Reads the most recently written consistent mark, if any.
    pub fn latest(&self) -> Option<HangMark> {
        let cur = self.cursor.load(Ordering::Acquire);
        if cur == 0 {
            return None;
        }
        for back in 1..=HANG_RING_SLOTS.min(cur) {
            let idx = cur.wrapping_sub(back) % HANG_RING_SLOTS;
            if let Some(m) = self.slots[idx].read() {
                return Some(m);
            }
        }
        None
    }

    /// Reads all valid entries sorted oldest → newest.
    pub fn snapshot(&self) -> Vec<HangMark> {
        let cur = self.cursor.load(Ordering::Acquire);
        let count = cur.min(HANG_RING_SLOTS);
        let mut out = Vec::with_capacity(count);
        for back in (1..=count).rev() {
            let idx = cur.wrapping_sub(back) % HANG_RING_SLOTS;
            if let Some(m) = self.slots[idx].read() {
                out.push(m);
            }
        }
        out
    }
}

/// Registered worker thread metadata with monotonic generation counter (anti TID-reuse).
#[derive(Debug)]
#[allow(dead_code)]
pub struct ThreadEntry {
    pub gen: u64,
    pub tid: u32,
    pub name: &'static str,
    pub alive: AtomicBool,
    pub registered_ms: u64,
}

/// RAII handle returned by [`register_scoped`]; marks the entry inactive on drop.
pub struct ThreadGuard {
    entry: Arc<ThreadEntry>,
}

impl Drop for ThreadGuard {
    fn drop(&mut self) {
        self.entry.alive.store(false, Ordering::Release);
    }
}

/// Rate-limiter enforcing at most 1 out-of-process `--hang-dump` per `60 s`.
pub struct DumpCooldown {
    last_ms: AtomicU64,
    cooldown_ms: u64,
}

impl DumpCooldown {
    pub const fn new(cooldown_ms: u64) -> Self {
        Self { last_ms: AtomicU64::new(0), cooldown_ms }
    }

    /// Returns `true` and records `now_ms` iff cooldown has elapsed (or first dump).
    pub fn try_acquire(&self, now_ms: u64) -> bool {
        let now_nz = now_ms.max(1);
        loop {
            let prev = self.last_ms.load(Ordering::Acquire);
            if prev != 0 && now_nz.saturating_sub(prev) < self.cooldown_ms {
                return false;
            }
            if self
                .last_ms
                .compare_exchange_weak(prev, now_nz, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return true;
            }
        }
    }
}

static RING: SeqlockRing = SeqlockRing::new();
static NEXT_GEN: AtomicU64 = AtomicU64::new(1);
static THREADS: OnceLock<Mutex<Vec<Arc<ThreadEntry>>>> = OnceLock::new();
static LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
#[cfg(windows)]
static DUMP_COOLDOWN: DumpCooldown = DumpCooldown::new(HANG_DUMP_COOLDOWN_MS);
static ATTACHED_HWND: AtomicIsize = AtomicIsize::new(0);
static STARTUP_ARMED_MS: AtomicU64 = AtomicU64::new(0);
static MODAL_DEPTH: AtomicU32 = AtomicU32::new(0);
static WATCHDOG_STARTED: AtomicBool = AtomicBool::new(false);
static WATCHDOG_STOP: AtomicBool = AtomicBool::new(false);
static HANG_LOG_FOUND: AtomicBool = AtomicBool::new(false);
static LAST_BREADCRUMB: AtomicU32 = AtomicU32::new(0);

/// Records a fine-grained lock-free UI breadcrumb code so `hang.log` & `winrust-error.log` pinpoint exact stall sites.
#[inline]
pub fn breadcrumb(code: u32) {
    LAST_BREADCRUMB.store(code, Ordering::Release);
}

pub fn breadcrumb_name(code: u32) -> &'static str {
    match code {
        0 => "none",
        1 => "bar_handle",
        2 => "toggle_flyout_enter",
        3 => "toggle_flyout_close_old",
        4 => "toggle_flyout_close_island",
        5 => "toggle_flyout_content_new",
        6 => "toggle_flyout_set_open_extra",
        7 => "flyout_create_window",
        8 => "flyout_content_opened",
        9 => "flyout_render_measure",
        10 => "flyout_render_shadow",
        11 => "flyout_render_draw",
        12 => "flyout_surface_present",
        13 => "flyout_show_window",
        14 => "flyout_set_foreground",
        15 => "flyout_set_focus",
        16 => "flyout_open_done",
        17 => "island_toggle_enter",
        18 => "island_toggle_done",
        19 => "bar_done",
        _ => "other",
    }
}

// Wave 1 bridge for Settings Card 5 (`MACDOCK_DIAG=1` toggle & trace pill);
// Wave 2 SA4 wires `pub mod diag_trace;` in `lib.rs`/`main.rs` directly.
const DIAG_UNINIT: u8 = 0;
const DIAG_OFF: u8 = 1;
const DIAG_ON: u8 = 2;
static DIAG_GATE: AtomicU8 = AtomicU8::new(DIAG_UNINIT);
static DIAG_STATUS: AtomicU8 = AtomicU8::new(0); // 0=Idle, 1=Recording, 2=Flushed

fn threads_registry() -> &'static Mutex<Vec<Arc<ThreadEntry>>> {
    THREADS.get_or_init(|| Mutex::new(Vec::new()))
}

fn log_mutex() -> &'static Mutex<()> {
    LOG_LOCK.get_or_init(|| Mutex::new(()))
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

fn current_tid() -> u32 {
    #[cfg(windows)]
    unsafe {
        windows::Win32::System::Threading::GetCurrentThreadId()
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Records the UI thread's current phase into the lock-free 16-slot seqlock ring.
#[inline]
pub fn mark(phase: u8, detail: u32, hwnd: isize) {
    RING.push(phase, detail, hwnd, unix_ms());
}

/// Registers the calling thread with an `Arc<ThreadEntry>` and monotonic `gen: u64`.
/// Backward-compatible with existing `crate::hang::register("name");` call sites.
#[allow(dead_code)]
pub fn register(name: &'static str) -> u64 {
    let entry = register_entry(name);
    entry.gen
}

/// Registers the calling thread and automatically marks it inactive when the guard drops.
pub fn register_scoped(name: &'static str) -> ThreadGuard {
    ThreadGuard { entry: register_entry(name) }
}

fn register_entry(name: &'static str) -> Arc<ThreadEntry> {
    let gen = NEXT_GEN.fetch_add(1, Ordering::Relaxed);
    let tid = current_tid();
    let entry = Arc::new(ThreadEntry {
        gen,
        tid,
        name,
        alive: AtomicBool::new(true),
        registered_ms: unix_ms(),
    });
    let mut reg = threads_registry().lock().unwrap_or_else(|e| e.into_inner());
    // Evict finished entries before pushing so the registry stays bounded.
    reg.retain(|e| e.alive.load(Ordering::Acquire));
    if reg.len() >= 128 {
        let excess = reg.len() - 127;
        reg.drain(..excess);
    }
    reg.push(Arc::clone(&entry));
    entry
}

/// Marks a previously registered thread entry inactive by generation ID.
#[allow(dead_code)]
pub fn unregister(gen: u64) {
    let reg = threads_registry().lock().unwrap_or_else(|e| e.into_inner());
    for e in reg.iter() {
        if e.gen == gen {
            e.alive.store(false, Ordering::Release);
            break;
        }
    }
}

/// Returns a snapshot of currently active registered worker entries.
pub fn active_threads() -> Vec<(u64, u32, &'static str)> {
    let reg = threads_registry().lock().unwrap_or_else(|e| e.into_inner());
    reg.iter()
        .filter(|e| e.alive.load(Ordering::Acquire))
        .map(|e| (e.gen, e.tid, e.name))
        .collect()
}

/// Suppresses false UI-hang alerts while a modal system loop (`ChooseColorW`, popup menu) is open.
pub fn set_modal(active: bool) {
    if active {
        MODAL_DEPTH.fetch_add(1, Ordering::AcqRel);
        mark(MODAL, 1, 0);
    } else {
        let mut cur = MODAL_DEPTH.load(Ordering::Acquire);
        while cur > 0 {
            match MODAL_DEPTH.compare_exchange_weak(
                cur,
                cur - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(next) => cur = next,
            }
        }
        mark(IDLE, 0, 0);
    }
}

/// Returns `true` when any modal loop guard is currently active.
#[inline]
pub fn is_modal() -> bool {
    MODAL_DEPTH.load(Ordering::Acquire) > 0
}

/// RAII guard for modal system dialogs and nested popup loops.
pub struct ModalGuard;

impl ModalGuard {
    pub fn enter() -> Self {
        set_modal(true);
        Self
    }
}

impl Drop for ModalGuard {
    fn drop(&mut self) {
        set_modal(false);
    }
}

/// Canonical watchdog log path (`%LOCALAPPDATA%\MacDock\hang.log`).
pub fn hang_log_path() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("XDG_STATE_HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        base.join("MacDock").join("hang.log")
    })
    .clone()
}

/// Returns `true` if `hang.log` exists and is non-empty (cached after first observation,
/// or checked safely from off-UI diagnostics worker).
pub fn has_hang_log() -> bool {
    if HANG_LOG_FOUND.load(Ordering::Relaxed) {
        return true;
    }
    let exists = fs::metadata(hang_log_path()).map(|m| m.len() > 0).unwrap_or(false);
    if exists {
        HANG_LOG_FOUND.store(true, Ordering::Relaxed);
    }
    exists
}

/// Wave 1 `MACDOCK_DIAG=1` toggle reader (default OFF; bridged to `diag_trace` in Wave 2).
pub fn diag_enabled() -> bool {
    match DIAG_GATE.load(Ordering::Relaxed) {
        DIAG_ON => true,
        DIAG_OFF => false,
        _ => {
            let on = std::env::var("MACDOCK_DIAG")
                .ok()
                .is_some_and(|v| {
                    let t = v.trim();
                    t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("on")
                });
            let _ = DIAG_GATE.compare_exchange(
                DIAG_UNINIT,
                if on { DIAG_ON } else { DIAG_OFF },
                Ordering::AcqRel,
                Ordering::Relaxed,
            );
            if on {
                let _ = DIAG_STATUS.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Relaxed);
            }
            DIAG_GATE.load(Ordering::Relaxed) == DIAG_ON
        }
    }
}

/// Wave 1 `MACDOCK_DIAG=1` runtime toggle setter for Settings Card 5.
pub fn set_diag_enabled(on: bool) {
    DIAG_GATE.store(if on { DIAG_ON } else { DIAG_OFF }, Ordering::Release);
    DIAG_STATUS.store(if on { 1 } else { 0 }, Ordering::Release);
}

/// Wave 1 trace status pill code (`0 = Idle`, `1 = Recording`, `2 = Flushed`).
pub fn diag_status_code() -> u8 {
    DIAG_STATUS.load(Ordering::Acquire)
}

/// Canonical click-trace path (`%LOCALAPPDATA%\MacDock\click-trace.jsonl`).
#[allow(dead_code)]
pub fn diag_trace_path() -> PathBuf {
    hang_log_path().with_file_name("click-trace.jsonl")
}

/// Writes a formatted hang/stall report atomically under `LOG_LOCK` with `256 KiB` rotation.
fn write_log_entry(body: &str) {
    let _guard = log_mutex().lock().unwrap_or_else(|e| e.into_inner());
    let path = hang_log_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::metadata(&path).map(|m| m.len() >= HANG_LOG_MAX_BYTES).unwrap_or(false) {
        let backup = path.with_extension("log.1");
        let _ = fs::remove_file(&backup);
        let _ = fs::rename(&path, &backup);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(body.as_bytes());
        let _ = f.flush();
        HANG_LOG_FOUND.store(true, Ordering::Release);
    }
    let first_line = body.lines().next().unwrap_or("watchdog stall");
    let bc = LAST_BREADCRUMB.load(Ordering::Acquire);
    let last_mark = RING.latest().map_or_else(
        || "none".to_string(),
        |m| format!("phase={} detail=0x{:X} hwnd=0x{:X}", phase_name(m.phase), m.detail, m.hwnd as usize),
    );
    crate::winrust_adapter::log_unified_error(
        "topbar-watchdog",
        &format!("{first_line} breadcrumb={bc}({}) last_mark=({last_mark})", breadcrumb_name(bc)),
    );
}

fn format_report(what: &str, extra_threads: &[(&str, u32)]) -> String {
    let bc = LAST_BREADCRUMB.load(Ordering::Acquire);
    let mut s = format!(
        "MacDock watchdog v2 at {}ms: {what} [breadcrumb={bc}({})]\n",
        unix_ms(),
        breadcrumb_name(bc)
    );
    s.push_str("  ring (oldest -> newest):\n");
    for m in RING.snapshot() {
        s.push_str(&format!(
            "    #{} phase={} detail=0x{:X} hwnd=0x{:X} ts={}ms\n",
            m.seq,
            phase_name(m.phase),
            m.detail,
            m.hwnd as usize,
            m.ts_ms
        ));
    }
    let reg = active_threads();
    if !reg.is_empty() || !extra_threads.is_empty() {
        s.push_str("  threads:\n");
        for (gen, tid, name) in reg {
            s.push_str(&format!("    gen={gen} tid={tid} name={name}\n"));
        }
        for (name, tid) in extra_threads {
            s.push_str(&format!("    extra tid={tid} name={name}\n"));
        }
    }
    s.push('\n');
    s
}

/// Logs stalled background threads safely (NO in-process `SuspendThread` / raw stack dereference,
/// NO unbounded `hang-report` thread spawn).
pub fn report_threads(what: &str, threads: &[(&str, u32)]) {
    let report = format_report(what, threads);
    write_log_entry(&report);
}

/// Starts the watchdog BEFORE window creation (`8 s` startup timeout).
#[allow(dead_code)]
pub fn watch_startup() {
    STARTUP_ARMED_MS.store(unix_ms(), Ordering::Release);
    mark(STARTUP, 0, 0);
    ensure_watchdog_thread();
}

/// Signals the watchdog thread to exit cleanly on process shutdown.
#[allow(dead_code)]
pub fn stop() {
    WATCHDOG_STOP.store(true, Ordering::Release);
}

#[cfg(windows)]
pub fn attach_hwnd(hwnd: windows::Win32::Foundation::HWND) {
    ATTACHED_HWND.store(hwnd.0 as isize, Ordering::Release);
    mark(IDLE, 0, hwnd.0 as isize);
}

/// Backward-compatible entry called from `main.rs` after dock window creation.
#[cfg(windows)]
pub fn watch(hwnd: windows::Win32::Foundation::HWND) {
    attach_hwnd(hwnd);
    ensure_watchdog_thread();
}

fn ensure_watchdog_thread() {
    if WATCHDOG_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    WATCHDOG_STOP.store(false, Ordering::Release);
    let _ = std::thread::Builder::new()
        .name("hang-watchdog-v2".into())
        .spawn(watchdog_loop);
}

fn maybe_trigger_oop_dump() {
    #[cfg(windows)]
    {
        if std::env::var("MACDOCK_HANG_DUMP")
            .ok()
            .as_deref()
            != Some("1")
        {
            return;
        }
        if !DUMP_COOLDOWN.try_acquire(unix_ms()) {
            return;
        }
        if let Ok(exe) = std::env::current_exe() {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let pid = std::process::id().to_string();
            let _ = std::process::Command::new(exe)
                .args(["--hang-dump", "--dump-pid", &pid])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
    }
}

fn watchdog_loop() {
    let mut startup_logged = false;
    #[cfg(windows)]
    let mut ui_hung = false;
    #[cfg(windows)]
    let mut last_alert = Instant::now() - Duration::from_secs(60);

    while !WATCHDOG_STOP.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(HANG_POLL_INTERVAL_MS));
        if WATCHDOG_STOP.load(Ordering::Acquire) {
            break;
        }

        let raw_hwnd = ATTACHED_HWND.load(Ordering::Acquire);
        if raw_hwnd == 0 {
            let armed = STARTUP_ARMED_MS.load(Ordering::Acquire);
            if !startup_logged
                && armed > 0
                && unix_ms().saturating_sub(armed) >= HANG_STARTUP_TIMEOUT_MS
            {
                startup_logged = true;
                let report = format_report("startup exceeded 8000 ms before HWND attach", &[]);
                write_log_entry(&report);
                maybe_trigger_oop_dump();
            }
            continue;
        }

        if is_modal() {
            #[cfg(windows)]
            {
                ui_hung = false;
            }
            continue;
        }

        #[cfg(windows)]
        {
            use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{
                SendMessageTimeoutW, SMTO_ABORTIFHUNG, SMTO_BLOCK, WM_NULL,
            };
            let mut result: usize = 0;
            let ok = unsafe {
                SendMessageTimeoutW(
                    HWND(raw_hwnd as *mut _),
                    WM_NULL,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    HANG_UI_PING_TIMEOUT_MS,
                    Some(&mut result),
                )
            };
            if ok.0 == 0 {
                if !ui_hung && last_alert.elapsed() >= Duration::from_secs(10) {
                    ui_hung = true;
                    last_alert = Instant::now();
                    let report = format_report(
                        "UI thread did not answer WM_NULL within 1500 ms",
                        &[],
                    );
                    write_log_entry(&report);
                    maybe_trigger_oop_dump();
                }
            } else {
                ui_hung = false;
            }
        }
    }
}

/// Shared Win32 / WinRT safety helpers for SA1 Wave 1 modules (`ADR-001` / `ADR-002`).
/// Safe `GetMessageW` loop helper: returns `true` ONLY when `ret > 0`, terminating cleanly
/// on both `0` (`WM_QUIT`) and `-1` (error, preventing 100%-CPU spin loops from `.as_bool()`).
#[cfg(windows)]
pub(crate) fn next_message(
    msg: &mut windows::Win32::UI::WindowsAndMessaging::MSG,
    hwnd: windows::Win32::Foundation::HWND,
) -> bool {
    let r = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetMessageW(msg, hwnd, 0, 0).0
    };
    r > 0
}

/// RAII COM apartment guard calling `CoUninitialize()` on drop iff `CoInitializeEx` succeeded
/// (`S_OK` or `S_FALSE`), leaving pre-initialized mismatched apartments (`RPC_E_CHANGED_MODE`) untouched.
#[cfg(windows)]
pub(crate) struct ComGuard {
    should_uninit: bool,
}

#[cfg(windows)]
impl ComGuard {
    pub(crate) fn init_sta() -> Self {
        Self::init(windows::Win32::System::Com::COINIT_APARTMENTTHREADED)
    }

    pub(crate) fn init_mta() -> Self {
        Self::init(windows::Win32::System::Com::COINIT_MULTITHREADED)
    }

    fn init(coinit: windows::Win32::System::Com::COINIT) -> Self {
        let hr = unsafe { windows::Win32::System::Com::CoInitializeEx(None, coinit) };
        Self { should_uninit: hr.is_ok() }
    }
}

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

/// Result error for bounded WinRT async waits (`ADR-001`).
#[cfg(windows)]
#[derive(Debug)]
pub(crate) enum WinRtWaitErr {
    TimedOut,
    Failed(windows::core::Error),
}

#[cfg(windows)]
impl WinRtWaitErr {
    pub(crate) fn is_timeout(&self) -> bool {
        matches!(self, Self::TimedOut)
    }
}

#[cfg(windows)]
struct OwnedEvent(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
unsafe impl Send for OwnedEvent {}
#[cfg(windows)]
unsafe impl Sync for OwnedEvent {}

#[cfg(windows)]
impl OwnedEvent {
    fn create() -> windows::core::Result<Arc<Self>> {
        let h = unsafe {
            windows::Win32::System::Threading::CreateEventW(None, true, false, None)?
        };
        Ok(Arc::new(Self(h)))
    }

    fn signal(&self) {
        unsafe {
            let _ = windows::Win32::System::Threading::SetEvent(self.0);
        }
    }

    fn wait_ms(&self, timeout_ms: u32) -> bool {
        use windows::Win32::Foundation::WAIT_OBJECT_0;
        use windows::Win32::System::Threading::WaitForSingleObject;
        unsafe { WaitForSingleObject(self.0, timeout_ms) == WAIT_OBJECT_0 }
    }
}

#[cfg(windows)]
impl Drop for OwnedEvent {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

/// Awaits a WinRT `IAsyncOperation<T>` with a strict wall-clock timeout (`timeout_ms`).
/// On timeout, cancels the operation (`op.Cancel()`) and returns `Err(WinRtWaitErr::TimedOut)`.
/// Uses an `Arc<OwnedEvent>` so a late WinRT callback after timeout can never signal a closed handle.
#[cfg(windows)]
pub(crate) fn await_winrt_op<T>(
    op: &windows::Foundation::IAsyncOperation<T>,
    timeout_ms: u32,
) -> Result<T, WinRtWaitErr>
where
    T: windows::core::RuntimeType + 'static,
{
    use windows::Foundation::AsyncOperationCompletedHandler;
    let ev = OwnedEvent::create().map_err(WinRtWaitErr::Failed)?;
    let ev_cb = Arc::clone(&ev);
    let handler = AsyncOperationCompletedHandler::new(move |_, _| {
        ev_cb.signal();
        Ok(())
    });
    op.SetCompleted(&handler).map_err(WinRtWaitErr::Failed)?;
    if !ev.wait_ms(timeout_ms) {
        let _ = op.Cancel();
        crate::winrust_adapter::log_unified_warn(
            "topbar-winrt",
            &format!("await_winrt_op timed out after {timeout_ms} ms"),
        );
        return Err(WinRtWaitErr::TimedOut);
    }
    op.GetResults().map_err(|e| {
        crate::winrust_adapter::log_unified_warn(
            "topbar-winrt",
            &format!("await_winrt_op GetResults failed hr=0x{:08X}", e.code().0 as u32),
        );
        WinRtWaitErr::Failed(e)
    })
}

/// Awaits a WinRT `IAsyncAction` with a strict wall-clock timeout (`timeout_ms`).
#[cfg(windows)]
pub(crate) fn await_winrt_action(
    op: &windows::Foundation::IAsyncAction,
    timeout_ms: u32,
) -> Result<(), WinRtWaitErr> {
    use windows::Foundation::AsyncActionCompletedHandler;
    let ev = OwnedEvent::create().map_err(WinRtWaitErr::Failed)?;
    let ev_cb = Arc::clone(&ev);
    let handler = AsyncActionCompletedHandler::new(move |_, _| {
        ev_cb.signal();
        Ok(())
    });
    op.SetCompleted(&handler).map_err(WinRtWaitErr::Failed)?;
    if !ev.wait_ms(timeout_ms) {
        let _ = op.Cancel();
        crate::winrust_adapter::log_unified_warn(
            "topbar-winrt",
            &format!("await_winrt_action timed out after {timeout_ms} ms"),
        );
        return Err(WinRtWaitErr::TimedOut);
    }
    op.GetResults().map_err(|e| {
        crate::winrust_adapter::log_unified_warn(
            "topbar-winrt",
            &format!("await_winrt_action GetResults failed hr=0x{:08X}", e.code().0 as u32),
        );
        WinRtWaitErr::Failed(e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_hang_01_seqlock_16_slot_ring_overwrite_and_consistency() {
        let ring = SeqlockRing::new();
        assert!(ring.latest().is_none());
        for i in 1..=40u32 {
            ring.push((i % 6) as u8, i, i as isize * 16, 1_000 + i as u64);
        }
        let latest = ring.latest().expect("latest mark present");
        assert_eq!(latest.detail, 40);
        assert_eq!(latest.hwnd, 640);
        let snap = ring.snapshot();
        assert_eq!(snap.len(), HANG_RING_SLOTS);
        assert_eq!(snap.first().unwrap().detail, 25);
        assert_eq!(snap.last().unwrap().detail, 40);
    }

    #[test]
    fn t_hang_02_seqlock_concurrent_reader_never_tears() {
        let ring = Arc::new(SeqlockRing::new());
        let done = Arc::new(AtomicBool::new(false));
        let r_w = Arc::clone(&ring);
        let d_w = Arc::clone(&done);
        let writer = std::thread::spawn(move || {
            for i in 1..=5_000u32 {
                r_w.push(DISPATCH, i, (i as isize) * 7, 50_000 + i as u64);
            }
            d_w.store(true, Ordering::Release);
        });
        while !done.load(Ordering::Acquire) {
            if let Some(m) = ring.latest() {
                assert_eq!(m.hwnd, (m.detail as isize) * 7);
                assert_eq!(m.ts_ms, 50_000 + m.detail as u64);
            }
        }
        writer.join().unwrap();
        let last = ring.latest().unwrap();
        assert_eq!(last.detail, 5_000);
        assert_eq!(last.hwnd, 35_000);
    }

    #[test]
    fn t_hang_03_dump_cooldown_60s_rate_limit() {
        let cd = DumpCooldown::new(HANG_DUMP_COOLDOWN_MS);
        assert!(cd.try_acquire(100_000));
        assert!(!cd.try_acquire(100_000));
        assert!(!cd.try_acquire(159_999));
        assert!(cd.try_acquire(160_000));
        assert!(!cd.try_acquire(219_999));
        assert!(cd.try_acquire(220_000));
    }

    #[test]
    fn t_hang_04_thread_registry_monotonic_gen_and_modal_nesting() {
        let g1 = register_scoped("worker-a");
        let g2 = register_scoped("worker-b");
        assert!(g2.entry.gen > g1.entry.gen);
        assert!(active_threads().iter().any(|(g, _, n)| *g == g1.entry.gen && *n == "worker-a"));
        drop(g1);
        assert!(!active_threads().iter().any(|(g, _, _)| *g == g2.entry.gen - 1));
        drop(g2);

        assert!(!is_modal());
        {
            let _m1 = ModalGuard::enter();
            assert!(is_modal());
            {
                let _m2 = ModalGuard::enter();
                assert!(is_modal());
            }
            assert!(is_modal());
        }
        assert!(!is_modal());
    }
}
