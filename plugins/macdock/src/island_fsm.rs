//! Pure-Rust click-only state machine and canonical host-to-tab contract
//! for the Dynamic Island notch (`R2`–`R5`, `ADR-05`, `H-01..H-07`).
//!
//! Zero `windows::*` dependency: exported from `lib.rs` so every transition,
//! anti-reopen guard, and `DROP-01..06` negative invariant can be tested
//! deterministically on Linux and Windows.
//!
//! Single definition source for `WM_ISLAND_*` offsets, `ISLAND_MASK_*` bits,
//! `IslandTabId`, `IslandCollapsedSummary`, `IslandAction`, `IslandVisualMode`,
//! `IslandRenderCtx`, and `IslandTabHost` — imported directly by the 4-tab
//! modules without duplication.

/// Global-unique Win32 message offset above `WM_APP` (`0x8000`) for coalesced
/// background-worker data notifications posted to `MenuBar.hwnd` (`H-03`, `H-05`).
pub const WM_ISLAND_DATA_OFFSET: u32 = 50;

/// Global-unique Win32 message offset above `WM_APP` (`0x8000`) signaling that
/// an expand or collapse animation settled.
pub const WM_ISLAND_ANIM_DONE_OFFSET: u32 = 51;

/// `wParam` bitmask bits for `WM_ISLAND_DATA` (`H-03`).
pub const ISLAND_MASK_MUSIC: u32 = 1 << 0;
pub const ISLAND_MASK_NOTIFICATIONS: u32 = 1 << 1;
pub const ISLAND_MASK_CALENDAR: u32 = 1 << 2;
pub const ISLAND_MASK_HWMON: u32 = 1 << 3;
pub const ISLAND_MASK_SUMMARY: u32 = 1 << 4;
pub const ISLAND_MASK_ALL: u32 = 0x1F;

/// Anti-reopen guard duration (ms) applied strictly after `OverlayDeactivated`
/// (`component.dynamic_island.anti_reopen_ms`).
pub const ANTI_REOPEN_MS: u64 = 200;

/// Normal expand duration in milliseconds (`component.dynamic_island.motion_expand_ms`).
pub const EXPAND_MS: u32 = 220;

/// Normal collapse duration in milliseconds (`component.dynamic_island.motion_collapse_ms`).
pub const COLLAPSE_MS: u32 = 170;

/// `ReduceMotion` fade-only duration in milliseconds (`component.dynamic_island.motion_reduce_fade_ms`).
pub const REDUCE_FADE_MS: u32 = 150;

/// Idle delay (ms) after collapse before releasing cached `IslandOverlay` surfaces
/// (`component.dynamic_island.buffer_drop_idle_ms`).
pub const BUFFER_DROP_IDLE_MS: u64 = 30_000;

/// Fixed 4-tab order inside the Dynamic Island (`R4`, `ADR-06`, `H-07`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum IslandTabId {
    #[default]
    Music = 0,
    Notifications = 1,
    Calendar = 2,
    HardwareMonitor = 3,
}

impl IslandTabId {
    /// All four fixed tabs in display order (`0..=3`).
    pub const ALL: [Self; 4] = [
        Self::Music,
        Self::Notifications,
        Self::Calendar,
        Self::HardwareMonitor,
    ];

    /// Converts a zero-based tab index (`0..=3`) into an [`IslandTabId`].
    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::Music),
            1 => Some(Self::Notifications),
            2 => Some(Self::Calendar),
            3 => Some(Self::HardwareMonitor),
            _ => None,
        }
    }

    /// Returns the corresponding `ISLAND_MASK_*` bit for this tab.
    pub const fn mask(self) -> u32 {
        1 << (self as u32)
    }
}

/// Compact read-only snapshot rendered as `Ø6.0 DIP` indicator dots inside the
/// collapsed notch. Updating this snapshot never expands the notch (`DROP-06`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IslandCollapsedSummary {
    pub media_playing: bool,
    /// Always `0` when unpackaged (`NoIdentity`) or when access is denied.
    pub unread_count: u32,
}

impl IslandCollapsedSummary {
    /// True when at least one collapsed indicator dot should be shown.
    pub const fn has_indicator(self) -> bool {
        self.media_playing || self.unread_count > 0
    }
}

/// Action returned by a tab from `on_click` (`H-01`).
///
/// Uses `&'static str` targets so only allowlisted static URIs are routed via
/// `winrust_adapter::open_settings` or `winrust_adapter::launch_deelevated`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IslandAction {
    #[default]
    None,
    Redraw,
    OpenSettings(&'static str),
    LaunchUri(&'static str),
    CloseIsland,
}

/// Pure-Rust `M-D4` async state classification shared across all 4 Dynamic Island tabs (`v3.1.0`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IslandAsyncState {
    #[default]
    Loading,
    Ready,
    Empty,
    Unavailable,
    TimedOut,
}

// SYNC_V3_1_TOKEN: component.dynamic_island.async_state.reduce_motion_skeleton_static (v3.1.0)
pub const REDUCE_MOTION_SKELETON_STATIC: bool = true;

/// Resolves the canonical `M-D4` async display state with strict precedence:
/// `TimedOut` > `Unavailable` > `Loading` > `Empty` > `Ready`.
pub const fn resolve_async_state(
    loading: bool,
    timed_out: bool,
    unavailable: bool,
    empty: bool,
) -> IslandAsyncState {
    if timed_out {
        IslandAsyncState::TimedOut
    } else if unavailable {
        IslandAsyncState::Unavailable
    } else if loading {
        IslandAsyncState::Loading
    } else if empty {
        IslandAsyncState::Empty
    } else {
        IslandAsyncState::Ready
    }
}

/// Returns a deterministic skeleton shimmer phase in `[0.0, 1.0)`.
/// When `reduce_motion` is active (`REDUCE_MOTION_SKELETON_STATIC == true`), strictly returns `0.0`.
pub fn skeleton_shimmer_phase(elapsed_ms: u64, reduce_motion: bool) -> f32 {
    if reduce_motion && REDUCE_MOTION_SKELETON_STATIC {
        return 0.0;
    }
    ((elapsed_ms % 1_200) as f32) / 1_200.0
}

/// Active shell surface and accessibility mode (`dsg4_sa3-accessibility-fallback-spec.md` §3.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IslandVisualMode {
    #[default]
    Win11Dark,
    Win10Fallback,
    HighContrastDark,
    HighContrastLight,
}

impl IslandVisualMode {
    /// True for either `HighContrastDark` or `HighContrastLight`.
    pub const fn is_high_contrast(self) -> bool {
        matches!(self, Self::HighContrastDark | Self::HighContrastLight)
    }

    /// True when Windows 10 frosted fallback (`os_build < 22000`) is active (`A11Y-07`).
    pub const fn is_win10_fallback(self) -> bool {
        matches!(self, Self::Win10Fallback)
    }
}

/// Per-draw context passed to `IslandTabRenderer::draw` (DIPs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IslandRenderCtx {
    pub s: f32,
    pub ox: f32,
    pub oy: f32,
    pub w: f32,
    pub h: f32,
    pub mouse: Option<(f32, f32)>,
    pub pressed: bool,
    pub mode: IslandVisualMode,
    pub reduce_motion: bool,
}

/// Non-blocking UI-thread lifecycle and input contract between `IslandOverlay`
/// and the 4-tab host (`H-01..H-07`, `rnd4_sa4-master-architecture.md` §5.2).
pub trait IslandTabHost {
    fn on_open(&mut self, tab: IslandTabId);
    fn on_tab_change(&mut self, prev: IslandTabId, next: IslandTabId);
    fn on_close(&mut self);
    fn set_fullscreen_paused(&mut self, paused: bool);
    fn tick_ms(&self) -> u32;
    fn on_data_ready(&mut self, mask: u32) -> bool;
    fn collapsed_summary(&self) -> IslandCollapsedSummary;
    fn on_click(&mut self, tab: IslandTabId, x_dip: f32, y_dip: f32) -> IslandAction;
    fn on_wheel(&mut self, tab: IslandTabId, delta: i32) -> bool;
}

/// Six-state click-only FSM (`rnd4_sa2-click-only-state-motion-spec.md` §2.1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum IslandState {
    HiddenFullscreen,
    #[default]
    CollapsedIdle,
    CollapsedHover,
    Expanding {
        p: f32,
        from_w: f32,
        target_tab: IslandTabId,
        reduce_motion: bool,
    },
    Expanded {
        active_tab: IslandTabId,
    },
    Collapsing {
        p: f32,
        to_w: f32,
        from_tab: IslandTabId,
        reduce_motion: bool,
    },
}

impl IslandState {
    /// True while the overlay window is actively animating (`App::awake()`).
    pub const fn is_animating(self) -> bool {
        matches!(self, Self::Expanding { .. } | Self::Collapsing { .. })
    }

    /// True while `IslandOverlay` owns rendering of the notch.
    pub const fn is_overlay_visible(self) -> bool {
        matches!(
            self,
            Self::Expanding { .. } | Self::Expanded { .. } | Self::Collapsing { .. }
        )
    }

    /// True when the overlay is open or opening (eligible to lift above desktop on `Win+D`).
    pub const fn is_open_or_opening(self) -> bool {
        matches!(self, Self::Expanding { .. } | Self::Expanded { .. })
    }
}

/// Input events fed into [`IslandFsm::step`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IslandEvent {
    BarHoverEnter,
    BarHoverLeave,
    BarNotchClickUp {
        now_ms: u64,
        from_w: f32,
        reduce_motion: bool,
    },
    /// Programmatic toggle targeting a specific tab (e.g. legacy `Extra::Calendar` redirect).
    OpenTab {
        tab: IslandTabId,
        from_w: f32,
        reduce_motion: bool,
    },
    AnimTick {
        dt_ms: f32,
    },
    HeaderClickUp {
        reduce_motion: bool,
    },
    KeyEscape {
        reduce_motion: bool,
    },
    OverlayDeactivated {
        now_ms: u64,
        reduce_motion: bool,
    },
    ExternalFlyoutOpening {
        reduce_motion: bool,
    },
    ContextMenuOpening {
        reduce_motion: bool,
    },
    DisplayChanged,
    TabClickUp(IslandTabId),
    /// Strictly ignored for open/close state (`DROP-02`).
    OverlayMouseLeave,
    /// Strictly ignored for open/close state (`R3`).
    BarNotchRightClick,
    /// Strictly ignored for open/close state (`R3`).
    BarNotchMiddleClick,
    /// Strictly ignored for open/close state when collapsed (`R3`).
    BarNotchWheel(i32),
    /// Coalesced `WM_ISLAND_DATA` bitmask (`DROP-06`: never expands).
    DataReady(u32),
    TabTimerTick,
    FullscreenChanged(bool),
    BufferDropTimerFired,
}

/// Ordered side-effects produced by [`IslandFsm::step`].
///
/// The ordering preserves Option A1 flicker-free handoff:
/// - Expand: `ShowOverlayFrame0` before `SetMenuBarOverlayActive(true)`.
/// - Collapse finish: `SetMenuBarOverlayActive(false)` + `RedrawMenuBar` before `HideOverlay`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IslandEffect {
    CloseOtherFlyouts,
    RedrawMenuBar,
    SetMenuBarOverlayActive(bool),
    NotifyOnOpen(IslandTabId),
    NotifyOnTabChange(IslandTabId, IslandTabId),
    NotifyOnClose,
    NotifyOnDataReady(u32),
    SetFullscreenPaused(bool),
    ShowOverlayFrame0,
    HideOverlay,
    FocusOverlay,
    SetOverlayClickThrough(bool),
    RenderOverlayFrame(f32),
    RenderOverlaySteady,
    InvalidateContentCache,
    StartAnim,
    StopAnim,
    PostAnimDone,
    SyncTabTimer,
    ClearTabTimer,
    ArmBufferDropTimer(u64),
    CancelBufferDropTimer,
    DropBuffers,
}

/// Deterministic 100% click-only state machine for the Dynamic Island.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IslandFsm {
    state: IslandState,
    last_active_tab: IslandTabId,
    last_collapsed_w: f32,
    last_collapsed_by_deactivate: bool,
    last_deactivated_ms: Option<u64>,
}

impl IslandFsm {
    /// Creates a new FSM starting in `CollapsedIdle` with `Tab #1 / Music = 0`.
    pub fn new(initial_collapsed_w: f32) -> Self {
        Self {
            state: IslandState::CollapsedIdle,
            last_active_tab: IslandTabId::Music,
            last_collapsed_w: initial_collapsed_w,
            last_collapsed_by_deactivate: false,
            last_deactivated_ms: None,
        }
    }

    pub fn state(&self) -> IslandState {
        self.state
    }

    pub fn last_active_tab(&self) -> IslandTabId {
        self.last_active_tab
    }

    pub fn active_or_target_tab(&self) -> IslandTabId {
        match self.state {
            IslandState::Expanding { target_tab, .. } => target_tab,
            IslandState::Expanded { active_tab } => active_tab,
            IslandState::Collapsing { from_tab, .. } => from_tab,
            _ => self.last_active_tab,
        }
    }

    pub fn set_last_collapsed_w(&mut self, w: f32) {
        if w.is_finite() && w > 0.0 {
            self.last_collapsed_w = w;
        }
    }

    /// True only when the most recent collapse was triggered by `OverlayDeactivated`
    /// and fewer than [`ANTI_REOPEN_MS`] (200 ms) have elapsed.
    pub fn anti_reopen_active(&self, now_ms: u64) -> bool {
        self.last_collapsed_by_deactivate
            && self
                .last_deactivated_ms
                .is_some_and(|t| now_ms.saturating_sub(t) < ANTI_REOPEN_MS)
    }

    /// Advances the state machine by one event and returns the ordered effects to execute.
    pub fn step(&mut self, event: IslandEvent) -> Vec<IslandEffect> {
        let mut out = Vec::new();
        match event {
            IslandEvent::BarHoverEnter => {
                if self.state == IslandState::CollapsedIdle {
                    self.state = IslandState::CollapsedHover;
                    out.push(IslandEffect::RedrawMenuBar);
                }
            }
            IslandEvent::BarHoverLeave => {
                if self.state == IslandState::CollapsedHover {
                    self.state = IslandState::CollapsedIdle;
                    out.push(IslandEffect::RedrawMenuBar);
                }
            }
            IslandEvent::OverlayMouseLeave
            | IslandEvent::BarNotchRightClick
            | IslandEvent::BarNotchMiddleClick
            | IslandEvent::BarNotchWheel(_) => {}

            IslandEvent::BarNotchClickUp {
                now_ms,
                from_w,
                reduce_motion,
            } => {
                self.set_last_collapsed_w(from_w);
                match self.state {
                    IslandState::CollapsedIdle | IslandState::CollapsedHover => {
                        if !self.anti_reopen_active(now_ms) {
                            let tab = self.last_active_tab;
                            self.begin_expand_from_collapsed(tab, from_w, reduce_motion, &mut out);
                        }
                    }
                    IslandState::Collapsing { p, to_w, .. } => {
                        if !self.anti_reopen_active(now_ms) {
                            let tab = self.last_active_tab;
                            let w = if from_w > 0.0 { from_w } else { to_w };
                            self.state = IslandState::Expanding {
                                p: p.clamp(0.0, 1.0),
                                from_w: w,
                                target_tab: tab,
                                reduce_motion,
                            };
                            out.push(IslandEffect::CancelBufferDropTimer);
                            out.push(IslandEffect::CloseOtherFlyouts);
                            out.push(IslandEffect::SetOverlayClickThrough(false));
                            out.push(IslandEffect::NotifyOnOpen(tab));
                            out.push(IslandEffect::InvalidateContentCache);
                            out.push(IslandEffect::FocusOverlay);
                            out.push(IslandEffect::StartAnim);
                        }
                    }
                    IslandState::Expanding { .. } | IslandState::Expanded { .. } => {
                        self.begin_collapse(false, None, reduce_motion, &mut out);
                    }
                    IslandState::HiddenFullscreen => {}
                }
            }

            IslandEvent::OpenTab {
                tab,
                from_w,
                reduce_motion,
            } => {
                self.set_last_collapsed_w(from_w);
                match self.state {
                    IslandState::CollapsedIdle | IslandState::CollapsedHover => {
                        self.last_active_tab = tab;
                        self.begin_expand_from_collapsed(tab, from_w, reduce_motion, &mut out);
                    }
                    IslandState::Expanded { active_tab } => {
                        if active_tab == tab {
                            self.begin_collapse(false, None, reduce_motion, &mut out);
                        } else {
                            self.last_active_tab = tab;
                            self.state = IslandState::Expanded { active_tab: tab };
                            out.push(IslandEffect::NotifyOnTabChange(active_tab, tab));
                            out.push(IslandEffect::SyncTabTimer);
                            out.push(IslandEffect::InvalidateContentCache);
                            out.push(IslandEffect::RenderOverlaySteady);
                        }
                    }
                    IslandState::Expanding {
                        p,
                        from_w: cur_w,
                        target_tab,
                        reduce_motion: cur_rm,
                    } => {
                        if target_tab != tab {
                            self.last_active_tab = tab;
                            self.state = IslandState::Expanding {
                                p,
                                from_w: cur_w,
                                target_tab: tab,
                                reduce_motion: cur_rm,
                            };
                            out.push(IslandEffect::NotifyOnTabChange(target_tab, tab));
                            out.push(IslandEffect::InvalidateContentCache);
                        }
                    }
                    IslandState::Collapsing { p, to_w, .. } => {
                        self.last_active_tab = tab;
                        let w = if from_w > 0.0 { from_w } else { to_w };
                        self.state = IslandState::Expanding {
                            p: p.clamp(0.0, 1.0),
                            from_w: w,
                            target_tab: tab,
                            reduce_motion,
                        };
                        out.push(IslandEffect::CancelBufferDropTimer);
                        out.push(IslandEffect::CloseOtherFlyouts);
                        out.push(IslandEffect::SetOverlayClickThrough(false));
                        out.push(IslandEffect::NotifyOnOpen(tab));
                        out.push(IslandEffect::InvalidateContentCache);
                        out.push(IslandEffect::FocusOverlay);
                        out.push(IslandEffect::StartAnim);
                    }
                    IslandState::HiddenFullscreen => {}
                }
            }

            IslandEvent::HeaderClickUp { reduce_motion }
            | IslandEvent::KeyEscape { reduce_motion }
            | IslandEvent::ExternalFlyoutOpening { reduce_motion }
            | IslandEvent::ContextMenuOpening { reduce_motion } => {
                self.begin_collapse(false, None, reduce_motion, &mut out);
            }
            IslandEvent::OverlayDeactivated {
                now_ms,
                reduce_motion,
            } => {
                self.begin_collapse(true, Some(now_ms), reduce_motion, &mut out);
            }

            IslandEvent::DisplayChanged => {
                if self.state.is_overlay_visible() {
                    self.last_active_tab = self.active_or_target_tab();
                    self.last_collapsed_by_deactivate = false;
                    self.state = IslandState::CollapsedIdle;
                    out.push(IslandEffect::ClearTabTimer);
                    out.push(IslandEffect::NotifyOnClose);
                    out.push(IslandEffect::SetMenuBarOverlayActive(false));
                    out.push(IslandEffect::RedrawMenuBar);
                    out.push(IslandEffect::HideOverlay);
                    out.push(IslandEffect::SetOverlayClickThrough(false));
                    out.push(IslandEffect::StopAnim);
                    out.push(IslandEffect::DropBuffers);
                } else {
                    out.push(IslandEffect::DropBuffers);
                }
            }

            IslandEvent::TabClickUp(next) => {
                if let IslandState::Expanded { active_tab } = self.state {
                    if next != active_tab {
                        self.last_active_tab = next;
                        self.state = IslandState::Expanded { active_tab: next };
                        out.push(IslandEffect::NotifyOnTabChange(active_tab, next));
                        out.push(IslandEffect::SyncTabTimer);
                        out.push(IslandEffect::InvalidateContentCache);
                        out.push(IslandEffect::RenderOverlaySteady);
                    }
                }
            }

            IslandEvent::AnimTick { dt_ms } => {
                let dt = if dt_ms.is_finite() && dt_ms > 0.0 {
                    dt_ms
                } else {
                    0.0
                };
                match self.state {
                    IslandState::Expanding {
                        p,
                        from_w,
                        target_tab,
                        reduce_motion,
                    } => {
                        let dur = if reduce_motion {
                            REDUCE_FADE_MS as f32
                        } else {
                            EXPAND_MS as f32
                        };
                        let next_p = p + dt / dur;
                        if next_p < 1.0 {
                            self.state = IslandState::Expanding {
                                p: next_p,
                                from_w,
                                target_tab,
                                reduce_motion,
                            };
                            out.push(IslandEffect::RenderOverlayFrame(next_p));
                        } else {
                            self.last_active_tab = target_tab;
                            self.state = IslandState::Expanded {
                                active_tab: target_tab,
                            };
                            out.push(IslandEffect::RenderOverlayFrame(1.0));
                            out.push(IslandEffect::PostAnimDone);
                            out.push(IslandEffect::StopAnim);
                            out.push(IslandEffect::SyncTabTimer);
                        }
                    }
                    IslandState::Collapsing {
                        p,
                        to_w,
                        from_tab,
                        reduce_motion,
                    } => {
                        let dur = if reduce_motion {
                            REDUCE_FADE_MS as f32
                        } else {
                            COLLAPSE_MS as f32
                        };
                        let next_p = p - dt / dur;
                        if next_p > 0.0 {
                            self.state = IslandState::Collapsing {
                                p: next_p,
                                to_w,
                                from_tab,
                                reduce_motion,
                            };
                            out.push(IslandEffect::RenderOverlayFrame(next_p));
                        } else {
                            self.state = IslandState::CollapsedIdle;
                            // A1 flicker-free handoff: redraw MenuBar Layer 3 BEFORE SW_HIDE.
                            out.push(IslandEffect::SetMenuBarOverlayActive(false));
                            out.push(IslandEffect::RedrawMenuBar);
                            out.push(IslandEffect::HideOverlay);
                            out.push(IslandEffect::SetOverlayClickThrough(false));
                            out.push(IslandEffect::PostAnimDone);
                            out.push(IslandEffect::StopAnim);
                            out.push(IslandEffect::ArmBufferDropTimer(BUFFER_DROP_IDLE_MS));
                        }
                    }
                    _ => {}
                }
            }

            IslandEvent::DataReady(mask) => {
                if mask != 0 {
                    out.push(IslandEffect::NotifyOnDataReady(mask));
                    if (mask & ISLAND_MASK_SUMMARY) != 0 {
                        out.push(IslandEffect::RedrawMenuBar);
                    }
                }
            }
            IslandEvent::TabTimerTick => {
                if matches!(self.state, IslandState::Expanded { .. }) {
                    out.push(IslandEffect::InvalidateContentCache);
                    out.push(IslandEffect::RenderOverlaySteady);
                }
            }

            IslandEvent::FullscreenChanged(true) => {
                if self.state != IslandState::HiddenFullscreen {
                    let was_visible = self.state.is_overlay_visible();
                    let was_open = self.state.is_open_or_opening();
                    if was_visible {
                        self.last_active_tab = self.active_or_target_tab();
                    }
                    self.last_collapsed_by_deactivate = false;
                    self.state = IslandState::HiddenFullscreen;
                    out.push(IslandEffect::CancelBufferDropTimer);
                    if was_open {
                        out.push(IslandEffect::ClearTabTimer);
                        out.push(IslandEffect::NotifyOnClose);
                    }
                    if was_visible {
                        out.push(IslandEffect::SetMenuBarOverlayActive(false));
                        out.push(IslandEffect::HideOverlay);
                        out.push(IslandEffect::SetOverlayClickThrough(false));
                        out.push(IslandEffect::StopAnim);
                    }
                    out.push(IslandEffect::DropBuffers);
                    out.push(IslandEffect::SetFullscreenPaused(true));
                }
            }
            IslandEvent::FullscreenChanged(false) => {
                if self.state == IslandState::HiddenFullscreen {
                    self.state = IslandState::CollapsedIdle;
                    out.push(IslandEffect::SetFullscreenPaused(false));
                    out.push(IslandEffect::RedrawMenuBar);
                }
            }

            IslandEvent::BufferDropTimerFired => {
                if !self.state.is_overlay_visible() {
                    out.push(IslandEffect::CancelBufferDropTimer);
                    out.push(IslandEffect::DropBuffers);
                }
            }
        }
        out
    }

    fn begin_expand_from_collapsed(
        &mut self,
        tab: IslandTabId,
        from_w: f32,
        reduce_motion: bool,
        out: &mut Vec<IslandEffect>,
    ) {
        let w = if from_w.is_finite() && from_w > 0.0 {
            from_w
        } else {
            self.last_collapsed_w
        };
        self.state = IslandState::Expanding {
            p: 0.0,
            from_w: w,
            target_tab: tab,
            reduce_motion,
        };
        out.push(IslandEffect::CancelBufferDropTimer);
        out.push(IslandEffect::CloseOtherFlyouts);
        out.push(IslandEffect::NotifyOnOpen(tab));
        out.push(IslandEffect::SetOverlayClickThrough(false));
        out.push(IslandEffect::InvalidateContentCache);
        // A1 flicker-free handoff: present & SW_SHOW frame 0 BEFORE clearing MenuBar Layer 3.
        out.push(IslandEffect::ShowOverlayFrame0);
        out.push(IslandEffect::SetMenuBarOverlayActive(true));
        out.push(IslandEffect::FocusOverlay);
        out.push(IslandEffect::StartAnim);
    }

    fn begin_collapse(
        &mut self,
        by_deactivate: bool,
        now_ms: Option<u64>,
        reduce_motion: bool,
        out: &mut Vec<IslandEffect>,
    ) {
        let (p, from_tab, to_w) = match self.state {
            IslandState::Expanded { active_tab } => (1.0, active_tab, self.last_collapsed_w),
            IslandState::Expanding {
                p,
                from_w,
                target_tab,
                ..
            } => (p.clamp(0.0, 1.0), target_tab, from_w),
            _ => return,
        };
        self.last_active_tab = from_tab;
        self.last_collapsed_by_deactivate = by_deactivate;
        if by_deactivate {
            self.last_deactivated_ms = now_ms;
        }
        self.state = IslandState::Collapsing {
            p,
            to_w,
            from_tab,
            reduce_motion,
        };
        out.push(IslandEffect::ClearTabTimer);
        out.push(IslandEffect::NotifyOnClose);
        out.push(IslandEffect::SetOverlayClickThrough(true));
        out.push(IslandEffect::StartAnim);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(effects: &[IslandEffect], target: IslandEffect) -> usize {
        effects
            .iter()
            .position(|e| e == &target)
            .unwrap_or_else(|| panic!("missing effect {target:?} in {effects:?}"))
    }

    #[test]
    fn t_prg4_sa2_06_full_cycle_tab_persistence_and_reverse() {
        let mut fsm = IslandFsm::new(184.0);
        assert_eq!(fsm.state(), IslandState::CollapsedIdle);
        assert_eq!(fsm.last_active_tab(), IslandTabId::Music);

        // Hover enters and leaves without opening.
        assert_eq!(
            fsm.step(IslandEvent::BarHoverEnter),
            vec![IslandEffect::RedrawMenuBar]
        );
        assert_eq!(fsm.state(), IslandState::CollapsedHover);

        // Click expands with A1 handoff order: ShowOverlayFrame0 before SetMenuBarOverlayActive(true).
        let fx = fsm.step(IslandEvent::BarNotchClickUp {
            now_ms: 1_000,
            from_w: 184.0,
            reduce_motion: false,
        });
        assert!(pos(&fx, IslandEffect::CloseOtherFlyouts) < pos(&fx, IslandEffect::ShowOverlayFrame0));
        assert!(
            pos(&fx, IslandEffect::ShowOverlayFrame0)
                < pos(&fx, IslandEffect::SetMenuBarOverlayActive(true))
        );
        assert!(fsm.state().is_animating());

        // Mid-expand tick (110 / 220 = 0.5).
        let mid = fsm.step(IslandEvent::AnimTick { dt_ms: 110.0 });
        assert!(matches!(mid.as_slice(), [IslandEffect::RenderOverlayFrame(p)] if (*p - 0.5).abs() < 1e-5));

        // Interruptible reverse from p = 0.5 into Collapsing.
        let rev = fsm.step(IslandEvent::KeyEscape {
            reduce_motion: false,
        });
        assert!(rev.contains(&IslandEffect::SetOverlayClickThrough(true)));
        assert!(matches!(fsm.state(), IslandState::Collapsing { p, .. } if (p - 0.5).abs() < 1e-5));

        // Interruptible reverse back to Expanding (by_deactivate = false -> guard inactive).
        let rev2 = fsm.step(IslandEvent::BarNotchClickUp {
            now_ms: 1_010,
            from_w: 184.0,
            reduce_motion: false,
        });
        assert!(rev2.contains(&IslandEffect::SetOverlayClickThrough(false)));
        assert!(matches!(fsm.state(), IslandState::Expanding { p, .. } if (p - 0.5).abs() < 1e-5));

        // Finish expanding.
        let done = fsm.step(IslandEvent::AnimTick { dt_ms: 120.0 });
        assert_eq!(
            fsm.state(),
            IslandState::Expanded {
                active_tab: IslandTabId::Music
            }
        );
        assert!(done.contains(&IslandEffect::PostAnimDone));
        assert!(done.contains(&IslandEffect::SyncTabTimer));

        // Instant tab switch (0 ms) and same-tab no-op.
        let sw = fsm.step(IslandEvent::TabClickUp(IslandTabId::HardwareMonitor));
        assert_eq!(
            fsm.state(),
            IslandState::Expanded {
                active_tab: IslandTabId::HardwareMonitor
            }
        );
        assert!(sw.contains(&IslandEffect::NotifyOnTabChange(
            IslandTabId::Music,
            IslandTabId::HardwareMonitor
        )));
        assert!(fsm
            .step(IslandEvent::TabClickUp(IslandTabId::HardwareMonitor))
            .is_empty());

        // Collapse via header click and verify A1 handoff order on finish.
        fsm.step(IslandEvent::HeaderClickUp {
            reduce_motion: false,
        });
        assert!(matches!(fsm.state(), IslandState::Collapsing { p, .. } if (p - 1.0).abs() < 1e-5));
        let end = fsm.step(IslandEvent::AnimTick { dt_ms: 170.0 });
        assert_eq!(fsm.state(), IslandState::CollapsedIdle);
        assert!(
            pos(&end, IslandEffect::SetMenuBarOverlayActive(false))
                < pos(&end, IslandEffect::HideOverlay)
        );
        assert!(pos(&end, IslandEffect::RedrawMenuBar) < pos(&end, IslandEffect::HideOverlay));
        assert!(end.contains(&IslandEffect::ArmBufferDropTimer(BUFFER_DROP_IDLE_MS)));

        // Reopen preserves last_active_tab (HardwareMonitor) and ReduceMotion uses 150 ms.
        fsm.step(IslandEvent::BarNotchClickUp {
            now_ms: 2_000,
            from_w: 184.0,
            reduce_motion: true,
        });
        assert!(matches!(
            fsm.state(),
            IslandState::Expanding {
                target_tab: IslandTabId::HardwareMonitor,
                reduce_motion: true,
                ..
            }
        ));
        let rm_mid = fsm.step(IslandEvent::AnimTick { dt_ms: 75.0 });
        assert!(matches!(rm_mid.as_slice(), [IslandEffect::RenderOverlayFrame(p)] if (*p - 0.5).abs() < 1e-5));
        fsm.step(IslandEvent::AnimTick { dt_ms: 75.0 });
        assert_eq!(
            fsm.state(),
            IslandState::Expanded {
                active_tab: IslandTabId::HardwareMonitor
            }
        );
    }

    #[test]
    fn t_prg4_sa2_07_anti_reopen_guard_200ms() {
        // Fresh FSM at timestamp 0 must open immediately.
        let mut fsm = IslandFsm::new(184.0);
        assert!(!fsm.anti_reopen_active(0));
        fsm.step(IslandEvent::BarNotchClickUp {
            now_ms: 0,
            from_w: 184.0,
            reduce_motion: false,
        });
        fsm.step(IslandEvent::AnimTick { dt_ms: 300.0 });
        assert!(matches!(fsm.state(), IslandState::Expanded { .. }));

        // Deactivate at t = 500 ms -> collapses with guard active for dt < 200 ms.
        fsm.step(IslandEvent::OverlayDeactivated {
            now_ms: 500,
            reduce_motion: false,
        });
        for dt in [0u64, 1, 100, 199] {
            assert!(fsm.anti_reopen_active(500 + dt));
            let fx = fsm.step(IslandEvent::BarNotchClickUp {
                now_ms: 500 + dt,
                from_w: 184.0,
                reduce_motion: false,
            });
            assert!(fx.is_empty(), "dt={dt} should be blocked by anti-reopen");
            assert!(matches!(fsm.state(), IslandState::Collapsing { .. }));
        }

        // Finish collapsing and verify dt = 199 still blocks, dt = 200 allows.
        fsm.step(IslandEvent::AnimTick { dt_ms: 200.0 });
        assert_eq!(fsm.state(), IslandState::CollapsedIdle);
        assert!(fsm
            .step(IslandEvent::BarNotchClickUp {
                now_ms: 699,
                from_w: 184.0,
                reduce_motion: false,
            })
            .is_empty());
        assert!(!fsm.anti_reopen_active(700));
        fsm.step(IslandEvent::BarNotchClickUp {
            now_ms: 700,
            from_w: 184.0,
            reduce_motion: false,
        });
        assert!(matches!(fsm.state(), IslandState::Expanding { .. }));

        // Explicit HeaderClickUp / KeyEscape clears by_deactivate -> immediate reopen allowed.
        fsm.step(IslandEvent::AnimTick { dt_ms: 300.0 });
        fsm.step(IslandEvent::HeaderClickUp {
            reduce_motion: false,
        });
        assert!(!fsm.anti_reopen_active(700));
        fsm.step(IslandEvent::BarNotchClickUp {
            now_ms: 700,
            from_w: 184.0,
            reduce_motion: false,
        });
        assert!(matches!(fsm.state(), IslandState::Expanding { .. }));
    }

    #[test]
    fn t_prg4_sa2_08_negative_invariants_drop_01_to_06() {
        let mut fsm = IslandFsm::new(184.0);
        let non_opening = [
            IslandEvent::BarHoverEnter,
            IslandEvent::BarHoverLeave,
            IslandEvent::OverlayMouseLeave,
            IslandEvent::DataReady(ISLAND_MASK_ALL),
            IslandEvent::BarNotchRightClick,
            IslandEvent::BarNotchMiddleClick,
            IslandEvent::BarNotchWheel(120),
            IslandEvent::TabTimerTick,
            IslandEvent::AnimTick { dt_ms: 5_000.0 },
        ];
        for ev in non_opening {
            let _ = fsm.step(ev);
            assert!(
                !fsm.state().is_overlay_visible(),
                "event {ev:?} must never open collapsed notch"
            );
        }

        // DataReady with SUMMARY redraws MenuBar without expanding.
        let fx = fsm.step(IslandEvent::DataReady(ISLAND_MASK_SUMMARY));
        assert_eq!(
            fx,
            vec![
                IslandEffect::NotifyOnDataReady(ISLAND_MASK_SUMMARY),
                IslandEffect::RedrawMenuBar
            ]
        );
        assert_eq!(fsm.state(), IslandState::CollapsedIdle);

        // Open notch and verify OverlayMouseLeave / DataReady / right-click never collapse it.
        fsm.step(IslandEvent::BarNotchClickUp {
            now_ms: 100,
            from_w: 184.0,
            reduce_motion: false,
        });
        fsm.step(IslandEvent::AnimTick { dt_ms: 250.0 });
        for ev in [
            IslandEvent::OverlayMouseLeave,
            IslandEvent::BarHoverLeave,
            IslandEvent::DataReady(ISLAND_MASK_ALL),
            IslandEvent::BarNotchRightClick,
            IslandEvent::BarNotchMiddleClick,
        ] {
            let _ = fsm.step(ev);
            assert!(
                matches!(fsm.state(), IslandState::Expanded { .. }),
                "event {ev:?} must not auto-collapse Expanded notch"
            );
        }
    }

    #[test]
    fn t_prg4_sa2_09_fullscreen_display_and_external_flyout() {
        // Fullscreen from Expanded closes immediately, drops buffers, pauses workers.
        let mut fsm = IslandFsm::new(184.0);
        fsm.step(IslandEvent::OpenTab {
            tab: IslandTabId::Calendar,
            from_w: 184.0,
            reduce_motion: false,
        });
        fsm.step(IslandEvent::AnimTick { dt_ms: 250.0 });
        let fs_on = fsm.step(IslandEvent::FullscreenChanged(true));
        assert_eq!(fsm.state(), IslandState::HiddenFullscreen);
        assert!(fs_on.contains(&IslandEffect::NotifyOnClose));
        assert!(fs_on.contains(&IslandEffect::HideOverlay));
        assert!(fs_on.contains(&IslandEffect::DropBuffers));
        assert!(fs_on.contains(&IslandEffect::SetFullscreenPaused(true)));

        // Clicks are ignored while HiddenFullscreen.
        assert!(fsm
            .step(IslandEvent::BarNotchClickUp {
                now_ms: 9_000,
                from_w: 184.0,
                reduce_motion: false,
            })
            .is_empty());

        // Leaving fullscreen returns to CollapsedIdle (never auto-reopens).
        let fs_off = fsm.step(IslandEvent::FullscreenChanged(false));
        assert_eq!(fsm.state(), IslandState::CollapsedIdle);
        assert!(fs_off.contains(&IslandEffect::SetFullscreenPaused(false)));
        assert!(fs_off.contains(&IslandEffect::RedrawMenuBar));
        assert_eq!(fsm.last_active_tab(), IslandTabId::Calendar);

        // DisplayChanged while Expanding closes cleanly and drops buffers.
        fsm.step(IslandEvent::BarNotchClickUp {
            now_ms: 9_500,
            from_w: 184.0,
            reduce_motion: false,
        });
        let dc = fsm.step(IslandEvent::DisplayChanged);
        assert_eq!(fsm.state(), IslandState::CollapsedIdle);
        assert!(dc.contains(&IslandEffect::DropBuffers));
        assert!(dc.contains(&IslandEffect::HideOverlay));

        // ExternalFlyoutOpening collapses cleanly without anti-reopen flag.
        fsm.step(IslandEvent::BarNotchClickUp {
            now_ms: 10_000,
            from_w: 184.0,
            reduce_motion: false,
        });
        fsm.step(IslandEvent::AnimTick { dt_ms: 250.0 });
        let ext = fsm.step(IslandEvent::ExternalFlyoutOpening {
            reduce_motion: false,
        });
        assert!(matches!(fsm.state(), IslandState::Collapsing { .. }));
        assert!(ext.contains(&IslandEffect::NotifyOnClose));
        assert!(!fsm.anti_reopen_active(10_000));
    }

    #[test]
    fn t_prg4_sa2_10_contract_parity_h01_to_h07() {
        struct MockHost {
            opened: Vec<IslandTabId>,
            switched: Vec<(IslandTabId, IslandTabId)>,
            closed: usize,
            paused: bool,
            last_mask: u32,
        }
        impl IslandTabHost for MockHost {
            fn on_open(&mut self, tab: IslandTabId) {
                self.opened.push(tab);
            }
            fn on_tab_change(&mut self, prev: IslandTabId, next: IslandTabId) {
                self.switched.push((prev, next));
            }
            fn on_close(&mut self) {
                self.closed += 1;
            }
            fn set_fullscreen_paused(&mut self, paused: bool) {
                self.paused = paused;
            }
            fn tick_ms(&self) -> u32 {
                1_000
            }
            fn on_data_ready(&mut self, mask: u32) -> bool {
                self.last_mask = mask;
                (mask & ISLAND_MASK_MUSIC) != 0
            }
            fn collapsed_summary(&self) -> IslandCollapsedSummary {
                IslandCollapsedSummary {
                    media_playing: true,
                    unread_count: 0,
                }
            }
            fn on_click(&mut self, _tab: IslandTabId, _x_dip: f32, _y_dip: f32) -> IslandAction {
                IslandAction::OpenSettings("ms-settings:notifications")
            }
            fn on_wheel(&mut self, _tab: IslandTabId, _delta: i32) -> bool {
                true
            }
        }

        assert_eq!(WM_ISLAND_DATA_OFFSET, 50);
        assert_eq!(WM_ISLAND_ANIM_DONE_OFFSET, 51);
        assert_eq!(
            ISLAND_MASK_MUSIC
                | ISLAND_MASK_NOTIFICATIONS
                | ISLAND_MASK_CALENDAR
                | ISLAND_MASK_HWMON
                | ISLAND_MASK_SUMMARY,
            ISLAND_MASK_ALL
        );
        assert_eq!(ISLAND_MASK_ALL, 0x1F);
        assert_eq!(IslandTabId::ALL.len(), 4);
        for (i, tab) in IslandTabId::ALL.iter().enumerate() {
            assert_eq!(*tab as usize, i);
            assert_eq!(IslandTabId::from_index(i), Some(*tab));
            assert_eq!(tab.mask(), 1u32 << i);
        }
        assert_eq!(IslandTabId::from_index(4), None);

        // IslandAction is Copy + Default with all 5 canonical variants.
        let a = IslandAction::default();
        let b = a;
        assert_eq!(a, b);
        assert_eq!(a, IslandAction::None);
        let variants = [
            IslandAction::None,
            IslandAction::Redraw,
            IslandAction::OpenSettings("ms-settings:dateandtime"),
            IslandAction::LaunchUri("ms-actioncenter:"),
            IslandAction::CloseIsland,
        ];
        assert_eq!(variants.len(), 5);

        let ctx = IslandRenderCtx {
            s: 1.5,
            ox: 44.0,
            oy: 66.0,
            w: 360.0,
            h: 220.0,
            mouse: Some((12.0, 24.0)),
            pressed: false,
            mode: IslandVisualMode::Win10Fallback,
            reduce_motion: false,
        };
        assert!(ctx.mode.is_win10_fallback());
        assert!(!ctx.mode.is_high_contrast());
        assert!(IslandVisualMode::HighContrastDark.is_high_contrast());
        assert!(IslandVisualMode::HighContrastLight.is_high_contrast());

        let mut host = MockHost {
            opened: Vec::new(),
            switched: Vec::new(),
            closed: 0,
            paused: false,
            last_mask: 0,
        };
        host.on_open(IslandTabId::Music);
        host.on_tab_change(IslandTabId::Music, IslandTabId::Notifications);
        assert!(host.on_data_ready(ISLAND_MASK_MUSIC));
        assert!(!host.on_data_ready(ISLAND_MASK_HWMON));
        assert!(host.collapsed_summary().has_indicator());
        assert_eq!(host.tick_ms(), 1_000);
        assert_eq!(
            host.on_click(IslandTabId::Notifications, 20.0, 150.0),
            IslandAction::OpenSettings("ms-settings:notifications")
        );
        assert!(host.on_wheel(IslandTabId::Calendar, 120));
        host.set_fullscreen_paused(true);
        host.on_close();
        assert_eq!(host.closed, 1);
        assert!(host.paused);
    }

    #[test]
    fn t_prg4_sa1_md4_async_state_and_reduce_motion_skeleton_static() {
        assert!(REDUCE_MOTION_SKELETON_STATIC);
        assert_eq!(resolve_async_state(false, true, true, true), IslandAsyncState::TimedOut);
        assert_eq!(resolve_async_state(true, false, true, true), IslandAsyncState::Unavailable);
        assert_eq!(resolve_async_state(true, false, false, true), IslandAsyncState::Loading);
        assert_eq!(resolve_async_state(false, false, false, true), IslandAsyncState::Empty);
        assert_eq!(resolve_async_state(false, false, false, false), IslandAsyncState::Ready);

        // ReduceMotion freezes skeleton shimmer at static 0.0
        for ms in [0u64, 150, 600, 1_199, 5_432] {
            assert_eq!(skeleton_shimmer_phase(ms, true), 0.0);
        }
        let p = skeleton_shimmer_phase(600, false);
        assert!((p - 0.5).abs() < 1e-4);
    }
}
