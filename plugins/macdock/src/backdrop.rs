//! What is really behind the dock. Each app window under the plate is captured live with Windows.Graphics.Capture,
//! one capture per window. A window capture never contains the dock, so there is no feedback loop and nothing is
//! hidden from screenshots. Frames land on a thread-pool thread, which only copies them into a GPU texture of our own
//! and pokes the dock. The strip under the plate is read back when the dock asks, and also when a window moves (a
//! moved window sends no new frame).
//!
//! All of that runs on a worker thread with a D3D device of its own; the UI thread only sends it the plate's region
//! and takes finished strips, it never waits on it. Twice the capture API blocked for good (3 and 4 Dec 2026:
//! Close(), then a capture start waiting on the device lock a stuck Close() held), and each time it froze the dock.
//! A worker stuck that long is logged to hang.log and replaced; the dock shows the plain wallpaper glass meanwhile.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

use tiny_skia::{Pixmap, PixmapPaint, Transform};
use windows::core::{IInspectable, Interface};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::backdrop_math::{
    compute_print_window_crop, normalize_captured_bgra, should_bypass_wgc_for_adapter, PxRect,
};

// Unified with `crate::visual_tokens` (`v3.1.0`)
#[allow(dead_code)]
pub const PRESERVE_ASYNC_FROST_WHEN_WGC_OFF: bool =
    crate::visual_tokens::DOCK_PRESERVE_ASYNC_FROST_WHEN_WGC_OFF;

/// Posted to the dock window: wParam 0 = a captured window drew a new frame, 1 = windows moved, opened or closed,
/// 2 = the capture worker finished new strips (Backdrop::take).
pub const WM_BACKDROP: u32 = WM_APP + 20;

const MAX_WINDOWS: usize = 8;
/// A worker busy this long is stuck in the capture API or the driver, not slow: a job takes a few ms.
const STUCK_MS: u64 = 3000;
/// Workers replaced per burst before pausing live capture briefly (resets after 5 min of clean uptime).
const MAX_RESTARTS: u32 = 6;
/// Cooldown before retrying PrintWindow on a specific HWND that stalled the capture worker.
const BLOCKED_HWND_COOLDOWN_MS: u64 = 60_000;
/// Window of clean uptime after which the restart counter resets.
const RESTART_RESET_MS: u64 = 300_000;
/// Cooldown before automatically reviving the capture worker after hitting `MAX_RESTARTS`.
const DEGRADED_RECOVERY_MS: u64 = 30_000;
/// borderless window capture is missing (Windows 10): live backdrop off for the rest of the run
static NO_BORDERLESS: AtomicBool = AtomicBool::new(false);
/// low-VRAM (<= 256 MiB) or VirtualBox SVGA / software adapter detected: WGC live capture disabled
/// while preserving async wallpaper liquid-glass frost (`PRESERVE_ASYNC_FROST_WHEN_WGC_OFF == true`).
static LOW_VRAM_OR_VBOX: AtomicBool = AtomicBool::new(false);
static GPU_GUARD_CHECKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
static WGC_SUPPORTED_CACHE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

const WGC_PROBE_TIMEOUT_MS: u64 = 1200;

/// Evaluates whether Windows.Graphics.Capture is usable WITHOUT ever touching the UI thread.
/// On broken/crashed CaptureService systems (`EventID 7023 %%126`), `GraphicsCaptureSession::IsSupported()`
/// can stall WinRT/DCOM for 120 s; running it on a detached probe with a 1.2 s deadline keeps startup instant
/// and falls back cleanly to off-UI `PrintWindow` live glass.
fn probe_wgc_supported_off_ui() -> bool {
    *WGC_SUPPORTED_CACHE.get_or_init(|| {
        if crate::winrust_adapter::is_win10_fallback() {
            NO_BORDERLESS.store(true, Ordering::Relaxed);
            return false;
        }
        if is_low_vram_or_vbox_gpu() {
            LOW_VRAM_OR_VBOX.store(true, Ordering::Relaxed);
            return false;
        }
        let (tx, rx) = std::sync::mpsc::sync_channel::<bool>(1);
        let spawned = std::thread::Builder::new()
            .name("wgc-probe".into())
            .spawn(move || {
                let _com = crate::hang::ComGuard::init_mta();
                let supported = GraphicsCaptureSession::IsSupported().unwrap_or(false);
                let _ = tx.send(supported);
            })
            .is_ok();
        if !spawned {
            return false;
        }
        match rx.recv_timeout(std::time::Duration::from_millis(WGC_PROBE_TIMEOUT_MS)) {
            Ok(supported) => {
                if !supported {
                    NO_BORDERLESS.store(true, Ordering::Relaxed);
                }
                supported
            }
            Err(_) => {
                NO_BORDERLESS.store(true, Ordering::Relaxed);
                crate::winrust_adapter::log_diagnostic(
                    "component=backdrop wgc_probe=timeout_1200ms fallback=print_window",
                );
                false
            }
        }
    })
}

fn is_low_vram_or_vbox_gpu() -> bool {
    *GPU_GUARD_CHECKED.get_or_init(|| {
        if std::env::var("MACDOCK_DISABLE_WGC").ok().as_deref() == Some("1") {
            return true;
        }
        if std::env::var("MACDOCK_FORCE_WGC").ok().as_deref() == Some("1") {
            return false;
        }
        let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
            return false;
        };
        for idx in 0..8u32 {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(idx) }) else {
                break;
            };
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
                continue;
            }
            let name = String::from_utf16_lossy(&desc.Description)
                .trim_end_matches('\0')
                .to_ascii_lowercase();
            // Route virtual/software adapters (VirtualBox VBoxSVGA, VMware, Basic Render) and
            // low-VRAM devices to off-UI PrintWindow(PW_RENDERFULLCONTENT) live capture instead of WGC.
            return should_bypass_wgc_for_adapter(&name, desc.DedicatedVideoMemory);
        }
        true
    })
}

/// True whenever Windows 10 fallback, borderless-capture unavailability, or VBoxSVGA/low-VRAM guard is active.
pub fn is_fallback_active() -> bool {
    NO_BORDERLESS.load(Ordering::Relaxed)
        || LOW_VRAM_OR_VBOX.load(Ordering::Relaxed)
        || crate::winrust_adapter::is_win10_fallback()
}

/// COM pointers moved into the frame handler. D3D11 is made thread-safe below (SetMultithreadProtected).
struct Sendable<T>(T);
unsafe impl<T> Send for Sendable<T> {}
unsafe impl<T> Sync for Sendable<T> {}
impl<T> Sendable<T> {
    // a method call makes closures capture the whole wrapper, not its !Send field
    fn get(&self) -> &T {
        &self.0
    }
}

#[derive(Default)]
struct Latest {
    tex: Option<ID3D11Texture2D>,
    w: u32,
    h: u32,
    fresh: bool,
}

/// Session, pool and FrameArrived token of a capture being stopped.
type Teardown = Sendable<(GraphicsCaptureSession, Direct3D11CaptureFramePool, i64)>;

type Strip = (RECT, Arc<Pixmap>); // screen rect and pixels of the part of a window under the dock

struct Cap {
    live: Option<Teardown>,
    latest: Option<Arc<Sendable<Mutex<Latest>>>>,
    wgc_tried: bool,
    rect: RECT, // the window on screen when its crop was read
    crop: Option<Strip>,
    closer: Option<Sender<Teardown>>,
}

/// Reusable 32-bpp DIB surface on the capture worker thread for `PrintWindow(PW_RENDERFULLCONTENT)`.
struct PwScratch {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: u32,
    h: u32,
}

impl PwScratch {
    fn new(w: u32, h: u32) -> Option<Self> {
        unsafe {
            let sdc = GetDC(None);
            let dc = CreateCompatibleDC(sdc);
            ReleaseDC(None, sdc);
            if dc.0.is_null() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, bmp);
            Some(Self { dc, bmp, old, bits: bits as *mut u8, w, h })
        }
    }

    fn ensure(slot: &mut Option<Self>, w: u32, h: u32) -> Option<&mut Self> {
        if slot.as_ref().is_none_or(|s| s.w != w || s.h != h) {
            *slot = Self::new(w, h);
        }
        slot.as_mut()
    }
}

impl Drop for PwScratch {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp);
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Close() waits on a lock inside GraphicsCapture.dll that a frame callback in flight can hold for good (hang.log,
/// 3 Dec 2026). Each worker stops its captures on a closer thread of its own, so a stuck Close() holds up neither
/// the worker's next job nor, once that worker is replaced, the next worker's.
fn spawn_closer(shared: Arc<Shared>) -> Sender<Teardown> {
    let (tx, rx) = channel::<Teardown>();
    let _ = std::thread::Builder::new().name("capture-close".into()).spawn(move || {
        crate::winrust_adapter::run_guarded("capture-close", std::panic::AssertUnwindSafe(move || {
            shared.closer.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
            let _hang_guard = crate::hang::register_scoped("capture-close");
            let _com = crate::hang::ComGuard::init_mta();
            for t in rx {
                let (session, pool, token) = &t.0;
                let _ = pool.RemoveFrameArrived(windows::Foundation::EventRegistrationToken { Value: *token });
                let _ = session.Close();
                let _ = pool.Close();
            }
        }));
    });
    tx
}

impl Drop for Cap {
    fn drop(&mut self) {
        if let (Some(t), Some(closer)) = (self.live.take(), self.closer.as_ref()) {
            let _ = closer.send(t);
        }
    }
}

type Device = (ID3D11Device, ID3D11DeviceContext, IDirect3DDevice);

/// Generation counter incremented lock-free from the UI thread (`replace_worker`) so the UI thread
/// NEVER calls `CAP_DEV.lock()` (`H-R1-07`). The worker thread allocates a fresh D3D11 device on mismatch.
static CAP_DEV_GEN: AtomicU64 = AtomicU64::new(1);
static CAP_DEV: Mutex<Option<(u64, Sendable<Device>)>> = Mutex::new(None);

fn capture_device(expected_gen: u64) -> Option<Device> {
    let mut slot = CAP_DEV.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((gen, d)) = slot.as_ref() {
        if *gen == expected_gen && unsafe { d.0 .0.GetDeviceRemovedReason() }.is_ok() {
            return Some(d.0.clone());
        }
    }
    let (dev, ctx) = crate::gfx::new_d3d()?;
    let rt: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dev.cast::<IDXGIDevice>().ok()?) }.ok()?.cast().ok()?;
    *slot = Some((expected_gen, Sendable((dev.clone(), ctx.clone(), rt.clone()))));
    Some((dev, ctx, rt))
}

struct BackdropOutput {
    strips: Vec<Strip>,
    unreadable: Vec<RECT>,
    needs_pw_poll: bool,
}

/// Between a dock and its worker.
#[derive(Default)]
struct Shared {
    busy_since: AtomicU64,      // ms (now_ms) when the running job began, 0 = idle
    capturing_hwnd: AtomicIsize, // HWND currently inside PrintWindow (0 = none)
    worker: AtomicU32,          // thread ids, for hang.log
    closer: AtomicU32,
    out: Mutex<Option<BackdropOutput>>, // finished captures the dock has not taken yet
}

fn now_ms() -> u64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
}

enum Job {
    Update { region: RECT, poll: bool },
    Clear,
}

struct WgcState {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    rt: IDirect3DDevice,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    closer: Sender<Teardown>,
}

/// The worker's side: live WGC captures (when enabled) + PrintWindow(PW_RENDERFULLCONTENT) fallback.
struct Captures {
    wgc: Option<WgcState>,
    pw_scratch: Option<PwScratch>,
    caps: HashMap<isize, Cap>,
    order: Vec<isize>, // top to bottom
    unreadable: Vec<RECT>,
    needs_pw_poll: bool,
    notify: isize,
    pending: Arc<AtomicBool>,
    shared: Arc<Shared>,
    blocked_hwnds: Arc<Mutex<HashMap<isize, u64>>>,
    region: RECT,
}

fn spawn_worker(
    notify: isize,
    pending: Arc<AtomicBool>,
    shared: Arc<Shared>,
    wgc_flag: Arc<AtomicBool>,
    blocked_hwnds: Arc<Mutex<HashMap<isize, u64>>>,
    allow_wgc_probe: bool,
) -> Option<Sender<Job>> {
    let (tx, rx) = channel::<Job>();
    std::thread::Builder::new()
        .name("glass-capture".into())
        .spawn(move || {
            crate::winrust_adapter::run_guarded("glass-capture", std::panic::AssertUnwindSafe(move || {
                shared.worker.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
                let _hang_guard = crate::hang::register_scoped("glass-capture");
                let _com = crate::hang::ComGuard::init_mta();
                let wgc_enabled = allow_wgc_probe && probe_wgc_supported_off_ui();
                wgc_flag.store(wgc_enabled, Ordering::Release);
                let wgc = if wgc_enabled {
                    let gen = CAP_DEV_GEN.load(Ordering::Acquire);
                    capture_device(gen).map(|(dev, ctx, rt)| WgcState {
                        dev,
                        ctx,
                        rt,
                        staging: None,
                        closer: spawn_closer(shared.clone()),
                    })
                } else {
                    None
                };
                if wgc.is_none() {
                    wgc_flag.store(false, Ordering::Release);
                }
                crate::winrust_adapter::log_diagnostic(&format!(
                    "component=backdrop worker_started mode={}",
                    if wgc.is_some() { "wgc+print_window" } else { "print_window" }
                ));
                let mut c = Captures {
                    wgc,
                    pw_scratch: None,
                    caps: HashMap::new(),
                    order: Vec::new(),
                    unreadable: Vec::new(),
                    needs_pw_poll: false,
                    notify,
                    pending,
                    shared: shared.clone(),
                    blocked_hwnds,
                    region: RECT::default(),
                };
                while let Ok(mut job) = rx.recv() {
                    while let Ok(j) = rx.try_recv() {
                        job = match (job, j) {
                            (Job::Update { poll: p1, .. }, Job::Update { region, poll: p2 }) => {
                                Job::Update { region, poll: p1 || p2 }
                            }
                            (_, next) => next,
                        };
                    }
                    shared.busy_since.store(now_ms(), Ordering::Relaxed);
                    let changed = match job {
                        Job::Update { region, poll } => c.update(region, poll),
                        Job::Clear => {
                            c.clear();
                            true
                        }
                    };
                    shared.busy_since.store(0, Ordering::Relaxed);
                    if changed {
                        if let Ok(mut o) = shared.out.lock() {
                            *o = Some(BackdropOutput {
                                strips: c.strips(),
                                unreadable: c.unreadable.clone(),
                                needs_pw_poll: c.needs_pw_poll,
                            });
                        }
                        unsafe {
                            let _ = PostMessageW(HWND(notify as *mut _), WM_BACKDROP, WPARAM(2), LPARAM(0));
                        }
                    }
                }
            }));
        })
        .ok()?;
    Some(tx)
}

thread_local! {
    static NOTIFY: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static LAYOUT_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != 0 || h.0.is_null() || LAYOUT_PENDING.get() || GetAncestor(h, GA_ROOT) != h {
        return;
    }
    LAYOUT_PENDING.set(true);
    let _ = PostMessageW(HWND(NOTIFY.get() as *mut _), WM_BACKDROP, WPARAM(1), LPARAM(0));
}

fn rect_of(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).ok()? };
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

fn intersect(a: &RECT, b: &RECT) -> Option<RECT> {
    let r = RECT { left: a.left.max(b.left), top: a.top.max(b.top), right: a.right.min(b.right), bottom: a.bottom.min(b.bottom) };
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

/// Visible, uncloaked app windows overlapping `region`, top to bottom, down to the first opaque one covering it all.
fn windows_under(region: &RECT) -> Vec<(isize, RECT)> {
    struct S {
        region: RECT,
        me: u32,
        out: Vec<(isize, RECT)>,
    }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let s = &mut *(l.0 as *mut S);
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            return true.into();
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == s.me {
            return true.into();
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TRANSPARENT.0 != 0 {
            return true.into(); // click-through overlays
        }
        if ex & WS_EX_LAYERED.0 != 0 {
            // a layered window faded all the way out (overlays, hidden tool windows) shows nothing
            let (mut alpha, mut flags) = (255u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
            if GetLayeredWindowAttributes(h, None, Some(&mut alpha), Some(&mut flags)).is_ok() && flags.0 & LWA_ALPHA.0 != 0 && alpha == 0 {
                return true.into();
            }
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 {
            return true.into();
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(h, &mut cls) as usize;
        let cls = String::from_utf16_lossy(&cls[..n]);
        if matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return true.into();
        }
        let Some(r) = rect_of(h) else { return true.into() };
        if intersect(&r, &s.region).is_none() {
            return true.into();
        }
        s.out.push((h.0 as isize, r));
        let covers = r.left <= s.region.left && r.top <= s.region.top && r.right >= s.region.right && r.bottom >= s.region.bottom;
        (!(covers && ex & WS_EX_LAYERED.0 == 0) && s.out.len() < MAX_WINDOWS).into()
    }
    let mut s = S { region: *region, me: unsafe { GetCurrentProcessId() }, out: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut S as isize));
    }
    s.out
}

impl Captures {
    fn clear(&mut self) {
        self.caps.clear();
        self.order.clear();
        self.unreadable.clear();
        self.needs_pw_poll = false;
        self.region = RECT::default();
    }

    fn start_wgc(&self, h: isize) -> Option<Cap> {
        let wgc = self.wgc.as_ref()?;
        if NO_BORDERLESS.load(Ordering::Relaxed) {
            return None;
        }
        unsafe {
            let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().ok()?;
            let item: GraphicsCaptureItem = interop.CreateForWindow(HWND(h as *mut _)).ok()?;
            let size = item.Size().ok()?;
            if size.Width <= 0 || size.Height <= 0 {
                return None;
            }
            let fmt = DirectXPixelFormat::B8G8R8A8UIntNormalized;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&wgc.rt, fmt, 2, size).ok()?;
            let latest = Arc::new(Sendable(Mutex::new(Latest::default())));
            let (l2, dev, ctx, rt) = (
                latest.clone(),
                Sendable(wgc.dev.clone()),
                Sendable(wgc.ctx.clone()),
                Sendable(wgc.rt.clone()),
            );
            let (pending, notify) = (self.pending.clone(), self.notify);
            let handler = TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |pool, _| {
                let Some(pool) = pool.as_ref() else { return Ok(()) };
                let frame = pool.TryGetNextFrame()?;
                let size = frame.ContentSize()?;
                if size.Width <= 0 || size.Height <= 0 {
                    return Ok(());
                }
                let src: ID3D11Texture2D = frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                src.GetDesc(&mut desc);
                let (w, h) = ((size.Width.max(1) as u32).min(desc.Width), (size.Height.max(1) as u32).min(desc.Height));
                if w == 0 || h == 0 {
                    return Ok(());
                }
                {
                    let Ok(mut l) = l2.get().lock() else {
                        return Ok(());
                    };
                    if l.tex.is_none() || (l.w, l.h) != (w, h) {
                        let d = D3D11_TEXTURE2D_DESC {
                            Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, ..Default::default()
                        };
                        let mut t = None;
                        dev.get().CreateTexture2D(&d, None, Some(&mut t))?;
                        (l.tex, l.w, l.h) = (t, w, h);
                    }
                    if let Some(t) = &l.tex {
                        let bx = D3D11_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
                        ctx.get().CopySubresourceRegion(t, 0, 0, 0, 0, &src, 0, Some(&bx));
                    }
                    l.fresh = true;
                }
                drop(frame);
                if size.Width as u32 != desc.Width || size.Height as u32 != desc.Height {
                    pool.Recreate(rt.get(), DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
                }
                if !pending.swap(true, Ordering::AcqRel) {
                    let _ = PostMessageW(HWND(notify as *mut _), WM_BACKDROP, WPARAM(0), LPARAM(0));
                }
                Ok(())
            });
            let session = pool.CreateCaptureSession(&item).ok()?;
            if session.SetIsBorderRequired(false).is_err() {
                NO_BORDERLESS.store(true, Ordering::Relaxed);
                return None;
            }
            let _ = session.SetIsCursorCaptureEnabled(false);
            let token = pool.FrameArrived(&handler).ok()?.Value;
            // from here on a Cap exists, so every way out stops the capture on the closer thread
            let cap = Cap {
                live: Some(Sendable((session, pool, token))),
                latest: Some(latest),
                wgc_tried: true,
                rect: RECT::default(),
                crop: None,
                closer: Some(wgc.closer.clone()),
            };
            cap.live.as_ref()?.0 .0.StartCapture().ok()?;
            Some(cap)
        }
    }

    /// Copy `r` (texture pixels) of `tex` to the CPU.
    fn read_wgc(&mut self, tex: &ID3D11Texture2D, r: RECT, is_layered: bool) -> Option<Pixmap> {
        let wgc = self.wgc.as_mut()?;
        let (w, h) = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
        let mut pm = Pixmap::new(w, h)?;
        unsafe {
            if wgc.staging.as_ref().map(|s| (s.1, s.2)) != Some((w, h)) {
                let d = D3D11_TEXTURE2D_DESC {
                    Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default()
                };
                let mut t = None;
                wgc.dev.CreateTexture2D(&d, None, Some(&mut t)).ok()?;
                wgc.staging = Some((t?, w, h));
            }
            let st = &wgc.staging.as_ref()?.0;
            let bx = D3D11_BOX { left: r.left as u32, top: r.top as u32, front: 0, right: r.right as u32, bottom: r.bottom as u32, back: 1 };
            wgc.ctx.CopySubresourceRegion(st, 0, 0, 0, 0, tex, 0, Some(&bx));
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            wgc.ctx.Map(st, 0, D3D11_MAP_READ, 0, Some(&mut m)).ok()?;
            let src = std::slice::from_raw_parts(m.pData as *const u8, m.RowPitch as usize * h as usize);
            let row = w as usize * 4;
            let dst = pm.data_mut();
            for y in 0..h as usize {
                let s = &src[y * m.RowPitch as usize..][..row];
                dst[y * row..][..row].copy_from_slice(s);
            }
            wgc.ctx.Unmap(st, 0);
            normalize_captured_bgra(dst, is_layered);
        }
        Some(pm)
    }

    /// Captures `hwnd`'s slice under `region` via `PrintWindow(PW_RENDERFULLCONTENT)`.
    /// Works on VirtualBox VBoxSVGA, low-VRAM adapters, and Windows 10 with zero yellow borders.
    /// Skips unresponsive, fullscreen borderless/GPU, or recently-stalled windows so they render
    /// through real DWM translucent frosted glass (`punch_unreadable`) instead of stalling or turning black.
    fn capture_print_window(&mut self, hwnd: HWND, ext_rect: RECT, region: RECT) -> Option<Strip> {
        let hv = hwnd.0 as isize;
        let now = now_ms();
        if let Ok(mut map) = self.blocked_hwnds.lock() {
            map.retain(|_, &mut until| until > now);
            if map.contains_key(&hv) {
                return None;
            }
        }
        unsafe {
            if IsHungAppWindow(hwnd).as_bool() {
                return None;
            }
            let mut wr = RECT::default();
            if GetWindowRect(hwnd, &mut wr).is_err() {
                return None;
            }
            // Captionless fullscreen apps/games (e.g. DirectX/Vulkan borderless) often stall or return
            // black frames on PrintWindow; let DWM composite real live translucent glass over them.
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            if (style & WS_CAPTION.0) != WS_CAPTION.0 {
                use windows::Win32::Graphics::Gdi::{
                    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
                };
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                    let mr = mi.rcMonitor;
                    if wr.left <= mr.left + 2
                        && wr.top <= mr.top + 2
                        && wr.right >= mr.right - 2
                        && wr.bottom >= mr.bottom - 2
                    {
                        return None;
                    }
                }
            }
            // Fast 60 ms responsiveness probe before synchronous PrintWindow so a busy app never
            // stalls the capture worker for 3 s.
            let mut _probe_res: usize = 0;
            if SendMessageTimeoutW(
                hwnd,
                WM_NULL,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                60,
                Some(&mut _probe_res),
            ) == windows::Win32::Foundation::LRESULT(0)
            {
                return None;
            }
            let crop = compute_print_window_crop(
                PxRect::new(wr.left, wr.top, wr.right, wr.bottom),
                PxRect::new(ext_rect.left, ext_rect.top, ext_rect.right, ext_rect.bottom),
                PxRect::new(region.left, region.top, region.right, region.bottom),
            )?;
            let ww = (wr.right - wr.left) as u32;
            let wh = (wr.bottom - wr.top) as u32;
            let scratch = PwScratch::ensure(&mut self.pw_scratch, ww, wh)?;
            let buf = std::slice::from_raw_parts_mut(scratch.bits, (ww as usize) * (wh as usize) * 4);
            buf.fill(0);
            self.shared.capturing_hwnd.store(hv, Ordering::Relaxed);
            let ok = PrintWindow(hwnd, scratch.dc, PRINT_WINDOW_FLAGS(2)).as_bool()
                || PrintWindow(hwnd, scratch.dc, PRINT_WINDOW_FLAGS(0)).as_bool();
            self.shared.capturing_hwnd.store(0, Ordering::Relaxed);
            if !ok {
                return None;
            }
            let cw = (crop.src.right - crop.src.left) as u32;
            let ch = (crop.src.bottom - crop.src.top) as u32;
            let mut pm = Pixmap::new(cw, ch)?;
            let dst = pm.data_mut();
            let stride = ww as usize * 4;
            let row_bytes = cw as usize * 4;
            let sx = crop.src.left as usize * 4;
            for y in 0..ch as usize {
                let sy = (crop.src.top as usize + y) * stride + sx;
                dst[y * row_bytes..][..row_bytes].copy_from_slice(&buf[sy..sy + row_bytes]);
            }
            let is_layered = (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED.0) != 0;
            normalize_captured_bgra(dst, is_layered);
            let screen = RECT {
                left: crop.screen.left,
                top: crop.screen.top,
                right: crop.screen.right,
                bottom: crop.screen.bottom,
            };
            Some((screen, Arc::new(pm)))
        }
    }

    /// Bring the captures in line with the windows behind `region` (screen pixels) and re-read the strips
    /// that changed. True when what the dock shows (or polling state) changed.
    fn update(&mut self, region: RECT, force_pw_refresh: bool) -> bool {
        let list = windows_under(&region);
        let region_moved = region != self.region;
        self.region = region;
        let before = self.caps.len();
        self.caps.retain(|h, _| list.iter().any(|(w, _)| w == h));
        let mut changed = self.caps.len() != before;
        let order: Vec<isize> = list.iter().map(|(h, _)| *h).collect();
        changed |= order != self.order;
        self.order = order;

        let mut next_unreadable = Vec::new();
        let mut next_needs_pw_poll = false;

        for (h, rect) in &list {
            if !self.caps.contains_key(h) {
                let cap = self.start_wgc(*h).unwrap_or_else(|| Cap {
                    live: None,
                    latest: None,
                    wgc_tried: true,
                    rect: RECT::default(),
                    crop: None,
                    closer: None,
                });
                self.caps.insert(*h, cap);
            } else if self.wgc.is_some()
                && !NO_BORDERLESS.load(Ordering::Relaxed)
                && self.caps.get(h).is_some_and(|c| !c.wgc_tried)
            {
                if let Some(c) = self.start_wgc(*h) {
                    self.caps.insert(*h, c);
                } else if let Some(c) = self.caps.get_mut(h) {
                    c.wgc_tried = true;
                }
            }

            let cr = *rect;
            let hwnd = HWND(*h as *mut _);
            let is_layered = unsafe { (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED.0) != 0 };

            // 1. Prefer live WGC texture when available.
            let wgc_sample = self.caps.get(h).and_then(|cap| {
                let latest = cap.latest.as_ref()?.clone();
                let mut l = latest.get().lock().ok()?;
                let tex = l.tex.clone()?;
                let need_read = l.fresh || region_moved || cap.rect != cr || cap.crop.is_none();
                l.fresh = false;
                let (tw, th) = (l.w as i32, l.h as i32);
                Some((tex, tw, th, need_read))
            });

            if let Some((tex, tw, th, need_read)) = wgc_sample {
                if need_read {
                    let crop = intersect(&cr, &region).and_then(|vis| {
                        let t = RECT {
                            left: (vis.left - cr.left).clamp(0, tw),
                            top: (vis.top - cr.top).clamp(0, th),
                            right: (vis.right - cr.left).clamp(0, tw),
                            bottom: (vis.bottom - cr.top).clamp(0, th),
                        };
                        (t.right > t.left && t.bottom > t.top).then_some(())?;
                        let pm = self.read_wgc(&tex, t, is_layered)?;
                        Some((
                            RECT {
                                left: cr.left + t.left,
                                top: cr.top + t.top,
                                right: cr.left + t.right,
                                bottom: cr.top + t.bottom,
                            },
                            Arc::new(pm),
                        ))
                    });
                    if let Some(cap) = self.caps.get_mut(h) {
                        let same = match (&cap.crop, &crop) {
                            (Some((ra, a)), Some((rb, b))) => ra == rb && a.data() == b.data(),
                            (None, None) => true,
                            _ => false,
                        };
                        changed |= !same;
                        cap.rect = cr;
                        cap.crop = crop;
                    }
                }
                continue;
            }

            // 2. Fallback to PrintWindow(PW_RENDERFULLCONTENT) (VBoxSVGA, Win10, low-VRAM, or pre-first WGC frame).
            next_needs_pw_poll = true;
            let need_pw = self.caps.get(h).is_some_and(|cap| {
                force_pw_refresh || region_moved || cap.rect != cr || cap.crop.is_none()
            });
            if need_pw {
                let crop = self.capture_print_window(hwnd, cr, region);
                if let Some(cap) = self.caps.get_mut(h) {
                    let same = match (&cap.crop, &crop) {
                        (Some((ra, a)), Some((rb, b))) => ra == rb && a.data() == b.data(),
                        (None, None) => true,
                        _ => false,
                    };
                    changed |= !same;
                    cap.rect = cr;
                    cap.crop = crop;
                }
            }
            if self.caps.get(h).is_some_and(|c| c.crop.is_none()) {
                if let Some(vis) = intersect(&cr, &region) {
                    next_unreadable.push(vis);
                }
            }
        }

        if next_unreadable != self.unreadable || next_needs_pw_poll != self.needs_pw_poll {
            self.unreadable = next_unreadable;
            self.needs_pw_poll = next_needs_pw_poll;
            changed = true;
        }
        changed
    }

    /// The crops to draw, bottom to top.
    fn strips(&self) -> Vec<Strip> {
        self.order.iter().rev().filter_map(|h| self.caps.get(h)?.crop.clone()).collect()
    }
}

/// The dock's side. Nothing here waits on the worker: jobs go out on a channel, strips come back through
/// `Shared::out` (WM_BACKDROP 2 says when).
pub struct Backdrop {
    notify: isize,
    pending: Arc<AtomicBool>,
    shared: Arc<Shared>,
    wgc_enabled: Arc<AtomicBool>,
    blocked_hwnds: Arc<Mutex<HashMap<isize, u64>>>,
    jobs: Option<Sender<Job>>, // None: live capture paused in cooldown (plate renders translucent frosted glass)
    restarts: u32,
    last_restart_ms: u64,
    degraded_since_ms: u64,
    strips: Vec<Strip>,
    unreadable: Vec<RECT>,
    needs_pw_poll: bool,
    region: RECT,
    hooks: Vec<HWINEVENTHOOK>,
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        self.jobs = None;
        for h in self.hooks.drain(..) {
            if !h.0.is_null() {
                unsafe {
                    let _ = UnhookWinEvent(h);
                }
            }
        }
    }
}

impl Backdrop {
    pub fn new(notify: HWND, primary: bool) -> Option<Backdrop> {
        // Never run DXGI or WinRT `GraphicsCaptureSession::IsSupported()` synchronously on the UI thread:
        // a broken CaptureService can stall DCOM for 120 s and freeze Dock startup. Probe off-UI in the worker.
        unsafe {
            let notify = notify.0 as isize;
            let pending = Arc::new(AtomicBool::new(false));
            let shared = Arc::new(Shared::default());
            let wgc_enabled = Arc::new(AtomicBool::new(false));
            let blocked_hwnds = Arc::new(Mutex::new(HashMap::new()));
            let jobs = Some(spawn_worker(
                notify,
                pending.clone(),
                shared.clone(),
                wgc_enabled.clone(),
                blocked_hwnds.clone(),
                true,
            )?);
            let mut hooks = Vec::with_capacity(4);
            if primary {
                NOTIFY.set(notify);
                for (a, b) in [(0x0003u32, 0x0003u32), (0x0016, 0x0017), (0x8001, 0x8003), (0x800B, 0x800B)] {
                    let hk = SetWinEventHook(a, b, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
                    if !hk.0.is_null() {
                        hooks.push(hk);
                    }
                }
            }
            Some(Backdrop {
                notify,
                pending,
                shared,
                wgc_enabled,
                blocked_hwnds,
                jobs,
                restarts: 0,
                last_restart_ms: 0,
                degraded_since_ms: 0,
                strips: Vec::new(),
                unreadable: Vec::new(),
                needs_pw_poll: false,
                region: RECT::default(),
                hooks,
            })
        }
    }

    pub fn engine_name(&self) -> &'static str {
        if self.wgc_enabled.load(Ordering::Acquire) { "wgc+print_window" } else { "print_window" }
    }

    /// True when at least one window behind the dock is being captured via `PrintWindow` (needs periodic poll).
    pub fn needs_poll(&self) -> bool {
        self.needs_pw_poll
    }

    /// The dock handled a WM_BACKDROP: let the next one through.
    pub fn handled(&self, layout: bool) {
        if layout {
            LAYOUT_PENDING.set(false);
        } else {
            self.pending.store(false, Ordering::Release);
        }
    }

    /// Stop every capture (dock hidden, or no glass wanted).
    pub fn clear(&mut self) {
        self.strips.clear();
        self.unreadable.clear();
        self.needs_pw_poll = false;
        self.region = RECT::default(); // start again on the next render
        self.send(Job::Clear);
    }

    /// Ask the worker to bring the captures in line with the windows behind `region` (screen pixels). True when
    /// what the dock shows changed since the last call: strips arrived, or a stuck worker was dropped.
    pub fn update(&mut self, region: RECT) -> bool {
        self.region = region;
        self.send(Job::Update { region, poll: false });
        self.take()
    }

    /// Requests a non-blocking `PrintWindow` content refresh for windows currently overlapping the dock.
    pub fn poll(&mut self) {
        if self.region.right > self.region.left && self.region.bottom > self.region.top {
            self.send(Job::Update { region: self.region, poll: true });
        }
    }

    /// Take the strips the worker finished. True when there were any, or the glass switched fallback mode.
    pub fn take(&mut self) -> bool {
        let mut changed = self.check_stuck();
        if self.jobs.is_none()
            && self.degraded_since_ms != 0
            && now_ms().saturating_sub(self.degraded_since_ms) >= DEGRADED_RECOVERY_MS
        {
            // Automatically revive capture after cooldown so transient GPU/app stalls never kill live glass forever.
            self.restarts = 0;
            self.degraded_since_ms = 0;
            self.replace_worker("cooldown_recovery");
            if let Some(tx) = &self.jobs {
                if self.region.right > self.region.left && self.region.bottom > self.region.top {
                    let _ = tx.send(Job::Update { region: self.region, poll: false });
                }
            }
            changed = true;
        }
        if let Ok(mut o) = self.shared.out.try_lock() {
            if let Some(v) = o.take() {
                self.strips = v.strips;
                self.unreadable = v.unreadable;
                self.needs_pw_poll = v.needs_pw_poll;
                changed = true;
            }
        }
        changed
    }

    fn send(&mut self, job: Job) {
        let Some(tx) = &self.jobs else { return };
        if let Err(e) = tx.send(job) {
            // the worker ended (its device was lost): start another
            self.replace_worker("capture worker ended");
            if let Some(tx) = &self.jobs {
                let _ = tx.send(e.0);
            }
        }
    }

    /// A job running for STUCK_MS: leave that worker (and its device) behind and start a fresh one.
    fn check_stuck(&mut self) -> bool {
        let since = self.shared.busy_since.load(Ordering::Relaxed);
        if self.jobs.is_none() || since == 0 || now_ms().saturating_sub(since) < STUCK_MS {
            return false;
        }
        let offending = self.shared.capturing_hwnd.load(Ordering::Relaxed);
        if offending != 0 {
            if let Ok(mut map) = self.blocked_hwnds.lock() {
                map.insert(offending, now_ms() + BLOCKED_HWND_COOLDOWN_MS);
            }
        }
        let threads = [
            ("glass-capture", self.shared.worker.load(Ordering::Relaxed)),
            ("capture-close", self.shared.closer.load(Ordering::Relaxed)),
        ];
        crate::hang::report_threads("live glass capture stuck for 3 s, worker replaced", &threads);
        self.replace_worker("stuck");
        if let Some(tx) = &self.jobs {
            let _ = tx.send(Job::Update { region: self.region, poll: false });
        }
        self.strips.clear();
        self.unreadable.clear();
        self.needs_pw_poll = false;
        true
    }

    fn replace_worker(&mut self, _why: &str) {
        self.jobs = None;
        let now = now_ms();
        if self.last_restart_ms != 0 && now.saturating_sub(self.last_restart_ms) >= RESTART_RESET_MS {
            self.restarts = 0;
        }
        self.last_restart_ms = now;
        self.restarts += 1;
        if self.restarts > MAX_RESTARTS {
            self.degraded_since_ms = now;
            return; // render translucent frosted glass until cooldown expires
        }
        // If WGC hung once, drop back to pure PrintWindow on the replacement worker.
        self.wgc_enabled.store(false, Ordering::Release);
        // Lock-free generation bump: UI thread never touches `CAP_DEV.lock()`.
        CAP_DEV_GEN.fetch_add(1, Ordering::AcqRel);
        self.shared = Arc::new(Shared::default());
        self.pending = Arc::new(AtomicBool::new(false));
        self.jobs = spawn_worker(
            self.notify,
            self.pending.clone(),
            self.shared.clone(),
            self.wgc_enabled.clone(),
            self.blocked_hwnds.clone(),
            false,
        );
    }

    pub fn region(&self) -> RECT {
        self.region
    }

    /// Draw the captured windows, bottom to top, over `out` (the wallpaper under `region` already in it).
    pub fn draw(&self, region: RECT, out: &mut Pixmap) {
        for (r, pm) in &self.strips {
            out.draw_pixmap(r.left - region.left, r.top - region.top, pm.as_ref().as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
    }

    /// Converts any area overlapped by an unreadable (e.g. elevated Admin, fullscreen GPU, or busy)
    /// window — or the entire plate while capture is in cooldown (`self.jobs.is_none()`) — from opaque
    /// wallpaper into bright translucent frosted glass so live content behind the dock always shines through.
    pub fn punch_unreadable(&self, layer: &mut Pixmap, layer_screen_x: i32, layer_screen_y: i32) {
        let degraded = self.jobs.is_none();
        if !degraded && self.unreadable.is_empty() {
            return;
        }
        let (lw, lh) = (layer.width() as i32, layer.height() as i32);
        let data = layer.data_mut();
        let punch_rect = |data: &mut [u8], x0: i32, y0: i32, x1: i32, y1: i32| {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * lw + x) * 4) as usize;
                    let cov = data[i + 3] as u32;
                    if cov == 0 {
                        continue;
                    }
                    // Bright translucent frosted glass (rgba 245, 245, 248, 0x4C) preserving anti-aliased corner coverage.
                    let a = (0x4C * cov + 127) / 255;
                    let rgb = (0xF5 * a + 127) / 255;
                    data[i] = rgb as u8;
                    data[i + 1] = rgb as u8;
                    data[i + 2] = rgb as u8;
                    data[i + 3] = a as u8;
                }
            }
        };
        if degraded {
            punch_rect(data, 0, 0, lw, lh);
            return;
        }
        for ur in &self.unreadable {
            let x0 = (ur.left - layer_screen_x).clamp(0, lw);
            let y0 = (ur.top - layer_screen_y).clamp(0, lh);
            let x1 = (ur.right - layer_screen_x).clamp(0, lw);
            let y1 = (ur.bottom - layer_screen_y).clamp(0, lh);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            punch_rect(data, x0, y0, x1, y1);
        }
    }
}
