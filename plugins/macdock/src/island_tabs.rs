//! Immediate-mode 4-tab Dynamic Island content host (`IslandTabs`) implementing
//! `crate::island_fsm::IslandTabHost` and `crate::island::IslandTabRenderer` (`R4`–`R5`).
//!
//! Renders strictly `4` fixed tabs (`0` tab #5, `H-07`) inside the locked `360 × 220 DIP`
//! content slot with 1:1 visual parity against `DSG4-M05`–`M09` and `DSG4-M13`:
//! - `Tab #1 / Music = 0` (`DSG4-M05`)
//! - `Tab #2 / Notifications = 1` (`DSG4-M06`, `ADR-09` Opsi A)
//! - `Tab #3 / Calendar = 2` (`DSG4-M07`, `ADR-08`, `H-06`)
//! - `Tab #4 / HardwareMonitor = 3` (`DSG4-M08`, `DSG4-M09`, `ADR-10`)
//!
//! Performs **zero** disk I/O (drive persistence is handed off via `take_dirty_disk_drive()`),
//! **zero** outbound HTTP, and **zero** blocking WinRT/COM calls on the UI thread.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::System::SystemInformation::GetTickCount64;

use crate::fly_cal;
use crate::flyout::rgba4;
use crate::i18n::{self, Lang};
use crate::island::{
    IslandTabRenderer, IslandUi, BORING_CONTENT_H_DIP, BORING_CONTENT_W_DIP,
};
use crate::island_cal_model::{build_month_grid, step_month, week_strip, weekday, weekday_order};
use crate::island_fsm::{
    resolve_async_state, IslandAction, IslandAsyncState, IslandCollapsedSummary, IslandRenderCtx,
    IslandTabHost, IslandTabId, IslandVisualMode, ISLAND_MASK_HWMON, ISLAND_MASK_MUSIC,
    ISLAND_MASK_NOTIFICATIONS, ISLAND_MASK_SUMMARY,
};
use crate::island_hwmon::{HwMonService, HwMonStatus};
use crate::island_hwmon_model::{
    bar_color_tier, disk_pct, format_bytes, format_temp_c, ram_pct, usage_frac, BarColorTier,
    DriveSelector, HwMonSnapshot,
};
use crate::island_media_model::{
    clamp_seek_fraction, estimate_position, format_mm_ss, steady_position, timeline_progress,
    MusicAction,
};
use crate::island_notif::{NotifService, NotifSnapshot};
use crate::island_notif_model::NotifAccessState;
use crate::media_service::{self, MediaSnapshot, MediaStatus, SUB_ISLAND, SUB_SUMMARY};
use crate::visual_tokens::{
    COLOR_ACCENT_BLUE, COLOR_ACCENT_BLUE_HOVER_HC, COLOR_APPS_EMPTY_DARK, COLOR_BADGE_RED,
    COLOR_HC_DARK_BG, COLOR_HC_DARK_BORDER, COLOR_HC_DARK_FG, COLOR_HC_DARK_FOCUS,
    COLOR_HC_LIGHT_BG, COLOR_HC_LIGHT_BORDER, COLOR_HC_LIGHT_FG, COLOR_HC_LIGHT_FOCUS,
    COLOR_INK_LIGHT_PRIMARY, COLOR_INK_LIGHT_SECONDARY, COLOR_INK_ON_ACCENT_DEEP,
    COLOR_ISLAND_BAR_TRACK, COLOR_ISLAND_CAL_AWAY, COLOR_ISLAND_CTA_HOVER,
    COLOR_ISLAND_TEXT_MUTED, COLOR_POWER_DIVIDER, COLOR_STATUS_WARN, COLOR_TINT_GREEN,
    COLOR_TINT_ORANGE, COLOR_TINT_PURPLE, COLOR_WIN10_HAIRLINE_DARK, FLYOUT_BORDER_COLOR,
    HC_BORDER_WIDTH_DIP,
};

type Rgba = (u8, u8, u8, u8);

/// Canonical token `component.dynamic_island.music_bar_fill_rgba8` (`#0A84FFFF`).
const MUSIC_BAR_FILL_RGBA8: [u8; 4] = COLOR_ACCENT_BLUE;

// Complementary micro-tokens tagged with their exact `design-tokens.json` v3.0.0 paths.
/// `component.dynamic_island.hwmon_card_fill_rgba8` / `notif_row_fill_rgba8`
const COL_CARD_FILL: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x14];
/// `component.dynamic_island.hwmon_card_border_rgba8` / `notif_row_border_rgba8`
const COL_CARD_BORDER: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x1F];
/// `component.dynamic_island.tab_strip_bg_rgba8` (dimmed surface / scrollbar track)
const COL_WHITE_06: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x0F];
/// `component.dynamic_island.tab_hover_fill_rgba8`
const COL_WHITE_10: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x1A];
/// `component.dynamic_island.cta_secondary_fill_rgba8`
const COL_WHITE_12: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x1F];
/// `component.dynamic_island.rim_transparent_rgba8`
const COL_WHITE_14: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x24];
/// `component.dynamic_island.cta_secondary_hover_fill_rgba8`
const COL_WHITE_18: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x2E];
/// `component.dynamic_island.cal_outside_ink_rgba8`
const COL_WHITE_44: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x70];
/// `primitive.color.neutral.white_100`
const COL_WHITE_100: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xFF];
/// `semantic.color.status.tray_filter_banner_border` (BR Disk active click border, `DSG4-M08`)
const COL_DISK_ACTIVE_BORDER: [u8; 4] = [0xFF, 0x9F, 0x0A, 0x8C];

// Unified with `crate::visual_tokens` (`v3.1.0`, M-D4)
const COLOR_ISLAND_SKELETON_FILL: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_SKELETON_FILL;
const COLOR_ISLAND_SKELETON_HIGHLIGHT: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_SKELETON_HIGHLIGHT;
const COLOR_ISLAND_SKELETON_BORDER: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_SKELETON_BORDER;
const COLOR_ISLAND_SPINNER_ARC: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_SPINNER_ARC;
const COLOR_ISLAND_SPINNER_TRACK: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_SPINNER_TRACK;
const COLOR_ISLAND_ASYNC_TITLE: [u8; 4] = [0xF5, 0xF5, 0xF7, 0xFF];
const COLOR_ISLAND_ASYNC_MUTED: [u8; 4] = [0xAE, 0xAE, 0xB2, 0xFF];
const COLOR_ISLAND_UNAVAIL_BG: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_UNAVAIL_BG;
const COLOR_ISLAND_UNAVAIL_BORDER: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_UNAVAIL_BORDER;
const COLOR_ISLAND_UNAVAIL_TITLE: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_UNAVAIL_TITLE;
const COLOR_ISLAND_UNAVAIL_BODY: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_UNAVAIL_BODY;
const COLOR_ISLAND_TIMEOUT_BG: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_TIMEOUT_BG;
const COLOR_ISLAND_TIMEOUT_BORDER: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_TIMEOUT_BORDER;
const COLOR_ISLAND_TIMEOUT_TITLE: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_TIMEOUT_TITLE;
const COLOR_ISLAND_TIMEOUT_BODY: [u8; 4] = [0xF5, 0xF5, 0xF7, 0xFF];
const COLOR_ISLAND_RETRY_FILL: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_RETRY_FILL;
const COLOR_ISLAND_RETRY_HOVER: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_RETRY_HOVER_FILL;
const COLOR_ISLAND_RETRY_INK: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_RETRY_INK;
const ISLAND_SKELETON_R_DIP: f32 = crate::visual_tokens::ISLAND_SKELETON_RADIUS_DIP;
const ISLAND_ASYNC_CARD_R_DIP: f32 = crate::visual_tokens::ISLAND_ASYNC_CARD_RADIUS_DIP;

// Hit-test spot IDs inside the BoringNotch 492 × 138 DIP content slot.
const ID_MUSIC_SEEK: u32 = 10;
const ID_MUSIC_PREV: u32 = 11;
const ID_MUSIC_PLAY: u32 = 12;
const ID_MUSIC_NEXT: u32 = 13;
const ID_MUSIC_REFRESH: u32 = 14;
const ID_MUSIC_RETRY: u32 = 15;
const ID_HOME_CAL: u32 = 16;

const ID_NOTIF_SETTINGS: u32 = 20;
const ID_NOTIF_CENTER: u32 = 21;
const ID_NOTIF_CLEAR: u32 = 22;
const ID_NOTIF_RETRY: u32 = 23;
const ID_NOTIF_DISMISS_BASE: u32 = 1_000;

const ID_CAL_TITLE: u32 = 30;
const ID_CAL_PREV: u32 = 31;
const ID_CAL_NEXT: u32 = 32;
const ID_CAL_SETTINGS: u32 = 33;

const ID_HWMON_DISK: u32 = 40;
const ID_HWMON_RETRY: u32 = 41;

// BoringNotch Home (Music left + Mini Week Calendar right) geometry (`492 × 138 DIP`).
const SEEK_X: f32 = 120.0;
const SEEK_Y: f32 = 60.0;
const SEEK_W: f32 = 190.0;
const SEEK_H: f32 = 22.0;
const MUSIC_PREV_RECT: [f32; 4] = [163.0, 98.0, 28.0, 28.0];
const MUSIC_PLAY_RECT: [f32; 4] = [199.0, 96.0, 32.0, 32.0];
const MUSIC_NEXT_RECT: [f32; 4] = [239.0, 98.0, 28.0, 28.0];
const MUSIC_CTA_RECT: [f32; 4] = [120.0, 94.0, 112.0, 26.0];
const HOME_CAL_RECT: [f32; 4] = [332.0, 10.0, 160.0, 118.0];

// Notifications tab geometry (`492 × 138 DIP`).
const NOTIF_CLEAR_RECT: [f32; 4] = [418.0, 0.0, 70.0, 24.0];
const NOTIF_LIST_Y: f32 = 26.0;
const NOTIF_LIST_W: f32 = 482.0;
const NOTIF_LIST_H: f32 = BORING_CONTENT_H_DIP - NOTIF_LIST_Y; // 112.0 DIP
const NOTIF_CARD_H: f32 = 42.0;
const NOTIF_WHEEL_STEP: f32 = 36.0;
const NOTIF_SETTINGS_RECT: [f32; 4] = [76.0, 104.0, 166.0, 26.0];
const NOTIF_CENTER_RECT: [f32; 4] = [252.0, 104.0, 166.0, 26.0];
const NOTIF_UNSPEC_CENTER_RECT: [f32; 4] = [160.0, 104.0, 172.0, 26.0];
const NOTIF_RETRY_RECT: [f32; 4] = [120.0, 104.0, 110.0, 26.0];
const NOTIF_TO_SETTINGS_RECT: [f32; 4] = [240.0, 104.0, 172.0, 26.0];

// Full Month Calendar tab geometry (`492 × 138 DIP`).
const CAL_LEFT_W: f32 = 172.0;
const CAL_PREV_RECT: [f32; 4] = [118.0, 2.0, 24.0, 24.0];
const CAL_NEXT_RECT: [f32; 4] = [146.0, 2.0, 24.0, 24.0];
const CAL_SETTINGS_RECT: [f32; 4] = [0.0, 108.0, 170.0, 26.0];
const CAL_INSET_X: f32 = 188.0;
const CAL_CELL_W: f32 = 43.4;
const CAL_HEADER_H: f32 = 24.0;
const CAL_GRID_Y: f32 = 18.0;
const CAL_ROW_H: f32 = 19.5;

// Hardware Monitor 4-column horizontal row geometry (`492 × 138 DIP`).
const HWMON_CARD_W: f32 = 117.0;
const HWMON_CARD_H: f32 = 122.0;
const HWMON_CARD_Y: f32 = 8.0;
const HWMON_CARD_GAP: f32 = 8.0;
const HWMON_CARD_R: f32 = 12.0;
const HWMON_BAR_X: f32 = 10.0;
const HWMON_BAR_Y: f32 = 90.0;
const HWMON_BAR_W: f32 = 97.0;
const HWMON_BAR_H: f32 = 6.0;
const HWMON_BAR_R: f32 = 3.0;
const HWMON_TIMEOUT_BANNER_RECT: [f32; 4] = [0.0, 108.0, 492.0, 26.0];
const HWMON_TIMEOUT_RETRY_RECT: [f32; 4] = [416.0, 110.0, 72.0, 22.0];

const URI_NOTIF_SETTINGS: &str = "ms-settings:notifications";
const URI_ACTION_CENTER: &str = "ms-actioncenter:";
const URI_DATETIME_SETTINGS: &str = "ms-settings:dateandtime";

#[derive(Clone, Copy)]
struct Palette {
    border_w: f32,
    text_primary: Rgba,
    text_secondary: Rgba,
    text_muted_bare: Rgba,
    /// Secondary ink inside nested `#FFFFFF14` cards (`A11Y-07`: `#FFFFFFB0` on Win10 Dark).
    text_card_secondary: Rgba,
    /// Muted ink inside nested `#FFFFFF14` cards (`A11Y-07`: `#FFFFFFB0` on Win10 Dark).
    text_card_muted: Rgba,
    na_ink: Rgba,
    /// Bare empty-state ink on `Tab #1 / Music = 0` (`#AEAEB2FF` Win11, `#FFFFFF98` Win10 Fallback).
    music_empty_ink: Rgba,
    card_fill: Rgba,
    card_hover: Rgba,
    card_border: Rgba,
    /// Notification row border (`#FFFFFF1F` Win11, `#FFFFFF38` Win10 Fallback per `dsg4_sa3` §4).
    notif_card_border: Rgba,
    card_hover_border: Rgba,
    ctrl_fill: Rgba,
    ctrl_hover: Rgba,
    dim_fill: Rgba,
    #[allow(dead_code)]
    dim_ink: Rgba,
    divider: Rgba,
    bar_track: Rgba,
    bar_track_border: Rgba,
    music_bar_fill: Rgba,
    knob_fill: Rgba,
    play_fill: Rgba,
    play_ink: Rgba,
    cta_primary_fill: Rgba,
    cta_primary_hover: Rgba,
    cta_primary_ink: Rgba,
    cta_secondary_fill: Rgba,
    cta_secondary_hover: Rgba,
    cta_secondary_border: Rgba,
    cta_secondary_ink: Rgba,
    denied_icon: Rgba,
    count_pill: Rgba,
    scroll_track: Rgba,
    scroll_thumb: Rgba,
    today_fill: Rgba,
    today_ink: Rgba,
    away_ink: Rgba,
    cal_outside: Rgba,
    disk_active_border: Rgba,
    cpu_bar: Rgba,
    gpu_bar: Rgba,
    ram_bar: Rgba,
    disk_bar: Rgba,
    warn_bar: Rgba,
    danger_bar: Rgba,
    is_hc: bool,
}

impl Palette {
    fn for_mode(mode: IslandVisualMode) -> Self {
        match mode {
            IslandVisualMode::Win11Dark => Self {
                border_w: 1.0,
                text_primary: rgba4(COLOR_INK_LIGHT_PRIMARY),
                text_secondary: rgba4(COLOR_INK_LIGHT_SECONDARY),
                text_muted_bare: rgba4(COLOR_ISLAND_TEXT_MUTED),
                text_card_secondary: rgba4(COLOR_INK_LIGHT_SECONDARY),
                text_card_muted: rgba4(COLOR_ISLAND_TEXT_MUTED),
                na_ink: rgba4(COLOR_INK_LIGHT_SECONDARY),
                music_empty_ink: rgba4(COLOR_INK_LIGHT_SECONDARY),
                card_fill: rgba4(COL_CARD_FILL),
                card_hover: rgba4(COL_WHITE_10),
                card_border: rgba4(COL_CARD_BORDER),
                notif_card_border: rgba4(COL_CARD_BORDER),
                card_hover_border: rgba4(COLOR_WIN10_HAIRLINE_DARK),
                ctrl_fill: rgba4(COL_CARD_FILL),
                ctrl_hover: rgba4(COL_WHITE_14),
                dim_fill: rgba4(COL_WHITE_06),
                dim_ink: rgba4(COL_WHITE_44),
                divider: rgba4(COLOR_POWER_DIVIDER),
                bar_track: rgba4(COLOR_ISLAND_BAR_TRACK),
                bar_track_border: rgba4(COLOR_POWER_DIVIDER),
                music_bar_fill: rgba4(MUSIC_BAR_FILL_RGBA8),
                knob_fill: rgba4(COL_WHITE_100),
                play_fill: rgba4(MUSIC_BAR_FILL_RGBA8),
                play_ink: rgba4(COLOR_INK_ON_ACCENT_DEEP),
                cta_primary_fill: rgba4(COLOR_ACCENT_BLUE_HOVER_HC),
                cta_primary_hover: rgba4(COLOR_ISLAND_CTA_HOVER),
                cta_primary_ink: rgba4(COL_WHITE_100),
                cta_secondary_fill: rgba4(COL_WHITE_12),
                cta_secondary_hover: rgba4(COL_WHITE_18),
                cta_secondary_border: rgba4(FLYOUT_BORDER_COLOR),
                cta_secondary_ink: rgba4(COLOR_INK_LIGHT_PRIMARY),
                denied_icon: rgba4(COLOR_TINT_ORANGE),
                count_pill: rgba4(COL_WHITE_12),
                scroll_track: rgba4(COL_WHITE_06),
                scroll_thumb: rgba4(COLOR_WIN10_HAIRLINE_DARK),
                today_fill: rgba4(COLOR_ACCENT_BLUE),
                today_ink: rgba4(COLOR_INK_ON_ACCENT_DEEP),
                away_ink: rgba4(COLOR_ISLAND_CAL_AWAY),
                cal_outside: rgba4(COL_WHITE_44),
                disk_active_border: rgba4(COL_DISK_ACTIVE_BORDER),
                cpu_bar: rgba4(COLOR_ACCENT_BLUE),
                gpu_bar: rgba4(COLOR_TINT_PURPLE),
                ram_bar: rgba4(COLOR_TINT_GREEN),
                disk_bar: rgba4(COLOR_TINT_ORANGE),
                warn_bar: rgba4(COLOR_STATUS_WARN),
                danger_bar: rgba4(COLOR_BADGE_RED),
                is_hc: false,
            },
            IslandVisualMode::Win10Fallback => {
                // `A11Y-07`: promote nested-card secondary/muted ink to `#FFFFFFB0` (`5.21:1` over Win10 Dark card).
                let card_ink = rgba4(COLOR_APPS_EMPTY_DARK);
                Self {
                    text_card_secondary: card_ink,
                    text_card_muted: card_ink,
                    na_ink: card_ink,
                    music_empty_ink: rgba4(COLOR_ISLAND_TEXT_MUTED),
                    notif_card_border: rgba4(COLOR_WIN10_HAIRLINE_DARK),
                    ..Self::for_mode(IslandVisualMode::Win11Dark)
                }
            }
            IslandVisualMode::HighContrastDark => {
                let bg = rgba4(COLOR_HC_DARK_BG);
                let fg = rgba4(COLOR_HC_DARK_FG);
                let focus = rgba4(COLOR_HC_DARK_FOCUS);
                let border = rgba4(COLOR_HC_DARK_BORDER);
                Self {
                    border_w: HC_BORDER_WIDTH_DIP,
                    text_primary: fg,
                    text_secondary: fg,
                    text_muted_bare: fg,
                    text_card_secondary: fg,
                    text_card_muted: fg,
                    na_ink: fg,
                    music_empty_ink: fg,
                    card_fill: bg,
                    card_hover: bg,
                    card_border: border,
                    notif_card_border: border,
                    card_hover_border: focus,
                    ctrl_fill: bg,
                    ctrl_hover: bg,
                    dim_fill: bg,
                    dim_ink: fg,
                    divider: border,
                    bar_track: bg,
                    bar_track_border: border,
                    music_bar_fill: focus,
                    knob_fill: fg,
                    play_fill: focus,
                    play_ink: bg,
                    cta_primary_fill: focus,
                    cta_primary_hover: focus,
                    cta_primary_ink: bg,
                    cta_secondary_fill: bg,
                    cta_secondary_hover: bg,
                    cta_secondary_border: border,
                    cta_secondary_ink: fg,
                    denied_icon: focus,
                    count_pill: bg,
                    scroll_track: bg,
                    scroll_thumb: fg,
                    today_fill: focus,
                    today_ink: bg,
                    away_ink: border,
                    cal_outside: fg,
                    disk_active_border: focus,
                    cpu_bar: focus,
                    gpu_bar: border,
                    ram_bar: fg,
                    disk_bar: focus,
                    warn_bar: focus,
                    danger_bar: border,
                    is_hc: true,
                }
            }
            IslandVisualMode::HighContrastLight => {
                // `A11Y-04`: strictly zero `#1AEBFF` in HC Light.
                let bg = rgba4(COLOR_HC_LIGHT_BG);
                let fg = rgba4(COLOR_HC_LIGHT_FG);
                let focus = rgba4(COLOR_HC_LIGHT_FOCUS);
                let border = rgba4(COLOR_HC_LIGHT_BORDER);
                Self {
                    border_w: HC_BORDER_WIDTH_DIP,
                    text_primary: fg,
                    text_secondary: fg,
                    text_muted_bare: fg,
                    text_card_secondary: fg,
                    text_card_muted: fg,
                    na_ink: fg,
                    music_empty_ink: fg,
                    card_fill: bg,
                    card_hover: bg,
                    card_border: border,
                    notif_card_border: border,
                    card_hover_border: focus,
                    ctrl_fill: bg,
                    ctrl_hover: bg,
                    dim_fill: bg,
                    dim_ink: fg,
                    divider: border,
                    bar_track: bg,
                    bar_track_border: border,
                    music_bar_fill: focus,
                    knob_fill: bg,
                    play_fill: focus,
                    play_ink: bg,
                    cta_primary_fill: focus,
                    cta_primary_hover: focus,
                    cta_primary_ink: bg,
                    cta_secondary_fill: bg,
                    cta_secondary_hover: bg,
                    cta_secondary_border: border,
                    cta_secondary_ink: fg,
                    denied_icon: focus,
                    count_pill: bg,
                    scroll_track: bg,
                    scroll_thumb: fg,
                    today_fill: focus,
                    today_ink: bg,
                    away_ink: focus,
                    cal_outside: fg,
                    disk_active_border: focus,
                    cpu_bar: focus,
                    gpu_bar: fg,
                    ram_bar: focus,
                    disk_bar: fg,
                    warn_bar: focus,
                    danger_bar: fg,
                    is_hc: true,
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// Stateful host for all 4 Dynamic Island tabs (`Music`, `Notifications`, `Calendar`, `HardwareMonitor`).
pub struct IslandTabs {
    open: bool,
    active_tab: IslandTabId,
    fullscreen_paused: bool,

    // Tab #1 / Music = 0
    media: Option<Arc<MediaSnapshot>>,
    last_media_key: Option<(String, String)>,
    last_shown_media_ms: Option<u64>,

    // Tab #2 / Notifications = 1
    notif: NotifService,
    notif_snap: NotifSnapshot,
    notif_scroll: f32,
    notif_max_scroll: f32,
    notif_dismiss_hits: Vec<(u32, Rect)>,

    // Tab #3 / Calendar = 2
    cal_year: i32,
    cal_month: i32,
    cal_week_start: u8,
    cal_title_w: f32,

    // Tab #4 / HardwareMonitor = 3
    hwmon: HwMonService,
    hwmon_snap: HwMonSnapshot,
    drives: DriveSelector,
    dirty_disk_drive: Option<Option<char>>,
    disk_just_clicked: bool,

    // Hover tracking for selective repaints (zero hover-expand)
    last_hover_id: Option<u32>,
    last_seek_hover: bool,
}

impl IslandTabs {
    /// Constructs the 4-tab host seeded with `config.island_disk_drive` (`None` -> `C:`).
    pub fn new(initial_disk_drive: Option<char>) -> Self {
        media_service::set_subscribed(SUB_SUMMARY, true);
        let (media, _) = media_service::latest();
        let notif = NotifService::new();
        let notif_snap = notif.snapshot();
        let (cal_year, cal_month, _) = fly_cal::today();
        Self {
            open: false,
            active_tab: IslandTabId::Music,
            fullscreen_paused: false,
            media,
            last_media_key: None,
            last_shown_media_ms: None,
            notif,
            notif_snap,
            notif_scroll: 0.0,
            notif_max_scroll: 0.0,
            notif_dismiss_hits: Vec::new(),
            cal_year,
            cal_month,
            cal_week_start: 0, // Sunday default matching `DSG4-M07` & `fly_cal.rs`
            cal_title_w: 112.0,
            hwmon: HwMonService::new(),
            hwmon_snap: HwMonSnapshot::default(),
            drives: DriveSelector::new(initial_disk_drive),
            dirty_disk_drive: None,
            disk_just_clicked: false,
            last_hover_id: None,
            last_seek_hover: false,
        }
    }

    fn sync_music_state(&mut self) {
        self.media = media_service::latest().0;
        let key = self
            .media
            .as_ref()
            .map(|s| (s.title.clone(), s.artist.clone()));
        if key != self.last_media_key {
            self.last_media_key = key;
            self.last_shown_media_ms = None;
        }
    }

    fn sync_hwmon_state(&mut self) {
        self.hwmon_snap = self.hwmon.snapshot();
        self.drives.reconcile(self.hwmon_snap.drives.clone());
    }

    fn draw_spinner(ui: &mut IslandUi<'_>, cx: f32, cy: f32, pal: &Palette, reduce_motion: bool) {
        let track = if pal.is_hc { pal.card_border } else { rgba4(COLOR_ISLAND_SPINNER_TRACK) };
        let arc = if pal.is_hc { pal.cta_primary_fill } else { rgba4(COLOR_ISLAND_SPINNER_ARC) };
        ui.outline(cx - 9.0, cy - 9.0, 18.0, 18.0, 9.0, 2.0, track);
        // Static indicator dot on ring when reduce_motion is true; lightweight arc highlight otherwise.
        let (dx, dy) = if reduce_motion {
            (0.0, -9.0)
        } else {
            let phase = (unsafe { GetTickCount64() } % 1_200) as f32 / 1_200.0;
            let ang = phase * std::f32::consts::TAU;
            (ang.sin() * 9.0, -ang.cos() * 9.0)
        };
        ui.circle(cx + dx, cy + dy, 2.5, arc);
    }

    fn draw_skeleton_block(ui: &mut IslandUi<'_>, x: f32, y: f32, w: f32, h: f32, pal: &Palette, reduce_motion: bool) {
        let fill = if pal.is_hc {
            pal.card_fill
        } else if reduce_motion {
            rgba4(COLOR_ISLAND_SKELETON_FILL)
        } else {
            let tick = (unsafe { GetTickCount64() } / 600) & 1;
            if tick == 0 {
                rgba4(COLOR_ISLAND_SKELETON_FILL)
            } else {
                rgba4(COLOR_ISLAND_SKELETON_HIGHLIGHT)
            }
        };
        let border = if pal.is_hc { pal.card_border } else { rgba4(COLOR_ISLAND_SKELETON_BORDER) };
        ui.fill(x, y, w, h, ISLAND_SKELETON_R_DIP, fill);
        ui.outline(x, y, w, h, ISLAND_SKELETON_R_DIP, 1.0, border);
    }

    fn draw_retry_cta(ui: &mut IslandUi<'_>, id: u32, r: Rect, label: &str, pal: &Palette) {
        let hov = ui.hit(id, r.x, r.y, r.w, r.h);
        let (bg, ink) = if pal.is_hc {
            (pal.cta_primary_fill, pal.cta_primary_ink)
        } else {
            (
                if hov { rgba4(COLOR_ISLAND_RETRY_HOVER) } else { rgba4(COLOR_ISLAND_RETRY_FILL) },
                rgba4(COLOR_ISLAND_RETRY_INK),
            )
        };
        ui.fill(r.x, r.y, r.w, r.h, 8.0, bg);
        if pal.is_hc {
            ui.outline(r.x, r.y, r.w, r.h, 8.0, pal.border_w, pal.card_border);
        }
        let max_w = (r.w - 12.0).max(0.0);
        let tw = ui.text_w(label, 11.0, 600).min(max_w);
        ui.text_mid(r.x + (r.w - tw) * 0.5, r.y + r.h * 0.5, label, 11.0, 600, ink, max_w);
    }

    fn draw_music(&mut self, ui: &mut IslandUi<'_>, pal: &Palette, reduce_motion: bool) {
        if let Some(snap) = self.media.clone() {
            self.draw_music_ready(ui, pal, &snap, reduce_motion);
        } else {
            let st = media_service::status();
            let async_st = resolve_async_state(
                st == MediaStatus::Loading,
                st == MediaStatus::TimedOut,
                false,
                true,
            );
            match async_st {
                IslandAsyncState::Loading => self.draw_music_loading(ui, pal, reduce_motion),
                IslandAsyncState::TimedOut => self.draw_music_timeout(ui, pal),
                _ => self.draw_music_empty(ui, pal),
            }
        }
        // BoringNotch vertical hairline divider + right-side 5-day Week Calendar strip.
        ui.fill(322.0, 14.0, 1.0, 110.0, 0.0, pal.divider);
        self.draw_home_mini_calendar(ui, pal);
    }

    fn draw_home_mini_calendar(&self, ui: &mut IslandUi<'_>, pal: &Palette) {
        let [rx, ry, rw, rh] = HOME_CAL_RECT;
        let hov = ui.hit(ID_HOME_CAL, rx, ry, rw, rh);
        if hov && !pal.is_hc {
            ui.fill(rx - 4.0, ry - 2.0, rw + 8.0, rh + 4.0, 12.0, (255, 255, 255, 0x0A));
        }

        let today = fly_cal::today();
        let strip = week_strip(today);
        let lang = i18n::lang();
        let wd_short: [&str; 7] = match lang {
            Lang::ZhCn => ["日", "一", "二", "三", "四", "五", "六"],
            Lang::Id => ["Min", "Sen", "Sel", "Rab", "Kam", "Jum", "Sab"],
            Lang::En => ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
        };

        let slot_w = 30.0f32;
        let slot_h = 48.0f32;
        let slot_gap = 2.5f32;
        let strip_y = 14.0f32;

        for (i, &(_, _, day, wd, is_today)) in strip.iter().enumerate() {
            let sx = rx + i as f32 * (slot_w + slot_gap);
            let cx = sx + slot_w * 0.5;
            if is_today {
                ui.fill(sx, strip_y, slot_w, slot_h, 10.0, pal.today_fill);
                if !pal.is_hc {
                    ui.fill(sx + 1.0, strip_y + 1.0, slot_w - 2.0, 14.0, 9.0, (255, 255, 255, 0x26));
                    ui.outline(sx, strip_y, slot_w, slot_h, 10.0, 1.0, (255, 255, 255, 0x38));
                }
            }
            let wd_str = wd_short[(wd as usize) % 7];
            let day_str = day.to_string();
            let wd_col = if is_today {
                if pal.is_hc { pal.today_ink } else { (255, 255, 255, 0xE6) }
            } else {
                pal.text_muted_bare
            };
            let day_col = if is_today {
                if pal.is_hc { pal.today_ink } else { (255, 255, 255, 0xFF) }
            } else {
                pal.text_primary
            };
            let wd_w = ui.text_w(wd_str, 9.2, 500);
            ui.text_mid(cx - wd_w * 0.5, strip_y + 13.0, wd_str, 9.2, 500, wd_col, 0.0);
            let day_weight = if is_today { 700 } else { 500 };
            let day_w = ui.text_w(&day_str, 13.5, day_weight);
            ui.text_mid(cx - day_w * 0.5, strip_y + 33.0, &day_str, 13.5, day_weight, day_col, 0.0);
        }

        let (no_events, free_time) = match lang {
            Lang::Id => ("Tidak ada acara hari ini", "Nikmati waktu luangmu!"),
            Lang::ZhCn => ("今天没有日程", "享受空闲时光！"),
            Lang::En => ("No events today", "Enjoy your free time!"),
        };
        let center_x = rx + rw * 0.5;
        let nw = ui.text_w(no_events, 11.2, 600).min(rw);
        ui.text_mid(center_x - nw * 0.5, 86.0, no_events, 11.2, 600, pal.text_primary, rw);
        let fw = ui.text_w(free_time, 9.8, 400).min(rw);
        ui.text_mid(center_x - fw * 0.5, 103.0, free_time, 9.8, 400, pal.text_muted_bare, rw);
    }

    fn draw_music_loading(&self, ui: &mut IslandUi<'_>, pal: &Palette, reduce_motion: bool) {
        Self::draw_skeleton_block(ui, 2.0, 16.0, 104.0, 104.0, pal, reduce_motion);
        Self::draw_skeleton_block(ui, 120.0, 22.0, 150.0, 15.0, pal, reduce_motion);
        Self::draw_skeleton_block(ui, 120.0, 44.0, 110.0, 11.0, pal, reduce_motion);
        Self::draw_skeleton_block(ui, 120.0, 68.0, 186.0, 6.0, pal, reduce_motion);
        Self::draw_spinner(ui, 136.0, 104.0, pal, reduce_motion);
        ui.text_mid(
            154.0,
            104.0,
            i18n::t("Connecting to media session…"),
            10.5,
            500,
            if pal.is_hc { pal.text_primary } else { rgba4(COLOR_ISLAND_ASYNC_MUTED) },
            156.0,
        );
    }

    fn draw_music_timeout(&self, ui: &mut IslandUi<'_>, pal: &Palette) {
        ui.fill(2.0, 16.0, 104.0, 104.0, 16.0, pal.card_fill);
        ui.outline(2.0, 16.0, 104.0, 104.0, 16.0, pal.border_w, pal.card_border);
        ui.glyph(54.0, 68.0, '\u{E7BA}', 24.0, rgba4(COLOR_ISLAND_TIMEOUT_TITLE));
        ui.text_mid(
            120.0,
            34.0,
            i18n::t("Media session timed out (3 s)"),
            12.0,
            600,
            if pal.is_hc { pal.text_primary } else { rgba4(COLOR_ISLAND_TIMEOUT_TITLE) },
            190.0,
        );
        ui.text_mid(
            120.0,
            56.0,
            i18n::t("GSMTC did not respond in time. Click Retry to reconnect."),
            10.2,
            400,
            pal.text_secondary,
            190.0,
        );
        let [bx, by, bw, bh] = MUSIC_CTA_RECT;
        Self::draw_retry_cta(ui, ID_MUSIC_RETRY, Rect::new(bx, by, bw, bh), i18n::t("Retry"), pal);
    }

    fn draw_music_ready(
        &mut self,
        ui: &mut IslandUi<'_>,
        pal: &Palette,
        snap: &MediaSnapshot,
        reduce_motion: bool,
    ) {
        // Large BoringNotch album art 104×104 at (2, 16), r = 16
        let (ax, ay, asz) = (2.0, 16.0, 104.0);
        if let Some(art) = snap.art.as_ref() {
            let side = art.width().min(art.height()).max(1) as f32;
            let sw = asz * art.width() as f32 / side;
            let sh = asz * art.height() as f32 / side;
            ui.image_rounded(
                art,
                ax - (sw - asz) * 0.5,
                ay - (sh - asz) * 0.5,
                sw,
                sh,
                (ax, ay, asz, asz),
                16.0,
            );
        } else {
            ui.fill(ax, ay, asz, asz, 16.0, pal.card_fill);
            ui.glyph(ax + asz * 0.5, ay + asz * 0.5, '\u{E8D6}', 28.0, pal.text_card_secondary);
        }
        let art_border = if pal.is_hc {
            pal.card_border
        } else {
            rgba4(COL_WHITE_14)
        };
        ui.outline(ax, ay, asz, asz, 16.0, pal.border_w, art_border);

        // Mini circular music-app badge at bottom-right corner of album art (BoringNotch signature).
        let (bcx, bcy) = (ax + asz - 8.0, ay + asz - 8.0);
        if !pal.is_hc {
            ui.circle(bcx, bcy, 11.5, (14, 15, 20, 0xF5));
        }
        let badge_col = if pal.is_hc {
            pal.play_fill
        } else if snap.playing {
            (0x1D, 0xB9, 0x54, 0xFF) // vivid Spotify-style playing green
        } else {
            pal.music_bar_fill
        };
        ui.circle(bcx, bcy, 9.5, badge_col);
        ui.glyph(bcx, bcy, '\u{E8D6}', 9.0, (255, 255, 255, 0xFF));

        // Track Title + Artist (`x = 120`, leaving room on right for mini 5-bar wave)
        ui.text_mid(120.0, 28.0, &snap.title, 14.2, 600, pal.text_primary, 162.0);
        ui.text_mid(120.0, 47.0, &snap.artist, 11.6, 400, pal.text_secondary, 190.0);

        // Timeline estimate + anti-jitter
        // SAFETY: `GetTickCount64` returns monotonic uptime milliseconds with no preconditions.
        let now = unsafe { GetTickCount64() };
        let animate_wave = snap.playing && !reduce_motion;
        let phase = if animate_wave {
            (now as f32) * 0.0048
        } else {
            0.0
        };

        // Compact 5-bar animated soundwave at top-right of music block (`x = 286..310, cy = 28`)
        for i in 0..5usize {
            let bx = 286.0 + i as f32 * 5.0;
            let h = if animate_wave {
                let s1 = (phase * 1.45 + i as f32 * 1.15).sin();
                let s2 = (phase * 0.85 + i as f32 * 2.1).cos();
                (8.5 + (s1 * 0.65 + s2 * 0.35) * 5.2).clamp(3.5, 14.0)
            } else {
                [4.5, 8.0, 10.5, 7.0, 4.5][i]
            };
            let bar_col = if snap.playing {
                pal.music_bar_fill
            } else {
                pal.text_muted_bare
            };
            ui.fill(bx, 28.0 - h * 0.5, 2.4, h, 1.2, bar_col);
        }

        let est = estimate_position(&snap.meta(), now);
        let shown_ms = steady_position(self.last_shown_media_ms, est, snap.playing);
        self.last_shown_media_ms = Some(shown_ms);
        let frac = timeline_progress(shown_ms, snap.duration_ms);

        // Wavy seek bar (`x = 120..310`, `cy = 71`, hit zone `190 × 22`)
        let seek_hov = ui.hit(ID_MUSIC_SEEK, SEEK_X, SEEK_Y, SEEK_W, SEEK_H);
        let (tx, cy, tw) = (SEEK_X, 71.0, SEEK_W);
        let wl = 18.0;
        let amp = if animate_wave { 3.2 } else { 2.0 };
        let indeterminate = snap.duration_ms == 0;
        let fw = if indeterminate { tw } else { (tw * frac).clamp(0.0, tw) };

        if !indeterminate {
            let rem_start = if fw > 0.0 { (tx + fw + 4.0).min(tx + tw) } else { tx };
            let rem_w = (tx + tw - rem_start).max(0.0);
            if rem_w > 1.0 {
                ui.fill(rem_start, cy - 1.4, rem_w, 2.8, 1.4, pal.bar_track);
                if pal.is_hc {
                    ui.outline(rem_start, cy - 1.4, rem_w, 2.8, 1.4, 1.0, pal.bar_track_border);
                }
            }
        }

        if fw > 1.0 {
            let wave_end_trim = if indeterminate { 0.0 } else { 2.5 };
            let span = (fw - wave_end_trim).max(0.0);
            if span > 1.0 {
                if !pal.is_hc {
                    let glow = (pal.music_bar_fill.0, pal.music_bar_fill.1, pal.music_bar_fill.2, 0x38);
                    ui.wave_line(tx, cy, span, amp, wl, phase, 5.8, glow);
                }
                ui.wave_line(tx, cy, span, amp, wl, phase, 2.8, pal.music_bar_fill);
                if !pal.is_hc {
                    ui.wave_line(tx, cy - 0.55, span, amp, wl, phase, 0.9, (255, 255, 255, 0x55));
                }
            }
        }

        if !indeterminate {
            let kx = (tx + fw).clamp(tx + 2.0, tx + tw - 2.0);
            if seek_hov && snap.can_seek {
                ui.circle(kx, cy, 5.5, pal.knob_fill);
                ui.outline(kx - 5.5, cy - 5.5, 11.0, 11.0, 5.5, 1.5, pal.music_bar_fill);
            } else {
                ui.fill(kx - 1.6, cy - 5.5, 3.2, 11.0, 1.6, pal.knob_fill);
            }
        }

        // Elapsed / Total timestamps (`cy = 88`)
        let elapsed = format_mm_ss(shown_ms);
        let total = format_mm_ss(snap.duration_ms);
        ui.text_mid(SEEK_X, 88.0, &elapsed, 9.6, 400, pal.text_muted_bare, 0.0);
        let tot_w = ui.text_w(&total, 9.6, 400);
        ui.text_mid(SEEK_X + SEEK_W - tot_w, 88.0, &total, 9.6, 400, pal.text_muted_bare, 0.0);

        // Minimalist BoringNotch monochrome transport controls (`cy = 112`)
        for (id, rect, glyph) in [
            (ID_MUSIC_PREV, MUSIC_PREV_RECT, '\u{E892}'),
            (ID_MUSIC_NEXT, MUSIC_NEXT_RECT, '\u{E893}'),
        ] {
            let [x, y, w, h] = rect;
            let hov = ui.hit(id, x, y, w, h);
            if hov || pal.is_hc {
                ui.circle(x + w * 0.5, y + h * 0.5, w * 0.5, if hov { pal.ctrl_hover } else { pal.ctrl_fill });
            }
            if pal.is_hc {
                let bd = if hov { pal.card_hover_border } else { pal.card_border };
                ui.outline(x, y, w, h, w * 0.5, pal.border_w, bd);
            }
            ui.glyph(x + w * 0.5, y + h * 0.5, glyph, 13.0, pal.text_primary);
        }
        let [px, py, pw, ph] = MUSIC_PLAY_RECT;
        let play_hov = ui.hit(ID_MUSIC_PLAY, px, py, pw, ph);
        let play_bg = if pal.is_hc {
            pal.play_fill
        } else if play_hov {
            rgba4(COL_WHITE_18)
        } else {
            rgba4(COL_WHITE_10)
        };
        ui.circle(px + pw * 0.5, py + ph * 0.5, pw * 0.5, play_bg);
        if !pal.is_hc {
            ui.outline(px, py, pw, ph, pw * 0.5, 1.0, (255, 255, 255, if play_hov { 0x38 } else { 0x20 }));
        } else if play_hov {
            ui.outline(px - 2.0, py - 2.0, pw + 4.0, ph + 4.0, (pw + 4.0) * 0.5, pal.border_w, pal.card_border);
        }
        let play_glyph = if snap.playing { '\u{E769}' } else { '\u{E768}' };
        let play_ink = if pal.is_hc { pal.play_ink } else { pal.text_primary };
        ui.glyph(px + pw * 0.5, py + ph * 0.5, play_glyph, 15.0, play_ink);
    }

    fn draw_music_empty(&self, ui: &mut IslandUi<'_>, pal: &Palette) {
        ui.fill(2.0, 16.0, 104.0, 104.0, 16.0, pal.card_fill);
        ui.outline(2.0, 16.0, 104.0, 104.0, 16.0, pal.border_w, pal.card_border);
        ui.glyph(54.0, 68.0, '\u{E8D6}', 28.0, pal.text_secondary);

        let label = i18n::t("Nothing playing");
        let title_ink = if pal.is_hc { pal.text_primary } else { rgba4(COLOR_ISLAND_ASYNC_TITLE) };
        ui.text_mid(120.0, 38.0, label, 13.5, 600, title_ink, 190.0);

        let sub = i18n::t("No active GSMTC media session detected.");
        ui.text_mid(120.0, 58.0, sub, 10.5, 400, pal.music_empty_ink, 190.0);

        let [bx, by, bw, bh] = MUSIC_CTA_RECT;
        Self::draw_cta_button(ui, ID_MUSIC_REFRESH, Rect::new(bx, by, bw, bh), i18n::t("Refresh"), false, pal);
    }

    fn draw_cta_button(
        ui: &mut IslandUi<'_>,
        id: u32,
        r: Rect,
        label: &str,
        primary: bool,
        pal: &Palette,
    ) {
        let hov = ui.hit(id, r.x, r.y, r.w, r.h);
        let (bg, ink, bd) = if primary {
            (
                if hov { pal.cta_primary_hover } else { pal.cta_primary_fill },
                pal.cta_primary_ink,
                if pal.is_hc { Some(pal.card_border) } else { None },
            )
        } else {
            (
                if hov { pal.cta_secondary_hover } else { pal.cta_secondary_fill },
                pal.cta_secondary_ink,
                Some(pal.cta_secondary_border),
            )
        };
        ui.fill(r.x, r.y, r.w, r.h, 8.0, bg);
        if let Some(border) = bd {
            ui.outline(r.x, r.y, r.w, r.h, 8.0, pal.border_w, border);
        }
        let weight = if primary { 600 } else { 500 };
        let max_w = (r.w - 12.0).max(0.0);
        let tw = ui.text_w(label, 10.8, weight).min(max_w);
        ui.text_mid(r.x + (r.w - tw) * 0.5, r.y + r.h * 0.5, label, 10.8, weight, ink, max_w);
    }

    fn draw_notifications(&mut self, ui: &mut IslandUi<'_>, pal: &Palette, reduce_motion: bool) {
        self.notif_dismiss_hits.clear();
        let snap = self.notif_snap.clone();
        let center_x = BORING_CONTENT_W_DIP * 0.5;
        if snap.timed_out {
            let (cx, cy, cw, ch) = (16.0, 6.0, 460.0, 88.0);
            let (bg, bd, title_ink, body_ink) = if pal.is_hc {
                (pal.card_fill, pal.card_border, pal.text_primary, pal.text_primary)
            } else {
                (
                    rgba4(COLOR_ISLAND_TIMEOUT_BG),
                    rgba4(COLOR_ISLAND_TIMEOUT_BORDER),
                    rgba4(COLOR_ISLAND_TIMEOUT_TITLE),
                    rgba4(COLOR_ISLAND_TIMEOUT_BODY),
                )
            };
            ui.fill(cx, cy, cw, ch, ISLAND_ASYNC_CARD_R_DIP, bg);
            ui.outline(cx, cy, cw, ch, ISLAND_ASYNC_CARD_R_DIP, pal.border_w, bd);
            ui.glyph(center_x, cy + 22.0, '\u{E7BA}', 18.0, title_ink);
            let head = i18n::t("Notification service timed out (3 s)");
            let hw = ui.text_w(head, 12.0, 600).min(cw - 24.0);
            ui.text_mid(center_x - hw * 0.5, cy + 48.0, head, 12.0, 600, title_ink, cw - 24.0);
            let sub = i18n::t("WinRT listener did not reply in time. Retry or open Settings.");
            let sw = ui.text_w(sub, 10.4, 400).min(cw - 24.0);
            ui.text_mid(center_x - sw * 0.5, cy + 68.0, sub, 10.4, 400, body_ink, cw - 24.0);
            let [lx, ly, lw, lh] = NOTIF_RETRY_RECT;
            let [rx, ry, rw, rh] = NOTIF_TO_SETTINGS_RECT;
            Self::draw_retry_cta(ui, ID_NOTIF_RETRY, Rect::new(lx, ly, lw, lh), i18n::t("Retry"), pal);
            Self::draw_cta_button(ui, ID_NOTIF_SETTINGS, Rect::new(rx, ry, rw, rh), i18n::t("Notification Settings…"), false, pal);
            self.notif_scroll = 0.0;
            self.notif_max_scroll = 0.0;
            return;
        }
        match snap.state {
            NotifAccessState::NoIdentity | NotifAccessState::Denied => {
                let denied = snap.state == NotifAccessState::Denied;
                let (bg, bd, title_ink, body_ink) = if pal.is_hc {
                    (pal.card_fill, pal.card_border, pal.text_primary, pal.text_primary)
                } else {
                    (
                        rgba4(COLOR_ISLAND_UNAVAIL_BG),
                        rgba4(COLOR_ISLAND_UNAVAIL_BORDER),
                        rgba4(COLOR_ISLAND_UNAVAIL_TITLE),
                        rgba4(COLOR_ISLAND_UNAVAIL_BODY),
                    )
                };
                ui.fill(16.0, 6.0, 460.0, 88.0, ISLAND_ASYNC_CARD_R_DIP, bg);
                ui.outline(16.0, 6.0, 460.0, 88.0, ISLAND_ASYNC_CARD_R_DIP, pal.border_w, bd);
                let (glyph, gcol) = if denied {
                    ('\u{ED1A}', pal.denied_icon)
                } else {
                    ('\u{E946}', body_ink)
                };
                ui.glyph(center_x, 28.0, glyph, 18.0, gcol);

                let (title, sub) = if denied {
                    (
                        i18n::t("Notification access denied"),
                        i18n::t("Enable access in Windows Notification Settings."),
                    )
                } else {
                    (
                        i18n::t("Notifications require package identity"),
                        i18n::t("Unpackaged Win32 build runs with 0 background polling."),
                    )
                };
                let tw = ui.text_w(title, 12.0, 600).min(436.0);
                ui.text_mid(center_x - tw * 0.5, 54.0, title, 12.0, 600, title_ink, 436.0);
                let sw = ui.text_w(sub, 10.4, 400).min(436.0);
                ui.text_mid(center_x - sw * 0.5, 74.0, sub, 10.4, 400, body_ink, 436.0);

                let [sx, sy, swb, shb] = NOTIF_SETTINGS_RECT;
                let [cx, cy, cwb, chb] = NOTIF_CENTER_RECT;
                Self::draw_cta_button(ui, ID_NOTIF_SETTINGS, Rect::new(sx, sy, swb, shb), i18n::t("Notification Settings…"), true, pal);
                Self::draw_cta_button(ui, ID_NOTIF_CENTER, Rect::new(cx, cy, cwb, chb), i18n::t("Open Notification Center"), false, pal);
                self.notif_scroll = 0.0;
                self.notif_max_scroll = 0.0;
            }
            NotifAccessState::Pending => {
                Self::draw_skeleton_block(ui, 8.0, 8.0, 476.0, 40.0, pal, reduce_motion);
                Self::draw_skeleton_block(ui, 8.0, 56.0, 476.0, 40.0, pal, reduce_motion);
                Self::draw_spinner(ui, center_x - 74.0, 116.0, pal, reduce_motion);
                let msg = i18n::t("Loading notifications…");
                let ink = if pal.is_hc { pal.text_primary } else { rgba4(COLOR_ISLAND_ASYNC_MUTED) };
                ui.text_mid(center_x - 54.0, 116.0, msg, 11.5, 500, ink, 260.0);
                self.notif_scroll = 0.0;
                self.notif_max_scroll = 0.0;
            }
            NotifAccessState::Unspecified => {
                ui.circle(center_x, 34.0, 20.0, pal.card_fill);
                ui.outline(center_x - 20.0, 14.0, 40.0, 40.0, 20.0, pal.border_w, pal.card_border);
                ui.glyph(center_x, 34.0, '\u{E946}', 18.0, pal.denied_icon);
                let head = i18n::t("Notifications");
                let hw = ui.text_w(head, 12.0, 600).min(400.0);
                ui.text_mid(center_x - hw * 0.5, 68.0, head, 12.0, 600, pal.text_primary, 400.0);
                let sub = i18n::t("Unavailable");
                let sw = ui.text_w(sub, 10.6, 400).min(400.0);
                ui.text_mid(center_x - sw * 0.5, 86.0, sub, 10.6, 400, pal.text_secondary, 400.0);
                let [ux, uy, uw, uh] = NOTIF_UNSPEC_CENTER_RECT;
                Self::draw_cta_button(ui, ID_NOTIF_CENTER, Rect::new(ux, uy, uw, uh), i18n::t("Open Notification Center"), false, pal);
                self.notif_scroll = 0.0;
                self.notif_max_scroll = 0.0;
            }
            NotifAccessState::Allowed if snap.store.is_empty() => {
                ui.circle(center_x, 48.0, 22.0, pal.card_fill);
                ui.outline(center_x - 22.0, 26.0, 44.0, 44.0, 22.0, pal.border_w, pal.card_border);
                ui.glyph(center_x, 48.0, '\u{EA8F}', 18.0, pal.text_secondary);
                let msg = i18n::t("No notifications");
                let mw = ui.text_w(msg, 12.5, 600).min(400.0);
                ui.text_mid(center_x - mw * 0.5, 88.0, msg, 12.5, 600, pal.text_secondary, 400.0);
                self.notif_scroll = 0.0;
                self.notif_max_scroll = 0.0;
            }
            NotifAccessState::Allowed => {
                let head = i18n::t("Notifications");
                let hw = ui.text_mid(2.0, 12.0, head, 12.0, 600, pal.text_primary, 200.0);
                let count_str = snap.store.len().to_string();
                let cw = ui.text_w(&count_str, 10.0, 600);
                let pill_w = (cw + 12.0).max(20.0);
                let pill_x = (2.0 + hw + 8.0).max(90.0);
                ui.fill(pill_x, 4.0, pill_w, 16.0, 8.0, pal.count_pill);
                if pal.is_hc {
                    ui.outline(pill_x, 4.0, pill_w, 16.0, 8.0, 1.0, pal.card_border);
                }
                ui.text_mid(pill_x + (pill_w - cw) * 0.5, 12.0, &count_str, 10.0, 600, pal.text_primary, 0.0);

                let [clx, cly, clw_r, clh_r] = NOTIF_CLEAR_RECT;
                let clr_hov = ui.hit(ID_NOTIF_CLEAR, clx, cly, clw_r, clh_r);
                if clr_hov {
                    ui.fill(clx, cly, clw_r, clh_r, 6.0, pal.card_fill);
                }
                let clr_lbl = i18n::t("Clear all");
                let clw = ui.text_w(clr_lbl, 10.5, 500).min(64.0);
                ui.text_mid(clx + (clw_r - clw) * 0.5, 12.0, clr_lbl, 10.5, 500, pal.away_ink, 64.0);

                let groups = snap.store.grouped();
                let mut total_h = 0.0f32;
                for (gi, (_, items)) in groups.iter().enumerate() {
                    if gi > 0 {
                        total_h += 6.0;
                    }
                    total_h += 18.0;
                    total_h += items.len() as f32 * (NOTIF_CARD_H + 5.0) - 5.0;
                }
                self.notif_max_scroll = (total_h - NOTIF_LIST_H).max(0.0);
                self.notif_scroll = self.notif_scroll.clamp(0.0, self.notif_max_scroll);

                let scroll = self.notif_scroll;
                let now_ms = now_unix_ms();
                let mut dismiss_hits = Vec::new();
                ui.layer(0.0, NOTIF_LIST_Y, NOTIF_LIST_W, NOTIF_LIST_H, 1.0, 1.0, [0.0; 4], |lui| {
                    let mut y = NOTIF_LIST_Y - scroll;
                    for (gi, (app, items)) in groups.iter().enumerate() {
                        if gi > 0 {
                            y += 6.0;
                        }
                        if y + 16.0 >= NOTIF_LIST_Y && y <= BORING_CONTENT_H_DIP {
                            lui.glyph(8.0, y + 7.0, '\u{EA8F}', 9.0, pal.cpu_bar);
                            lui.text_mid(18.0, y + 7.0, app, 10.0, 600, pal.text_secondary, 420.0);
                            let gc = items.len().to_string();
                            let gcw = lui.text_w(&gc, 9.6, 400);
                            lui.text_mid(NOTIF_LIST_W - 6.0 - gcw, y + 7.0, &gc, 9.6, 400, pal.text_muted_bare, 0.0);
                        }
                        y += 18.0;
                        for (ii, item) in items.iter().enumerate() {
                            let card_y = y;
                            if card_y + NOTIF_CARD_H >= NOTIF_LIST_Y && card_y <= BORING_CONTENT_H_DIP {
                                lui.fill(0.0, card_y, NOTIF_LIST_W, NOTIF_CARD_H, 10.0, pal.card_fill);
                                lui.outline(0.0, card_y, NOTIF_LIST_W, NOTIF_CARD_H, 10.0, pal.border_w, pal.notif_card_border);

                                let age = format_rel_time(now_ms, item.at_ms);
                                let age_w = lui.text_w(&age, 9.8, 400);
                                lui.text_mid(442.0 - age_w, card_y + 14.0, &age, 9.8, 400, pal.text_card_muted, 0.0);
                                let title_max = (442.0 - age_w - 18.0).max(60.0);
                                lui.text_mid(12.0, card_y + 14.0, &item.title, 11.2, 600, pal.text_primary, title_max);
                                if !item.body.is_empty() {
                                    let one_line = item.body.replace('\n', " ");
                                    lui.text_mid(12.0, card_y + 29.0, &one_line, 10.2, 400, pal.text_card_secondary, 428.0);
                                }

                                let dx = 450.0;
                                let dy = card_y + (NOTIF_CARD_H - 24.0) * 0.5;
                                let spot_id = ID_NOTIF_DISMISS_BASE.saturating_add(item.id);
                                let dhov = lui.hit(spot_id, dx, dy, 24.0, 24.0);
                                lui.fill(dx, dy, 24.0, 24.0, 6.0, if dhov { pal.ctrl_hover } else { pal.dim_fill });
                                if pal.is_hc {
                                    lui.outline(dx, dy, 24.0, 24.0, 6.0, 1.0, pal.card_border);
                                }
                                lui.glyph(dx + 12.0, dy + 12.0, '\u{E711}', 9.2, pal.text_card_secondary);

                                let top = dy.max(NOTIF_LIST_Y);
                                let bot = (dy + 24.0).min(BORING_CONTENT_H_DIP);
                                if bot > top {
                                    dismiss_hits.push((item.id, Rect::new(dx, top, 24.0, bot - top)));
                                }
                            }
                            y += NOTIF_CARD_H + if ii + 1 < items.len() { 5.0 } else { 0.0 };
                        }
                    }
                });
                self.notif_dismiss_hits = dismiss_hits;

                if self.notif_max_scroll > 0.0 {
                    ui.fill(487.0, 28.0, 4.0, 106.0, 2.0, pal.scroll_track);
                    let thumb_h = ((NOTIF_LIST_H / total_h) * 106.0).clamp(20.0, 106.0);
                    let frac = (self.notif_scroll / self.notif_max_scroll).clamp(0.0, 1.0);
                    let thumb_y = 28.0 + frac * (106.0 - thumb_h);
                    ui.fill(487.0, thumb_y, 4.0, thumb_h, 2.0, pal.scroll_thumb);
                }
            }
        }
    }

    fn draw_calendar(&mut self, ui: &mut IslandUi<'_>, pal: &Palette) {
        let (ty, tm, td) = fly_cal::today();
        let lang = i18n::lang();
        let month_name = match lang {
            Lang::ZhCn => format!("{}年{}月", self.cal_year, self.cal_month),
            Lang::Id => format!(
                "{} {}",
                fly_cal::MONTHS_ID[(self.cal_month.clamp(1, 12) - 1) as usize],
                self.cal_year
            ),
            Lang::En => format!(
                "{} {}",
                fly_cal::MONTHS[(self.cal_month.clamp(1, 12) - 1) as usize],
                self.cal_year
            ),
        };
        let away = (self.cal_year, self.cal_month) != (ty, tm);
        let tw = ui.text_w(&month_name, 12.2, 600);
        self.cal_title_w = (tw + 10.0).min(114.0);
        let title_hov = ui.hit(ID_CAL_TITLE, 0.0, 2.0, self.cal_title_w, CAL_HEADER_H);
        if away {
            let bg = if title_hov { pal.cta_secondary_fill } else { pal.card_fill };
            ui.fill(0.0, 2.0, self.cal_title_w, CAL_HEADER_H, 6.0, bg);
            if pal.is_hc {
                ui.outline(0.0, 2.0, self.cal_title_w, CAL_HEADER_H, 6.0, 1.0, pal.card_border);
            }
        }
        ui.text_mid(
            4.0,
            14.0,
            &month_name,
            12.2,
            600,
            if away { pal.away_ink } else { pal.text_primary },
            110.0,
        );

        for (id, rect, glyph) in [
            (ID_CAL_PREV, CAL_PREV_RECT, '\u{E76B}'),
            (ID_CAL_NEXT, CAL_NEXT_RECT, '\u{E76C}'),
        ] {
            let [x, y, w, h] = rect;
            let hov = ui.hit(id, x, y, w, h);
            ui.fill(x, y, w, h, 6.0, if hov { pal.cta_secondary_fill } else { pal.card_fill });
            if pal.is_hc {
                ui.outline(x, y, w, h, 6.0, 1.0, pal.card_border);
            }
            ui.glyph(x + w * 0.5, y + h * 0.5, glyph, 9.5, pal.text_primary);
        }

        // Left hero today card (`0..170, y = 32..100`)
        ui.fill(0.0, 32.0, 170.0, 68.0, 12.0, pal.card_fill);
        ui.outline(0.0, 32.0, 170.0, 68.0, 12.0, pal.border_w, pal.card_border);
        let day_s = td.to_string();
        ui.text_mid(14.0, 66.0, &day_s, 28.0, 700, pal.today_fill, 54.0);
        let wd_idx = weekday(ty, tm, td).rem_euclid(7) as usize;
        let wd_full = match lang {
            Lang::ZhCn => ["星期日", "星期一", "星期二", "星期三", "星期四", "星期五", "星期六"][wd_idx],
            Lang::Id => ["Minggu", "Senin", "Selasa", "Rabu", "Kamis", "Jumat", "Sabtu"][wd_idx],
            Lang::En => ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"][wd_idx],
        };
        let today_mon = match lang {
            Lang::ZhCn => format!("{ty}年{tm}月"),
            Lang::Id => format!("{} {ty}", fly_cal::MONTHS_ID[(tm.clamp(1, 12) - 1) as usize]),
            Lang::En => format!("{} {ty}", fly_cal::MONTHS[(tm.clamp(1, 12) - 1) as usize]),
        };
        ui.text_mid(62.0, 56.0, wd_full, 12.0, 600, pal.text_primary, 100.0);
        ui.text_mid(62.0, 76.0, &today_mon, 10.5, 400, pal.text_secondary, 100.0);

        // Date & Time Settings footer pill (`0..170, y = 108..134`)
        let [fx, fy, fw, fh] = CAL_SETTINGS_RECT;
        let foot_hov = ui.hit(ID_CAL_SETTINGS, fx, fy, fw, fh);
        let foot_bg = if foot_hov { pal.card_hover } else { pal.dim_fill };
        ui.fill(fx, fy, fw, fh, 7.0, foot_bg);
        if pal.is_hc {
            ui.outline(fx, fy, fw, fh, 7.0, 1.0, pal.card_border);
        }
        ui.text_mid(fx + 10.0, fy + fh * 0.5, i18n::t("Date & Time Settings…"), 10.2, 500, pal.text_primary, fw - 26.0);
        ui.glyph(fx + fw - 12.0, fy + fh * 0.5, '\u{E76C}', 8.8, pal.text_secondary);

        // Subtle vertical separator between hero and month grid
        ui.fill(CAL_LEFT_W + 6.0, 6.0, 1.0, 124.0, 0.0, pal.divider);

        // Right 6×7 compact month grid (`x = 188..492`)
        let heads = match lang {
            Lang::ZhCn => ["日", "一", "二", "三", "四", "五", "六"],
            Lang::Id => ["M", "S", "S", "R", "K", "J", "S"],
            Lang::En => ["S", "M", "T", "W", "T", "F", "S"],
        };
        let order = weekday_order(self.cal_week_start);
        for (col, &wd_idx) in order.iter().enumerate() {
            let label = heads[wd_idx];
            let cw = ui.text_w(label, 9.6, 600);
            let cx = CAL_INSET_X + col as f32 * CAL_CELL_W + CAL_CELL_W * 0.5;
            ui.text_mid(cx - cw * 0.5, 9.0, label, 9.6, 600, pal.text_muted_bare, 0.0);
        }

        let cells = build_month_grid(self.cal_year, self.cal_month, (ty, tm, td), self.cal_week_start);
        for (idx, cell) in cells.iter().enumerate() {
            let col = (idx % 7) as f32;
            let row = (idx / 7) as f32;
            let cx = CAL_INSET_X + col * CAL_CELL_W + CAL_CELL_W * 0.5;
            let cy = CAL_GRID_Y + row * CAL_ROW_H + CAL_ROW_H * 0.5;
            if cell.is_today {
                ui.circle(cx, cy, 8.8, pal.today_fill);
            }
            let (ink, weight) = if cell.is_today {
                (pal.today_ink, 600)
            } else if !cell.inside {
                (pal.cal_outside, if pal.is_hc { 300 } else { 400 })
            } else if cell.weekday == 0 || cell.weekday == 6 {
                (pal.text_secondary, 400)
            } else {
                (pal.text_primary, if pal.is_hc { 500 } else { 400 })
            };
            let s = cell.day.to_string();
            let sw = ui.text_w(&s, 10.6, weight);
            ui.text_mid(cx - sw * 0.5, cy, &s, 10.6, weight, ink, 0.0);
        }
    }

    fn resolve_bar_color(tier: BarColorTier, nominal: Rgba, pal: &Palette) -> Option<Rgba> {
        match tier {
            BarColorTier::Empty => None,
            BarColorTier::Nominal => Some(nominal),
            BarColorTier::Warn => Some(pal.warn_bar),
            BarColorTier::Danger => Some(pal.danger_bar),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_hwmon_card(
        ui: &mut IslandUi<'_>,
        x: f32,
        y: f32,
        glyph: char,
        label: &str,
        hero: &str,
        hero_na: bool,
        sub: &str,
        pct_opt: Option<f32>,
        nominal: Rgba,
        hint: Option<&str>,
        clickable: bool,
        just_clicked: bool,
        pal: &Palette,
    ) {
        let w = HWMON_CARD_W;
        let h = HWMON_CARD_H;
        let hov = clickable && ui.hit(ID_HWMON_DISK, x, y, w, h);
        let bg = if hov || just_clicked {
            pal.card_hover
        } else {
            pal.card_fill
        };
        let border = if just_clicked && clickable {
            pal.disk_active_border
        } else if hov {
            pal.card_hover_border
        } else {
            pal.card_border
        };
        ui.fill(x, y, w, h, HWMON_CARD_R, bg);
        ui.outline(x, y, w, h, HWMON_CARD_R, pal.border_w, border);

        let tier = bar_color_tier(pct_opt);
        let bar_col = Self::resolve_bar_color(tier, nominal, pal);
        let icon_col = bar_col.unwrap_or(pal.na_ink);

        ui.glyph(x + 15.0, y + 18.0, glyph, 11.0, icon_col);
        ui.text_mid(x + 25.0, y + 18.0, label, 11.0, 600, pal.text_card_secondary, 66.0);

        if clickable {
            ui.fill(x + 91.0, y + 9.0, 18.0, 18.0, 5.0, pal.card_fill);
            let sw_col = if hov || just_clicked {
                pal.disk_bar
            } else {
                pal.text_card_secondary
            };
            ui.glyph(x + 100.0, y + 18.0, '\u{E8AB}', 9.5, sw_col);
        }

        let hero_col = if hero_na { pal.na_ink } else { pal.text_primary };
        ui.text_mid(x + 10.0, y + 48.0, hero, 20.5, 600, hero_col, 97.0);
        ui.text_mid(x + 10.0, y + 73.0, sub, 9.8, 400, pal.text_card_muted, 97.0);

        ui.fill(x + HWMON_BAR_X, y + HWMON_BAR_Y, HWMON_BAR_W, HWMON_BAR_H, HWMON_BAR_R, pal.bar_track);
        ui.outline(
            x + HWMON_BAR_X,
            y + HWMON_BAR_Y,
            HWMON_BAR_W,
            HWMON_BAR_H,
            HWMON_BAR_R,
            1.0,
            pal.bar_track_border,
        );
        if let (Some(pct), Some(col)) = (pct_opt.filter(|v| v.is_finite()), bar_col) {
            let fw = (HWMON_BAR_W * (pct.clamp(0.0, 100.0) / 100.0)).clamp(0.0, HWMON_BAR_W);
            if fw > 0.0 {
                ui.fill(x + HWMON_BAR_X, y + HWMON_BAR_Y, fw, HWMON_BAR_H, HWMON_BAR_R, col);
            }
        }

        if let Some(hint_text) = hint {
            ui.text_mid(x + 10.0, y + 108.0, hint_text, 8.8, 400, pal.text_card_muted, 97.0);
        }
    }

    fn draw_hwmon(&self, ui: &mut IslandUi<'_>, pal: &Palette, reduce_motion: bool) {
        let step_x = HWMON_CARD_W + HWMON_CARD_GAP; // 125.0
        let snap = &self.hwmon_snap;
        let hw_status = self.hwmon.status();

        if hw_status == HwMonStatus::Loading && snap.cpu_pct.is_none() && snap.ram_total_bytes == 0 {
            for i in 0..4usize {
                let x = i as f32 * step_x;
                ui.fill(x, HWMON_CARD_Y, HWMON_CARD_W, HWMON_CARD_H, HWMON_CARD_R, pal.card_fill);
                ui.outline(x, HWMON_CARD_Y, HWMON_CARD_W, HWMON_CARD_H, HWMON_CARD_R, pal.border_w, pal.card_border);
                Self::draw_skeleton_block(ui, x + 10.0, HWMON_CARD_Y + 12.0, 52.0, 12.0, pal, reduce_motion);
                Self::draw_skeleton_block(ui, x + 10.0, HWMON_CARD_Y + 38.0, 68.0, 20.0, pal, reduce_motion);
                Self::draw_skeleton_block(ui, x + 10.0, HWMON_CARD_Y + 86.0, 97.0, 8.0, pal, reduce_motion);
            }
            Self::draw_spinner(ui, BORING_CONTENT_W_DIP * 0.5, 68.0, pal, reduce_motion);
            return;
        }

        let (cpu_hero, cpu_na) = match snap.cpu_pct.filter(|v| v.is_finite()) {
            Some(p) => (format!("{}%", p.clamp(0.0, 100.0).round() as u8), false),
            None => ("N/A".to_string(), true),
        };
        let cpu_sub = format_temp_c(snap.cpu_temp_c);
        Self::draw_hwmon_card(
            ui, 0.0, HWMON_CARD_Y, '\u{E950}', "CPU", &cpu_hero, cpu_na, &cpu_sub,
            snap.cpu_pct, pal.cpu_bar, None, false, false, pal,
        );

        let (gpu_hero, gpu_na) = match snap.gpu_pct.filter(|v| v.is_finite()) {
            Some(p) => (format!("{}%", p.clamp(0.0, 100.0).round() as u8), false),
            None => ("N/A".to_string(), true),
        };
        let gpu_sub = format_temp_c(snap.gpu_temp_c);
        Self::draw_hwmon_card(
            ui, step_x, HWMON_CARD_Y, '\u{E7F4}', "GPU", &gpu_hero, gpu_na, &gpu_sub,
            snap.gpu_pct, pal.gpu_bar, None, false, false, pal,
        );

        let (ram_hero, ram_sub, ram_opt) = if snap.ram_total_bytes > 0 {
            let p = ram_pct(snap.ram_used_bytes, snap.ram_total_bytes);
            let frac_pct = usage_frac(snap.ram_used_bytes, snap.ram_total_bytes) * 100.0;
            (
                format!("{p}%"),
                format!("{} / {}", format_bytes(snap.ram_used_bytes), format_bytes(snap.ram_total_bytes)),
                Some(frac_pct),
            )
        } else {
            ("0%".to_string(), "N/A".to_string(), None)
        };
        Self::draw_hwmon_card(
            ui, step_x * 2.0, HWMON_CARD_Y, '\u{E964}', "RAM", &ram_hero, ram_opt.is_none(), &ram_sub,
            ram_opt, pal.ram_bar, None, false, false, pal,
        );

        let can_cycle = self.drives.can_cycle();
        match self.drives.active() {
            Some(d) => {
                let title = format!("Disk {}:", d.letter);
                let (hero, sub, pct_opt, na) = if d.total_bytes > 0 {
                    let p = disk_pct(d.used_bytes, d.total_bytes);
                    let frac_pct = usage_frac(d.used_bytes, d.total_bytes) * 100.0;
                    (
                        format!("{p}%"),
                        format!("{} / {}", format_bytes(d.used_bytes), format_bytes(d.total_bytes)),
                        Some(frac_pct),
                        false,
                    )
                } else {
                    ("0%".to_string(), "N/A".to_string(), Some(0.0), false)
                };
                let hint = can_cycle.then(|| i18n::t("Click to switch drive"));
                Self::draw_hwmon_card(
                    ui, step_x * 3.0, HWMON_CARD_Y, '\u{EDA2}', &title, &hero, na, &sub,
                    pct_opt, pal.disk_bar, hint, can_cycle, self.disk_just_clicked, pal,
                );
            }
            None => {
                Self::draw_hwmon_card(
                    ui, step_x * 3.0, HWMON_CARD_Y, '\u{EDA2}', "Disk --", "N/A", true,
                    i18n::t("No drives"), None, pal.disk_bar, None, false, false, pal,
                );
            }
        }

        if hw_status == HwMonStatus::TimedOut {
            let [bx, by, bw, bh] = HWMON_TIMEOUT_BANNER_RECT;
            let [rx, ry, rw, rh] = HWMON_TIMEOUT_RETRY_RECT;
            let (bg, bd, title_ink) = if pal.is_hc {
                (pal.card_fill, pal.card_border, pal.text_primary)
            } else {
                (
                    rgba4(COLOR_ISLAND_TIMEOUT_BG),
                    rgba4(COLOR_ISLAND_TIMEOUT_BORDER),
                    rgba4(COLOR_ISLAND_TIMEOUT_TITLE),
                )
            };
            ui.fill(bx, by, bw, bh, 8.0, bg);
            ui.outline(bx, by, bw, bh, 8.0, pal.border_w, bd);
            ui.glyph(bx + 14.0, by + bh * 0.5, '\u{E7BA}', 11.0, title_ink);
            ui.text_mid(
                bx + 26.0,
                by + bh * 0.5,
                i18n::t("WMI query timed out (3 s)"),
                10.2,
                600,
                title_ink,
                rx - bx - 34.0,
            );
            Self::draw_retry_cta(ui, ID_HWMON_RETRY, Rect::new(rx, ry, rw, rh), i18n::t("Retry"), pal);
        }
    }

    fn hit_id_at(&self, tab: IslandTabId, x: f32, y: f32) -> Option<u32> {
        match tab {
            IslandTabId::Music => {
                let [hcx, hcy, hcw, hch] = HOME_CAL_RECT;
                if Rect::new(hcx, hcy, hcw, hch).contains(x, y) {
                    return Some(ID_HOME_CAL);
                }
                if self.media.is_none() {
                    let [bx, by, bw, bh] = MUSIC_CTA_RECT;
                    if Rect::new(bx, by, bw, bh).contains(x, y) {
                        return match media_service::status() {
                            MediaStatus::TimedOut => Some(ID_MUSIC_RETRY),
                            MediaStatus::Ready => Some(ID_MUSIC_REFRESH),
                            MediaStatus::Loading => None,
                        };
                    }
                    return None;
                }
                let [px, py, pw, ph] = MUSIC_PREV_RECT;
                let [plx, ply, plw, plh] = MUSIC_PLAY_RECT;
                let [nx, ny, nw, nh] = MUSIC_NEXT_RECT;
                if Rect::new(SEEK_X, SEEK_Y, SEEK_W, SEEK_H).contains(x, y) {
                    Some(ID_MUSIC_SEEK)
                } else if Rect::new(px, py, pw, ph).contains(x, y) {
                    Some(ID_MUSIC_PREV)
                } else if Rect::new(plx, ply, plw, plh).contains(x, y) {
                    Some(ID_MUSIC_PLAY)
                } else if Rect::new(nx, ny, nw, nh).contains(x, y) {
                    Some(ID_MUSIC_NEXT)
                } else {
                    None
                }
            }
            IslandTabId::Notifications => {
                if self.notif_snap.timed_out {
                    let [lx, ly, lw, lh] = NOTIF_RETRY_RECT;
                    let [rx, ry, rw, rh] = NOTIF_TO_SETTINGS_RECT;
                    if Rect::new(lx, ly, lw, lh).contains(x, y) {
                        return Some(ID_NOTIF_RETRY);
                    }
                    if Rect::new(rx, ry, rw, rh).contains(x, y) {
                        return Some(ID_NOTIF_SETTINGS);
                    }
                    return None;
                }
                match self.notif_snap.state {
                    NotifAccessState::NoIdentity | NotifAccessState::Denied => {
                        let [sx, sy, sw, sh] = NOTIF_SETTINGS_RECT;
                        let [cx, cy, cw, ch] = NOTIF_CENTER_RECT;
                        if Rect::new(sx, sy, sw, sh).contains(x, y) {
                            Some(ID_NOTIF_SETTINGS)
                        } else if Rect::new(cx, cy, cw, ch).contains(x, y) {
                            Some(ID_NOTIF_CENTER)
                        } else {
                            None
                        }
                    }
                    NotifAccessState::Unspecified => {
                        let [ux, uy, uw, uh] = NOTIF_UNSPEC_CENTER_RECT;
                        if Rect::new(ux, uy, uw, uh).contains(x, y) {
                            Some(ID_NOTIF_CENTER)
                        } else {
                            None
                        }
                    }
                    NotifAccessState::Allowed if !self.notif_snap.store.is_empty() => {
                        let [clx, cly, clw, clh] = NOTIF_CLEAR_RECT;
                        if Rect::new(clx, cly, clw, clh).contains(x, y) {
                            return Some(ID_NOTIF_CLEAR);
                        }
                        self.notif_dismiss_hits
                            .iter()
                            .find(|(_, r)| r.contains(x, y))
                            .map(|(id, _)| ID_NOTIF_DISMISS_BASE.saturating_add(*id))
                    }
                    _ => None,
                }
            }
            IslandTabId::Calendar => {
                let [px, py, pw, ph] = CAL_PREV_RECT;
                let [nx, ny, nw, nh] = CAL_NEXT_RECT;
                let [fx, fy, fw, fh] = CAL_SETTINGS_RECT;
                if Rect::new(px, py, pw, ph).contains(x, y) {
                    Some(ID_CAL_PREV)
                } else if Rect::new(nx, ny, nw, nh).contains(x, y) {
                    Some(ID_CAL_NEXT)
                } else if Rect::new(0.0, 2.0, self.cal_title_w, CAL_HEADER_H).contains(x, y) {
                    Some(ID_CAL_TITLE)
                } else if Rect::new(fx, fy, fw, fh).contains(x, y) {
                    Some(ID_CAL_SETTINGS)
                } else {
                    None
                }
            }
            IslandTabId::HardwareMonitor => {
                if self.hwmon.status() == HwMonStatus::TimedOut {
                    let [rx, ry, rw, rh] = HWMON_TIMEOUT_RETRY_RECT;
                    if Rect::new(rx, ry, rw, rh).contains(x, y) {
                        return Some(ID_HWMON_RETRY);
                    }
                }
                let disk_x = (HWMON_CARD_W + HWMON_CARD_GAP) * 3.0;
                if self.drives.can_cycle()
                    && Rect::new(disk_x, HWMON_CARD_Y, HWMON_CARD_W, HWMON_CARD_H).contains(x, y)
                {
                    Some(ID_HWMON_DISK)
                } else {
                    None
                }
            }
        }
    }
}

impl IslandTabHost for IslandTabs {
    fn on_open(&mut self, tab: IslandTabId) {
        self.open = true;
        self.active_tab = tab;
        self.disk_just_clicked = false;
        media_service::set_subscribed(SUB_ISLAND, true);
        self.sync_music_state();
        match tab {
            IslandTabId::Music => {}
            IslandTabId::Notifications => {
                self.notif.retry_if_unspecified();
                self.notif.set_active(!self.fullscreen_paused);
                self.notif_snap = self.notif.snapshot();
            }
            IslandTabId::Calendar => {
                let (y, m, _) = fly_cal::today();
                self.cal_year = y;
                self.cal_month = m;
            }
            IslandTabId::HardwareMonitor => {
                if !self.fullscreen_paused {
                    self.hwmon.start();
                }
                self.sync_hwmon_state();
            }
        }
    }

    fn on_tab_change(&mut self, prev: IslandTabId, next: IslandTabId) {
        self.active_tab = next;
        self.last_hover_id = None;
        self.last_seek_hover = false;
        self.disk_just_clicked = false;
        if prev == IslandTabId::HardwareMonitor && next != IslandTabId::HardwareMonitor {
            self.hwmon.stop();
        }
        if prev == IslandTabId::Notifications && next != IslandTabId::Notifications {
            self.notif.set_active(false);
        }
        if !self.open {
            return;
        }
        match next {
            IslandTabId::Music => self.sync_music_state(),
            IslandTabId::Notifications => {
                self.notif.retry_if_unspecified();
                self.notif.set_active(!self.fullscreen_paused);
                self.notif_snap = self.notif.snapshot();
            }
            IslandTabId::Calendar => {}
            IslandTabId::HardwareMonitor => {
                if !self.fullscreen_paused {
                    self.hwmon.start();
                }
                self.sync_hwmon_state();
            }
        }
    }

    fn on_close(&mut self) {
        self.open = false;
        self.last_hover_id = None;
        self.last_seek_hover = false;
        self.disk_just_clicked = false;
        media_service::set_subscribed(SUB_ISLAND, false);
        self.notif.set_active(false);
        self.hwmon.stop();
    }

    fn set_fullscreen_paused(&mut self, paused: bool) {
        self.fullscreen_paused = paused;
        media_service::set_paused(paused);
        if paused {
            self.hwmon.stop();
            self.notif.set_active(false);
        } else if self.open {
            if self.active_tab == IslandTabId::HardwareMonitor {
                self.hwmon.start();
            } else if self.active_tab == IslandTabId::Notifications {
                self.notif.set_active(true);
            }
        }
    }

    fn tick_ms(&self) -> u32 {
        if !self.open || self.fullscreen_paused {
            return 0;
        }
        match self.active_tab {
            IslandTabId::Music => {
                if self.media.as_ref().is_some_and(|s| s.playing) {
                    33
                } else {
                    0
                }
            }
            IslandTabId::Notifications => 0,
            IslandTabId::Calendar => 30_000,
            IslandTabId::HardwareMonitor => 0,
        }
    }

    fn on_data_ready(&mut self, mask: u32) -> bool {
        if (mask & (ISLAND_MASK_MUSIC | ISLAND_MASK_SUMMARY)) != 0 {
            self.sync_music_state();
        }
        if (mask & (ISLAND_MASK_NOTIFICATIONS | ISLAND_MASK_SUMMARY)) != 0 {
            self.notif_snap = self.notif.snapshot();
        }
        if (mask & ISLAND_MASK_HWMON) != 0 {
            self.sync_hwmon_state();
        }
        self.open && (mask & self.active_tab.mask()) != 0
    }

    fn collapsed_summary(&self) -> IslandCollapsedSummary {
        IslandCollapsedSummary {
            media_playing: self.media.as_ref().is_some_and(|s| s.playing),
            unread_count: self.notif.unread_count(),
        }
    }

    fn on_click(&mut self, tab: IslandTabId, x_dip: f32, y_dip: f32) -> IslandAction {
        self.disk_just_clicked = false;
        match tab {
            IslandTabId::Music => {
                let [hcx, hcy, hcw, hch] = HOME_CAL_RECT;
                if Rect::new(hcx, hcy, hcw, hch).contains(x_dip, y_dip) {
                    return IslandAction::OpenSettings(URI_DATETIME_SETTINGS);
                }
                let Some(snap) = self.media.as_ref() else {
                    let [bx, by, bw, bh] = MUSIC_CTA_RECT;
                    if Rect::new(bx, by, bw, bh).contains(x_dip, y_dip)
                        && matches!(media_service::status(), MediaStatus::TimedOut | MediaStatus::Ready)
                    {
                        media_service::retry();
                        return IslandAction::Redraw;
                    }
                    return IslandAction::None;
                };
                if Rect::new(SEEK_X, SEEK_Y, SEEK_W, SEEK_H).contains(x_dip, y_dip) {
                    if snap.can_seek && snap.duration_ms > 0 {
                        let frac = clamp_seek_fraction((x_dip - SEEK_X) / SEEK_W);
                        let target_ms = (frac as f64 * snap.duration_ms as f64).round() as u64;
                        self.last_shown_media_ms = Some(target_ms);
                        media_service::send(MusicAction::Seek(frac));
                        return IslandAction::Redraw;
                    }
                    return IslandAction::None;
                }
                let [px, py, pw, ph] = MUSIC_PREV_RECT;
                let [plx, ply, plw, plh] = MUSIC_PLAY_RECT;
                let [nx, ny, nw, nh] = MUSIC_NEXT_RECT;
                if Rect::new(px, py, pw, ph).contains(x_dip, y_dip) {
                    media_service::send(MusicAction::Prev);
                    return IslandAction::Redraw;
                }
                if Rect::new(plx, ply, plw, plh).contains(x_dip, y_dip) {
                    media_service::send(MusicAction::PlayPause);
                    return IslandAction::Redraw;
                }
                if Rect::new(nx, ny, nw, nh).contains(x_dip, y_dip) {
                    media_service::send(MusicAction::Next);
                    return IslandAction::Redraw;
                }
                IslandAction::None
            }
            IslandTabId::Notifications => {
                if self.notif_snap.timed_out {
                    let [lx, ly, lw, lh] = NOTIF_RETRY_RECT;
                    let [rx, ry, rw, rh] = NOTIF_TO_SETTINGS_RECT;
                    if Rect::new(lx, ly, lw, lh).contains(x_dip, y_dip) {
                        self.notif.retry();
                        self.notif_snap = self.notif.snapshot();
                        return IslandAction::Redraw;
                    }
                    if Rect::new(rx, ry, rw, rh).contains(x_dip, y_dip) {
                        return IslandAction::OpenSettings(URI_NOTIF_SETTINGS);
                    }
                    return IslandAction::None;
                }
                match self.notif_snap.state {
                    NotifAccessState::NoIdentity | NotifAccessState::Denied => {
                        let [sx, sy, sw, sh] = NOTIF_SETTINGS_RECT;
                        let [cx, cy, cw, ch] = NOTIF_CENTER_RECT;
                        if Rect::new(sx, sy, sw, sh).contains(x_dip, y_dip) {
                            IslandAction::OpenSettings(URI_NOTIF_SETTINGS)
                        } else if Rect::new(cx, cy, cw, ch).contains(x_dip, y_dip) {
                            IslandAction::LaunchUri(URI_ACTION_CENTER)
                        } else {
                            IslandAction::None
                        }
                    }
                    NotifAccessState::Unspecified => {
                        let [ux, uy, uw, uh] = NOTIF_UNSPEC_CENTER_RECT;
                        if Rect::new(ux, uy, uw, uh).contains(x_dip, y_dip) {
                            IslandAction::LaunchUri(URI_ACTION_CENTER)
                        } else {
                            IslandAction::None
                        }
                    }
                    NotifAccessState::Allowed if !self.notif_snap.store.is_empty() => {
                        let [clx, cly, clw, clh] = NOTIF_CLEAR_RECT;
                        if Rect::new(clx, cly, clw, clh).contains(x_dip, y_dip) {
                            self.notif.clear_all();
                            self.notif_snap = self.notif.snapshot();
                            self.notif_scroll = 0.0;
                            return IslandAction::Redraw;
                        }
                        if let Some(&(id, _)) = self
                            .notif_dismiss_hits
                            .iter()
                            .find(|(_, r)| r.contains(x_dip, y_dip))
                        {
                            self.notif.dismiss(id);
                            self.notif_snap = self.notif.snapshot();
                            return IslandAction::Redraw;
                        }
                        IslandAction::None
                    }
                    _ => IslandAction::None,
                }
            }
            IslandTabId::Calendar => {
                let [px, py, pw, ph] = CAL_PREV_RECT;
                let [nx, ny, nw, nh] = CAL_NEXT_RECT;
                let [fx, fy, fw, fh] = CAL_SETTINGS_RECT;
                if Rect::new(px, py, pw, ph).contains(x_dip, y_dip) {
                    let (y, m) = step_month(self.cal_year, self.cal_month, -1);
                    self.cal_year = y;
                    self.cal_month = m;
                    return IslandAction::Redraw;
                }
                if Rect::new(nx, ny, nw, nh).contains(x_dip, y_dip) {
                    let (y, m) = step_month(self.cal_year, self.cal_month, 1);
                    self.cal_year = y;
                    self.cal_month = m;
                    return IslandAction::Redraw;
                }
                if Rect::new(0.0, 2.0, self.cal_title_w, CAL_HEADER_H).contains(x_dip, y_dip) {
                    let (ty, tm, _) = fly_cal::today();
                    if (self.cal_year, self.cal_month) != (ty, tm) {
                        self.cal_year = ty;
                        self.cal_month = tm;
                        return IslandAction::Redraw;
                    }
                    return IslandAction::None;
                }
                if Rect::new(fx, fy, fw, fh).contains(x_dip, y_dip) {
                    return IslandAction::OpenSettings(URI_DATETIME_SETTINGS);
                }
                IslandAction::None
            }
            IslandTabId::HardwareMonitor => {
                if self.hwmon.status() == HwMonStatus::TimedOut {
                    let [rx, ry, rw, rh] = HWMON_TIMEOUT_RETRY_RECT;
                    if Rect::new(rx, ry, rw, rh).contains(x_dip, y_dip) {
                        self.hwmon.retry();
                        return IslandAction::Redraw;
                    }
                }
                let disk_x = (HWMON_CARD_W + HWMON_CARD_GAP) * 3.0;
                if self.drives.can_cycle()
                    && Rect::new(disk_x, HWMON_CARD_Y, HWMON_CARD_W, HWMON_CARD_H)
                        .contains(x_dip, y_dip)
                    && self.drives.cycle_next()
                {
                    self.dirty_disk_drive = Some(self.drives.active_letter);
                    self.disk_just_clicked = true;
                    return IslandAction::Redraw;
                }
                IslandAction::None
            }
        }
    }

    fn on_wheel(&mut self, tab: IslandTabId, delta: i32) -> bool {
        if delta == 0 {
            return false;
        }
        match tab {
            IslandTabId::Calendar => {
                let step = if delta > 0 { -1 } else { 1 };
                let (y, m) = step_month(self.cal_year, self.cal_month, step);
                if (y, m) != (self.cal_year, self.cal_month) {
                    self.cal_year = y;
                    self.cal_month = m;
                    return true;
                }
                false
            }
            IslandTabId::Notifications => {
                if self.notif_snap.state != NotifAccessState::Allowed || self.notif_max_scroll <= 0.0 {
                    return false;
                }
                let prev = self.notif_scroll;
                let notches = -(delta as f32 / 120.0);
                let step = if notches.abs() < 0.01 {
                    if delta > 0 { -NOTIF_WHEEL_STEP } else { NOTIF_WHEEL_STEP }
                } else {
                    notches * NOTIF_WHEEL_STEP
                };
                self.notif_scroll = (self.notif_scroll + step).clamp(0.0, self.notif_max_scroll);
                (self.notif_scroll - prev).abs() > 0.1
            }
            IslandTabId::Music | IslandTabId::HardwareMonitor => false,
        }
    }
}

impl IslandTabRenderer for IslandTabs {
    fn draw(&mut self, tab: IslandTabId, ui: &mut IslandUi<'_>, ctx: &IslandRenderCtx) {
        let pal = Palette::for_mode(ctx.mode);
        match tab {
            IslandTabId::Music => self.draw_music(ui, &pal, ctx.reduce_motion),
            IslandTabId::Notifications => self.draw_notifications(ui, &pal, ctx.reduce_motion),
            IslandTabId::Calendar => self.draw_calendar(ui, &pal),
            IslandTabId::HardwareMonitor => self.draw_hwmon(ui, &pal, ctx.reduce_motion),
        }
    }

    fn on_hover(&mut self, tab: IslandTabId, pos: Option<(f32, f32)>) -> bool {
        let id = pos.and_then(|(x, y)| self.hit_id_at(tab, x, y));
        let seek_hov = id == Some(ID_MUSIC_SEEK)
            && self.media.as_ref().is_some_and(|s| s.can_seek);
        let changed = id != self.last_hover_id || seek_hov != self.last_seek_hover;
        self.last_hover_id = id;
        self.last_seek_hover = seek_hov;
        if id != Some(ID_HWMON_DISK) {
            self.disk_just_clicked = false;
        }
        changed
    }

    fn take_dirty_disk_drive(&mut self) -> Option<Option<char>> {
        self.dirty_disk_drive.take()
    }

    fn shutdown(&mut self) {
        self.open = false;
        self.hwmon.stop();
        self.notif.shutdown();
        media_service::shutdown();
    }
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn format_rel_time(now_ms: i64, at_ms: i64) -> String {
    let diff_s = now_ms.saturating_sub(at_ms).max(0) / 1_000;
    if diff_s < 60 {
        "now".to_string()
    } else if diff_s < 3_600 {
        format!("{}m", diff_s / 60)
    } else if diff_s < 86_400 {
        format!("{}h", diff_s / 3_600)
    } else {
        format!("{}d", diff_s / 86_400)
    }
}
