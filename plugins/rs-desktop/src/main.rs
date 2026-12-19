//! rs-desktop — minimal desktop host for WinRust (`ADR-005`, `M-D8` Panel A).
//! Hosts `Progman` `"rs-desktop"`, `WorkerW` (`0x052C`), `SHELLDLL_DefView`, 32-bit ARGB icons,
//! desktop context menus, OLE drag-drop, `--settings <uri>`, and the `Alt+F4` power dialog.
//! Folder browsing and Recycle Bin delegate to `winrust_common::file_manager()` (`Koimsurai/Arke`).
#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
use std::{cell::{Cell, RefCell}, collections::HashMap, env, fs, os::windows::fs::MetadataExt, path::{Path, PathBuf}, ptr, sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicUsize, Ordering::Relaxed}};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::InvalidateRect, System::LibraryLoader::GetModuleHandleW, UI::{Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::{GetCapture, GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL}, Shell::*, WindowsAndMessaging::*}};
use winrust_common::{RECYCLE_BIN_CLSID, t};

mod desk_alpha;
mod desk_icons;
mod menu;
mod power;
mod ui;

const CLR_NONE: isize = 0xFFFF_FFFF;
const BIN: &str = RECYCLE_BIN_CLSID;
const WM_DESKCHANGED: u32 = WM_APP + 9;
const MENU_RENAME: u32 = 0x9004;
const MENU_CMD: u32 = 0x9005;
const MENU_TERM: u32 = 0x9006;
const MENU_CODE: u32 = 0x9007;
const MENU_CMD_ADMIN: u32 = 0x9008;
const MENU_PS_ADMIN: u32 = 0x9009;

thread_local! {
    static WALL: Cell<(isize, i32, i32)> = const { Cell::new((0, 0, 0)) };
    static WALL_STAMP: RefCell<Option<(Option<PathBuf>, Option<std::time::SystemTime>)>> = const { RefCell::new(None) };
    static BIN_SHOWN: Cell<u8> = const { Cell::new(0) };
    static LAST_INSETS: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
    static ST: RefCell<State> = RefCell::new(State { list: ptr::null_mut(), dir: PathBuf::new(), rows: vec![] });
    static DESK_IL: Cell<isize> = const { Cell::new(0) };
    static DESK_FONT: Cell<isize> = const { Cell::new(0) };
    static DESK_ICON_MAP: RefCell<HashMap<i32, i32>> = RefCell::new(HashMap::new());
}

static SORT_COL: AtomicUsize = AtomicUsize::new(0);
static SORT_ASC: AtomicBool = AtomicBool::new(true);
static BIN_FULL: AtomicU8 = AtomicU8::new(0);
static BIN_ASKING: AtomicBool = AtomicBool::new(false);
static LABEL_OLD: AtomicIsize = AtomicIsize::new(0);

struct Row { name: String, dir: bool, size: u64, time: u64, icon: i32, hdr: bool }
struct State { list: HWND, dir: PathBuf, rows: Vec<Row> }

fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
fn put(h: HWND, msg: u32, wp: usize, lp: isize) -> isize { unsafe { SendMessageW(h, msg, wp, lp) } }
fn cur_dir() -> PathBuf { ST.with_borrow(|st| st.dir.clone()) }
fn is_bin(p: &Path) -> bool { p.file_name().is_some_and(|n| n == BIN) }
fn wstr(p: *const u16) -> String {
    let mut n = 0;
    while unsafe { *p.add(n) } != 0 { n += 1; }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
}

fn virt() -> (i32, i32, i32, i32) {
    unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) }
}

fn place_desk_list(list: HWND) {
    let (.., vw, vh) = virt();
    unsafe { MoveWindow(list, 0, 0, vw, vh, 1) };
    desk::relayout(list);
}

fn reload_wall() {
    let (vx, vy, cw, ch) = virt();
    let old = WALL.replace((wall::load(vx, vy, cw, ch), cw, ch)).0;
    if old != 0 { unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(old as _) }; }
}

fn follow_wallpaper(h: HWND) {
    let now = winrust_common::wallpaper::stamp();
    if WALL_STAMP.replace(Some(now.clone())).is_some_and(|old| old != now) {
        winrust_common::wallpaper::bmp(true);
        reload_wall();
        unsafe { InvalidateRect(h, ptr::null(), 1) };
        let list = ST.with_borrow(|st| st.list);
        unsafe { desk_alpha::invalidate_wallpaper(list); InvalidateRect(list, ptr::null(), 1); }
    }
}

fn bar_strips(side: winrust_common::style::Side, theme: winrust_common::style::Style, autohide: bool, b: RECT, sh: i32) -> (i32, i32) {
    use winrust_common::style::{Side, Style};
    if autohide || (theme == Style::Dock && side == Side::Bottom) { return (0, 0); }
    if side == Side::Top || (side == Side::Bottom && theme == Style::Tiling) { (b.bottom.max(0), 0) }
    else if side == Side::Bottom { (0, (sh - b.top).max(0)) }
    else { (0, 0) }
}

fn resolve_work_strips(fallback: (i32, i32), bar_rect: Option<RECT>, macdock_sentinel: bool, top_floor: i32, sh: i32) -> (i32, i32) {
    use winrust_common::style;
    if macdock_sentinel {
        return (fallback.0.max(top_floor), fallback.1);
    }
    match bar_rect {
        Some(b) if b.right > b.left && b.bottom > b.top => bar_strips(style::side(), style::style(), style::autohide(), b, sh),
        _ => fallback,
    }
}

fn work_strips() -> (i32, i32) {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut _ as *mut _, 0) } == 0 { return (0, 0); }
    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let fallback = (r.top.max(0), (sh - r.bottom).max(0));
    let bar = unsafe { FindWindowW(w("topbar").as_ptr(), ptr::null()) };
    if bar.is_null() { return fallback; }
    let mut b: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(bar, &mut b) } == 0 { return fallback; }
    // MacDock registers a hidden 0x0 "topbar" sentinel window; reserve its 30 DIP menu bar strip so desktop icons never sit under it.
    let sentinel = b.right <= b.left || b.bottom <= b.top;
    resolve_work_strips(fallback, Some(b), sentinel, ui::sc(30), sh)
}

fn desk_sides() -> (i32, i32) {
    use winrust_common::style::{self, Side};
    let bar = unsafe { FindWindowW(w("topbar").as_ptr(), ptr::null()) };
    let mut b: RECT = unsafe { std::mem::zeroed() };
    if bar.is_null() || style::autohide() || unsafe { GetWindowRect(bar, &mut b) } == 0 { return (0, 0); }
    if b.right <= b.left || b.bottom <= b.top { return (0, 0); }
    match style::side() {
        Side::Left => (b.right.max(0), 0),
        Side::Right => (0, (unsafe { GetSystemMetrics(SM_CXSCREEN) } - b.left).max(0)),
        _ => (0, 0),
    }
}

fn desk_top() -> i32 { work_strips().0 + ui::sc(8) }
fn desk_bottom() -> i32 {
    let (_, reserved) = work_strips();
    if reserved > 0 { return reserved + ui::sc(4); }
    let bar_up = unsafe { !FindWindowW(w("topbar").as_ptr(), ptr::null()).is_null() };
    if bar_up && winrust_common::style::style() == winrust_common::style::Style::Dock { ui::sc(92) } else { ui::sc(8) }
}

fn follow_bin(list: HWND) {
    if !BIN_ASKING.swap(true, Relaxed) {
        std::thread::spawn(|| {
            let mut q = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, i64Size: 0, i64NumItems: 0 };
            if unsafe { SHQueryRecycleBinW(ptr::null(), &mut q) } >= 0 { BIN_FULL.store(if q.i64NumItems > 0 { 2 } else { 1 }, Relaxed); }
            BIN_ASKING.store(false, Relaxed);
        });
    }
    let now = BIN_FULL.load(Relaxed);
    if now == 0 || BIN_SHOWN.replace(now) == now { return; }
    if let Some(i) = ST.with_borrow_mut(|st| st.rows.iter_mut().position(|r| r.name == BIN).inspect(|&i| st.rows[i].icon = -1)) {
        put(list, LVM_REDRAWITEMS, i, i as isize);
        unsafe { desk_alpha::request_render(list) };
    }
}

fn watch_desktop(hw: isize) {
    use windows_sys::Win32::{Storage::FileSystem::{FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FindFirstChangeNotificationW, FindNextChangeNotification}, System::Threading::{INFINITE, WaitForSingleObject}};
    for dir in sh::desktop_dirs() {
        std::thread::spawn(move || unsafe {
            let c = FindFirstChangeNotificationW(w(&dir.to_string_lossy()).as_ptr(), 0, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME);
            if c == INVALID_HANDLE_VALUE { return; }
            while WaitForSingleObject(c, INFINITE) == 0 {
                PostMessageW(hw as HWND, WM_DESKCHANGED, 0, 0);
                if FindNextChangeNotification(c) == 0 { break; }
            }
        });
    }
}

fn row(name: String, m: Option<&fs::Metadata>) -> Row {
    Row { name, dir: m.is_some_and(|m| m.is_dir()), size: m.map_or(0, |m| m.len()), time: m.map_or(0, |m| m.last_write_time()), icon: -1, hdr: false }
}

fn sort_rows(rows: &mut [Row], col: usize, asc: bool) {
    let key = |r: &Row| r.name.rsplit('\\').next().unwrap_or("").to_lowercase();
    rows.sort_by(|a, b| {
        let o = match col { 1 => a.time.cmp(&b.time), 3 => a.size.cmp(&b.size), _ => key(a).cmp(&key(b)) };
        (!a.dir).cmp(&!b.dir).then(if asc { o } else { o.reverse() }).then_with(|| key(a).cmp(&key(b)))
    });
}

fn flip_marker(path: &Path) {
    if path.exists() { let _ = fs::remove_file(path); } else { if let Some(d) = path.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(path, "1"); }
}

fn tool(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(env::var_os("ProgramFiles")?).join(name).join(format!("{name}.exe"));
    p.is_file().then_some(p)
}

fn is_pic(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| ["jpg", "jpeg", "jfif", "png", "bmp", "gif", "tif", "tiff", "webp", "heic", "avif"].contains(&e.to_ascii_lowercase().as_str()))
}

fn properties(path: &Path) {
    let (f, v) = (w(&path.to_string_lossy()), w("properties"));
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32; sei.fMask = 0x0C; sei.lpVerb = v.as_ptr(); sei.lpFile = f.as_ptr(); sei.nShow = SW_SHOW;
    unsafe { ShellExecuteExW(&mut sei) };
}

fn new_entry(dir: &Path, base: &str, folder: bool) -> Option<String> {
    let (stem, ext) = match base.rsplit_once('.') { Some((s, e)) if !folder => (s.to_string(), format!(".{e}")), _ => (base.to_string(), String::new()) };
    let path = (1..).map(|n| dir.join(if n == 1 { base.to_string() } else { format!("{stem} ({n}){ext}") })).find(|p| !p.exists())?;
    if folder { fs::create_dir(&path) } else { fs::File::create(&path).map(drop) }.ok()?;
    path.file_name().map(|n| n.to_string_lossy().into_owned())
}

fn select_row(name: &str) {
    let (list, i) = ST.with_borrow(|st| (st.list, st.rows.iter().position(|r| r.name.eq_ignore_ascii_case(name))));
    let Some(i) = i else { return };
    unsafe {
        let mut it: LVITEMW = std::mem::zeroed();
        it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        put(list, LVM_SETITEMSTATE, usize::MAX, &it as *const _ as isize);
        it.state = LVIS_SELECTED | LVIS_FOCUSED;
        put(list, LVM_SETITEMSTATE, i, &it as *const _ as isize);
        put(list, LVM_ENSUREVISIBLE, i, 0);
    }
}

fn rename_new(name: Option<String>) {
    let Some(name) = name else { return };
    select_row(&name);
    let (list, i) = ST.with_borrow(|st| (st.list, st.rows.iter().position(|r| r.name.eq_ignore_ascii_case(&name))));
    if let Some(i) = i { unsafe { SetFocus(list); } put(list, LVM_EDITLABELW, i, 0); }
}

fn paste(h: HWND, dir: &PathBuf) {
    let Some((paths, cut)) = sh::clip_get() else { let _ = sh::paste_items(h, dir); return; };
    let _ = sh::fileop(h, if cut { sh::Op::Move } else { sh::Op::Copy }, &paths, dir);
    if cut { sh::clip_clear(); }
}

fn open_in_file_manager(dir: &Path) {
    let exe = winrust_common::file_manager().unwrap_or_else(|| PathBuf::from("explorer.exe"));
    let dir_s = dir.to_string_lossy();
    let _ = winrust_common::launch::executable_args(&exe, &[dir_s.as_ref()]);
}

unsafe fn activate(h: HWND, p: PathBuf, is_dir: bool) {
    if is_bin(&p) { let _ = winrust_common::open_recycle_bin(); }
    else if is_dir { open_in_file_manager(&p); }
    else if let Some(exe) = tool("photoview").filter(|_| is_pic(&p)) { let _ = std::process::Command::new(exe).arg(&p).spawn(); }
    else {
        let dir = p.parent().map(|d| w(&d.to_string_lossy()));
        let before = sh::top_windows();
        ShellExecuteW(h, ptr::null(), w(&p.to_string_lossy()).as_ptr(), ptr::null(), dir.as_ref().map_or(ptr::null(), |d| d.as_ptr()), SW_SHOWNORMAL);
        sh::keep_on_screen(before);
    }
}

fn open_cmd(dir: &Path) { let _ = std::process::Command::new(env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into())).current_dir(dir).spawn(); }
fn console_dir(dir: &Path) -> bool { dir.is_absolute() && dir.is_dir() }
fn cmd_args(dir: &str) -> String { format!("/V:OFF /k pushd \"{}\"", dir.replace('%', "\"^%\"")) }
fn ps_cd(dir: &str) -> String {
    let q: String = dir.chars().flat_map(|c| if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') { vec![c, c] } else { vec![c] }).collect();
    format!("Set-Location -LiteralPath '{q}'")
}

fn open_admin(h: HWND, dir: &Path, ps: bool) {
    let mut sys = [0u16; 260];
    let n = unsafe { windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(sys.as_mut_ptr(), 260) } as usize;
    if n == 0 || n >= sys.len() { return; }
    let sys = PathBuf::from(String::from_utf16_lossy(&sys[..n]));
    let d = dir.to_string_lossy();
    let (exe, args) = if ps { (sys.join(r"WindowsPowerShell\v1.0\powershell.exe"), format!("-NoExit -Command \"{}\"", ps_cd(&d))) } else { (sys.join("cmd.exe"), cmd_args(&d)) };
    let (f, a, v, cwd) = (w(&exe.to_string_lossy()), w(&args), w("runas"), w(&d));
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32; sei.hwnd = h; sei.lpVerb = v.as_ptr(); sei.lpFile = f.as_ptr(); sei.lpParameters = a.as_ptr(); sei.lpDirectory = cwd.as_ptr(); sei.nShow = SW_SHOWNORMAL;
    unsafe { ShellExecuteExW(&mut sei) };
}

fn cmd_admin_label() -> &'static str { t!("Открыть cmd от имени администратора", "Open cmd as administrator", ja: "管理者としてコマンド プロンプトを開く", pt: "Abrir cmd como administrador", zh: "以管理员身份打开命令提示符", es: "Abrir cmd como administrador", de: "cmd als Administrator öffnen", fr: "Ouvrir l’invite de commandes en tant qu’administrateur", tr: "cmd'yi yönetici olarak aç", tw: "以系統管理員身分開啟命令提示字元") }
fn ps_admin_label() -> &'static str { t!("Открыть PowerShell от имени администратора", "Open PowerShell as administrator", ja: "管理者として PowerShell を開く", pt: "Abrir PowerShell como administrador", zh: "以管理员身份打开 PowerShell", es: "Abrir PowerShell como administrador", de: "PowerShell als Administrator öffnen", fr: "Ouvrir PowerShell en tant qu’administrateur", tr: "PowerShell'i yönetici olarak aç", tw: "以系統管理員身分開啟 PowerShell") }
fn term_label() -> &'static str { t!("Открыть в Терминале", "Open in Terminal", ja: "ターミナルで開く", pt: "Abrir no Terminal", zh: "在终端中打开", es: "Abrir en Terminal", de: "In Terminal öffnen", fr: "Ouvrir dans le terminal", tr: "Terminal'de aç", tw: "在終端機中開啟") }
fn code_label() -> &'static str { t!("Открыть в VS Code", "Open in VS Code", ja: "VS Code で開く", pt: "Abrir no VS Code", zh: "在 VS Code 中打开", es: "Abrir en VS Code", de: "In VS Code öffnen", fr: "Ouvrir dans VS Code", tr: "VS Code'da aç", tw: "在 VS Code 中開啟") }
fn wt() -> Option<PathBuf> { Some(PathBuf::from(env::var_os("LOCALAPPDATA")?).join(r"Microsoft\WindowsApps\wt.exe")).filter(|p| p.symlink_metadata().is_ok()) }
fn code() -> Option<PathBuf> { [("LOCALAPPDATA", r"Programs\Microsoft VS Code\Code.exe"), ("ProgramFiles", r"Microsoft VS Code\Code.exe")].into_iter().find_map(|(v, sub)| Some(PathBuf::from(env::var_os(v)?).join(sub)).filter(|p| p.is_file())) }
fn open_term(dir: &Path) { if let Some(exe) = wt() { let _ = std::process::Command::new(exe).args(["-d", "."]).current_dir(dir).spawn(); } }
fn open_code(what: &Path) { if let Some(exe) = code() { let _ = std::process::Command::new(exe).arg(what).spawn(); } }

fn item_menu(h: HWND, dir: &Path, paths: &[PathBuf], at: Option<POINT>) {
    let mut extra = vec![(MENU_CMD, t!("Открыть командную строку здесь", "Open cmd here", ja: "ここでコマンド プロンプトを開く", pt: "Abrir cmd aqui", zh: "在此处打开命令提示符", es: "Abrir cmd aquí", de: "Eingabeaufforderung hier öffnen", fr: "Ouvrir l’invite de commandes ici", tr: "cmd'yi burada aç", tw: "在此處開啟命令提示字元"))];
    if code().is_some() && paths.len() == 1 { extra.push((MENU_CODE, code_label())); }
    if wt().is_some() { extra.insert(1, (MENU_TERM, term_label())); }
    let here = match paths { [p] if p.is_dir() => p.as_path(), _ => dir };
    if console_dir(here) { extra.splice(1..1, [(MENU_CMD_ADMIN, cmd_admin_label()), (MENU_PS_ADMIN, ps_admin_label())]); }
    if paths.len() == 1 { extra.push((MENU_RENAME, t!("Переименовать", "Rename", ja: "名前の変更", pt: "Renomear", zh: "重命名", es: "Cambiar nombre", de: "Umbenennen", fr: "Renommer", tr: "Yeniden adlandır", tw: "重新命名", ko: "이름 바꾸기"))); }
    match sh::show(h, paths, &extra, at) {
        Ok(sh::MenuChoice::Custom(MENU_CMD)) => open_cmd(here),
        Ok(sh::MenuChoice::Custom(MENU_TERM)) => open_term(here),
        Ok(sh::MenuChoice::Custom(MENU_CMD_ADMIN)) => open_admin(h, here, false),
        Ok(sh::MenuChoice::Custom(MENU_PS_ADMIN)) => open_admin(h, here, true),
        Ok(sh::MenuChoice::Custom(MENU_CODE)) => open_code(&paths[0]),
        Ok(sh::MenuChoice::Custom(MENU_RENAME)) => unsafe {
            let (list, ..) = selected();
            let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
            if i >= 0 { SetFocus(list); put(list, LVM_EDITLABELW, i as usize, 0); }
        },
        Ok(sh::MenuChoice::Dismissed) | Err(_) => {}
        _ => reload(h),
    }
}

fn icons_marker() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"WinRust\desktop-icons-hidden.txt") }
fn small_marker() -> PathBuf { icons_marker().with_file_name("small-icons") }
fn desktop_menu_theme() -> PathBuf { icons_marker().with_file_name("desktop-menu-theme.txt") }
fn desktop_scale_file() -> PathBuf { icons_marker().with_file_name("desktop-scale.txt") }
fn desktop_scale() -> u32 {
    fs::read_to_string(desktop_scale_file()).ok().and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|v| [75, 85, 100, 125].contains(v))
        .unwrap_or(if small_marker().exists() { 75 } else { 100 })
}
fn desktop_row_spacing_with_min(height: i32, desired: i32, min_cy: i32) -> i32 {
    if height <= 0 || desired <= 0 { return desired; }
    let floor = min_cy.max(1);
    let fitted = height / ((height + desired - 1) / desired);
    if fitted >= floor && fitted * 5 >= desired * 4 { fitted } else { desired.max(floor) }
}
fn desktop_row_spacing(height: i32, desired: i32) -> i32 {
    desktop_row_spacing_with_min(height, desired, (desired * 9 + 9) / 10)
}
fn set_desktop_spacing(list: HWND) -> bool {
    let scale = desktop_scale() as i32;
    let icon_px = (32 * scale + 50) / 100;
    let (cx, desired_cy) = ((96 * scale + 50) / 100, (104 * scale + 50) / 100);
    // Floor guarantees icon + pad_top(6) + gap(5) + 2-line wrapped label + pad_bot(6) never overlaps the row below.
    let min_cy = ui::sc(icon_px + 48);
    let cy = desktop_row_spacing_with_min((unsafe { GetSystemMetrics(SM_CYSCREEN) }) - desk_top() - desk_bottom(), ui::sc(desired_cy), min_cy);
    let want = ((cy as isize) << 16) | ui::sc(cx) as isize;
    if put(list, LVM_GETITEMSPACING, 0, 0) == want { return false; }
    put(list, LVM_SETICONSPACING, 0, want);
    true
}

unsafe fn desktop_icon(system_index: i32) -> i32 {
    if system_index < 0 { return I_IMAGENONE; }
    if let Some(index) = DESK_ICON_MAP.with_borrow(|map| map.get(&system_index).copied()) { return index; }
    let px = ui::sc((32 * desktop_scale() as i32 + 50) / 100).max(1);
    let mut icon = desk_icons::build_hd_hicon(system_index, px);
    if icon.is_null() {
        let mut fi: SHFILEINFOW = std::mem::zeroed();
        let source = SHGetFileInfoW(w("C:\\").as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_LARGEICON);
        let raw = ImageList_GetIcon(source as _, system_index, ILD_NORMAL as u32);
        if raw.is_null() { return I_IMAGENONE; }
        let resized = CopyImage(raw as _, IMAGE_ICON, px, px, 0) as HICON;
        if !resized.is_null() { DestroyIcon(raw); icon = resized; } else { icon = raw; }
    }
    let index = ImageList_ReplaceIcon(DESK_IL.get() as _, -1, icon);
    DestroyIcon(icon);
    if index >= 0 { DESK_ICON_MAP.with_borrow_mut(|map| { map.insert(system_index, index); }); }
    index
}

unsafe fn apply_icon_size(list: HWND) {
    let scale = desktop_scale() as i32;
    let px = ui::sc((32 * scale + 50) / 100).max(1);
    desk_icons::clear_cache(px); desk_alpha::clear_label_cache();
    let il = ImageList_Create(px, px, ILC_COLOR32 | ILC_MASK, 64, 64);
    if il == 0 { return; }
    let old = DESK_IL.replace(il as isize);
    DESK_ICON_MAP.with_borrow_mut(HashMap::clear);
    put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, il as isize);
    if old != 0 { ImageList_Destroy(old as _); }
    if set_desktop_spacing(list) { desk::relayout(list); }
    let font = windows_sys::Win32::Graphics::Gdi::CreateFontW(-ui::sc((13 * scale + 50) / 100), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 4, 0, w(ui::ui_face()).as_ptr());
    put(list, WM_SETFONT, font as usize, 1);
    let old_font = DESK_FONT.replace(font as isize);
    if old_font != 0 { windows_sys::Win32::Graphics::Gdi::DeleteObject(old_font as _); }
    desk_alpha::request_render(list);
}

fn icons_hidden() -> bool { icons_marker().exists() }
fn set_icons_hidden(hide: bool) {
    let m = icons_marker();
    if hide { if let Some(d) = m.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(&m, "1"); } else { let _ = fs::remove_file(&m); }
    let list = ST.with_borrow(|st| st.list);
    unsafe { ShowWindow(list, if hide { SW_HIDE } else { SW_SHOW }); if !hide { desk_alpha::request_render(list); } }
}

unsafe fn bg_menu(h: HWND, at: Option<POINT>) {
    let m = CreatePopupMenu();
    menu::item(m, 1, "\u{E8F4}", t!("Новая папка", "New folder", ja: "新しいフォルダー", pt: "Nova pasta", zh: "新建文件夹", es: "Nueva carpeta", de: "Neuer Ordner", fr: "Nouveau dossier", tr: "Yeni klasör", tw: "新增資料夾"), false);
    menu::item(m, 2, "\u{E8A5}", t!("Новый текстовый файл", "New text file", ja: "新しいテキスト ドキュメント", pt: "Novo arquivo de texto", zh: "新建文本文件", es: "Nuevo archivo de texto", de: "Neue Textdatei", fr: "Nouveau fichier texte", tr: "Yeni metin dosyası", tw: "新增文字檔"), false);
    let paste_lbl = t!("Вставить", "Paste", ja: "貼り付け", pt: "Colar", zh: "粘贴", es: "Pegar", de: "Einfügen", fr: "Coller", tr: "Yapıştır", tw: "貼上");
    if sh::can_paste() { menu::item(m, 3, "\u{E77F}", paste_lbl, false); } else { menu::item_off(m, 3, "\u{E77F}", paste_lbl); }
    if console_dir(&cur_dir()) {
        menu::item(m, 17, "\u{E756}", t!("Открыть командную строку здесь", "Open cmd here", ja: "ここでコマンド プロンプトを開く", pt: "Abrir cmd aqui", zh: "在此处打开命令提示符", es: "Abrir cmd aquí", de: "Eingabeaufforderung hier öffnen", fr: "Ouvrir l’invite de commandes ici", tr: "cmd'yi burada aç", tw: "在此處開啟命令提示字元"), false);
        menu::item(m, 33, "\u{E7EF}", cmd_admin_label(), false);
        menu::item(m, 34, "\u{E7EF}", ps_admin_label(), false);
        if wt().is_some() { menu::item(m, 18, "\u{E756}", term_label(), false); }
        if code().is_some() { menu::item(m, 19, "\u{E943}", code_label(), false); }
    }
    menu::sep(m);
    menu::item(m, 8, "\u{E8D2}", t!("Упорядочить значки по имени", "Sort icons by name", ja: "名前順にアイコンを並べ替え", pt: "Classificar ícones por nome", zh: "按名称排列图标", es: "Ordenar íconos por nombre", de: "Symbole nach Name sortieren", fr: "Trier les icônes par nom", tr: "Simgeleri ada göre sırala", tw: "依名稱排列圖示"), false);
    menu::item(m, 9, "\u{E787}", t!("Упорядочить значки по дате", "Sort icons by date", ja: "日付順にアイコンを並べ替え", pt: "Classificar ícones por data", zh: "按日期排列图标", es: "Ordenar íconos por fecha", de: "Symbole nach Datum sortieren", fr: "Trier les icônes par date", tr: "Simgeleri tarihe göre sırala", tw: "依日期排列圖示"), false);
    menu::item(m, 10, "\u{E9D9}", t!("Упорядочить значки по размеру", "Sort icons by size", ja: "サイズ順にアイコンを並べ替え", pt: "Classificar ícones por tamanho", zh: "按大小排列图标", es: "Ordenar íconos por tamaño", de: "Symbole nach Größe sortieren", fr: "Trier les icônes par taille", tr: "Simgeleri boyuta göre sırala", tw: "依大小排列圖示"), false);
    menu::item(m, 11, "\u{E80A}", t!("Выровнять значки", "Arrange icons", ja: "アイコンの整列", pt: "Alinhar ícones", zh: "排列图标", es: "Organizar íconos", de: "Symbole anordnen", fr: "Organiser les icônes", tr: "Simgeleri düzenle", tw: "排列圖示"), false);
    let sizes = CreatePopupMenu();
    for (id, size) in [(40usize, 75), (41, 85), (42, 100), (43, 125)] { menu::item(sizes, id, "\u{E8A9}", &format!("{size}%"), desktop_scale() == size); }
    menu::submenu(m, "\u{E8A9}", t!("Размер рабочего стола (значки и текст)", "Desktop size (icons and text)", ja: "デスクトップのサイズ (アイコンと文字)", pt: "Tamanho da área de trabalho (ícones e texto)", zh: "桌面大小（图标和文字）", es: "Tamaño del escritorio (iconos y texto)", de: "Desktopgröße (Symbole und Text)", fr: "Taille du bureau (icônes et texte)", tr: "Masaüstü boyutu (simge ve metin)", tw: "桌面大小（圖示與文字）"), sizes);
    let lbl = if desktop_scale() < 100 { t!("Крупные значки", "Large icons", ja: "大きいアイコン", pt: "Ícones grandes", zh: "大图标", es: "Íconos grandes", de: "Große Symbole", fr: "Grandes icônes", tr: "Büyük simgeler", tw: "大圖示") } else { t!("Мелкие значки", "Small icons", ja: "小さいアイコン", pt: "Ícones pequenos", zh: "小图标", es: "Íconos pequeños", de: "Kleine Symbole", fr: "Petites icônes", tr: "Küçük simgeler", tw: "小圖示") };
    menu::item(m, 12, "\u{E8A9}", lbl, false);
    let lbl = if icons_hidden() { t!("Показать значки рабочего стола", "Show desktop icons", ja: "デスクトップ アイコンを表示", pt: "Mostrar ícones da área de trabalho", zh: "显示桌面图标", es: "Mostrar íconos del escritorio", de: "Desktopsymbole anzeigen", fr: "Afficher les icônes du bureau", tr: "Masaüstü simgelerini göster", tw: "顯示桌面圖示") } else { t!("Скрыть значки рабочего стола", "Hide desktop icons", ja: "デスクトップ アイコンを非表示", pt: "Ocultar ícones da área de trabalho", zh: "隐藏桌面图标", es: "Ocultar íconos del escritorio", de: "Desktopsymbole ausblenden", fr: "Masquer les icônes du bureau", tr: "Masaüstü simgelerini gizle", tw: "隱藏桌面圖示") };
    menu::item(m, 7, "\u{E7B3}", lbl, false);
    menu::item(m, 44, "\u{E790}", t!("Стиль WinRust для меню значков", "Use WinRust theme for icon menus", ja: "アイコンのメニューに WinRust テーマを使う", pt: "Usar o tema WinRust nos menus dos ícones", zh: "图标右键菜单使用 WinRust 主题"), desktop_menu_theme().exists());
    menu::sep(m);
    menu::item(m, 35, "\u{E7F4}", t!("Параметры экрана", "Display settings", ja: "ディスプレイ設定", pt: "Configurações de exibição", zh: "显示设置", es: "Configuración de pantalla", de: "Anzeigeeinstellungen", fr: "Paramètres d’affichage", tr: "Ekran ayarları", tw: "顯示設定"), false);
    menu::item(m, 36, "\u{E771}", t!("Персонализация", "Personalize", ja: "個人用設定", pt: "Personalizar", zh: "个性化", es: "Personalizar", de: "Anpassen", fr: "Personnaliser", tr: "Kişiselleştir", tw: "個人化"), false);
    menu::sep(m);
    menu::item(m, 4, "\u{E72C}", t!("Обновить", "Refresh", ja: "最新の情報に更新", pt: "Atualizar", zh: "刷新", es: "Actualizar", de: "Aktualisieren", fr: "Actualiser", tr: "Yenile", tw: "重新整理"), false);
    let disk = env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join(r"winrust-disk\wiztree.exe")).filter(|p| p.is_file());
    if disk.is_some() { menu::item(m, 6, "\u{EDA2}", t!("Занятое место (WinRust Disk)", "Disk usage (WinRust Disk)", ja: "ディスク使用量 (WinRust Disk)", pt: "Uso do disco (WinRust Disk)", zh: "磁盘占用（WinRust Disk）", es: "Uso del disco (WinRust Disk)", de: "Speicherbelegung (WinRust Disk)", fr: "Utilisation du disque (WinRust Disk)", tr: "Disk kullanımı (WinRust Disk)", tw: "磁碟使用量（WinRust Disk）"), false); }
    menu::item(m, 5, "\u{E946}", t!("Свойства", "Properties", ja: "プロパティ", pt: "Propriedades", zh: "属性", es: "Propiedades", de: "Eigenschaften", fr: "Propriétés", tr: "Özellikler", tw: "內容"), false);

    let id = menu::track_at(h, m, at);
    let dir = cur_dir();
    match id {
        7 => return set_icons_hidden(!icons_hidden()),
        44 => return flip_marker(&desktop_menu_theme()),
        17 => open_cmd(&dir),
        33 | 34 => return open_admin(h, &dir, id == 34),
        35 => return winrust_common::settings::open("ms-settings:display"),
        36 => return winrust_common::settings::open("ms-settings:personalization"),
        18 => open_term(&dir),
        19 => open_code(&dir),
        40..=43 | 12 => {
            let size = if id == 12 { if desktop_scale() < 100 { 100 } else { 75 } } else { [75, 85, 100, 125][id as usize - 40] };
            let k = desktop_scale_file();
            if let Some(parent) = k.parent() { let _ = fs::create_dir_all(parent); }
            let _ = fs::write(k, size.to_string());
            apply_icon_size(ST.with_borrow(|st| st.list));
        }
        8..=11 => {
            if id != 11 { SORT_COL.store([0, 1, 3][id as usize - 8], Relaxed); SORT_ASC.store(true, Relaxed); }
            let _ = fs::remove_file(desk::pos_file());
        }
        6 => { if let Some(exe) = disk { let _ = std::process::Command::new(exe).arg(dir.to_string_lossy().chars().take(2).collect::<String>()).spawn(); } }
        1 | 2 => {
            let made = if id == 1 { new_entry(&dir, t!("Новая папка", "New folder", ja: "新しいフォルダー", pt: "Nova pasta", zh: "新建文件夹", es: "Nueva carpeta", de: "Neuer Ordner", fr: "Nouveau dossier", tr: "Yeni klasör", tw: "新增資料夾"), true) }
                else { new_entry(&dir, t!("Новый текстовый документ.txt", "New text document.txt", ja: "新しいテキスト ドキュメント.txt", pt: "Novo documento de texto.txt", zh: "新建文本文档.txt", es: "Nuevo documento de texto.txt", de: "Neues Textdokument.txt", fr: "Nouveau document texte.txt", tr: "Yeni metin belgesi.txt", tw: "新增文字文件.txt"), false) };
            reload(h); rename_new(made); return;
        }
        3 => paste(h, &dir),
        5 => properties(&dir),
        _ => {}
    }
    if id != 0 { reload(h); }
}

fn icon_of(p: &Path, dir: bool) -> i32 {
    if is_bin(p) {
        let mut si: SHSTOCKICONINFO = unsafe { std::mem::zeroed() };
        si.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
        unsafe { SHGetStockIconInfo(if BIN_FULL.load(Relaxed) == 2 { SIID_RECYCLERFULL } else { SIID_RECYCLER }, SHGSI_SYSICONINDEX, &mut si) };
        return si.iSysImageIndex;
    }
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let own = !dir && matches!(ext.as_str(), "exe" | "lnk" | "ico" | "url" | "scr");
    let mut fi: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let flags = SHGFI_SYSICONINDEX | SHGFI_SMALLICON | if own { 0 } else { SHGFI_USEFILEATTRIBUTES };
    unsafe { SHGetFileInfoW(w(&p.to_string_lossy()).as_ptr(), if dir { 0x10 } else { 0x80 }, &mut fi, size_of::<SHFILEINFOW>() as u32, flags) };
    fi.iIcon
}

fn shown_name(name: &str, _desktop: bool) -> String {
    if name == BIN { return t!("Корзина", "Recycle Bin", ja: "ごみ箱", pt: "Lixeira", zh: "回收站", es: "Papelera de reciclaje", de: "Papierkorb", fr: "Corbeille", tr: "Geri Dönüşüm Kutusu", tw: "資源回收筒", ko: "휴지통").to_string(); }
    let file = Path::new(name).file_name().map_or_else(|| name.to_string(), |n| n.to_string_lossy().into_owned());
    let lower = file.to_lowercase();
    if lower.ends_with(".lnk") || lower.ends_with(".url") { file[..file.len() - 4].to_string() } else { file }
}

fn rows_of(dir: &Path) -> Option<Vec<Row>> {
    let mut dirs = vec![dir.to_path_buf()];
    dirs.extend(sh::desktop_dirs().into_iter().skip(1));
    let mut rows = vec![Row { name: BIN.into(), dir: false, size: 0, time: 0, icon: -1, hdr: false }];
    for (n, d) in dirs.iter().enumerate() {
        let Ok(rd) = fs::read_dir(d) else { if n == 0 { return None; } else { continue; } };
        for e in rd.flatten() {
            let m = e.metadata().ok();
            if m.as_ref().is_some_and(|m| m.file_attributes() & 2 != 0) { continue; }
            let name = if n == 0 { e.file_name().to_string_lossy().into_owned() } else { e.path().to_string_lossy().into_owned() };
            rows.push(row(name, m.as_ref()));
        }
    }
    sort_rows(&mut rows, SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
    Some(rows)
}

fn load(_h: HWND, dir: PathBuf) {
    let Some(rows) = rows_of(&dir) else { return };
    let (list, n) = ST.with_borrow_mut(|st| { st.dir = dir; st.rows = rows; (st.list, st.rows.len()) });
    put(list, LVM_DELETEALLITEMS, 0, 0);
    desk::fill(list, n);
}
fn reload(h: HWND) { load(h, cur_dir()); }

fn selected() -> (HWND, PathBuf, Vec<PathBuf>) {
    ST.with_borrow(|st| {
        let (mut sel, mut i) = (vec![], -1isize);
        loop {
            i = put(st.list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            let Some(r) = usize::try_from(i).ok().and_then(|i| st.rows.get(i)) else { break };
            if !r.hdr && r.name != BIN { sel.push(st.dir.join(&r.name)); }
        }
        (st.list, st.dir.clone(), sel)
    })
}

/// Multi-monitor static wallpaper renderer ("fill" crop per monitor).
mod wall {
    use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*, UI::WindowsAndMessaging::{IMAGE_BITMAP, LR_LOADFROMFILE, LoadImageW}};

    pub fn fill_src(bw: i32, bh: i32, cw: i32, ch: i32) -> (i32, i32, i32, i32) {
        let (sw, sh) = if bw as i64 * ch as i64 > bh as i64 * cw as i64 { (bh * cw / ch.max(1), bh) } else { (bw, bw * ch / cw.max(1)) };
        ((bw - sw) / 2, (bh - sh) / 2, sw, sh)
    }

    pub fn monitors(vx: i32, vy: i32) -> Vec<RECT> {
        unsafe extern "system" fn each(_: HMONITOR, _: HDC, r: *mut RECT, lp: isize) -> i32 { unsafe { (*(lp as *mut Vec<RECT>)).push(*r) }; 1 }
        let mut v: Vec<RECT> = Vec::new();
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut v as *mut _ as isize) };
        v.iter().map(|r| RECT { left: r.left - vx, top: r.top - vy, right: r.right - vx, bottom: r.bottom - vy }).collect()
    }

    pub fn load(vx: i32, vy: i32, cw: i32, ch: i32) -> isize {
        let Ok(base) = std::env::var("LOCALAPPDATA") else { return 0 };
        let path: Vec<u16> = format!(r"{base}\rs-shell\wallpaper.bmp").encode_utf16().chain([0]).collect();
        unsafe {
            let src = LoadImageW(std::ptr::null_mut(), path.as_ptr(), IMAGE_BITMAP, 0, 0, LR_LOADFROMFILE);
            if src.is_null() { return 0; }
            let mut bm: BITMAP = std::mem::zeroed();
            GetObjectW(src, size_of::<BITMAP>() as i32, &mut bm as *mut _ as _);
            let screen = GetDC(std::ptr::null_mut());
            let dst = CreateCompatibleBitmap(screen, cw, ch);
            let (sdc, ddc) = (CreateCompatibleDC(screen), CreateCompatibleDC(screen));
            let (o1, o2) = (SelectObject(sdc, src), SelectObject(ddc, dst));
            PatBlt(ddc, 0, 0, cw, ch, BLACKNESS);
            SetStretchBltMode(ddc, HALFTONE);
            let mut mons = monitors(vx, vy);
            if mons.is_empty() { mons.push(RECT { left: 0, top: 0, right: cw, bottom: ch }); }
            for m in mons {
                let (mw, mh) = (m.right - m.left, m.bottom - m.top);
                let (sx, sy, sw, sh) = fill_src(bm.bmWidth, bm.bmHeight, mw, mh);
                StretchBlt(ddc, m.left, m.top, mw, mh, sdc, sx, sy, sw, sh, SRCCOPY);
            }
            SelectObject(sdc, o1); SelectObject(ddc, o2); DeleteDC(sdc); DeleteDC(ddc); ReleaseDC(std::ptr::null_mut(), screen); DeleteObject(src);
            dst as isize
        }
    }

    pub fn paint(dc: HDC, bmp: isize, cw: i32, ch: i32) {
        unsafe { let m = CreateCompatibleDC(dc); let old = SelectObject(m, bmp as _); BitBlt(dc, 0, 0, cw, ch, m, 0, 0, SRCCOPY); SelectObject(m, old); DeleteDC(m); }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn fill_crops_to_the_screen_aspect() {
            assert_eq!(super::fill_src(1920, 1080, 1920, 1080), (0, 0, 1920, 1080));
            assert_eq!(super::fill_src(1920, 1080, 1080, 1080), (420, 0, 1080, 1080));
            assert_eq!(super::fill_src(1920, 1080, 2560, 1080), (0, 135, 1920, 810));
            assert_eq!(super::fill_src(100, 100, 0, 0).2, 100);
        }
    }
}

/// COM/Shell integration for desktop file operations, context menus, clipboard, and OLE drag-and-drop.
mod sh {
    use std::{cell::RefCell, ffi::c_void, os::windows::ffi::OsStrExt, path::{Path, PathBuf}};
    use windows::{core::*, Win32::{Foundation::*, System::{Com::*, DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW}, Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock}, Ole::*, SystemServices::MODIFIERKEYS_FLAGS}, UI::{Shell::{Common::ITEMIDLIST, *}, WindowsAndMessaging::*}}};

    #[derive(Clone, Copy)]
    pub enum Op { Copy, Move, Delete, Erase }

    pub fn desktop_dirs() -> Vec<PathBuf> {
        [&FOLDERID_Desktop, &FOLDERID_PublicDesktop].iter().filter_map(|id| unsafe {
            let p = SHGetKnownFolderPath(*id, KF_FLAG_DEFAULT, None).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const c_void));
            s.map(PathBuf::from)
        }).collect()
    }
    pub fn init() { unsafe { let _ = OleInitialize(None); } }
    fn wide(p: &Path) -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() }
    fn item(p: &Path) -> Result<IShellItem> { unsafe { SHCreateItemFromParsingName(PCWSTR(wide(p).as_ptr()), None) } }

    pub fn paste_items(h: *mut c_void, to: &Path) -> Result<()> {
        unsafe {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?; fo.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR)?;
            fo.CopyItems(&OleGetClipboard()?, &item(to)?)?; fo.PerformOperations()
        }
    }

    pub fn fileop(h: *mut c_void, op: Op, from: &[PathBuf], to: &Path) -> Result<()> {
        unsafe {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?;
            fo.SetOperationFlags(match op { Op::Delete => FOF_ALLOWUNDO, Op::Erase => FILEOPERATION_FLAGS(0), _ => FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR })?;
            let dest = if matches!(op, Op::Delete | Op::Erase) { None } else { Some(item(to)?) };
            for p in from {
                let it = item(p)?;
                match (op, &dest) { (Op::Copy, Some(d)) => fo.CopyItem(&it, d, PCWSTR::null(), None)?, (Op::Move, Some(d)) => fo.MoveItem(&it, d, PCWSTR::null(), None)?, _ => fo.DeleteItem(&it, None)? }
            }
            fo.PerformOperations()
        }
    }

    pub fn rename(h: *mut c_void, from: &Path, new: &str) -> Result<()> {
        unsafe {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?; fo.SetOperationFlags(FOF_ALLOWUNDO)?;
            fo.RenameItem(&item(from)?, PCWSTR(wide(Path::new(new)).as_ptr()), None)?; fo.PerformOperations()
        }
    }

    pub fn clip_set(h: *mut c_void, paths: &[PathBuf], cut: bool) -> Result<()> {
        unsafe {
            let data: IDataObject = selection_ui(HWND(h), paths)?;
            let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0 as u32, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
            let hg = GlobalAlloc(GMEM_MOVEABLE, 4)?;
            *(GlobalLock(hg) as *mut u32) = if cut { DROPEFFECT_MOVE.0 } else { DROPEFFECT_COPY.0 };
            let _ = GlobalUnlock(hg);
            let med = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: hg }, pUnkForRelease: std::mem::ManuallyDrop::new(None) };
            data.SetData(&fmt, &med, true)?;
            OleSetClipboard(&data)
        }
    }

    pub fn can_paste() -> bool {
        unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() || IsClipboardFormatAvailable(RegisterClipboardFormatW(w!("Shell IDList Array"))).is_ok() }
    }

    pub fn clip_get() -> Option<(Vec<PathBuf>, bool)> {
        unsafe {
            let o = OleGetClipboard().ok()?;
            let paths = hdrop_paths(&o).ok().filter(|p| !p.is_empty())?;
            let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0 as u32, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
            let cut = o.GetData(&fmt).ok().is_some_and(|mut m| {
                let p = GlobalLock(m.u.hGlobal) as *const u32;
                let v = if p.is_null() { 0 } else { *p };
                let _ = GlobalUnlock(m.u.hGlobal); ReleaseStgMedium(&mut m);
                v & DROPEFFECT_MOVE.0 != 0
            });
            Some((paths, cut))
        }
    }
    pub fn clip_clear() { unsafe { let _ = OleSetClipboard(None); } }

    struct Pidls(Vec<*mut ITEMIDLIST>);
    impl Drop for Pidls { fn drop(&mut self) { for p in &self.0 { unsafe { CoTaskMemFree(Some(*p as *const c_void)) }; } } }

    fn selection_ui<T: Interface>(h: HWND, paths: &[PathBuf]) -> Result<T> {
        unsafe {
            let mut abs = Pidls(vec![]);
            for p in paths { abs.0.push(SHGetIDListFromObject(&item(p)?)?); }
            if paths.windows(2).any(|p| p[0].parent() != p[1].parent()) {
                let ids: Vec<*const ITEMIDLIST> = abs.0.iter().map(|p| p.cast_const()).collect();
                return SHGetDesktopFolder()?.GetUIObjectOf(h, &ids, None);
            }
            let parent: IShellFolder = SHBindToParent(abs.0[0], None)?;
            let kids: Vec<*const ITEMIDLIST> = abs.0.iter().map(|&p| ILFindLastID(p) as *const _).collect();
            parent.GetUIObjectOf(h, &kids, None)
        }
    }

    enum MenuMessages { Native(IContextMenu2), Themed(IContextMenu3) }
    thread_local! { static MENU_MESSAGES: RefCell<Option<MenuMessages>> = const { RefCell::new(None) }; }

    pub fn menu_msg(m: u32, wp: usize, lp: isize) -> Option<isize> {
        let handled = if matches!(m, super::WM_DRAWITEM | super::WM_MEASUREITEM) { 1 } else { 0 };
        MENU_MESSAGES.with_borrow(|c| unsafe {
            match c.as_ref()? {
                MenuMessages::Themed(cm) => { let mut r = LRESULT(handled); cm.HandleMenuMsg2(m, WPARAM(wp), LPARAM(lp), Some(&mut r)).ok()?; Some(if handled != 0 { handled } else { r.0 }) }
                MenuMessages::Native(cm) if m != super::WM_MENUCHAR => cm.HandleMenuMsg(m, WPARAM(wp), LPARAM(lp)).ok().map(|_| handled),
                _ => None,
            }
        })
    }

    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL { unsafe { (*(lp.0 as *mut Vec<isize>)).push(h.0 as isize); } TRUE }
    pub(crate) fn top_windows() -> Vec<isize> { let mut v = vec![]; unsafe { let _ = EnumWindows(Some(collect), LPARAM(&mut v as *mut _ as isize)); } v }

    pub(crate) fn keep_on_screen(before: Vec<isize>) {
        std::thread::spawn(move || unsafe {
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(150));
                for h in top_windows().into_iter().filter(|h| !before.contains(h)) {
                    let h = HWND(h as *mut c_void);
                    let mut r = RECT::default();
                    if !IsWindowVisible(h).as_bool() || IsZoomed(h).as_bool() || GetWindowRect(h, &mut r).is_err() || r.right <= r.left { continue; }
                    let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO { cbSize: size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32, ..Default::default() };
                    let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(h, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST);
                    if !windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() { continue; }
                    let a = mi.rcWork;
                    if r.right - r.left > a.right - a.left || r.bottom - r.top > a.bottom - a.top { continue; }
                    let (x, y) = (r.left.min(a.right - (r.right - r.left)).max(a.left), r.top.min(a.bottom - (r.bottom - r.top)).max(a.top));
                    if (x, y) != (r.left, r.top) { let _ = SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
                }
            }
        });
    }

    pub enum MenuChoice { Dismissed, Shell, Custom(u32) }

    pub fn show(h: *mut c_void, paths: &[PathBuf], extra: &[(u32, &str)], at: Option<windows_sys::Win32::Foundation::POINT>) -> Result<MenuChoice> {
        unsafe {
            let hwnd = HWND(h);
            let pt = match at { Some(at) => POINT { x: at.x, y: at.y }, None => { let mut pt = POINT::default(); GetCursorPos(&mut pt)?; pt } };
            let cm: IContextMenu = selection_ui(hwnd, paths)?;
            let menu = CreatePopupMenu()?;
            let mut popup = super::menu::Popup::new(menu.0);
            let shift = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0;
            cm.QueryContextMenu(menu, 0, 1, 0x7FFF, if shift { CMF_NORMAL | CMF_EXTENDEDVERBS } else { CMF_NORMAL }).ok()?;
            if !extra.is_empty() {
                let _ = InsertMenuW(menu, 0, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
                for (id, text) in extra.iter().rev() { let t: Vec<u16> = text.encode_utf16().chain([0]).collect(); let _ = InsertMenuW(menu, 0, MF_BYPOSITION | MF_STRING, *id as usize, PCWSTR(t.as_ptr())); }
            }
            if super::desktop_menu_theme().exists() { popup.apply_shell_theme(); }
            let themed = if super::menu::themed_shell_active() { cm.cast::<IContextMenu3>().ok().map(MenuMessages::Themed) } else { None };
            MENU_MESSAGES.set(themed.or_else(|| cm.cast::<IContextMenu2>().ok().map(MenuMessages::Native)));
            let id = TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0, pt.x, pt.y, hwnd, None).0;
            MENU_MESSAGES.set(None);
            if id == 0 || extra.iter().any(|e| e.0 as i32 == id) { return Ok(if id == 0 { MenuChoice::Dismissed } else { MenuChoice::Custom(id as u32) }); }
            if id > 0 {
                let ci = CMINVOKECOMMANDINFOEX { cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32, fMask: CMIC_MASK_PTINVOKE, hwnd, lpVerb: PCSTR((id - 1) as usize as *const u8), nShow: SW_SHOWNORMAL.0, ptInvoke: pt, ..Default::default() };
                let before = top_windows();
                cm.InvokeCommand(&ci as *const _ as *const CMINVOKECOMMANDINFO)?;
                keep_on_screen(before);
            }
            Ok(MenuChoice::Shell)
        }
    }

    pub fn drag(h: *mut c_void, list: *mut c_void, paths: &[PathBuf], drag_bmp: Option<(*mut c_void, i32, i32)>) -> Result<()> {
        unsafe {
            let hwnd = HWND(h);
            let data: IDataObject = selection_ui(hwnd, paths)?;
            if let Ok(helper) = CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) {
                if let Some((hbmp, bw, bh)) = drag_bmp.filter(|(b, w, h)| !b.is_null() && *w > 0 && *h > 0) {
                    let shdi = SHDRAGIMAGE { sizeDragImage: SIZE { cx: bw, cy: bh }, ptOffset: POINT { x: bw / 2, y: bh / 2 }, hbmpDragImage: windows::Win32::Graphics::Gdi::HBITMAP(hbmp), crColorKey: COLORREF(0x00FF_00FF) };
                    if helper.InitializeFromBitmap(&shdi, &data).is_err() { let _ = windows::Win32::Graphics::Gdi::DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(hbmp)); }
                } else if !list.is_null() { let _ = helper.InitializeFromWindow(Some(HWND(list)), None, &data); }
            } else if let Some((hbmp, ..)) = drag_bmp.filter(|(b, ..)| !b.is_null()) {
                let _ = windows::Win32::Graphics::Gdi::DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(hbmp));
            }
            SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)?;
            Ok(())
        }
    }

    fn hdrop_paths(o: &IDataObject) -> Result<Vec<PathBuf>> {
        unsafe {
            let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0 as u32, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
            let mut med = o.GetData(&fmt)?;
            let hd = HDROP(med.u.hGlobal.0);
            let mut out = vec![];
            for i in 0..DragQueryFileW(hd, u32::MAX, None) {
                let mut buf = vec![0u16; DragQueryFileW(hd, i, None) as usize + 1];
                let n = DragQueryFileW(hd, i, Some(&mut buf)) as usize;
                out.push(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
            }
            ReleaseStgMedium(&mut med);
            Ok(out)
        }
    }

    #[implement(IDropTarget)]
    struct DropT { main: isize, own: isize, dragged: RefCell<Vec<PathBuf>>, lit: std::cell::Cell<isize>, helper: Option<IDropTargetHelper> }

    fn copies(k: MODIFIERKEYS_FLAGS, from: Option<&PathBuf>, to: &Path) -> bool { k.0 & 8 != 0 || from.and_then(|p| p.components().next()) != to.components().next() }
    pub(super) fn to_do(paths: Vec<PathBuf>, to: &Path, copy: bool) -> Vec<PathBuf> { paths.into_iter().filter(|p| p != to && (copy || p.parent() != Some(to))).collect() }

    impl DropT {
        fn target(&self, pt: &POINTL) -> Option<PathBuf> {
            use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::ScreenToClient};
            let mut p = POINT { x: pt.x, y: pt.y };
            let list = super::ST.with_borrow(|st| st.list);
            unsafe { ScreenToClient(list, &mut p) };
            let mut ht: super::LVHITTESTINFO = unsafe { std::mem::zeroed() };
            ht.pt = p;
            let i = super::put(list, super::LVM_HITTEST, 0, &mut ht as *mut _ as isize);
            let row = super::ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.rows.get(i)).filter(|r| (r.dir || r.name == super::BIN) && !r.hdr).map(|r| st.dir.join(&r.name)));
            let row = row.filter(|t| !self.dragged.borrow().contains(t));
            self.light(if row.is_some() { i } else { -1 });
            row.or_else(|| Some(super::cur_dir()))
        }
        fn light(&self, i: isize) {
            let old = self.lit.replace(i);
            if old == i { return; }
            let list = super::ST.with_borrow(|st| st.list);
            for (row, state) in [(old, 0), (i, super::LVIS_DROPHILITED)] {
                if row < 0 { continue; }
                let mut it: super::LVITEMW = unsafe { std::mem::zeroed() };
                it.stateMask = super::LVIS_DROPHILITED; it.state = state;
                super::put(list, super::LVM_SETITEMSTATE, row as usize, &it as *const _ as isize);
                super::put(list, super::LVM_REDRAWITEMS, row as usize, row);
            }
            unsafe { super::desk_alpha::request_render(list) };
        }
        unsafe fn offer(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) {
            *e = match self.target(pt) {
                None => DROPEFFECT_NONE,
                Some(to) if super::is_bin(&to) => DROPEFFECT_MOVE,
                Some(to) if copies(k, self.dragged.borrow().first(), &to) => DROPEFFECT_COPY,
                Some(_) => DROPEFFECT_MOVE,
            };
        }
        fn notify_drop(&self, o: &Ref<'_, IDataObject>, pt: &POINTL, eff: DROPEFFECT) {
            if let (Some(h), Ok(obj)) = (&self.helper, o.ok()) { unsafe { let _ = h.Drop(obj, &POINT { x: pt.x, y: pt.y }, eff); } }
        }
    }

    impl IDropTarget_Impl for DropT_Impl {
        fn DragEnter(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
            *self.dragged.borrow_mut() = o.ok().and_then(hdrop_paths).unwrap_or_default();
            unsafe { self.offer(k, pt, e); if let (Some(h), Ok(obj)) = (&self.helper, o.ok()) { let _ = h.DragEnter(HWND(self.own as *mut c_void), obj, &POINT { x: pt.x, y: pt.y }, *e); } }
            Ok(())
        }
        fn DragOver(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
            unsafe { self.offer(k, pt, e); if let Some(h) = &self.helper { let _ = h.DragOver(&POINT { x: pt.x, y: pt.y }, *e); } }
            Ok(())
        }
        fn DragLeave(&self) -> Result<()> { self.light(-1); if let Some(h) = &self.helper { unsafe { let _ = h.DragLeave(); } } Ok(()) }
        fn Drop(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
            let to = self.target(pt); self.light(-1);
            if super::desk::dragging() { super::desk::dropped_here((pt.x, pt.y)); unsafe { *e = DROPEFFECT_NONE }; self.notify_drop(&o, pt, DROPEFFECT_NONE); return Ok(()); }
            let Some(to) = to else { unsafe { *e = DROPEFFECT_NONE }; self.notify_drop(&o, pt, DROPEFFECT_NONE); return Ok(()); };
            let paths = hdrop_paths(o.ok()?)?;
            if super::is_bin(&to) {
                unsafe { *e = DROPEFFECT_MOVE }; self.notify_drop(&o, pt, DROPEFFECT_MOVE);
                let _ = fileop(self.main as *mut c_void, Op::Delete, &paths, &to);
                unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
                return Ok(());
            }
            let copy = copies(k, paths.first(), &to);
            let paths = to_do(paths, &to, copy);
            if paths.is_empty() { unsafe { *e = DROPEFFECT_NONE }; self.notify_drop(&o, pt, DROPEFFECT_NONE); return Ok(()); }
            let eff = if copy { DROPEFFECT_COPY } else { DROPEFFECT_MOVE };
            unsafe { *e = eff }; self.notify_drop(&o, pt, eff);
            let _ = fileop(self.main as *mut c_void, if copy { Op::Copy } else { Op::Move }, &paths, &to);
            unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
            Ok(())
        }
    }

    pub fn register_drop(list: *mut c_void, main: isize) -> Result<()> {
        let helper = unsafe { CoCreateInstance::<_, IDropTargetHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok() };
        let t: IDropTarget = DropT { main, own: list as isize, dragged: Default::default(), lit: std::cell::Cell::new(-1), helper }.into();
        unsafe { RegisterDragDrop(HWND(list), &t) }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn mixed_desktop_selection_keeps_same_named_files_distinct() {
            init();
            let root = std::env::temp_dir().join(format!("rs-desktop-mixed-{}", std::process::id()));
            let paths = [root.join("user").join("same.txt"), root.join("public").join("same.txt")];
            for path in &paths { std::fs::create_dir_all(path.parent().unwrap()).unwrap(); std::fs::write(path, b"desktop selection fixture").unwrap(); }
            unsafe {
                let data: IDataObject = selection_ui(HWND::default(), &paths).unwrap();
                let selected = hdrop_paths(&data).unwrap();
                let cm: IContextMenu = selection_ui(HWND::default(), &paths).unwrap();
                let menu = CreatePopupMenu().unwrap();
                let loaded = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL);
                let menu_items = GetMenuItemCount(Some(menu));
                DestroyMenu(menu).unwrap();
                let real = |v: &[PathBuf]| { let mut v: Vec<PathBuf> = v.iter().map(|p| std::fs::canonicalize(p).unwrap()).collect(); v.sort(); v };
                let (got, want) = (real(&selected), real(&paths));
                std::fs::remove_dir_all(root).unwrap();
                assert_eq!(got, want); loaded.ok().unwrap(); assert!(menu_items > 0);
            }
        }

        #[test]
        fn a_drop_that_changes_nothing_is_skipped() {
            let p = |s: &str| PathBuf::from(s);
            let to = p(r"C:\a");
            let list = || vec![p(r"C:\a"), p(r"C:\a\x.txt"), p(r"C:\b\y.txt")];
            assert_eq!(to_do(list(), &to, false), [p(r"C:\b\y.txt")]);
            assert_eq!(to_do(list(), &to, true), [p(r"C:\a\x.txt"), p(r"C:\b\y.txt")]);
        }
    }
}

/// Desktop grid persistence, icon dragging, WorkerW live-wallpaper hosting, and context-menu routing.
mod desk {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, FillRect, HDC, ScreenToClient};

    pub const SPAWN_WORKERW: u32 = 0x052C;
    thread_local! {
        static DRAG_FROM: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
        static DROP_AT: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
        static WORKERW: Cell<isize> = const { Cell::new(0) };
    }

    pub unsafe fn size_workerw(cw: i32, ch: i32) {
        let ww = WORKERW.get() as HWND;
        if !ww.is_null() && IsWindow(ww) != 0 { MoveWindow(ww, 0, 0, cw, ch, 1); }
    }
    /// Backwards-compatible icon layout path so upgrades preserve saved icon coordinates.
    pub fn pos_file() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\desktop-icons.txt") }
    fn saved() -> HashMap<String, (i32, i32)> {
        fs::read_to_string(pos_file()).unwrap_or_default().lines().filter_map(|l| {
            let mut p = l.splitn(3, '\t');
            Some((p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.to_string()))
        }).map(|(x, y, n): (i32, i32, String)| (n, (x, y))).collect()
    }
    fn names() -> Vec<String> { ST.with_borrow(|st| st.rows.iter().map(|r| r.name.clone()).collect()) }
    fn origin() -> (i32, i32) { let (vx, vy, ..) = virt(); (-vx + desk_sides().0, -vy + desk_top()) }
    fn pos(list: HWND, i: usize) -> (i32, i32) { let mut p = POINT { x: 0, y: 0 }; put(list, LVM_GETITEMPOSITION, i, &mut p as *mut _ as isize); let o = origin(); (p.x - o.0, p.y - o.1) }
    fn set_pos(list: HWND, i: usize, (x, y): (i32, i32)) { let o = origin(); let p = POINT { x: x + o.0, y: y + o.1 }; put(list, LVM_SETITEMPOSITION32, i, &p as *const _ as isize); }
    pub fn save(list: HWND) {
        let lines: String = names().iter().enumerate().map(|(i, n)| { let (x, y) = pos(list, i); format!("{x}\t{y}\t{n}\n") }).collect();
        let f = pos_file(); let _ = fs::create_dir_all(f.parent().unwrap_or(&f)); let _ = fs::write(f, lines);
    }
    fn work_area(m: RECT, (vx, vy): (i32, i32)) -> RECT {
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect};
        let screen = RECT { left: m.left + vx, top: m.top + vy, right: m.right + vx, bottom: m.bottom + vy };
        let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if unsafe { GetMonitorInfoW(MonitorFromRect(&screen, MONITOR_DEFAULTTONEAREST), &mut mi) } == 0 { return m; }
        let r = mi.rcWork;
        RECT { left: r.left - vx, top: r.top - vy, right: r.right - vx, bottom: r.bottom - vy }
    }

    struct Grid { cx: i32, cy: i32, cells: Vec<(i32, i32)> }
    impl Grid {
        fn of(list: HWND) -> Grid {
            let s = put(list, LVM_GETITEMSPACING, 0, 0) as u32;
            let (cx, cy) = (((s & 0xFFFF) as i32).max(1), ((s >> 16) as i32).max(1));
            let ((vx, vy, ..), o) = (virt(), origin());
            let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
            let (l, r) = desk_sides();
            let mut areas = vec![(0, 0, sw - l - r, sh - desk_top() - desk_bottom())];
            areas.extend(super::wall::monitors(vx, vy).iter().filter(|m| (m.left, m.top) != (-vx, -vy)).map(|m| { let w = work_area(*m, (vx, vy)); (w.left - o.0, w.top - o.1, w.right - o.0, w.bottom - o.1) }));
            Grid::new(cx, cy, &areas)
        }
        fn new(cx: i32, cy: i32, areas: &[(i32, i32, i32, i32)]) -> Grid {
            let mut cells = vec![];
            for &(l, t, r, b) in areas { for c in (l + cx - 1).div_euclid(cx)..r.div_euclid(cx) { cells.extend(((t + cy - 1).div_euclid(cy)..b.div_euclid(cy)).map(|row| (c, row))); } }
            Grid { cx, cy, cells }
        }
        fn nearest(&self, (x, y): (i32, i32)) -> (i32, i32) { ((x + self.cx / 2).div_euclid(self.cx), (y + self.cy / 2).div_euclid(self.cy)) }
        fn cell(&self, p: (i32, i32)) -> Option<(i32, i32)> { Some(self.nearest(p)).filter(|c| self.cells.contains(c)) }
        fn at(&self, (c, r): (i32, i32)) -> (i32, i32) { (c * self.cx, r * self.cy) }
        fn free(&self, taken: &HashSet<(i32, i32)>, want: Option<(i32, i32)>) -> (i32, i32) {
            let mut all = self.cells.iter().copied().filter(|c| !taken.contains(c));
            match want { Some((wc, wr)) => all.min_by_key(|&(c, r)| (c - wc).pow(2) + (r - wr).pow(2)), None => all.next() }.unwrap_or((0, 0))
        }
    }

    pub fn fill(list: HWND, n: usize) {
        for i in 0..n {
            let mut it: LVITEMW = unsafe { std::mem::zeroed() };
            it.mask = LVIF_TEXT | LVIF_IMAGE; it.iItem = i as i32; it.pszText = usize::MAX as *mut u16; it.iImage = -1;
            put(list, LVM_INSERTITEMW, 0, &it as *const _ as isize);
        }
        relayout(list);
        unsafe { desk_alpha::request_render(list) };
    }

    pub fn relayout(list: HWND) {
        let names = names();
        if names.is_empty() || put(list, LVM_GETITEMCOUNT, 0, 0) as usize != names.len() { return; }
        let (g, old) = (Grid::of(list), saved());
        let (mut taken, mut later) = (HashSet::new(), vec![]);
        for (i, name) in names.iter().enumerate() {
            match old.get(name).and_then(|&p| g.cell(p)).filter(|c| !taken.contains(c)) {
                Some(c) => { taken.insert(c); set_pos(list, i, g.at(c)); }
                None => later.push(i),
            }
        }
        let only_new = !later.is_empty() && later.iter().all(|&i| !old.contains_key(&names[i]));
        for i in later { let c = g.free(&taken, None); taken.insert(c); set_pos(list, i, g.at(c)); }
        if only_new { save(list); }
        unsafe { desk_alpha::request_render(list) };
    }

    pub fn drag_start(from: (i32, i32)) { DRAG_FROM.set(Some(from)); DROP_AT.set(None); }
    pub fn dragging() -> bool { DRAG_FROM.get().is_some() }
    pub fn dropped_here(at: (i32, i32)) { DROP_AT.set(Some(at)); }

    pub fn drag_icon(h: HWND, list: HWND) {
        let first = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        let sys_idx = ST.with_borrow_mut(|st| { let dir = st.dir.clone(); let r = st.rows.get_mut(usize::try_from(first).ok()?)?; if r.icon < 0 { r.icon = icon_of(&dir.join(&r.name), r.dir); } Some(r.icon) }).unwrap_or(-1);
        unsafe {
            SetCapture(h as _);
            let mut m: MSG = std::mem::zeroed();
            while GetCapture() == h as _ && GetMessageW(&mut m, ptr::null_mut(), 0, 0) > 0 {
                if m.message == WM_LBUTTONUP { break; }
                if m.message == WM_MOUSEMOVE && sys_idx >= 0 {
                    let mut pt: POINT = std::mem::zeroed();
                    GetCursorPos(&mut pt); ScreenToClient(list, &mut pt);
                    desk_alpha::set_drag_ghost(list, Some((sys_idx, pt.x, pt.y)));
                }
                DispatchMessageW(&m);
            }
            ReleaseCapture(); desk_alpha::set_drag_ghost(list, None);
        }
        drag_end(h, list);
    }

    pub fn drag_end(h: HWND, list: HWND) -> bool {
        let Some(from) = DRAG_FROM.take() else { return false };
        let at = DROP_AT.take().or_else(|| unsafe { let mut c = POINT { x: 0, y: 0 }; GetCursorPos(&mut c); (GetAncestor(WindowFromPoint(c), GA_ROOT) == h).then_some((c.x, c.y)) });
        let Some(at) = at else { return false };
        let mut pt = POINT { x: at.0, y: at.1 };
        unsafe { ScreenToClient(list, &mut pt) };
        let (_, _, paths) = selected();
        let (mut sel, mut i) = (vec![], -1isize);
        loop { i = put(list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize); if i < 0 { break; } sel.push(i as usize); }
        let mut ht: LVHITTESTINFO = unsafe { std::mem::zeroed() };
        ht.pt = pt;
        let tgt = put(list, LVM_HITTEST, 0, &mut ht as *mut _ as isize);
        if tgt >= 0 && !sel.contains(&(tgt as usize)) {
            let target = ST.with_borrow(|st| st.rows.get(tgt as usize).filter(|r| r.dir || r.name == BIN).map(|r| st.dir.join(&r.name)));
            if let Some(t) = target.filter(|_| !paths.is_empty()) {
                let _ = sh::fileop(h as _, if is_bin(&t) { sh::Op::Delete } else { sh::Op::Move }, &paths, &t);
                unsafe { PostMessageW(h, WM_APP, 0, 0) };
                return true;
            }
        }
        let g = Grid::of(list);
        let n = put(list, LVM_GETITEMCOUNT, 0, 0).max(0) as usize;
        let mut taken: HashSet<(i32, i32)> = (0..n).filter(|i| !sel.contains(i)).filter_map(|i| g.cell(pos(list, i))).collect();
        let (dx, dy) = (pt.x - from.0, pt.y - from.1);
        for &i in &sel {
            let (x, y) = pos(list, i);
            let c = g.cell((x + dx, y + dy)).filter(|c| !taken.contains(c)).unwrap_or_else(|| g.free(&taken, Some(g.nearest((x + dx, y + dy)))));
            taken.insert(c); set_pos(list, i, g.at(c));
        }
        save(list); unsafe { desk_alpha::request_render(list) };
        true
    }

    pub unsafe fn spawn_workerw(h: HWND) {
        if WORKERW.get() != 0 && IsWindow(WORKERW.get() as HWND) != 0 { SetTimer(h, 9, 150, None); return; }
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(h, &mut r);
        let ww = CreateWindowExW(0, w("WorkerW").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE, 0, 0, r.right, r.bottom, h, ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
        SetWindowPos(ww, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        WORKERW.set(ww as isize); SetTimer(h, 9, 150, None);
    }

    pub unsafe fn check_live(h: HWND, list: HWND) {
        let ww = WORKERW.get() as HWND;
        let (mut live, mut cutouts) = (false, vec![]);
        if !ww.is_null() && IsWindow(ww) != 0 {
            let (vx, vy, ..) = virt();
            let mons = super::wall::monitors(vx, vy);
            let mut child = GetWindow(ww, GW_CHILD);
            while !child.is_null() {
                if IsWindowVisible(child) != 0 {
                    live = true;
                    let mut wr: RECT = std::mem::zeroed();
                    if GetWindowRect(child, &mut wr) != 0 && wr.right > wr.left && wr.bottom > wr.top {
                        let (mut tl, mut br) = (POINT { x: wr.left, y: wr.top }, POINT { x: wr.right, y: wr.bottom });
                        ScreenToClient(h, &mut tl); ScreenToClient(h, &mut br);
                        let cr = RECT { left: tl.x, top: tl.y, right: br.x, bottom: br.y };
                        if !mons.iter().any(|&m| desk_alpha::covers_monitor(cr, m)) { cutouts.push(cr); }
                    }
                }
                child = GetWindow(child, GW_HWNDNEXT);
            }
        }
        desk_alpha::set_live(h, list, live, cutouts);
    }

    pub unsafe fn erase(dc: HDC) -> bool { let (bmp, cw, ch) = WALL.get(); if bmp != 0 { wall::paint(dc, bmp, cw, ch); true } else { false } }

    pub unsafe fn context_key(msg: &MSG) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_APPS, VK_F10, VK_SHIFT};
        let down = matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN);
        if !down && !matches!(msg.message, WM_KEYUP | WM_SYSKEYUP) { return false; }
        let vk = msg.wParam as u16;
        if vk != VK_APPS && !(vk == VK_F10 && GetKeyState(VK_SHIFT as i32) < 0) { return false; }
        let list = ST.with_borrow(|st| st.list);
        let desktop = GetParent(list);
        if msg.hwnd != list && msg.hwnd != desktop { return false; }
        if down && msg.lParam & (1 << 30) == 0 { SendMessageW(desktop, WM_CONTEXTMENU, msg.hwnd as usize, -1); }
        true
    }

    pub unsafe fn context_menu(h: HWND, list: HWND, lp: LPARAM) {
        let (row, at) = if lp == -1 {
            let mut row = -1;
            if IsWindowVisible(list) != 0 {
                row = put(list, LVM_GETNEXTITEM, usize::MAX, (LVNI_FOCUSED | LVNI_SELECTED) as isize);
                if row < 0 { row = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize); }
            }
            let (mut rc, mut at) = (RECT { left: LVIR_LABEL as i32, ..Default::default() }, POINT { x: ui::sc(12), y: desk_top() });
            if row >= 0 && put(list, LVM_GETITEMRECT, row as usize, &mut rc as *mut _ as isize) != 0 { at = POINT { x: rc.left, y: rc.bottom }; ClientToScreen(list, &mut at); } else { ClientToScreen(h, &mut at); }
            (row, at)
        } else {
            let at = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
            let mut hit = LVHITTESTINFO { pt: at, ..Default::default() };
            ScreenToClient(list, &mut hit.pt);
            let row = if IsWindowVisible(list) != 0 { let index = put(list, LVM_HITTEST, 0, &mut hit as *mut _ as isize); if hit.flags & (LVHT_ONITEMICON | LVHT_ONITEMLABEL | LVHT_ONITEMSTATEICON) != 0 { index } else { -1 } } else { -1 };
            (row, at)
        };
        if row < 0 { bg_menu(h, Some(at)); }
        else if ST.with_borrow(|st| st.rows.get(row as usize).is_some_and(|r| r.name == BIN)) { let _ = sh::show(h, &[BIN.into()], &[], Some(at)); }
        else {
            if put(list, LVM_GETITEMSTATE, row as usize, LVIS_SELECTED as isize) == 0 {
                let mut item = LVITEMW { stateMask: LVIS_SELECTED | LVIS_FOCUSED, ..Default::default() };
                put(list, LVM_SETITEMSTATE, usize::MAX, &item as *const _ as isize);
                item.state = LVIS_SELECTED | LVIS_FOCUSED;
                put(list, LVM_SETITEMSTATE, row as usize, &item as *const _ as isize);
            }
            let (_, dir, paths) = selected();
            if !paths.is_empty() { item_menu(h, &dir, &paths, Some(at)); }
        }
    }

    pub unsafe extern "system" fn workerw_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if m == WM_ERASEBKGND {
            let (bmp, cw, ch) = WALL.get();
            if bmp != 0 { wall::paint(wp as _, bmp, cw, ch); } else { let mut r: RECT = std::mem::zeroed(); GetClientRect(h, &mut r); FillRect(wp as _, &r, windows_sys::Win32::Graphics::Gdi::GetSysColorBrush(1) as _); }
            return 1;
        }
        DefWindowProcW(h, m, wp, lp)
    }

    #[cfg(test)]
    mod tests {
        use super::Grid;
        use std::collections::HashSet;

        #[test]
        fn grid_cells() {
            let g = Grid::new(100, 90, &[(0, 0, 500, 360)]);
            assert_eq!(g.cell((0, 0)), Some((0, 0)));
            assert_eq!(g.cell((149, 44)), Some((1, 0)));
            assert_eq!(g.cell((900, 0)), None);
            let mut taken: HashSet<_> = [(0, 0), (0, 1)].into();
            assert_eq!(g.free(&taken, None), (0, 2));
            taken.insert((2, 2));
            assert_eq!(g.free(&taken, Some((2, 2))), (1, 2));
        }

        #[test]
        fn grid_spans_monitors() {
            let g = Grid::new(100, 90, &[(0, 0, 200, 180), (-250, 0, -10, 90)]);
            assert_eq!(g.cell((-200, 0)), Some((-2, 0)));
            assert_eq!(g.cell((-300, 0)), None);
            assert_eq!(g.cell((200, 0)), None);
            let mut taken = HashSet::new();
            for want in [(0, 0), (0, 1), (1, 0), (1, 1), (-2, 0)] { assert_eq!(g.free(&taken, None), want); taken.insert(want); }
        }
    }
}

unsafe fn delete_word(h: HWND) {
    let (mut a, mut b) = (0u32, 0u32);
    SendMessageW(h, EM_GETSEL, &mut a as *mut u32 as usize, &mut b as *mut u32 as isize);
    if a == b {
        let n = GetWindowTextLengthW(h) as usize;
        let mut buf = vec![0u16; n + 1];
        GetWindowTextW(h, buf.as_mut_ptr(), n as i32 + 1);
        let mut i = a as usize;
        while i > 0 && buf[i - 1] == b' ' as u16 { i -= 1; }
        while i > 0 && buf[i - 1] != b' ' as u16 { i -= 1; }
        SendMessageW(h, EM_SETSEL, i, a as isize);
    }
    SendMessageW(h, EM_REPLACESEL, 1, w("").as_ptr() as isize);
}

unsafe extern "system" fn label_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_CHAR && wp == 0x7F { delete_word(h); desk_alpha::request_render(ST.with_borrow(|st| st.list)); return 0; }
    let r = CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(LABEL_OLD.load(Relaxed)), h, m, wp, lp);
    if matches!(m, WM_CHAR | WM_KEYDOWN | WM_KEYUP | WM_PASTE | WM_CUT) { desk_alpha::request_render(ST.with_borrow(|st| st.list)); }
    r
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let style_changed = m == winrust_common::style::msg();
    let windows_changed = (m == WM_THEMECHANGED || (m == WM_SETTINGCHANGE && wp == 0)) && winrust_common::style::refresh_windows_look();
    if style_changed || windows_changed {
        if style_changed { winrust_common::style::reload(); }
        InvalidateRect(h, ptr::null(), 1);
        return 0;
    }
    match m {
        WM_CREATE => {
            ui::set_dpi(GetDpiForWindow(h));
            let inst = GetModuleHandleW(ptr::null());
            let list = CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | LVS_ICON | WS_CLIPCHILDREN | LVS_EDITLABELS | LVS_SHOWSELALWAYS | LVS_SHAREIMAGELISTS, 0, 0, 0, 0, h, ptr::null_mut(), inst, ptr::null());
            put(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
            let mut fi: SHFILEINFOW = std::mem::zeroed();
            let il = SHGetFileInfoW(w("C:\\").as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON);
            put(list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, il as isize);
            SetWindowTheme(list, w("Explorer").as_ptr(), ptr::null());
            apply_icon_size(list);
            let ex = LVS_EX_TRANSPARENTBKGND | 0x0080_0000;
            put(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex as isize);
            for msg in [LVM_SETBKCOLOR, LVM_SETTEXTBKCOLOR] { put(list, msg, 0, CLR_NONE); }
            put(list, LVM_SETTEXTCOLOR, 0, 0x00FF_FFFF);
            desk_alpha::attach(list); reload_wall();
            CreateWindowExW(0, w("SHELLDLL_DefView").as_ptr(), ptr::null(), WS_CHILD, 0, 0, 0, 0, h, ptr::null_mut(), inst, ptr::null());
            watch_desktop(h as isize); SetTimer(h, 7, 2000, None);
            ST.with_borrow_mut(|st| { st.list = list; });
            let _ = sh::register_drop(list as _, h as isize);
            let _ = sh::register_drop(h as _, h as isize);
            if icons_hidden() { ShowWindow(list, SW_HIDE); }
            load(h, sh::desktop_dirs().into_iter().next().unwrap_or_default());
            0
        }
        WM_DPICHANGED => {
            let (old, dpi) = (ui::sc(96) as isize, (wp & 0xFFFF) as isize);
            if dpi == 0 || dpi == old { return 0; }
            let list = ST.with_borrow(|st| st.list);
            ui::set_dpi(dpi as u32); apply_icon_size(list); place_desk_list(list); InvalidateRect(list, ptr::null(), 1);
            0
        }
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE => {
            if m == WM_DISPLAYCHANGE {
                reload_wall();
                let (vx, vy, vw, vh) = virt();
                SetWindowPos(h, HWND_BOTTOM, vx, vy, vw, vh, SWP_NOACTIVATE);
                desk_alpha::invalidate_wallpaper(ST.with_borrow(|st| st.list));
                InvalidateRect(h, ptr::null(), 1);
            } else if wp == SPI_SETDESKWALLPAPER as usize { follow_wallpaper(h); }
            else if wp == SPI_SETWORKAREA as usize { place_desk_list(ST.with_borrow(|st| st.list)); }
            0
        }
        WM_SIZE => {
            let list = ST.with_borrow(|st| st.list);
            place_desk_list(list); desk::size_workerw((lp & 0xFFFF) as i32, ((lp >> 16) & 0xFFFF) as i32); desk::check_live(h, list);
            0
        }
        WM_ERASEBKGND if desk::erase(wp as _) => 1,
        WM_WINDOWPOSCHANGING => { let wp = &mut *(lp as *mut WINDOWPOS); wp.hwndInsertAfter = HWND_BOTTOM; wp.flags |= SWP_NOACTIVATE; 0 }
        WM_DRAWITEM | WM_MEASUREITEM if menu::message(h, m, lp) => 1,
        WM_INITMENUPOPUP => { let r = sh::menu_msg(m, wp, lp); if menu::themed_shell_active() { menu::init_shell_popup(wp as HMENU); } r.unwrap_or_else(|| DefWindowProcW(h, m, wp, lp)) }
        WM_MENUCHAR if menu::themed_shell_active() => sh::menu_msg(m, wp, lp).filter(|&r| r != 0).or_else(|| menu::menu_char(lp as HMENU, wp as u16)).unwrap_or_else(|| DefWindowProcW(h, m, wp, lp)),
        WM_DRAWITEM | WM_MEASUREITEM => sh::menu_msg(m, wp, lp).unwrap_or_else(|| DefWindowProcW(h, m, wp, lp)),
        WM_NOTIFY => {
            let (nm, list) = (&*(lp as *const NMHDR), ST.with_borrow(|st| st.list));
            match nm.code {
                LVN_ITEMCHANGED | LVN_ODSTATECHANGED => desk_alpha::request_render(list),
                LVN_GETDISPINFOW => {
                    let it = &mut (*(lp as *mut NMLVDISPINFOW)).item;
                    ST.with(|c| {
                        let Ok(mut st) = c.try_borrow_mut() else { return };
                        let State { dir, rows, .. } = &mut *st;
                        let Some(r) = usize::try_from(it.iItem).ok().and_then(|i| rows.get_mut(i)) else { return };
                        if it.mask & LVIF_TEXT != 0 && it.cchTextMax > 0 && it.iSubItem == 0 {
                            let u: Vec<u16> = shown_name(&r.name, true).encode_utf16().take(it.cchTextMax as usize - 1).collect();
                            ptr::copy_nonoverlapping(u.as_ptr(), it.pszText, u.len());
                            *it.pszText.add(u.len()) = 0;
                        }
                        if it.mask & LVIF_IMAGE != 0 {
                            if r.icon < 0 { r.icon = icon_of(&dir.join(&r.name), r.dir); }
                            it.iImage = desktop_icon(r.icon);
                        }
                    });
                }
                LVN_ITEMACTIVATE => {
                    let i = (*(lp as *const NMITEMACTIVATE)).iItem;
                    if let Some((p, is_dir)) = ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.rows.get(i)).map(|r| (st.dir.join(&r.name), r.dir))) { activate(h, p, is_dir); }
                }
                LVN_BEGINDRAG => {
                    let (_, _, paths) = selected();
                    let p = (*(lp as *const NMLISTVIEW)).ptAction;
                    desk::drag_start((p.x, p.y));
                    if paths.is_empty() { desk::drag_icon(h, list); } else {
                        let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
                        let sys = ST.with_borrow_mut(|st| { let dir = st.dir.clone(); let r = st.rows.get_mut(usize::try_from(i).ok()?)?; if r.icon < 0 { r.icon = icon_of(&dir.join(&r.name), r.dir); } Some(r.icon) }).unwrap_or(-1);
                        let px = ui::sc((32 * desktop_scale() as i32 + 50) / 100).max(1);
                        let _ = sh::drag(h, list as _, &paths, (sys >= 0).then(|| desk_icons::make_drag_hbitmap(sys, px, paths.len())));
                        if !desk::drag_end(h, list) { reload(h); }
                    }
                }
                LVN_KEYDOWN => {
                    let vk = (*(lp as *const NMLVKEYDOWN)).wVKey as u32;
                    let (ctrl, shift) = (GetKeyState(VK_CONTROL as i32) < 0, GetKeyState(0x10) < 0);
                    let (list, dir, paths) = selected();
                    match vk {
                        0x2E if !paths.is_empty() => { let _ = sh::fileop(h, if shift { sh::Op::Erase } else { sh::Op::Delete }, &paths, &dir); }
                        0x71 => { let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize); if i >= 0 { put(list, LVM_EDITLABELW, i as usize, 0); } return 0; }
                        0x43 | 0x58 if ctrl && !paths.is_empty() => { let _ = sh::clip_set(h, &paths, vk == 0x58); return 0; }
                        0x41 if ctrl => { let mut it: LVITEMW = std::mem::zeroed(); it.stateMask = LVIS_SELECTED; it.state = LVIS_SELECTED; put(list, LVM_SETITEMSTATE, usize::MAX, &it as *const _ as isize); return 0; }
                        0x56 if ctrl => paste(h, &dir),
                        0x4E if ctrl => { let made = new_entry(&dir, t!("Новая папка", "New folder", ja: "新しいフォルダー", pt: "Nova pasta", zh: "新建文件夹", es: "Nueva carpeta", de: "Neuer Ordner", fr: "Nouveau dossier", tr: "Yeni klasör", tw: "新增資料夾"), true); reload(h); rename_new(made); return 0; }
                        0x74 => {}
                        _ => return 0,
                    }
                    reload(h);
                }
                LVN_BEGINLABELEDITW => {
                    let i = (*(lp as *const NMLVDISPINFOW)).item.iItem;
                    if ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.rows.get(i)).is_some_and(|r| r.hdr || r.name == BIN)) { return 1; }
                    let e = SendMessageW(list, LVM_GETEDITCONTROL, 0, 0) as HWND;
                    if !e.is_null() { LABEL_OLD.store(SetWindowLongPtrW(e, GWLP_WNDPROC, label_proc as *const () as isize), Relaxed); }
                    desk_alpha::request_render(list);
                }
                LVN_ENDLABELEDITW => {
                    let it = &(*(lp as *const NMLVDISPINFOW)).item;
                    if !it.pszText.is_null() {
                        let new = wstr(it.pszText);
                        if !new.is_empty() && !new.contains(['\\', '/', ':']) {
                            if let Some(from) = ST.with_borrow(|st| usize::try_from(it.iItem).ok().and_then(|i| st.rows.get(i)).map(|r| st.dir.join(&r.name))) { let _ = sh::rename(h as _, &from, &new); }
                            PostMessageW(h, WM_APP, 0, 0);
                        }
                    }
                    desk_alpha::request_render(list);
                }
                _ => {}
            }
            0
        }
        WM_SETFOCUS => { SetFocus(ST.with_borrow(|st| st.list)); 0 }
        WM_APP => { reload(h); 0 }
        WM_CONTEXTMENU => { desk::context_menu(h, ST.with_borrow(|st| st.list), lp); 0 }
        WM_DESKCHANGED => { SetTimer(h, 8, 300, None); 0 }
        WM_TIMER if wp == 8 => { if !desk::dragging() && put(ST.with_borrow(|st| st.list), LVM_GETEDITCONTROL, 0, 0) == 0 { KillTimer(h, 8); reload(h); } 0 }
        desk::SPAWN_WORKERW => { desk::spawn_workerw(h); 0 }
        WM_TIMER if wp == 9 => { KillTimer(h, 9); desk::check_live(h, ST.with_borrow(|st| st.list)); 0 }
        WM_TIMER if wp == 7 => {
            follow_wallpaper(h);
            let list = ST.with_borrow(|st| st.list);
            let cur_insets = (desk_top(), desk_bottom());
            let insets_changed = LAST_INSETS.replace(cur_insets) != cur_insets;
            if set_desktop_spacing(list) || insets_changed { reload(h); }
            desk::check_live(h, list); follow_bin(list);
            0
        }
        WM_CLOSE => { power::ask(); 0 }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CliMode { Desktop, Settings(String), RecycleBin, ForwardToFileManager(Vec<String>), UsageExit }

fn is_recycle_bin_arg(arg: &str) -> bool {
    let lower = arg.trim_matches('"').to_ascii_lowercase();
    lower == "--bin" || lower.contains("645ff040-5081-101b-9f08-00aa002f954e") || lower.ends_with("recyclebinfolder")
}

fn parse_cli_mode<I: IntoIterator<Item = S>, S: Into<String>>(args: I) -> CliMode {
    let args: Vec<String> = args.into_iter().map(Into::into).collect();
    match args.as_slice() {
        [] => CliMode::UsageExit,
        [flag] if flag == "--desktop" => CliMode::Desktop,
        [flag, uri, ..] if flag == "--settings" => CliMode::Settings(uri.clone()),
        [flag] if flag == "--settings" => CliMode::Settings(String::new()),
        _ if args.iter().any(|a| is_recycle_bin_arg(a)) => CliMode::RecycleBin,
        _ => CliMode::ForwardToFileManager(args),
    }
}

fn forward_to_file_manager(args: &[String]) -> ! {
    if let [flag, path] = args && (flag.eq_ignore_ascii_case("--select") || flag.eq_ignore_ascii_case("/select,")) {
        winrust_common::reveal(path);
        std::process::exit(0);
    }
    if let [single] = args && let Some(rest) = single.strip_prefix("/select,").or_else(|| single.strip_prefix("/SELECT,")) {
        winrust_common::reveal(rest.trim_matches('"'));
        std::process::exit(0);
    }
    if let Some(fm) = winrust_common::file_manager() {
        if let Err(e) = std::process::Command::new(&fm).args(args).spawn() {
            winrust_common::error_log::log_error("rs-desktop", &format!("failed to launch file manager {}: {e}", fm.display()));
            std::process::exit(2);
        }
        std::process::exit(0);
    }
    winrust_common::error_log::log_error("rs-desktop", "forward_to_file_manager: Arke binary not found");
    std::process::exit(2);
}

fn run_desktop() {
    winrust_common::error_log::log_info("rs-desktop", "startup mode=--desktop");
    sh::init();
    unsafe {
        ui::init_scale(); ui::gdiplus_start(); ui::dark_mode();
        InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES });
        winrust_common::settings::wait_for_explorer(std::time::Duration::from_secs(45));
        let inst = GetModuleHandleW(ptr::null());
        let bg = windows_sys::Win32::Graphics::Gdi::GetSysColorBrush(1) as _;
        let pm = w("Progman");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: pm.as_ptr(), hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), hbrBackground: bg, ..std::mem::zeroed() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(desk::workerw_proc), hInstance: inst, lpszClassName: w("WorkerW").as_ptr(), ..std::mem::zeroed() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), hInstance: inst, lpszClassName: w("SHELLDLL_DefView").as_ptr(), ..std::mem::zeroed() });
        let (vx, vy, vw, vh) = virt();
        let d = CreateWindowExW(WS_EX_TOOLWINDOW, pm.as_ptr(), w("rs-desktop").as_ptr(), WS_POPUP, vx, vy, vw, vh, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
        if d.is_null() {
            winrust_common::error_log::log_error("rs-desktop", "CreateWindowExW failed for Progman desktop host");
            return;
        }
        SetWindowPos(d, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let mut msg = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            if desk::context_key(&msg) { continue; }
            TranslateMessage(&msg); DispatchMessageW(&msg);
        }
    }
}

fn main() {
    match parse_cli_mode(env::args().skip(1)) {
        CliMode::Desktop => run_desktop(),
        CliMode::Settings(uri) => winrust_common::settings::open_and_wait(&uri),
        CliMode::RecycleBin => {
            if !winrust_common::open_recycle_bin() {
                winrust_common::error_log::log_error("rs-desktop", "open_recycle_bin failed");
                std::process::exit(2);
            }
        }
        CliMode::ForwardToFileManager(args) => forward_to_file_manager(&args),
        CliMode::UsageExit => std::process::exit(2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_dispatch_accepts_only_desktop_settings_bin_and_forwards_others() {
        assert_eq!(parse_cli_mode(std::iter::empty::<&str>()), CliMode::UsageExit);
        assert_eq!(parse_cli_mode(["--desktop"]), CliMode::Desktop);
        assert_eq!(parse_cli_mode(["--settings", "ms-settings:display"]), CliMode::Settings("ms-settings:display".into()));
        assert_eq!(parse_cli_mode(["--bin"]), CliMode::RecycleBin);
        assert_eq!(parse_cli_mode([RECYCLE_BIN_CLSID]), CliMode::RecycleBin);
        assert_eq!(parse_cli_mode(["shell:RecycleBinFolder"]), CliMode::RecycleBin);
        assert_eq!(parse_cli_mode([r"C:\Users\inok\Downloads"]), CliMode::ForwardToFileManager(vec![r"C:\Users\inok\Downloads".into()]));
    }

    #[test]
    fn desktop_helpers_format_names_and_console_args() {
        assert_eq!(shown_name(r"C:\Users\Public\Desktop\Steam.lnk", true), "Steam");
        assert_eq!(shown_name(r"C:\Users\Public\Desktop\Doc.URL", true), "Doc");
        assert_eq!(shown_name("notes.txt", true), "notes.txt");
        assert_eq!(cmd_args(r"C:\Users\%TEMP%\dir"), "/V:OFF /k pushd \"C:\\Users\\\"^%\"TEMP\"^%\"\\dir\"");
        assert_eq!(ps_cd(r"C:\O'Connor"), "Set-Location -LiteralPath 'C:\\O''Connor'");
        assert_eq!(desktop_row_spacing(900, 96), 90);
        // Never compress a row below readable icon + 2-line label height (prevents vertical shortcut overlap).
        assert_eq!(desktop_row_spacing_with_min(720, 104, 80), 103);
        assert_eq!(desktop_row_spacing_with_min(594, 104, 80), 99);
        assert_eq!(desktop_row_spacing_with_min(600, 78, 72), 75);
        assert_eq!(desktop_row_spacing_with_min(500, 78, 72), 78);
        // 0x0 MacDock sentinel must reserve top 30 DIP bar instead of returning (0, 0).
        let zero = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        assert_eq!(resolve_work_strips((0, 0), Some(zero), true, 30, 720), (30, 0));
        assert_eq!(resolve_work_strips((40, 80), Some(zero), true, 30, 720), (40, 80));
    }
}
