//! Shell glue: app windows, process identity, display names, icons, launching and activation.
//! A port of Shell.cs, same rules for which windows count as apps.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{mpsc, Mutex, OnceLock};

use tiny_skia::{IntSize, Pixmap};
use windows::core::{Interface, BSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, SIZE};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{DeleteObject, GetObjectW, BITMAP, HBITMAP};
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand, PKEY_Link_TargetParsingPath};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::PropertiesSystem::{
    IPropertyStore, SHGetPropertyStoreForWindow, SHGetPropertyStoreFromParsingName, GPS_DEFAULT, PROPERTYKEY,
};
use windows::Win32::UI::Shell::{
    IExtractIconW, IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, BHID_SFUIObject,
    SIGDN_NORMALDISPLAY, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

pub fn eq_ic(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

// ------------------------------------------------------------------ property stores

fn read_string(ps: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    unsafe {
        let pv = ps.GetValue(key).ok()?;
        let s = BSTR::try_from(&pv).ok()?.to_string();
        (!s.is_empty()).then_some(s)
    }
}

fn store_string(parsing: &str, key: &PROPERTYKEY) -> Option<String> {
    unsafe {
        let w = wide(parsing);
        let ps: IPropertyStore = SHGetPropertyStoreFromParsingName(PCWSTR(w.as_ptr()), None, GPS_DEFAULT).ok()?;
        read_string(&ps, key)
    }
}

pub fn link_target(parsing: &str) -> Option<String> {
    store_string(parsing, &PKEY_Link_TargetParsingPath)
}
pub fn item_aumid(parsing: &str) -> Option<String> {
    store_string(parsing, &PKEY_AppUserModel_ID)
}

/// Extract Chromium's explicitly selected profile directory from launch arguments.
fn profile_directory(args: &str) -> Option<String> {
    let mut args = args.trim().chars().peekable();
    while args.peek().is_some() {
        while args.peek().is_some_and(|c| c.is_whitespace()) { args.next(); }
        let mut token = String::new();
        let mut quote = None;
        while let Some(&c) = args.peek() {
            if let Some(q) = quote {
                args.next();
                if c == q { quote = None; } else { token.push(c); }
            } else if c == '"' || c == '\'' {
                quote = Some(c);
                args.next();
            } else if c.is_whitespace() {
                break;
            } else {
                token.push(c);
                args.next();
            }
        }
        if let Some((key, value)) = token.split_once('=') {
            if key.eq_ignore_ascii_case("--profile-directory") && !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod profile_argument_tests {
    #[test]
    fn extracts_chromium_profile_argument() {
        assert_eq!(super::profile_directory(r#"--profile-directory="Profile 1" --no-first-run"#).as_deref(), Some("Profile 1"));
        assert_eq!(super::profile_directory("--profile-directory=Default").as_deref(), Some("Default"));
        assert_eq!(super::profile_directory("--incognito").as_deref(), None);
    }
}

/// Read a shortcut's app identity and browser profile, if explicitly set in its arguments.
pub fn shortcut_identity(parsing: &str) -> (Option<String>, Option<String>) {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    unsafe {
        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else {
            return (None, None);
        };
        let w = wide(parsing);
        let Ok(persist) = link.cast::<windows::Win32::System::Com::IPersistFile>() else {
            return (None, None);
        };
        if persist.Load(PCWSTR(w.as_ptr()), windows::Win32::System::Com::STGM_READ).is_err() {
            return (None, None);
        }
        let aumid = link.cast::<IPropertyStore>().ok().and_then(|store| read_string(&store, &PKEY_AppUserModel_ID));
        let mut args = [0u16; 2048];
        let args = link.GetArguments(&mut args).ok().map(|_| from_wide(&args));
        (aumid, args.as_deref().and_then(profile_directory))
    }
}

pub fn window_identity(h: HWND) -> (Option<String>, Option<String>) {
    unsafe {
        let Ok(ps) = SHGetPropertyStoreForWindow::<_, IPropertyStore>(h) else { return (None, None) };
        (read_string(&ps, &PKEY_AppUserModel_ID), read_string(&ps, &PKEY_AppUserModel_RelaunchCommand))
    }
}

pub fn window_aumid(h: HWND) -> Option<String> {
    window_identity(h).0
}

pub fn display_name(parsing: &str) -> Option<String> {
    unsafe {
        let w = wide(parsing);
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        let p = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.filter(|s| !s.trim().is_empty())
    }
}

// ------------------------------------------------------------------ icons

/// The shell's own icon for anything parseable (shell:AppsFolder\…, .lnk, .exe), as premultiplied BGRA.
/// Shrunk to `max_px` so the cache holds what is drawn, not 256 px originals.
pub fn icon(parsing: &str, max_px: u32) -> Option<Pixmap> {
    unsafe {
        let w = wide(parsing);
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        // Prefer native resources: the image factory can pad a small preview inside a bordered canvas.
        if let Some(pm) = resource_icon(&item, parsing, max_px) {
            return Some(pm);
        }
        let f: IShellItemImageFactory = item.cast().ok()?;
        let ask = if max_px > 128 { 256 } else { 128 };
        let hbm = f.GetImage(SIZE { cx: ask, cy: ask }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let pm = hbitmap_pixels(hbm);
        let _ = DeleteObject(hbm);
        let pm = pm?;
        if pm.width() <= max_px {
            return Some(pm);
        }
        let mut small = Pixmap::new(max_px, max_px)?;
        let s = max_px as f32 / pm.width() as f32;
        small.draw_pixmap(
            0,
            0,
            pm.as_ref(),
            &tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() },
            tiny_skia::Transform::from_scale(s, s),
            None,
        );
        Some(small)
    }
}

/// Use a packaged logo or the icon group specified by the shell item.
unsafe fn resource_icon(item: &IShellItem, parsing: &str, max_px: u32) -> Option<Pixmap> {
    let x: IExtractIconW = item.BindToHandler(None, &BHID_SFUIObject).ok()?;
    let mut buf = [0u16; 1024];
    let (mut idx, mut flags) = (0i32, 0u32);
    x.GetIconLocation(0, &mut buf, &mut idx, &mut flags).ok()?;
    let loc = from_wide(&buf);
    let lower = loc.to_ascii_lowercase();
    if let Some(cut) = lower.rfind(".png").filter(|&i| {
        let suffix = &lower[i + 4..];
        suffix.is_empty() || suffix.starts_with('-')
    }) {
        return best_logo(&loc[..cut + 4], max_px).and_then(|p| crate::gfx::image_file(&p, max_px));
    }
    if !(lower.ends_with(".exe") || lower.ends_with(".dll") || lower.ends_with(".ico")) {
        return None;
    }
    // With GIL_NOTFILENAME the index can be a shell cache token. Only use group zero
    // when the returned location is the executable this item actually launches.
    if flags & windows::Win32::UI::Shell::GIL_NOTFILENAME != 0 {
        let target = parsing.strip_prefix(r"shell:AppsFolder\").unwrap_or(parsing);
        if !lower.ends_with(".exe") || !(loc.eq_ignore_ascii_case(target)
            || link_target(parsing).is_some_and(|exe| loc.eq_ignore_ascii_case(&exe))) {
            return None;
        }
        idx = 0;
    }
    let px = max_px.clamp(1, 256);
    let mut hicon = HICON::default();
    let result = windows::Win32::UI::Shell::SHDefExtractIconW(PCWSTR(buf.as_ptr()), idx, 0, Some(&mut hicon), None, px);
    if hicon.0.is_null() { return None; }
    let image = result.ok().ok().and_then(|_| crate::gfx::icon_pixmap(hicon, px));
    let _ = DestroyIcon(hicon);
    image
}

/// Pick the best MRT variant of `stem.png`: transparent ("unplated") target sizes first, then scales.
/// Prefers the smallest image at least `want` px wide, else the largest one there is.
fn best_logo(png: &str, want: u32) -> Option<String> {
    let path = std::path::Path::new(png);
    let dir = path.parent()?;
    let stem = path.file_stem()?.to_str()?.to_ascii_lowercase();
    // nominal size from names like Square44x44Logo; plain logos are taken as 44
    let base: u32 = stem
        .find('x')
        .and_then(|i| {
            let d: String = stem[..i].chars().rev().take_while(|c| c.is_ascii_digit()).collect();
            d.chars().rev().collect::<String>().parse().ok()
        })
        .unwrap_or(44);
    let mut best: Option<(bool, bool, u32, String)> = None; // (big enough, unplated, size, path)
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let n = name.to_ascii_lowercase();
        if !n.ends_with(".png") || !(n.starts_with(&format!("{stem}.")) ) || n.contains("contrast") || n.contains("lightunplated") {
            continue;
        }
        let quals = n.get(stem.len() + 1..n.len() - 4).unwrap_or("");
        let num = |key: &str| -> Option<u32> {
            let i = quals.find(key)? + key.len();
            quals[i..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()
        };
        let size = num("targetsize-").or_else(|| num("scale-").map(|s| base * s / 100)).unwrap_or(base);
        let unplated = quals.contains("unplated");
        let cand = (size >= want, unplated, size, e.path().to_string_lossy().to_string());
        let better = match &best {
            None => true,
            Some(b) => match (cand.0, b.0) {
                (true, false) => true,
                (false, true) => false,
                (true, true) => (cand.2, !cand.1) < (b.2, !b.1),
                (false, false) => (cand.2, cand.1) > (b.2, b.1),
            },
        };
        if better {
            best = Some(cand);
        }
    }
    best.map(|b| b.3)
}

/// The image factory hands back a premultiplied 32 bpp DIB, usually bottom-up.
unsafe fn hbitmap_pixels(hbm: HBITMAP) -> Option<Pixmap> {
    let mut bm = BITMAP::default();
    if GetObjectW(hbm, size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void)) == 0
        || bm.bmBits.is_null()
        || bm.bmBitsPixel != 32
    {
        return None;
    }
    let (w, h, stride) = (bm.bmWidth as usize, bm.bmHeight.unsigned_abs() as usize, bm.bmWidthBytes as usize);
    let mut v = vec![0u8; w * h * 4];
    let src = bm.bmBits as *const u8;
    for y in 0..h {
        let sy = if bm.bmHeight > 0 { h - 1 - y } else { y };
        std::ptr::copy_nonoverlapping(src.add(sy * stride), v.as_mut_ptr().add(y * w * 4), w * 4);
    }
    // some icons come back with colour above alpha; clamp so the premultiplied invariant holds
    for p in v.chunks_exact_mut(4) {
        let a = p[3];
        p[0] = p[0].min(a);
        p[1] = p[1].min(a);
        p[2] = p[2].min(a);
    }
    Pixmap::from_vec(v, IntSize::from_wh(w as u32, h as u32)?)
}

// ------------------------------------------------------------------ windows

#[derive(Clone)]
pub struct AppWindow {
    pub hwnd: HWND,
    pub pid: u32,
    pub exe: Option<String>,
    pub aumid: Option<String>,
    pub window_aumid: Option<String>,
    pub profile_directory: Option<String>,
    pub title: String,
}

#[derive(Default)]
pub struct Shell {
    procs: HashMap<u32, (Option<String>, Option<String>)>,
    /// window_identity per (HWND, PID): (first seen, last requested, AUMID, relaunch command)
    idents: HashMap<(isize, u32), (std::time::Instant, std::time::Instant, Option<String>, Option<String>)>,
}

type IdentPair = (Option<String>, Option<String>);

struct IdentWorker {
    tx: mpsc::SyncSender<(isize, u32)>,
    results: std::sync::Arc<Mutex<HashMap<(isize, u32), IdentPair>>>,
    in_flight: std::sync::Arc<Mutex<HashSet<(isize, u32)>>>,
}

fn ident_worker() -> &'static IdentWorker {
    static WORKER: OnceLock<IdentWorker> = OnceLock::new();
    WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<(isize, u32)>(128);
        let results = std::sync::Arc::new(Mutex::new(HashMap::<(isize, u32), IdentPair>::new()));
        let in_flight = std::sync::Arc::new(Mutex::new(HashSet::<(isize, u32)>::new()));
        let res_w = results.clone();
        let inf_w = in_flight.clone();
        crate::winrust_adapter::spawn_guarded(
            "shell-ident-sta",
            std::panic::AssertUnwindSafe(move || {
                let _com = crate::hang::ComGuard::init_sta();
                while let Ok(key) = rx.recv() {
                    let h = HWND(key.0 as *mut c_void);
                    let valid = unsafe { IsWindow(h).as_bool() && !IsHungAppWindow(h).as_bool() };
                    let pair = if valid { window_identity(h) } else { (None, None) };
                    {
                        let mut map = res_w.lock().unwrap_or_else(|e| e.into_inner());
                        if map.len() > 512 {
                            map.clear();
                        }
                        map.insert(key, pair);
                    }
                    inf_w.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
                }
            }),
        );
        IdentWorker { tx, results, in_flight }
    })
}

impl Shell {
    pub fn process_info(&mut self, pid: u32) -> (Option<String>, Option<String>) {
        if let Some(c) = self.procs.get(&pid) {
            return c.clone();
        }
        let mut r = (None, None);
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut buf = [0u16; 1024];
                let mut n = buf.len() as u32;
                if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
                    r.0 = Some(from_wide(&buf[..n as usize]));
                }
                let mut ab = [0u16; 512];
                let mut len = ab.len() as u32;
                if GetApplicationUserModelId(h, &mut len, PWSTR(ab.as_mut_ptr())).is_ok() {
                    r.1 = Some(from_wide(&ab));
                }
                let _ = CloseHandle(h);
            }
        }
        self.procs.insert(pid, r.clone());
        r
    }

    /// Top-level windows that would get a taskbar button, in z-order (front first).
    pub fn app_windows(&mut self) -> Vec<AppWindow> {
        if self.procs.len() > 400 {
            self.procs.clear();
        }
        let now = std::time::Instant::now();
        let mut seen: Vec<(isize, u32)> = Vec::new();
        let mut all: Vec<HWND> = Vec::new();
        unsafe extern "system" fn collect(h: HWND, l: LPARAM) -> windows::Win32::Foundation::BOOL {
            (*(l.0 as *mut Vec<HWND>)).push(h);
            true.into()
        }
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize));
        }
        let me = unsafe { GetCurrentProcessId() };
        let mut out = Vec::new();
        let mut cls = [0u16; 256];
        for h in all {
            unsafe {
                if !IsWindowVisible(h).as_bool() {
                    continue;
                }
                let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
                let app_win = ex & WS_EX_APPWINDOW.0 != 0;
                let owned = GetWindow(h, GW_OWNER).map(|o| !o.is_invalid()).unwrap_or(false);
                if !app_win && (ex & WS_EX_TOOLWINDOW.0 != 0 || owned) {
                    continue;
                }
                let mut cloaked = 0u32;
                if DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut c_void, 4).is_ok() && cloaked != 0 {
                    continue;
                }
                let mut tb = [0u16; 512];
                let tn = GetWindowTextW(h, &mut tb);
                if tn <= 0 {
                    continue;
                }
                let title = String::from_utf16_lossy(&tb[..tn as usize]);
                let n = GetClassNameW(h, &mut cls) as usize;
                let class = String::from_utf16_lossy(&cls[..n]);
                if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow") {
                    continue;
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                if pid == me {
                    continue;
                }
                let (mut exe, paumid) = self.process_info(pid);
                let frame = class == "ApplicationFrameWindow";
                let (waumid, window_relaunch) = self.identity(h, pid, now);
                seen.push((h.0 as isize, pid));
                let mut aumid = waumid.clone().or(paumid);
                if frame {
                    // the real app lives in a child CoreWindow owned by another process
                    let mut inner = (pid, 0u32);
                    unsafe extern "system" fn child(c: HWND, l: LPARAM) -> windows::Win32::Foundation::BOOL {
                        let st = &mut *(l.0 as *mut (u32, u32));
                        let mut cp = 0u32;
                        GetWindowThreadProcessId(c, Some(&mut cp));
                        if cp != st.0 {
                            st.1 = cp;
                            return false.into();
                        }
                        true.into()
                    }
                    let _ = EnumChildWindows(h, Some(child), LPARAM(&mut inner as *mut _ as isize));
                    if inner.1 != 0 {
                        let ip = self.process_info(inner.1);
                        exe = ip.0;
                        aumid = aumid.or(ip.1);
                    }
                    if aumid.is_none() {
                        continue;
                    }
                }
                let profile_directory = window_relaunch.as_deref().and_then(profile_directory);
                out.push(AppWindow { hwnd: h, pid, exe, aumid, window_aumid: waumid, profile_directory, title });
            }
        }
        self.idents.retain(|k, _| seen.contains(k));
        out
    }

    /// Offloads `SHGetPropertyStoreForWindow` to a dedicated STA worker keyed by `(HWND, PID)` (`F-R1-13`)
    /// so the UI thread never blocks on cross-process property store COM calls during dock refreshes.
    fn identity(&mut self, h: HWND, pid: u32, now: std::time::Instant) -> (Option<String>, Option<String>) {
        let key = (h.0 as isize, pid);
        let worker = ident_worker();
        if let Ok(mut map) = worker.results.try_lock() {
            if let Some(pair) = map.remove(&key) {
                let first = self.idents.get(&key).map_or(now, |e| e.0);
                self.idents.insert(key, (first, now, pair.0, pair.1));
            }
        }
        let need_fetch = match self.idents.get(&key) {
            Some(e) => {
                let young = now.duration_since(e.0).as_secs_f64() < 6.0;
                let fresh = now.duration_since(e.1).as_secs_f64() < 5.0;
                (young && now.duration_since(e.1).as_secs_f64() >= 1.5) || (!young && !fresh)
            }
            None => true,
        };
        if need_fetch && !unsafe { IsHungAppWindow(h) }.as_bool() {
            if let Ok(mut inf) = worker.in_flight.try_lock() {
                if inf.insert(key) {
                    if worker.tx.try_send(key).is_err() {
                        inf.remove(&key);
                    } else if let Some(e) = self.idents.get_mut(&key) {
                        e.1 = now;
                    }
                }
            }
        }
        self.idents
            .get(&key)
            .map(|e| (e.2.clone(), e.3.clone()))
            .unwrap_or((None, None))
    }
}

pub fn friendly_name(exe: Option<&str>, aumid: Option<&str>, fallback: &str) -> String {
    let _com = crate::hang::ComGuard::init_sta();
    if let Some(a) = aumid {
        if let Some(n) = display_name(&format!("shell:AppsFolder\\{a}")) {
            return n;
        }
    }
    if let Some(e) = exe {
        if let Some(n) = display_name(e) {
            return n.trim_end_matches(".exe").to_string();
        }
        return std::path::Path::new(e).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    }
    fallback.to_string()
}

// ------------------------------------------------------------------ actions

/// Launches any app, folder, URL, or `ms-settings:` URI strictly through the WinRust de-elevation adapter (`SEC-02`).
pub fn launch(target: &str) {
    let _ = crate::winrust_adapter::launch_deelevated(target, None);
}

/// Launches an app elevated (`Run as administrator`) from the `Apps` context menu (`SEC-02`).
pub fn launch_admin(target: &str) {
    let _ = crate::winrust_adapter::launch_as_admin(target);
}

/// Whether the file's type has an app registered to open it.
#[cfg(test)]
fn has_handler(path: &str) -> bool {
    let Some(ext) = std::path::Path::new(path).extension().and_then(|e| e.to_str()) else { return false };
    if ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("bat") || ext.eq_ignore_ascii_case("cmd") {
        return true;
    }
    let ext = wide(&format!(".{ext}"));
    let mut n = 0u32;
    unsafe {
        let r = windows::Win32::UI::Shell::AssocQueryStringW(
            windows::Win32::UI::Shell::ASSOCF_INIT_IGNOREUNKNOWN,
            windows::Win32::UI::Shell::ASSOCSTR_EXECUTABLE,
            PCWSTR(ext.as_ptr()),
            PCWSTR::null(),
            windows::core::PWSTR::null(),
            &mut n,
        );
        r.is_ok() && n > 0
    }
}

pub fn minimize(h: HWND) {
    unsafe {
        let _ = PostMessageW(h, WM_SYSCOMMAND, windows::Win32::Foundation::WPARAM(SC_MINIMIZE as usize), LPARAM(0));
    }
}

/// Un-minimizes a window without un-maximizing it. Checks `WINDOWPLACEMENT.flags` for
/// `WPF_RESTORETOMAXIMIZED` and uses idempotent `SW_SHOWMAXIMIZED` when the window was maximized
/// prior to minimizing, avoiding any race where `SW_RESTORE` drops a maximized window back to normal.
/// Uses `ShowWindowAsync` so a busy app never stalls the UI thread, falling back to `WM_SYSCOMMAND`
/// when UIPI blocks `ShowWindowAsync` on an elevated window.
pub fn restore(h: HWND) {
    unsafe {
        if h.0.is_null() || !IsWindow(h).as_bool() || !IsIconic(h).as_bool() {
            return;
        }
        let mut wp = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let restore_max = GetWindowPlacement(h, &mut wp).is_ok()
            && crate::genie_math::should_restore_maximized(wp.flags.0);
        let cmd = if restore_max { SW_SHOWMAXIMIZED } else { SW_RESTORE };
        if !ShowWindowAsync(h, cmd).as_bool() {
            let sc = if restore_max { SC_MAXIMIZE } else { SC_RESTORE };
            let _ = PostMessageW(h, WM_SYSCOMMAND, windows::Win32::Foundation::WPARAM(sc as usize), LPARAM(0));
        }
    }
}

/// Puts text on the clipboard; false when the clipboard is busy.
pub fn copy_text(s: &str) -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    let w: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    unsafe {
        if OpenClipboard(HWND::default()).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let ok = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2).ok().is_some_and(|h| {
            let p = GlobalLock(h) as *mut u16;
            if p.is_null() {
                return false;
            }
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
            let _ = GlobalUnlock(h);
            // the clipboard owns the memory from here; on failure it is a few bytes left behind
            SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(h.0)).is_ok()
        });
        let _ = CloseClipboard();
        ok
    }
}

/// Raises a window without waiting on its app (BringWindowToTop would, and blocks on a hung one).
fn raise(h: HWND) {
    unsafe {
        let _ = SetWindowPos(h, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
    }
}

fn activation_key_input(vk: u16, up: bool) -> windows::Win32::UI::Input::KeyboardAndMouse::INPUT {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    };
    let flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

/// Activates `h` without cross-process `AttachThreadInput` (`H-R1-04`, `ADR-002`).
/// Because the Dock window uses `WS_EX_NOACTIVATE` (and Genie restore runs on a worker thread),
/// Windows' foreground lock often rejects plain `SetForegroundWindow` and leaves the target behind
/// the active window. This sequence resolves any active modal popup (`GetLastActivePopup`),
/// unlocks foreground activation via a momentary `Alt + VK 0xE8` `SendInput` guard (zero menu
/// activation), falls back to `SwitchToThisWindow`, and finally performs a non-sticky
/// `HWND_TOPMOST -> HWND_NOTOPMOST` Z-order promotion when needed.
pub fn activate_with_options(h: HWND, already_restored: bool, wait_unminimize: bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, SendInput, INPUT, VK_MENU};
    unsafe {
        if h.0.is_null() || !IsWindow(h).as_bool() {
            return;
        }
        if !already_restored {
            restore(h);
        }
        if wait_unminimize {
            // Wait briefly off the UI thread for `ShowWindowAsync` to clear `IsIconic`,
            // otherwise `SetForegroundWindow` arrives while the window is still minimized and is ignored.
            for _ in 0..40 {
                if !IsIconic(h).as_bool() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        let target = {
            let p = GetLastActivePopup(h);
            if !p.0.is_null() && p != h && IsWindow(p).as_bool() && IsWindowVisible(p).as_bool() {
                p
            } else {
                h
            }
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(target, Some(&mut pid));
        if pid != 0 {
            let _ = AllowSetForegroundWindow(pid);
        }
        let _ = AllowSetForegroundWindow(u32::MAX); // ASFW_ANY

        if SetForegroundWindow(target).as_bool() && GetForegroundWindow() == target {
            raise(target);
            return;
        }

        if !IsHungAppWindow(target).as_bool() {
            // Momentary Alt + unassigned VK 0xE8 unlocks Windows foreground lock without opening menus
            // and without ever calling AttachThreadInput (`H-R1-04`).
            let alt_held = GetAsyncKeyState(VK_MENU.0 as i32) < 0;
            if !alt_held {
                let press = [
                    activation_key_input(VK_MENU.0, false),
                    activation_key_input(0xE8, false),
                    activation_key_input(0xE8, true),
                ];
                let _ = SendInput(&press, size_of::<INPUT>() as i32);
            }
            let _ = SetForegroundWindow(target);
            let _ = BringWindowToTop(target);
            if !alt_held {
                let release = [activation_key_input(VK_MENU.0, true)];
                let _ = SendInput(&release, size_of::<INPUT>() as i32);
            }
            if GetForegroundWindow() == target {
                return;
            }

            SwitchToThisWindow(target, true);
            let _ = SetForegroundWindow(target);
            if GetForegroundWindow() == target {
                return;
            }

            // Final Z-order promotion: lift above normal windows via TOPMOST -> NOTOPMOST so the
            // clicked app never stays trapped behind another normal app, without leaving it topmost.
            let was_topmost = (GetWindowLongW(target, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as i32) != 0;
            if !was_topmost {
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
                let _ = SetWindowPos(target, HWND_TOPMOST, 0, 0, 0, 0, flags);
                let _ = SetWindowPos(target, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
                let _ = SetForegroundWindow(target);
                let _ = BringWindowToTop(target);
                if GetForegroundWindow() == target {
                    return;
                }
            }
        }

        raise(target);
        if GetForegroundWindow() != target {
            let fi = FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd: target,
                dwFlags: FLASHW_CAPTION | FLASHW_TRAY,
                uCount: 1,
                dwTimeout: 0,
            };
            let _ = FlashWindowEx(&fi);
        }
    }
}

/// Activates `h` immediately on the caller thread (for already-open windows or direct clicks).
pub fn activate(h: HWND) {
    activate_with_options(h, false, false);
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires MyTerm installed"]
    fn myterm_dock_icon() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let exe = format!(r"{}\Programs\MyTerm\myterm.exe", std::env::var("LOCALAPPDATA").unwrap());
        let link = format!(r"{}\Microsoft\Windows\Start Menu\Programs\MyTerm\MyTerm.lnk", std::env::var("APPDATA").unwrap());
        for spec in [exe.clone(), format!(r"shell:AppsFolder\{exe}"), link] {
            let raw = super::icon(&spec, 256).unwrap();
            let tile = crate::tile::make(&raw, 91).unwrap();
            let terminal_pixels = tile.data().chunks_exact(4)
                .filter(|p| p[3] > 220 && p[..3].iter().all(|&channel| channel < 72)).count();
            assert!(terminal_pixels > 91 * 91 / 5, "undersized terminal glyph for {spec}");
        }
    }

    #[test]
    fn packaged_icons() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        for (i, spec) in [
            r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
            r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
            r"shell:AppsFolder\Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows",
        ]
        .iter()
        .enumerate()
        {
            let pm = super::icon(spec, 128);
            match pm {
                Some(p) => {
                    let mut c = p.clone();
                    for px in c.data_mut().chunks_exact_mut(4) {
                        px.swap(0, 2);
                    }
                    std::fs::write(format!("target/icon{i}_{}x{}.rgba", c.width(), c.height()), c.data()).unwrap();
                    println!("{spec}: {}x{}", p.width(), p.height());
                }
                None => println!("{spec}: none"),
            }
        }
    }
}

pub fn close(h: HWND) {
    unsafe {
        let _ = PostMessageW(h, WM_CLOSE, windows::Win32::Foundation::WPARAM(0), LPARAM(0));
    }
}

/// Open rust-explorer / Explorer with the file selected, strictly de-elevated (`SEC-02`).
pub fn show_in_explorer(path: &str) {
    let _ = crate::winrust_adapter::reveal_deelevated(path);
}

/// Run a pinned `System32` helper with structured arguments and no window (`SEC-SA3-01`).
pub fn run_hidden_system_helper(name: &str, args: &[&str]) -> bool {
    crate::winrust_adapter::run_hidden_system_helper(name, args)
}

/// File name of a process's exe ("SnippingTool.exe"), uncached.
pub fn exe_name(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(h);
        let path = from_wide(&buf[..n as usize]);
        ok.then(|| path.rsplit('\\').next().unwrap_or(&path).to_string())
    }
}

pub fn window_pid(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

/// "Change Icon…": an Open dialog for an image (PNG, ICO, JPG) or an exe / dll / shortcut to take the icon from.
pub fn pick_icon_file(owner: HWND) -> Option<String> {
    use windows::core::w;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let images = wide(crate::i18n::t("Icons and images"));
        let all = wide(crate::i18n::t("All files"));
        let title = wide(crate::i18n::t("Choose an icon"));
        let types = [
            COMDLG_FILTERSPEC { pszName: PCWSTR(images.as_ptr()), pszSpec: w!("*.png;*.ico;*.jpg;*.jpeg;*.bmp;*.exe;*.dll;*.lnk") },
            COMDLG_FILTERSPEC { pszName: PCWSTR(all.as_ptr()), pszSpec: w!("*.*") },
        ];
        d.SetFileTypes(&types).ok()?;
        d.SetTitle(PCWSTR(title.as_ptr())).ok()?;
        d.Show(owner).ok()?;
        let item = d.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s
    }
}

#[cfg(test)]
mod launch_fallback {
    #[test]
    #[ignore]
    fn unassociated_file_opens_in_notepad() {
        let p = std::env::current_dir().unwrap().join("target").join("macdock_noassoc.zzqq");
        std::fs::write(&p, "{}").unwrap();
        assert!(!super::has_handler(p.to_str().unwrap()));
        assert!(super::has_handler(r"C:\Windows\win.ini"));
        let t = std::time::Instant::now();
        super::launch(p.to_str().unwrap());
        assert!(t.elapsed().as_secs() < 2, "launch took {:?}", t.elapsed());
    }
}
