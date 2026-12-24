//! The grouped vertical `Apps` window (`R1`, `DSG4-M10`–`DSG4-M13`): a floating Liquid Glass panel
//! displaying `Recent` (at most `cols`, single row) followed by non-empty canonical Windows-native
//! categories with all icons directly visible under inline headers. Scrolls vertically (wheel or
//! two fingers); type to search, arrows and Enter to launch, right-click for the inline context
//! menu (`Open` / `Keep in Dock`). Pure-Rust layout and classification live in `crate::apps_model`.
//!
//! High Contrast note: `flyout.rs` builds its screen capture + blur asynchronously off the UI
//! thread (0 ms UI `BitBlt+CAPTUREBLT` wait) and paints the outer `13.0 DIP` drop shadow in
//! `glass_body`; `Apps::draw` covers the panel interior with an opaque High Contrast surface,
//! disables edge fades, and strokes the `1.5 DIP` HC border.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::Instant;

use crate::apps_model::{
    app_index_of, build_layout, cell_xy, compute_dock_aligned_metrics, compute_window_metrics_px,
    default_window_metrics, ensure_visible, locate_cell, move_selection, move_selection_by_y,
    step_escape, visible_section_range, AppMeta, EscapeOutcome, GroupedLayout, NavDir, Section,
    WindowMetrics, DOCK_ABOVE_GAP_DIP, SEARCH_ROW_H_DIP,
};
use crate::flyout::{rgba4, white, Cmd, Content, Ui, GLASS_R, MARGIN};
use crate::i18n::t;
use crate::launchpad::{
    ease_out, rank, refresh, App, BLINK_MS, CATALOG, CATALOG_FOLDERS, NOTIFY, RESULTS_IN_MS,
};
use crate::visual_tokens::{
    APPS_LIST_Y_DIP, APPS_SECTION_HEADER_H_DIP, COLOR_APPS_COUNT_DARK, COLOR_APPS_COUNT_LIGHT,
    COLOR_APPS_EMPTY_DARK, COLOR_APPS_EMPTY_LIGHT, COLOR_APPS_FOCUS_FILL_DARK,
    COLOR_APPS_FOCUS_FILL_LIGHT, COLOR_APPS_FOCUS_RING_DARK, COLOR_APPS_FOCUS_RING_LIGHT,
    COLOR_APPS_GLASS_DARK, COLOR_APPS_GLASS_LIGHT, COLOR_HC_DARK_BG, COLOR_HC_DARK_BORDER,
    COLOR_HC_DARK_FG, COLOR_HC_DARK_FOCUS, COLOR_HC_LIGHT_BG, COLOR_HC_LIGHT_BORDER,
    COLOR_HC_LIGHT_FG, COLOR_HC_LIGHT_FOCUS, COLOR_INK_LIGHT_PRIMARY, COLOR_WIN10_FALLBACK_DARK,
    COLOR_WIN10_FALLBACK_LIGHT, COLOR_WIN10_HAIRLINE_DARK, COLOR_WIN10_HAIRLINE_LIGHT,
    COLOR_WIN10_MUTED_DARK, COLOR_WIN10_MUTED_LIGHT, FOCUS_RING_WIDTH_DIP, HC_BORDER_WIDTH_DIP,
    HC_FOCUS_RING_WIDTH_DIP,
};

/// Where the apps opened from here are remembered, newest first.
fn recents_path() -> String {
    format!("{}\\apps_recent.txt", crate::config::dir())
}

pub(crate) fn load_recents() -> Vec<String> {
    std::fs::read_to_string(recents_path()).map(|s| s.lines().filter(|l| !l.is_empty()).map(String::from).collect()).unwrap_or_default()
}

pub(crate) fn remember(spec: &str) {
    let mut r = load_recents();
    r.retain(|s| s != spec);
    r.insert(0, spec.to_string());
    r.truncate(14);
    let _ = std::fs::create_dir_all(crate::config::dir());
    let _ = std::fs::write(recents_path(), r.join("\n"));
}

// Micro-geometry & color constants tagged with `dsg4_sa1-design-tokens.json` v3.0.0 paths.
const PAD: (f32, f32) = (16.0, 12.0); // component.apps_window.pad_{x,y}_dip
const HEAD_LINE: f32 = 31.0; // component.apps_window.head_line_y_dip
const LIST_Y: f32 = APPS_LIST_Y_DIP; // component.apps_window.list_y_dip (40.0)
const CELL_H: f32 = 88.0; // component.apps_window.cell_h_dip
const ICON: f32 = 46.0; // component.apps_window.icon_dip
const LABEL_SIZE: f32 = 14.0; // component.apps_window.label_size_dip
const SEARCH_ROW_ICON: f32 = 28.0;
const SEARCH_ROW_LABEL_SIZE: f32 = 13.5;
const SEARCH_ROW_R: f32 = 8.0;
const SECTION_HEADER_SIZE: f32 = 13.0; // component.apps_window.section_header_size_dip
const SECTION_COUNT_SIZE: f32 = 11.5; // component.apps_window.section_count_size_dip
const FOCUS_R: f32 = 10.0; // component.apps_window.focus_radius_dip
const SCROLLBAR_W: f32 = 4.0; // component.apps_window.scrollbar_w_dip
const SCROLLBAR_MIN_H: f32 = 28.0; // component.apps_window.scrollbar_min_h_dip
const SCROLLBAR_R: f32 = 2.0; // component.apps_window.scrollbar_r_dip
const SCROLLBAR_OFFSET_X: f32 = 6.0; // component.apps_window.scrollbar_offset_x_dip
const FADE_TOP: f32 = 14.0; // component.apps_window.fade_top_dip
const FADE_BOTTOM: f32 = 18.0; // component.apps_window.fade_bottom_dip
const SEARCH_MAX_CHARS: usize = 40; // component.apps_window.search_max_chars
const NOTCH: f32 = CELL_H;
const TOUCH: f32 = 0.55;
const TOUCH_END_MS: u128 = 90;

// Inline RMB popup menu (`component.popup_menu`, Option A — Open / Run as administrator / Keep in Dock).
const POPUP_W: f32 = 224.0;
const POPUP_PAD: f32 = 5.0; // component.popup_menu.pad_dip
const POPUP_ITEM_H: f32 = 28.0; // component.popup_menu.item_height_dip
const POPUP_SEP_H: f32 = 11.0; // component.popup_menu.separator_height_dip
const POPUP_H: f32 = POPUP_PAD * 2.0 + POPUP_ITEM_H * 3.0 + POPUP_SEP_H; // 105.0 DIP
const POPUP_R: f32 = 10.0; // component.popup_menu.corner_radius_dip
const POPUP_ITEM_R: f32 = 5.0; // component.popup_menu.item_hover_radius_dip
const POPUP_BORDER_W: f32 = 0.8; // component.popup_menu.border_width_dip
const POPUP_FILL: (u8, u8, u8, u8) = (0x2A, 0x2A, 0x2E, 0xEE); // #2A2A2EEE
const POPUP_BORDER: (u8, u8, u8, u8) = (0xFF, 0xFF, 0xFF, 0x4D); // #FFFFFF4D
const POPUP_SEP: (u8, u8, u8, u8) = (0xFF, 0xFF, 0xFF, 0x2E); // #FFFFFF2E

const ID_SEARCH: u32 = 1;
const ID_MORE: u32 = 2;
const ID_POPUP_BACKDROP: u32 = 50;
const ID_POPUP_OPEN: u32 = 51;
const ID_POPUP_PIN: u32 = 52;
const ID_POPUP_RUN_ADMIN: u32 = 53;
const ID_APP: u32 = 100; // 100.. global flat cell index in `layout`

#[derive(Clone, Debug, PartialEq)]
struct ContextMenu {
    cell_idx: usize,
    spec: String,
    x: f32,
    y: f32,
    hover: Option<u32>,
}

pub struct Apps {
    work_area: Option<(windows::Win32::Foundation::RECT, f64)>,
    dock_anchor: Option<(i32, i32, i32)>,
    flat_liquid_glass: bool,
    metrics: WindowMetrics,
    width: f32,
    height: f32, // content height, excluding padding (matches Flyout::render_glass)
    cols: usize,
    dark: bool,
    high_contrast: bool,
    win10: bool,
    theme_checked: Instant,
    apps: Vec<App>,
    folders: HashMap<String, String>,
    meta: Vec<AppMeta>,
    recent_specs: Vec<String>,
    query: String,
    layout: GroupedLayout,
    sel: usize,
    desired_col: Option<usize>,
    kb: bool,
    scroll: f32,
    target: f32,
    max_scroll: f32,
    touch: Option<Instant>,
    focus: bool,
    focus_t: f32,
    blink: Instant,
    changed: Option<Instant>,
    last_tick: Option<Instant>,
    motion: bool,
    popup: Option<ContextMenu>,
}

impl Apps {
    pub fn new(motion: bool) -> Apps {
        let mut a = Apps::empty(Vec::new(), load_recents(), motion);
        let (area, dpi) = crate::display::cursor_work_area();
        a.fit_work_area(area, dpi);
        a.pick_up();
        refresh();
        a
    }

    /// Creates the `Apps` panel aligned 1:1 horizontally with the resting Dock plate (`dock_plate_px`),
    /// floating `8 DIP` above the Dock with flat `#1C1C2273` translucent Liquid Glass (`apps-menu-mockup.svg`).
    pub fn new_dock_aligned(
        motion: bool,
        dock_plate_px: windows::Win32::Foundation::RECT,
        monitor_px: windows::Win32::Foundation::RECT,
        top_safe_px: i32,
        dpi: f64,
    ) -> Apps {
        let mut a = Apps::empty(Vec::new(), load_recents(), motion);
        a.fit_dock_plate(dock_plate_px, monitor_px, top_safe_px, dpi);
        a.pick_up();
        refresh();
        a
    }

    fn empty(apps: Vec<App>, recent_specs: Vec<String>, motion: bool) -> Apps {
        let metrics = default_window_metrics();
        Apps {
            work_area: None,
            dock_anchor: None,
            flat_liquid_glass: false,
            metrics,
            width: metrics.panel_w,
            height: metrics.content_h,
            cols: metrics.cols,
            dark: crate::sysctl::dark(),
            high_contrast: crate::sysctl::high_contrast(),
            win10: crate::winrust_adapter::is_win10_fallback(),
            theme_checked: Instant::now(),
            apps,
            folders: HashMap::new(),
            meta: Vec::new(),
            recent_specs,
            query: String::new(),
            layout: GroupedLayout::default(),
            sel: 0,
            desired_col: None,
            kb: false,
            scroll: 0.0,
            target: 0.0,
            max_scroll: 0.0,
            touch: None,
            focus: true,
            focus_t: 1.0,
            blink: Instant::now(),
            changed: None,
            last_tick: None,
            motion,
            popup: None,
        }
    }

    fn fit_work_area(&mut self, area: windows::Win32::Foundation::RECT, dpi: f64) {
        self.work_area = Some((area, dpi));
        self.dock_anchor = None;
        self.flat_liquid_glass = false;
        let w_px = (area.right as i64 - area.left as i64).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        let h_px = (area.bottom as i64 - area.top as i64).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        self.metrics = compute_window_metrics_px(w_px, h_px, dpi);
        self.width = self.metrics.panel_w;
        self.height = self.metrics.content_h;
        self.cols = self.metrics.cols;
        self.popup = None;
        self.filter();
    }

    fn fit_dock_plate(
        &mut self,
        dock_plate_px: windows::Win32::Foundation::RECT,
        monitor_px: windows::Win32::Foundation::RECT,
        top_safe_px: i32,
        dpi: f64,
    ) {
        let s = if dpi.is_finite() && dpi > 0.5 { dpi as f32 } else { 1.0 };
        let dock_w_px = (dock_plate_px.right - dock_plate_px.left).max(1);
        let mon_w_px = (monitor_px.right - monitor_px.left).max(320);
        let gap_px = (DOCK_ABOVE_GAP_DIP * s).round() as i32;
        let bottom_px = dock_plate_px.top - gap_px;
        let safe_top = top_safe_px.max(monitor_px.top + (8.0 * s).round() as i32);
        let avail_above_dip = (bottom_px - safe_top).max(160) as f32 / s;
        self.metrics = compute_dock_aligned_metrics(
            dock_w_px as f32 / s,
            mon_w_px as f32 / s,
            avail_above_dip,
        );
        self.width = self.metrics.panel_w;
        self.height = self.metrics.content_h;
        self.cols = self.metrics.cols;
        let panel_w_px = (self.metrics.panel_w * s).round() as i64;
        let dock_cx = (dock_plate_px.left as i64 + dock_plate_px.right as i64) / 2;
        let raw_left = (dock_cx - panel_w_px / 2) as i32;
        let min_left = monitor_px.left + (8.0 * s).round() as i32;
        let max_left = (monitor_px.right - panel_w_px as i32 - (8.0 * s).round() as i32).max(min_left);
        let left_px = if (self.metrics.panel_w * s - dock_w_px as f32).abs() <= 1.5 {
            dock_plate_px.left
        } else {
            raw_left.clamp(min_left, max_left)
        };
        self.work_area = Some((monitor_px, dpi));
        self.dock_anchor = Some((left_px, bottom_px, safe_top));
        self.flat_liquid_glass = true;
        self.popup = None;
        self.filter();
    }

    fn effective_dark(&self) -> bool {
        if self.high_contrast || self.win10 {
            self.dark
        } else {
            self.dark || self.flat_liquid_glass
        }
    }

    fn ink(&self, alpha: u8) -> (u8, u8, u8, u8) {
        if self.effective_dark() { white(alpha) } else { (0x18, 0x1C, 0x24, alpha) }
    }

    fn hc_bg(&self) -> (u8, u8, u8, u8) {
        rgba4(if self.dark { COLOR_HC_DARK_BG } else { COLOR_HC_LIGHT_BG })
    }

    fn hc_fg(&self) -> (u8, u8, u8, u8) {
        rgba4(if self.dark { COLOR_HC_DARK_FG } else { COLOR_HC_LIGHT_FG })
    }

    fn hc_focus(&self) -> (u8, u8, u8, u8) {
        rgba4(if self.dark { COLOR_HC_DARK_FOCUS } else { COLOR_HC_LIGHT_FOCUS })
    }

    fn hc_border(&self) -> (u8, u8, u8, u8) {
        // `#1AEBFFFF` is strictly restricted to HC Dark; HC Light always uses `#000000FF`.
        rgba4(if self.dark { COLOR_HC_DARK_BORDER } else { COLOR_HC_LIGHT_BORDER })
    }

    fn focus_ring_color(&self) -> (u8, u8, u8, u8) {
        if self.high_contrast {
            self.hc_focus()
        } else {
            rgba4(if self.effective_dark() { COLOR_APPS_FOCUS_RING_DARK } else { COLOR_APPS_FOCUS_RING_LIGHT })
        }
    }

    fn divider_color(&self) -> (u8, u8, u8, u8) {
        if self.high_contrast {
            self.hc_border()
        } else if self.win10 {
            rgba4(if self.dark { COLOR_WIN10_HAIRLINE_DARK } else { COLOR_WIN10_HAIRLINE_LIGHT })
        } else {
            self.ink(0x1F)
        }
    }

    fn divider_width(&self) -> f32 {
        if self.high_contrast { HC_BORDER_WIDTH_DIP } else { 1.0 }
    }

    fn header_ink(&self) -> (u8, u8, u8, u8) {
        if self.high_contrast { self.hc_fg() } else { self.ink(0xD9) }
    }

    fn label_ink(&self) -> (u8, u8, u8, u8) {
        if self.high_contrast { self.hc_fg() } else { self.ink(0xF0) }
    }

    fn count_ink(&self) -> (u8, u8, u8, u8) {
        if self.high_contrast {
            self.hc_fg()
        } else if self.win10 {
            rgba4(if self.dark { COLOR_WIN10_MUTED_DARK } else { COLOR_WIN10_MUTED_LIGHT })
        } else {
            rgba4(if self.effective_dark() { COLOR_APPS_COUNT_DARK } else { COLOR_APPS_COUNT_LIGHT })
        }
    }

    fn empty_ink(&self) -> (u8, u8, u8, u8) {
        if self.high_contrast {
            self.hc_fg()
        } else {
            rgba4(if self.effective_dark() { COLOR_APPS_EMPTY_DARK } else { COLOR_APPS_EMPTY_LIGHT })
        }
    }

    fn scrollbar_color(&self, active: bool) -> (u8, u8, u8, u8) {
        if self.high_contrast {
            if active { self.hc_focus() } else { self.hc_fg() }
        } else if active {
            if self.effective_dark() { (0xFF, 0xFF, 0xFF, 0x66) } else { (0x18, 0x1C, 0x24, 0x66) }
        } else if self.effective_dark() {
            (0xFF, 0xFF, 0xFF, 0x38)
        } else {
            (0x18, 0x1C, 0x24, 0x3D)
        }
    }

    fn pick_up(&mut self) {
        // Acquire locks separately (never nested) to match `launchpad::refresh`.
        let apps = CATALOG.lock().map(|c| c.clone()).unwrap_or_default();
        let folders = CATALOG_FOLDERS.lock().map(|m| m.clone()).unwrap_or_default();
        self.apps = apps;
        self.folders = folders;
        self.sort_out();
    }

    fn sort_out(&mut self) {
        self.meta = self
            .apps
            .iter()
            .map(|a| AppMeta {
                name: a.name.clone(),
                display_name: a.display_name().to_string(),
                spec: a.spec.clone(),
                start_menu_folder: self.folders.get(&a.spec).cloned(),
            })
            .collect();
        self.filter();
    }

    fn filter(&mut self) {
        self.layout = build_layout(&self.meta, &self.recent_specs, &self.query, &self.metrics, |m, q| {
            let original = rank(&m.name, q);
            if m.spec == "macdock:settings" {
                original.into_iter().chain(rank(&m.display_name, q)).min()
            } else {
                original
            }
        });
        self.sel = self.sel.min(self.layout.total_cells.saturating_sub(1));
        if self.layout.total_cells == 0 {
            self.desired_col = None;
        }
        if self.popup.as_ref().is_some_and(|p| !self.apps.iter().any(|a| a.spec == p.spec)) {
            self.popup = None;
        }
        self.max_scroll = self.layout.max_scroll;
        self.target = self.target.clamp(0.0, self.max_scroll);
        self.scroll = self.scroll.clamp(0.0, self.max_scroll);
    }

    fn changed_now(&mut self) {
        self.target = 0.0;
        self.scroll = 0.0;
        self.sel = 0;
        self.desired_col = if self.kb { Some(0) } else { None };
        self.popup = None;
        if self.motion {
            self.changed = Some(Instant::now());
        }
    }

    fn set_query(&mut self, q: String) {
        self.query = q;
        self.focus = true;
        self.kb = !self.query.trim().is_empty();
        self.blink = Instant::now();
        self.filter();
        self.changed_now();
    }

    fn launch_spec(spec: String) -> Cmd {
        if spec == "macdock:settings" {
            return Cmd::Settings;
        }
        remember(&spec);
        // main.rs dispatches Cmd::Launch -> shell::launch -> winrust_adapter::launch_deelevated
        Cmd::Launch(spec)
    }

    fn launch(&self, ai: usize) -> Cmd {
        Self::launch_spec(self.apps[ai].spec.clone())
    }

    fn move_sel(&mut self, dir: NavDir) {
        if self.layout.total_cells == 0 {
            return;
        }
        if !self.kb {
            self.kb = true;
            self.desired_col = locate_cell(&self.layout, self.sel, self.cols).map(|x| x.2);
            self.sync_sel_visible();
            return;
        }
        let (next, dc) = move_selection(&self.layout, self.cols, self.sel, self.desired_col, dir);
        self.sel = next;
        self.desired_col = dc;
        self.sync_sel_visible();
    }

    fn page_by(&mut self, delta: f32) {
        self.scroll_by(delta, false);
        if self.kb && self.layout.total_cells > 0 {
            let (next, dc) = move_selection_by_y(&self.layout, self.cols, self.sel, self.desired_col, delta);
            self.sel = next;
            self.desired_col = dc;
            self.sync_sel_visible();
        }
    }

    fn sync_sel_visible(&mut self) {
        self.target = ensure_visible(&self.layout, self.cols, self.sel, self.metrics.view_h, self.target);
        if !self.motion {
            self.scroll = self.target;
        }
        self.last_tick = None;
    }

    fn open_popup(&mut self, cell_idx: usize, spec: String) {
        let cw = self.metrics.content_w;
        let (cx, cy) = cell_xy(&self.layout, cell_idx, self.cols, self.metrics.cell_w).unwrap_or((0.0, 0.0));
        let is_list = self.layout.sections.first().is_some_and(|s| s.kind.is_list());
        let raw_x = if is_list {
            (cw - POPUP_W) * 0.5
        } else {
            cx + self.metrics.cell_w * 0.7
        };
        let raw_y = LIST_Y - self.scroll + cy + if is_list { 28.0 } else { 32.0 };
        let max_x = (cw - POPUP_W - 4.0).max(0.0);
        let max_y = (self.height - POPUP_H - 4.0).max(0.0);
        let x = raw_x.clamp(4.0_f32.min(max_x), max_x);
        let y = raw_y.clamp(4.0_f32.min(max_y), max_y);
        self.popup = Some(ContextMenu { cell_idx, spec, x, y, hover: None });
    }

    fn activate_popup(&mut self, id: u32) -> Cmd {
        let Some(menu) = self.popup.take() else { return Cmd::None };
        match id {
            ID_POPUP_OPEN => Self::launch_spec(menu.spec),
            ID_POPUP_RUN_ADMIN => {
                if menu.spec == "macdock:settings" {
                    Cmd::Settings
                } else {
                    remember(&menu.spec);
                    Cmd::LaunchAdmin(menu.spec)
                }
            }
            ID_POPUP_PIN => {
                if menu.spec == "macdock:settings" {
                    Cmd::Settings
                } else {
                    Cmd::Pin(menu.spec)
                }
            }
            _ => Cmd::None,
        }
    }

    fn draw_panel(&self, ui: &mut Ui) {
        let r = if self.flat_liquid_glass { crate::flyout::PANEL_R } else { GLASS_R };
        let (x, y, w, h) = (-PAD.0, -PAD.1, self.width, self.height + 2.0 * PAD.1);
        if self.high_contrast {
            ui.fill(x, y, w, h, r, self.hc_bg());
            ui.outline(x, y, w, h, r, HC_BORDER_WIDTH_DIP, self.hc_border());
        } else if self.win10 {
            let bg = rgba4(if self.dark { COLOR_WIN10_FALLBACK_DARK } else { COLOR_WIN10_FALLBACK_LIGHT });
            let bd = rgba4(if self.dark { COLOR_WIN10_HAIRLINE_DARK } else { COLOR_WIN10_HAIRLINE_LIGHT });
            ui.fill(x, y, w, h, r, bg);
            ui.outline(x, y, w, h, r, 1.0, bd);
        } else if !self.flat_liquid_glass {
            let tint = rgba4(if self.dark { COLOR_APPS_GLASS_DARK } else { COLOR_APPS_GLASS_LIGHT });
            ui.fill(x, y, w, h, r, tint);
        }
    }

    fn draw_header(&self, ui: &mut Ui) {
        let cw = ui.w;
        let my = 14.0;
        let glyph_c = self.header_ink();
        ui.line(2.5, my + 7.5, 9.0, my - 7.0, 1.6, glyph_c);
        ui.line(9.0, my - 7.0, 15.5, my + 7.5, 1.6, glyph_c);
        ui.line(1.0, my + 3.0, 17.0, my + 3.0, 1.6, glyph_c);

        let (fx, fw) = (24.0, (cw - 58.0).max(1.0));
        let hov = ui.hit(ID_SEARCH, fx, 0.0, fw, 28.0);
        if self.high_contrast {
            ui.outline(fx, 0.5, fw, 27.0, 7.0, 1.0, self.hc_border());
        } else if hov {
            ui.fill(fx, 0.0, fw, 28.0, 8.0, self.ink(0x0C));
        }

        let caret_on = self.focus && self.popup.is_none() && (self.blink.elapsed().as_millis() / BLINK_MS) % 2 == 0;
        let caret = self.focus_ring_color();
        let tx = fx + 6.0;
        let max = (fw - 14.0).max(1.0);
        if self.query.is_empty() {
            let col = if self.high_contrast {
                self.hc_fg()
            } else {
                let a = (0xF2 as f32 - 0x40 as f32 * ease_out(self.focus_t)) as u8;
                self.ink(a)
            };
            ui.smooth_label_mid(tx, my, t("Applications"), 17.0, col, Some(max));
            if caret_on {
                ui.fill(tx - 1.5, my - 9.0, 1.5, 18.0, 0.0, caret);
            }
            if self.flat_liquid_glass && !self.high_contrast && cw >= 360.0 {
                let kx = cw - 78.0;
                ui.fill(kx, 4.0, 44.0, 20.0, 5.0, white(0x1F));
                ui.outline(kx, 4.0, 44.0, 20.0, 5.0, 1.0, white(0x33));
                for (dx, dy) in [(0.0, 0.0), (4.6, 0.0), (0.0, 4.6), (4.6, 4.6)] {
                    ui.fill(kx + 6.5 + dx, 9.5 + dy, 3.6, 3.6, 0.5, white(0xF5));
                }
                ui.text_mid(kx + 19.0, 14.0, "Win", 10.5, 600, white(0xF5), 22.0);
                let hint = t("Search");
                let hw = ui.text_w(hint, 11.0, 400);
                if kx - 10.0 - hw > tx + 115.0 {
                    ui.text_mid(kx - 10.0 - hw, 14.0, hint, 11.0, 400, white(0x85), 0.0);
                }
            }
        } else {
            let col = if self.high_contrast { self.hc_fg() } else { self.ink(0xF5) };
            let end = ui.smooth_label_mid(tx, my, &self.query, 17.0, col, Some(max));
            if caret_on {
                ui.fill(tx + end.min(max) + 1.0, my - 9.0, 1.5, 18.0, 0.0, caret);
            }
        }

        let (mx, mw) = (cw - 26.0, 26.0);
        let more_hov = ui.hit(ID_MORE, mx, 1.0, mw, 26.0);
        let mut dot_c = glyph_c;
        if self.high_contrast {
            if more_hov || ui.pressed == Some(ID_MORE) {
                ui.fill(mx, 1.0, mw, 26.0, 13.0, self.hc_focus());
                dot_c = self.hc_bg();
            }
            ui.outline(mx, 1.0, mw, 26.0, 13.0, 1.2, self.hc_border());
        } else if more_hov {
            let a = if ui.pressed == Some(ID_MORE) { 0x30 } else { 0x1A };
            ui.fill(mx, 1.0, mw, 26.0, 13.0, self.ink(a));
        }
        for k in 0..3 {
            ui.circle(mx + 8.0 + 5.0 * k as f32, my, 1.3, dot_c);
        }
        ui.line(0.0, HEAD_LINE, cw, HEAD_LINE, self.divider_width(), self.divider_color());
    }

    fn draw_cell(&self, ui: &mut Ui, cell_idx: usize, ai: usize, x: f32, y: f32, cell_w: f32) {
        let a = &self.apps[ai];
        let id = ID_APP + cell_idx as u32;
        let ix = x + (cell_w - ICON) / 2.0;
        let iy = y + 4.0;
        ui.hit(id, x + 4.0, y, cell_w - 8.0, CELL_H - 4.0);
        if self.popup.as_ref().is_some_and(|m| m.cell_idx == cell_idx) {
            if self.high_contrast {
                ui.outline(x + 4.0, y - 1.0, cell_w - 8.0, CELL_H - 2.0, FOCUS_R, HC_BORDER_WIDTH_DIP, self.hc_border());
            } else {
                ui.fill(x + 4.0, y - 1.0, cell_w - 8.0, CELL_H - 2.0, FOCUS_R, self.ink(0x10));
                ui.outline(x + 4.0, y - 1.0, cell_w - 8.0, CELL_H - 2.0, FOCUS_R, 1.0, self.ink(0x32));
            }
        }
        if self.kb && cell_idx == self.sel {
            if self.high_contrast {
                ui.outline(x + 4.0, y - 1.0, cell_w - 8.0, CELL_H - 2.0, FOCUS_R, HC_FOCUS_RING_WIDTH_DIP, self.focus_ring_color());
            } else {
                let fill = rgba4(if self.effective_dark() { COLOR_APPS_FOCUS_FILL_DARK } else { COLOR_APPS_FOCUS_FILL_LIGHT });
                ui.fill(x + 4.0, y - 1.0, cell_w - 8.0, CELL_H - 2.0, FOCUS_R, fill);
                ui.outline(x + 4.0, y - 1.0, cell_w - 8.0, CELL_H - 2.0, FOCUS_R, FOCUS_RING_WIDTH_DIP, self.focus_ring_color());
            }
        }
        match &a.icon {
            Some(img) => {
                ui.image(img, ix, iy, ICON, ICON);
                if self.high_contrast {
                    ui.outline(ix + 1.5, iy + 1.5, ICON - 3.0, ICON - 3.0, FOCUS_R, HC_BORDER_WIDTH_DIP, self.hc_border());
                }
            }
            None => {
                if self.high_contrast {
                    ui.outline(ix + 1.5, iy + 1.5, ICON - 3.0, ICON - 3.0, FOCUS_R, HC_BORDER_WIDTH_DIP, self.hc_border());
                } else {
                    ui.fill(ix + ICON * 0.08, iy + ICON * 0.08, ICON * 0.84, ICON * 0.84, ICON * 0.22, self.ink(0x1F));
                }
            }
        }
        if ui.pressed == Some(id) {
            ui.fill(ix + ICON * 0.06, iy + ICON * 0.06, ICON * 0.88, ICON * 0.88, ICON * 0.22, (0, 0, 0, 0x55));
        }
        ui.app_label(x + cell_w / 2.0, iy + ICON + 7.0, a.display_name(), LABEL_SIZE, self.label_ink(), cell_w - 8.0);
    }

    fn draw_search_row(&self, ui: &mut Ui, cell_idx: usize, ai: usize, y: f32, cw: f32) {
        let a = &self.apps[ai];
        let id = ID_APP + cell_idx as u32;
        let rx = 2.0;
        let ry = y + 1.0;
        let rw = (cw - 4.0).max(1.0);
        let rh = SEARCH_ROW_H_DIP - 2.0;
        let hov = ui.hit(id, rx, ry, rw, rh);
        let popup_here = self.popup.as_ref().is_some_and(|m| m.cell_idx == cell_idx);
        let selected = self.kb && cell_idx == self.sel;

        if selected {
            if self.high_contrast {
                ui.outline(rx, ry, rw, rh, SEARCH_ROW_R, HC_FOCUS_RING_WIDTH_DIP, self.focus_ring_color());
            } else {
                let fill = rgba4(if self.effective_dark() { COLOR_APPS_FOCUS_FILL_DARK } else { COLOR_APPS_FOCUS_FILL_LIGHT });
                ui.fill(rx, ry, rw, rh, SEARCH_ROW_R, fill);
                ui.outline(rx, ry, rw, rh, SEARCH_ROW_R, FOCUS_RING_WIDTH_DIP, self.focus_ring_color());
            }
        } else if popup_here {
            if self.high_contrast {
                ui.outline(rx, ry, rw, rh, SEARCH_ROW_R, HC_BORDER_WIDTH_DIP, self.hc_border());
            } else {
                ui.fill(rx, ry, rw, rh, SEARCH_ROW_R, self.ink(0x14));
                ui.outline(rx, ry, rw, rh, SEARCH_ROW_R, 1.0, self.ink(0x32));
            }
        } else if hov {
            if self.high_contrast {
                ui.outline(rx, ry, rw, rh, SEARCH_ROW_R, 1.0, self.hc_border());
            } else {
                ui.fill(rx, ry, rw, rh, SEARCH_ROW_R, self.ink(0x14));
            }
        }

        let ix = rx + 10.0;
        let iy = y + (SEARCH_ROW_H_DIP - SEARCH_ROW_ICON) / 2.0;
        match &a.icon {
            Some(img) => {
                ui.image(img, ix, iy, SEARCH_ROW_ICON, SEARCH_ROW_ICON);
                if self.high_contrast {
                    ui.outline(ix + 1.0, iy + 1.0, SEARCH_ROW_ICON - 2.0, SEARCH_ROW_ICON - 2.0, 6.0, HC_BORDER_WIDTH_DIP, self.hc_border());
                }
            }
            None => {
                if self.high_contrast {
                    ui.outline(ix + 1.0, iy + 1.0, SEARCH_ROW_ICON - 2.0, SEARCH_ROW_ICON - 2.0, 6.0, HC_BORDER_WIDTH_DIP, self.hc_border());
                } else {
                    ui.fill(ix + 2.0, iy + 2.0, SEARCH_ROW_ICON - 4.0, SEARCH_ROW_ICON - 4.0, 6.0, self.ink(0x1F));
                }
            }
        }
        if ui.pressed == Some(id) {
            ui.fill(ix + 1.5, iy + 1.5, SEARCH_ROW_ICON - 3.0, SEARCH_ROW_ICON - 3.0, 6.0, (0, 0, 0, 0x55));
        }

        let tx = ix + SEARCH_ROW_ICON + 12.0;
        let max_w = (rx + rw - tx - 10.0).max(40.0);
        let weight = if selected { 600 } else { 500 };
        ui.text_mid(tx, y + SEARCH_ROW_H_DIP / 2.0, a.display_name(), SEARCH_ROW_LABEL_SIZE, weight, self.label_ink(), max_w);
    }

    fn draw_section(&self, ui: &mut Ui, sec: &Section, base: f32, cw: f32, view: f32) {
        if let Some(dy) = sec.divider_y {
            let y = base + dy;
            if y >= LIST_Y - 2.0 && y <= LIST_Y + view + 2.0 {
                ui.line(0.0, y, cw, y, self.divider_width(), self.divider_color());
            }
        }
        let hy = base + sec.header_y;
        if hy + APPS_SECTION_HEADER_H_DIP >= LIST_Y - 2.0 && hy <= LIST_Y + view + 2.0 {
            let cy = hy + APPS_SECTION_HEADER_H_DIP / 2.0;
            let count_s = sec.items.len().to_string();
            let count_w = ui.text_w(&count_s, SECTION_COUNT_SIZE, 400);
            let title_max = (cw - count_w - 16.0).max(40.0);
            ui.text_mid(2.0, cy, t(sec.header_key), SECTION_HEADER_SIZE, 600, self.header_ink(), title_max);
            ui.text_mid(cw - 2.0 - count_w, cy, &count_s, SECTION_COUNT_SIZE, 400, self.count_ink(), 0.0);
        }
        let vis_top = self.scroll - 2.0;
        let vis_bot = self.scroll + view + 2.0;
        if sec.kind.is_list() {
            let row_h = SEARCH_ROW_H_DIP;
            let rows = sec.items.len();
            let r_start = (((vis_top - sec.grid_y) / row_h).floor().max(0.0) as usize).min(rows);
            let r_end = (((vis_bot - sec.grid_y) / row_h).ceil().max(0.0) as usize).min(rows);
            for row in r_start..r_end {
                let y = base + sec.grid_y + row as f32 * row_h;
                self.draw_search_row(ui, sec.first_cell + row, sec.items[row], y, cw);
            }
            return;
        }
        let cols = self.cols.max(1);
        let cell_w = cw / cols as f32;
        let rows = sec.items.len().div_ceil(cols);
        let r_start = (((vis_top - sec.grid_y) / CELL_H).floor().max(0.0) as usize).min(rows);
        let r_end = (((vis_bot - sec.grid_y) / CELL_H).ceil().max(0.0) as usize).min(rows);
        for row in r_start..r_end {
            let local_start = row * cols;
            let local_end = (local_start + cols).min(sec.items.len());
            let y = base + sec.grid_y + row as f32 * CELL_H;
            for (offset, &ai) in sec.items[local_start..local_end].iter().enumerate() {
                self.draw_cell(ui, sec.first_cell + local_start + offset, ai, offset as f32 * cell_w, y, cell_w);
            }
        }
    }

    fn draw_list(&self, ui: &mut Ui) {
        let cw = ui.w;
        let view = self.metrics.view_h;
        if self.layout.total_cells == 0 {
            let msg = t(if self.apps.is_empty() { "Loading apps…" } else { "No Results" });
            let mw = ui.text_w(msg, 15.0, 500);
            ui.text_mid((cw - mw) / 2.0, LIST_Y + view / 2.0 - 10.0, msg, 15.0, 500, self.empty_ink(), 0.0);
            return;
        }
        let e = self.changed.map_or(1.0, |c| ease_out(c.elapsed().as_secs_f32() * 1000.0 / RESULTS_IN_MS));
        let fade = if self.high_contrast {
            [0.0; 4]
        } else {
            [
                if self.scroll > 1.0 { FADE_TOP } else { 0.0 },
                if self.scroll < self.max_scroll - 1.0 { FADE_BOTTOM } else { 0.0 },
                0.0,
                0.0,
            ]
        };
        let range = visible_section_range(&self.layout, self.scroll, view);
        let base = LIST_Y - self.scroll;
        // 6 DIP horizontal slack keeps the 2.0 DIP focus ring corners unclipped at outer edges.
        ui.layer(-6.0, LIST_Y, cw + 12.0, view + 6.0, 0.2 + 0.8 * e, 0.97 + 0.03 * e, fade, |ui| {
            for sec in &self.layout.sections[range.clone()] {
                self.draw_section(ui, sec, base, cw, view);
            }
        });
        if self.max_scroll > 0.0 {
            let active = self.touch.is_some() || (self.scroll - self.target).abs() > 0.5;
            let frac = view / (view + self.max_scroll);
            let bh = (view * frac).max(SCROLLBAR_MIN_H);
            let by = LIST_Y + (view - bh) * (self.scroll / self.max_scroll).clamp(0.0, 1.0);
            ui.fill(cw + SCROLLBAR_OFFSET_X, by, SCROLLBAR_W, bh, SCROLLBAR_R, self.scrollbar_color(active));
        }
    }

    fn draw_popup(&self, ui: &mut Ui, menu: &ContextMenu) {
        ui.hit(
            ID_POPUP_BACKDROP,
            -PAD.0 - MARGIN,
            -PAD.1 - MARGIN,
            self.width + 2.0 * MARGIN,
            self.height + 2.0 * (PAD.1 + MARGIN),
        );
        let (px, py) = (menu.x, menu.y);
        if !self.high_contrast {
            ui.fill(px - 9.0, py + 1.5, POPUP_W + 18.0, POPUP_H + 18.0, 14.95, (0, 0, 0, 0x24));
            ui.fill(px - 5.0, py + 0.5, POPUP_W + 10.0, POPUP_H + 10.0, 12.75, (0, 0, 0, 0x2E));
            ui.fill(px - 2.0, py, POPUP_W + 4.0, POPUP_H + 4.0, 11.1, (0, 0, 0, 0x38));
        }
        let (bg, border, sep, border_w, fg, hover_bg, hover_fg) = if self.high_contrast {
            (
                self.hc_bg(),
                self.hc_border(),
                self.hc_border(),
                HC_BORDER_WIDTH_DIP,
                self.hc_fg(),
                self.hc_focus(),
                self.hc_bg(),
            )
        } else {
            (
                POPUP_FILL,
                POPUP_BORDER,
                POPUP_SEP,
                POPUP_BORDER_W,
                rgba4(COLOR_INK_LIGHT_PRIMARY),
                rgba4(COLOR_APPS_FOCUS_RING_LIGHT), // #0055B3FF + #FFFFFFFF (7.12:1 AAA)
                white(0xFF),
            )
        };
        ui.fill(px, py, POPUP_W, POPUP_H, POPUP_R, bg);
        ui.outline(px, py, POPUP_W, POPUP_H, POPUP_R, border_w, border);

        let ix = px + POPUP_PAD;
        let iw = POPUP_W - 2.0 * POPUP_PAD;
        let y0 = py + POPUP_PAD;
        let hit_open = ui.hit(ID_POPUP_OPEN, ix, y0, iw, POPUP_ITEM_H);
        let open_hot = menu.hover == Some(ID_POPUP_OPEN) || (menu.hover.is_none() && hit_open);
        if open_hot {
            ui.fill(ix, y0, iw, POPUP_ITEM_H, POPUP_ITEM_R, hover_bg);
        }
        let open_fg = if open_hot { hover_fg } else { fg };
        ui.glyph(px + 20.0, y0 + POPUP_ITEM_H / 2.0, '\u{E8A7}', 11.5, open_fg);
        ui.text_mid(
            px + 31.0,
            y0 + POPUP_ITEM_H / 2.0,
            t("Open"),
            12.2,
            if open_hot { 600 } else { 400 },
            open_fg,
            iw - 38.0,
        );

        let y1 = y0 + POPUP_ITEM_H;
        let hit_admin = ui.hit(ID_POPUP_RUN_ADMIN, ix, y1, iw, POPUP_ITEM_H);
        let admin_hot = menu.hover == Some(ID_POPUP_RUN_ADMIN) || (menu.hover.is_none() && hit_admin);
        if admin_hot {
            ui.fill(ix, y1, iw, POPUP_ITEM_H, POPUP_ITEM_R, hover_bg);
        }
        let admin_fg = if admin_hot { hover_fg } else { fg };
        ui.glyph(px + 20.0, y1 + POPUP_ITEM_H / 2.0, '\u{E83D}', 11.5, admin_fg);
        ui.text_mid(
            px + 31.0,
            y1 + POPUP_ITEM_H / 2.0,
            t("Run as administrator"),
            12.2,
            if admin_hot { 600 } else { 400 },
            admin_fg,
            iw - 38.0,
        );

        let sep_y = y1 + POPUP_ITEM_H + POPUP_SEP_H / 2.0;
        ui.line(px + 10.0, sep_y, px + POPUP_W - 10.0, sep_y, 1.0, sep);

        let y2 = y1 + POPUP_ITEM_H + POPUP_SEP_H;
        let hit_pin = ui.hit(ID_POPUP_PIN, ix, y2, iw, POPUP_ITEM_H);
        let pin_hot = menu.hover == Some(ID_POPUP_PIN) || (menu.hover.is_none() && hit_pin);
        if pin_hot {
            ui.fill(ix, y2, iw, POPUP_ITEM_H, POPUP_ITEM_R, hover_bg);
        }
        let pin_fg = if pin_hot { hover_fg } else { fg };
        ui.glyph(px + 20.0, y2 + POPUP_ITEM_H / 2.0, '\u{E718}', 11.5, pin_fg);
        ui.text_mid(
            px + 31.0,
            y2 + POPUP_ITEM_H / 2.0,
            t("Keep in Dock"),
            12.2,
            if pin_hot { 600 } else { 400 },
            pin_fg,
            iw - 38.0,
        );
    }

    fn scroll_by(&mut self, d: f32, touch: bool) {
        if touch {
            self.touch = Some(Instant::now());
            let over = self.scroll < 0.0 || self.scroll > self.max_scroll;
            let k = if over { 0.3 } else { 1.0 };
            self.scroll = (self.scroll + d * k).clamp(-80.0, self.max_scroll + 80.0);
            self.target = self.scroll;
        } else {
            self.target = (self.target + d).clamp(0.0, self.max_scroll);
            if !self.motion {
                self.scroll = self.target;
            }
        }
        self.last_tick = None;
    }
}

impl Content for Apps {
    fn width(&self) -> f32 {
        self.width + 2.0 * MARGIN
    }

    fn centered_work_area(&self) -> Option<(windows::Win32::Foundation::RECT, f64)> {
        self.work_area
    }

    fn dock_aligned_rect(&self) -> Option<(i32, i32, i32)> {
        self.dock_anchor
    }

    fn glass_radius(&self) -> f32 {
        if self.flat_liquid_glass { crate::flyout::PANEL_R } else { GLASS_R }
    }

    fn padding(&self) -> (f32, f32) {
        PAD
    }

    fn glass(&self) -> Option<f32> {
        Some(self.height)
    }

    fn motion(&self) -> bool {
        self.motion
    }

    fn redraw_on_move(&self) -> bool {
        false
    }

    fn animating(&self) -> bool {
        self.touch.is_some()
            || (self.scroll - self.target).abs() > 0.3
            || (self.focus_t - if self.focus { 1.0 } else { 0.0 }).abs() > 0.001
            || self.changed.is_some()
    }

    fn period_ms(&self) -> u32 {
        BLINK_MS as u32 / 2
    }

    fn tick(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.theme_checked).as_millis() >= 2_000 {
            self.dark = crate::sysctl::dark();
            self.high_contrast = crate::sysctl::high_contrast();
            self.win10 = crate::winrust_adapter::is_win10_fallback();
            self.theme_checked = now;
        }
        let dt = self.last_tick.map_or(0.016, |t| (now - t).as_secs_f32()).min(0.05);
        self.last_tick = Some(now);
        let goal = if self.focus { 1.0 } else { 0.0 };
        self.focus_t = if !self.motion || (self.focus_t - goal).abs() < 0.001 {
            goal
        } else {
            goal + (self.focus_t - goal) * (-dt * 16.0).exp()
        };
        if self.changed.is_some_and(|c| c.elapsed().as_secs_f32() * 1000.0 > RESULTS_IN_MS) {
            self.changed = None;
        }
        if self.touch.is_some_and(|t| t.elapsed().as_millis() > TOUCH_END_MS) {
            self.touch = None;
            self.target = self.scroll.clamp(0.0, self.max_scroll);
        }
        if self.touch.is_none() {
            if !self.motion || (self.scroll - self.target).abs() <= 0.3 {
                self.scroll = self.target;
            } else {
                self.scroll = self.target + (self.scroll - self.target) * (-dt * 15.0).exp();
            }
        }
    }

    fn opened(&mut self, hwnd: isize) {
        NOTIFY.store(hwnd, Ordering::Release);
        self.pick_up();
    }

    fn closing(&mut self) {
        NOTIFY.store(0, Ordering::Release);
    }

    fn data(&mut self) {
        self.pick_up();
    }

    fn setting_changed(&mut self) {
        self.dark = crate::sysctl::dark();
        self.high_contrast = crate::sysctl::high_contrast();
        self.win10 = crate::winrust_adapter::is_win10_fallback();
        self.theme_checked = Instant::now();
    }

    fn draw(&mut self, ui: &mut Ui) -> f32 {
        self.draw_panel(ui);
        self.draw_header(ui);
        self.draw_list(ui);
        if let Some(menu) = self.popup.clone() {
            self.draw_popup(ui, &menu);
        }
        self.height
    }

    fn hover(&mut self, id: Option<u32>) {
        if let Some(menu) = self.popup.as_mut() {
            menu.hover = id.filter(|&i| i == ID_POPUP_OPEN || i == ID_POPUP_RUN_ADMIN || i == ID_POPUP_PIN);
        }
    }

    fn click(&mut self, id: u32, _fx: f32) -> Cmd {
        if self.popup.is_some() {
            return match id {
                ID_POPUP_OPEN | ID_POPUP_RUN_ADMIN | ID_POPUP_PIN => self.activate_popup(id),
                _ => {
                    self.popup = None;
                    Cmd::None
                }
            };
        }
        match id {
            ID_SEARCH => {
                self.focus = true;
                self.blink = Instant::now();
                Cmd::None
            }
            ID_MORE => Cmd::Settings,
            _ => match id.checked_sub(ID_APP).and_then(|i| app_index_of(&self.layout, i as usize)) {
                Some(ai) => self.launch(ai),
                None => Cmd::None,
            },
        }
    }

    fn right_click(&mut self, id: u32) -> Cmd {
        if id == ID_POPUP_BACKDROP {
            self.popup = None;
            return Cmd::None;
        }
        if id == ID_POPUP_OPEN || id == ID_POPUP_RUN_ADMIN || id == ID_POPUP_PIN {
            return Cmd::None;
        }
        let Some(cell_idx) = id.checked_sub(ID_APP).map(|i| i as usize) else {
            self.popup = None;
            return Cmd::None;
        };
        let Some(ai) = app_index_of(&self.layout, cell_idx) else {
            self.popup = None;
            return Cmd::None;
        };
        let spec = self.apps[ai].spec.clone();
        if spec == "macdock:settings" {
            self.popup = None;
            return Cmd::Settings;
        }
        self.open_popup(cell_idx, spec);
        Cmd::None
    }

    fn wheel(&mut self, delta: i32) {
        if self.popup.take().is_some() {
            return;
        }
        let touch = delta % 120 != 0 || self.touch.is_some();
        let d = -delta as f32 * if touch { TOUCH } else { NOTCH / 120.0 };
        self.scroll_by(d, touch && self.motion);
    }

    fn char(&mut self, c: char) -> Cmd {
        if let Some(menu) = self.popup.as_ref() {
            if c == '\r' {
                let target = menu.hover.unwrap_or(ID_POPUP_OPEN);
                return self.activate_popup(target);
            }
            self.popup = None;
            return Cmd::None;
        }
        match c {
            '\u{8}' => {
                let mut q = self.query.clone();
                q.pop();
                self.set_query(q);
            }
            '\r' => {
                if let Some(ai) = app_index_of(&self.layout, self.sel).filter(|_| self.kb || !self.query.trim().is_empty()) {
                    return self.launch(ai);
                }
            }
            '\t' => {}
            c if !c.is_control() && self.query.chars().count() < SEARCH_MAX_CHARS => {
                let q = format!("{}{c}", self.query);
                self.set_query(q);
            }
            _ => {}
        }
        Cmd::None
    }

    fn key(&mut self, vk: u32) -> Cmd {
        if let Some(menu) = self.popup.as_mut() {
            const ORDER: [u32; 3] = [ID_POPUP_OPEN, ID_POPUP_RUN_ADMIN, ID_POPUP_PIN];
            match vk {
                0x26 => {
                    let cur = menu.hover.and_then(|id| ORDER.iter().position(|&x| x == id));
                    let next = cur.map_or(ORDER.len() - 1, |i| if i == 0 { ORDER.len() - 1 } else { i - 1 });
                    menu.hover = Some(ORDER[next]);
                }
                0x28 => {
                    let cur = menu.hover.and_then(|id| ORDER.iter().position(|&x| x == id));
                    let next = cur.map_or(0, |i| (i + 1) % ORDER.len());
                    menu.hover = Some(ORDER[next]);
                }
                _ => {}
            }
            return Cmd::None;
        }
        match vk {
            0x25 => self.move_sel(NavDir::Left),
            0x27 => self.move_sel(NavDir::Right),
            0x26 => self.move_sel(NavDir::Up),
            0x28 => self.move_sel(NavDir::Down),
            0x21 => self.page_by(-0.8 * self.metrics.view_h),
            0x22 => self.page_by(0.8 * self.metrics.view_h),
            0x24 => {
                if self.kb || !self.query.trim().is_empty() {
                    self.kb = true;
                    self.sel = 0;
                    self.desired_col = Some(0);
                    self.target = 0.0;
                    if !self.motion {
                        self.scroll = 0.0;
                    }
                    self.last_tick = None;
                } else {
                    self.scroll_by(-self.max_scroll - 100.0, false);
                }
            }
            0x23 => {
                if self.kb || !self.query.trim().is_empty() {
                    if self.layout.total_cells > 0 {
                        let (next, dc) = move_selection(&self.layout, self.cols, self.sel, self.desired_col, NavDir::End);
                        self.kb = true;
                        self.sel = next;
                        self.desired_col = dc;
                        self.target = self.max_scroll;
                        if !self.motion {
                            self.scroll = self.target;
                        }
                        self.last_tick = None;
                    }
                } else {
                    self.scroll_by(self.max_scroll + 100.0, false);
                }
            }
            _ => {}
        }
        Cmd::None
    }

    fn escape(&mut self) -> Cmd {
        if self.popup.take().is_some() {
            return Cmd::None;
        }
        match step_escape(!self.query.is_empty(), self.kb || self.focus) {
            EscapeOutcome::ClearQuery => {
                self.set_query(String::new());
                self.focus = true;
                Cmd::None
            }
            EscapeOutcome::ClearFocus => {
                self.kb = false;
                self.desired_col = None;
                self.focus = false;
                Cmd::None
            }
            EscapeOutcome::Close => Cmd::Close,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps_model::{classify_with_folder_hint, Category, SectionKind};

    fn apps(names: &[&str], recent: &[&str]) -> Apps {
        let list = names.iter().map(|n| App { name: n.to_string(), spec: format!("shell:AppsFolder\\{n}"), icon: None }).collect();
        let rec = recent.iter().map(|n| format!("shell:AppsFolder\\{n}")).collect();
        let mut a = Apps::empty(list, rec, false);
        a.sort_out();
        a
    }

    #[test]
    fn categories_from_names() {
        assert_eq!(classify_with_folder_hint("Visual Studio Code", "shell:AppsFolder\\vsc", None), Category::DeveloperTools);
        assert_eq!(classify_with_folder_hint("Discord", "shell:AppsFolder\\discord", None), Category::Social);
        assert_eq!(classify_with_folder_hint("Spotify", "shell:AppsFolder\\spotify", None), Category::Entertainment);
        assert_eq!(classify_with_folder_hint("Steam", "shell:AppsFolder\\steam", None), Category::Games);
        assert_eq!(classify_with_folder_hint("Google Chrome", "shell:AppsFolder\\chrome", None), Category::InternetBrowsers);
        assert_eq!(classify_with_folder_hint("Adobe Photoshop 2025", "shell:AppsFolder\\ps", None), Category::Creativity);
        assert_eq!(classify_with_folder_hint("Task Manager", "shell:AppsFolder\\tm", None), Category::WindowsSystem);
        assert_eq!(classify_with_folder_hint("Weather", "shell:AppsFolder\\w", None), Category::InformationReading);
        assert_eq!(classify_with_folder_hint("Activity Tracker", "shell:AppsFolder\\at", None), Category::Other);
    }

    #[test]
    fn recents_grouped_sections_and_search_escape() {
        let mut a = apps(
            &["Arke", "Discord", "Notepad", "Spotify", "Steam", "WinRust Settings", "Zed"],
            &["Spotify", "Notepad", "Gone App"],
        );
        let kinds: Vec<SectionKind> = a.layout.sections.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            vec![
                SectionKind::Recent,
                SectionKind::Letter('A'),
                SectionKind::Letter('D'),
                SectionKind::Letter('S'),
                SectionKind::Letter('W'),
                SectionKind::Letter('Z'),
            ]
        );
        assert_eq!(a.layout.sections[0].items.len(), 1);
        assert_eq!(a.apps[a.layout.sections[0].items[0]].name, "Spotify");
        assert_eq!(a.apps[a.layout.sections[1].items[0]].name, "Arke");
        assert_eq!(a.layout.sections.len(), 6);
        assert_eq!(a.layout.total_cells, 7);
        a.set_query("st".into());
        assert_eq!(a.layout.sections.len(), 1);
        assert_eq!(a.layout.sections[0].kind, SectionKind::SearchResults);
        let first = app_index_of(&a.layout, 0).unwrap();
        assert_eq!(a.apps[first].name, "Steam");
        // 3-step Escape FSM: query -> focus -> close.
        assert!(matches!(a.escape(), Cmd::None));
        assert!(a.query.is_empty() && a.focus);
        assert!(matches!(a.escape(), Cmd::None));
        assert!(!a.focus && !a.kb);
        assert!(matches!(a.escape(), Cmd::Close));
    }

    #[test]
    fn popup_menu_option_a_and_escape_precedence() {
        let mut list: Vec<App> = ["Discord", "Steam"]
            .iter()
            .map(|n| App { name: n.to_string(), spec: format!("shell:AppsFolder\\{n}"), icon: None })
            .collect();
        list.push(App { name: "MacDock Settings".into(), spec: "macdock:settings".into(), icon: None });
        let mut a = Apps::empty(list, Vec::new(), false);
        a.sort_out();
        assert!(!a.redraw_on_move());
        assert!(matches!(a.right_click(ID_APP), Cmd::None));
        assert!(a.popup.is_some());
        // Esc dismisses popup first without touching search focus.
        assert!(matches!(a.escape(), Cmd::None));
        assert!(a.popup.is_none() && a.focus);
        // Right-click -> Run as administrator emits Cmd::LaunchAdmin.
        assert!(matches!(a.right_click(ID_APP), Cmd::None));
        assert!(matches!(a.click(ID_POPUP_RUN_ADMIN, 0.0), Cmd::LaunchAdmin(_)));
        assert!(a.popup.is_none());
        // Right-click -> Keep in Dock emits Cmd::Pin.
        assert!(matches!(a.right_click(ID_APP), Cmd::None));
        assert!(matches!(a.click(ID_POPUP_PIN, 0.0), Cmd::Pin(_)));
        assert!(a.popup.is_none());
        // `macdock:settings` is hidden in grouped browse view, and right-clicking it in search results returns `Cmd::Settings` directly.
        assert!(!(0..a.layout.total_cells)
            .any(|c| app_index_of(&a.layout, c).is_some_and(|i| a.apps[i].spec == "macdock:settings")));
        a.set_query("macdock".into());
        let settings_cell = (0..a.layout.total_cells)
            .find(|&c| app_index_of(&a.layout, c).is_some_and(|i| a.apps[i].spec == "macdock:settings"))
            .unwrap();
        assert!(matches!(a.right_click(ID_APP + settings_cell as u32), Cmd::Settings));
        assert!(a.popup.is_none());
    }

    #[test]
    fn quarter_screen_layout_and_theme() {
        use windows::Win32::Foundation::RECT;
        let mut a = apps(&["Calculator"], &[]);
        let area = RECT { left: -2560, top: 0, right: 0, bottom: 1440 };
        a.fit_work_area(area, 1.5);
        assert_eq!(a.centered_work_area(), Some((area, 1.5)));
        assert_eq!(((a.width() - 2.0 * MARGIN) * 1.5).round(), 1280.0);
        // 960 * 0.58 = 556.8 clamped to APPS_WINDOW_HEIGHT_DIP (560.0) -> 840 px at 150% (ADR-R1-04).
        assert_eq!(((a.glass().unwrap() + 2.0 * PAD.1) * 1.5).round(), 840.0);
        assert_eq!(a.cols, 8);
        a.high_contrast = false;
        a.win10 = false;
        let sample = |a: &mut Apps, dark| {
            a.dark = dark;
            let (w, _, px) = crate::flyout::snapshot_glass(a, 1.0);
            (px[((350 * w + 100) * 4) as usize], a.ink(255).0)
        };
        let (paper, ink) = sample(&mut a, false);
        assert!(paper > ink + 100);
        let (paper, ink) = sample(&mut a, true);
        assert!(ink > paper + 100);
        // High Contrast Light never emits `#1AEBFFFF`.
        a.high_contrast = true;
        a.dark = false;
        assert_eq!(a.hc_border(), (0x00, 0x00, 0x00, 0xFF));
        assert_eq!(a.hc_focus(), (0x00, 0x00, 0x80, 0xFF));
        a.dark = true;
        assert_eq!(a.hc_border(), (0x1A, 0xEB, 0xFF, 0xFF));
        assert_eq!(a.hc_focus(), (0xFF, 0xFF, 0x00, 0xFF));
    }

    #[test]
    fn scrolling_stays_in_range() {
        let names: Vec<String> = (0..80).map(|i| format!("App {i:02}")).collect();
        let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let mut a = apps(&refs, &[]);
        assert!(a.max_scroll > 0.0);
        a.wheel(-120 * 50);
        assert_eq!(a.target, a.max_scroll);
        a.wheel(120 * 100);
        assert_eq!(a.target, 0.0);
        for _ in 0..40 {
            a.key(0x28);
        }
        let (_, y) = cell_xy(&a.layout, a.sel, a.cols, a.metrics.cell_w).unwrap();
        assert!(y + CELL_H <= a.target + a.metrics.view_h + 8.5 && y >= a.target - 0.5, "y {y} target {}", a.target);
    }

    /// The Apps window with the real app list on a dark backdrop: target/apps.png
    /// (cargo test apps_snapshot -- --ignored).
    #[test]
    #[ignore]
    fn apps_snapshot() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let cfg = crate::config::Config::load();
        crate::i18n::set(&cfg.language);
        crate::gfx::set_interface_font(&cfg.interface_font);
        crate::launchpad::load_now();
        let mut a = Apps::empty(Vec::new(), load_recents(), false);
        let (area, dpi) = crate::display::cursor_work_area();
        a.fit_work_area(area, dpi);
        a.pick_up();
        assert!(a.apps.len() > 10, "only {} apps", a.apps.len());
        let (w, h, px) = crate::flyout::snapshot_glass(&mut a, dpi as f32);
        let path = format!(r"{}\target\apps.png", env!("CARGO_MANIFEST_DIR"));
        assert!(crate::gfx::save_png(&path, w, h, &px));
    }
}
