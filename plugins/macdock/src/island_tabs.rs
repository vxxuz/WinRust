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
use crate::island::{IslandTabRenderer, IslandUi};
use crate::island_cal_model::{build_month_grid, step_month, weekday_order};
use crate::island_fsm::{
    resolve_async_state, IslandAction, IslandAsyncState, IslandCollapsedSummary, IslandRenderCtx,
    IslandTabHost, IslandTabId, IslandVisualMode, ISLAND_MASK_HWMON, ISLAND_MASK_MUSIC,
    ISLAND_MASK_NOTIFICATIONS, ISLAND_MASK_SUMMARY,
};
use crate::island_hwmon::{HwMonService, HwMonStatus};
use crate::island_layout::{
    ASYNC_CARD_RECT_DIP, ASYNC_DUAL_LEFT_CTA_RECT_DIP, ASYNC_DUAL_RIGHT_CTA_RECT_DIP,
    ASYNC_HWMON_BANNER_RECT_DIP, ASYNC_HWMON_RETRY_RECT_DIP, ASYNC_PRIMARY_CTA_RECT_DIP,
};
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
    HC_BORDER_WIDTH_DIP, ISLAND_CONTENT_H_DIP, ISLAND_CONTENT_W_DIP, ISLAND_HWMON_CARD_H_DIP,
    ISLAND_HWMON_CARD_W_DIP, ISLAND_HWMON_GRID_GAP_DIP,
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

// Hit-test spot IDs inside the 360 × 220 DIP content slot.
const ID_MUSIC_SEEK: u32 = 10;
const ID_MUSIC_PREV: u32 = 11;
const ID_MUSIC_PLAY: u32 = 12;
const ID_MUSIC_NEXT: u32 = 13;
const ID_MUSIC_REFRESH: u32 = 14;
const ID_MUSIC_RETRY: u32 = 15;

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

// Geometry constants (`dsg4_sa2-island-4tab-ui-spec.md` §3, `360 × 220 DIP`).
const SEEK_X: f32 = 8.0;
const SEEK_Y: f32 = 108.0;
const SEEK_W: f32 = 344.0;
const SEEK_H: f32 = 24.0;

const NOTIF_LIST_Y: f32 = 32.0;
const NOTIF_LIST_W: f32 = 350.0;
const NOTIF_LIST_H: f32 = ISLAND_CONTENT_H_DIP - NOTIF_LIST_Y; // 188.0 DIP
const NOTIF_CARD_H: f32 = 44.0;
const NOTIF_WHEEL_STEP: f32 = 40.0;

const CAL_INSET_X: f32 = 12.0;
const CAL_CELL_W: f32 = 48.0;
const CAL_HEADER_H: f32 = 24.0;
const CAL_WEEKDAY_H: f32 = 18.0;
const CAL_ROW_H: f32 = 24.0;
const CAL_GRID_Y: f32 = CAL_HEADER_H + CAL_WEEKDAY_H; // 42.0 DIP
const CAL_DIVIDER_Y: f32 = 191.0;
const CAL_FOOTER_Y: f32 = 196.0;
const CAL_FOOTER_H: f32 = 24.0;

const HWMON_CARD_R: f32 = 12.0;
const HWMON_BAR_X: f32 = 12.0;
const HWMON_BAR_Y: f32 = 79.0;
const HWMON_BAR_W: f32 = 151.0;
const HWMON_BAR_H: f32 = 6.0;
const HWMON_BAR_R: f32 = 3.0;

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
            return;
        }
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

    fn draw_music_loading(&self, ui: &mut IslandUi<'_>, pal: &Palette, reduce_motion: bool) {
        // M-D4 Panel 1A: cover art & metadata skeleton + spinner (static when ReduceMotion)
        Self::draw_skeleton_block(ui, 8.0, 18.0, 72.0, 72.0, pal, reduce_motion);
        Self::draw_skeleton_block(ui, 94.0, 24.0, 196.0, 16.0, pal, reduce_motion);
        Self::draw_skeleton_block(ui, 94.0, 48.0, 142.0, 12.0, pal, reduce_motion);
        Self::draw_skeleton_block(ui, 94.0, 68.0, 108.0, 10.0, pal, reduce_motion);
        Self::draw_skeleton_block(ui, 8.0, 116.0, 344.0, 6.0, pal, reduce_motion);
        Self::draw_spinner(ui, 180.0, 152.0, pal, reduce_motion);
        let msg = i18n::t("Connecting to media session…");
        let mw = ui.text_w(msg, 11.5, 500).min(340.0);
        let ink = if pal.is_hc { pal.text_primary } else { rgba4(COLOR_ISLAND_ASYNC_MUTED) };
        ui.text_mid((ISLAND_CONTENT_W_DIP - mw) * 0.5, 182.0, msg, 11.5, 500, ink, 340.0);
    }

    fn draw_music_timeout(&self, ui: &mut IslandUi<'_>, pal: &Palette) {
        let [cx, cy, cw, ch] = ASYNC_CARD_RECT_DIP;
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
        ui.glyph(180.0, cy + 30.0, '\u{E7BA}', 20.0, title_ink);
        let head = i18n::t("Media session timed out (3 s)");
        let hw = ui.text_w(head, 12.5, 600).min(cw - 24.0);
        ui.text_mid(cx + (cw - hw) * 0.5, cy + 62.0, head, 12.5, 600, title_ink, cw - 24.0);
        let sub = i18n::t("GSMTC did not respond in time. Click Retry to reconnect.");
        let sw = ui.text_w(sub, 10.8, 400).min(cw - 24.0);
        ui.text_mid(cx + (cw - sw) * 0.5, cy + 88.0, sub, 10.8, 400, body_ink, cw - 24.0);
        let [bx, by, bw, bh] = ASYNC_PRIMARY_CTA_RECT_DIP;
        Self::draw_retry_cta(ui, ID_MUSIC_RETRY, Rect::new(bx, by, bw, bh), i18n::t("Retry"), pal);
    }

    fn draw_music_ready(
        &mut self,
        ui: &mut IslandUi<'_>,
        pal: &Palette,
        snap: &MediaSnapshot,
        reduce_motion: bool,
    ) {

        // Cover art 72×72 at (8, 18), r = 10
        let (ax, ay, asz) = (8.0, 18.0, 72.0);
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
                10.0,
            );
        } else {
            ui.fill(ax, ay, asz, asz, 10.0, pal.card_fill);
            ui.glyph(ax + asz * 0.5, ay + asz * 0.5, '\u{E8D6}', 24.0, pal.text_card_secondary);
        }
        let art_border = if pal.is_hc {
            pal.card_border
        } else {
            rgba4(COL_WHITE_14)
        };
        ui.outline(ax, ay, asz, asz, 10.0, pal.border_w, art_border);

        // Title / Artist / Album (`x = 94, max_w = 224` leaving room for top-right mini wave)
        ui.text_mid(94.0, 34.0, &snap.title, 14.0, 600, pal.text_primary, 224.0);
        ui.text_mid(94.0, 54.0, &snap.artist, 12.0, 400, pal.text_secondary, 258.0);
        if !snap.album.is_empty() {
            ui.text_mid(94.0, 72.0, &snap.album, 11.0, 400, pal.text_muted_bare, 258.0);
        }

        // Timeline estimate + anti-jitter
        // SAFETY: `GetTickCount64` returns monotonic uptime milliseconds with no preconditions.
        let now = unsafe { GetTickCount64() };
        let animate_wave = snap.playing && !reduce_motion;
        let phase = if animate_wave {
            (now as f32) * 0.0048
        } else {
            0.0
        };

        // Compact 5-bar animated soundwave indicator at top-right (`x = 326..352, cy = 34`)
        for i in 0..5usize {
            let bx = 328.0 + i as f32 * 5.0;
            let h = if animate_wave {
                let s1 = (phase * 1.45 + i as f32 * 1.15).sin();
                let s2 = (phase * 0.85 + i as f32 * 2.1).cos();
                (9.5 + (s1 * 0.65 + s2 * 0.35) * 6.0).clamp(4.0, 16.0)
            } else {
                [5.0, 9.0, 12.0, 8.0, 5.0][i]
            };
            let bar_col = if snap.playing {
                pal.music_bar_fill
            } else {
                pal.text_muted_bare
            };
            ui.fill(bx, 34.0 - h * 0.5, 2.6, h, 1.3, bar_col);
        }

        let est = estimate_position(&snap.meta(), now);
        let shown_ms = steady_position(self.last_shown_media_ms, est, snap.playing);
        self.last_shown_media_ms = Some(shown_ms);
        let frac = timeline_progress(shown_ms, snap.duration_ms);

        // Wavy seek bar hit zone 344×24 (`SC 2.5.7` direct click-to-seek)
        let seek_hov = ui.hit(ID_MUSIC_SEEK, SEEK_X, SEEK_Y, SEEK_W, SEEK_H);
        let (tx, cy, tw) = (SEEK_X, 120.0, SEEK_W);
        let wl = 20.0;
        let amp = if animate_wave { 3.8 } else { 2.4 };
        let indeterminate = snap.duration_ms == 0;
        let fw = if indeterminate { tw } else { (tw * frac).clamp(0.0, tw) };

        // Unplayed remaining track (clean rounded track after the playhead thumb)
        if !indeterminate {
            let rem_start = if fw > 0.0 { (tx + fw + 4.5).min(tx + tw) } else { tx };
            let rem_w = (tx + tw - rem_start).max(0.0);
            if rem_w > 1.0 {
                ui.fill(rem_start, cy - 1.5, rem_w, 3.0, 1.5, pal.bar_track);
                if pal.is_hc {
                    ui.outline(rem_start, cy - 1.5, rem_w, 3.0, 1.5, 1.0, pal.bar_track_border);
                }
            }
        }

        // Active wavy progress curve (soft glow + glossy accent wave + subtle specular top)
        if fw > 1.0 {
            let wave_end_trim = if indeterminate { 0.0 } else { 3.0 };
            let span = (fw - wave_end_trim).max(0.0);
            if span > 1.0 {
                if !pal.is_hc {
                    let glow = (pal.music_bar_fill.0, pal.music_bar_fill.1, pal.music_bar_fill.2, 0x36);
                    ui.wave_line(tx, cy, span, amp, wl, phase, 6.4, glow);
                }
                ui.wave_line(tx, cy, span, amp, wl, phase, 3.0, pal.music_bar_fill);
                if !pal.is_hc {
                    ui.wave_line(tx, cy - 0.6, span, amp, wl, phase, 1.0, (255, 255, 255, 0x52));
                }
            }
        }

        // Playhead thumb: sleek vertical pill at rest, circular knob on hover
        if !indeterminate {
            let kx = (tx + fw).clamp(tx + 2.0, tx + tw - 2.0);
            if seek_hov && snap.can_seek {
                ui.circle(kx, cy, 6.0, pal.knob_fill);
                ui.outline(kx - 6.0, cy - 6.0, 12.0, 12.0, 6.0, 1.5, pal.music_bar_fill);
            } else {
                ui.fill(kx - 1.75, cy - 6.0, 3.5, 12.0, 1.75, pal.knob_fill);
            }
        }

        // Elapsed / Total timestamps (`y = 132..148`, `cy = 140`)
        let elapsed = format_mm_ss(shown_ms);
        let total = format_mm_ss(snap.duration_ms);
        ui.text_mid(SEEK_X, 140.0, &elapsed, 10.5, 400, pal.text_secondary, 0.0);
        let tot_w = ui.text_w(&total, 10.5, 400);
        ui.text_mid(SEEK_X + SEEK_W - tot_w, 140.0, &total, 10.5, 400, pal.text_secondary, 0.0);

        // Transport buttons (`Prev 32×32`, `Play/Pause 40×40`, `Next 32×32`)
        for (id, x, glyph) in [
            (ID_MUSIC_PREV, 108.0, '\u{E892}'),
            (ID_MUSIC_NEXT, 220.0, '\u{E893}'),
        ] {
            let hov = ui.hit(id, x, 164.0, 32.0, 32.0);
            ui.circle(x + 16.0, 180.0, 16.0, if hov { pal.ctrl_hover } else { pal.ctrl_fill });
            if pal.is_hc {
                let bd = if hov { pal.card_hover_border } else { pal.card_border };
                ui.outline(x, 164.0, 32.0, 32.0, 16.0, pal.border_w, bd);
            }
            ui.glyph(x + 16.0, 180.0, glyph, 13.0, pal.text_primary);
        }
        let play_hov = ui.hit(ID_MUSIC_PLAY, 160.0, 160.0, 40.0, 40.0);
        ui.circle(180.0, 180.0, 20.0, pal.play_fill);
        if pal.is_hc && play_hov {
            ui.outline(158.0, 158.0, 44.0, 44.0, 22.0, pal.border_w, pal.card_border);
        }
        let play_glyph = if snap.playing { '\u{E769}' } else { '\u{E768}' };
        ui.glyph(180.0, 180.0, play_glyph, 15.0, pal.play_ink);
    }

    fn draw_music_empty(&self, ui: &mut IslandUi<'_>, pal: &Palette) {
        ui.circle(180.0, 62.0, 24.0, pal.card_fill);
        ui.outline(156.0, 38.0, 48.0, 48.0, 24.0, pal.border_w, pal.card_border);
        ui.glyph(180.0, 62.0, '\u{E8D6}', 20.0, pal.text_secondary);

        let label = i18n::t("Nothing playing");
        let lw = ui.text_w(label, 13.0, 600).min(340.0);
        let title_ink = if pal.is_hc { pal.text_primary } else { rgba4(COLOR_ISLAND_ASYNC_TITLE) };
        ui.text_mid((ISLAND_CONTENT_W_DIP - lw) * 0.5, 104.0, label, 13.0, 600, title_ink, 340.0);

        let sub = i18n::t("No active GSMTC media session detected.");
        let sw = ui.text_w(sub, 11.0, 400).min(340.0);
        ui.text_mid((ISLAND_CONTENT_W_DIP - sw) * 0.5, 126.0, sub, 11.0, 400, pal.music_empty_ink, 340.0);

        let [bx, by, bw, bh] = ASYNC_PRIMARY_CTA_RECT_DIP;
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
        if snap.timed_out {
            let [cx, cy, cw, ch] = ASYNC_CARD_RECT_DIP;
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
            ui.glyph(180.0, cy + 30.0, '\u{E7BA}', 20.0, title_ink);
            let head = i18n::t("Notification service timed out (3 s)");
            let hw = ui.text_w(head, 12.2, 600).min(cw - 24.0);
            ui.text_mid(cx + (cw - hw) * 0.5, cy + 62.0, head, 12.2, 600, title_ink, cw - 24.0);
            let sub = i18n::t("WinRT listener did not reply in time. Retry or open Settings.");
            let sw = ui.text_w(sub, 10.6, 400).min(cw - 24.0);
            ui.text_mid(cx + (cw - sw) * 0.5, cy + 88.0, sub, 10.6, 400, body_ink, cw - 24.0);
            let [lx, ly, lw, lh] = ASYNC_DUAL_LEFT_CTA_RECT_DIP;
            let [rx, ry, rw, rh] = ASYNC_DUAL_RIGHT_CTA_RECT_DIP;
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
                ui.fill(8.0, 16.0, 344.0, 112.0, ISLAND_ASYNC_CARD_R_DIP, bg);
                ui.outline(8.0, 16.0, 344.0, 112.0, ISLAND_ASYNC_CARD_R_DIP, pal.border_w, bd);
                let (glyph, gcol) = if denied {
                    ('\u{ED1A}', pal.denied_icon)
                } else {
                    ('\u{E946}', body_ink)
                };
                ui.glyph(180.0, 44.0, glyph, 20.0, gcol);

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
                let tw = ui.text_w(title, 12.2, 600).min(324.0);
                ui.text_mid((ISLAND_CONTENT_W_DIP - tw) * 0.5, 76.0, title, 12.2, 600, title_ink, 324.0);
                let sw = ui.text_w(sub, 10.5, 400).min(324.0);
                ui.text_mid((ISLAND_CONTENT_W_DIP - sw) * 0.5, 100.0, sub, 10.5, 400, body_ink, 324.0);

                Self::draw_cta_button(
                    ui,
                    ID_NOTIF_SETTINGS,
                    Rect::new(10.0, 140.0, 160.0, 28.0),
                    i18n::t("Notification Settings…"),
                    true,
                    pal,
                );
                Self::draw_cta_button(
                    ui,
                    ID_NOTIF_CENTER,
                    Rect::new(178.0, 140.0, 172.0, 28.0),
                    i18n::t("Open Notification Center"),
                    false,
                    pal,
                );
                self.notif_scroll = 0.0;
                self.notif_max_scroll = 0.0;
            }
            NotifAccessState::Pending => {
                Self::draw_skeleton_block(ui, 8.0, 18.0, 344.0, 46.0, pal, reduce_motion);
                Self::draw_skeleton_block(ui, 8.0, 74.0, 344.0, 46.0, pal, reduce_motion);
                Self::draw_spinner(ui, 180.0, 148.0, pal, reduce_motion);
                let msg = i18n::t("Loading notifications…");
                let mw = ui.text_w(msg, 12.0, 500).min(340.0);
                let ink = if pal.is_hc { pal.text_primary } else { rgba4(COLOR_ISLAND_ASYNC_MUTED) };
                ui.text_mid(
                    (ISLAND_CONTENT_W_DIP - mw) * 0.5,
                    178.0,
                    msg,
                    12.0,
                    500,
                    ink,
                    340.0,
                );
                self.notif_scroll = 0.0;
                self.notif_max_scroll = 0.0;
            }
            NotifAccessState::Unspecified => {
                ui.circle(180.0, 68.0, 24.0, pal.card_fill);
                ui.outline(156.0, 44.0, 48.0, 48.0, 24.0, pal.border_w, pal.card_border);
                ui.glyph(180.0, 68.0, '\u{E946}', 20.0, pal.denied_icon);
                let head = i18n::t("Notifications");
                let hw = ui.text_w(head, 12.2, 600).min(340.0);
                ui.text_mid((ISLAND_CONTENT_W_DIP - hw) * 0.5, 105.0, head, 12.2, 600, pal.text_primary, 340.0);
                let sub = i18n::t("Unavailable");
                let sw = ui.text_w(sub, 11.0, 400).min(340.0);
                ui.text_mid((ISLAND_CONTENT_W_DIP - sw) * 0.5, 122.0, sub, 11.0, 400, pal.text_secondary, 340.0);
                Self::draw_cta_button(
                    ui,
                    ID_NOTIF_CENTER,
                    Rect::new(94.0, 140.0, 172.0, 28.0),
                    i18n::t("Open Notification Center"),
                    false,
                    pal,
                );
                self.notif_scroll = 0.0;
                self.notif_max_scroll = 0.0;
            }
            NotifAccessState::Allowed if snap.store.is_empty() => {
                ui.circle(180.0, 86.0, 26.0, pal.card_fill);
                ui.outline(154.0, 60.0, 52.0, 52.0, 26.0, pal.border_w, pal.card_border);
                ui.glyph(180.0, 86.0, '\u{EA8F}', 20.0, pal.text_secondary);
                let msg = i18n::t("No notifications");
                let mw = ui.text_w(msg, 13.0, 600).min(340.0);
                ui.text_mid(
                    (ISLAND_CONTENT_W_DIP - mw) * 0.5,
                    130.0,
                    msg,
                    13.0,
                    600,
                    pal.text_secondary,
                    340.0,
                );
                self.notif_scroll = 0.0;
                self.notif_max_scroll = 0.0;
            }
            NotifAccessState::Allowed => {
                let head = i18n::t("Notifications");
                let hw = ui.text_mid(4.0, 14.0, head, 12.0, 600, pal.text_primary, 200.0);
                let count_str = snap.store.len().to_string();
                let cw = ui.text_w(&count_str, 10.0, 600);
                let pill_w = (cw + 12.0).max(20.0);
                let pill_x = (4.0 + hw + 8.0).max(92.0);
                ui.fill(pill_x, 6.0, pill_w, 16.0, 8.0, pal.count_pill);
                if pal.is_hc {
                    ui.outline(pill_x, 6.0, pill_w, 16.0, 8.0, 1.0, pal.card_border);
                }
                ui.text_mid(pill_x + (pill_w - cw) * 0.5, 14.0, &count_str, 10.0, 600, pal.text_primary, 0.0);

                let clr_rect = Rect::new(282.0, 2.0, 68.0, 24.0);
                let clr_hov = ui.hit(ID_NOTIF_CLEAR, clr_rect.x, clr_rect.y, clr_rect.w, clr_rect.h);
                if clr_hov {
                    ui.fill(clr_rect.x, clr_rect.y, clr_rect.w, clr_rect.h, 6.0, pal.card_fill);
                }
                let clr_lbl = i18n::t("Clear all");
                let clw = ui.text_w(clr_lbl, 10.8, 500).min(64.0);
                ui.text_mid(
                    clr_rect.x + (clr_rect.w - clw) * 0.5,
                    14.0,
                    clr_lbl,
                    10.8,
                    500,
                    pal.away_ink,
                    64.0,
                );

                let groups = snap.store.grouped();
                let mut total_h = 0.0f32;
                for (gi, (_, items)) in groups.iter().enumerate() {
                    if gi > 0 {
                        total_h += 8.0;
                    }
                    total_h += 20.0; // 16 header + 4 gap
                    total_h += items.len() as f32 * (NOTIF_CARD_H + 6.0) - 6.0;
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
                            y += 8.0;
                        }
                        if y + 16.0 >= NOTIF_LIST_Y && y <= ISLAND_CONTENT_H_DIP {
                            lui.glyph(10.0, y + 8.0, '\u{EA8F}', 9.5, pal.cpu_bar);
                            lui.text_mid(20.0, y + 8.0, app, 10.2, 600, pal.text_secondary, 290.0);
                            let gc = items.len().to_string();
                            let gcw = lui.text_w(&gc, 9.8, 400);
                            lui.text_mid(346.0 - gcw, y + 8.0, &gc, 9.8, 400, pal.text_muted_bare, 0.0);
                        }
                        y += 20.0;
                        for (ii, item) in items.iter().enumerate() {
                            let card_y = y;
                            if card_y + NOTIF_CARD_H >= NOTIF_LIST_Y && card_y <= ISLAND_CONTENT_H_DIP {
                                lui.fill(0.0, card_y, NOTIF_LIST_W, NOTIF_CARD_H, 10.0, pal.card_fill);
                                lui.outline(0.0, card_y, NOTIF_LIST_W, NOTIF_CARD_H, 10.0, pal.border_w, pal.notif_card_border);

                                let age = format_rel_time(now_ms, item.at_ms);
                                let age_w = lui.text_w(&age, 10.0, 400);
                                lui.text_mid(310.0 - age_w, card_y + 15.0, &age, 10.0, 400, pal.text_card_muted, 0.0);
                                let title_max = (310.0 - age_w - 18.0).max(40.0);
                                lui.text_mid(12.0, card_y + 15.0, &item.title, 11.5, 600, pal.text_primary, title_max);
                                if !item.body.is_empty() {
                                    let one_line = item.body.replace('\n', " ");
                                    lui.text_mid(12.0, card_y + 30.5, &one_line, 10.5, 400, pal.text_card_secondary, 298.0);
                                }

                                let dx = 318.0;
                                let dy = card_y + (NOTIF_CARD_H - 24.0) * 0.5;
                                let spot_id = ID_NOTIF_DISMISS_BASE.saturating_add(item.id);
                                let dhov = lui.hit(spot_id, dx, dy, 24.0, 24.0);
                                lui.fill(dx, dy, 24.0, 24.0, 6.0, if dhov { pal.ctrl_hover } else { pal.dim_fill });
                                if pal.is_hc {
                                    lui.outline(dx, dy, 24.0, 24.0, 6.0, 1.0, pal.card_border);
                                }
                                lui.glyph(dx + 12.0, dy + 12.0, '\u{E711}', 9.5, pal.text_card_secondary);

                                let top = dy.max(NOTIF_LIST_Y);
                                let bot = (dy + 24.0).min(ISLAND_CONTENT_H_DIP);
                                if bot > top {
                                    dismiss_hits.push((item.id, Rect::new(dx, top, 24.0, bot - top)));
                                }
                            }
                            y += NOTIF_CARD_H + if ii + 1 < items.len() { 6.0 } else { 0.0 };
                        }
                    }
                });
                self.notif_dismiss_hits = dismiss_hits;

                // Thin scrollbar (`(355, 34, 4, 182)`, `r = 2`)
                if self.notif_max_scroll > 0.0 {
                    ui.fill(355.0, 34.0, 4.0, 182.0, 2.0, pal.scroll_track);
                    let thumb_h = ((NOTIF_LIST_H / total_h) * 182.0).clamp(24.0, 182.0);
                    let frac = (self.notif_scroll / self.notif_max_scroll).clamp(0.0, 1.0);
                    let thumb_y = 34.0 + frac * (182.0 - thumb_h);
                    ui.fill(355.0, thumb_y, 4.0, thumb_h, 2.0, pal.scroll_thumb);
                }
            }
        }
    }

    fn draw_calendar(&mut self, ui: &mut IslandUi<'_>, pal: &Palette) {
        let (ty, tm, td) = fly_cal::today();
        let lang = i18n::lang();
        let title = match lang {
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
        let tw = ui.text_w(&title, 13.0, 600);
        self.cal_title_w = (tw + 12.0).min(280.0);
        let title_hov = ui.hit(ID_CAL_TITLE, 6.0, 0.0, self.cal_title_w, CAL_HEADER_H);
        if away {
            let bg = if title_hov { pal.cta_secondary_fill } else { pal.card_fill };
            ui.fill(6.0, 0.0, self.cal_title_w, CAL_HEADER_H, 6.0, bg);
            if pal.is_hc {
                ui.outline(6.0, 0.0, self.cal_title_w, CAL_HEADER_H, 6.0, 1.0, pal.card_border);
            }
        }
        ui.text_mid(
            12.0,
            12.0,
            &title,
            13.0,
            600,
            if away { pal.away_ink } else { pal.text_primary },
            268.0,
        );

        for (id, x, glyph) in [
            (ID_CAL_PREV, 296.0, '\u{E76B}'),
            (ID_CAL_NEXT, 324.0, '\u{E76C}'),
        ] {
            let hov = ui.hit(id, x, 0.0, 24.0, 24.0);
            ui.fill(x, 0.0, 24.0, 24.0, 6.0, if hov { pal.cta_secondary_fill } else { pal.card_fill });
            if pal.is_hc {
                ui.outline(x, 0.0, 24.0, 24.0, 6.0, 1.0, pal.card_border);
            }
            ui.glyph(x + 12.0, 12.0, glyph, 10.0, pal.text_primary);
        }

        // Weekday headers (`y = 24..42`, `cy = 33`)
        let heads = match lang {
            Lang::ZhCn => ["日", "一", "二", "三", "四", "五", "六"],
            Lang::Id => ["M", "S", "S", "R", "K", "J", "S"],
            Lang::En => ["S", "M", "T", "W", "T", "F", "S"],
        };
        let order = weekday_order(self.cal_week_start);
        for (col, &wd_idx) in order.iter().enumerate() {
            let label = heads[wd_idx];
            let cw = ui.text_w(label, 10.5, 600);
            let cx = CAL_INSET_X + col as f32 * CAL_CELL_W + CAL_CELL_W * 0.5;
            ui.text_mid(cx - cw * 0.5, 33.0, label, 10.5, 600, pal.text_muted_bare, 0.0);
        }

        // Fixed `6×7` (`42` cells) grid (`y = 42..186`)
        let cells = build_month_grid(self.cal_year, self.cal_month, (ty, tm, td), self.cal_week_start);
        for (idx, cell) in cells.iter().enumerate() {
            let col = (idx % 7) as f32;
            let row = (idx / 7) as f32;
            let cx = CAL_INSET_X + col * CAL_CELL_W + CAL_CELL_W * 0.5;
            let cy = CAL_GRID_Y + row * CAL_ROW_H + CAL_ROW_H * 0.5;
            if cell.is_today {
                ui.circle(cx, cy, 10.5, pal.today_fill);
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
            let sw = ui.text_w(&s, 11.5, weight);
            ui.text_mid(cx - sw * 0.5, cy, &s, 11.5, weight, ink, 0.0);
        }

        // Divider + single footer (`Date & Time Settings…`; legacy Notifications row removed)
        ui.fill(12.0, CAL_DIVIDER_Y, 336.0, 1.0, 0.0, pal.divider);
        let foot_hov = ui.hit(ID_CAL_SETTINGS, 4.0, CAL_FOOTER_Y, 352.0, CAL_FOOTER_H);
        let foot_bg = if foot_hov { pal.card_fill } else { pal.dim_fill };
        ui.fill(4.0, CAL_FOOTER_Y, 352.0, CAL_FOOTER_H, 6.0, foot_bg);
        if pal.is_hc {
            ui.outline(4.0, CAL_FOOTER_Y, 352.0, CAL_FOOTER_H, 6.0, 1.0, pal.card_border);
        }
        ui.text_mid(
            12.0,
            208.0,
            i18n::t("Date & Time Settings…"),
            11.0,
            400,
            pal.text_primary,
            320.0,
        );
        ui.glyph(344.0, 208.0, '\u{E76C}', 9.5, pal.text_secondary);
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
        let w = ISLAND_HWMON_CARD_W_DIP;
        let h = ISLAND_HWMON_CARD_H_DIP;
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

        ui.glyph(x + 18.0, y + 20.0, glyph, 11.5, icon_col);
        ui.text_mid(x + 29.0, y + 20.0, label, 11.5, 600, pal.text_card_secondary, 110.0);

        if clickable {
            ui.fill(x + 145.0, y + 10.0, 20.0, 20.0, 5.0, pal.card_fill);
            let sw_col = if hov || just_clicked {
                pal.disk_bar
            } else {
                pal.text_card_secondary
            };
            ui.glyph(x + 155.0, y + 20.0, '\u{E8AB}', 10.5, sw_col);
        }

        let hero_col = if hero_na { pal.na_ink } else { pal.text_primary };
        ui.text_mid(x + 12.0, y + 44.5, hero, 22.0, 600, hero_col, 151.0);
        ui.text_mid(x + 12.0, y + 68.0, sub, 11.0, 400, pal.text_card_muted, 151.0);

        // Progress bar `(12, 79, 151, 6)`, `r = 3`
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
            ui.text_mid(x + 12.0, y + 95.5, hint_text, 9.5, 400, pal.text_card_muted, 151.0);
        }
    }

    fn draw_hwmon(&self, ui: &mut IslandUi<'_>, pal: &Palette, reduce_motion: bool) {
        let step_x = ISLAND_HWMON_CARD_W_DIP + ISLAND_HWMON_GRID_GAP_DIP; // 185.0
        let step_y = ISLAND_HWMON_CARD_H_DIP + ISLAND_HWMON_GRID_GAP_DIP; // 115.0
        let snap = &self.hwmon_snap;
        let hw_status = self.hwmon.status();

        // M-D4 Panel 4A: initial 2x2 skeleton before first sample arrives
        if hw_status == HwMonStatus::Loading && snap.cpu_pct.is_none() && snap.ram_total_bytes == 0 {
            for &(x, y) in &[(0.0, 0.0), (step_x, 0.0), (0.0, step_y), (step_x, step_y)] {
                ui.fill(x, y, ISLAND_HWMON_CARD_W_DIP, ISLAND_HWMON_CARD_H_DIP, HWMON_CARD_R, pal.card_fill);
                ui.outline(x, y, ISLAND_HWMON_CARD_W_DIP, ISLAND_HWMON_CARD_H_DIP, HWMON_CARD_R, pal.border_w, pal.card_border);
                Self::draw_skeleton_block(ui, x + 12.0, y + 12.0, 68.0, 14.0, pal, reduce_motion);
                Self::draw_skeleton_block(ui, x + 12.0, y + 36.0, 88.0, 22.0, pal, reduce_motion);
                Self::draw_skeleton_block(ui, x + 12.0, y + 76.0, 151.0, 8.0, pal, reduce_motion);
            }
            Self::draw_spinner(ui, 180.0, 108.0, pal, reduce_motion);
            return;
        }

        // TL — CPU
        let (cpu_hero, cpu_na) = match snap.cpu_pct.filter(|v| v.is_finite()) {
            Some(p) => (format!("{}%", p.clamp(0.0, 100.0).round() as u8), false),
            None => ("N/A".to_string(), true),
        };
        let cpu_sub = format_temp_c(snap.cpu_temp_c);
        Self::draw_hwmon_card(
            ui, 0.0, 0.0, '\u{E950}', "CPU", &cpu_hero, cpu_na, &cpu_sub,
            snap.cpu_pct, pal.cpu_bar, None, false, false, pal,
        );

        // TR — GPU
        let (gpu_hero, gpu_na) = match snap.gpu_pct.filter(|v| v.is_finite()) {
            Some(p) => (format!("{}%", p.clamp(0.0, 100.0).round() as u8), false),
            None => ("N/A".to_string(), true),
        };
        let gpu_sub = format_temp_c(snap.gpu_temp_c);
        Self::draw_hwmon_card(
            ui, step_x, 0.0, '\u{E7F4}', "GPU", &gpu_hero, gpu_na, &gpu_sub,
            snap.gpu_pct, pal.gpu_bar, None, false, false, pal,
        );

        // BL — RAM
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
            ui, 0.0, step_y, '\u{E964}', "RAM", &ram_hero, ram_opt.is_none(), &ram_sub,
            ram_opt, pal.ram_bar, None, false, false, pal,
        );

        // BR — Disk (click cycles `C: -> D: -> ...` when `drives.len() >= 2`)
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
                    ui, step_x, step_y, '\u{EDA2}', &title, &hero, na, &sub,
                    pct_opt, pal.disk_bar, hint, can_cycle, self.disk_just_clicked, pal,
                );
            }
            None => {
                Self::draw_hwmon_card(
                    ui, step_x, step_y, '\u{EDA2}', "Disk --", "N/A", true,
                    i18n::t("No drives"), None, pal.disk_bar, None, false, false, pal,
                );
            }
        }

        // M-D4 Panel 4C: inline WMI timeout strip leaving Disk card click fully interactive
        if hw_status == HwMonStatus::TimedOut {
            let [bx, by, bw, bh] = ASYNC_HWMON_BANNER_RECT_DIP;
            let [rx, ry, rw, rh] = ASYNC_HWMON_RETRY_RECT_DIP;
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
            ui.glyph(bx + 14.0, by + bh * 0.5, '\u{E7BA}', 11.5, title_ink);
            ui.text_mid(
                bx + 26.0,
                by + bh * 0.5,
                i18n::t("WMI query timed out (3 s)"),
                10.5,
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
                if self.media.is_none() {
                    let [bx, by, bw, bh] = ASYNC_PRIMARY_CTA_RECT_DIP;
                    if Rect::new(bx, by, bw, bh).contains(x, y) {
                        return match media_service::status() {
                            MediaStatus::TimedOut => Some(ID_MUSIC_RETRY),
                            MediaStatus::Ready => Some(ID_MUSIC_REFRESH),
                            MediaStatus::Loading => None,
                        };
                    }
                    return None;
                }
                if Rect::new(SEEK_X, SEEK_Y, SEEK_W, SEEK_H).contains(x, y) {
                    Some(ID_MUSIC_SEEK)
                } else if Rect::new(108.0, 164.0, 32.0, 32.0).contains(x, y) {
                    Some(ID_MUSIC_PREV)
                } else if Rect::new(160.0, 160.0, 40.0, 40.0).contains(x, y) {
                    Some(ID_MUSIC_PLAY)
                } else if Rect::new(220.0, 164.0, 32.0, 32.0).contains(x, y) {
                    Some(ID_MUSIC_NEXT)
                } else {
                    None
                }
            }
            IslandTabId::Notifications => {
                if self.notif_snap.timed_out {
                    let [lx, ly, lw, lh] = ASYNC_DUAL_LEFT_CTA_RECT_DIP;
                    let [rx, ry, rw, rh] = ASYNC_DUAL_RIGHT_CTA_RECT_DIP;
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
                        if Rect::new(10.0, 140.0, 160.0, 28.0).contains(x, y) {
                            Some(ID_NOTIF_SETTINGS)
                        } else if Rect::new(178.0, 140.0, 172.0, 28.0).contains(x, y) {
                            Some(ID_NOTIF_CENTER)
                        } else {
                            None
                        }
                    }
                    NotifAccessState::Unspecified => {
                        if Rect::new(94.0, 140.0, 172.0, 28.0).contains(x, y) {
                            Some(ID_NOTIF_CENTER)
                        } else {
                            None
                        }
                    }
                    NotifAccessState::Allowed if !self.notif_snap.store.is_empty() => {
                        if Rect::new(282.0, 2.0, 68.0, 24.0).contains(x, y) {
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
                if Rect::new(296.0, 0.0, 24.0, 24.0).contains(x, y) {
                    Some(ID_CAL_PREV)
                } else if Rect::new(324.0, 0.0, 24.0, 24.0).contains(x, y) {
                    Some(ID_CAL_NEXT)
                } else if Rect::new(6.0, 0.0, self.cal_title_w, CAL_HEADER_H).contains(x, y) {
                    Some(ID_CAL_TITLE)
                } else if Rect::new(4.0, CAL_FOOTER_Y, 352.0, CAL_FOOTER_H).contains(x, y) {
                    Some(ID_CAL_SETTINGS)
                } else {
                    None
                }
            }
            IslandTabId::HardwareMonitor => {
                if self.hwmon.status() == HwMonStatus::TimedOut {
                    let [rx, ry, rw, rh] = ASYNC_HWMON_RETRY_RECT_DIP;
                    if Rect::new(rx, ry, rw, rh).contains(x, y) {
                        return Some(ID_HWMON_RETRY);
                    }
                }
                let x0 = ISLAND_HWMON_CARD_W_DIP + ISLAND_HWMON_GRID_GAP_DIP;
                let y0 = ISLAND_HWMON_CARD_H_DIP + ISLAND_HWMON_GRID_GAP_DIP;
                if self.drives.can_cycle()
                    && Rect::new(x0, y0, ISLAND_HWMON_CARD_W_DIP, ISLAND_HWMON_CARD_H_DIP).contains(x, y)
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
                let Some(snap) = self.media.as_ref() else {
                    let [bx, by, bw, bh] = ASYNC_PRIMARY_CTA_RECT_DIP;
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
                if Rect::new(108.0, 164.0, 32.0, 32.0).contains(x_dip, y_dip) {
                    media_service::send(MusicAction::Prev);
                    return IslandAction::Redraw;
                }
                if Rect::new(160.0, 160.0, 40.0, 40.0).contains(x_dip, y_dip) {
                    media_service::send(MusicAction::PlayPause);
                    return IslandAction::Redraw;
                }
                if Rect::new(220.0, 164.0, 32.0, 32.0).contains(x_dip, y_dip) {
                    media_service::send(MusicAction::Next);
                    return IslandAction::Redraw;
                }
                IslandAction::None
            }
            IslandTabId::Notifications => {
                if self.notif_snap.timed_out {
                    let [lx, ly, lw, lh] = ASYNC_DUAL_LEFT_CTA_RECT_DIP;
                    let [rx, ry, rw, rh] = ASYNC_DUAL_RIGHT_CTA_RECT_DIP;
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
                        if Rect::new(10.0, 140.0, 160.0, 28.0).contains(x_dip, y_dip) {
                            IslandAction::OpenSettings(URI_NOTIF_SETTINGS)
                        } else if Rect::new(178.0, 140.0, 172.0, 28.0).contains(x_dip, y_dip) {
                            IslandAction::LaunchUri(URI_ACTION_CENTER)
                        } else {
                            IslandAction::None
                        }
                    }
                    NotifAccessState::Unspecified => {
                        if Rect::new(94.0, 140.0, 172.0, 28.0).contains(x_dip, y_dip) {
                            IslandAction::LaunchUri(URI_ACTION_CENTER)
                        } else {
                            IslandAction::None
                        }
                    }
                    NotifAccessState::Allowed if !self.notif_snap.store.is_empty() => {
                        if Rect::new(282.0, 2.0, 68.0, 24.0).contains(x_dip, y_dip) {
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
                if Rect::new(296.0, 0.0, 24.0, 24.0).contains(x_dip, y_dip) {
                    let (y, m) = step_month(self.cal_year, self.cal_month, -1);
                    self.cal_year = y;
                    self.cal_month = m;
                    return IslandAction::Redraw;
                }
                if Rect::new(324.0, 0.0, 24.0, 24.0).contains(x_dip, y_dip) {
                    let (y, m) = step_month(self.cal_year, self.cal_month, 1);
                    self.cal_year = y;
                    self.cal_month = m;
                    return IslandAction::Redraw;
                }
                if Rect::new(6.0, 0.0, self.cal_title_w, CAL_HEADER_H).contains(x_dip, y_dip) {
                    let (ty, tm, _) = fly_cal::today();
                    if (self.cal_year, self.cal_month) != (ty, tm) {
                        self.cal_year = ty;
                        self.cal_month = tm;
                        return IslandAction::Redraw;
                    }
                    return IslandAction::None;
                }
                if Rect::new(4.0, CAL_FOOTER_Y, 352.0, CAL_FOOTER_H).contains(x_dip, y_dip) {
                    return IslandAction::OpenSettings(URI_DATETIME_SETTINGS);
                }
                IslandAction::None
            }
            IslandTabId::HardwareMonitor => {
                if self.hwmon.status() == HwMonStatus::TimedOut {
                    let [rx, ry, rw, rh] = ASYNC_HWMON_RETRY_RECT_DIP;
                    if Rect::new(rx, ry, rw, rh).contains(x_dip, y_dip) {
                        self.hwmon.retry();
                        return IslandAction::Redraw;
                    }
                }
                let x0 = ISLAND_HWMON_CARD_W_DIP + ISLAND_HWMON_GRID_GAP_DIP;
                let y0 = ISLAND_HWMON_CARD_H_DIP + ISLAND_HWMON_GRID_GAP_DIP;
                if self.drives.can_cycle()
                    && Rect::new(x0, y0, ISLAND_HWMON_CARD_W_DIP, ISLAND_HWMON_CARD_H_DIP)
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
