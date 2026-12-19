//! Power Button non-modal flyout (`Extra::Power`, `M-D8` Panel B, `ADV-03`, `ADR-002`, `ADR-008`).
//!
//! Pure-Rust policy, geometry, in-place `Menu -> Confirm(Action) -> Error(Action)` state machine,
//! and keyboard navigation compile in both the library crate (`macdock_winrust::fly_power`) and
//! the Windows binary (`topbar.exe`). Zero modal `MessageBoxW` / `menubar::confirm` / `menubar::inform`
//! calls exist anywhere in the power flow.

/// Locked `D4` / `M-D8` Panel B outer window width in DIP (`190.0` panel + `2 × 13.0` shadow margin).
pub const POWER_OUTER_W_DIP: f32 = 216.0;
/// Locked `D4` / `M-D8` Panel B outer window height in DIP (`154.0` panel + `2 × 13.0` shadow margin).
pub const POWER_OUTER_H_DIP: f32 = 180.0;
/// Locked inner panel width in DIP.
pub const POWER_PANEL_W_DIP: f32 = 190.0;
/// Locked inner panel height in DIP (`8 + 32 + 32 + 10 + 32 + 32 + 8 == 154`).
pub const POWER_PANEL_H_DIP: f32 = 154.0;
/// Symmetric panel padding in DIP.
pub const POWER_PAD_DIP: f32 = 8.0;
/// Content width in DIP (`190.0 - 2 × 8.0`).
pub const POWER_CONTENT_W_DIP: f32 = 174.0;
/// Content height in DIP (`32 + 32 + 10 + 32 + 32`).
pub const POWER_CONTENT_H_DIP: f32 = 138.0;
/// Action row height in DIP.
pub const POWER_ROW_H_DIP: f32 = 32.0;
/// Action row hover/focus pill radius in DIP.
pub const POWER_ROW_R_DIP: f32 = 8.0;
/// Divider slot height between `Sleep` and `Restart…` in DIP.
pub const POWER_DIV_SLOT_H_DIP: f32 = 10.0;
/// Divider hairline height in DIP.
pub const POWER_DIV_H_DIP: f32 = 1.0;

// Unified with `crate::visual_tokens` (`v3.1.0`, M-D8 Panel B & `ADV-03`)
pub const POWER_INLINE_DEFAULT_FOCUS: &str = crate::visual_tokens::POWER_INLINE_DEFAULT_FOCUS;
pub const POWER_INLINE_BTN_W_DIP: f32 = crate::visual_tokens::POWER_INLINE_BTN_W_DIP;
pub const POWER_INLINE_BTN_H_DIP: f32 = crate::visual_tokens::POWER_INLINE_BTN_H_DIP;
pub const POWER_INLINE_BTN_R_DIP: f32 = crate::visual_tokens::POWER_INLINE_BTN_R_DIP;
pub const POWER_INLINE_BTN_GAP_DIP: f32 = crate::visual_tokens::POWER_INLINE_BTN_GAP_DIP;
pub const POWER_INLINE_BADGE_RECT_DIP: [f32; 4] = [4.0, 8.0, 28.0, 28.0];
pub const POWER_INLINE_CANCEL_RECT_DIP: [f32; 4] = [4.0, 98.0, 79.0, 32.0];
pub const POWER_INLINE_ACTION_RECT_DIP: [f32; 4] = [91.0, 98.0, 79.0, 32.0];
pub const POWER_INLINE_ERROR_BOX_RECT_DIP: [f32; 4] = [4.0, 6.0, 166.0, 80.0];

/// `ADV-03`: idle destructive row text `#FF6961FF` (`>= 5.23:1` WCAG AA on dark panel).
pub const COLOR_POWER_IDLE_DANGER_TEXT: [u8; 4] = crate::visual_tokens::COLOR_DANGER_TEXT_ON_PANEL;
pub const COLOR_POWER_HOVER_DANGER_BG: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_ERROR_BG;
pub const COLOR_POWER_HOVER_DANGER_INK: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_ERROR_TITLE;

pub const COLOR_POWER_INLINE_BADGE_BG: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_ERROR_BG;
pub const COLOR_POWER_INLINE_BADGE_BORDER: [u8; 4] = [0xFF, 0x45, 0x3A, 0xB3];
pub const COLOR_POWER_INLINE_BADGE_INK: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_ERROR_TITLE;
pub const COLOR_POWER_INLINE_TITLE: [u8; 4] = [0xF5, 0xF5, 0xF7, 0xFF];
pub const COLOR_POWER_INLINE_BODY: [u8; 4] = [0xAE, 0xAE, 0xB2, 0xFF];
pub const COLOR_POWER_INLINE_CANCEL_FILL: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_CANCEL_FILL;
pub const COLOR_POWER_INLINE_CANCEL_HOVER: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_CANCEL_HOVER;
pub const COLOR_POWER_INLINE_CANCEL_BORDER: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_CANCEL_BORDER;
pub const COLOR_POWER_INLINE_CANCEL_INK: [u8; 4] = [0xF5, 0xF5, 0xF7, 0xFF];
pub const COLOR_POWER_INLINE_DANGER_FILL: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_DANGER_FILL;
pub const COLOR_POWER_INLINE_DANGER_HOVER: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_DANGER_HOVER;
pub const COLOR_POWER_INLINE_DANGER_INK: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_DANGER_INK;
pub const COLOR_POWER_INLINE_ERROR_BG: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_ERROR_BG;
pub const COLOR_POWER_INLINE_ERROR_BORDER: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_ERROR_BORDER;
pub const COLOR_POWER_INLINE_ERROR_TITLE: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_ERROR_TITLE;
pub const COLOR_POWER_INLINE_ERROR_BODY: [u8; 4] = [0xF5, 0xF5, 0xF7, 0xFF];
pub const COLOR_POWER_INLINE_RETRY_FILL: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_RETRY_FILL;
pub const COLOR_POWER_INLINE_RETRY_HOVER: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_RETRY_HOVER_FILL;
pub const COLOR_POWER_INLINE_RETRY_INK: [u8; 4] = crate::visual_tokens::COLOR_ISLAND_RETRY_INK;
pub const COLOR_POWER_INLINE_FOCUS_RING: [u8; 4] = crate::visual_tokens::COLOR_POWER_INLINE_FOCUS_RING;

/// Exact 4 actions rendered in the Power Button flyout (no quit-app or sign-out entries).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PowerMenuAction {
    LockScreen,
    Sleep,
    Restart,
    ShutDown,
}

/// Security and confirmation contract for a [`PowerMenuAction`] (`SEC-SA3-01`, `SEC-SA3-02`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PowerActionPolicy {
    pub requires_confirm: bool,
    pub default_cancel: bool,
    pub is_destructive: bool,
    pub shutdown_args: Option<&'static [&'static str]>,
}

const RESTART_ARGS: &[&str] = &["/r", "/t", "0"];
const SHUTDOWN_ARGS: &[&str] = &["/s", "/t", "0"];

impl PowerMenuAction {
    pub const ALL: [PowerMenuAction; 4] = [
        Self::LockScreen,
        Self::Sleep,
        Self::Restart,
        Self::ShutDown,
    ];

    pub const fn policy(self) -> PowerActionPolicy {
        match self {
            Self::LockScreen | Self::Sleep => PowerActionPolicy {
                requires_confirm: false,
                default_cancel: false,
                is_destructive: false,
                shutdown_args: None,
            },
            Self::Restart => PowerActionPolicy {
                requires_confirm: true,
                default_cancel: true,
                is_destructive: true,
                shutdown_args: Some(RESTART_ARGS),
            },
            Self::ShutDown => PowerActionPolicy {
                requires_confirm: true,
                default_cancel: true,
                is_destructive: true,
                shutdown_args: Some(SHUTDOWN_ARGS),
            },
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::LockScreen => "Lock Screen",
            Self::Sleep => "Sleep",
            Self::Restart => "Restart…",
            Self::ShutDown => "Shut Down…",
        }
    }

    pub const fn confirm_cta_key(self) -> &'static str {
        match self {
            Self::Restart => "Restart",
            Self::ShutDown => "Shut Down",
            Self::LockScreen => "Lock Screen",
            Self::Sleep => "Sleep",
        }
    }

    pub const fn glyph(self) -> char {
        match self {
            Self::LockScreen => '\u{E72E}',
            Self::Sleep => '\u{E708}',
            Self::Restart => '\u{E777}',
            Self::ShutDown => '\u{E7E8}',
        }
    }

    pub const fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::LockScreen => Some("Win+L"),
            Self::Sleep | Self::Restart | Self::ShutDown => None,
        }
    }

    pub const fn confirm_key(self) -> Option<&'static str> {
        match self {
            Self::Restart => Some("Restart now?"),
            Self::ShutDown => Some("Shut down now?"),
            Self::LockScreen | Self::Sleep => None,
        }
    }

    /// Local content-space `y` offset (DIP) for row index `0..=3`, skipping the `10.0` DIP divider slot.
    pub const fn row_y(index: usize) -> f32 {
        match index {
            0 => 0.0,
            1 => POWER_ROW_H_DIP,
            2 => 2.0 * POWER_ROW_H_DIP + POWER_DIV_SLOT_H_DIP,
            _ => 3.0 * POWER_ROW_H_DIP + POWER_DIV_SLOT_H_DIP,
        }
    }
}

/// In-place non-modal view inside the locked `216 × 180` DIP Power flyout (`M-D8` Panel B).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PowerFlyView {
    #[default]
    Menu,
    Confirm(PowerMenuAction),
    Error(PowerMenuAction),
}

/// Focus target inside `Confirm` (`Cancel` / `Restart|Shut Down`) or `Error` (`Back` / `Retry`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum InlineButton {
    #[default]
    Cancel,
    ConfirmAction,
}

impl InlineButton {
    pub const fn token_name(self) -> &'static str {
        match self {
            Self::Cancel => "cancel",
            Self::ConfirmAction => "confirm",
        }
    }

    pub const fn toggle(self) -> Self {
        match self {
            Self::Cancel => Self::ConfirmAction,
            Self::ConfirmAction => Self::Cancel,
        }
    }
}

/// Pure-Rust outcome emitted by [`PowerFlyController`] on click, keyboard, or worker completion.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PowerTransition {
    Stay,
    Close,
    DispatchImmediate(PowerMenuAction),
    SpawnShutdown(PowerMenuAction),
}

/// Pure-Rust keyboard focus state for the 4-row Power flyout (`dsg4_sa4-a11y-dpi-copy-matrix.md` §5.2).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct PowerFocus {
    index: Option<usize>,
}

impl PowerFocus {
    const COUNT: usize = PowerMenuAction::ALL.len();
    pub const VK_TAB: u32 = 0x09;
    pub const VK_RETURN: u32 = 0x0D;
    pub const VK_SPACE: u32 = 0x20;
    pub const VK_END: u32 = 0x23;
    pub const VK_HOME: u32 = 0x24;
    pub const VK_LEFT: u32 = 0x25;
    pub const VK_UP: u32 = 0x26;
    pub const VK_RIGHT: u32 = 0x27;
    pub const VK_DOWN: u32 = 0x28;

    pub const fn new() -> Self {
        Self { index: None }
    }

    pub const fn index(self) -> Option<usize> {
        self.index
    }

    pub const fn action(self) -> Option<PowerMenuAction> {
        match self.index {
            Some(i) if i < Self::COUNT => Some(PowerMenuAction::ALL[i]),
            _ => None,
        }
    }

    pub fn clear(&mut self) {
        self.index = None;
    }

    pub fn move_next(&mut self) {
        self.index = Some(match self.index {
            Some(i) => (i + 1) % Self::COUNT,
            None => 0,
        });
    }

    pub fn move_prev(&mut self) {
        self.index = Some(match self.index {
            Some(i) => (i + Self::COUNT - 1) % Self::COUNT,
            None => Self::COUNT - 1,
        });
    }

    pub fn move_first(&mut self) {
        self.index = Some(0);
    }

    pub fn move_last(&mut self) {
        self.index = Some(Self::COUNT - 1);
    }

    /// Processes a virtual-key press and returns `Some(action)` when `Enter`/`Space` activates the focused row.
    pub fn handle_vk(&mut self, vk: u32, shift: bool) -> Option<PowerMenuAction> {
        match vk {
            Self::VK_DOWN => {
                self.move_next();
                None
            }
            Self::VK_UP => {
                self.move_prev();
                None
            }
            Self::VK_TAB if shift => {
                self.move_prev();
                None
            }
            Self::VK_TAB => {
                self.move_next();
                None
            }
            Self::VK_HOME => {
                self.move_first();
                None
            }
            Self::VK_END => {
                self.move_last();
                None
            }
            Self::VK_RETURN | Self::VK_SPACE => self.action(),
            _ => None,
        }
    }
}

/// Complete pure-Rust state machine for non-modal in-place `PowerFly` (`M-D8` Panel B).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct PowerFlyController {
    view: PowerFlyView,
    menu_focus: PowerFocus,
    inline_focus: InlineButton,
    pending_exec: bool,
}

impl PowerFlyController {
    pub const fn new() -> Self {
        Self {
            view: PowerFlyView::Menu,
            menu_focus: PowerFocus::new(),
            inline_focus: InlineButton::Cancel,
            pending_exec: false,
        }
    }

    pub const fn view(self) -> PowerFlyView {
        self.view
    }

    pub const fn menu_focus(self) -> PowerFocus {
        self.menu_focus
    }

    pub const fn inline_focus(self) -> InlineButton {
        self.inline_focus
    }

    pub const fn pending_exec(self) -> bool {
        self.pending_exec
    }

    pub fn clear_menu_focus(&mut self) {
        self.menu_focus.clear();
    }

    pub fn select_menu_action(&mut self, action: PowerMenuAction) -> PowerTransition {
        if action.policy().requires_confirm {
            self.view = PowerFlyView::Confirm(action);
            self.inline_focus = InlineButton::Cancel;
            self.pending_exec = false;
            PowerTransition::Stay
        } else {
            PowerTransition::DispatchImmediate(action)
        }
    }

    pub fn activate_inline(&mut self, btn: InlineButton) -> PowerTransition {
        if self.pending_exec {
            return PowerTransition::Stay;
        }
        match (self.view, btn) {
            (PowerFlyView::Confirm(_), InlineButton::Cancel)
            | (PowerFlyView::Error(_), InlineButton::Cancel) => {
                self.view = PowerFlyView::Menu;
                self.inline_focus = InlineButton::Cancel;
                PowerTransition::Stay
            }
            (PowerFlyView::Confirm(action), InlineButton::ConfirmAction)
            | (PowerFlyView::Error(action), InlineButton::ConfirmAction) => {
                self.pending_exec = true;
                PowerTransition::SpawnShutdown(action)
            }
            (PowerFlyView::Menu, _) => PowerTransition::Stay,
        }
    }

    pub fn on_shutdown_result(&mut self, action: PowerMenuAction, ok: bool) -> PowerTransition {
        self.pending_exec = false;
        if ok {
            PowerTransition::Close
        } else {
            self.view = PowerFlyView::Error(action);
            self.inline_focus = InlineButton::Cancel;
            PowerTransition::Stay
        }
    }

    pub fn handle_escape(&mut self) -> PowerTransition {
        match self.view {
            PowerFlyView::Menu => PowerTransition::Close,
            PowerFlyView::Confirm(_) | PowerFlyView::Error(_) => {
                self.view = PowerFlyView::Menu;
                self.inline_focus = InlineButton::Cancel;
                self.pending_exec = false;
                PowerTransition::Stay
            }
        }
    }

    pub fn handle_vk(&mut self, vk: u32, shift: bool) -> PowerTransition {
        match self.view {
            PowerFlyView::Menu => match self.menu_focus.handle_vk(vk, shift) {
                Some(action) => self.select_menu_action(action),
                None => PowerTransition::Stay,
            },
            PowerFlyView::Confirm(_) | PowerFlyView::Error(_) => match vk {
                PowerFocus::VK_TAB | PowerFocus::VK_LEFT | PowerFocus::VK_RIGHT => {
                    self.inline_focus = self.inline_focus.toggle();
                    PowerTransition::Stay
                }
                PowerFocus::VK_HOME => {
                    self.inline_focus = InlineButton::Cancel;
                    PowerTransition::Stay
                }
                PowerFocus::VK_END => {
                    self.inline_focus = InlineButton::ConfirmAction;
                    PowerTransition::Stay
                }
                PowerFocus::VK_RETURN | PowerFocus::VK_SPACE => {
                    self.activate_inline(self.inline_focus)
                }
                _ => PowerTransition::Stay,
            },
        }
    }
}

/// Emits `PowerFly` and non-modal `execute_power_action` inside the binary crate's `mod fly_power`.
#[allow(unused_macros)]
macro_rules! define_ui {
    () => {
        #[cfg(windows)]
        const ID_POWER_ROW_BASE: u32 = 1;
        #[cfg(windows)]
        const ID_POWER_INLINE_CANCEL: u32 = 20;
        #[cfg(windows)]
        const ID_POWER_INLINE_ACTION: u32 = 21;

        #[cfg(windows)]
        pub struct PowerFly {
            ctrl: crate::fly_power::PowerFlyController,
            hwnd: isize,
            exec_result: std::sync::Arc<std::sync::Mutex<Option<(crate::fly_power::PowerMenuAction, bool)>>>,
        }

        #[cfg(windows)]
        impl Default for PowerFly {
            fn default() -> Self {
                Self::new()
            }
        }

        #[cfg(windows)]
        impl PowerFly {
            pub fn new() -> Self {
                Self {
                    ctrl: crate::fly_power::PowerFlyController::new(),
                    hwnd: 0,
                    exec_result: std::sync::Arc::new(std::sync::Mutex::new(None)),
                }
            }

            fn spawn_shutdown(&mut self, action: crate::fly_power::PowerMenuAction) {
                let slot = std::sync::Arc::clone(&self.exec_result);
                let hwnd = self.hwnd;
                crate::winrust_adapter::spawn_guarded(
                    "power-shutdown",
                    std::panic::AssertUnwindSafe(move || {
                        let ok = match action.policy().shutdown_args {
                            Some(args) => {
                                let launched = crate::winrust_adapter::run_hidden_system_helper(
                                    "shutdown.exe",
                                    args,
                                );
                                if !launched {
                                    crate::winrust_adapter::log_diagnostic(&format!(
                                        "SEC-SA3-01: failed to launch System32 shutdown.exe action={action:?}"
                                    ));
                                    crate::winrust_adapter::log_unified_error(
                                        "topbar-power",
                                        &format!("failed to launch System32 shutdown.exe action={action:?}"),
                                    );
                                }
                                launched
                            }
                            None => false,
                        };
                        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some((action, ok));
                        if hwnd != 0 {
                            unsafe {
                                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                                    windows::Win32::Foundation::HWND(hwnd as *mut _),
                                    crate::flyout::WM_FLY_DATA,
                                    windows::Win32::Foundation::WPARAM(0),
                                    windows::Win32::Foundation::LPARAM(0),
                                );
                            }
                        }
                    }),
                );
            }

            fn apply_transition(
                &mut self,
                tr: crate::fly_power::PowerTransition,
            ) -> crate::flyout::Cmd {
                match tr {
                    crate::fly_power::PowerTransition::Stay => crate::flyout::Cmd::None,
                    crate::fly_power::PowerTransition::Close => crate::flyout::Cmd::Close,
                    crate::fly_power::PowerTransition::DispatchImmediate(action) => {
                        crate::flyout::Cmd::Power(action)
                    }
                    crate::fly_power::PowerTransition::SpawnShutdown(action) => {
                        self.spawn_shutdown(action);
                        crate::flyout::Cmd::None
                    }
                }
            }

            fn draw_menu(&mut self, ui: &mut crate::flyout::Ui) {
                use crate::fly_power::{
                    PowerMenuAction, COLOR_POWER_HOVER_DANGER_BG, COLOR_POWER_HOVER_DANGER_INK,
                    COLOR_POWER_IDLE_DANGER_TEXT, COLOR_POWER_INLINE_FOCUS_RING, POWER_DIV_H_DIP,
                    POWER_DIV_SLOT_H_DIP, POWER_ROW_H_DIP, POWER_ROW_R_DIP,
                };
                use crate::flyout::{rgba4, white};
                use crate::visual_tokens::{COLOR_INK_LIGHT_PRIMARY, COLOR_POWER_DIVIDER};

                let w = ui.w;
                let row_h = POWER_ROW_H_DIP;
                let row_r = POWER_ROW_R_DIP;

                for (i, action) in PowerMenuAction::ALL.iter().copied().enumerate() {
                    let y = PowerMenuAction::row_y(i);
                    let cy = y + row_h / 2.0;
                    let hovered = ui.hit(ID_POWER_ROW_BASE + i as u32, 0.0, y, w, row_h);
                    let focused = self.ctrl.menu_focus().index() == Some(i);
                    let active = hovered || focused;
                    let destructive = action.policy().is_destructive;

                    if active {
                        let bg = if destructive {
                            rgba4(COLOR_POWER_HOVER_DANGER_BG)
                        } else {
                            white(0x1C)
                        };
                        ui.fill(0.0, y, w, row_h, row_r, bg);
                    }
                    if focused {
                        ui.outline(
                            -2.5,
                            y - 2.5,
                            w + 5.0,
                            row_h + 5.0,
                            row_r + 1.5,
                            2.0,
                            rgba4(COLOR_POWER_INLINE_FOCUS_RING),
                        );
                    }

                    // ADV-03: idle destructive text uses `#FF6961FF` (`>= 5.23:1` AA on dark panel)
                    let fg = match (destructive, active) {
                        (true, true) => rgba4(COLOR_POWER_HOVER_DANGER_INK),
                        (true, false) => rgba4(COLOR_POWER_IDLE_DANGER_TEXT),
                        (false, true) => white(0xFF),
                        (false, false) => rgba4(COLOR_INK_LIGHT_PRIMARY),
                    };
                    let weight = if destructive && active { 600 } else { 500 };
                    ui.glyph(18.0, cy, action.glyph(), 13.0, fg);

                    let right_reserve = if let Some(sc) = action.shortcut() {
                        let sw = ui.text_w(sc, 10.2, 400);
                        ui.text_mid(w - 10.0 - sw, cy, sc, 10.2, 400, white(0x9E), sw + 2.0);
                        sw + 18.0
                    } else {
                        10.0
                    };
                    let label = crate::i18n::t(action.label_key());
                    ui.text_mid(36.0, cy, label, 12.0, weight, fg, (w - 36.0 - right_reserve).max(40.0));

                    if i == 1 {
                        let div_y = y + row_h + (POWER_DIV_SLOT_H_DIP - POWER_DIV_H_DIP) / 2.0;
                        ui.fill(6.0, div_y.floor(), w - 12.0, POWER_DIV_H_DIP, 0.0, rgba4(COLOR_POWER_DIVIDER));
                    }
                }
            }

            fn draw_confirm(&mut self, ui: &mut crate::flyout::Ui, action: crate::fly_power::PowerMenuAction) {
                use crate::fly_power::{
                    InlineButton, COLOR_POWER_INLINE_BADGE_BG, COLOR_POWER_INLINE_BADGE_BORDER,
                    COLOR_POWER_INLINE_BADGE_INK, COLOR_POWER_INLINE_BODY,
                    COLOR_POWER_INLINE_CANCEL_BORDER, COLOR_POWER_INLINE_CANCEL_FILL,
                    COLOR_POWER_INLINE_CANCEL_HOVER, COLOR_POWER_INLINE_CANCEL_INK,
                    COLOR_POWER_INLINE_DANGER_FILL, COLOR_POWER_INLINE_DANGER_HOVER,
                    COLOR_POWER_INLINE_DANGER_INK, COLOR_POWER_INLINE_FOCUS_RING,
                    COLOR_POWER_INLINE_TITLE, POWER_INLINE_ACTION_RECT_DIP,
                    POWER_INLINE_BADGE_RECT_DIP, POWER_INLINE_BTN_R_DIP,
                    POWER_INLINE_CANCEL_RECT_DIP,
                };
                use crate::flyout::rgba4;
                use crate::visual_tokens::COLOR_POWER_DIVIDER;

                let [bx, by, bw, bh] = POWER_INLINE_BADGE_RECT_DIP;
                ui.fill(bx, by, bw, bh, 8.0, rgba4(COLOR_POWER_INLINE_BADGE_BG));
                ui.outline(bx, by, bw, bh, 8.0, 1.0, rgba4(COLOR_POWER_INLINE_BADGE_BORDER));
                ui.glyph(bx + bw * 0.5, by + bh * 0.5, action.glyph(), 13.0, rgba4(COLOR_POWER_INLINE_BADGE_INK));

                let title = crate::i18n::t(action.confirm_key().unwrap_or("Confirm?"));
                ui.text_mid(40.0, 22.0, title, 13.0, 600, rgba4(COLOR_POWER_INLINE_TITLE), 130.0);

                let body = crate::i18n::t("Unsaved work in open apps may be lost.");
                ui.text_wrap(4.0, 44.0, body, 11.0, 400, rgba4(COLOR_POWER_INLINE_BODY), 166.0);

                ui.fill(4.0, 88.0, 166.0, 1.0, 0.0, rgba4(COLOR_POWER_DIVIDER));

                // Cancel button (default focus)
                let [cx, cy, cw, ch] = POWER_INLINE_CANCEL_RECT_DIP;
                let chov = ui.hit(ID_POWER_INLINE_CANCEL, cx, cy, cw, ch);
                ui.fill(
                    cx,
                    cy,
                    cw,
                    ch,
                    POWER_INLINE_BTN_R_DIP,
                    rgba4(if chov {
                        COLOR_POWER_INLINE_CANCEL_HOVER
                    } else {
                        COLOR_POWER_INLINE_CANCEL_FILL
                    }),
                );
                ui.outline(cx, cy, cw, ch, POWER_INLINE_BTN_R_DIP, 1.0, rgba4(COLOR_POWER_INLINE_CANCEL_BORDER));
                if self.ctrl.inline_focus() == InlineButton::Cancel {
                    ui.outline(
                        cx - 2.0,
                        cy - 2.0,
                        cw + 4.0,
                        ch + 4.0,
                        POWER_INLINE_BTN_R_DIP + 2.0,
                        2.0,
                        rgba4(COLOR_POWER_INLINE_FOCUS_RING),
                    );
                }
                let clbl = crate::i18n::t("Cancel");
                let clw = ui.text_w(clbl, 11.5, 600).min(cw - 8.0);
                ui.text_mid(cx + (cw - clw) * 0.5, cy + ch * 0.5, clbl, 11.5, 600, rgba4(COLOR_POWER_INLINE_CANCEL_INK), cw - 8.0);

                // Danger CTA (`#D92B22` / `#B81F18`, `#FFFFFF` ink)
                let [ax, ay, aw, ah] = POWER_INLINE_ACTION_RECT_DIP;
                let ahov = ui.hit(ID_POWER_INLINE_ACTION, ax, ay, aw, ah);
                ui.fill(
                    ax,
                    ay,
                    aw,
                    ah,
                    POWER_INLINE_BTN_R_DIP,
                    rgba4(if ahov {
                        COLOR_POWER_INLINE_DANGER_HOVER
                    } else {
                        COLOR_POWER_INLINE_DANGER_FILL
                    }),
                );
                if self.ctrl.inline_focus() == InlineButton::ConfirmAction {
                    ui.outline(
                        ax - 2.0,
                        ay - 2.0,
                        aw + 4.0,
                        ah + 4.0,
                        POWER_INLINE_BTN_R_DIP + 2.0,
                        2.0,
                        rgba4(COLOR_POWER_INLINE_FOCUS_RING),
                    );
                }
                let albl = crate::i18n::t(action.confirm_cta_key());
                let alw = ui.text_w(albl, 11.5, 700).min(aw - 8.0);
                ui.text_mid(ax + (aw - alw) * 0.5, ay + ah * 0.5, albl, 11.5, 700, rgba4(COLOR_POWER_INLINE_DANGER_INK), aw - 8.0);
            }

            fn draw_error(&mut self, ui: &mut crate::flyout::Ui, action: crate::fly_power::PowerMenuAction) {
                use crate::fly_power::{
                    InlineButton, COLOR_POWER_INLINE_CANCEL_BORDER, COLOR_POWER_INLINE_CANCEL_FILL,
                    COLOR_POWER_INLINE_CANCEL_HOVER, COLOR_POWER_INLINE_CANCEL_INK,
                    COLOR_POWER_INLINE_ERROR_BG, COLOR_POWER_INLINE_ERROR_BODY,
                    COLOR_POWER_INLINE_ERROR_BORDER, COLOR_POWER_INLINE_ERROR_TITLE,
                    COLOR_POWER_INLINE_FOCUS_RING, COLOR_POWER_INLINE_RETRY_FILL,
                    COLOR_POWER_INLINE_RETRY_HOVER, COLOR_POWER_INLINE_RETRY_INK,
                    POWER_INLINE_ACTION_RECT_DIP, POWER_INLINE_BTN_R_DIP,
                    POWER_INLINE_CANCEL_RECT_DIP, POWER_INLINE_ERROR_BOX_RECT_DIP,
                };
                use crate::flyout::rgba4;

                let [ex, ey, ew, eh] = POWER_INLINE_ERROR_BOX_RECT_DIP;
                ui.fill(ex, ey, ew, eh, 10.0, rgba4(COLOR_POWER_INLINE_ERROR_BG));
                ui.outline(ex, ey, ew, eh, 10.0, 1.0, rgba4(COLOR_POWER_INLINE_ERROR_BORDER));
                let verb = crate::i18n::t(action.confirm_cta_key());
                let title = format!("{verb} failed");
                ui.text(ex + 10.0, ey + 10.0, &title, 12.0, 700, rgba4(COLOR_POWER_INLINE_ERROR_TITLE), ew - 20.0);
                ui.text_wrap(
                    ex + 10.0,
                    ey + 30.0,
                    crate::i18n::t("shutdown.exe could not start. Retry or check permissions."),
                    10.5,
                    400,
                    rgba4(COLOR_POWER_INLINE_ERROR_BODY),
                    ew - 20.0,
                );

                let [cx, cy, cw, ch] = POWER_INLINE_CANCEL_RECT_DIP;
                let chov = ui.hit(ID_POWER_INLINE_CANCEL, cx, cy, cw, ch);
                ui.fill(
                    cx,
                    cy,
                    cw,
                    ch,
                    POWER_INLINE_BTN_R_DIP,
                    rgba4(if chov {
                        COLOR_POWER_INLINE_CANCEL_HOVER
                    } else {
                        COLOR_POWER_INLINE_CANCEL_FILL
                    }),
                );
                ui.outline(cx, cy, cw, ch, POWER_INLINE_BTN_R_DIP, 1.0, rgba4(COLOR_POWER_INLINE_CANCEL_BORDER));
                if self.ctrl.inline_focus() == InlineButton::Cancel {
                    ui.outline(
                        cx - 2.0,
                        cy - 2.0,
                        cw + 4.0,
                        ch + 4.0,
                        POWER_INLINE_BTN_R_DIP + 2.0,
                        2.0,
                        rgba4(COLOR_POWER_INLINE_FOCUS_RING),
                    );
                }
                let blbl = crate::i18n::t("Back");
                let blw = ui.text_w(blbl, 11.5, 600).min(cw - 8.0);
                ui.text_mid(cx + (cw - blw) * 0.5, cy + ch * 0.5, blbl, 11.5, 600, rgba4(COLOR_POWER_INLINE_CANCEL_INK), cw - 8.0);

                let [ax, ay, aw, ah] = POWER_INLINE_ACTION_RECT_DIP;
                let ahov = ui.hit(ID_POWER_INLINE_ACTION, ax, ay, aw, ah);
                ui.fill(
                    ax,
                    ay,
                    aw,
                    ah,
                    POWER_INLINE_BTN_R_DIP,
                    rgba4(if ahov {
                        COLOR_POWER_INLINE_RETRY_HOVER
                    } else {
                        COLOR_POWER_INLINE_RETRY_FILL
                    }),
                );
                if self.ctrl.inline_focus() == InlineButton::ConfirmAction {
                    ui.outline(
                        ax - 2.0,
                        ay - 2.0,
                        aw + 4.0,
                        ah + 4.0,
                        POWER_INLINE_BTN_R_DIP + 2.0,
                        2.0,
                        rgba4(COLOR_POWER_INLINE_FOCUS_RING),
                    );
                }
                let rlbl = crate::i18n::t("Retry");
                let rlw = ui.text_w(rlbl, 11.5, 700).min(aw - 8.0);
                ui.text_mid(ax + (aw - rlw) * 0.5, ay + ah * 0.5, rlbl, 11.5, 700, rgba4(COLOR_POWER_INLINE_RETRY_INK), aw - 8.0);
            }
        }

        #[cfg(windows)]
        impl crate::flyout::Content for PowerFly {
            fn width(&self) -> f32 {
                crate::visual_tokens::FLYOUT_POWER_WIDTH_DIP
            }

            fn padding(&self) -> (f32, f32) {
                let p = crate::visual_tokens::FLYOUT_POWER_PAD_DIP;
                (p, p)
            }

            fn opened(&mut self, hwnd: isize) {
                self.hwnd = hwnd;
            }

            fn redraw_on_move(&self) -> bool {
                false
            }

            fn hover(&mut self, id: Option<u32>) {
                if id.is_some() && matches!(self.ctrl.view(), crate::fly_power::PowerFlyView::Menu) {
                    self.ctrl.clear_menu_focus();
                }
            }

            fn data(&mut self) {
                let outcome = self.exec_result.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some((action, ok)) = outcome {
                    let tr = self.ctrl.on_shutdown_result(action, ok);
                    if tr == crate::fly_power::PowerTransition::Close && self.hwnd != 0 {
                        unsafe {
                            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                                windows::Win32::Foundation::HWND(self.hwnd as *mut _),
                                windows::Win32::UI::WindowsAndMessaging::WM_ACTIVATE,
                                windows::Win32::Foundation::WPARAM(0),
                                windows::Win32::Foundation::LPARAM(0),
                            );
                        }
                    }
                }
            }

            fn click(&mut self, id: u32, _fx: f32) -> crate::flyout::Cmd {
                match self.ctrl.view() {
                    crate::fly_power::PowerFlyView::Menu => {
                        let Some(idx) = id.checked_sub(ID_POWER_ROW_BASE) else {
                            return crate::flyout::Cmd::None;
                        };
                        match crate::fly_power::PowerMenuAction::ALL.get(idx as usize).copied() {
                            Some(action) => {
                                let tr = self.ctrl.select_menu_action(action);
                                self.apply_transition(tr)
                            }
                            None => crate::flyout::Cmd::None,
                        }
                    }
                    crate::fly_power::PowerFlyView::Confirm(_)
                    | crate::fly_power::PowerFlyView::Error(_) => match id {
                        ID_POWER_INLINE_CANCEL => {
                            let tr = self.ctrl.activate_inline(crate::fly_power::InlineButton::Cancel);
                            self.apply_transition(tr)
                        }
                        ID_POWER_INLINE_ACTION => {
                            let tr = self.ctrl.activate_inline(crate::fly_power::InlineButton::ConfirmAction);
                            self.apply_transition(tr)
                        }
                        _ => crate::flyout::Cmd::None,
                    },
                }
            }

            fn key(&mut self, vk: u32) -> crate::flyout::Cmd {
                let shift = unsafe {
                    (windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) as u16 & 0x8000) != 0
                };
                let tr = self.ctrl.handle_vk(vk, shift);
                self.apply_transition(tr)
            }

            fn escape(&mut self) -> crate::flyout::Cmd {
                let tr = self.ctrl.handle_escape();
                self.apply_transition(tr)
            }

            fn draw(&mut self, ui: &mut crate::flyout::Ui) -> f32 {
                match self.ctrl.view() {
                    crate::fly_power::PowerFlyView::Menu => self.draw_menu(ui),
                    crate::fly_power::PowerFlyView::Confirm(action) => self.draw_confirm(ui, action),
                    crate::fly_power::PowerFlyView::Error(action) => self.draw_error(ui, action),
                }
                crate::fly_power::POWER_CONTENT_H_DIP
            }
        }

        /// Executes a non-modal [`PowerMenuAction`] off the UI thread (`SEC-SA3-01`, `SEC-SA3-02`, `M-D8`).
        /// Zero modal `MessageBoxW` / `menubar::confirm` / `menubar::inform` calls.
        #[cfg(windows)]
        pub fn execute_power_action(
            _owner: windows::Win32::Foundation::HWND,
            action: crate::fly_power::PowerMenuAction,
        ) {
            match action {
                crate::fly_power::PowerMenuAction::LockScreen => {
                    let _ = crate::winrust_adapter::lock_workstation_logged();
                }
                crate::fly_power::PowerMenuAction::Sleep => {
                    crate::winrust_adapter::spawn_guarded("power-sleep", || {
                        let _ = crate::winrust_adapter::suspend_system();
                    });
                }
                crate::fly_power::PowerMenuAction::Restart | crate::fly_power::PowerMenuAction::ShutDown => {
                    if let Some(args) = action.policy().shutdown_args {
                        crate::winrust_adapter::spawn_guarded("power-shutdown", move || {
                            if !crate::winrust_adapter::run_hidden_system_helper("shutdown.exe", args) {
                                crate::winrust_adapter::log_diagnostic(&format!(
                                    "SEC-SA3-01: failed to launch System32 shutdown.exe action={action:?}"
                                ));
                            }
                        });
                    }
                }
            }
        }
    };
}

#[allow(unused_imports)]
pub(crate) use define_ui;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_prg4_sa3_07_power_menu_action_policy_and_labels() {
        assert_eq!(PowerMenuAction::ALL.len(), 4);
        for action in PowerMenuAction::ALL {
            let lbl = action.label_key();
            assert!(!lbl.contains("Quit") && !lbl.contains("Sign Out"), "unexpected menu item {lbl}");
        }
        let lock = PowerMenuAction::LockScreen.policy();
        assert!(!lock.requires_confirm && !lock.default_cancel && !lock.is_destructive && lock.shutdown_args.is_none());

        let sleep = PowerMenuAction::Sleep.policy();
        assert!(!sleep.requires_confirm && !sleep.default_cancel && !sleep.is_destructive && sleep.shutdown_args.is_none());

        let restart = PowerMenuAction::Restart.policy();
        assert!(restart.requires_confirm && restart.default_cancel && restart.is_destructive);
        assert_eq!(restart.shutdown_args, Some(&["/r", "/t", "0"][..]));

        let shutdown = PowerMenuAction::ShutDown.policy();
        assert!(shutdown.requires_confirm && shutdown.default_cancel && shutdown.is_destructive);
        assert_eq!(shutdown.shutdown_args, Some(&["/s", "/t", "0"][..]));
    }

    #[test]
    fn t_prg4_sa3_08_power_geometry_d4_and_keyboard_focus() {
        assert_eq!(POWER_OUTER_W_DIP, 216.0);
        assert_eq!(POWER_OUTER_H_DIP, 180.0);
        assert_eq!(POWER_PANEL_W_DIP, 190.0);
        assert_eq!(POWER_PANEL_H_DIP, 154.0);
        assert_eq!(POWER_PANEL_W_DIP + 2.0 * 13.0, POWER_OUTER_W_DIP);
        assert_eq!(POWER_PANEL_H_DIP + 2.0 * 13.0, POWER_OUTER_H_DIP);
        assert_eq!(POWER_PAD_DIP + POWER_CONTENT_H_DIP + POWER_PAD_DIP, POWER_PANEL_H_DIP);
        assert_eq!(
            POWER_PAD_DIP + 4.0 * POWER_ROW_H_DIP + POWER_DIV_SLOT_H_DIP + POWER_PAD_DIP,
            154.0
        );
        assert_eq!(PowerMenuAction::row_y(0), 0.0);
        assert_eq!(PowerMenuAction::row_y(1), 32.0);
        assert_eq!(PowerMenuAction::row_y(2), 74.0);
        assert_eq!(PowerMenuAction::row_y(3), 106.0);

        let mut focus = PowerFocus::new();
        assert_eq!(focus.index(), None);
        assert_eq!(focus.handle_vk(PowerFocus::VK_RETURN, false), None);

        focus.handle_vk(PowerFocus::VK_DOWN, false);
        assert_eq!(focus.index(), Some(0));
        focus.handle_vk(PowerFocus::VK_UP, false);
        assert_eq!(focus.index(), Some(3));
        focus.handle_vk(PowerFocus::VK_TAB, false);
        assert_eq!(focus.index(), Some(0));
        focus.handle_vk(PowerFocus::VK_TAB, true);
        assert_eq!(focus.index(), Some(3));
        assert_eq!(focus.handle_vk(PowerFocus::VK_SPACE, false), Some(PowerMenuAction::ShutDown));
        focus.handle_vk(PowerFocus::VK_HOME, false);
        assert_eq!(focus.handle_vk(PowerFocus::VK_RETURN, false), Some(PowerMenuAction::LockScreen));
        focus.handle_vk(PowerFocus::VK_END, false);
        assert_eq!(focus.index(), Some(3));
    }

    #[test]
    fn t_prg4_sa1_md8_panel_b_inline_confirm_error_and_adv03() {
        // Locked M-D8 Panel B geometry & ADV-03 idle danger ink
        assert_eq!(POWER_INLINE_DEFAULT_FOCUS, "cancel");
        assert_eq!(COLOR_POWER_IDLE_DANGER_TEXT, [0xFF, 0x69, 0x61, 0xFF]);
        assert_eq!(COLOR_POWER_INLINE_DANGER_FILL, [0xD9, 0x2B, 0x22, 0xFF]);
        assert_eq!(COLOR_POWER_INLINE_DANGER_HOVER, [0xB8, 0x1F, 0x18, 0xFF]);
        assert_eq!(COLOR_POWER_INLINE_DANGER_INK, [0xFF, 0xFF, 0xFF, 0xFF]);
        for rect in [
            POWER_INLINE_BADGE_RECT_DIP,
            POWER_INLINE_CANCEL_RECT_DIP,
            POWER_INLINE_ACTION_RECT_DIP,
            POWER_INLINE_ERROR_BOX_RECT_DIP,
        ] {
            assert!(rect[0] >= 0.0 && rect[1] >= 0.0);
            assert!(rect[0] + rect[2] <= POWER_CONTENT_W_DIP);
            assert!(rect[1] + rect[3] <= POWER_CONTENT_H_DIP);
        }
        assert_eq!(
            POWER_INLINE_ACTION_RECT_DIP[0] - (POWER_INLINE_CANCEL_RECT_DIP[0] + POWER_INLINE_CANCEL_RECT_DIP[2]),
            POWER_INLINE_BTN_GAP_DIP
        );

        let mut c = PowerFlyController::new();
        assert_eq!(c.view(), PowerFlyView::Menu);

        // LockScreen / Sleep dispatch immediately without confirm
        assert_eq!(
            c.select_menu_action(PowerMenuAction::LockScreen),
            PowerTransition::DispatchImmediate(PowerMenuAction::LockScreen)
        );
        assert_eq!(
            c.select_menu_action(PowerMenuAction::Sleep),
            PowerTransition::DispatchImmediate(PowerMenuAction::Sleep)
        );

        // ShutDown swaps in-place to Confirm with default focus STRICTLY on Cancel
        assert_eq!(
            c.select_menu_action(PowerMenuAction::ShutDown),
            PowerTransition::Stay
        );
        assert_eq!(c.view(), PowerFlyView::Confirm(PowerMenuAction::ShutDown));
        assert_eq!(c.inline_focus(), InlineButton::Cancel);
        assert_eq!(c.inline_focus().token_name(), POWER_INLINE_DEFAULT_FOCUS);

        // Pressing Enter immediately cancels safely back to Menu (never fires shutdown)
        assert_eq!(c.handle_vk(PowerFocus::VK_RETURN, false), PowerTransition::Stay);
        assert_eq!(c.view(), PowerFlyView::Menu);

        // Restart -> Tab to ConfirmAction -> Enter spawns worker
        assert_eq!(c.select_menu_action(PowerMenuAction::Restart), PowerTransition::Stay);
        assert_eq!(c.handle_vk(PowerFocus::VK_TAB, false), PowerTransition::Stay);
        assert_eq!(c.inline_focus(), InlineButton::ConfirmAction);
        assert_eq!(
            c.handle_vk(PowerFocus::VK_RETURN, false),
            PowerTransition::SpawnShutdown(PowerMenuAction::Restart)
        );
        assert!(c.pending_exec());

        // Worker failure swaps in-place to Error(Restart) with Back (Cancel) focused
        assert_eq!(
            c.on_shutdown_result(PowerMenuAction::Restart, false),
            PowerTransition::Stay
        );
        assert!(!c.pending_exec());
        assert_eq!(c.view(), PowerFlyView::Error(PowerMenuAction::Restart));
        assert_eq!(c.inline_focus(), InlineButton::Cancel);

        // Retry re-spawns, success closes
        assert_eq!(
            c.activate_inline(InlineButton::ConfirmAction),
            PowerTransition::SpawnShutdown(PowerMenuAction::Restart)
        );
        assert_eq!(
            c.on_shutdown_result(PowerMenuAction::Restart, true),
            PowerTransition::Close
        );

        // Escape in Confirm returns to Menu, second Escape closes flyout
        let _ = c.select_menu_action(PowerMenuAction::ShutDown);
        assert_eq!(c.handle_escape(), PowerTransition::Stay);
        assert_eq!(c.view(), PowerFlyView::Menu);
        assert_eq!(c.handle_escape(), PowerTransition::Close);
    }
}
