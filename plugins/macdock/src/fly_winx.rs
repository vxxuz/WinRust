//! `Win + X` Quick Link power-user menu (`fly_winx.rs`):
//! - Pure-Rust layout, Dock-aligned fixed 2-panel geometry (`1:1` outer edges always flush with Dock
//!   `[left..right]`, rata bawah `8 DIP` above Dock), keyboard mnemonics (`F, O, V, Y, M, W, K, G,
//!   I, A, T, N, E, S, R, P/C [Control Panel], D` + fixed Power panel `L/I/S/H/R/U`), and 2-pane
//!   arrow/Escape navigation compile on both Linux (`cargo test --lib`) and Windows (`topbar.exe`).
//! - Win32 `flyout::Content` renderer draws flat uniform `#1C1C2273` translucent Liquid Glass
//!   (zero vertical gradient, `18 DIP` corner radius, `1px` `#FFFFFF33` rim) matching
//!   `win-x-quicklink-mockup.svg` 1:1.

pub const WINX_MAIN_H_DIP: f32 = 622.0;
pub const WINX_GAP_DIP: f32 = 8.0;
pub const WINX_RADIUS_DIP: f32 = 18.0;
pub const WINX_MIN_TOTAL_W_DIP: f32 = 520.0;
pub const WINX_MAX_TOTAL_W_DIP: f32 = 680.0;
pub const WINX_SUB_H_WITH_HIBERNATE_DIP: f32 = 206.0;
pub const WINX_SUB_H_NO_HIBERNATE_DIP: f32 = 176.0;

/// Main-panel items in exact top-to-bottom visual order (`win-x-quicklink-mockup.svg`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinXItem {
    InstalledApps,
    PowerOptions,
    EventViewer,
    System,
    DeviceManager,
    NetworkConnections,
    DiskManagement,
    ComputerManagement,
    Terminal,
    TerminalAdmin,
    TaskManager,
    Settings,
    FileExplorer,
    SearchSpotlight,
    RunDialog,
    ControlPanel,
    DesktopToggle,
}

impl WinXItem {
    pub const ALL: [WinXItem; 17] = [
        Self::InstalledApps,
        Self::PowerOptions,
        Self::EventViewer,
        Self::System,
        Self::DeviceManager,
        Self::NetworkConnections,
        Self::DiskManagement,
        Self::ComputerManagement,
        Self::Terminal,
        Self::TerminalAdmin,
        Self::TaskManager,
        Self::Settings,
        Self::FileExplorer,
        Self::SearchSpotlight,
        Self::RunDialog,
        Self::ControlPanel,
        Self::DesktopToggle,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::InstalledApps => "Installed Apps",
            Self::PowerOptions => "Power Options",
            Self::EventViewer => "Event Viewer",
            Self::System => "System",
            Self::DeviceManager => "Device Manager",
            Self::NetworkConnections => "Network Connections",
            Self::DiskManagement => "Disk Management",
            Self::ComputerManagement => "Computer Management",
            Self::Terminal => "Terminal",
            Self::TerminalAdmin => "Terminal (Admin)",
            Self::TaskManager => "Task Manager",
            Self::Settings => "Settings",
            Self::FileExplorer => "File Explorer",
            Self::SearchSpotlight => "Search (Spotlight)",
            Self::RunDialog => "Run",
            Self::ControlPanel => "Control Panel",
            Self::DesktopToggle => "Desktop",
        }
    }

    pub const fn mnemonic(self) -> char {
        match self {
            Self::InstalledApps => 'F',
            Self::PowerOptions => 'O',
            Self::EventViewer => 'V',
            Self::System => 'Y',
            Self::DeviceManager => 'M',
            Self::NetworkConnections => 'W',
            Self::DiskManagement => 'K',
            Self::ComputerManagement => 'G',
            Self::Terminal => 'I',
            Self::TerminalAdmin => 'A',
            Self::TaskManager => 'T',
            Self::Settings => 'N',
            Self::FileExplorer => 'E',
            Self::SearchSpotlight => 'S',
            Self::RunDialog => 'R',
            Self::ControlPanel => 'P',
            Self::DesktopToggle => 'D',
        }
    }

    pub const fn shortcut_hint(self) -> Option<&'static str> {
        match self {
            Self::Settings => Some("Win+I"),
            Self::FileExplorer => Some("Win+E"),
            Self::SearchSpotlight => Some("Alt+Space"),
            Self::RunDialog => Some("Win+R"),
            Self::DesktopToggle => Some("Win+D"),
            _ => None,
        }
    }

    pub fn from_mnemonic(c: char) -> Option<(usize, WinXItem)> {
        let up = c.to_ascii_uppercase();
        if up == 'C' {
            return Self::ALL
                .iter()
                .copied()
                .enumerate()
                .find(|(_, it)| *it == Self::ControlPanel);
        }
        Self::ALL
            .iter()
            .copied()
            .enumerate()
            .find(|(_, it)| it.mnemonic() == up)
    }
}

/// Power submenu items (`U ▸`), preserving canonical Windows `Win+X, U, <key>` mnemonics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinXPowerItem {
    Lock,
    SignOut,
    Sleep,
    Hibernate,
    Restart,
    ShutDown,
}

impl WinXPowerItem {
    pub fn visible_items(can_hibernate: bool) -> Vec<WinXPowerItem> {
        let mut v = vec![Self::Lock, Self::SignOut, Self::Sleep];
        if can_hibernate {
            v.push(Self::Hibernate);
        }
        v.push(Self::Restart);
        v.push(Self::ShutDown);
        v
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Lock => "Lock",
            Self::SignOut => "Sign out",
            Self::Sleep => "Sleep",
            Self::Hibernate => "Hibernate",
            Self::Restart => "Restart",
            Self::ShutDown => "Shut down",
        }
    }

    pub const fn mnemonic(self) -> char {
        match self {
            Self::Lock => 'L',
            Self::SignOut => 'I',
            Self::Sleep => 'S',
            Self::Hibernate => 'H',
            Self::Restart => 'R',
            Self::ShutDown => 'U',
        }
    }

    pub const fn is_danger(self) -> bool {
        matches!(self, Self::ShutDown)
    }
}

/// Resolved action emitted by the pure-Rust `WinXModel` controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinXOutcome {
    None,
    Redraw,
    Close,
    ActivateMain(WinXItem),
    ActivatePower(WinXPowerItem),
    OpenAppsList,
    OpenMacDockSettings,
}

/// Dock-aligned 2-card layout metrics in DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WinXLayoutMetrics {
    pub total_w: f32,
    pub main_w: f32,
    pub sub_w: f32,
    pub main_h: f32,
    pub sub_h: f32,
}

impl WinXLayoutMetrics {
    pub fn compute(dock_w_dip: f32, can_hibernate: bool) -> Self {
        let raw_dock = if dock_w_dip.is_finite() && dock_w_dip > 0.0 {
            dock_w_dip
        } else {
            568.0
        };
        let total_w = raw_dock.clamp(WINX_MIN_TOTAL_W_DIP, WINX_MAX_TOTAL_W_DIP);
        let main_w = (total_w * (326.0 / 568.0)).round().clamp(306.0, 392.0);
        let sub_w = (total_w - main_w - WINX_GAP_DIP).max(206.0);
        let total_w = main_w + WINX_GAP_DIP + sub_w;
        let sub_h = if can_hibernate {
            WINX_SUB_H_WITH_HIBERNATE_DIP
        } else {
            WINX_SUB_H_NO_HIBERNATE_DIP
        };
        Self {
            total_w,
            main_w,
            sub_w,
            main_h: WINX_MAIN_H_DIP,
            sub_h,
        }
    }

    /// `(main_x_dip, sub_x_dip, sub_y_dip)`:
    /// Fixed 2-card layout — `main_x == 0.0` (flush with Dock left) and `sub_x + sub_w == total_w`
    /// (flush with Dock right), with `sub_y + sub_h == main_h` (rata bawah `8 DIP` above Dock).
    pub fn card_positions(&self) -> (f32, f32, f32) {
        let main_x = 0.0;
        let sub_x = self.main_w + WINX_GAP_DIP;
        let sub_y = self.main_h - self.sub_h;
        (main_x, sub_x, sub_y)
    }

    pub fn cards(&self) -> Vec<(f32, f32, f32, f32, f32)> {
        let (mx, sx, sy) = self.card_positions();
        vec![
            (mx, 0.0, self.main_w, self.main_h, WINX_RADIUS_DIP),
            (sx, sy, self.sub_w, self.sub_h, WINX_RADIUS_DIP),
        ]
    }

    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        let (mx, sx, sy) = self.card_positions();
        let in_main = x >= mx && x <= mx + self.main_w && y >= 0.0 && y <= self.main_h;
        let in_sub = x >= sx && x <= sx + self.sub_w && y >= sy && y <= sy + self.sub_h;
        in_main || in_sub
    }
}

/// Pure-Rust interactive state machine for `Win + X` (fixed 2-card layout: Main + Power).
#[derive(Clone, Debug)]
pub struct WinXModel {
    pub metrics: WinXLayoutMetrics,
    pub power_items: Vec<WinXPowerItem>,
    pub main_sel: Option<usize>,
    pub sub_sel: Option<usize>,
}

impl WinXModel {
    pub const VK_UP: u32 = 0x26;
    pub const VK_DOWN: u32 = 0x28;
    pub const VK_LEFT: u32 = 0x25;
    pub const VK_RIGHT: u32 = 0x27;
    pub const VK_HOME: u32 = 0x24;
    pub const VK_END: u32 = 0x23;
    pub const VK_RETURN: u32 = 0x0D;
    pub const VK_SPACE: u32 = 0x20;

    pub fn new(dock_w_dip: f32, can_hibernate: bool) -> Self {
        Self {
            metrics: WinXLayoutMetrics::compute(dock_w_dip, can_hibernate),
            power_items: WinXPowerItem::visible_items(can_hibernate),
            main_sel: None,
            sub_sel: None,
        }
    }

    pub fn handle_char(&mut self, ch: char) -> WinXOutcome {
        if !ch.is_ascii_alphabetic() {
            return WinXOutcome::None;
        }
        let up = ch.to_ascii_uppercase();
        if self.sub_sel.is_some() {
            if let Some(&p) = self.power_items.iter().find(|p| p.mnemonic() == up) {
                return WinXOutcome::ActivatePower(p);
            }
        }
        if let Some((idx, item)) = WinXItem::from_mnemonic(up) {
            self.sub_sel = None;
            self.main_sel = Some(idx);
            return WinXOutcome::ActivateMain(item);
        }
        // Classic `Win+X, U` focuses the fixed right-hand Power card so `U -> U/R/S/I/L/H` stays safe;
        // unambiguous power mnemonics (`L` Lock, `H` Hibernate) also trigger directly.
        if up == 'U' {
            self.sub_sel = Some(0);
            return WinXOutcome::Redraw;
        }
        if let Some(&p) = self.power_items.iter().find(|p| p.mnemonic() == up) {
            return WinXOutcome::ActivatePower(p);
        }
        WinXOutcome::None
    }

    pub fn handle_key(&mut self, vk: u32) -> WinXOutcome {
        let main_len = WinXItem::ALL.len();
        let sub_len = self.power_items.len();
        if self.sub_sel.is_some() {
            match vk {
                Self::VK_UP => {
                    let cur = self.sub_sel.unwrap_or(0);
                    self.sub_sel = Some(if cur == 0 { sub_len.saturating_sub(1) } else { cur - 1 });
                    return WinXOutcome::Redraw;
                }
                Self::VK_DOWN => {
                    let cur = self.sub_sel.unwrap_or(0);
                    self.sub_sel = Some((cur + 1) % sub_len.max(1));
                    return WinXOutcome::Redraw;
                }
                Self::VK_LEFT => {
                    self.sub_sel = None;
                    if self.main_sel.is_none() {
                        self.main_sel = Some(15);
                    }
                    return WinXOutcome::Redraw;
                }
                Self::VK_HOME => {
                    self.sub_sel = Some(0);
                    return WinXOutcome::Redraw;
                }
                Self::VK_END => {
                    self.sub_sel = Some(sub_len.saturating_sub(1));
                    return WinXOutcome::Redraw;
                }
                Self::VK_RETURN | Self::VK_SPACE => {
                    if let Some(p) = self.sub_sel.and_then(|i| self.power_items.get(i).copied()) {
                        return WinXOutcome::ActivatePower(p);
                    }
                }
                _ => {}
            }
            return WinXOutcome::None;
        }

        match vk {
            Self::VK_DOWN => {
                let next = self.main_sel.map_or(0, |i| (i + 1) % main_len);
                self.main_sel = Some(next);
                WinXOutcome::Redraw
            }
            Self::VK_UP => {
                let next = self.main_sel.map_or(main_len - 1, |i| if i == 0 { main_len - 1 } else { i - 1 });
                self.main_sel = Some(next);
                WinXOutcome::Redraw
            }
            Self::VK_HOME => {
                self.main_sel = Some(0);
                WinXOutcome::Redraw
            }
            Self::VK_END => {
                self.main_sel = Some(main_len - 1);
                WinXOutcome::Redraw
            }
            Self::VK_RIGHT if sub_len > 0 => {
                self.sub_sel = Some(0);
                WinXOutcome::Redraw
            }
            Self::VK_RETURN | Self::VK_SPACE => match self.main_sel.and_then(|i| WinXItem::ALL.get(i).copied()) {
                Some(item) => WinXOutcome::ActivateMain(item),
                None => WinXOutcome::None,
            },
            _ => WinXOutcome::None,
        }
    }

    pub fn handle_escape(&mut self) -> WinXOutcome {
        WinXOutcome::Close
    }
}

/// Resolved terminal binary for `Win + X` `Terminal` / `Terminal (Admin)`.
/// Priority: Windows Terminal (`wt.exe`, modern black Windows 11 terminal) ->
/// PowerShell 7 (`pwsh.exe`, black PowerShell) -> classic `powershell.exe` forced to black background.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalTarget {
    WindowsTerminal {
        exe: String,
        app_id: Option<&'static str>,
    },
    PowerShell7(String),
    PowerShellBlack(String),
}

pub const WT_STABLE_APP_ID: &str = r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App";
pub const WT_PREVIEW_APP_ID: &str = r"shell:AppsFolder\Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe!App";
pub const POWERSHELL_BLACK_ARGS: &str =
    r#"-NoExit -Command "$Host.UI.RawUI.BackgroundColor='Black';$Host.UI.RawUI.ForegroundColor='Gray';Clear-Host""#;

fn join_win_path(base: &str, rel: &str) -> String {
    let trimmed = base.trim_end_matches(['\\', '/']);
    format!("{trimmed}\\{rel}")
}

/// Pure-Rust terminal resolver testable on both Linux and Windows.
/// `file_probe` returns `true` for regular executables AND Windows App Execution Alias reparse points
/// (`IO_REPARSE_TAG_APPEXECLINK`, where `Path::is_file()` returns `false` on Windows).
/// `dir_probe` returns `true` for existing package directories (e.g., `%LOCALAPPDATA%\Packages\Microsoft.WindowsTerminal_*`).
pub fn resolve_terminal_target_with(
    local_app_data: Option<&str>,
    program_files: Option<&str>,
    system_root: Option<&str>,
    path_env: Option<&str>,
    file_probe: impl Fn(&str) -> bool,
    dir_probe: impl Fn(&str) -> bool,
) -> TerminalTarget {
    // 1. Windows Terminal (`wt.exe`) — App Execution Aliases, PATH, or installed MSIX package.
    if let Some(lad) = local_app_data.map(str::trim).filter(|s| !s.is_empty()) {
        for (rel, app_id) in [
            (r"Microsoft\WindowsApps\wt.exe", WT_STABLE_APP_ID),
            (
                r"Microsoft\WindowsApps\Microsoft.WindowsTerminal_8wekyb3d8bbwe\wt.exe",
                WT_STABLE_APP_ID,
            ),
            (
                r"Microsoft\WindowsApps\Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe\wt.exe",
                WT_PREVIEW_APP_ID,
            ),
        ] {
            let cand = join_win_path(lad, rel);
            if file_probe(&cand) {
                return TerminalTarget::WindowsTerminal {
                    exe: cand,
                    app_id: Some(app_id),
                };
            }
        }
    }
    if let Some(path_val) = path_env {
        for dir in path_val.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let cand = join_win_path(dir, "wt.exe");
            if file_probe(&cand) {
                return TerminalTarget::WindowsTerminal {
                    exe: cand,
                    app_id: Some(WT_STABLE_APP_ID),
                };
            }
        }
    }
    if let Some(lad) = local_app_data.map(str::trim).filter(|s| !s.is_empty()) {
        for (pkg, app_id) in [
            (r"Packages\Microsoft.WindowsTerminal_8wekyb3d8bbwe", WT_STABLE_APP_ID),
            (r"Packages\Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe", WT_PREVIEW_APP_ID),
        ] {
            let dir = join_win_path(lad, pkg);
            if dir_probe(&dir) {
                return TerminalTarget::WindowsTerminal {
                    exe: "wt.exe".to_string(),
                    app_id: Some(app_id),
                };
            }
        }
    }

    // 2. PowerShell 7 (`pwsh.exe`, black PowerShell) if Windows Terminal is absent.
    if let Some(pf) = program_files.map(str::trim).filter(|s| !s.is_empty()) {
        for rel in [r"PowerShell\7\pwsh.exe", r"PowerShell\7-preview\pwsh.exe"] {
            let cand = join_win_path(pf, rel);
            if file_probe(&cand) {
                return TerminalTarget::PowerShell7(cand);
            }
        }
    }
    if let Some(lad) = local_app_data.map(str::trim).filter(|s| !s.is_empty()) {
        let cand = join_win_path(lad, r"Microsoft\WindowsApps\pwsh.exe");
        if file_probe(&cand) {
            return TerminalTarget::PowerShell7(cand);
        }
    }
    if let Some(path_val) = path_env {
        for dir in path_val.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let cand = join_win_path(dir, "pwsh.exe");
            if file_probe(&cand) {
                return TerminalTarget::PowerShell7(cand);
            }
        }
    }

    // 3. Last-resort fallback: Windows PowerShell 5.1 forced to black console background.
    if let Some(sr) = system_root.map(str::trim).filter(|s| !s.is_empty()) {
        let cand = join_win_path(sr, r"System32\WindowsPowerShell\v1.0\powershell.exe");
        if file_probe(&cand) {
            return TerminalTarget::PowerShellBlack(cand);
        }
    }
    TerminalTarget::PowerShellBlack("powershell.exe".to_string())
}

pub fn format_runas_start_process_cmd(exe: &str, black_ps_fallback: bool) -> String {
    let escaped = exe.replace('\'', "''");
    if black_ps_fallback {
        format!(
            "Start-Process '{escaped}' -Verb RunAs -ArgumentList '-NoExit','-Command','$Host.UI.RawUI.BackgroundColor=''Black'';$Host.UI.RawUI.ForegroundColor=''Gray'';Clear-Host'"
        )
    } else {
        format!("Start-Process '{escaped}' -Verb RunAs")
    }
}

#[allow(unused_macros)]
macro_rules! define_ui {
    () => {
mod win32_ui {
    use crate::fly_winx::*;
    use crate::apps_model::DOCK_ABOVE_GAP_DIP;
    use crate::flyout::{white, Cmd, Content, Ui, MARGIN};
    use crate::i18n::t;

    const ID_MAIN_BASE: u32 = 100;
    const ID_SUB_BASE: u32 = 200;
    const ID_CHIP_APPS: u32 = 301;
    const ID_CHIP_SETTINGS: u32 = 302;

    pub struct WinXFly {
        model: WinXModel,
        dock_anchor: (i32, i32, i32),
        dpi: f64,
        monitor: windows::Win32::Foundation::RECT,
        arke_installed: bool,
        winrust_taskmgr: Option<String>,
        winrust_disk: Option<String>,
        hover_id: Option<u32>,
    }

    impl WinXFly {
        pub fn new_dock_aligned(
            dock_plate_px: windows::Win32::Foundation::RECT,
            monitor_px: windows::Win32::Foundation::RECT,
            top_safe_px: i32,
            dpi: f64,
        ) -> Self {
            let s = if dpi.is_finite() && dpi > 0.5 { dpi as f32 } else { 1.0 };
            let dock_w_px = (dock_plate_px.right - dock_plate_px.left).max(1);
            let dock_w_dip = dock_w_px as f32 / s;
            let can_hibernate = winrust_common::power::can_hibernate();
            let model = WinXModel::new(dock_w_dip, can_hibernate);

            let total_w_px = (model.metrics.total_w * s).round() as i64;
            let dock_cx = (dock_plate_px.left as i64 + dock_plate_px.right as i64) / 2;
            let raw_left = (dock_cx - total_w_px / 2) as i32;
            let min_left = monitor_px.left + (8.0 * s).round() as i32;
            let max_left = (monitor_px.right - total_w_px as i32 - (8.0 * s).round() as i32).max(min_left);
            let left_px = if (model.metrics.total_w * s - dock_w_px as f32).abs() <= 1.5 {
                dock_plate_px.left
            } else {
                raw_left.clamp(min_left, max_left)
            };
            let gap_px = (DOCK_ABOVE_GAP_DIP * s).round() as i32;
            let bottom_px = dock_plate_px.top - gap_px;
            let safe_top = top_safe_px.max(monitor_px.top + (8.0 * s).round() as i32);

            let sibling_exe = |name: &str| -> Option<String> {
                let exe = std::env::current_exe().ok()?;
                let p = exe.parent()?.join(name);
                p.is_file().then(|| p.to_string_lossy().into_owned())
            };

            Self {
                model,
                dock_anchor: (left_px, bottom_px, safe_top),
                dpi,
                monitor: monitor_px,
                arke_installed: crate::winrust_adapter::resolve_installed_arke_exe().is_some(),
                winrust_taskmgr: sibling_exe("rtaskmgr-win32.exe"),
                winrust_disk: sibling_exe("rs-du.exe"),
                hover_id: None,
            }
        }

        fn path_exists_or_app_alias(path: &str) -> bool {
            let p = std::path::Path::new(path);
            if p.is_file() {
                return true;
            }
            // Windows Store App Execution Aliases (`WindowsApps\wt.exe`, `pwsh.exe`) are 0-byte
            // `IO_REPARSE_TAG_APPEXECLINK` reparse points where `is_file()` returns `false`.
            std::fs::symlink_metadata(p).is_ok_and(|m| !m.is_dir())
        }

        fn resolve_terminal_target() -> TerminalTarget {
            let lad = std::env::var("LOCALAPPDATA").ok();
            let pf = std::env::var("ProgramFiles").ok();
            let sr = std::env::var("SystemRoot").ok();
            let path = std::env::var("PATH").ok();
            resolve_terminal_target_with(
                lad.as_deref(),
                pf.as_deref(),
                sr.as_deref(),
                path.as_deref(),
                Self::path_exists_or_app_alias,
                |d| std::path::Path::new(d).is_dir(),
            )
        }

        fn resolve_powershell_helper() -> String {
            std::env::var_os("SystemRoot")
                .map(std::path::PathBuf::from)
                .map(|b| b.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
                .filter(|p| p.is_file())
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "powershell.exe".into())
        }

        fn dispatch_main(&self, item: WinXItem) -> Cmd {
            match item {
                WinXItem::InstalledApps => Cmd::Launch("ms-settings:appsfeatures".into()),
                WinXItem::PowerOptions => Cmd::Launch("ms-settings:powersleep".into()),
                WinXItem::EventViewer => Cmd::Launch("eventvwr.msc".into()),
                WinXItem::System => Cmd::Launch("ms-settings:about".into()),
                WinXItem::DeviceManager => Cmd::Launch("devmgmt.msc".into()),
                WinXItem::NetworkConnections => Cmd::Launch("ms-settings:network-status".into()),
                WinXItem::DiskManagement => Cmd::Launch("diskmgmt.msc".into()),
                WinXItem::ComputerManagement => Cmd::Launch("compmgmt.msc".into()),
                WinXItem::Terminal => {
                    crate::winrust_adapter::spawn_guarded("winx-term", || {
                        match Self::resolve_terminal_target() {
                            TerminalTarget::WindowsTerminal { exe, app_id } => {
                                // Directly check CreateProcessWithTokenW / CreateProcessW return status so
                                // App Execution Alias failures immediately fall back to `shell:AppsFolder\...!App`
                                // instead of getting silently swallowed by `runas /trustlevel:0x20000`.
                                let started = if crate::winrust_adapter::is_process_elevated() {
                                    crate::winrust_adapter::as_session_user_cmdline(
                                        &crate::winrust_adapter::quote_win_arg(&exe),
                                    )
                                } else {
                                    crate::winrust_adapter::spawn_unelevated_cmdline(&exe, None)
                                };
                                if !started {
                                    if let Some(aumid) = app_id {
                                        let _ = crate::winrust_adapter::launch_deelevated(aumid, None);
                                    }
                                }
                            }
                            TerminalTarget::PowerShell7(exe) => {
                                let _ = crate::winrust_adapter::launch_deelevated(&exe, None);
                            }
                            TerminalTarget::PowerShellBlack(exe) => {
                                let _ = crate::winrust_adapter::launch_deelevated(
                                    &exe,
                                    Some(POWERSHELL_BLACK_ARGS),
                                );
                            }
                        }
                    });
                    Cmd::Close
                }
                WinXItem::TerminalAdmin => {
                    crate::winrust_adapter::spawn_guarded("winx-term-admin", || {
                        use std::os::windows::process::CommandExt;
                        use std::process::{Command, Stdio};
                        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                        let target = Self::resolve_terminal_target();
                        let (exe, is_black_ps) = match &target {
                            TerminalTarget::WindowsTerminal { exe, .. } => (exe.as_str(), false),
                            TerminalTarget::PowerShell7(exe) => (exe.as_str(), false),
                            TerminalTarget::PowerShellBlack(exe) => (exe.as_str(), true),
                        };
                        if crate::winrust_adapter::is_process_elevated() {
                            let mut cmd = Command::new(exe);
                            if is_black_ps {
                                cmd.raw_arg(POWERSHELL_BLACK_ARGS);
                            }
                            if cmd
                                .stdin(Stdio::null())
                                .stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .spawn()
                                .is_ok()
                            {
                                return;
                            }
                        }
                        let ps = Self::resolve_powershell_helper();
                        let script = format_runas_start_process_cmd(exe, is_black_ps);
                        let _ = Command::new(ps)
                            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
                            .creation_flags(CREATE_NO_WINDOW)
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .spawn();
                    });
                    Cmd::Close
                }
                WinXItem::TaskManager => {
                    let target = self.winrust_taskmgr.clone().unwrap_or_else(|| "taskmgr.exe".into());
                    Cmd::Launch(target)
                }
                WinXItem::Settings => Cmd::Launch("ms-settings:".into()),
                WinXItem::FileExplorer => {
                    if let Some(arke) = crate::winrust_adapter::resolve_installed_arke_exe() {
                        Cmd::Launch(arke)
                    } else {
                        Cmd::Launch("shell:MyComputerFolder".into())
                    }
                }
                WinXItem::SearchSpotlight => Cmd::OpenSpotlight,
                WinXItem::RunDialog => Cmd::Launch("shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}".into()),
                WinXItem::ControlPanel => {
                    let target = std::env::var_os("SystemRoot")
                        .map(std::path::PathBuf::from)
                        .map(|b| b.join(r"System32\control.exe"))
                        .filter(|p| p.is_file())
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "control.exe".into());
                    Cmd::Launch(target)
                }
                WinXItem::DesktopToggle => {
                    winrust_common::desktop::toggle();
                    Cmd::Close
                }
            }
        }

        fn dispatch_power(&self, item: WinXPowerItem) -> Cmd {
            match item {
                WinXPowerItem::Lock => {
                    let _ = crate::winrust_adapter::lock_workstation_logged();
                }
                WinXPowerItem::SignOut => {
                    crate::winrust_adapter::spawn_guarded("winx-signout", || {
                        let _ = crate::winrust_adapter::run_hidden_system_helper("shutdown.exe", &["/l"]);
                    });
                }
                WinXPowerItem::Sleep => {
                    crate::winrust_adapter::spawn_guarded("winx-sleep", || {
                        let _ = crate::winrust_adapter::suspend_system();
                    });
                }
                WinXPowerItem::Hibernate => {
                    crate::winrust_adapter::spawn_guarded("winx-hibernate", || {
                        let _ = crate::winrust_adapter::run_hidden_system_helper("shutdown.exe", &["/h"]);
                    });
                }
                WinXPowerItem::Restart => {
                    crate::winrust_adapter::spawn_guarded("winx-restart", || {
                        let _ = crate::winrust_adapter::run_hidden_system_helper("shutdown.exe", &["/r", "/t", "0"]);
                    });
                }
                WinXPowerItem::ShutDown => {
                    crate::winrust_adapter::spawn_guarded("winx-shutdown", || {
                        let _ = crate::winrust_adapter::run_hidden_system_helper("shutdown.exe", &["/s", "/t", "0"]);
                    });
                }
            }
            Cmd::Close
        }

        fn to_cmd(&self, out: WinXOutcome) -> Cmd {
            match out {
                WinXOutcome::None | WinXOutcome::Redraw => Cmd::None,
                WinXOutcome::Close => Cmd::Close,
                WinXOutcome::ActivateMain(it) => self.dispatch_main(it),
                WinXOutcome::ActivatePower(p) => self.dispatch_power(p),
                WinXOutcome::OpenAppsList => Cmd::OpenLaunchpad,
                WinXOutcome::OpenMacDockSettings => Cmd::Settings,
            }
        }

        fn draw_main_icon(ui: &mut Ui, item: WinXItem, x: f32, y: f32, active: bool) {
            let fg = if active { white(0xFF) } else { (0xF5, 0xF5, 0xF7, 0xF2) };
            let cx = x + 17.0;
            let cy = y + 13.5;
            match item {
                WinXItem::InstalledApps => {
                    ui.outline(x + 10.0, y + 6.5, 6.0, 6.0, 1.4, 1.35, fg);
                    ui.outline(x + 18.0, y + 6.5, 6.0, 6.0, 1.4, 1.35, fg);
                    ui.outline(x + 10.0, y + 14.5, 6.0, 6.0, 1.4, 1.35, fg);
                    let accent = if active { white(0xFF) } else { (0x8A, 0xC4, 0xFF, 0xFF) };
                    ui.fill(x + 18.0, y + 14.5, 6.0, 6.0, 1.4, accent);
                }
                WinXItem::PowerOptions => {
                    ui.line(x + 18.0, y + 5.8, x + 12.5, y + 14.0, 1.45, fg);
                    ui.line(x + 12.5, y + 14.0, x + 17.5, y + 14.0, 1.45, fg);
                    ui.line(x + 17.5, y + 14.0, x + 15.5, y + 21.2, 1.45, fg);
                }
                WinXItem::EventViewer => {
                    ui.outline(x + 10.0, y + 6.5, 14.0, 14.0, 2.5, 1.35, fg);
                    ui.line(x + 13.0, y + 10.8, x + 21.0, y + 10.8, 1.3, fg);
                    ui.line(x + 13.0, y + 14.8, x + 18.5, y + 14.8, 1.3, fg);
                }
                WinXItem::System => {
                    ui.outline(x + 9.5, y + 6.5, 15.0, 10.5, 2.0, 1.35, fg);
                    ui.line(x + 13.0, y + 20.3, x + 21.0, y + 20.3, 1.4, fg);
                }
                WinXItem::DeviceManager => {
                    ui.outline(x + 11.0, y + 7.5, 12.0, 12.0, 2.0, 1.35, fg);
                    for d in [14.0, 20.0] {
                        ui.line(x + d, y + 5.2, x + d, y + 7.5, 1.25, fg);
                        ui.line(x + d, y + 19.5, x + d, y + 21.8, 1.25, fg);
                    }
                    for d in [10.5, 16.5] {
                        ui.line(x + 8.7, y + d, x + 11.0, y + d, 1.25, fg);
                        ui.line(x + 23.0, y + d, x + 25.3, y + d, 1.25, fg);
                    }
                }
                WinXItem::NetworkConnections => {
                    ui.outline(cx - 6.8, cy - 6.8, 13.6, 13.6, 6.8, 1.35, fg);
                    ui.outline(cx - 3.2, cy - 6.8, 6.4, 13.6, 3.2, 1.15, fg);
                    ui.line(cx - 6.4, cy, cx + 6.4, cy, 1.15, fg);
                }
                WinXItem::DiskManagement => {
                    ui.outline(x + 10.5, y + 7.0, 13.0, 5.5, 2.7, 1.35, fg);
                    ui.outline(x + 10.5, y + 7.0, 13.0, 13.2, 3.5, 1.35, fg);
                }
                WinXItem::ComputerManagement => {
                    ui.outline(x + 9.5, y + 7.0, 15.0, 13.0, 2.0, 1.35, fg);
                    ui.line(x + 12.8, y + 16.0, x + 15.5, y + 12.5, 1.35, fg);
                    ui.line(x + 15.5, y + 12.5, x + 18.0, y + 14.5, 1.35, fg);
                    ui.line(x + 18.0, y + 14.5, x + 21.0, y + 10.5, 1.35, fg);
                }
                WinXItem::Terminal => {
                    ui.outline(x + 9.5, y + 6.5, 15.0, 13.0, 2.5, 1.35, fg);
                    ui.line(x + 12.5, y + 10.8, x + 15.2, y + 13.0, 1.4, fg);
                    ui.line(x + 15.2, y + 13.0, x + 12.5, y + 15.2, 1.4, fg);
                    ui.line(x + 16.8, y + 15.3, x + 20.5, y + 15.3, 1.4, fg);
                }
                WinXItem::TerminalAdmin => {
                    ui.outline(x + 9.5, y + 6.5, 15.0, 13.0, 2.5, 1.35, fg);
                    let gold = if active { white(0xFF) } else { (0xFF, 0xD6, 0x0A, 0xFF) };
                    ui.line(x + 12.5, y + 10.8, x + 15.4, y + 13.0, 1.5, gold);
                    ui.line(x + 15.4, y + 13.0, x + 12.5, y + 15.2, 1.5, gold);
                    ui.line(x + 16.8, y + 15.3, x + 20.5, y + 15.3, 1.4, gold);
                }
                WinXItem::TaskManager => {
                    ui.outline(x + 9.5, y + 6.5, 15.0, 13.0, 2.5, 1.35, fg);
                    let grn = if active { white(0xFF) } else { (0x7B, 0xF0, 0x9B, 0xFF) };
                    ui.line(x + 11.5, y + 14.0, x + 14.3, y + 14.0, 1.4, grn);
                    ui.line(x + 14.3, y + 14.0, x + 16.0, y + 10.0, 1.4, grn);
                    ui.line(x + 16.0, y + 10.0, x + 18.0, y + 16.8, 1.4, grn);
                    ui.line(x + 18.0, y + 16.8, x + 19.8, y + 12.8, 1.4, grn);
                    ui.line(x + 19.8, y + 12.8, x + 22.3, y + 12.8, 1.4, grn);
                }
                WinXItem::Settings => {
                    ui.outline(cx - 5.5, cy - 5.5, 11.0, 11.0, 5.5, 1.4, fg);
                    ui.circle(cx, cy, 1.9, fg);
                }
                WinXItem::FileExplorer => {
                    ui.outline(x + 10.0, y + 8.5, 14.0, 11.2, 2.0, 1.4, fg);
                    ui.line(x + 11.0, y + 7.5, x + 16.0, y + 7.5, 1.5, fg);
                }
                WinXItem::SearchSpotlight => {
                    ui.outline(x + 10.8, y + 7.3, 10.0, 10.0, 5.0, 1.4, fg);
                    ui.line(x + 19.3, y + 15.8, x + 23.3, y + 19.8, 1.5, fg);
                }
                WinXItem::RunDialog => {
                    ui.outline(x + 9.5, y + 7.5, 15.0, 12.0, 2.5, 1.35, fg);
                    ui.line(x + 14.2, y + 11.3, x + 18.4, y + 13.5, 1.45, fg);
                    ui.line(x + 18.4, y + 13.5, x + 14.2, y + 15.7, 1.45, fg);
                    ui.line(x + 14.2, y + 11.3, x + 14.2, y + 15.7, 1.45, fg);
                }
                WinXItem::ControlPanel => {
                    ui.outline(x + 9.5, y + 7.0, 15.0, 13.0, 2.2, 1.35, fg);
                    ui.line(x + 12.2, y + 11.2, x + 21.8, y + 11.2, 1.25, fg);
                    let accent = if active { white(0xFF) } else { (0x8A, 0xC4, 0xFF, 0xFF) };
                    ui.circle(x + 15.2, y + 11.2, 1.7, accent);
                    ui.line(x + 12.2, y + 15.8, x + 21.8, y + 15.8, 1.25, fg);
                    ui.circle(x + 19.0, y + 15.8, 1.7, fg);
                }
                WinXItem::DesktopToggle => {
                    ui.outline(x + 9.5, y + 7.5, 15.0, 12.0, 2.2, 1.35, fg);
                    ui.line(x + 10.2, y + 16.3, x + 23.8, y + 16.3, 1.2, fg);
                }
            }
        }

        fn draw_power_icon(ui: &mut Ui, item: WinXPowerItem, x: f32, y: f32, active: bool) {
            let fg = if active {
                white(0xFF)
            } else if item.is_danger() {
                (0xFF, 0x69, 0x61, 0xFF)
            } else {
                (0xF5, 0xF5, 0xF7, 0xF2)
            };
            match item {
                WinXPowerItem::Lock => {
                    ui.outline(x + 9.0, y + 12.0, 11.0, 8.5, 2.0, 1.35, fg);
                    ui.outline(x + 11.5, y + 7.5, 6.0, 6.0, 3.0, 1.35, fg);
                }
                WinXPowerItem::SignOut => {
                    ui.line(x + 9.5, y + 8.5, x + 14.5, y + 8.5, 1.35, fg);
                    ui.line(x + 9.5, y + 8.5, x + 9.5, y + 19.5, 1.35, fg);
                    ui.line(x + 9.5, y + 19.5, x + 14.5, y + 19.5, 1.35, fg);
                    ui.line(x + 13.5, y + 14.0, x + 20.5, y + 14.0, 1.4, fg);
                    ui.line(x + 17.8, y + 11.3, x + 20.5, y + 14.0, 1.4, fg);
                    ui.line(x + 17.8, y + 16.7, x + 20.5, y + 14.0, 1.4, fg);
                }
                WinXPowerItem::Sleep => {
                    ui.outline(x + 9.5, y + 8.8, 10.2, 10.2, 5.1, 1.4, fg);
                    ui.circle(x + 16.5, y + 12.0, 2.2, (0x1C, 0x1C, 0x22, 0x99));
                }
                WinXPowerItem::Hibernate => {
                    ui.outline(x + 9.2, y + 8.8, 10.6, 10.6, 5.3, 1.35, fg);
                    ui.circle(x + 14.5, y + 14.1, 1.8, fg);
                }
                WinXPowerItem::Restart => {
                    ui.outline(x + 9.2, y + 8.8, 10.6, 10.6, 5.3, 1.35, fg);
                    ui.line(x + 19.5, y + 8.6, x + 19.5, y + 12.2, 1.4, fg);
                    ui.line(x + 16.2, y + 12.2, x + 19.5, y + 12.2, 1.4, fg);
                }
                WinXPowerItem::ShutDown => {
                    ui.outline(x + 9.3, y + 9.5, 10.4, 10.4, 5.2, 1.45, fg);
                    ui.line(x + 14.5, y + 7.6, x + 14.5, y + 13.5, 1.55, fg);
                }
            }
        }

        fn draw_keycap(ui: &mut Ui, x: f32, y: f32, ch: char, active: bool, danger: bool) {
            let (bg, fg) = if active {
                (white(0x3D), white(0xFF))
            } else if danger {
                ((0xFF, 0x45, 0x3A, 0x38), (0xFF, 0xB4, 0xAE, 0xFF))
            } else {
                (white(0x1A), white(0xB8))
            };
            ui.fill(x, y, 20.0, 18.0, 4.5, bg);
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            let tw = ui.text_w(s, 10.5, 600);
            ui.text_mid(x + (20.0 - tw) * 0.5, y + 9.0, s, 10.5, 600, fg, 0.0);
        }

        fn draw_pill(
            ui: &mut Ui,
            right_x: f32,
            y: f32,
            label: &str,
            bg: (u8, u8, u8, u8),
            border: Option<(u8, u8, u8, u8)>,
            fg: (u8, u8, u8, u8),
        ) -> f32 {
            let tw = ui.text_w(label, 9.5, 600);
            let pw = (tw + 14.0).max(44.0);
            let px = right_x - pw;
            ui.fill(px, y, pw, 16.0, 8.0, bg);
            if let Some(bd) = border {
                ui.outline(px, y, pw, 16.0, 8.0, 0.8, bd);
            }
            ui.text_mid(px + (pw - tw) * 0.5, y + 8.0, label, 9.5, 600, fg, 0.0);
            px
        }
    }

    impl Content for WinXFly {
        fn width(&self) -> f32 {
            self.model.metrics.total_w + 2.0 * MARGIN
        }

        fn padding(&self) -> (f32, f32) {
            (0.0, 0.0)
        }

        fn glass(&self) -> Option<f32> {
            Some(self.model.metrics.main_h)
        }

        fn centered_work_area(&self) -> Option<(windows::Win32::Foundation::RECT, f64)> {
            Some((self.monitor, self.dpi))
        }

        fn dock_aligned_rect(&self) -> Option<(i32, i32, i32)> {
            Some(self.dock_anchor)
        }

        fn glass_radius(&self) -> f32 {
            WINX_RADIUS_DIP
        }

        fn glass_cards(&self) -> Option<Vec<(f32, f32, f32, f32, f32)>> {
            Some(self.model.metrics.cards())
        }

        fn outside_cards(&self, p: (f32, f32)) -> bool {
            !self.model.metrics.contains_point(p.0, p.1)
        }

        fn redraw_on_move(&self) -> bool {
            false
        }

        fn draw(&mut self, ui: &mut Ui) -> f32 {
            let (mx, sx, sy) = self.model.metrics.card_positions();
            let mw = self.model.metrics.main_w;

            // 1. Header Bar (`Quick Link · Power User` + `[⊞ Win] + [X]`)
            let hx = mx + 14.0;
            let ql_w = ui.text_mid(hx + 4.0, 21.0, "Quick Link", 12.0, 700, (0xF5, 0xF5, 0xF7, 0xFF), 130.0);
            ui.text_mid(hx + 10.0 + ql_w, 21.0, "· Power User", 11.0, 400, white(0x94), 100.0);

            let kx = mx + mw - 14.0 - 83.0;
            ui.fill(kx, 11.5, 46.0, 20.0, 5.0, white(0x24));
            ui.outline(kx, 11.5, 46.0, 20.0, 5.0, 1.0, white(0x38));
            for (dx, dy) in [(0.0, 0.0), (4.6, 0.0), (0.0, 4.6), (4.6, 4.6)] {
                ui.fill(kx + 7.0 + dx, 17.0 + dy, 3.6, 3.6, 0.4, (0xF5, 0xF5, 0xF7, 0xFF));
            }
            ui.text_mid(kx + 20.0, 21.5, "Win", 10.5, 600, (0xF5, 0xF5, 0xF7, 0xFF), 24.0);
            ui.text_mid(kx + 50.0, 21.5, "+", 10.5, 400, white(0xA6), 10.0);
            ui.fill(kx + 61.0, 11.5, 22.0, 20.0, 5.0, white(0x24));
            ui.outline(kx + 61.0, 11.5, 22.0, 20.0, 5.0, 1.0, white(0x38));
            let xw = ui.text_w("X", 10.5, 700);
            ui.text_mid(kx + 61.0 + (22.0 - xw) * 0.5, 21.5, "X", 10.5, 700, (0xF5, 0xF5, 0xF7, 0xFF), 0.0);

            ui.fill(mx + 14.0, 38.0, mw - 28.0, 1.0, 0.0, white(0x24));

            // 2. Main Panel 17 Rows (Sections 1, 2, 3 matching `win-x-quicklink-mockup.svg`)
            let row_ys: [f32; 17] = [
                43.0, 71.0, 99.0, 127.0, 155.0, 183.0, 211.0, 239.0, // Section 1 (8)
                276.0, 304.0, 332.0, 360.0, 388.0, 416.0, 444.0, // Section 2 (7)
                481.0, 510.0, // Section 3 (2)
            ];
            let row_x = mx + 10.0;
            let row_w = mw - 20.0;

            for (idx, (&item, &ry)) in WinXItem::ALL.iter().zip(row_ys.iter()).enumerate() {
                let id = ID_MAIN_BASE + idx as u32;
                let hov = ui.hit(id, row_x + 2.0, ry, row_w - 4.0, 27.0);
                let kb_sel = self.model.main_sel == Some(idx) && self.model.sub_sel.is_none();
                let active = hov || kb_sel;

                if active {
                    ui.fill(row_x + 2.0, ry, row_w - 4.0, 27.0, 8.0, (0x0A, 0x84, 0xFF, 0xFF));
                }

                Self::draw_main_icon(ui, item, row_x, ry, active);

                let keycap_x = row_x + row_w - 28.0;
                Self::draw_keycap(ui, keycap_x, ry + 4.5, item.mnemonic(), active, false);

                let mut right_bound = keycap_x - 8.0;
                if let Some(sc) = item.shortcut_hint() {
                    let sw = ui.text_w(sc, 10.5, 400);
                    let sc_col = if active { white(0xE6) } else { white(0x94) };
                    ui.text_mid(right_bound - sw, ry + 13.5, sc, 10.5, 400, sc_col, 0.0);
                    right_bound -= sw + 8.0;
                }

                match item {
                    WinXItem::DiskManagement if self.winrust_disk.is_some() => {
                        right_bound = Self::draw_pill(
                            ui,
                            right_bound,
                            ry + 5.5,
                            "WinRust Disk",
                            if active { white(0x38) } else { white(0x1F) },
                            (!active).then_some(white(0x33)),
                            if active { white(0xFF) } else { (0xCF, 0xE6, 0xFF, 0xFF) },
                        ) - 6.0;
                    }
                    WinXItem::TerminalAdmin => {
                        right_bound = Self::draw_pill(
                            ui,
                            right_bound,
                            ry + 5.5,
                            "ADMIN",
                            if active { white(0x38) } else { (0xFF, 0xD6, 0x0A, 0x2E) },
                            (!active).then_some((0xFF, 0xD6, 0x0A, 0x73)),
                            if active { white(0xFF) } else { (0xFF, 0xE6, 0x6D, 0xFF) },
                        ) - 6.0;
                    }
                    WinXItem::TaskManager if self.winrust_taskmgr.is_some() => {
                        right_bound = Self::draw_pill(
                            ui,
                            right_bound,
                            ry + 5.5,
                            "WinRust",
                            if active { white(0x38) } else { (0x30, 0xD1, 0x58, 0x2E) },
                            (!active).then_some((0x30, 0xD1, 0x58, 0x73)),
                            if active { white(0xFF) } else { (0x9B, 0xF5, 0xB4, 0xFF) },
                        ) - 6.0;
                    }
                    WinXItem::FileExplorer if self.arke_installed => {
                        right_bound = Self::draw_pill(
                            ui,
                            right_bound,
                            ry + 5.5,
                            "Arke",
                            if active { white(0x38) } else { (0x0A, 0x84, 0xFF, 0x33) },
                            (!active).then_some((0x8A, 0xC4, 0xFF, 0x66)),
                            white(0xFF),
                        ) - 6.0;
                    }
                    _ => {}
                }

                let lbl = t(item.label());
                let max_lbl_w = (right_bound - (row_x + 36.0)).max(60.0);
                let weight = if active { 600 } else { 500 };
                let col = if active { white(0xFF) } else { (0xF5, 0xF5, 0xF7, 0xFF) };
                ui.text_mid(row_x + 36.0, ry + 13.5, lbl, 12.5, weight, col, max_lbl_w);
            }

            // Section dividers
            for dy in [271.0, 476.0, 543.0] {
                ui.fill(mx + 14.0, dy, mw - 28.0, 1.0, 0.0, white(0x24));
            }

            // 3. Footer Quick Chips (`Apps List (Win)` & `MacDock Settings…`)
            let chip_gap = 8.0;
            let chips_x = mx + 12.0;
            let chips_w = mw - 24.0;
            let chip1_w = ((chips_w - chip_gap) * 0.49).round();
            let chip2_w = chips_w - chip_gap - chip1_w;
            let cy = 552.0;

            let hov_apps = ui.hit(ID_CHIP_APPS, chips_x, cy, chip1_w, 32.0);
            ui.fill(chips_x, cy, chip1_w, 32.0, 9.0, if hov_apps { white(0x2E) } else { white(0x1F) });
            ui.outline(chips_x, cy, chip1_w, 32.0, 9.0, 1.0, white(0x2E));
            let c1_lbl = "Apps List (Win)";
            let c1_tw = ui.text_w(c1_lbl, 11.5, 600);
            ui.text_mid(chips_x + (chip1_w - c1_tw) * 0.5, cy + 16.0, c1_lbl, 11.5, 600, (0xF5, 0xF5, 0xF7, 0xFF), chip1_w - 8.0);

            let chip2_x = chips_x + chip1_w + chip_gap;
            let hov_set = ui.hit(ID_CHIP_SETTINGS, chip2_x, cy, chip2_w, 32.0);
            ui.fill(chip2_x, cy, chip2_w, 32.0, 9.0, if hov_set { white(0x2E) } else { white(0x1F) });
            ui.outline(chip2_x, cy, chip2_w, 32.0, 9.0, 1.0, white(0x2E));
            let c2_lbl = t("MacDock Settings…");
            let c2_tw = ui.text_w(c2_lbl, 11.5, 600).min(chip2_w - 8.0);
            ui.text_mid(chip2_x + (chip2_w - c2_tw) * 0.5, cy + 16.0, c2_lbl, 11.5, 600, (0x8A, 0xC4, 0xFF, 0xFF), chip2_w - 8.0);

            let cap = if self.arke_installed {
                "Press key (e.g. Win+X, E -> Arke · P -> Control Panel)"
            } else {
                "Press key (e.g. Win+X, E -> Files · P -> Control Panel)"
            };
            let cap_w = ui.text_w(cap, 9.8, 400).min(mw - 20.0);
            ui.text_mid(mx + (mw - cap_w) * 0.5, 604.0, cap, 9.8, 400, white(0x8C), mw - 20.0);

            // 4. Fixed Right-Hand Power Panel (always visible, rata bawah y=main_h, flush right w/ Dock)
            let sw = self.model.metrics.sub_w;
            let mut py = sy + 10.0;
            for (pidx, &pitem) in self.model.power_items.iter().enumerate() {
                if pitem == WinXPowerItem::Restart {
                    ui.fill(sx + 14.0, py + 2.0, sw - 28.0, 1.0, 0.0, white(0x24));
                    py += 10.0;
                }
                let pid = ID_SUB_BASE + pidx as u32;
                let phov = ui.hit(pid, sx + 8.0, py, sw - 16.0, 27.0);
                let pkb = self.model.sub_sel == Some(pidx);
                let pactive = phov || pkb;
                if pactive {
                    let fill = if pitem.is_danger() {
                        (0xD9, 0x2B, 0x22, 0xE6)
                    } else {
                        (0x0A, 0x84, 0xFF, 0xFF)
                    };
                    ui.fill(sx + 8.0, py, sw - 16.0, 27.0, 8.0, fill);
                }
                Self::draw_power_icon(ui, pitem, sx + 10.0, py, pactive);
                let pkx = sx + sw - 34.0;
                Self::draw_keycap(ui, pkx, py + 4.5, pitem.mnemonic(), pactive, pitem.is_danger());

                if pitem == WinXPowerItem::Lock {
                    let lw = ui.text_w("Win+L", 10.5, 400);
                    ui.text_mid(pkx - 8.0 - lw, py + 13.5, "Win+L", 10.5, 400, if pactive { white(0xE6) } else { white(0x8C) }, 0.0);
                }

                let pcol = if pactive {
                    white(0xFF)
                } else if pitem.is_danger() {
                    (0xFF, 0x69, 0x61, 0xFF)
                } else {
                    (0xF5, 0xF5, 0xF7, 0xFF)
                };
                let pweight = if pactive || pitem.is_danger() { 600 } else { 500 };
                ui.text_mid(sx + 40.0, py + 13.5, t(pitem.label()), 12.5, pweight, pcol, sw - 84.0);
                py += 30.0;
            }

            self.model.metrics.main_h
        }

        fn hover(&mut self, id: Option<u32>) {
            self.hover_id = id;
            if let Some(id) = id {
                if let Some(idx) = id.checked_sub(ID_MAIN_BASE).map(|v| v as usize).filter(|&i| i < WinXItem::ALL.len()) {
                    self.model.main_sel = Some(idx);
                    self.model.sub_sel = None;
                } else if let Some(pidx) = id.checked_sub(ID_SUB_BASE).map(|v| v as usize).filter(|&i| i < self.model.power_items.len()) {
                    self.model.sub_sel = Some(pidx);
                }
            }
        }

        fn click(&mut self, id: u32, _fx: f32) -> Cmd {
            if id == ID_CHIP_APPS {
                return Cmd::OpenLaunchpad;
            }
            if id == ID_CHIP_SETTINGS {
                return Cmd::Settings;
            }
            if let Some(idx) = id.checked_sub(ID_MAIN_BASE).map(|v| v as usize).filter(|&i| i < WinXItem::ALL.len()) {
                return self.dispatch_main(WinXItem::ALL[idx]);
            }
            if let Some(pidx) = id.checked_sub(ID_SUB_BASE).map(|v| v as usize).filter(|&i| i < self.model.power_items.len()) {
                return self.dispatch_power(self.model.power_items[pidx]);
            }
            Cmd::None
        }

        fn char(&mut self, c: char) -> Cmd {
            let out = self.model.handle_char(c);
            self.to_cmd(out)
        }

        fn key(&mut self, vk: u32) -> Cmd {
            let out = self.model.handle_key(vk);
            self.to_cmd(out)
        }

        fn escape(&mut self) -> Cmd {
            let out = self.model.handle_escape();
            self.to_cmd(out)
        }
    }
}

pub use win32_ui::WinXFly;
    };
}

#[allow(unused_imports)]
pub(crate) use define_ui;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn winx_fixed_two_panel_layout_aligns_1_to_1_with_dock() {
        let m = WinXLayoutMetrics::compute(568.0, true);
        assert_eq!(m.total_w, 568.0);
        assert_eq!(m.main_w, 326.0);
        assert_eq!(m.sub_w, 234.0);
        assert_eq!(m.main_h, 622.0);
        assert_eq!(m.sub_h, 206.0);

        // Fixed 2-card layout: main left == 0.0 (Dock left), sub right == 568.0 (Dock right), sub bottom == 622.0 (rata bawah).
        let (mx, sx, sy) = m.card_positions();
        assert_eq!(mx, 0.0);
        assert_eq!(sx, 334.0);
        assert_eq!(sx + m.sub_w, 568.0);
        assert_eq!(sy + m.sub_h, m.main_h);
        assert_eq!(m.cards().len(), 2);

        // Outside-cards click check (transparent 8 DIP gap & empty region above fixed right power card).
        assert!(!m.contains_point(330.0, 700.0));
        assert!(!m.contains_point(450.0, 200.0));
        assert!(m.contains_point(100.0, 200.0));
        assert!(m.contains_point(450.0, 500.0));
    }

    #[test]
    fn winx_control_panel_replaces_shutdown_row_and_fixed_power_mnemonics_work() {
        assert_eq!(WinXItem::ALL[15], WinXItem::ControlPanel);
        assert_eq!(WinXItem::ControlPanel.label(), "Control Panel");
        assert_eq!(WinXItem::ControlPanel.mnemonic(), 'P');

        let mut model = WinXModel::new(568.0, true);
        assert_eq!(model.handle_char('e'), WinXOutcome::ActivateMain(WinXItem::FileExplorer));
        assert_eq!(model.handle_char('t'), WinXOutcome::ActivateMain(WinXItem::TaskManager));
        assert_eq!(model.handle_char('k'), WinXOutcome::ActivateMain(WinXItem::DiskManagement));
        assert_eq!(model.handle_char('s'), WinXOutcome::ActivateMain(WinXItem::SearchSpotlight));
        assert_eq!(model.handle_char('p'), WinXOutcome::ActivateMain(WinXItem::ControlPanel));
        assert_eq!(model.handle_char('c'), WinXOutcome::ActivateMain(WinXItem::ControlPanel));
        assert_eq!(model.handle_char('d'), WinXOutcome::ActivateMain(WinXItem::DesktopToggle));
        assert_eq!(model.handle_char('l'), WinXOutcome::ActivatePower(WinXPowerItem::Lock));
        assert_eq!(model.handle_char('h'), WinXOutcome::ActivatePower(WinXPowerItem::Hibernate));

        // Arrow Right / `U` moves focus into the fixed Power panel; Arrow Left moves back; Escape closes immediately.
        assert_eq!(model.handle_key(WinXModel::VK_RIGHT), WinXOutcome::Redraw);
        assert_eq!(model.sub_sel, Some(0));
        assert_eq!(model.handle_char('u'), WinXOutcome::ActivatePower(WinXPowerItem::ShutDown));
        assert_eq!(model.handle_char('r'), WinXOutcome::ActivatePower(WinXPowerItem::Restart));
        assert_eq!(model.handle_char('s'), WinXOutcome::ActivatePower(WinXPowerItem::Sleep));
        assert_eq!(model.handle_char('i'), WinXOutcome::ActivatePower(WinXPowerItem::SignOut));
        assert_eq!(model.handle_key(WinXModel::VK_LEFT), WinXOutcome::Redraw);
        assert_eq!(model.sub_sel, None);
        assert_eq!(model.handle_escape(), WinXOutcome::Close);
    }

    #[test]
    fn winx_terminal_resolver_prefers_windows_terminal_alias_then_pwsh_then_black_powershell() {
        let lad = Some(r"C:\Users\inok\AppData\Local");
        let pf = Some(r"C:\Program Files");
        let sr = Some(r"C:\Windows");

        // 1. Standard Windows 11 App Execution Alias (`WindowsApps\wt.exe`) wins even when pwsh & powershell exist.
        let t1 = resolve_terminal_target_with(
            lad,
            pf,
            sr,
            None,
            |p| p.eq_ignore_ascii_case(r"C:\Users\inok\AppData\Local\Microsoft\WindowsApps\wt.exe"),
            |_| false,
        );
        assert_eq!(
            t1,
            TerminalTarget::WindowsTerminal {
                exe: r"C:\Users\inok\AppData\Local\Microsoft\WindowsApps\wt.exe".into(),
                app_id: Some(WT_STABLE_APP_ID),
            }
        );

        // 2. Package-qualified alias works when global `wt.exe` alias is disabled.
        let t2 = resolve_terminal_target_with(
            lad,
            pf,
            sr,
            None,
            |p| p.eq_ignore_ascii_case(r"C:\Users\inok\AppData\Local\Microsoft\WindowsApps\Microsoft.WindowsTerminal_8wekyb3d8bbwe\wt.exe"),
            |_| false,
        );
        assert_eq!(
            t2,
            TerminalTarget::WindowsTerminal {
                exe: r"C:\Users\inok\AppData\Local\Microsoft\WindowsApps\Microsoft.WindowsTerminal_8wekyb3d8bbwe\wt.exe".into(),
                app_id: Some(WT_STABLE_APP_ID),
            }
        );

        // 3. Installed MSIX package directory fallback when all aliases are turned off.
        let t3 = resolve_terminal_target_with(
            lad,
            pf,
            sr,
            None,
            |_| false,
            |d| d.eq_ignore_ascii_case(r"C:\Users\inok\AppData\Local\Packages\Microsoft.WindowsTerminal_8wekyb3d8bbwe"),
        );
        assert_eq!(
            t3,
            TerminalTarget::WindowsTerminal {
                exe: "wt.exe".into(),
                app_id: Some(WT_STABLE_APP_ID),
            }
        );

        // 4. PowerShell 7 (`pwsh.exe`) fallback when Windows Terminal is not installed.
        let t4 = resolve_terminal_target_with(
            lad,
            pf,
            sr,
            None,
            |p| p.eq_ignore_ascii_case(r"C:\Program Files\PowerShell\7\pwsh.exe"),
            |_| false,
        );
        assert_eq!(t4, TerminalTarget::PowerShell7(r"C:\Program Files\PowerShell\7\pwsh.exe".into()));

        // 5. Last-resort fallback: Windows PowerShell 5.1 with black console theme.
        let t5 = resolve_terminal_target_with(
            lad,
            pf,
            sr,
            None,
            |p| p.eq_ignore_ascii_case(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
            |_| false,
        );
        assert_eq!(
            t5,
            TerminalTarget::PowerShellBlack(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe".into())
        );

        // 6. RunAs PowerShell helper escapes single quotes cleanly.
        assert_eq!(
            format_runas_start_process_cmd(r"C:\Users\O'Neil\wt.exe", false),
            r"Start-Process 'C:\Users\O''Neil\wt.exe' -Verb RunAs"
        );
        assert!(format_runas_start_process_cmd("powershell.exe", true).contains("BackgroundColor=''Black''"));
    }
}
