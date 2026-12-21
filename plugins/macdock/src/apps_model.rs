//! Pure-Rust model for the grouped vertical `Apps` window (`R1`, `DSG4-M10`–`DSG4-M13`).
//!
//! Zero Win32, `tiny-skia`, or filesystem dependencies so all classification, responsive DPI
//! layout, 2D ragged-row navigation, culling, and 3-step `Escape` FSM logic runs under
//! `cargo test --lib` on both Linux and Windows MSVC.

use std::ops::Range;

use crate::visual_tokens::{
    APPS_ESCAPE_STEPS, APPS_LIST_BOTTOM_PAD_DIP, APPS_LIST_TOP_PAD_DIP, APPS_LIST_Y_DIP,
    APPS_RECENT_GAP_DIP, APPS_SECTION_GAP_DIP, APPS_SECTION_HEADER_H_DIP, APPS_WINDOW_HEIGHT_DIP,
    APPS_WINDOW_MAX_HEIGHT_DIP, APPS_WINDOW_MAX_WIDTH_DIP, APPS_WINDOW_SAFE_INSET_DIP,
    APPS_WINDOW_WIDTH_DIP,
};

/// Locked `Escape` step count (`QueryActive -> FocusIdle -> Unfocused -> Closed`).
pub const ESCAPE_STEPS: u8 = APPS_ESCAPE_STEPS;
const _: () = assert!(APPS_ESCAPE_STEPS == 3);

/// Vertical gap in DIP between bottom-anchored panels (`Apps` / `Win + X`) and the Dock's top edge.
/// Vertical gap in DIPs between the bottom edge of the Dock-aligned Apps / Win+X menu and the Dock plate
/// (clears the 13 DIP flyout drop-shadow margin and gives room for Dock hover magnification).
pub const DOCK_ABOVE_GAP_DIP: f32 = 16.0;
/// Minimum width in DIP for the Dock-aligned `Apps` panel when the Dock has very few icons.
pub const APPS_DOCK_MIN_WIDTH_DIP: f32 = 420.0;

// Micro-geometry constants matching `dsg4_sa1-design-tokens.json` v3.0.0 (`component.apps_window.*`).
const MARGIN_DIP: f32 = 13.0; // component.apps_window.margin_dip
const PAD_X_DIP: f32 = 16.0; // component.apps_window.pad_x_dip
const PAD_Y_DIP: f32 = 12.0; // component.apps_window.pad_y_dip
const CELL_W_REF_DIP: f32 = 105.6; // component.apps_window.cell_w_ref_dip
const CELL_H_DIP: f32 = 88.0; // component.apps_window.cell_h_dip
/// Vertical row height in DIP for full-name single-column `Search Results` rows.
pub const SEARCH_ROW_H_DIP: f32 = 44.0;
const SECTION_DIVIDER_OFFSET_DIP: f32 = 6.0; // component.apps_window.section_divider_offset_dip
const RECENT_DIVIDER_OFFSET_DIP: f32 = 7.0; // component.apps_window.recent_divider_offset_dip
const MIN_WORK_W_DIP: f32 = 320.0;
const MIN_WORK_H_DIP: f32 = 160.0;
const MIN_DPI_SCALE: f32 = 0.5;
const CULL_PAD_DIP: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Category {
    WindowsSystem = 0,
    WindowsTools = 1,
    WindowsAccessories = 2,
    Accessibility = 3,
    InternetBrowsers = 4,
    ProductivityFinance = 5,
    Social = 6,
    Creativity = 7,
    Entertainment = 8,
    InformationReading = 9,
    DeveloperTools = 10,
    Games = 11,
    Utilities = 12,
    Other = 13,
    WinRust = 14,
}

impl Category {
    pub const ALL: [Category; 15] = [
        Category::WindowsSystem,
        Category::WindowsTools,
        Category::WindowsAccessories,
        Category::Accessibility,
        Category::InternetBrowsers,
        Category::ProductivityFinance,
        Category::Social,
        Category::Creativity,
        Category::Entertainment,
        Category::InformationReading,
        Category::DeveloperTools,
        Category::Games,
        Category::Utilities,
        Category::Other,
        Category::WinRust,
    ];

    pub const fn i18n_key(self) -> &'static str {
        match self {
            Category::WindowsSystem => "Windows System",
            Category::WindowsTools => "Windows Tools",
            Category::WindowsAccessories => "Windows Accessories",
            Category::Accessibility => "Accessibility",
            Category::InternetBrowsers => "Internet & Browsers",
            Category::ProductivityFinance => "Productivity & Finance",
            Category::Social => "Social",
            Category::Creativity => "Creativity",
            Category::Entertainment => "Entertainment",
            Category::InformationReading => "Information & Reading",
            Category::DeveloperTools => "Developer Tools",
            Category::Games => "Games",
            Category::Utilities => "Utilities",
            Category::Other => "Other",
            Category::WinRust => "WinRust",
        }
    }

    /// Built-in Windows groups hidden from the grouped `Apps` browse view.
    pub const fn is_hidden_in_apps_menu(self) -> bool {
        matches!(
            self,
            Category::WindowsSystem
                | Category::WindowsTools
                | Category::WindowsAccessories
                | Category::Accessibility
        )
    }

    pub const fn as_usize(self) -> usize {
        self as usize
    }
}

/// Exact localized/English titles of built-in Windows apps when Tier 1 (AppID/exe) and Tier 2 (Start Menu folder)
/// are absent, preventing third-party apps like `NVIDIA Control Panel`, `Notepad3`, or `Clockify` from being hidden.
fn is_exact_windows_builtin_title(name_lc: &str) -> bool {
    matches!(
        name_lc,
        "settings"
            | "pengaturan"
            | "设置"
            | "control panel"
            | "panel kontrol"
            | "控制面板"
            | "task manager"
            | "pengelola tugas"
            | "任务管理器"
            | "file explorer"
            | "penjelajah file"
            | "文件资源管理器"
            | "windows security"
            | "keamanan windows"
            | "安全中心"
            | "microsoft store"
            | "微软商店"
            | "remote desktop"
            | "remote desktop connection"
            | "远程桌面连接"
            | "quick assist"
            | "bantuan cepat"
            | "windows backup"
            | "feedback hub"
            | "get help"
            | "get started"
            | "windows tips"
            | "windows tools"
            | "administrative tools"
            | "windows administrative tools"
            | "registry editor"
            | "regedit"
            | "editor registri"
            | "注册表编辑器"
            | "device manager"
            | "pengelola perangkat"
            | "设备管理器"
            | "disk management"
            | "磁盘管理"
            | "disk cleanup"
            | "pembersihan disk"
            | "event viewer"
            | "penampil peristiwa"
            | "事件查看器"
            | "services"
            | "resource monitor"
            | "performance monitor"
            | "computer management"
            | "system information"
            | "系统信息"
            | "system configuration"
            | "task scheduler"
            | "penjadwal tugas"
            | "任务计划程序"
            | "defragment and optimize drives"
            | "odbc data sources (64-bit)"
            | "odbc data sources (32-bit)"
            | "hyper-v manager"
            | "hyper-v quick create"
            | "windows sandbox"
            | "recovery drive"
            | "local security policy"
            | "notepad"
            | "记事本"
            | "calculator"
            | "kalkulator"
            | "计算器"
            | "snipping tool"
            | "alat pemotong"
            | "截图工具"
            | "sticky notes"
            | "便笺"
            | "character map"
            | "peta karakter"
            | "字符映射表"
            | "wordpad"
            | "steps recorder"
            | "sound recorder"
            | "voice recorder"
            | "perekam suara"
            | "录音机"
            | "windows fax and scan"
            | "fax and scan"
            | "xps viewer"
            | "clock"
            | "alarms & clock"
            | "jam"
            | "时钟"
            | "magnifier"
            | "kaca pembesar"
            | "放大镜"
            | "narrator"
            | "narator"
            | "讲述人"
            | "on-screen keyboard"
            | "keyboard di layar"
            | "屏幕键盘"
            | "windows speech recognition"
            | "speech recognition"
            | "voice access"
            | "akses suara"
            | "语音访问"
            | "live captions"
    )
}

/// Returns `true` when `meta` (classified as `cat`) should be hidden from the grouped `Apps` browse view:
/// - `MacDock Settings` (already accessible via Control Center, `Win + X`, and the `•••` header button).
/// - `Task Manager` (both WinRust `rtaskmgr-win32.exe` / `Task manager` and native `taskmgr.exe`, accessible via `Win + X`).
/// - Built-in `Windows System`, `Windows Tools`, `Windows Accessories`, and `Accessibility` apps
///   (while preserving third-party apps like `NVIDIA Control Panel`, `Notepad3`, or `Clockify`).
/// - Built-in Windows `Entertainment` apps (`Media Player`, `Windows Media Player Legacy`, `Movies & TV`, `Groove Music`),
///   while keeping third-party media apps (`Spotify`, `VLC`, `Netflix`, etc.) visible.
/// - Built-in Windows / `Win + X` `Developer Tools` (`Windows Terminal`, `PowerShell`, `Command Prompt`, `Dev Home`),
///   since Terminal & Admin Terminal are already directly accessible via `Win + X`.
pub fn is_hidden_app_in_menu(meta: &AppMeta, cat: Category) -> bool {
    let spec_lc = meta.spec.trim().replace('/', "\\").to_lowercase();
    let id = spec_lc.strip_prefix("shell:appsfolder\\").unwrap_or(&spec_lc);
    let name_lc = meta.name.trim().to_lowercase();
    let display_lc = meta.display_name.trim().to_lowercase();
    let folder_lc = meta
        .start_menu_folder
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_lowercase();

    if spec_lc == "macdock:settings"
        || matches!(
            name_lc.as_str(),
            "macdock settings" | "pengaturan macdock" | "macdock 设置"
        )
        || matches!(
            display_lc.as_str(),
            "macdock settings" | "pengaturan macdock" | "macdock 设置"
        )
        || any_suffix(
            id,
            &["\\rtaskmgr-win32.exe", "\\taskmgr.exe", "\\task manager.exe"],
        )
        || matches!(
            name_lc.as_str(),
            "task manager"
                | "winrust task manager"
                | "rtaskmgr"
                | "rtaskmgr-win32"
                | "pengelola tugas"
                | "任务管理器"
        )
        || matches!(
            display_lc.as_str(),
            "task manager"
                | "winrust task manager"
                | "rtaskmgr"
                | "rtaskmgr-win32"
                | "pengelola tugas"
                | "任务管理器"
        )
    {
        return true;
    }

    if cat.is_hidden_in_apps_menu() {
        let (_, tier) = classify_with_tier(&meta.name, &meta.spec, meta.start_menu_folder.as_deref());
        if tier <= 2
            || id.contains("\\windows\\")
            || id.contains("\\windows nt\\")
            || any_prefix(id, &["microsoft.windows", "windows."])
        {
            return true;
        }
        return is_exact_windows_builtin_title(&name_lc);
    }

    match cat {
        Category::Entertainment => {
            if any_prefix(
                id,
                &[
                    "microsoft.zunemusic_",
                    "microsoft.zunevideo_",
                    "microsoft.windows.mediaplayer",
                ],
            ) || any_suffix(id, &["\\wmplayer.exe"])
                || id.contains("\\windows media player\\")
            {
                return true;
            }
            if folder_lc.starts_with("windows ") {
                return true;
            }
            matches!(
                name_lc.as_str(),
                "media player"
                    | "windows media player"
                    | "windows media player legacy"
                    | "movies & tv"
                    | "movies and tv"
                    | "films & tv"
                    | "groove music"
                    | "pemutar media"
                    | "媒体播放器"
                    | "电影和电视"
            )
        }
        Category::DeveloperTools => {
            if any_prefix(
                id,
                &[
                    "microsoft.windowsterminal_",
                    "microsoft.powershell_",
                    "microsoft.windows.devhome_",
                ],
            ) || any_suffix(
                id,
                &[
                    "\\cmd.exe",
                    "\\powershell.exe",
                    "\\powershell_ise.exe",
                    "\\pwsh.exe",
                    "\\wt.exe",
                ],
            ) || id.contains("\\windowspowershell\\")
            {
                return true;
            }
            if matches!(
                folder_lc.as_str(),
                "windows powershell" | "powershell" | "windows system" | "system tools"
            ) {
                return true;
            }
            matches!(
                name_lc.as_str(),
                "terminal"
                    | "windows terminal"
                    | "command prompt"
                    | "cmd"
                    | "powershell"
                    | "windows powershell"
                    | "windows powershell (x86)"
                    | "windows powershell ise"
                    | "windows powershell ise (x86)"
                    | "dev home"
                    | "命令提示符"
                    | "终端"
            )
        }
        _ => false,
    }
}

pub const LETTER_GROUP_COUNT: usize = 27;

pub const LETTER_HEADERS: [&str; LETTER_GROUP_COUNT] = [
    "#", "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M",
    "N", "O", "P", "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
];

fn fold_latin_initial(ch: char) -> Option<usize> {
    if ch.is_ascii_alphabetic() {
        return Some((ch.to_ascii_uppercase() as u8 - b'A') as usize);
    }
    let mapped = match ch {
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'Ā' | 'Ă' | 'Ą'
        | 'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => b'A',
        'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' | 'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => b'C',
        'Ď' | 'Đ' | 'ď' | 'đ' => b'D',
        'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě'
        | 'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => b'E',
        'Ĝ' | 'Ğ' | 'Ġ' | 'Ģ' | 'ĝ' | 'ğ' | 'ġ' | 'ģ' => b'G',
        'Ĥ' | 'Ħ' | 'ĥ' | 'ħ' => b'H',
        'Ì' | 'Í' | 'Î' | 'Ï' | 'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ'
        | 'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => b'I',
        'Ĵ' | 'ĵ' => b'J',
        'Ķ' | 'ķ' => b'K',
        'Ĺ' | 'Ļ' | 'Ľ' | 'Ŀ' | 'Ł' | 'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => b'L',
        'Ñ' | 'Ń' | 'Ņ' | 'Ň' | 'ñ' | 'ń' | 'ņ' | 'ň' => b'N',
        'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'Ō' | 'Ŏ' | 'Ő'
        | 'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => b'O',
        'Ŕ' | 'Ŗ' | 'Ř' | 'ŕ' | 'ŗ' | 'ř' => b'R',
        'Ś' | 'Ŝ' | 'Ş' | 'Š' | 'ś' | 'ŝ' | 'ş' | 'š' | 'ß' => b'S',
        'Ţ' | 'Ť' | 'Ŧ' | 'ţ' | 'ť' | 'ŧ' => b'T',
        'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų'
        | 'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => b'U',
        'Ŵ' | 'ŵ' => b'W',
        'Ý' | 'Ÿ' | 'Ŷ' | 'ý' | 'ÿ' | 'ŷ' => b'Y',
        'Ź' | 'Ż' | 'Ž' | 'ź' | 'ż' | 'ž' => b'Z',
        _ => return None,
    };
    Some((mapped - b'A') as usize)
}

/// Maps an app display name to its alphabetical group `(bucket_index, letter_char, header_str)`.
/// `0` -> `('#', "#")` for leading digits/symbols/non-Latin scripts; `1..=26` -> `('A'..='Z', "A"..="Z")`.
pub fn letter_group(display_name: &str) -> (usize, char, &'static str) {
    let first = display_name
        .trim_start_matches(|c: char| c.is_whitespace())
        .chars()
        .next();
    if let Some(idx) = first.and_then(fold_latin_initial) {
        let bucket = idx + 1;
        let ch = (b'A' + idx as u8) as char;
        (bucket, ch, LETTER_HEADERS[bucket])
    } else {
        (0, '#', LETTER_HEADERS[0])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionKind {
    Recent,
    Letter(char),
    SearchResults,
}

impl SectionKind {
    /// Returns `true` when this section renders as a 1-column vertical full-name list.
    pub const fn is_list(self) -> bool {
        matches!(self, Self::SearchResults)
    }

    pub const fn cols_for(self, grid_cols: usize) -> usize {
        if self.is_list() {
            1
        } else {
            grid_cols
        }
    }

    pub const fn row_h(self) -> f32 {
        if self.is_list() {
            SEARCH_ROW_H_DIP
        } else {
            CELL_H_DIP
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppMeta {
    pub name: String,
    pub display_name: String,
    pub spec: String,
    pub start_menu_folder: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowMetrics {
    pub panel_w: f32,
    pub panel_h: f32,
    pub content_w: f32,
    pub content_h: f32,
    pub view_h: f32,
    pub cols: usize,
    pub cell_w: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub kind: SectionKind,
    pub header_key: &'static str,
    pub items: Vec<usize>,
    pub first_cell: usize,
    pub header_y: f32,
    pub grid_y: f32,
    pub bottom_y: f32,
    pub divider_y: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupedLayout {
    pub sections: Vec<Section>,
    pub total_cells: usize,
    pub list_h: f32,
    pub max_scroll: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavDir {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscapeOutcome {
    ClearQuery,
    ClearFocus,
    Close,
}

pub fn compute_window_metrics(work_w_dip: f32, work_h_dip: f32) -> WindowMetrics {
    let work_w = if work_w_dip.is_finite() { work_w_dip } else { 0.0 }.max(MIN_WORK_W_DIP);
    let work_h = if work_h_dip.is_finite() { work_h_dip } else { 0.0 }.max(MIN_WORK_H_DIP);
    let cap_w = (work_w - 2.0 * APPS_WINDOW_SAFE_INSET_DIP).max(MIN_WORK_W_DIP);
    let cap_h = if work_h < MIN_WORK_H_DIP + 2.0 * APPS_WINDOW_SAFE_INSET_DIP {
        (work_h - 2.0 * (MARGIN_DIP + 4.0)).max(MIN_WORK_H_DIP)
    } else {
        (work_h - 2.0 * APPS_WINDOW_SAFE_INSET_DIP).max(MIN_WORK_H_DIP)
    };
    let panel_w = (work_w * 0.50)
        .clamp(APPS_WINDOW_WIDTH_DIP, APPS_WINDOW_MAX_WIDTH_DIP)
        .min(cap_w);
    let panel_h = (work_h * 0.58)
        .clamp(APPS_WINDOW_HEIGHT_DIP, APPS_WINDOW_MAX_HEIGHT_DIP)
        .min(cap_h);
    let content_w = (panel_w - 2.0 * PAD_X_DIP).max(1.0);
    let content_h = (panel_h - 2.0 * PAD_Y_DIP).max(1.0);
    let view_h = (content_h - APPS_LIST_Y_DIP).max(1.0);
    let cols = ((content_w / CELL_W_REF_DIP).round() as usize).max(1);
    let cell_w = content_w / cols as f32;
    WindowMetrics {
        panel_w,
        panel_h,
        content_w,
        content_h,
        view_h,
        cols,
        cell_w,
    }
}

pub fn compute_window_metrics_px(work_w_px: i32, work_h_px: i32, dpi_scale: f64) -> WindowMetrics {
    let dpi = if dpi_scale.is_finite() {
        (dpi_scale as f32).max(MIN_DPI_SCALE)
    } else {
        MIN_DPI_SCALE
    };
    compute_window_metrics(work_w_px as f32 / dpi, work_h_px as f32 / dpi)
}

pub fn default_window_metrics() -> WindowMetrics {
    compute_window_metrics(
        APPS_WINDOW_WIDTH_DIP + 2.0 * APPS_WINDOW_SAFE_INSET_DIP,
        APPS_WINDOW_HEIGHT_DIP + 2.0 * APPS_WINDOW_SAFE_INSET_DIP,
    )
}

/// Computes `WindowMetrics` aligned 1:1 horizontally with the resting Dock width (`dock_w_dip`),
/// floating `DOCK_ABOVE_GAP_DIP` (`16.0 DIP`) above the Dock and clamped within `avail_above_dock_dip`.
pub fn compute_dock_aligned_metrics(
    dock_w_dip: f32,
    work_w_dip: f32,
    avail_above_dock_dip: f32,
) -> WindowMetrics {
    let work_w = if work_w_dip.is_finite() { work_w_dip } else { 0.0 }.max(MIN_WORK_W_DIP);
    let cap_w = (work_w - 2.0 * APPS_WINDOW_SAFE_INSET_DIP).max(MIN_WORK_W_DIP);
    let raw_dock_w = if dock_w_dip.is_finite() && dock_w_dip > 0.0 {
        dock_w_dip
    } else {
        APPS_WINDOW_WIDTH_DIP
    };
    let panel_w = raw_dock_w
        .max(APPS_DOCK_MIN_WIDTH_DIP.min(cap_w))
        .min(cap_w);
    let avail_h = if avail_above_dock_dip.is_finite() {
        avail_above_dock_dip
    } else {
        APPS_WINDOW_HEIGHT_DIP + 8.0
    };
    let max_fit_h = (avail_h - 8.0).max(MIN_WORK_H_DIP);
    let panel_h = (avail_h * 0.68)
        .clamp(APPS_WINDOW_HEIGHT_DIP, APPS_WINDOW_MAX_HEIGHT_DIP)
        .min(max_fit_h);
    let content_w = (panel_w - 2.0 * PAD_X_DIP).max(1.0);
    let content_h = (panel_h - 2.0 * PAD_Y_DIP).max(1.0);
    let view_h = (content_h - APPS_LIST_Y_DIP).max(1.0);
    let cols = ((content_w / CELL_W_REF_DIP).round() as usize).max(1);
    let cell_w = content_w / cols as f32;
    WindowMetrics {
        panel_w,
        panel_h,
        content_w,
        content_h,
        view_h,
        cols,
        cell_w,
    }
}

pub fn classify(meta: &AppMeta) -> Category {
    classify_with_folder_hint(&meta.name, &meta.spec, meta.start_menu_folder.as_deref())
}

pub fn classify_with_folder_hint(name: &str, spec: &str, folder: Option<&str>) -> Category {
    classify_with_tier(name, spec, folder).0
}

fn classify_with_tier(name: &str, spec: &str, folder: Option<&str>) -> (Category, u8) {
    if let Some(cat) = classify_tier1(spec) {
        return (cat, 1);
    }
    if let Some(cat) = folder.and_then(classify_tier2) {
        return (cat, 2);
    }
    if let Some(cat) = classify_tier3(name, folder) {
        return (cat, 3);
    }
    (Category::Other, 4)
}

fn any_prefix(id: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| id.starts_with(p))
}

fn any_suffix(id: &str, suffixes: &[&str]) -> bool {
    suffixes.iter().any(|s| id.ends_with(s))
}

const TIER1_RULES: &[(Category, &[&str], &[&str], &[&str])] = &[
    (
        Category::WindowsSystem,
        &[
            "windows.immersivecontrolpanel_", "microsoft.windows.sechealthui_", "microsoft.windowsstore_",
            "microsoft.gethelp_", "microsoft.getstarted_", "microsoft.windowsfeedbackhub_",
            "microsoft.windows.explorer", "microsoft.windows.controlpanel", "microsoft.windows.shell.rundialog",
            "microsoft.windows.remotedesktop", "microsoft.windows.computer", "microsoftcorporationii.quickassist_",
            "microsoftwindows.client.webexperience_",
        ],
        &["\\taskmgr.exe", "\\explorer.exe", "\\control.exe", "\\mstsc.exe"],
        &[],
    ),
    (
        Category::WindowsTools,
        &["microsoft.windows.administrativetools"],
        &[
            "\\regedit.exe", "\\cleanmgr.exe", "\\dfrgui.exe", "\\msinfo32.exe", "\\msconfig.exe",
            "\\perfmon.exe", "\\resmon.exe", "\\mdsched.exe", "\\recdisc.exe", "\\recoverydrive.exe",
            "\\odbcad32.exe", "\\virtmgmt.msc", "\\taskschd.msc",
        ],
        &[],
    ),
    (
        Category::WindowsAccessories,
        &[
            "microsoft.windowscalculator_", "microsoft.windowsnotepad_", "microsoft.screensketch_",
            "microsoft.windowsalarms_", "microsoft.windowssoundrecorder_", "microsoft.microsoftstickynotes_",
            "microsoft.microsoftjournal_",
        ],
        &[
            "\\notepad.exe", "\\calc.exe", "\\charmap.exe", "\\wordpad.exe", "\\psr.exe",
            "\\wfs.exe", "\\xpsrchvw.exe", "\\mip.exe", "\\snippingtool.exe",
        ],
        &[],
    ),
    (
        Category::Accessibility,
        &["microsoftwindows.client.cbs_"],
        &["\\magnify.exe", "\\narrator.exe", "\\osk.exe", "\\speechuxwiz.exe", "\\voiceaccess.exe", "\\livecaptions.exe"],
        &[],
    ),
    (
        Category::InternetBrowsers,
        &[
            "microsoft.microsoftedge", "microsoft.edge", "308046b0af4a39cb", "thebrowsercompany.arc_",
            "google.chrome", "brave.", "opera.", "vivaldi.",
        ],
        &[],
        &["chrome", "brave", "opera", "vivaldi"],
    ),
    (
        Category::Creativity,
        &[
            "microsoft.paint_", "microsoft.mspaint_", "microsoft.windows.photos_", "microsoft.windowscamera_",
            "clipchamp.clipchamp_", "microsoft.microsoft3dviewer_",
        ],
        &["\\mspaint.exe"],
        &[],
    ),
    (
        Category::Entertainment,
        &["microsoft.zunemusic_", "microsoft.zunevideo_", "microsoft.windows.mediaplayer", "spotifyab.spotifymusic_"],
        &["\\wmplayer.exe"],
        &[],
    ),
    (
        Category::InformationReading,
        &["microsoft.bingweather_", "microsoft.bingnews_", "microsoft.bingfinance_", "microsoft.windowsmaps_"],
        &[],
        &[],
    ),
    (
        Category::Social,
        &["microsoft.yourphone_", "msteams_", "microsoft.people_", "5319275a.whatsappdesktop_"],
        &[],
        &[],
    ),
    (
        Category::DeveloperTools,
        &["microsoft.windowsterminal_", "microsoft.powershell_", "canonicalgroup"],
        &["\\cmd.exe", "\\powershell.exe", "\\powershell_ise.exe", "\\pwsh.exe", "\\wt.exe"],
        &[],
    ),
    (
        Category::Games,
        &[
            "microsoft.gamingapp_", "microsoft.xboxgamingoverlay_", "microsoft.xbox.tcui_",
            "microsoft.microsoftsolitairecollection_", "microsoft.minecraftuwp_",
        ],
        &[],
        &[],
    ),
    (
        Category::ProductivityFinance,
        &[
            "microsoft.outlookforwindows_", "microsoft.todos_", "microsoft.office.",
            "microsoft.microsoftofficehub_", "microsoft.copilot_", "microsoft.windowscommunicationsapps_",
            "microsoft.skydrive.",
        ],
        &[],
        &[],
    ),
];

/// Returns `true` when an `AppsFolder` parsing ID or `.lnk` target path belongs to the WinRust suite
/// (including `MacDock`, `Arke`, `wintools`, `rtaskmgr-win32`, `photoview`, `rust-settings`, `winrust-disk`, `rs-desktop`, `rs-search`).
pub fn is_winrust_target_path(spec_or_path: &str) -> bool {
    let norm = spec_or_path.trim().replace('/', "\\").to_lowercase();
    if norm == "macdock:settings" {
        return true;
    }
    let id = norm.strip_prefix("shell:appsfolder\\").unwrap_or(&norm);
    if any_prefix(id, &["koimsurai.arke", "winrust.", "macdock."]) {
        return true;
    }
    const PATH_SEGMENTS: &[&str] = &[
        "\\winrust-arke\\",
        "\\winrust-disk\\",
        "\\winrust-files\\",
        "\\wintools\\wintools.exe",
        "\\rust-settings\\rust-settings.exe",
        "\\rtaskmgr\\rtaskmgr-win32.exe",
        "\\rtaskmgr\\rs-du.exe",
        "\\photoview\\photoview.exe",
        "\\rs-search\\",
        "\\rs-desktop\\rs-desktop.exe",
    ];
    if PATH_SEGMENTS.iter().any(|seg| id.contains(seg)) {
        return true;
    }
    any_suffix(
        id,
        &[
            "\\arke.exe",
            "\\wintools.exe",
            "\\rust-settings.exe",
            "\\rtaskmgr-win32.exe",
            "\\rs-du.exe",
            "\\photoview.exe",
            "\\rs-launcher.exe",
            "\\rs-desktop.exe",
            "\\rs-files.exe",
            "\\winrust.exe",
            "\\plugin-launcher.exe",
        ],
    )
}

fn classify_tier1(spec: &str) -> Option<Category> {
    if is_winrust_target_path(spec) {
        return Some(Category::WinRust);
    }
    let norm = spec.trim().to_lowercase();
    let id = norm.strip_prefix("shell:appsfolder\\").unwrap_or(&norm);
    if id.ends_with(".cpl") || id.ends_with(".msc") {
        return Some(Category::WindowsTools);
    }
    TIER1_RULES
        .iter()
        .find(|(_, pre, suf, exact)| any_prefix(id, pre) || any_suffix(id, suf) || exact.contains(&id))
        .map(|(cat, ..)| *cat)
}

fn folder_matches(folder: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|p| match p.strip_suffix('*') {
        Some(prefix) => folder.starts_with(prefix),
        None => folder == *p,
    })
}

const TIER2_RULES: &[(Category, &[&str])] = &[
    (Category::WinRust, &["winrust", "winrust*", "macdock", "macdock*", "arke"]),
    (Category::WindowsSystem, &["windows system", "system tools", "sistem windows", "windows 系统"]),
    (
        Category::WindowsTools,
        &[
            "windows tools", "administrative tools", "windows administrative tools", "alat windows",
            "alat administratif", "windows 工具", "windows 管理工具",
        ],
    ),
    (Category::WindowsAccessories, &["windows accessories", "accessories", "aksesori windows", "windows 附件"]),
    (
        Category::Accessibility,
        &[
            "accessibility", "windows ease of access", "ease of access", "aksesibilitas",
            "kemudahan akses", "windows 轻松使用", "辅助功能",
        ],
    ),
    (
        Category::DeveloperTools,
        &[
            "windows powershell", "powershell", "git", "python*", "jetbrains", "visual studio*",
            "node.js", "docker", "msys2*", "android studio", "anaconda*", "mingw*",
        ],
    ),
    (Category::ProductivityFinance, &["microsoft office*", "libreoffice*", "wps office*", "onlyoffice*"]),
    (
        Category::Creativity,
        &[
            "adobe*", "autodesk*", "blender foundation", "obs studio", "blackmagic design",
            "gimp*", "affinity*", "image-line",
        ],
    ),
    (
        Category::Games,
        &["steam", "epic games", "riot games", "battle.net", "ea", "ea games", "ubisoft*", "gog.com", "xbox"],
    ),
    (
        Category::Utilities,
        &[
            "7-zip", "winrar", "nvidia corporation", "amd*", "intel*", "powertoys*",
            "logitech*", "razer*", "corsair*",
        ],
    ),
    (
        Category::Social,
        &["discord inc", "telegram desktop", "zoom", "slack technologies", "whatsapp", "wechat"],
    ),
    (Category::Entertainment, &["videolan", "spotify", "kodi", "plex", "daum", "itunes"]),
    (Category::InternetBrowsers, &["google", "mozilla firefox", "bravesoftware", "opera*", "vivaldi"]),
];

fn classify_tier2(folder: &str) -> Option<Category> {
    let norm = folder.trim().to_lowercase();
    if norm.is_empty() {
        return None;
    }
    TIER2_RULES
        .iter()
        .find(|(_, patterns)| folder_matches(&norm, patterns))
        .map(|(cat, _)| *cat)
}

// Evaluated most-specific first per taxonomy precedence (A-04 safe for CJK & short ASCII).
const TIER3_RULES: &[(Category, &[&str])] = &[
    (
        Category::WinRust,
        &["winrust", "macdock", "arke", "rtaskmgr", "photoview"],
    ),
    (
        Category::DeveloperTools,
        &[
            "code", "visual studio", "git", "terminal", "powershell", "command prompt", "cmd",
            "python", "node", "docker", "intellij", "pycharm", "webstorm", "rider", "clion",
            "cursor", "postman", "wsl", "ubuntu", "sublime", "notepad++", "jetbrains", "unity",
            "unreal", "godot", "rust", "ollama", "lm studio", "android studio", "xampp",
            "mysql", "postgres", "sql", "dbeaver", "putty", "winscp", "filezilla", "wireshark",
            "ghidra", "ida", "x64dbg", "debug", "sdk", "developer", "java", "neovim", "vim",
            "emacs", "insomnia", "anaconda", "jupyter", "kiro", "windsurf", "zed", "命令提示符",
            "终端",
        ],
    ),
    (
        Category::Games,
        &[
            "steam", "epic games", "game", "xbox", "minecraft", "riot", "valorant",
            "league of legends", "battle.net", "ubisoft", "ea app", "origin", "gog",
            "playnite", "roblox", "solitaire", "genshin", "honkai", "rockstar", "nexus mods",
            "retroarch", "emulator", "dolphin", "pcsx", "游戏",
        ],
    ),
    (
        Category::InternetBrowsers,
        &[
            "chrome", "edge", "firefox", "brave", "opera", "vivaldi", "arc", "zen browser",
            "tor browser", "browser", "peramban", "浏览器",
        ],
    ),
    (
        Category::Accessibility,
        &[
            "magnifier", "narrator", "on-screen keyboard", "speech recognition",
            "voice access", "live captions", "kaca pembesar", "narator", "keyboard di layar",
            "akses suara", "放大镜", "讲述人", "屏幕键盘", "语音访问",
        ],
    ),
    (
        Category::WindowsTools,
        &[
            "windows tools", "administrative tools", "registry editor", "regedit",
            "device manager", "disk management", "disk cleanup", "event viewer", "services",
            "resource monitor", "performance monitor", "computer management",
            "system information", "system configuration", "task scheduler", "defrag", "odbc",
            "hyper-v", "windows sandbox", "recovery drive", "local security policy",
            "editor registri", "pengelola perangkat", "pembersihan disk", "penampil peristiwa",
            "penjadwal tugas", "注册表编辑器", "设备管理器", "磁盘管理", "事件查看器",
            "任务计划程序", "系统信息",
        ],
    ),
    (
        Category::Entertainment,
        &[
            "spotify", "netflix", "vlc", "media player", "music", "movies", "tv", "youtube",
            "prime video", "disney", "twitch", "potplayer", "mpv", "itunes", "apple music",
            "deezer", "tidal", "plex", "kodi", "jellyfin", "stremio", "podcast", "radio",
            "pemutar media", "媒体播放器", "电影和电视",
        ],
    ),
    (
        Category::WindowsAccessories,
        &[
            "notepad", "calculator", "snipping tool", "sticky notes", "character map",
            "wordpad", "steps recorder", "sound recorder", "voice recorder", "fax and scan",
            "xps viewer", "clock", "alarm", "kalkulator", "alat pemotong", "peta karakter",
            "perekam suara", "jam", "记事本", "计算器", "截图工具", "便笺", "字符映射表",
            "录音机", "时钟",
        ],
    ),
    (
        Category::WindowsSystem,
        &[
            "settings", "control panel", "task manager", "file explorer", "windows security",
            "microsoft store", "remote desktop", "quick assist", "windows backup",
            "feedback hub", "get help", "get started", "windows tips", "pengaturan",
            "panel kontrol", "pengelola tugas", "penjelajah file", "keamanan windows",
            "bantuan cepat", "设置", "控制面板", "任务管理器", "文件资源管理器", "安全中心",
            "微软商店", "远程桌面连接",
        ],
    ),
    (
        Category::Social,
        &[
            "discord", "whatsapp", "telegram", "teams", "zoom", "slack", "skype", "messenger",
            "line", "signal", "instagram", "facebook", "threads", "phone link", "wechat",
            "viber", "people", "meet", "webex", "tautan telepon", "微信", "手机连接",
        ],
    ),
    (
        Category::Creativity,
        &[
            "photoshop", "illustrator", "premiere", "after effects", "lightroom", "blender",
            "figma", "canva", "davinci", "resolve", "gimp", "krita", "inkscape", "paint",
            "photos", "clipchamp", "obs", "audacity", "capcut", "affinity", "camera",
            "fl studio", "ableton", "audition", "media encoder", "handbrake", "studio", "3d",
            "draw", "sketch", "cinema", "reaper", "kamera", "foto", "画图", "照片", "相机",
        ],
    ),
    (
        Category::InformationReading,
        &[
            "news", "weather", "maps", "books", "kindle", "reader", "wikipedia", "stocks",
            "dictionary", "translate", "learn", "duolingo", "berita", "cuaca", "peta", "新闻",
            "天气", "地图",
        ],
    ),
    (
        Category::ProductivityFinance,
        &[
            "word", "excel", "powerpoint", "outlook", "onenote", "office", "notion",
            "obsidian", "calendar", "mail", "to do", "todo", "acrobat", "pdf", "claude",
            "chatgpt", "copilot", "gemini", "onedrive", "dropbox", "drive", "bank", "finance",
            "money", "wallet", "teamviewer", "anydesk", "access", "publisher", "project",
            "visio", "libreoffice", "wps", "evernote", "trello", "todoist", "1password",
            "bitwarden", "keepass", "kalender", "日历", "邮件",
        ],
    ),
    (
        Category::Utilities,
        &[
            "explorer", "7-zip", "winrar", "everything", "powertoys",
            "defender", "recovery", "nvidia", "amd", "intel", "msi", "asus", "armoury",
            "predator", "acer", "logitech", "razer", "corsair", "driver", "update", "backup",
            "vpn", "tailscale", "wireguard", "cpu-z", "hwinfo", "afterburner", "rufus",
            "print", "scan", "bluetooth", "winget", "installer", "security",
        ],
    ),
];

fn classify_tier3(name: &str, folder: Option<&str>) -> Option<Category> {
    let hay = match folder.map(str::trim).filter(|s| !s.is_empty()) {
        Some(f) => format!("{} {f}", name.trim()).to_lowercase(),
        None => name.trim().to_lowercase(),
    };
    let words: Vec<&str> = hay
        .split(|c: char| !c.is_alphanumeric() && c != '+' && c != '-' && c != '.')
        .filter(|w| !w.is_empty())
        .collect();
    let has = |k: &str| {
        if k.is_ascii() && k.len() <= 4 && !k.contains(' ') {
            words.contains(&k)
        } else {
            hay.contains(k)
        }
    };
    TIER3_RULES
        .iter()
        .find(|(_, keys)| keys.iter().any(|k| has(k)))
        .map(|(cat, _)| *cat)
}

pub fn extract_start_menu_folder(rel_or_abs_path: &str) -> Option<String> {
    let normalized = rel_or_abs_path.trim().replace('/', "\\");
    if normalized.is_empty() {
        return None;
    }
    // ASCII lowercasing preserves UTF-8 byte offsets for non-ASCII folder names.
    let lower = normalized.to_ascii_lowercase();
    const MARKER: &str = "\\start menu\\programs\\";
    const LEAD_MARKER: &str = "start menu\\programs\\";
    let tail = if let Some(pos) = lower.rfind(MARKER) {
        &normalized[pos + MARKER.len()..]
    } else if lower.starts_with(LEAD_MARKER) {
        &normalized[LEAD_MARKER.len()..]
    } else if normalized.starts_with('\\') || normalized.as_bytes().get(1) == Some(&b':') {
        return None;
    } else {
        normalized.as_str()
    };
    let mut parts = tail.split('\\').filter(|s| !s.is_empty());
    let first = parts.next()?.trim();
    // Require at least a nested child entry so loose `.lnk` files at root return `None`.
    let _child = parts.next()?;
    if first.is_empty() || first == "." || first == ".." {
        return None;
    }
    if matches!(
        first.to_ascii_lowercase().as_str(),
        "startup" | "start-up" | "maintenance"
    ) {
        return None;
    }
    Some(first.to_string())
}

fn sort_indices_az(apps: &[AppMeta], items: &mut [usize]) {
    let mut keyed: Vec<(String, String, usize)> = items
        .iter()
        .map(|&i| {
            (
                apps[i].display_name.to_lowercase(),
                apps[i].spec.to_lowercase(),
                i,
            )
        })
        .collect();
    keyed.sort();
    for (slot, (_, _, i)) in items.iter_mut().zip(keyed) {
        *slot = i;
    }
}

fn build_grouped_sections(
    apps: &[AppMeta],
    recent_specs: &[String],
    cols: usize,
) -> Vec<(SectionKind, &'static str, Vec<usize>)> {
    let mut raw = Vec::new();
    let mut recent = Vec::new();
    for spec in recent_specs {
        if recent.len() >= cols {
            break;
        }
        if let Some(idx) = apps.iter().position(|a| &a.spec == spec) {
            let cat = classify(&apps[idx]);
            if !recent.contains(&idx) && !is_hidden_app_in_menu(&apps[idx], cat) {
                recent.push(idx);
            }
        }
    }
    if !recent.is_empty() {
        raw.push((SectionKind::Recent, "Recent", recent));
    }
    let mut buckets: [Vec<usize>; LETTER_GROUP_COUNT] = std::array::from_fn(|_| Vec::new());
    for (i, meta) in apps.iter().enumerate() {
        let cat = classify(meta);
        if !is_hidden_app_in_menu(meta, cat) {
            let label = if meta.display_name.trim().is_empty() {
                meta.name.as_str()
            } else {
                meta.display_name.as_str()
            };
            let (bucket_idx, _, _) = letter_group(label);
            buckets[bucket_idx].push(i);
        }
    }
    for (bucket_idx, mut items) in buckets.into_iter().enumerate() {
        if items.is_empty() {
            continue;
        }
        sort_indices_az(apps, &mut items);
        let ch = if bucket_idx == 0 {
            '#'
        } else {
            (b'A' + (bucket_idx - 1) as u8) as char
        };
        raw.push((SectionKind::Letter(ch), LETTER_HEADERS[bucket_idx], items));
    }
    raw
}

fn layout_sections(
    raw: Vec<(SectionKind, &'static str, Vec<usize>)>,
    cols: usize,
    view_h: f32,
) -> GroupedLayout {
    let mut sections: Vec<Section> = Vec::with_capacity(raw.len());
    let mut cursor_y = APPS_LIST_TOP_PAD_DIP;
    let mut cell_off = 0usize;
    for (kind, header_key, items) in raw {
        if items.is_empty() {
            continue;
        }
        let divider_y = if let Some(prev) = sections.last() {
            let after_recent = prev.kind == SectionKind::Recent;
            let gap = if after_recent {
                APPS_RECENT_GAP_DIP
            } else {
                APPS_SECTION_GAP_DIP
            };
            let off = if after_recent {
                RECENT_DIVIDER_OFFSET_DIP
            } else {
                SECTION_DIVIDER_OFFSET_DIP
            };
            let dy = cursor_y + off;
            cursor_y += gap;
            Some(dy)
        } else {
            None
        };
        let header_y = cursor_y;
        let grid_y = header_y + APPS_SECTION_HEADER_H_DIP;
        let sec_cols = kind.cols_for(cols);
        let row_h = kind.row_h();
        let rows = items.len().div_ceil(sec_cols);
        let bottom_y = grid_y + rows as f32 * row_h;
        let first_cell = cell_off;
        cell_off += items.len();
        cursor_y = bottom_y;
        sections.push(Section {
            kind,
            header_key,
            items,
            first_cell,
            header_y,
            grid_y,
            bottom_y,
            divider_y,
        });
    }
    let list_h = if sections.is_empty() {
        0.0
    } else {
        cursor_y + APPS_LIST_BOTTOM_PAD_DIP
    };
    let max_scroll = (list_h - view_h.max(1.0)).max(0.0);
    GroupedLayout {
        sections,
        total_cells: cell_off,
        list_h,
        max_scroll,
    }
}

pub fn build_layout(
    apps: &[AppMeta],
    recent_specs: &[String],
    query: &str,
    metrics: &WindowMetrics,
    rank_fn: impl Fn(&AppMeta, &str) -> Option<u8>,
) -> GroupedLayout {
    if apps.is_empty() {
        return GroupedLayout::default();
    }
    let cols = metrics.cols.max(1);
    let q = query.trim().to_lowercase();
    let raw = if q.is_empty() {
        build_grouped_sections(apps, recent_specs, cols)
    } else {
        let mut hits: Vec<(u8, String, String, usize)> = apps
            .iter()
            .enumerate()
            .filter_map(|(i, a)| {
                rank_fn(a, &q).map(|r| (r, a.display_name.to_lowercase(), a.spec.to_lowercase(), i))
            })
            .collect();
        hits.sort();
        if hits.is_empty() {
            Vec::new()
        } else {
            let items = hits.into_iter().map(|(_, _, _, i)| i).collect();
            vec![(SectionKind::SearchResults, "Search Results", items)]
        }
    };
    layout_sections(raw, cols, metrics.view_h)
}

pub fn locate_cell(
    layout: &GroupedLayout,
    cell_idx: usize,
    cols: usize,
) -> Option<(usize, usize, usize)> {
    let cols = cols.max(1);
    if cell_idx >= layout.total_cells || layout.sections.is_empty() {
        return None;
    }
    let s = layout
        .sections
        .partition_point(|sec| sec.first_cell <= cell_idx)
        .checked_sub(1)?;
    let sec = &layout.sections[s];
    let local = cell_idx.checked_sub(sec.first_cell)?;
    if local >= sec.items.len() {
        return None;
    }
    let sec_cols = sec.kind.cols_for(cols);
    Some((s, local / sec_cols, local % sec_cols))
}

pub fn cell_xy(
    layout: &GroupedLayout,
    cell_idx: usize,
    cols: usize,
    cell_w: f32,
) -> Option<(f32, f32)> {
    let (s, row, col) = locate_cell(layout, cell_idx, cols)?;
    let sec = &layout.sections[s];
    let x = if sec.kind.is_list() {
        0.0
    } else {
        col as f32 * cell_w
    };
    Some((x, sec.grid_y + row as f32 * sec.kind.row_h()))
}

pub fn app_index_of(layout: &GroupedLayout, cell_idx: usize) -> Option<usize> {
    if cell_idx >= layout.total_cells || layout.sections.is_empty() {
        return None;
    }
    let s = layout
        .sections
        .partition_point(|sec| sec.first_cell <= cell_idx)
        .checked_sub(1)?;
    let sec = &layout.sections[s];
    sec.items.get(cell_idx.checked_sub(sec.first_cell)?).copied()
}

fn clamp_into_row(sec: &Section, row: usize, cols: usize, want_col: usize) -> usize {
    let row_start = row * cols;
    let row_len = (sec.items.len() - row_start).min(cols);
    sec.first_cell + row_start + want_col.min(row_len.saturating_sub(1))
}

pub fn move_selection(
    layout: &GroupedLayout,
    cols: usize,
    sel: usize,
    desired_col: Option<usize>,
    dir: NavDir,
) -> (usize, Option<usize>) {
    if layout.total_cells == 0 {
        return (0, None);
    }
    let cols = cols.max(1);
    let cur = sel.min(layout.total_cells - 1);
    let Some((s, row, col)) = locate_cell(layout, cur, cols) else {
        return (0, None);
    };
    match dir {
        NavDir::Left => {
            let next = cur.saturating_sub(1);
            (next, locate_cell(layout, next, cols).map(|x| x.2))
        }
        NavDir::Right => {
            let next = (cur + 1).min(layout.total_cells - 1);
            (next, locate_cell(layout, next, cols).map(|x| x.2))
        }
        NavDir::Home => (0, Some(0)),
        NavDir::End => {
            let next = layout.total_cells - 1;
            (next, locate_cell(layout, next, cols).map(|x| x.2))
        }
        NavDir::Up => {
            let want = desired_col.unwrap_or(col);
            let (ts, tr) = if row > 0 {
                (s, row - 1)
            } else if s > 0 {
                let ps = s - 1;
                let pcols = layout.sections[ps].kind.cols_for(cols);
                (ps, layout.sections[ps].items.len().div_ceil(pcols) - 1)
            } else {
                return (cur, Some(want));
            };
            let tcols = layout.sections[ts].kind.cols_for(cols);
            (clamp_into_row(&layout.sections[ts], tr, tcols, want), Some(want))
        }
        NavDir::Down => {
            let want = desired_col.unwrap_or(col);
            let scols = layout.sections[s].kind.cols_for(cols);
            let rows = layout.sections[s].items.len().div_ceil(scols);
            let (ts, tr) = if row + 1 < rows {
                (s, row + 1)
            } else if s + 1 < layout.sections.len() {
                (s + 1, 0)
            } else {
                return (cur, Some(want));
            };
            let tcols = layout.sections[ts].kind.cols_for(cols);
            (clamp_into_row(&layout.sections[ts], tr, tcols, want), Some(want))
        }
    }
}

pub fn move_selection_by_y(
    layout: &GroupedLayout,
    cols: usize,
    sel: usize,
    desired_col: Option<usize>,
    delta_y: f32,
) -> (usize, Option<usize>) {
    if layout.total_cells == 0 {
        return (0, None);
    }
    let cols = cols.max(1);
    let cur = sel.min(layout.total_cells - 1);
    let Some((cur_s, cur_row, cur_col)) = locate_cell(layout, cur, cols) else {
        return (0, None);
    };
    let want = desired_col.unwrap_or(cur_col);
    let cur_sec = &layout.sections[cur_s];
    let cur_y = cur_sec.grid_y + cur_row as f32 * cur_sec.kind.row_h();
    let target_y = if delta_y.is_finite() { cur_y + delta_y } else { cur_y };
    let mut best: Option<(f32, usize)> = None;
    for sec in &layout.sections {
        let scols = sec.kind.cols_for(cols);
        let row_h = sec.kind.row_h();
        let rows = sec.items.len().div_ceil(scols);
        for row in 0..rows {
            let ry = sec.grid_y + row as f32 * row_h;
            let dist = (ry - target_y).abs();
            if best.is_none_or(|(bd, _)| dist < bd) {
                best = Some((dist, clamp_into_row(sec, row, scols, want)));
            }
        }
    }
    (best.map_or(cur, |(_, idx)| idx), Some(want))
}

pub fn ensure_visible(
    layout: &GroupedLayout,
    cols: usize,
    sel: usize,
    view_h: f32,
    target: f32,
) -> f32 {
    let clamped = target.clamp(0.0, layout.max_scroll);
    let Some((s, row, _)) = locate_cell(layout, sel, cols) else {
        return clamped;
    };
    let sec = &layout.sections[s];
    let row_h = sec.kind.row_h();
    let cell_y = sec.grid_y + row as f32 * row_h;
    let top_anchor = if row == 0 { sec.header_y } else { cell_y };
    let next = if top_anchor < clamped {
        (top_anchor - 4.0).max(0.0)
    } else if cell_y + row_h > clamped + view_h {
        (cell_y + row_h - view_h + 8.0).min(layout.max_scroll)
    } else {
        clamped
    };
    next.clamp(0.0, layout.max_scroll)
}

pub fn visible_section_range(layout: &GroupedLayout, scroll: f32, view_h: f32) -> Range<usize> {
    let vis_top = scroll - CULL_PAD_DIP;
    let vis_bot = scroll + view_h + CULL_PAD_DIP;
    let start = layout.sections.partition_point(|s| s.bottom_y < vis_top);
    let end = layout.sections.partition_point(|s| s.header_y <= vis_bot);
    start..end.max(start)
}

pub const fn step_escape(has_query: bool, kb_or_focus: bool) -> EscapeOutcome {
    if has_query {
        EscapeOutcome::ClearQuery
    } else if kb_or_focus {
        EscapeOutcome::ClearFocus
    } else {
        EscapeOutcome::Close
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn meta(name: &str, spec: &str, folder: Option<&str>) -> AppMeta {
        AppMeta {
            name: name.to_string(),
            display_name: name.to_string(),
            spec: spec.to_string(),
            start_menu_folder: folder.map(str::to_string),
        }
    }

    fn approx(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    fn sample_four_section_apps() -> (Vec<AppMeta>, Vec<String>) {
        let mut apps = Vec::new();
        for n in [
            "Affinity",
            "Android Studio",
            "Arc",
            "Arke",
            "Audacity",
            "AutoCAD",
            "Azure Data Studio",
        ] {
            apps.push(meta(
                n,
                &format!("shell:AppsFolder\\Acme.GroupA.{n}"),
                None,
            ));
        }
        for n in ["Bitwarden", "Blender", "Brave", "Bruno"] {
            apps.push(meta(
                n,
                &format!("shell:AppsFolder\\Acme.GroupB.{n}"),
                None,
            ));
        }
        for n in ["Calibre", "Canva", "CapCut", "Chrome", "Clipchamp", "Cursor"] {
            apps.push(meta(
                n,
                &format!("shell:AppsFolder\\Acme.GroupC.{n}"),
                None,
            ));
        }
        let recents = vec![
            apps[3].spec.clone(),
            apps[1].spec.clone(),
            apps[15].spec.clone(),
            "shell:AppsFolder\\Missing.Uninstalled".to_string(),
        ];
        (apps, recents)
    }

    #[test]
    fn category_all_has_15_unique_keys_with_winrust_last_and_windows_groups_hidden() {
        assert_eq!(Category::ALL.len(), 15);
        assert_eq!(Category::ALL[14], Category::WinRust);
        assert_eq!(Category::WinRust.i18n_key(), "WinRust");
        assert!(Category::WindowsSystem.is_hidden_in_apps_menu());
        assert!(Category::WindowsTools.is_hidden_in_apps_menu());
        assert!(Category::WindowsAccessories.is_hidden_in_apps_menu());
        assert!(Category::Accessibility.is_hidden_in_apps_menu());
        assert!(!Category::WinRust.is_hidden_in_apps_menu());
        let mut seen = HashSet::new();
        for (idx, cat) in Category::ALL.iter().enumerate() {
            assert_eq!(cat.as_usize(), idx);
            assert!(seen.insert(cat.i18n_key()));
        }
    }

    #[test]
    fn taxonomy_30_samples_and_guards() {
        use Category::*;
        let cases: &[(&str, &str, Option<&str>, u8, Category)] = &[
            ("Settings", r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", None, 1, WindowsSystem),
            ("File Explorer", r"shell:AppsFolder\Microsoft.Windows.Explorer", None, 1, WindowsSystem),
            ("Task Manager", r"shell:AppsFolder\{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\taskmgr.exe", Some("System Tools"), 1, WindowsSystem),
            ("Registry Editor", r"shell:AppsFolder\{F38BF404-1D43-42F2-9305-67DE0B28FC23}\regedit.exe", Some("Windows Tools"), 1, WindowsTools),
            ("Device Manager", r"shell:AppsFolder\C:\Windows\System32\devmgmt.msc", Some("Windows Tools"), 1, WindowsTools),
            ("Notepad", r"shell:AppsFolder\Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", None, 1, WindowsAccessories),
            ("Kalkulator", r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", None, 1, WindowsAccessories),
            ("计算器", r"shell:AppsFolder\custom.calc.lnk", None, 3, WindowsAccessories),
            ("Snipping Tool", r"shell:AppsFolder\Microsoft.ScreenSketch_8wekyb3d8bbwe!App", None, 1, WindowsAccessories),
            ("Magnifier", r"shell:AppsFolder\{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\Magnify.exe", Some("Accessibility"), 1, Accessibility),
            ("Kaca Pembesar", r"shell:AppsFolder\custom.mag", None, 3, Accessibility),
            ("Microsoft Edge", r"shell:AppsFolder\Microsoft.MicrosoftEdge.Stable_8wekyb3d8bbwe!App", None, 1, InternetBrowsers),
            ("Google Chrome", r"shell:AppsFolder\Chrome", None, 1, InternetBrowsers),
            ("Mozilla Firefox", r"shell:AppsFolder\308046B0AF4A39CB", None, 1, InternetBrowsers),
            ("Zen Browser", r"shell:AppsFolder\zen.browser", None, 3, InternetBrowsers),
            ("Windows Terminal", r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", None, 1, DeveloperTools),
            ("Command Prompt", r"shell:AppsFolder\{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe", Some("System Tools"), 1, DeveloperTools),
            ("Visual Studio Code", r"shell:AppsFolder\Microsoft.VisualStudioCode", Some("Visual Studio Code"), 2, DeveloperTools),
            ("Notepad++", r"shell:AppsFolder\npp.exe", None, 3, DeveloperTools),
            ("Obsidian", r"shell:AppsFolder\obsidian.md", None, 3, ProductivityFinance),
            ("OBS Studio", r"shell:AppsFolder\com.obsproject.studio", Some("OBS Studio"), 2, Creativity),
            ("Paint", r"shell:AppsFolder\Microsoft.Paint_8wekyb3d8bbwe!App", None, 1, Creativity),
            ("Windows Media Player Legacy", r"shell:AppsFolder\wmp.legacy", None, 3, Entertainment),
            ("Discord", r"shell:AppsFolder\com.squirrel.Discord.Discord", Some("Discord Inc"), 2, Social),
            ("Steam", r"shell:AppsFolder\valve.steam", Some("Steam"), 2, Games),
            ("Weather", r"shell:AppsFolder\Microsoft.BingWeather_8wekyb3d8bbwe!App", None, 1, InformationReading),
            ("MacDock Settings", "macdock:settings", None, 1, WinRust),
            ("7-Zip File Manager", r"shell:AppsFolder\7zfm.exe", Some("7-Zip"), 2, Utilities),
            ("Activity Tracker", r"shell:AppsFolder\com.acme.tracker", Some("Acme Suite"), 4, Other),
            ("Archive Tool", r"shell:AppsFolder\com.acme.archive", None, 4, Other),
        ];
        assert_eq!(cases.len(), 30);
        for (i, &(name, spec, folder, exp_tier, exp_cat)) in cases.iter().enumerate() {
            let (cat, tier) = classify_with_tier(name, spec, folder);
            assert_eq!((cat, tier), (exp_cat, exp_tier), "sample #{} ({name})", i + 1);
            assert_eq!(classify(&meta(name, spec, folder)), exp_cat);
        }
        // Short-ASCII `git` guard and AF-02 folder hint propagation into Tier 3.
        assert_eq!(classify_with_folder_hint("Digital Signage", "shell:AppsFolder\\acme.ds", None), Other);
        assert_eq!(classify_with_folder_hint("Inspector", "shell:AppsFolder\\acme.insp", Some("Acme Developer")), DeveloperTools);
        assert_eq!(classify_with_folder_hint("Sound", r"shell:AppsFolder\C:\Windows\System32\mmsys.cpl", None), WindowsTools);
    }

    #[test]
    fn extract_start_menu_folder_handles_all_cases() {
        assert_eq!(
            extract_start_menu_folder(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Windows Tools\Services.lnk").as_deref(),
            Some("Windows Tools")
        );
        assert_eq!(
            extract_start_menu_folder(r"C:\Users\Alice\AppData\Roaming\Microsoft\Windows\START MENU\PROGRAMS\JetBrains\Toolbox\PyCharm.lnk").as_deref(),
            Some("JetBrains")
        );
        assert_eq!(
            extract_start_menu_folder(r"JetBrains\Toolbox\PyCharm.lnk").as_deref(),
            Some("JetBrains")
        );
        assert_eq!(
            extract_start_menu_folder(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Windows 工具\Services.lnk").as_deref(),
            Some("Windows 工具")
        );
        assert_eq!(extract_start_menu_folder(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Chrome.lnk"), None);
        assert_eq!(extract_start_menu_folder("Chrome.lnk"), None);
        assert_eq!(extract_start_menu_folder(r"C:\Users\A\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\OneDrive.lnk"), None);
        assert_eq!(extract_start_menu_folder(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Start-Up\Foo.lnk"), None);
        assert_eq!(extract_start_menu_folder(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Maintenance\Help.lnk"), None);
        assert_eq!(extract_start_menu_folder(r"C:\Windows\System32\notepad.exe"), None);
        assert_eq!(extract_start_menu_folder(r"..\Escape\App.lnk"), None);
        assert_eq!(extract_start_menu_folder(""), None);
    }

    #[test]
    fn window_metrics_24_dpi_matrix_and_extreme_guards() {
        // (res_w, res_h, dpi_scale, auto_hide, exp_w, exp_h, exp_cols, exp_view_h, exp_top_gap)
        let cases: &[(f32, f32, f32, bool, f32, f32, usize, f32, f32)] = &[
            (1280.0, 720.0, 1.00, false, 640.0, 552.0, 6, 488.0, 24.0),
            (1280.0, 720.0, 1.25, false, 584.0, 408.0, 5, 344.0, 24.0),
            (1280.0, 720.0, 1.50, false, 584.0, 312.0, 5, 248.0, 24.0),
            (1280.0, 720.0, 2.00, false, 584.0, 192.0, 5, 128.0, 24.0),
            (1920.0, 1080.0, 1.00, false, 960.0, 560.0, 9, 496.0, 200.0),
            (1920.0, 1080.0, 1.25, false, 768.0, 560.0, 7, 496.0, 92.0),
            (1920.0, 1080.0, 1.50, false, 640.0, 552.0, 6, 488.0, 24.0),
            (1920.0, 1080.0, 2.00, false, 584.0, 372.0, 5, 308.0, 24.0),
            (2560.0, 1440.0, 1.00, false, 960.0, 720.0, 9, 656.0, 300.0),
            (2560.0, 1440.0, 1.25, false, 960.0, 598.56, 9, 534.56, 216.72),
            (2560.0, 1440.0, 1.50, false, 853.3333, 560.0, 8, 496.0, 140.0),
            (2560.0, 1440.0, 2.00, false, 640.0, 552.0, 6, 488.0, 24.0),
            (1280.0, 720.0, 1.00, true, 640.0, 560.0, 6, 496.0, 65.0),
            (1280.0, 720.0, 1.25, true, 584.0, 498.0, 5, 434.0, 24.0),
            (1280.0, 720.0, 1.50, true, 584.0, 402.0, 5, 338.0, 24.0),
            (1280.0, 720.0, 2.00, true, 584.0, 282.0, 5, 218.0, 24.0),
            (1920.0, 1080.0, 1.00, true, 960.0, 609.0, 9, 545.0, 220.5),
            (1920.0, 1080.0, 1.25, true, 768.0, 560.0, 7, 496.0, 137.0),
            (1920.0, 1080.0, 1.50, true, 640.0, 560.0, 6, 496.0, 65.0),
            (1920.0, 1080.0, 2.00, true, 584.0, 462.0, 5, 398.0, 24.0),
            (2560.0, 1440.0, 1.00, true, 960.0, 720.0, 9, 656.0, 345.0),
            (2560.0, 1440.0, 1.25, true, 960.0, 650.76, 9, 586.76, 235.62),
            (2560.0, 1440.0, 1.50, true, 853.3333, 560.0, 8, 496.0, 185.0),
            (2560.0, 1440.0, 2.00, true, 640.0, 560.0, 6, 496.0, 65.0),
        ];
        assert_eq!(cases.len(), 24);
        for &(rw, rh, dpi, auto_hide, ew, eh, ecols, evh, etop) in cases {
            let reserved = if auto_hide { 30.0 } else { 120.0 };
            let work_w = rw / dpi;
            let work_h = rh / dpi - reserved;
            let m = compute_window_metrics(work_w, work_h);
            assert!(approx(m.panel_w, ew, 0.05), "{rw}x{rh}@{dpi} ah={auto_hide}: w={} != {ew}", m.panel_w);
            assert!(approx(m.panel_h, eh, 0.05), "{rw}x{rh}@{dpi} ah={auto_hide}: h={} != {eh}", m.panel_h);
            assert_eq!(m.cols, ecols, "{rw}x{rh}@{dpi} ah={auto_hide}: cols");
            assert!(approx(m.view_h, evh, 0.05), "{rw}x{rh}@{dpi} ah={auto_hide}: vh={} != {evh}", m.view_h);
            let top_gap = (work_h - m.panel_h) / 2.0;
            let notch_gap = top_gap - 4.0;
            assert!(approx(top_gap, etop, 0.05));
            assert!(top_gap >= 24.0 - 0.001);
            assert!(notch_gap >= 20.0 - 0.001);
            assert!((5..=9).contains(&m.cols));
        }
        // Extreme guards: zero, negative, dpi = 0.0, NaN, infinity.
        for (w, h, dpi) in [
            (0, 0, 0.0),
            (-1920, -1080, -2.0),
            (100, 100, 0.0),
            (1920, 1080, f64::NAN),
            (1920, 1080, f64::INFINITY),
            (i32::MAX, i32::MAX, 1.0),
        ] {
            let m = compute_window_metrics_px(w, h, dpi);
            assert!(m.panel_w.is_finite() && m.panel_h.is_finite());
            assert!(m.content_w >= 1.0 && m.content_h >= 1.0 && m.view_h >= 1.0);
            assert!(m.cols >= 1 && m.cell_w.is_finite() && m.cell_w > 0.0);
        }
        let nan_m = compute_window_metrics(f32::NAN, f32::NEG_INFINITY);
        assert_eq!((nan_m.panel_w, nan_m.panel_h), (320.0, 160.0));
        let tight = compute_window_metrics(320.0, 190.0);
        assert_eq!(tight.panel_h, 160.0);
    }

    #[test]
    fn grouped_layout_4_sections_and_culling() {
        let m = default_window_metrics();
        assert_eq!((m.panel_w, m.panel_h, m.content_w, m.content_h, m.view_h, m.cols), (584.0, 560.0, 552.0, 536.0, 496.0, 5));
        let (apps, recents) = sample_four_section_apps();
        let layout = build_layout(&apps, &recents, "", &m, |_, _| None);
        assert_eq!(layout.sections.len(), 4);
        assert_eq!(layout.total_cells, 20);
        assert_eq!(layout.list_h, 708.0);
        assert_eq!(layout.max_scroll, 212.0);
        let divs: Vec<Option<f32>> = layout.sections.iter().map(|s| s.divider_y).collect();
        assert_eq!(divs, vec![None, Some(129.0), Some(350.0), Some(482.0)]);
        let headers: Vec<f32> = layout.sections.iter().map(|s| s.header_y).collect();
        assert_eq!(headers, vec![4.0, 138.0, 358.0, 490.0]);
        let grids: Vec<f32> = layout.sections.iter().map(|s| s.grid_y).collect();
        assert_eq!(grids, vec![34.0, 168.0, 388.0, 520.0]);
        let bottoms: Vec<f32> = layout.sections.iter().map(|s| s.bottom_y).collect();
        assert_eq!(bottoms, vec![122.0, 344.0, 476.0, 696.0]);
        assert_eq!(visible_section_range(&layout, 0.0, m.view_h), 0..4);
        assert_eq!(visible_section_range(&layout, 212.0, m.view_h), 1..4);
        assert_eq!(cell_xy(&layout, 3, m.cols, m.cell_w), Some((0.0, 168.0)));
        assert_eq!(cell_xy(&layout, 20, m.cols, m.cell_w), None);
        assert_eq!(app_index_of(&layout, 0), Some(3));
        assert_eq!(app_index_of(&layout, 20), None);
        // Recent cap = cols (5) and duplicate suppression.
        let many_rec: Vec<String> = apps.iter().take(10).map(|a| a.spec.clone()).chain(std::iter::once(apps[0].spec.clone())).collect();
        let capped = build_layout(&apps, &many_rec, "", &m, |_, _| None);
        assert_eq!(capped.sections[0].kind, SectionKind::Recent);
        assert_eq!(capped.sections[0].items.len(), m.cols);
        // App in Recent remains present in its canonical category.
        assert!(capped.sections[1].items.contains(&0));
    }

    #[test]
    fn search_mode_and_deterministic_az_sort() {
        let m = default_window_metrics();
        let apps = vec![
            meta("Zeta", "shell:AppsFolder\\zeta", None),
            meta("Alpha", "shell:AppsFolder\\alpha.b", None),
            meta("alpha", "shell:AppsFolder\\alpha.a", None),
            meta("Beta Note", "shell:AppsFolder\\beta", None),
        ];
        // Empty catalog and unmatched query.
        let empty = build_layout(&[], &[], "", &m, |_, _| None);
        assert_eq!((empty.total_cells, empty.list_h, empty.max_scroll), (0, 0.0, 0.0));
        let miss = build_layout(&apps, &[], "zzzz", &m, |_, _| None);
        assert_eq!(miss.total_cells, 0);
        // Deterministic A->Z letter sections with spec tie-break inside each letter bucket.
        let grouped = build_layout(&apps, &[], "   ", &m, |_, _| None);
        let kinds: Vec<(SectionKind, &str)> = grouped
            .sections
            .iter()
            .map(|s| (s.kind, s.header_key))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (SectionKind::Letter('A'), "A"),
                (SectionKind::Letter('B'), "B"),
                (SectionKind::Letter('Z'), "Z"),
            ]
        );
        let a_order: Vec<&str> = grouped.sections[0].items.iter().map(|&i| apps[i].spec.as_str()).collect();
        assert_eq!(a_order, vec![
            "shell:AppsFolder\\alpha.a",
            "shell:AppsFolder\\alpha.b",
        ]);
        let b_order: Vec<&str> = grouped.sections[1].items.iter().map(|&i| apps[i].spec.as_str()).collect();
        assert_eq!(b_order, vec!["shell:AppsFolder\\beta"]);
        let z_order: Vec<&str> = grouped.sections[2].items.iter().map(|&i| apps[i].spec.as_str()).collect();
        assert_eq!(z_order, vec!["shell:AppsFolder\\zeta"]);
        // Search mode returns one flat `Search Results` section sorted by (rank, name, spec).
        let search = build_layout(&apps, &[apps[0].spec.clone()], "a", &m, |a, _| {
            if a.display_name.eq_ignore_ascii_case("alpha") {
                Some(0)
            } else if a.display_name == "Beta Note" {
                Some(1)
            } else {
                None
            }
        });
        assert_eq!(search.sections.len(), 1);
        assert_eq!(search.sections[0].kind, SectionKind::SearchResults);
        assert!(search.sections[0].kind.is_list());
        assert_eq!(search.sections[0].header_key, "Search Results");
        let s_order: Vec<&str> = search.sections[0].items.iter().map(|&i| apps[i].spec.as_str()).collect();
        assert_eq!(s_order, vec![
            "shell:AppsFolder\\alpha.a",
            "shell:AppsFolder\\alpha.b",
            "shell:AppsFolder\\beta",
        ]);
        // Search results use a 1-column vertical list (full app names, no horizontal grid cutoff).
        assert_eq!(locate_cell(&search, 0, m.cols), Some((0, 0, 0)));
        assert_eq!(locate_cell(&search, 1, m.cols), Some((0, 1, 0)));
        assert_eq!(locate_cell(&search, 2, m.cols), Some((0, 2, 0)));
        assert_eq!(cell_xy(&search, 0, m.cols, m.cell_w), Some((0.0, 34.0)));
        assert_eq!(cell_xy(&search, 1, m.cols, m.cell_w), Some((0.0, 34.0 + SEARCH_ROW_H_DIP)));
        assert_eq!(cell_xy(&search, 2, m.cols, m.cell_w), Some((0.0, 34.0 + 2.0 * SEARCH_ROW_H_DIP)));
        assert_eq!(search.sections[0].bottom_y, 34.0 + 3.0 * SEARCH_ROW_H_DIP);
        assert_eq!(move_selection(&search, m.cols, 0, Some(0), NavDir::Down), (1, Some(0)));
        assert_eq!(move_selection(&search, m.cols, 1, Some(0), NavDir::Down), (2, Some(0)));
        assert_eq!(move_selection(&search, m.cols, 2, Some(0), NavDir::Up), (1, Some(0)));
    }

    #[test]
    fn navigation_2d_ragged_rows_9_steps_and_paging() {
        let m = default_window_metrics();
        let (apps, recents) = sample_four_section_apps();
        let layout = build_layout(&apps, &recents, "", &m, |_, _| None);
        let (mut sel, mut dc) = (7usize, Some(4usize));
        let trace = [
            (NavDir::Down, 9, Some(4)),
            (NavDir::Down, 13, Some(4)),
            (NavDir::Down, 18, Some(4)),
            (NavDir::Down, 19, Some(4)),
            (NavDir::Down, 19, Some(4)),
            (NavDir::Up, 18, Some(4)),
            (NavDir::Up, 13, Some(4)),
            (NavDir::Up, 9, Some(4)),
            (NavDir::Up, 7, Some(4)),
            (NavDir::Up, 2, Some(4)),
            (NavDir::Right, 3, Some(0)),
            (NavDir::Left, 2, Some(2)),
        ];
        for (dir, exp_sel, exp_dc) in trace {
            (sel, dc) = move_selection(&layout, m.cols, sel, dc, dir);
            assert_eq!((sel, dc), (exp_sel, exp_dc), "dir={dir:?}");
        }
        assert_eq!(move_selection(&layout, m.cols, sel, dc, NavDir::Home), (0, Some(0)));
        assert_eq!(move_selection(&layout, m.cols, sel, dc, NavDir::End), (19, Some(0)));
        assert_eq!(move_selection_by_y(&layout, m.cols, 7, Some(4), 400.0), (19, Some(4)));
        assert_eq!(move_selection_by_y(&layout, m.cols, 19, Some(4), -800.0), (2, Some(4)));
        assert_eq!(move_selection(&GroupedLayout::default(), 5, 0, None, NavDir::Down), (0, None));
    }

    #[test]
    fn ensure_visible_header_aware_and_escape_fsm() {
        let m = default_window_metrics();
        let (apps, recents) = sample_four_section_apps();
        let layout = build_layout(&apps, &recents, "", &m, |_, _| None);
        // Row 0 of S[1] pulls `header_y = 138.0` -> `134.0`.
        assert_eq!(ensure_visible(&layout, m.cols, 3, m.view_h, 200.0), 134.0);
        // Row 1 of S[1] (`grid_y + 88 = 256.0`) stays visible when target = 200.0.
        assert_eq!(ensure_visible(&layout, m.cols, 8, m.view_h, 200.0), 200.0);
        // On a shorter viewport (`view_h = 200.0`, `max_scroll = 508.0`), row 1 pulls `cell_y - 4 = 252.0` (not `header_y = 138.0`).
        let mut short_m = m;
        short_m.view_h = 200.0;
        let short_layout = build_layout(&apps, &recents, "", &short_m, |_, _| None);
        assert_eq!(ensure_visible(&short_layout, short_m.cols, 8, short_m.view_h, 350.0), 252.0);
        // Row 1 of S[1] on tall viewport clamps target `300.0` to `max_scroll = 212.0`.
        assert_eq!(ensure_visible(&layout, m.cols, 8, 200.0, 300.0), 212.0);
        // Bottom row of S[3] (`grid_y + 88 + 88 = 696.0`) scrolls down to `696 - 496 + 8 = 208.0`.
        assert_eq!(ensure_visible(&layout, m.cols, 19, m.view_h, 0.0), 208.0);
        // Row 0 of S[0] (`header_y = 4.0`) clamps to `0.0`.
        assert_eq!(ensure_visible(&layout, m.cols, 0, m.view_h, 100.0), 0.0);
        // 3-step Escape FSM.
        assert_eq!(ESCAPE_STEPS, 3);
        assert_eq!(step_escape(true, true), EscapeOutcome::ClearQuery);
        assert_eq!(step_escape(false, true), EscapeOutcome::ClearFocus);
        assert_eq!(step_escape(false, false), EscapeOutcome::Close);
    }

    #[test]
    fn dock_aligned_metrics_matches_dock_width_and_5_columns() {
        let m = compute_dock_aligned_metrics(568.0, 1440.0, 780.0);
        assert_eq!(m.panel_w, 568.0);
        assert_eq!(m.panel_h, 560.0);
        assert_eq!(m.cols, 5);
        // Tiny 2-icon dock gracefully clamps to APPS_DOCK_MIN_WIDTH_DIP (420.0).
        let tiny = compute_dock_aligned_metrics(140.0, 1440.0, 780.0);
        assert_eq!(tiny.panel_w, APPS_DOCK_MIN_WIDTH_DIP);
        // Short high-DPI viewport clamps height so top bar is never covered.
        let short = compute_dock_aligned_metrics(500.0, 960.0, 420.0);
        assert_eq!(short.panel_h, 412.0);
    }

    #[test]
    fn winrust_suite_grouped_into_dedicated_winrust_section() {
        let winrust_items = [
            ("WinRust Notepad", r"shell:AppsFolder\Microsoft.AutoGenerated.1", None),
            ("WinRust Calculator", r"shell:AppsFolder\Microsoft.AutoGenerated.2", None),
            ("WinRust Registry Editor", r"shell:AppsFolder\Microsoft.AutoGenerated.3", None),
            ("WinRust Event Viewer", r"shell:AppsFolder\Microsoft.AutoGenerated.4", None),
            ("WinRust Device Manager", r"shell:AppsFolder\Microsoft.AutoGenerated.5", None),
            ("WinRust Disk Management", r"shell:AppsFolder\Microsoft.AutoGenerated.6", None),
            ("WinRust Player", r"shell:AppsFolder\Microsoft.AutoGenerated.7", None),
            ("WinRust Notifications", r"shell:AppsFolder\Microsoft.AutoGenerated.8", None),
            ("WinRust Settings", r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\rust-settings\rust-settings.exe", None),
            ("WinRust Disk", r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\winrust-disk\wiztree.exe", None),
            ("Photo viewer", r"shell:AppsFolder\Microsoft.AutoGenerated.9", Some("winrust")),
            ("Photo viewer", r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\photoview\photoview.exe", None),
            ("Task manager", r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\rtaskmgr\rtaskmgr-win32.exe", None),
            ("Arke", r"shell:AppsFolder\Koimsurai.Arke", None),
            ("MacDock Settings", "macdock:settings", None),
        ];
        for (name, spec, folder) in winrust_items {
            assert_eq!(
                classify_with_folder_hint(name, spec, folder),
                Category::WinRust,
                "{name} ({spec}) should be grouped in Category::WinRust"
            );
        }
        // Real third-party WizTree and native Windows Notepad / Task Manager remain in their own categories.
        assert_eq!(
            classify_with_folder_hint("WizTree", r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\WizTree\WizTree64.exe", None),
            Category::Other
        );
        assert_eq!(
            classify_with_folder_hint("Notepad", r"shell:AppsFolder\Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", None),
            Category::WindowsAccessories
        );
        assert_eq!(
            classify_with_folder_hint("Task Manager", r"shell:AppsFolder\{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\taskmgr.exe", None),
            Category::WindowsSystem
        );

        // Verify alphabetical `#` / `A`..`Z` grouping puts `Arke` under `A`, `WinRust *` under `W`,
        // `7-Zip` under `#`, while still hiding built-in Windows apps:
        // - WindowsSystem / WindowsTools / WindowsAccessories / Accessibility
        // - Built-in Windows Entertainment (Media Player, Movies & TV, WMP Legacy) while keeping Spotify / VLC
        // - Built-in / Win+X Developer Tools (Windows Terminal, PowerShell, Command Prompt)
        assert_eq!(letter_group("Arke"), (1, 'A', "A"));
        assert_eq!(letter_group("  arke "), (1, 'A', "A"));
        assert_eq!(letter_group("Éditeur"), (5, 'E', "E"));
        assert_eq!(letter_group("WinRust Disk"), (23, 'W', "W"));
        assert_eq!(letter_group("7-Zip File Manager"), (0, '#', "#"));
        assert_eq!(letter_group(""), (0, '#', "#"));

        let m = default_window_metrics();
        let catalog = vec![
            meta("Settings", r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!App", None),
            meta("Registry Editor", r"shell:AppsFolder\{F38BF404}\regedit.exe", None),
            meta("Notepad", r"shell:AppsFolder\Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", None),
            meta("Brave", r"shell:AppsFolder\Brave", None),
            meta("Media Player", r"shell:AppsFolder\Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", None),
            meta("Movies & TV", r"shell:AppsFolder\Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo", None),
            meta("Windows Media Player Legacy", r"shell:AppsFolder\{6D809377}\Windows Media Player\wmplayer.exe", Some("Windows Accessories")),
            meta("Spotify", r"shell:AppsFolder\SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", None),
            meta("VLC media player", r"shell:AppsFolder\{6D809377}\VideoLAN\VLC\vlc.exe", Some("VideoLAN")),
            meta("Terminal", r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", None),
            meta("Windows PowerShell", r"shell:AppsFolder\{1AC14E77}\WindowsPowerShell\v1.0\powershell.exe", Some("Windows PowerShell")),
            meta("Command Prompt", r"shell:AppsFolder\{1AC14E77}\cmd.exe", Some("Windows System")),
            meta("Activity Tracker", r"shell:AppsFolder\com.acme.tracker", None),
            meta("Arke", r"shell:AppsFolder\Koimsurai.Arke", None),
            meta("WinRust Disk", r"shell:AppsFolder\{6D809377}\winrust-disk\wiztree.exe", None),
            meta("Magnifier", r"shell:AppsFolder\{1AC14E77}\Magnify.exe", Some("Accessibility")),
            meta("7-Zip File Manager", r"shell:AppsFolder\7zfm.exe", Some("7-Zip")),
            meta("MacDock Settings", "macdock:settings", None),
            meta("Task manager", r"shell:AppsFolder\Microsoft.AutoGenerated.TM", Some("winrust")),
            meta("Task manager", r"shell:AppsFolder\{6D809377}\rtaskmgr\rtaskmgr-win32.exe", None),
        ];
        let rec = vec![
            catalog[0].spec.clone(),  // hidden Windows Settings
            catalog[4].spec.clone(),  // hidden Windows Media Player
            catalog[9].spec.clone(),  // hidden Windows Terminal
            catalog[15].spec.clone(), // hidden Accessibility Magnifier
            catalog[17].spec.clone(), // hidden MacDock Settings
            catalog[18].spec.clone(), // hidden WinRust Task manager (.lnk AutoGenerated)
            catalog[19].spec.clone(), // hidden WinRust Task manager (rtaskmgr-win32.exe)
            catalog[3].spec.clone(),  // visible Brave
        ];
        let layout = build_layout(&catalog, &rec, "", &m, |_, _| None);
        let kinds: Vec<(SectionKind, &str)> = layout
            .sections
            .iter()
            .map(|s| (s.kind, s.header_key))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (SectionKind::Recent, "Recent"),
                (SectionKind::Letter('#'), "#"),
                (SectionKind::Letter('A'), "A"),
                (SectionKind::Letter('B'), "B"),
                (SectionKind::Letter('S'), "S"),
                (SectionKind::Letter('V'), "V"),
                (SectionKind::Letter('W'), "W"),
            ]
        );
        assert_eq!(layout.sections[0].items, vec![3]);
        assert_eq!(layout.sections[1].items, vec![16]);
        assert_eq!(layout.sections[2].items, vec![12, 13]); // Activity Tracker, Arke in 'A'
        assert_eq!(layout.sections[3].items, vec![3]);      // Brave in 'B'
        assert_eq!(layout.sections[4].items, vec![7]);      // Spotify in 'S'
        assert_eq!(layout.sections[5].items, vec![8]);      // VLC media player in 'V'
        assert_eq!(layout.sections[6].items, vec![14]);     // WinRust Disk in 'W'

        // Future third-party apps that happen to share substrings with Windows accessories/system keywords
        // (`Clockify`, `Notepad3`, `NVIDIA Control Panel`, `SpeedCrunch Calculator`) remain visible in their letter groups!
        let future_third_party = vec![
            meta("Clockify", r"shell:AppsFolder\Clockify.Desktop", None),
            meta("Notepad3", r"shell:AppsFolder\Rizonesoft.Notepad3", None),
            meta("NVIDIA Control Panel", r"shell:AppsFolder\NVIDIACorp.NVIDIAControlPanel_56jybvy8sckqj!App", None),
            meta("SpeedCrunch Calculator", r"shell:AppsFolder\SpeedCrunch", None),
        ];
        let future_layout = build_layout(&future_third_party, &[], "", &m, |_, _| None);
        let future_headers: Vec<&str> = future_layout.sections.iter().map(|s| s.header_key).collect();
        assert_eq!(future_headers, vec!["C", "N", "S"]);
        assert_eq!(future_layout.total_cells, 4);
    }
}
