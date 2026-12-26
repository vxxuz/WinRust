//! On-demand Hardware Monitor telemetry worker (`island-hwmon`) for Dynamic Island
//! `Tab #4 / HardwareMonitor = 3` (`R5`, `ADR-10`).
//!
//! Selective adaptation from `Rover1218/PixelPerch` 1.3.0 (`src/taskmgr/{sys,sampler}.rs` and
//! `src/widgets/drives.rs`, MIT) using official user-mode Windows APIs only (`0` kernel drivers,
//! `0` `WinRing0`, `0` imports of `fan.rs`, full 64-bit DXGI LUID Optimus sleep guard, lazy
//! `nvml.dll` via `LoadLibraryExW(..., None, LOAD_LIBRARY_SEARCH_SYSTEM32)`, `150 ms` slow-query
//! detection with `30_000 ms` backoff, and `Drop` cleanup). Unavailable sensors yield `None`
//! (`"N/A"`), never fake zero degrees.

use std::ffi::c_void;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{s, w, BSTR, HSTRING, PCWSTR, VARIANT};
use windows::Win32::Foundation::{CloseHandle, FreeLibrary, FILETIME, HMODULE};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::Com::{
    CoCreateInstance, CoSetProxyBlanket, CLSCTX_INPROC_SERVER, EOAC_NONE,
    RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, VirtualQuery, FILE_MAP_READ,
    MEMORY_BASIC_INFORMATION,
};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_MORE_DATA,
};
use windows::Win32::System::SystemInformation::{
    GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::System::Wmi::{
    IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY,
};

// Unified with `crate::visual_tokens` (`v3.1.0`)
const ISLAND_TIMEOUT_WMI_MS: i32 = crate::visual_tokens::ISLAND_TIMEOUT_WMI_MS as i32;
const WBEM_FLAG_CONNECT_USE_MAX_WAIT: i32 = 0x80;
const WBEM_S_TIMEDOUT_HR: i32 = 0x0004_0004;

const STATUS_LOADING: u8 = 0;
const STATUS_READY: u8 = 1;
const STATUS_TIMED_OUT: u8 = 2;

use crate::island_fsm::ISLAND_MASK_HWMON;
use crate::island_hwmon_model::{
    deci_kelvin_to_c, gpu_percent, kelvin_to_c, luid_busy, sanitize_temp_c, sort_drives,
    system_cpu_pct, DriveInfo, HwMonSnapshot, DRIVE_EVERY_TICKS, FIRST_SAMPLE_MS, GPU_BACKOFF_MS,
    GPU_SLOW_MS, SAMPLE_MS, TEMP_EVERY_TICKS,
};
use crate::net_model::lock_unpoisoned;
use crate::winrust_adapter::spawn_guarded;

const DRIVE_FIXED: u32 = 3;
const NVIDIA_VENDOR_ID: u32 = 0x10DE;
const MICROSOFT_VENDOR_ID: u32 = 0x1414;
const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;
const NVML_TEMPERATURE_GPU: u32 = 0;
const KMTQAITYPE_ADAPTERPERFDATA: u32 = 62;
const HWINFO_SM2_SIGNATURE: u32 = 0x5369_5748; // "HWiS"
const HWINFO_SENSOR_TYPE_TEMP: u32 = 1;
const WINRUST_LHM_MAGIC: u32 = 0x574C_484D; // "WLHM"
const WINRUST_LHM_STALE_MS: u64 = 15_000;

#[link(name = "gdi32")]
extern "system" {
    fn D3DKMTOpenAdapterFromLuid(p: *mut D3dkmtOpenFromLuid) -> i32;
    fn D3DKMTQueryAdapterInfo(p: *mut D3dkmtQueryAdapterInfo) -> i32;
    fn D3DKMTCloseAdapter(p: *mut u32) -> i32;
}

#[repr(C)]
struct D3dkmtOpenFromLuid {
    low: u32,
    high: i32,
    handle: u32,
}

#[repr(C)]
struct D3dkmtQueryAdapterInfo {
    handle: u32,
    ty: u32,
    data: *mut c_void,
    size: u32,
}

#[derive(Clone, Copy)]
struct GpuAdapter {
    vendor_id: u32,
    luid_high: u32,
    luid_low: u32,
}

type PdhQuery = isize;
type PdhCounter = isize;

enum Cmd {
    RetryWmi,
    Stop,
}

/// Async health status exposed for `M-D4` Dynamic Island Hardware Monitor tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwMonStatus {
    Loading,
    Ready,
    TimedOut,
}

/// Non-blocking UI-thread handle to the on-demand `island-hwmon` worker.
pub struct HwMonService {
    shared: Arc<Mutex<HwMonSnapshot>>,
    in_flight: Arc<AtomicBool>,
    want_run: Arc<AtomicBool>,
    status: Arc<AtomicU8>,
    cmd: Option<Sender<Cmd>>,
}

impl HwMonService {
    /// Creates an idle service (`0` background threads until [`Self::start`] is called).
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Mutex::new(HwMonSnapshot::default())),
            in_flight: Arc::new(AtomicBool::new(false)),
            want_run: Arc::new(AtomicBool::new(false)),
            status: Arc::new(AtomicU8::new(STATUS_LOADING)),
            cmd: None,
        }
    }

    /// Starts the on-demand sampling thread if not already running (guaranteed `<= 1` live worker
    /// even across rapid 10× close/reopen cycles).
    pub fn start(&mut self) {
        self.want_run.store(true, Ordering::Release);
        if self.cmd.is_some() {
            return;
        }
        if self.in_flight.swap(true, Ordering::AcqRel) {
            // A previous worker is still winding down and will observe `want_run == true`
            // or release `in_flight` shortly; avoid spawning duplicate threads.
            return;
        }
        self.status.store(STATUS_LOADING, Ordering::Release);
        let (tx, rx) = mpsc::channel();
        let shared = Arc::clone(&self.shared);
        let in_flight = Arc::clone(&self.in_flight);
        let want_run = Arc::clone(&self.want_run);
        let status = Arc::clone(&self.status);
        self.cmd = Some(tx);
        spawn_guarded(
            "island-hwmon",
            AssertUnwindSafe(move || run_worker(shared, rx, in_flight, want_run, status)),
        );
    }

    /// Retries WMI thermal query after a 3 s timeout (`M-D4` Retry CTA).
    pub fn retry(&mut self) {
        self.status.store(STATUS_LOADING, Ordering::Release);
        if let Some(tx) = self.cmd.as_ref() {
            if tx.send(Cmd::RetryWmi).is_ok() {
                crate::island::notify_data(ISLAND_MASK_HWMON);
                return;
            }
            self.cmd = None;
        }
        self.start();
        crate::island::notify_data(ISLAND_MASK_HWMON);
    }

    /// Signals the sampling thread to stop immediately without blocking (`0` `join()` on UI).
    pub fn stop(&mut self) {
        self.want_run.store(false, Ordering::Release);
        if let Some(tx) = self.cmd.take() {
            let _ = tx.send(Cmd::Stop);
        }
    }

    /// Current async state (`Loading` / `Ready` / `TimedOut`) for `M-D4`.
    pub fn status(&self) -> HwMonStatus {
        match self.status.load(Ordering::Acquire) {
            STATUS_READY => HwMonStatus::Ready,
            STATUS_TIMED_OUT => HwMonStatus::TimedOut,
            _ => HwMonStatus::Loading,
        }
    }

    /// Returns the latest telemetry snapshot copied from the shared slot.
    pub fn snapshot(&self) -> HwMonSnapshot {
        lock_unpoisoned(&self.shared).clone()
    }
}

impl Drop for HwMonService {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_worker(
    shared: Arc<Mutex<HwMonSnapshot>>,
    rx: Receiver<Cmd>,
    in_flight: Arc<AtomicBool>,
    want_run: Arc<AtomicBool>,
    status: Arc<AtomicU8>,
) {
    struct InFlightGuard(Arc<AtomicBool>);
    impl Drop for InFlightGuard {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }
    let _in_flight_guard = InFlightGuard(in_flight);
    let _com = crate::hang::ComGuard::init_mta();

    let mut sampler = Sampler::new();
    let initial = sampler.prime();
    publish(&shared, initial);

    let mut wait = Duration::from_millis(FIRST_SAMPLE_MS);
    loop {
        match rx.recv_timeout(wait) {
            Ok(Cmd::Stop) => {
                if !want_run.load(Ordering::Acquire) {
                    break;
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Ok(Cmd::RetryWmi) => {
                sampler.reset_wmi();
                status.store(STATUS_LOADING, Ordering::Release);
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if !want_run.load(Ordering::Acquire) {
            break;
        }
        let snap = sampler.sample();
        let next_st = if sampler.wmi_timed_out {
            STATUS_TIMED_OUT
        } else {
            STATUS_READY
        };
        status.store(next_st, Ordering::Release);
        publish(&shared, snap);
        wait = Duration::from_millis(SAMPLE_MS);
    }
}

fn publish(shared: &Mutex<HwMonSnapshot>, snap: HwMonSnapshot) {
    *lock_unpoisoned(shared) = snap;
    crate::island::notify_data(ISLAND_MASK_HWMON);
}

struct Sampler {
    pdh: Option<Pdh>,
    gpu_adapters: Vec<GpuAdapter>,
    nvml: Option<Nvml>,
    nvml_failed: bool,
    next_nvml: Option<Instant>,
    wmi_attempted: bool,
    wmi_timed_out: bool,
    wmi: Option<IWbemServices>,
    ext_wmi_next_try: Option<Instant>,
    ext_wmi: Option<IWbemServices>,
    prev_sys: Option<(u64, u64)>,
    last_cpu_temp: Option<f32>,
    last_gpu_temp: Option<f32>,
    last_drives: Vec<DriveInfo>,
    tick: u32,
}

impl Sampler {
    fn new() -> Self {
        Self {
            pdh: Pdh::open(),
            gpu_adapters: enumerate_gpu_adapters(),
            nvml: None,
            nvml_failed: false,
            next_nvml: None,
            wmi_attempted: false,
            wmi_timed_out: false,
            wmi: None,
            ext_wmi_next_try: None,
            ext_wmi: None,
            prev_sys: None,
            last_cpu_temp: None,
            last_gpu_temp: None,
            last_drives: Vec::new(),
            tick: 0,
        }
    }

    fn prime(&mut self) -> HwMonSnapshot {
        self.prev_sys = read_system_times();
        if let Some(pdh) = self.pdh.as_ref() {
            pdh.collect();
        }
        let (ram_used_bytes, ram_total_bytes) = read_memory();
        self.last_drives = read_drives();
        HwMonSnapshot {
            cpu_pct: None,
            cpu_temp_c: None,
            gpu_pct: None,
            gpu_temp_c: None,
            ram_used_bytes,
            ram_total_bytes,
            drives: self.last_drives.clone(),
        }
    }

    fn sample(&mut self) -> HwMonSnapshot {
        self.tick = self.tick.wrapping_add(1);

        let sys_now = read_system_times();
        let cpu_pct = match (self.prev_sys, sys_now) {
            (Some(prev), Some(cur)) => system_cpu_pct(prev, cur),
            _ => None,
        };
        self.prev_sys = sys_now;

        let gpu_instances = match self.pdh.as_ref() {
            Some(pdh) => {
                pdh.collect();
                pdh.gpu_instances()
            }
            None => Vec::new(),
        };
        let gpu_pct = gpu_percent(&gpu_instances);

        if self.tick == 1 || self.tick % TEMP_EVERY_TICKS == 0 {
            self.last_cpu_temp = self.read_cpu_temp();
            self.last_gpu_temp = self.read_gpu_temp(&gpu_instances);
        }

        if self.tick % DRIVE_EVERY_TICKS == 0 {
            self.last_drives = read_drives();
        }

        let (ram_used_bytes, ram_total_bytes) = read_memory();
        HwMonSnapshot {
            cpu_pct,
            cpu_temp_c: self.last_cpu_temp,
            gpu_pct,
            gpu_temp_c: self.last_gpu_temp,
            ram_used_bytes,
            ram_total_bytes,
            drives: self.last_drives.clone(),
        }
    }

    fn reset_wmi(&mut self) {
        self.wmi_attempted = false;
        self.wmi_timed_out = false;
        self.wmi = None;
        self.ext_wmi_next_try = None;
        self.ext_wmi = None;
    }

    fn read_ext_monitor_temps(&mut self) -> (Option<f32>, Option<f32>) {
        // 0. Bundled headless WinRustLhmSensor shared memory (< 0.01 ms, zero WMI overhead).
        let (wlhm_cpu, wlhm_gpu) = read_winrust_lhm_shm();
        if wlhm_cpu.is_some() || wlhm_gpu.is_some() {
            return (wlhm_cpu, wlhm_gpu);
        }
        // 1. HWiNFO64 shared memory (read-only user-mode memory map, < 0.1 ms).
        let (hw_cpu, hw_gpu) = read_hwinfo_temps();
        if hw_cpu.is_some() || hw_gpu.is_some() {
            return (hw_cpu, hw_gpu);
        }
        // 2. LibreHardwareMonitor / OpenHardwareMonitor WMI (re-probe every 5 s if absent).
        if self.ext_wmi.is_none() {
            let now = Instant::now();
            if self.ext_wmi_next_try.is_none_or(|t| now >= t) {
                self.ext_wmi_next_try = Some(now + Duration::from_secs(5));
                self.ext_wmi = connect_wmi_namespace("root\\LibreHardwareMonitor")
                    .or_else(|| connect_wmi_namespace("root\\OpenHardwareMonitor"));
            }
        }
        if let Some(svc) = self.ext_wmi.as_ref() {
            let (lhm_cpu, lhm_gpu, ok) = read_lhm_wmi_temps(svc);
            if !ok {
                self.ext_wmi = None;
            }
            if lhm_cpu.is_some() || lhm_gpu.is_some() {
                return (lhm_cpu, lhm_gpu);
            }
        }
        (None, None)
    }

    fn read_cpu_temp(&mut self) -> Option<f32> {
        // 1. User-mode hardware monitor telemetry (HWiNFO / LibreHardwareMonitor / OpenHardwareMonitor).
        let (ext_cpu, _) = self.read_ext_monitor_temps();
        if ext_cpu.is_some() {
            self.wmi_timed_out = false;
            return ext_cpu;
        }
        // 2. Windows PDH Thermal Zone counters.
        if let Some(pdh) = self.pdh.as_ref() {
            if let Some(t) = pdh.cpu_temp_c() {
                self.wmi_timed_out = false;
                return Some(t);
            }
        }
        // 3. Windows ACPI thermal zones via WMI (`root\wmi`).
        if !self.wmi_attempted {
            self.wmi_attempted = true;
            let t0 = Instant::now();
            self.wmi = connect_wmi_namespace("root\\wmi");
            if self.wmi.is_none() && t0.elapsed() >= Duration::from_millis(ISLAND_TIMEOUT_WMI_MS as u64) {
                self.wmi_timed_out = true;
                return None;
            }
        }
        match self.wmi.as_ref().map(read_wmi_acpi_temp_c) {
            Some(WmiTempRead::Value(v)) => {
                self.wmi_timed_out = false;
                v
            }
            Some(WmiTempRead::TimedOut) => {
                self.wmi_timed_out = true;
                None
            }
            None => None,
        }
    }

    fn read_gpu_temp(&mut self, gpu_instances: &[(String, f64)]) -> Option<f32> {
        let multi_gpu = self.gpu_adapters.len() > 1;
        // 1. Official Windows WDDM D3DKMT_ADAPTER_PERFDATA (works for AMD Radeon, Intel, and NVIDIA).
        let mut best_d3d: Option<f32> = None;
        for &ad in &self.gpu_adapters {
            // Optimus laptop sleep guard: skip idle discrete NVIDIA adapter on multi-GPU systems.
            if multi_gpu
                && ad.vendor_id == NVIDIA_VENDOR_ID
                && !luid_busy(gpu_instances, (ad.luid_high, ad.luid_low))
            {
                continue;
            }
            if let Some(t) = d3dkmt_gpu_temp_c(ad.luid_low, ad.luid_high as i32) {
                best_d3d = Some(best_d3d.map_or(t, |cur| cur.max(t)));
            }
        }
        if best_d3d.is_some() {
            return best_d3d;
        }

        // 2. Fallback: HWiNFO / LibreHardwareMonitor GPU sensor if running.
        let (_, ext_gpu) = self.read_ext_monitor_temps();
        if ext_gpu.is_some() {
            return ext_gpu;
        }

        // 3. Fallback: NVML for NVIDIA adapters when D3DKMT doesn't report temperature.
        let has_nvidia = self.gpu_adapters.iter().any(|a| a.vendor_id == NVIDIA_VENDOR_ID);
        if !has_nvidia || self.nvml_failed {
            return None;
        }
        if self.next_nvml.is_some_and(|until| Instant::now() < until) {
            return None;
        }
        let awake = !multi_gpu
            || self
                .gpu_adapters
                .iter()
                .filter(|a| a.vendor_id == NVIDIA_VENDOR_ID)
                .any(|a| luid_busy(gpu_instances, (a.luid_high, a.luid_low)));
        if !awake {
            return None;
        }
        if self.nvml.is_none() {
            self.nvml = Nvml::load();
            if self.nvml.is_none() {
                self.nvml_failed = true;
                return None;
            }
        }
        let t0 = Instant::now();
        let raw = self.nvml.as_ref().and_then(Nvml::temperature);
        if t0.elapsed().as_millis() > GPU_SLOW_MS {
            self.next_nvml = Some(Instant::now() + Duration::from_millis(GPU_BACKOFF_MS));
            return None;
        }
        raw.and_then(|deg| sanitize_temp_c(deg as f32))
    }
}

fn filetime_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

fn read_system_times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: All three output pointers are valid initialized stack `FILETIME` values.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some((filetime_u64(idle), filetime_u64(kernel).saturating_add(filetime_u64(user))))
}

fn read_memory() -> (u64, u64) {
    let mut mem = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `mem.dwLength` is set to `size_of::<MEMORYSTATUSEX>()` per Win32 contract.
    match unsafe { GlobalMemoryStatusEx(&mut mem) } {
        Ok(()) => (mem.ullTotalPhys.saturating_sub(mem.ullAvailPhys), mem.ullTotalPhys),
        Err(_) => (0, 0),
    }
}

fn read_drives() -> Vec<DriveInfo> {
    // SAFETY: `GetLogicalDrives` returns a bitmask of currently available drive letters.
    let mask = unsafe { GetLogicalDrives() };
    let mut drives: Vec<DriveInfo> = (0..26u8)
        .filter(|i| (mask & (1 << i)) != 0)
        .filter_map(|i| {
            let letter = char::from(b'A' + i);
            let root = HSTRING::from(format!("{letter}:\\"));
            // SAFETY: `root` is a valid NUL-terminated UTF-16 root path.
            if unsafe { GetDriveTypeW(&root) } != DRIVE_FIXED {
                return None;
            }
            let (mut free_avail, mut total) = (0u64, 0u64);
            // SAFETY: Uses `lpFreeBytesAvailableToCaller` to respect user disk quotas.
            unsafe { GetDiskFreeSpaceExW(&root, Some(&mut free_avail), Some(&mut total), None) }
                .ok()?;
            Some(DriveInfo {
                letter,
                used_bytes: total.saturating_sub(free_avail),
                total_bytes: total,
            })
        })
        .collect();
    sort_drives(&mut drives);
    drives
}

fn enumerate_gpu_adapters() -> Vec<GpuAdapter> {
    let mut adapters = Vec::new();
    // SAFETY: `CreateDXGIFactory1` creates a user-mode DXGI factory on the worker thread.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return adapters;
    };
    for idx in 0..8u32 {
        // SAFETY: `EnumAdapters1` / `GetDesc1` return `Err` past the last adapter.
        let desc = unsafe { factory.EnumAdapters1(idx).ok().and_then(|a| a.GetDesc1().ok()) };
        if let Some(d) = desc {
            if (d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0 || d.VendorId == MICROSOFT_VENDOR_ID {
                continue;
            }
            adapters.push(GpuAdapter {
                vendor_id: d.VendorId,
                luid_high: d.AdapterLuid.HighPart as u32,
                luid_low: d.AdapterLuid.LowPart,
            });
        }
    }
    adapters
}

/// Queries GPU temperature (°C) via Windows WDDM `D3DKMT_ADAPTER_PERFDATA` (works for AMD, Intel, NVIDIA).
fn d3dkmt_gpu_temp_c(luid_low: u32, luid_high: i32) -> Option<f32> {
    let mut open = D3dkmtOpenFromLuid {
        low: luid_low,
        high: luid_high,
        handle: 0,
    };
    // SAFETY: Valid `D3DKMT_OPENADAPTERFROMLUID` struct passed to `gdi32.dll`.
    if unsafe { D3DKMTOpenAdapterFromLuid(&mut open) } != 0 || open.handle == 0 {
        return None;
    }
    // `D3DKMT_ADAPTER_PERFDATA`: PhysicalAdapterIndex(u32)+pad(4), 5×u64, FanRPM(u32), Power(u32), Temperature(u32 in 0.1°C), PowerStateOverride(u8)
    let mut perf = [0u8; 64];
    let mut q = D3dkmtQueryAdapterInfo {
        handle: open.handle,
        ty: KMTQAITYPE_ADAPTERPERFDATA,
        data: perf.as_mut_ptr() as *mut c_void,
        size: perf.len() as u32,
    };
    // SAFETY: `open.handle` is a live adapter handle and `perf` is 64 bytes matching `D3DKMT_ADAPTER_PERFDATA`.
    let ok = unsafe { D3DKMTQueryAdapterInfo(&mut q) } == 0;
    let mut h = open.handle;
    // SAFETY: Closes the handle opened above.
    unsafe {
        let _ = D3DKMTCloseAdapter(&mut h);
    }
    if !ok {
        return None;
    }
    let tenths = u32::from_le_bytes([perf[56], perf[57], perf[58], perf[59]]);
    if tenths == 0 || tenths >= 1500 {
        return None;
    }
    sanitize_temp_c(tenths as f32 / 10.0)
}

struct Pdh {
    query: PdhQuery,
    gpu: Option<PdhCounter>,
    thermal_hp: Option<PdhCounter>,
    thermal_k: Option<PdhCounter>,
}

impl Pdh {
    fn open() -> Option<Self> {
        let mut query: PdhQuery = 0;
        // SAFETY: Opens a local PDH query handle; closed in `Drop`.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let add = |path: PCWSTR| -> Option<PdhCounter> {
            let mut counter: PdhCounter = 0;
            // SAFETY: `query` is open and `path` is a static NUL-terminated English counter wildcard.
            (unsafe { PdhAddEnglishCounterW(query, path, 0, &mut counter) } == 0)
                .then_some(counter)
        };
        Some(Self {
            query,
            gpu: add(w!("\\GPU Engine(*)\\Utilization Percentage")),
            thermal_hp: add(w!("\\Thermal Zone Information(*)\\High Precision Temperature")),
            thermal_k: add(w!("\\Thermal Zone Information(*)\\Temperature")),
        })
    }

    fn collect(&self) {
        // SAFETY: `self.query` is valid for the lifetime of `Pdh`.
        unsafe {
            let _ = PdhCollectQueryData(self.query);
        }
    }

    fn read_array(counter: PdhCounter) -> Vec<(String, f64)> {
        let (mut size, mut count) = (0u32, 0u32);
        // SAFETY: First call queries required buffer byte size without writing items.
        let st = unsafe {
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None)
        };
        if st != PDH_MORE_DATA || size == 0 {
            return Vec::new();
        }
        // `u64` backing ensures 8-byte alignment for `PDH_FMT_COUNTERVALUE_ITEM_W`.
        let words = (size as usize + 7) / 8;
        let mut buf = vec![0u64; words];
        let ptr = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        // SAFETY: `buf` is at least `size` bytes and 8-byte aligned; strings live inside `buf`.
        if unsafe {
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(ptr))
        } != 0
        {
            return Vec::new();
        }
        // SAFETY: `PdhGetFormattedCounterArrayW` populated `count` items inside `buf`.
        unsafe { std::slice::from_raw_parts(ptr, count as usize) }
            .iter()
            .filter(|item| item.FmtValue.CStatus == 0)
            .map(|item| {
                // SAFETY: `szName` points to a NUL-terminated UTF-16 string in `buf`.
                let name = unsafe { item.szName.to_string() }.unwrap_or_default();
                // SAFETY: `PDH_FMT_DOUBLE` selects the `doubleValue` union variant.
                let val = unsafe { item.FmtValue.Anonymous.doubleValue };
                (name, val)
            })
            .collect()
    }

    fn gpu_instances(&self) -> Vec<(String, f64)> {
        self.gpu.map(Self::read_array).unwrap_or_default()
    }

    fn cpu_temp_c(&self) -> Option<f32> {
        if let Some(c) = self.thermal_hp {
            let max_hp = Self::read_array(c)
                .into_iter()
                .filter_map(|(_, v)| deci_kelvin_to_c(v))
                .reduce(f32::max);
            if max_hp.is_some() {
                return max_hp;
            }
        }
        if let Some(c) = self.thermal_k {
            return Self::read_array(c)
                .into_iter()
                .filter_map(|(_, v)| kelvin_to_c(v))
                .reduce(f32::max);
        }
        None
    }
}

impl Drop for Pdh {
    fn drop(&mut self) {
        // SAFETY: `self.query` was opened by `PdhOpenQueryW` and has not been closed yet.
        unsafe {
            let _ = PdhCloseQuery(self.query);
        }
    }
}

fn connect_wmi_namespace(ns: &str) -> Option<IWbemServices> {
    // SAFETY: Worker thread initialized COM MTA with `WBEM_FLAG_CONNECT_USE_MAX_WAIT` (`0x80`).
    unsafe {
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
        let svc = loc
            .ConnectServer(
                &BSTR::from(ns),
                &BSTR::new(),
                &BSTR::new(),
                &BSTR::new(),
                WBEM_FLAG_CONNECT_USE_MAX_WAIT,
                &BSTR::new(),
                None,
            )
            .ok()?;
        let _ = CoSetProxyBlanket(
            &svc,
            10,
            0,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        );
        Some(svc)
    }
}

fn cstr_from_bytes(buf: &[u8]) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).trim().to_string()
}

fn cpu_temp_priority(name_lower: &str) -> u8 {
    if name_lower.contains("tctl/tdie")
        || name_lower.contains("cpu (tctl")
        || name_lower.contains("cpu package")
        || name_lower == "package"
        || name_lower.contains("core max")
    {
        3
    } else if name_lower.contains("tdie")
        || name_lower.contains("tctl")
        || name_lower.contains("ccd")
        || name_lower.contains("core average")
        || (name_lower.contains("cpu") && !name_lower.contains("gpu"))
    {
        2
    } else if name_lower.contains("core") && !name_lower.contains("gpu") {
        1
    } else {
        0
    }
}

/// Reads live CPU/GPU temperature from the bundled headless `WinRustLhmSensor.exe`
/// shared memory (`Global\WinRust_LHM_Temp`).
fn read_winrust_lhm_shm() -> (Option<f32>, Option<f32>) {
    // SAFETY: Read-only 32-byte shared memory map checked via `VirtualQuery` before reading.
    unsafe {
        let Ok(handle) = OpenFileMappingW(FILE_MAP_READ.0, false, w!("Global\\WinRust_LHM_Temp"))
        else {
            return (None, None);
        };
        let view = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, 32);
        if view.Value.is_null() {
            let _ = CloseHandle(handle);
            return (None, None);
        }
        let mut mbi = MEMORY_BASIC_INFORMATION::default();
        let region_size = if VirtualQuery(
            Some(view.Value),
            &mut mbi,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        ) != 0
        {
            mbi.RegionSize
        } else {
            0
        };
        let mut out = (None, None);
        if region_size >= 24 {
            let mut buf = [0u8; 24];
            std::ptr::copy_nonoverlapping(view.Value as *const u8, buf.as_mut_ptr(), 24);
            let magic = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
            let version = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
            let tick_ms = u64::from_le_bytes([
                buf[8], buf[9], buf[10], buf[11], buf[12], buf[13], buf[14], buf[15],
            ]);
            let now = GetTickCount64();
            if magic == WINRUST_LHM_MAGIC
                && version == 1
                && now.saturating_sub(tick_ms) <= WINRUST_LHM_STALE_MS
            {
                let cpu = f32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]);
                let gpu = f32::from_le_bytes([buf[20], buf[21], buf[22], buf[23]]);
                out = (sanitize_temp_c(cpu), sanitize_temp_c(gpu));
            }
        }
        let _ = UnmapViewOfFile(view);
        let _ = CloseHandle(handle);
        out
    }
}

/// Reads CPU & GPU temperatures from HWiNFO64 Shared Memory (`Global\HWiNFO_SENS_SM2`) if running.
fn read_hwinfo_temps() -> (Option<f32>, Option<f32>) {
    // SAFETY: Read-only shared memory map verified with `VirtualQuery` before reading any bytes.
    unsafe {
        let Ok(handle) = OpenFileMappingW(FILE_MAP_READ.0, false, w!("Global\\HWiNFO_SENS_SM2"))
        else {
            return (None, None);
        };
        let view = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, 0);
        if view.Value.is_null() {
            let _ = CloseHandle(handle);
            return (None, None);
        }
        let mut mbi = MEMORY_BASIC_INFORMATION::default();
        let region_size = if VirtualQuery(
            Some(view.Value),
            &mut mbi,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        ) != 0
        {
            mbi.RegionSize
        } else {
            0
        };
        let mut cpu_best: Option<(u8, f32)> = None;
        let mut gpu_best: Option<(u8, f32)> = None;
        if region_size >= 44 {
            let base = view.Value as *const u8;
            let rd_u32 = |off: usize| -> u32 {
                let mut b = [0u8; 4];
                std::ptr::copy_nonoverlapping(base.add(off), b.as_mut_ptr(), 4);
                u32::from_le_bytes(b)
            };
            let sig = rd_u32(0);
            let read_off = rd_u32(32) as usize;
            let read_sz = rd_u32(36) as usize;
            let read_num = rd_u32(40) as usize;
            if sig == HWINFO_SM2_SIGNATURE
                && read_sz >= 292
                && read_sz <= 4096
                && read_num <= 4096
                && read_off.saturating_add(read_sz.saturating_mul(read_num)) <= region_size
            {
                for i in 0..read_num {
                    let elem = base.add(read_off + i * read_sz);
                    let mut tb = [0u8; 4];
                    std::ptr::copy_nonoverlapping(elem, tb.as_mut_ptr(), 4);
                    if u32::from_le_bytes(tb) != HWINFO_SENSOR_TYPE_TEMP {
                        continue;
                    }
                    let mut vb = [0u8; 8];
                    std::ptr::copy_nonoverlapping(elem.add(284), vb.as_mut_ptr(), 8);
                    let Some(temp_c) = sanitize_temp_c(f64::from_le_bytes(vb) as f32) else {
                        continue;
                    };
                    let label_slice = std::slice::from_raw_parts(elem.add(12), 128);
                    let label = cstr_from_bytes(label_slice).to_ascii_lowercase();
                    let cp = cpu_temp_priority(&label);
                    if cp > 0 {
                        if cpu_best.is_none_or(|(p, t)| cp > p || (cp == p && temp_c > t)) {
                            cpu_best = Some((cp, temp_c));
                        }
                    } else if label.contains("gpu") {
                        let gp = if label.contains("core") || label == "gpu temperature" {
                            2
                        } else {
                            1
                        };
                        if gpu_best.is_none_or(|(p, t)| gp > p || (gp == p && temp_c > t)) {
                            gpu_best = Some((gp, temp_c));
                        }
                    }
                }
            }
        }
        let _ = UnmapViewOfFile(view);
        let _ = CloseHandle(handle);
        (cpu_best.map(|(_, t)| t), gpu_best.map(|(_, t)| t))
    }
}

/// Reads CPU & GPU temperatures from LibreHardwareMonitor / OpenHardwareMonitor WMI namespace.
fn read_lhm_wmi_temps(svc: &IWbemServices) -> (Option<f32>, Option<f32>, bool) {
    // SAFETY: Standard WMI forward-only enumerator query bounded by `ISLAND_TIMEOUT_WMI_MS`.
    unsafe {
        let Ok(en) = svc.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from("SELECT Name, Identifier, Value FROM Sensor WHERE SensorType = 'Temperature'"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        ) else {
            return (None, None, false);
        };
        let mut cpu_best: Option<(u8, f32)> = None;
        let mut gpu_best: Option<(u8, f32)> = None;
        loop {
            let mut objs = [None];
            let mut n = 0u32;
            let hr = en.Next(ISLAND_TIMEOUT_WMI_MS, &mut objs, &mut n);
            if hr.is_err() || hr.0 == WBEM_S_TIMEDOUT_HR || n == 0 {
                break;
            }
            let Some(obj) = objs[0].take() else {
                break;
            };
            let mut v_val = VARIANT::default();
            if obj.Get(w!("Value"), 0, &mut v_val, None, None).is_err() {
                continue;
            }
            let raw_f = {
                let inner = v_val.as_raw().Anonymous.Anonymous;
                match inner.vt {
                    4 => Some(inner.Anonymous.fltVal),         // VT_R4
                    5 => Some(inner.Anonymous.dblVal as f32),  // VT_R8
                    3 => Some(inner.Anonymous.lVal as f32),    // VT_I4
                    19 => Some(inner.Anonymous.ulVal as f32),  // VT_UI4
                    _ => None,
                }
            };
            let Some(temp_c) = raw_f.and_then(sanitize_temp_c) else {
                continue;
            };
            let mut v_name = VARIANT::default();
            let name = if obj.Get(w!("Name"), 0, &mut v_name, None, None).is_ok() {
                BSTR::try_from(&v_name)
                    .map(|b| b.to_string().to_ascii_lowercase())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let mut v_id = VARIANT::default();
            let ident = if obj.Get(w!("Identifier"), 0, &mut v_id, None, None).is_ok() {
                BSTR::try_from(&v_id)
                    .map(|b| b.to_string().to_ascii_lowercase())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            if ident.contains("cpu") {
                let p = cpu_temp_priority(&name).max(1) + 2;
                if cpu_best.is_none_or(|(bp, bt)| p > bp || (p == bp && temp_c > bt)) {
                    cpu_best = Some((p, temp_c));
                }
            } else if ident.contains("lpc") && name.contains("cpu") {
                let p = 1u8;
                if cpu_best.is_none_or(|(bp, bt)| p > bp || (p == bp && temp_c > bt)) {
                    cpu_best = Some((p, temp_c));
                }
            } else if ident.contains("gpu") {
                let p = if name.contains("core") { 2 } else { 1 };
                if gpu_best.is_none_or(|(bp, bt)| p > bp || (p == bp && temp_c > bt)) {
                    gpu_best = Some((p, temp_c));
                }
            }
        }
        (cpu_best.map(|(_, t)| t), gpu_best.map(|(_, t)| t), true)
    }
}

enum WmiTempRead {
    Value(Option<f32>),
    TimedOut,
}

fn read_wmi_acpi_temp_c(svc: &IWbemServices) -> WmiTempRead {
    // SAFETY: Standard WMI forward-only enumerator query on `root\wmi` bounded by `3_000 ms`.
    unsafe {
        let Ok(en) = svc.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from("SELECT CurrentTemperature, Active FROM MSAcpi_ThermalZoneTemperature"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        ) else {
            return WmiTempRead::Value(None);
        };
        let mut best: Option<f32> = None;
        loop {
            let mut objs = [None];
            let mut n = 0u32;
            let hr = en.Next(ISLAND_TIMEOUT_WMI_MS, &mut objs, &mut n);
            if hr.0 == WBEM_S_TIMEDOUT_HR {
                return WmiTempRead::TimedOut;
            }
            if hr.is_err() || n == 0 {
                break;
            }
            let Some(obj) = objs[0].take() else {
                break;
            };
            let mut active = VARIANT::default();
            if obj.Get(w!("Active"), 0, &mut active, None, None).is_ok() {
                if bool::try_from(&active).ok() == Some(false) {
                    continue;
                }
            }
            let mut raw = VARIANT::default();
            if obj
                .Get(w!("CurrentTemperature"), 0, &mut raw, None, None)
                .is_err()
            {
                continue;
            }
            let dk = u32::try_from(&raw)
                .ok()
                .map(|v| v as f64)
                .or_else(|| i32::try_from(&raw).ok().filter(|&v| v > 0).map(|v| v as f64));
            if let Some(temp_c) = dk.and_then(deci_kelvin_to_c) {
                best = Some(best.map_or(temp_c, |cur| cur.max(temp_c)));
            }
        }
        WmiTempRead::Value(best)
    }
}

type NvmlFn0 = unsafe extern "C" fn() -> i32;
type NvmlHandle = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
type NvmlTemp = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32;

struct Nvml {
    lib: HMODULE,
    device: *mut c_void,
    temp: NvmlTemp,
    shutdown: NvmlFn0,
}

impl Nvml {
    fn load() -> Option<Self> {
        // SAFETY: Strictly loads `nvml.dll` from System32 (`STR-T1`); freed on partial failure.
        let lib = unsafe {
            LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
        }
        .ok()?;
        // SAFETY: `lib` is a valid non-null `HMODULE` returned by `LoadLibraryExW` above.
        let bound = unsafe { Self::bind(lib) };
        if bound.is_none() {
            // SAFETY: `lib` came from `LoadLibraryExW` and was not moved into `Nvml`.
            unsafe {
                let _ = FreeLibrary(lib);
            }
        }
        bound
    }

    /// # Safety
    ///
    /// SAFETY: `lib` must be a valid `HMODULE` referencing `nvml.dll` loaded via `LoadLibraryExW`.
    unsafe fn bind(lib: HMODULE) -> Option<Self> {
        // SAFETY: Symbol names are NUL-terminated ASCII matching the NVML C ABI.
        let init: NvmlFn0 = std::mem::transmute(GetProcAddress(lib, s!("nvmlInit_v2"))?);
        let handle: NvmlHandle =
            std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetHandleByIndex_v2"))?);
        let temp: NvmlTemp =
            std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetTemperature"))?);
        let shutdown: NvmlFn0 = std::mem::transmute(GetProcAddress(lib, s!("nvmlShutdown"))?);
        if init() != 0 {
            return None;
        }
        let mut device = std::ptr::null_mut();
        if handle(0, &mut device) != 0 {
            let _ = shutdown();
            return None;
        }
        Some(Self { lib, device, temp, shutdown })
    }

    fn temperature(&self) -> Option<u32> {
        let mut deg = 0u32;
        // SAFETY: `self.device` and `self.temp` remain valid until `Drop`.
        (unsafe { (self.temp)(self.device, NVML_TEMPERATURE_GPU, &mut deg) } == 0).then_some(deg)
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        // SAFETY: `nvmlInit_v2` succeeded in `bind`; shut down before unloading `self.lib`.
        unsafe {
            let _ = (self.shutdown)();
            let _ = FreeLibrary(self.lib);
        }
    }
}
