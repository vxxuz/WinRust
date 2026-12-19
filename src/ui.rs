//! The window: drawing (GDI+ shapes, GDI text), layout, dialogs and the message loop handler.
use crate::*;

// Drawing helpers
//
// One back buffer per paint: GDI+ for the anti-aliased shapes, then GDI (ClearType) for text on top.

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// COLORREF (0x00BBGGRR) + alpha -> GDI+ ARGB.
pub(crate) const fn argb(c: u32, a: u8) -> u32 {
    (a as u32) << 24 | (c & 255) << 16 | (c >> 8 & 255) << 8 | (c >> 16 & 255)
}

pub(crate) fn lerp(a: u32, b: u32, t: f32) -> u32 {
    let m = |sh: u32| (((a >> sh & 255) as f32) * (1.0 - t) + ((b >> sh & 255) as f32) * t) as u32;
    m(0) | m(8) << 8 | m(16) << 16
}

pub(crate) type Box4 = [f32; 4]; // left, top, right, bottom in logical px

pub(crate) struct Ui {
    dc: HDC,
    g: *mut GpGraphics,
    s: f32,
}
impl Ui {
    fn px(&self, v: f32) -> i32 {
        (v * self.s).round() as i32
    }
    unsafe fn shape(&self, b: Box4, rad: f32, color: u32) {
        let (s, mut path) = (self.s, null_mut::<GpPath>());
        let (x, y, w, h) = (b[0] * s, b[1] * s, (b[2] - b[0]) * s, (b[3] - b[1]) * s);
        let d = (rad * 2.0 * s).min(h).min(w).max(0.01);
        GdipCreatePath(FillModeAlternate, &mut path);
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        let mut br = null_mut::<GpSolidFill>();
        GdipCreateSolidFill(color, &mut br);
        GdipFillPath(self.g, br as *mut GpBrush, path);
        GdipDeleteBrush(br as *mut GpBrush);
        GdipDeletePath(path);
    }
    /// Rounded box with a 1 px outline (`line` == `fill` for none).
    unsafe fn round(&self, b: Box4, rad: f32, fill: u32, line: u32) {
        if line != fill {
            self.shape(b, rad, argb(line, 255));
            let i = 1.0 / self.s;
            self.shape([b[0] + i, b[1] + i, b[2] - i, b[3] - i], rad - i, argb(fill, 255));
        } else {
            self.shape(b, rad, argb(fill, 255));
        }
    }
    unsafe fn font(&self, size: f32, weight: i32, face: &str) -> HFONT {
        CreateFontW(-self.px(size), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide(face).as_ptr())
    }
    unsafe fn text_in(&self, s: &str, b: Box4, size: f32, weight: i32, color: u32, flags: u32, face: &str) {
        let f = self.font(size, weight, face);
        let of = SelectObject(self.dc, f);
        SetTextColor(self.dc, color);
        SetBkMode(self.dc, TRANSPARENT as i32);
        let mut r = RECT { left: self.px(b[0]), top: self.px(b[1]), right: self.px(b[2]), bottom: self.px(b[3]) };
        DrawTextW(self.dc, wide(s).as_ptr(), -1, &mut r, flags | DT_NOPREFIX);
        SelectObject(self.dc, of);
        DeleteObject(f);
    }
    unsafe fn text(&self, s: &str, b: Box4, size: f32, weight: i32, color: u32, flags: u32) {
        self.text_in(s, b, size, weight, color, flags, winrust_common::style::sans_face());
    }
    /// Width of a single line of text, logical px.
    unsafe fn width(&self, s: &str, size: f32, weight: i32) -> f32 {
        let f = self.font(size, weight, winrust_common::style::sans_face());
        let of = SelectObject(self.dc, f);
        let mut r: RECT = zeroed();
        DrawTextW(self.dc, wide(s).as_ptr(), -1, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(self.dc, of);
        DeleteObject(f);
        r.right as f32 / self.s
    }
}

// layout, logical px: a setup wizard. A dark header with the accent line under it, the steps on the left, one page at a
// time on the right, the buttons at the bottom right.
pub(crate) const WIN_W: f32 = 800.0;
pub(crate) const WIN_H: f32 = 650.0;
const HEAD_H: f32 = 64.0;
const SIDE_W: f32 = 210.0;
const PAD: f32 = 32.0;
const X0: f32 = SIDE_W + PAD; // left edge of the page
const X1: f32 = WIN_W - PAD; // right edge of the page
const FOOT_Y: f32 = WIN_H - 68.0; // the footer's hairline
pub(crate) const BTN_H: f32 = 34.0;
const BTN_Y: f32 = WIN_H - 50.0;
pub(crate) const BTN_W: f32 = 130.0;
pub(crate) const N_READY: usize = {
    let (mut n, mut i) = (0, 0);
    while i < PLUGINS.len() {
        if PLUGINS[i].actions.is_some() && PLUGINS[i].bulk {
            n += 1;
        }
        i += 1;
    }
    n
};
/// Tools that change system behaviour (debloat) or remove apps for good (purge): their own group, never ticked by default.
pub(crate) const N_EXTRA: usize = {
    let (mut n, mut i) = (0, 0);
    while i < PLUGINS.len() {
        if PLUGINS[i].actions.is_some() && !PLUGINS[i].bulk {
            n += 1;
        }
        i += 1;
    }
    n
};
pub(crate) const ROW_H: f32 = 28.0;
const LIST_TOP: f32 = 180.0; // the custom page's first row
const EXTRA_SEC_Y: f32 = LIST_TOP + N_READY as f32 * ROW_H + 12.0;
const EXTRA_TOP: f32 = EXTRA_SEC_Y + 26.0;
const NOTE_Y: f32 = FOOT_Y - 50.0; // status / the hovered component's description
const _: () = assert!(EXTRA_TOP + N_EXTRA as f32 * ROW_H <= NOTE_Y, "the custom list runs into the note: make WIN_H taller");

// clickable things
pub(crate) const ID_MAIN: usize = 0; // the primary button of the page
pub(crate) const ID_ROLLBACK: usize = 1;
pub(crate) const ID_OK: usize = 2;
pub(crate) const ID_CANCEL: usize = 3;
pub(crate) const ID_SWITCH: usize = 4;
pub(crate) const ID_GEAR: usize = 5;
pub(crate) const ID_LANG: usize = 6;
pub(crate) const ID_SHELL: usize = 7; // settings panel: replace Explorer with Arke + rs-desktop
pub(crate) const ID_ALL: usize = 8; // "select all / none" on the custom page
pub(crate) const ID_UPDATE: usize = 9; // "update available" link at the bottom of the step list
const ID_BACK: usize = 10;
const ID_EXPRESS: usize = 11;
const ID_CUSTOM: usize = 12;
const ID_TRY: usize = 13; // "try without installing" on the first page, nothing installed yet
const ID_SAFE: usize = 14;
pub(crate) const ID_OPEN_MACDOCK: usize = 15; // settings panel: launches topbar.exe --settings
const ID_ARKE_CTA1: usize = 20;
const ID_ARKE_CTA2: usize = 21;
const ID_ARKE_CTA3: usize = 22;
const ID_ARKE_OPEN_DIAG: usize = 23;
const ID_BANNER_RETRY: usize = 24;
const ID_BANNER_LOG: usize = 25;
const ID_BANNER_DISMISS: usize = 26;
const MODE_CARDS: [usize; 3] = [ID_EXPRESS, ID_CUSTOM, ID_SAFE];
pub(crate) const ID_CHECK: usize = 100; // + plugin index: the whole row toggles it
pub(crate) const STARTING: usize = usize::MAX - 1; // JOB before apply() picks its first step

pub(crate) const HEAD: u32 = rgb(16, 16, 16); // header and title bar
const SIDE: u32 = rgb(24, 24, 24); // the step list
const ON_ACCENT: u32 = rgb(12, 12, 12); // text and ticks on the accent colour
const DIM_AA: u32 = rgb(140, 140, 140); // #8C8C8C: WCAG AA on #181818 (5.28:1), #202020 (4.85:1), #343434
const SUB_INNER: u32 = rgb(168, 168, 168); // #A8A8A8: WCAG AA on #383838 settings switch group (4.93:1)
// v3.1.0 Arke installer & WCAG 2.2 AA additive palette (`M-D5`–`M-D7`, `ADV-01`, `ADV-04`)
const BAD_TEXT_PANEL: u32 = rgb(255, 105, 97); // #FF6961: 5.23:1 on #282828, 4.95:1 on #2C2C2C
const DANGER_HC: u32 = rgb(217, 43, 34); // #D92B22: 4.86:1 with #FFFFFF (`ADV-01`)
const DANGER_HC_HOVER: u32 = rgb(184, 31, 24); // #B81F18: 6.47:1 with #FFFFFF (`ADV-01`, no white lerp)
const ARKE_BADGE_BG: u32 = rgb(53, 38, 16); // #352610
const ARKE_BADGE_BORDER: u32 = rgb(176, 122, 40); // #B07A28
const ARKE_BADGE_INK: u32 = rgb(255, 214, 138); // #FFD68A (10.61:1 on #352610)
const ARKE_WARN_BG: u32 = rgb(54, 46, 18); // #362E12
const ARKE_WARN_BORDER: u32 = rgb(181, 149, 26); // #B5951A
const ARKE_WARN_INK: u32 = rgb(255, 214, 10); // #FFD60A
const ARKE_INFO_BG: u32 = rgb(24, 43, 61); // #182B3D
const ARKE_INFO_BORDER: u32 = rgb(74, 143, 209); // #4A8FD1
const ARKE_INFO_INK: u32 = rgb(138, 196, 255); // #8AC4FF
const ARKE_ERR_BG: u32 = rgb(56, 30, 33); // #381E21
const ARKE_ERR_BORDER: u32 = rgb(212, 85, 85); // #D45555
const ARKE_ERR_INK: u32 = rgb(255, 180, 174); // #FFB4AE
const ARKE_OK_BG: u32 = rgb(22, 51, 32); // #163320
const ARKE_OK_BORDER: u32 = rgb(59, 168, 98); // #3BA862
const ARKE_OK_INK: u32 = rgb(139, 245, 168); // #8BF5A8
const FOCUS_RING: u32 = rgb(138, 196, 255); // #8AC4FF: 2.0 DIP keyboard focus ring (`SC 2.4.13`)
const ARKE_LICENSE_BADGE_TEXT: &str = "AGPL-3.0-only";
const ARKE_LICENSE_BADGE_FONT_DIP: f32 = 10.0; // `ADV-04` canonical font size
const WM_ARKE_PROBE: u32 = WM_APP + 10;
const WM_ARKE_BROWSE_DONE: u32 = WM_APP + 11;

// Non-blocking companion probe cache (`ADR-001`): 0 = online/unprobed, 1 = verified, 2 = missing payload
static ARKE_PROBE_STATE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static ARKE_PROBE_STARTED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArkeConfirmMode {
    None,
    AppR3,
    ShellR4,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArkeDialogKind {
    GpuFallback,
    IntegrityError,
    OfflineMissing,
}

thread_local! {
    static PAGE: Cell<u8> = const { Cell::new(0) }; // 0 options, 1 components, 2 working, 3 done
    static INSTALL_MODE: Cell<usize> = const { Cell::new(ID_EXPRESS) };
    static REMOVING_ALL: Cell<bool> = const { Cell::new(false) }; // the job is "remove WinRust"
    static OPEN_MACDOCK_RECT: Cell<Box4> = const { Cell::new([164.0, 345.0, 396.0, 379.0]) };
    static FOCUS_ID: Cell<Option<usize>> = const { Cell::new(None) };
    static ARKE_DIALOG: Cell<Option<ArkeDialogKind>> = const { Cell::new(None) };
    static GPU_BANNER_DISMISSED: Cell<bool> = const { Cell::new(false) };
}
/// What the last job did, (plugin, install?, error) in order: the done page lists it.
pub(crate) static RESULTS: Mutex<Vec<(usize, bool, Option<String>)>> = Mutex::new(Vec::new());

/// Read-only visual preview state selector for deterministic Windows 11 GDI+/DWM parity screenshots (`M-D5`–`M-D7`).
/// Never writes to `HKLM`, `%ProgramFiles%`, or system services.
pub(crate) unsafe fn apply_ui_preview_state(hwnd: HWND, mode: &str) {
    PAGE.set(1);
    ARKE_PROBE_STARTED.store(true, Relaxed);
    ARKE_PROBE_STATE.store(1, Relaxed);
    SELECTED[2].store(true, Relaxed);
    SELECTED[3].store(true, Relaxed);
    match mode {
        "md5" => {
            INSTALLED[0].store(true, Relaxed);
            SELECTED[0].store(true, Relaxed);
            HOVER.set(Some(ID_CHECK + 3));
        }
        "md6-settings" => {
            INSTALLED[2].store(true, Relaxed);
            OPEN_MACDOCK_RECT.set(open_macdock_box(WIN_W));
            SETTINGS.set(Some(2));
        }
        "md6-r4" => {
            ask(
                hwnd,
                Dialog {
                    title: "Install the selected?".into(),
                    text: String::new(),
                    ok: "Install".into(),
                    danger: false,
                    act: Act::InstallAll,
                    arke_mode: ArkeConfirmMode::ShellR4,
                },
            );
        }
        "md6-danger" => {
            ask(
                hwnd,
                Dialog {
                    title: "Remove WinRust?".into(),
                    text: "All components will be removed. Windows Search, the stock Task Manager, the taskbar and regular Explorer come back.".into(),
                    ok: "Remove all".into(),
                    danger: true,
                    act: Act::Rollback,
                    arke_mode: ArkeConfirmMode::None,
                },
            );
        }
        "md7-gpu" => {
            ARKE_DIALOG.set(Some(ArkeDialogKind::GpuFallback));
            FOCUS_ID.set(Some(ID_ARKE_CTA3));
        }
        "md7-integrity" => {
            ARKE_DIALOG.set(Some(ArkeDialogKind::IntegrityError));
            FOCUS_ID.set(Some(ID_ARKE_CTA1));
        }
        "md7-offline" => {
            ARKE_PROBE_STATE.store(2, Relaxed);
            ARKE_DIALOG.set(Some(ArkeDialogKind::OfflineMissing));
            FOCUS_ID.set(Some(ID_ARKE_CTA2));
        }
        _ => {}
    }
    InvalidateRect(hwnd, null(), 0);
}

/// Installable components, in install order (topbar comes before Arke + rs-desktop, which needs it).
pub(crate) fn ready() -> impl Iterator<Item = usize> {
    (0..PLUGINS.len()).filter(|&i| PLUGINS[i].actions.is_some() && PLUGINS[i].bulk)
}

/// The second group: on request only (command line `install debloat` or its box here).
pub(crate) fn extras() -> impl Iterator<Item = usize> {
    (0..PLUGINS.len()).filter(|&i| PLUGINS[i].actions.is_some() && !PLUGINS[i].bulk)
}

/// Every row of the custom page: the components, then the extras.
pub(crate) fn rows() -> impl Iterator<Item = usize> {
    ready().chain(extras())
}

/// The rows that are ticked, in install order (extras last).
pub(crate) fn chosen() -> impl Iterator<Item = usize> {
    rows().filter(|&i| SELECTED[i].load(Relaxed))
}

/// What the button would do now: (to remove, to install).
pub(crate) fn diff() -> (Vec<usize>, Vec<usize>) {
    plan(&rows().collect::<Vec<_>>(), |i| INSTALLED[i].load(Relaxed), |i| SELECTED[i].load(Relaxed))
}

/// The ticks as the custom page starts: what is installed, plus the recommended components on a fresh machine.
pub(crate) fn reset_selection() {
    for i in ready() {
        SELECTED[i].store(selected_by_default(PLUGINS[i].name, INSTALLED[i].load(Relaxed)), Relaxed);
    }
    for i in extras() {
        SELECTED[i].store(INSTALLED[i].load(Relaxed), Relaxed); // an applied extra shows as on; a new one is never pre-ticked
    }
}

/// What "Express" installs (the components not there yet), in install order.
fn express_adds() -> Vec<usize> {
    rows().filter(|&i| !INSTALLED[i].load(Relaxed) && express_pick(PLUGINS[i].name, PLUGINS[i].bulk, false)).collect()
}

fn safe_steps() -> (Vec<usize>, bool) {
    safe_plan(ready().map(|i| (i, PLUGINS[i].name, INSTALLED[i].load(Relaxed))))
}

/// The running job's steps, (plugin, install?) in order: the progress page reads it.
pub(crate) static STEPS: Mutex<Vec<(usize, bool)>> = Mutex::new(Vec::new());

fn primary_box() -> Box4 {
    [X1 - BTN_W, BTN_Y, X1, BTN_Y + BTN_H]
}

fn back_box() -> Box4 {
    let p = primary_box();
    [p[0] - 10.0 - BTN_W, p[1], p[0] - 10.0, p[3]]
}

/// "Remove WinRust": plain red text at the bottom left of the first page.
pub(crate) fn rollback_box(_w: f32) -> Box4 {
    [X0 - 4.0, BTN_Y, X0 + 170.0, BTN_Y + BTN_H]
}

/// "Try for 15 minutes": where "Remove WinRust" is once something is installed, a bit wider.
fn try_box() -> Box4 {
    [X0 - 4.0, BTN_Y, X0 + 330.0, BTN_Y + BTN_H]
}

/// The choice cards of the first page, in MODE_CARDS order.
fn card_box(k: usize) -> Box4 {
    let t = 206.0 + k as f32 * 104.0;
    [X0, t, X1, t + 90.0]
}

/// Row `k` of rows() on the custom page: the first N_READY in the components group, the rest in the extras group.
pub(crate) fn row_box(k: usize, _w: f32) -> Box4 {
    let t = if k < N_READY { LIST_TOP + k as f32 * ROW_H } else { EXTRA_TOP + (k - N_READY) as f32 * ROW_H };
    [X0, t, X1, t + ROW_H]
}

const NAME_X: f32 = X0 + 54.0; // the name column of a row
const DESC_X: f32 = X0 + 232.0; // the short description column

/// Settings gear after the name of the plugin that has settings (topbar): (plugin index, box).
pub(crate) fn gear_box(w: f32) -> Option<(usize, Box4)> {
    let (k, i) = ready().enumerate().find(|&(_, i)| PLUGINS[i].settings)?;
    let r = row_box(k, w);
    Some((i, [DESC_X - 30.0, r[1] + 5.0, DESC_X - 6.0, r[3] - 5.0]))
}

/// "Select all / none" at the right end of the components caption.
pub(crate) fn all_box(_w: f32) -> Box4 {
    [X1 - 160.0, LIST_TOP - 28.0, X1, LIST_TOP - 6.0]
}

/// On/off switch inside the settings panel's first row.
pub(crate) fn switch_box(w: f32) -> Box4 {
    let (d, _, _) = dialog_boxes(w);
    let mid = d[1] + 72.0 + 32.0;
    [d[2] - 24.0 - 16.0 - 40.0, mid - 12.0, d[2] - 24.0 - 16.0, mid + 12.0]
}

/// Second switch row of the settings panel: which shell to install.
pub(crate) fn shell_switch_box(w: f32) -> Box4 {
    let b = switch_box(w);
    [b[0], b[1] + 64.0, b[2], b[3] + 64.0]
}

/// "Open MacDock Settings…" action button inside the topbar settings modal (`[164, 345, 396, 379]` at `w = 800`).
pub(crate) fn open_macdock_box(w: f32) -> Box4 {
    let (d, _, _) = dialog_boxes(w);
    [d[0] + 24.0, d[1] + 240.0, d[0] + 256.0, d[1] + 274.0]
}

/// Expands `open_macdock_box(w)` up to the modal's right content margin (`472` DIP max) when a translated label exceeds `212` DIP.
pub(crate) fn open_macdock_box_for_width(w: f32, text_width: f32) -> Box4 {
    let (d, _, _) = dialog_boxes(w);
    let base = open_macdock_box(w);
    let max_right = d[2] - 24.0;
    let width = if text_width > 212.0 { text_width + 20.0 } else { 232.0 };
    [base[0], base[1], (base[0] + width).min(max_right), base[3]]
}

/// Whether `topbar.exe --settings` can be launched from the Gear Settings modal.
pub(crate) fn topbar_settings_ready() -> bool {
    PLUGINS.iter().position(|p| p.name == "topbar").is_some_and(|idx| INSTALLED[idx].load(Relaxed)) && bar_dir().join("topbar.exe").is_file()
}

/// Components that always surface their explicit `warn` paragraph in the confirmation dialog (`DSG-M10` Panel A).
pub(crate) fn should_warn_on_install(name: &str, bulk: bool) -> bool {
    name == "topbar" || name == RUST_EXPLORER || !bulk
}

/// Index of rust-explorer (Arke + rs-desktop) in PLUGINS.
fn explorer_idx() -> Option<usize> {
    PLUGINS.iter().position(|p| p.name == crate::selection::RUST_EXPLORER)
}

fn is_arke_plugin(name: &str) -> bool {
    name == RUST_EXPLORER || name == "rust-explorer-app"
}

fn display_name(name: &str) -> &str {
    match name {
        RUST_EXPLORER => "Arke + rs-desktop",
        "rust-explorer-app" => "Arke (App)",
        _ => name,
    }
}

fn trigger_arke_companion_probe(hwnd: HWND) {
    if ARKE_PROBE_STARTED.swap(true, Relaxed) {
        return;
    }
    let h = hwnd as isize;
    thread::spawn(move || {
        let code = match probe_companion_status() {
            ArkeCompanionStatus::VerifiedReady(_) => 1u8,
            ArkeCompanionStatus::MissingPayload => 2u8,
            ArkeCompanionStatus::OnlineOnly => 0u8,
        };
        ARKE_PROBE_STATE.store(code, Relaxed);
        unsafe { PostMessageW(h as HWND, WM_ARKE_PROBE, 0, 0) };
    });
}

fn arke_dialog_cta_boxes(w: f32, kind: ArkeDialogKind) -> (Box4, Box4, Box4, Box4) {
    let (d, _, _) = dialog_boxes(w);
    let y0 = d[1] + 386.0;
    let y1 = d[1] + 420.0;
    match kind {
        ArkeDialogKind::GpuFallback => (
            d,
            [d[0] + 24.0, y0, d[0] + 186.0, y1],
            [d[0] + 194.0, y0, d[0] + 314.0, y1],
            [d[0] + 322.0, y0, d[0] + 496.0, y1],
        ),
        ArkeDialogKind::IntegrityError | ArkeDialogKind::OfflineMissing => (
            d,
            [d[0] + 24.0, y0, d[0] + 194.0, y1],
            [d[0] + 202.0, y0, d[0] + 386.0, y1],
            [d[0] + 394.0, y0, d[0] + 496.0, y1],
        ),
    }
}

/// "Update available: v0.6.0" at the bottom of the step list.
pub(crate) fn update_box(_w: f32) -> Box4 {
    [20.0, WIN_H - 78.0, SIDE_W - 12.0, WIN_H - 56.0]
}

/// The language drop-down at the right end of the header, and one item of its list.
pub(crate) fn lang_box(_w: f32) -> Box4 {
    [X1 - 132.0, 19.0, X1, 45.0]
}
const LANG_ITEM_H: f32 = 26.0; // one item of the open list
const LANG_LIST: &str = "WinRustLangList";

/// Dialog panel and its (cancel, ok) buttons.
pub(crate) fn dialog_boxes(w: f32) -> (Box4, Box4, Box4) {
    let (dw, dh) = (520.0, 440.0);
    let (l, t) = ((w - dw) / 2.0, (WIN_H - dh) / 2.0);
    let (bt, r) = (t + dh - 20.0 - BTN_H, l + dw - 20.0);
    ([l, t, l + dw, t + dh], [r - BTN_W - 8.0 - BTN_W, bt, r - BTN_W - 8.0, bt + BTN_H], [r - BTN_W, bt, r, bt + BTN_H])
}

/// Pixels per logical px: the screen's DPI, shrunk so the whole window fits the work area (small screens, big DPI).
pub(crate) fn scale() -> f32 {
    unsafe {
        let dc = GetDC(null_mut());
        let mut s = GetDeviceCaps(dc, LOGPIXELSX as i32) as f32 / 96.0;
        ReleaseDC(null_mut(), dc);
        let mut wa: RECT = zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut _ as *mut _, 0) != 0 {
            let frame = GetSystemMetrics(SM_CYCAPTION) + 2 * GetSystemMetrics(SM_CYFIXEDFRAME) + 8;
            s = s.min(((wa.bottom - wa.top - frame) as f32 / WIN_H).max(0.5));
        }
        s
    }
}

/// A button: `kind` 0 = primary (accent), 1 = secondary (outlined), 2 = danger (`ADV-01` `#D92B22`/`#B81F18`), 3 = disabled.
pub(crate) unsafe fn button(ui: &Ui, b: Box4, label: &str, kind: u8, hot: bool) {
    button_sized(ui, b, label, kind, hot, 12.5);
}

unsafe fn button_sized(ui: &Ui, b: Box4, label: &str, kind: u8, hot: bool, font_size: f32) {
    let (fill, line, fg, wt) = match kind {
        0 => (ACCENT, ACCENT, ON_ACCENT, 700),
        1 => (BG, rgb(120, 120, 120), TEXT, 600),
        2 => (DANGER_HC, DANGER_HC, rgb(255, 255, 255), 700),
        _ => (rgb(52, 52, 52), rgb(52, 52, 52), DIM_AA, 600),
    };
    let (fill, line) = if hot && kind == 2 {
        (DANGER_HC_HOVER, DANGER_HC_HOVER)
    } else if hot && kind != 3 {
        (lerp(fill, rgb(255, 255, 255), 0.12), lerp(line, rgb(255, 255, 255), 0.2))
    } else {
        (fill, line)
    };
    ui.round(b, 3.0, fill, line);
    ui.text(&label.to_uppercase(), b, font_size, wt, fg, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
}

/// Mixed-case 3-CTA button helper for `M-D7` dialogs (preserves lowercase `arke.log` and fits 3 CTAs in 472 DIP).
unsafe fn arke_dialog_button(ui: &Ui, b: Box4, label: &str, kind: u8, hot: bool) {
    let (fill, line, fg, wt) = match kind {
        0 => (ACCENT, ACCENT, ON_ACCENT, 700),
        1 => (BG, rgb(120, 120, 120), TEXT, 600),
        2 => (DANGER_HC, DANGER_HC, rgb(255, 255, 255), 700),
        _ => (rgb(52, 52, 52), rgb(52, 52, 52), DIM_AA, 600),
    };
    let (fill, line) = if hot && kind == 2 {
        (DANGER_HC_HOVER, DANGER_HC_HOVER)
    } else if hot && kind != 3 {
        (lerp(fill, rgb(255, 255, 255), 0.12), lerp(line, rgb(255, 255, 255), 0.2))
    } else {
        (fill, line)
    };
    ui.round(b, 3.0, fill, line);
    let max_w = (b[2] - b[0] - 12.0).max(20.0);
    let sz = if ui.width(label, 11.0, wt) > max_w { 10.0 } else { 11.0 };
    ui.text(label, [b[0] + 4.0, b[1], b[2] - 4.0, b[3]], sz, wt, fg, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
}

/// Draws a WCAG 2.2 SC 2.4.13 `2.0` DIP `#8AC4FF` keyboard focus ring (`2.0` DIP offset).
unsafe fn draw_focus_ring(ui: &Ui, b: Box4, rad: f32) {
    let off = 2.0;
    let t = 2.0;
    let outer = [b[0] - off - t, b[1] - off - t, b[2] + off + t, b[3] + off + t];
    let inner = [b[0] - off, b[1] - off, b[2] + off, b[3] + off];
    ui.shape([outer[0], outer[1], outer[2], inner[1]], rad.min(1.0), argb(FOCUS_RING, 255));
    ui.shape([outer[0], inner[3], outer[2], outer[3]], rad.min(1.0), argb(FOCUS_RING, 255));
    ui.shape([outer[0], inner[1], inner[0], inner[3]], 0.0, argb(FOCUS_RING, 255));
    ui.shape([inner[2], inner[1], outer[2], inner[3]], 0.0, argb(FOCUS_RING, 255));
}

/// Draws the inline `AGPL-3.0-only` SPDX compliance pill (`h = 18.0 <= ROW_H 28.0`, `r = 9.0`, `ADV-04` `10.0` DIP).
unsafe fn draw_arke_license_badge(ui: &Ui, right: f32, cy: f32) -> f32 {
    let bw = ui.width(ARKE_LICENSE_BADGE_TEXT, ARKE_LICENSE_BADGE_FONT_DIP, 600) + 12.0;
    let pill = [right - bw, cy - 9.0, right, cy + 9.0];
    ui.round(pill, 9.0, ARKE_BADGE_BG, ARKE_BADGE_BORDER);
    ui.text(ARKE_LICENSE_BADGE_TEXT, pill, ARKE_LICENSE_BADGE_FONT_DIP, 600, ARKE_BADGE_INK, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    bw
}

/// The on/off switch of the settings panel.
unsafe fn switch(ui: &Ui, b: Box4, on: bool, dim: bool) {
    let track = if on { ACCENT } else { rgb(72, 72, 74) };
    let track = if dim { lerp(track, PANEL, 0.5) } else { track };
    let h = b[3] - b[1];
    ui.round(b, h / 2.0, track, track);
    let k = h - 4.0;
    let x = if on { b[2] - 2.0 - k } else { b[0] + 2.0 };
    ui.round([x, b[1] + 2.0, x + k, b[3] - 2.0], k / 2.0, rgb(255, 255, 255), rgb(255, 255, 255));
}

/// A square check box: accent with a tick when on.
unsafe fn check(ui: &Ui, b: Box4, on: bool, dim: bool) {
    let c = if dim { lerp(ACCENT, BG, 0.5) } else { ACCENT };
    if on {
        ui.round(b, 2.0, c, c);
        ui.text_in("\u{E73E}", b, 11.0, 700, ON_ACCENT, DT_CENTER | DT_VCENTER | DT_SINGLELINE, winrust_common::style::icon_face());
    } else {
        ui.round(b, 2.0, BG, if dim { BORDER } else { rgb(120, 120, 120) });
    }
}

/// A round option button centred on (x, y).
unsafe fn radio(ui: &Ui, x: f32, y: f32, on: bool) {
    let r = 9.0;
    ui.round([x - r, y - r, x + r, y + r], r, BG, if on { ACCENT } else { rgb(120, 120, 120) });
    if on {
        ui.round([x - 5.0, y - 5.0, x + 5.0, y + 5.0], 5.0, ACCENT, ACCENT);
    }
}

/// The coloured glyph of a component.
fn tile_color(name: &str) -> u32 {
    match name {
        "rust-search" => rgb(10, 132, 255),
        "rtaskmgr-win32" => rgb(48, 209, 88),
        "topbar" => rgb(94, 92, 230),
        "rust-explorer" | "rust-explorer-app" => rgb(255, 159, 10),
        "wiztree" => rgb(191, 90, 242),
        "photoview" => rgb(255, 55, 95),
        "wintools" => rgb(48, 176, 199),
        "debloat" => rgb(100, 210, 255),
        "purge" => rgb(255, 69, 58),
        _ => rgb(142, 142, 147),
    }
}

/// The page's title and the line under it.
unsafe fn title(ui: &Ui, t: &str, sub: &str) {
    ui.text(t, [X0, 90.0, X1, 122.0], 22.0, 600, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
    ui.text(sub, [X0, 122.0, X1, 144.0], 13.0, 400, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
}

/// The status line (the last job's message, a language switch) or `fallback`, wrapped over two lines above the footer.
unsafe fn note(ui: &Ui, fallback: &str) {
    let (m, ok) = MSG.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let (m, fg) = if m.is_empty() { (fallback.to_string(), DIM) } else if ok { (m, GOOD) } else { (m, BAD) };
    ui.text(&m, [X0, NOTE_Y, X1, FOOT_Y - 8.0], 12.0, 400, fg, DT_LEFT | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS);
}

fn names(v: &[usize]) -> String {
    v.iter().map(|&i| PLUGINS[i].name).collect::<Vec<_>>().join(", ")
}

pub(crate) unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let (cw, ch) = (rc.right, rc.bottom);
    let mem = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, cw, ch);
    let ob = SelectObject(mem, bmp);
    let s = scale();
    let bgb = CreateSolidBrush(BG);
    FillRect(mem, &rc, bgb);
    DeleteObject(bgb);
    let mut g = null_mut::<GpGraphics>();
    GdipCreateFromHDC(mem, &mut g);
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let ui = Ui { dc: mem, g, s };
    let w = cw as f32 / s;
    let hover = HOVER.get();
    let hot = |id: usize| hover == Some(id);
    let icons = winrust_common::style::icon_face();
    let hair = 1.0 / s;
    let page = PAGE.get();
    let mode = INSTALL_MODE.get();

    // header: the name on the left, the language on the right, the accent line under it
    ui.shape([0.0, 0.0, w, HEAD_H], 0.0, argb(HEAD, 255));
    ui.shape([0.0, HEAD_H, w, HEAD_H + 3.0], 0.0, argb(ACCENT, 255));
    let mark = [PAD - 6.0, 19.0, PAD + 20.0, 45.0];
    ui.round(mark, 3.0, ACCENT, ACCENT);
    ui.text("W", mark, 16.0, 800, ON_ACCENT, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    ui.text("WinRust", [PAD + 32.0, 0.0, X1, HEAD_H], 20.0, 700, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
    let tw = ui.width("WinRust", 20.0, 700);
    ui.text(t!("Установка", "Setup", ja: "セットアップ", pt: "Instalação", zh: "安装程序", es: "Instalación", fr: "Installation", tr: "Kurulum", tw: "安裝程式", ko: "설치"), [PAD + 40.0 + tw, 0.0, X1 - 140.0, HEAD_H], 16.0, 300, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
    let lb = lang_box(w);
    let open = LANG_OPEN.get().is_some();
    ui.round(lb, 3.0, if hot(ID_LANG) || open { rgb(40, 40, 40) } else { HEAD }, if open { ACCENT } else { rgb(70, 70, 70) });
    ui.text(i18n::lang().name(), [lb[0] + 10.0, lb[1], lb[2] - 26.0, lb[3]], 13.0, 400, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
    ui.text_in(if open { "\u{E70E}" } else { "\u{E70D}" }, [lb[2] - 22.0, lb[1], lb[2] - 8.0, lb[3]], 9.0, 400, DIM, DT_RIGHT | DT_SINGLELINE | DT_VCENTER, icons);

    // the steps on the left: the current one lit, the done ones ticked
    ui.shape([0.0, HEAD_H + 3.0, SIDE_W, WIN_H + 1.0], 0.0, argb(SIDE, 255));
    let steps_names = [
        t!("Параметры", "Options", ja: "オプション", pt: "Opções", zh: "选项", es: "Opciones", de: "Optionen", tr: "Seçenekler", tw: "選項", ko: "옵션"),
        t!("Компоненты", "Components", ja: "コンポーネント", pt: "Componentes", zh: "组件", es: "Componentes", de: "Komponenten", fr: "Composants", tr: "Bileşenler", tw: "元件", ko: "구성 요소"),
        t!("Установка", "Installing", ja: "インストール", pt: "Instalação", zh: "安装", es: "Instalando", de: "Installation", fr: "Installation en cours", tr: "Yükleniyor", tw: "正在安裝", ko: "설치 중"),
        t!("Готово", "Finish", ja: "完了", pt: "Concluir", zh: "完成", es: "Finalizar", de: "Fertig", fr: "Terminé", tr: "Bitti", tw: "完成", ko: "완료"),
    ];
    for (k, label) in steps_names.iter().enumerate() {
        let y = 100.0 + k as f32 * 46.0;
        let cur = k as u8 == page;
        // Express picks the components itself: that step counts as done once it is past
        let done = (k as u8) < page;
        if cur {
            ui.shape([0.0, y, 4.0, y + 38.0], 0.0, argb(ACCENT, 255));
            ui.shape([4.0, y, SIDE_W, y + 38.0], 0.0, argb(rgb(34, 34, 34), 255));
        }
        let c = [22.0, y + 8.0, 44.0, y + 30.0];
        if done {
            ui.round(c, 11.0, ACCENT, ACCENT);
            ui.text_in("\u{E73E}", c, 10.0, 700, ON_ACCENT, DT_CENTER | DT_VCENTER | DT_SINGLELINE, icons);
        } else {
            let line = if cur { ACCENT } else { rgb(80, 80, 80) };
            ui.round(c, 11.0, SIDE, line);
            ui.text(&(k + 1).to_string(), c, 11.0, 600, if cur { TEXT } else { DIM }, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }
        let fg = if cur { TEXT } else if done { lerp(TEXT, DIM, 0.3) } else { DIM };
        ui.text(label, [56.0, y, SIDE_W - 8.0, y + 38.0], 13.5, if cur { 600 } else { 400 }, fg, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
    }
    if let Some(v) = update::NEWER.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        let t = tf!("Новая версия {} ›", "New version {} ›", ja: "新しいバージョン {} ›", pt: "Nova versão {} ›", zh: "新版本 {} ›", es: "Nueva versión {} ›", de: "Neue Version {} ›", fr: "Nouvelle version {} ›", tr: "Yeni sürüm {} kapıda ›", tw: "新版本 {} ›", v);
        ui.text(&t, update_box(w), 12.0, 600, if hot(ID_UPDATE) { TEXT } else { ACCENT }, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
    }
    ui.text(&update::current(), [20.0, WIN_H - 48.0, SIDE_W - 12.0, WIN_H - 24.0], 12.0, 400, DIM_AA, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
    ui.shape([SIDE_W, FOOT_Y, w, FOOT_Y + hair], 0.0, argb(BORDER, 255));

    let n = PLUGINS.len();
    let n_inst = rows().filter(|&i| INSTALLED[i].load(Relaxed)).count();
    match page {
        0 => {
            let sub = if n_inst == 0 {
                t!("Выберите, как установить WinRust.", "Choose how to install WinRust.", ja: "WinRust のインストール方法を選んでください。", pt: "Escolha como instalar a WinRust.", zh: "请选择 WinRust 的安装方式。", es: "Elige cómo instalar WinRust.", de: "Wählen Sie, wie WinRust installiert werden soll.", fr: "Choisissez comment installer WinRust.", tr: "WinRust'u nasıl kuralım? Direksiyon sende.", tw: "請選擇 WinRust 的安裝方式。", ko: "WinRust 설치 방법을 선택하세요.").to_string()
            } else {
                tf!("Установлено компонентов: {}. Выберите, что сделать.", "{} components installed. Choose what to do.", ja: "インストール済みのコンポーネント: {} 個。操作を選んでください。", pt: "{} componentes instalados. Escolha o que fazer.", zh: "已安装 {} 个组件。请选择要执行的操作。", es: "{} componentes instalados. Elige qué hacer.", de: "{} Komponenten installiert. Wählen Sie, was Sie tun möchten.", fr: "{} composants installés. Choisissez l’action à effectuer.", tr: "{} bileşen yüklü. Şimdi ne yapalım?", tw: "已安裝 {} 個元件。請選擇要執行的動作。", n_inst)
            };
            title(&ui, t!("Параметры установки", "Installation options", ja: "インストール オプション", pt: "Opções de instalação", zh: "安装选项", es: "Opciones de instalación", de: "Installationsoptionen", fr: "Options d’installation", tr: "Kurulum seçenekleri", tw: "安裝選項", ko: "설치 옵션"), &sub);
            // the system check
            let admin = winrust_common::proc::elevated();
            let checks = [
                (admin, if admin { t!("Права администратора есть", "Running as administrator", ja: "管理者として実行中", pt: "Executando como administrador", zh: "正以管理员身份运行", es: "Ejecutándose como administrador", de: "Als Administrator ausgeführt", fr: "Exécution en tant qu’administrateur", tr: "Yönetici olarak çalışıyor", tw: "正以系統管理員身分執行", ko: "관리자 권한으로 실행 중") } else { t!("Нет прав администратора: запустите от имени администратора", "Not an administrator: run the installer as administrator", ja: "管理者ではありません: 管理者として実行してください", pt: "Sem direitos de administrador: execute como administrador", zh: "没有管理员权限：请以管理员身份运行", es: "Sin permisos de administrador: ejecuta el instalador como administrador", de: "Kein Administrator: Starten Sie das Setup als Administrator", fr: "Vous n’êtes pas administrateur : relancez l’installeur en tant qu’administrateur", tr: "Yönetici izni yok: kurucuyu yönetici olarak aç", tw: "沒有系統管理員權限：請以系統管理員身分執行安裝程式", ko: "관리자 권한이 없습니다. 설치 프로그램을 관리자 권한으로 실행하세요.") }),
                (true, t!("Точка восстановления создаётся, если включена защита системы", "A restore point is made if System Protection is on", ja: "システムの保護が有効なら復元ポイントを作成します", pt: "Um ponto de restauração é criado se a Proteção do Sistema estiver ativa", zh: "如果已开启系统保护，将创建还原点", es: "Se crea un punto de restauración si la Protección del sistema está activada", de: "Ein Wiederherstellungspunkt wird erstellt, wenn der Systemschutz aktiviert ist", fr: "Un point de restauration sera créé si la protection du système est activée", tr: "Sistem Koruması açıksa geri yükleme noktası oluşturulur", tw: "如果已開啟系統保護，將會建立還原點", ko: "시스템 보호가 켜져 있으면 복원 지점을 만듭니다.")),
            ];
            for (k, (ok, text)) in checks.iter().enumerate() {
                let y = 156.0 + k as f32 * 22.0;
                ui.text_in(if *ok { "\u{E73E}" } else { "\u{E711}" }, [X0, y, X0 + 16.0, y + 20.0], 11.0, 700, if *ok { ACCENT } else { BAD }, DT_LEFT | DT_SINGLELINE | DT_VCENTER, icons);
                ui.text(text, [X0 + 22.0, y, X1, y + 20.0], 12.5, 400, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
            }
            let adds = express_adds();
            let express_text = if adds.is_empty() {
                t!("Всё рекомендуемое уже стоит: установленные компоненты обновятся из этой версии, настройки сохранятся.", "Everything recommended is already there: the installed components are updated from this version, settings are kept.", ja: "推奨コンポーネントはすべてインストール済みです。インストール済みのものをこのバージョンで更新し、設定は保持されます。", pt: "Tudo o que é recomendado já está instalado: os componentes instalados são atualizados a partir desta versão, as configurações são mantidas.", zh: "推荐的组件都已安装：将用此版本更新已安装的组件，设置会保留。", es: "Ya está todo lo recomendado: los componentes instalados se actualizan desde esta versión y la configuración se conserva.", de: "Alles Empfohlene ist bereits vorhanden: Die installierten Komponenten werden mit dieser Version aktualisiert, die Einstellungen bleiben erhalten.", fr: "Tout ce qui est recommandé est déjà installé : les composants seront mis à jour avec cette version, sans modifier vos réglages.", tr: "Önerilenlerin hepsi zaten yüklü: bileşenler bu sürümden güncellenecek, ayarların korunacak.", tw: "所有建議的元件均已安裝：將使用此版本更新已安裝的元件，並保留設定。").to_string()
            } else {
                tf!("Установит: {}. Проводник и очистка Windows не трогаются, ничего не удаляется.", "Installs {}. Explorer and the Windows clean-up are left alone, nothing is removed.", ja: "インストールするもの: {}。エクスプローラーと Windows のクリーンアップには触れず、何も削除しません。", pt: "Instala: {}. O Explorer e a limpeza do Windows ficam como estão, nada é removido.", zh: "将安装：{}。不动资源管理器和 Windows 清理，也不会删除任何东西。", es: "Instala {}. No toca el Explorador ni la limpieza de Windows, y no quita nada.", de: "Installiert {}. Der Explorer und die Windows-Bereinigung bleiben unangetastet, nichts wird entfernt.", fr: "Installe {}. L’Explorateur et le nettoyage de Windows restent inchangés ; rien n’est supprimé.", tr: "{} yüklenir. Explorer ve Windows temizliği olduğu gibi kalır; hiçbir şey kaldırılmaz.", tw: "將安裝：{}。不會變更檔案總管與 Windows 清理項目，也不會移除任何內容。", names(&adds))
            };
            let cards = [
                (t!("Экспресс (рекомендуется)", "Express (recommended)", ja: "高速 (推奨)", pt: "Expressa (recomendada)", zh: "快速（推荐）", es: "Rápida (recomendada)", de: "Express (empfohlen)", fr: "Express (recommandé)", tr: "Hızlı (önerilen)", tw: "快速（建議）", ko: "빠른 설치(권장)"), express_text),
                (
                    t!("Выборочная установка (для опытных)", "Custom (advanced)", ja: "カスタム (上級者向け)", pt: "Personalizada (avançada)", zh: "自定义（高级）", es: "Personalizada (avanzada)", de: "Benutzerdefiniert (für Fortgeschrittene)", fr: "Personnalisée (avancé)", tr: "Özel (gelişmiş)", tw: "自訂（進階）", ko: "사용자 지정(고급)"),
                    t!("Выберите компоненты сами: в том числе замену Проводника, очистку Windows и удаление того, что уже стоит.", "Pick the components yourself, including the Explorer replacement, the Windows clean-up and removing what is installed.", ja: "コンポーネントを自分で選びます。エクスプローラーの置き換え、Windows のクリーンアップ、インストール済みのものの削除も含みます。", pt: "Escolha os componentes você mesmo, incluindo a substituição do Explorer, a limpeza do Windows e a remoção do que já está instalado.", zh: "自己挑选组件，包括替换资源管理器、清理 Windows 以及移除已安装的组件。", es: "Elige tú los componentes, incluidos el reemplazo del Explorador, la limpieza de Windows y quitar lo instalado.", de: "Wählen Sie die Komponenten selbst aus, einschließlich Explorer-Ersatz, Windows-Bereinigung und Entfernen des Installierten.", fr: "Choisissez vous-même les composants, notamment le remplacement de l’Explorateur, le nettoyage de Windows et la suppression des composants installés.", tr: "Explorer'ın yerini almayı, Windows temizliğini ve kurulu bileşenleri kaldırmayı da içeren seçenekleri kendin seç.", tw: "自行挑選元件，包含替換檔案總管、Windows 清理以及移除已安裝的項目。", ko: "탐색기 교체, Windows 정리, 기존 구성 요소 제거를 포함해 설치할 항목을 직접 선택합니다.").to_string(),
                ),
                (
                    t!("Безопасный режим", "Safe Mode", ja: "セーフ モード", pt: "Modo seguro", zh: "安全模式"),
                    if ready().any(|i| INSTALLED[i].load(Relaxed) && matches!(PLUGINS[i].name, "rust-search" | "rtaskmgr-win32" | RUST_EXPLORER)) {
                        t!("Только настройки, анализ дисков и просмотр фото. Уже установленные замены останутся.", "Settings, WinRust Disk and Photo Viewer only. Existing replacements stay installed.", ja: "設定、WinRust Disk、フォト ビューアーのみ。導入済みの置き換えはそのままです。", pt: "Só Configurações, WinRust Disk e Visualizador de Fotos. As substituições já instaladas são mantidas.", zh: "仅安装设置、WinRust Disk 和照片查看器。已安装的替代组件保持原样。").to_string()
                    } else {
                        t!("Только настройки, анализ дисков и просмотр фото. Поиск Windows, диспетчер задач и Проводник остаются.", "Settings, WinRust Disk and Photo Viewer. Keeps Windows Search, Task Manager and Explorer.", ja: "設定、WinRust Disk、フォト ビューアー。Windows 検索、タスク マネージャー、エクスプローラーはそのままです。", pt: "Configurações, WinRust Disk e Visualizador de Fotos. Mantém a Pesquisa do Windows, o Gerenciador de Tarefas e o Explorer.", zh: "设置、WinRust Disk 和照片查看器。保留 Windows 搜索、任务管理器和资源管理器。").to_string()
                    },
                ),
            ];
            for (k, (&id, (head, text))) in MODE_CARDS.iter().zip(&cards).enumerate() {
                let b = card_box(k);
                let sel = mode == id;
                let h = hot(id);
                ui.round(b, 3.0, if sel { lerp(BG, ACCENT, 0.07) } else if h { rgb(44, 44, 44) } else { PANEL }, if sel { ACCENT } else { BORDER });
                radio(&ui, b[0] + 24.0, b[1] + 26.0, sel);
                ui.text(head, [b[0] + 46.0, b[1] + 14.0, b[2] - 16.0, b[1] + 38.0], 15.0, 600, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                ui.text(text, [b[0] + 46.0, b[1] + 40.0, b[2] - 16.0, b[3] - 8.0], 12.5, 400, DIM, DT_LEFT | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS);
            }
            note(&ui, "");
            if n_inst == 0 {
                ui.text(t!("Попробовать 15 минут без установки", "Try for 15 minutes without installing", ja: "インストールせずに 15 分間試す", pt: "Testar por 15 minutos sem instalar", zh: "免安装试用 15 分钟", es: "Probar 15 minutos sin instalar", de: "15 Minuten ohne Installation testen", fr: "Essayer pendant 15 minutes sans installer", tr: "Yüklemeden 15 dakika dene", tw: "免安裝試用 15 分鐘", ko: "설치 없이 15분 동안 사용해 보기"), try_box(), 13.0, 600, if hot(ID_TRY) { TEXT } else { ACCENT }, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
            }
            if n_inst > 0 {
                let rb = rollback_box(w);
                ui.text(t!("Удалить WinRust", "Remove WinRust", ja: "WinRust を削除", pt: "Remover a WinRust", zh: "移除 WinRust", es: "Quitar WinRust", de: "WinRust entfernen", fr: "Désinstaller WinRust", tr: "WinRust'u kaldır", tw: "移除 WinRust", ko: "WinRust 제거"), rb, 13.0, 400, if hot(ID_ROLLBACK) { lerp(BAD, TEXT, 0.3) } else { BAD }, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
            }
            let update = if mode == ID_SAFE { safe_steps().1 } else { adds.is_empty() && n_inst > 0 };
            let label = if mode == ID_CUSTOM {
                t!("Далее", "Next", ja: "次へ", pt: "Avançar", zh: "下一步", es: "Siguiente", de: "Weiter", fr: "Suivant", tr: "İleri", tw: "下一步", ko: "다음")
            } else if update {
                t!("Обновить", "Update", ja: "更新", pt: "Atualizar", zh: "更新", es: "Actualizar", de: "Aktualisieren", fr: "Mettre à jour", tr: "Güncelle", tw: "更新", ko: "업데이트")
            } else {
                t!("Установить", "Install", ja: "インストール", pt: "Instalar", zh: "安装", es: "Instalar", de: "Installieren", fr: "Installer", tr: "Yükle", tw: "安裝", ko: "설치")
            };
            button(&ui, primary_box(), label, 0, hot(ID_MAIN));
        }
        1 => {
            title(&ui, t!("Выборочная установка", "Custom installation", ja: "カスタム インストール", pt: "Instalação personalizada", zh: "自定义安装", es: "Instalación personalizada", de: "Benutzerdefinierte Installation", fr: "Installation personnalisée", tr: "Özel kurulum", tw: "自訂安裝", ko: "사용자 지정 설치"), t!("Отметьте, что должно стоять. Снятая галочка у установленного компонента удалит его.", "Tick what should be installed. Unticking an installed component removes it.", ja: "インストールするものにチェックを入れてください。インストール済みのもののチェックを外すと削除されます。", pt: "Marque o que deve ficar instalado. Desmarcar um componente instalado o remove.", zh: "勾选要安装的组件。取消勾选已安装的组件会将其移除。", es: "Marca lo que se debe instalar. Desmarcar un componente instalado lo quita.", de: "Haken Sie an, was installiert werden soll. Wenn Sie den Haken bei einer installierten Komponente entfernen, wird sie entfernt.", fr: "Cochez les composants à installer. Décocher un composant installé le supprimera.", tr: "Yüklemek istediklerini işaretle. Kurulu bir bileşenin işaretini kaldırırsan o bileşen silinir.", tw: "勾選要安裝的元件。取消勾選已安裝的元件將會移除它。", ko: "설치할 구성 요소를 선택하세요. 이미 설치된 항목의 선택을 해제하면 제거됩니다."));
            ui.text(t!("Компоненты", "Components", ja: "コンポーネント", pt: "Componentes", zh: "组件", es: "Componentes", de: "Komponenten", fr: "Composants", tr: "Bileşenler", tw: "元件", ko: "구성 요소"), [X0, LIST_TOP - 28.0, X1, LIST_TOP - 6.0], 12.0, 700, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
            let all_on = chosen().filter(|&i| PLUGINS[i].bulk).count() == N_READY;
            ui.text(if all_on { t!("Снять все", "Select none", ja: "すべて選択解除", pt: "Desmarcar tudo", zh: "全不选", es: "No seleccionar ninguno", de: "Keine auswählen", fr: "Tout désélectionner", tr: "Seçimleri temizle", tw: "全不選", ko: "모두 선택 해제") } else { t!("Выбрать все", "Select all", ja: "すべて選択", pt: "Selecionar tudo", zh: "全选", es: "Seleccionar todo", de: "Alle auswählen", fr: "Tout sélectionner", tr: "Hepsini seç", tw: "全選", ko: "모두 선택") }, all_box(w), 12.5, 600, if hot(ID_ALL) { TEXT } else { ACCENT }, DT_RIGHT | DT_SINGLELINE | DT_VCENTER);
            if N_EXTRA > 0 {
                ui.text(t!("Дополнительно", "Extras", ja: "オプション", pt: "Extras", zh: "附加功能", fr: "Options supplémentaires", tr: "Ekstralar", tw: "附加功能"), [X0, EXTRA_SEC_Y, X1, EXTRA_SEC_Y + 22.0], 12.0, 700, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui.text(t!("Только по вашему выбору", "Only when you choose", ja: "選択したときのみ", pt: "Somente quando você escolher", zh: "仅在手动选择时", es: "Solo si tú lo eliges", de: "Nur nach Ihrer Wahl", fr: "Uniquement sur demande", tr: "Yalnızca sen seçersen", tw: "僅於手動選取時"), [X0, EXTRA_SEC_Y, X1, EXTRA_SEC_Y + 22.0], 12.0, 400, DIM_AA, DT_RIGHT | DT_SINGLELINE | DT_VCENTER);
            }
            let (to_rm, to_add) = diff();
            let gear = gear_box(w);
            let probe = ARKE_PROBE_STATE.load(Relaxed);
            let focused = FOCUS_ID.get();
            for (k, i) in rows().enumerate() {
                let p = &PLUGINS[i];
                let r = row_box(k, w);
                let mid = (r[1] + r[3]) / 2.0;
                let row_hot = hot(ID_CHECK + i);
                if row_hot {
                    ui.shape(r, 0.0, argb(rgb(44, 44, 44), 255));
                }
                ui.shape([r[0], r[3] - hair, r[2], r[3]], 0.0, argb(rgb(48, 48, 48), 255));
                check(&ui, [X0 + 8.0, mid - 9.0, X0 + 26.0, mid + 9.0], SELECTED[i].load(Relaxed), locked(i));
                ui.text_in(p.glyph, [X0 + 32.0, mid - 10.0, X0 + 50.0, mid + 10.0], 14.0, 400, tile_color(p.name), DT_CENTER | DT_VCENTER | DT_SINGLELINE, icons);
                ui.text(display_name(p.name), [NAME_X, r[1], DESC_X - 34.0, r[3]], 13.5, 600, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                if let Some((_, gb)) = gear.filter(|&(gi, _)| gi == i) {
                    ui.text_in("\u{E713}", gb, 14.0, 400, if hot(ID_GEAR) { TEXT } else { DIM }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, icons);
                    if focused == Some(ID_GEAR) {
                        draw_focus_ring(&ui, gb, 2.0);
                    }
                }
                let installed = INSTALLED[i].load(Relaxed);
                let selected = SELECTED[i].load(Relaxed);
                let status = if to_rm.contains(&i) {
                    // Use `#FF6961` (`4.95:1`) on hovered `#2C2C2C` row (`M-D5` WCAG AA)
                    let rm_col = if row_hot { BAD_TEXT_PANEL } else { BAD };
                    Some((t!("Будет удалён", "Will be removed", ja: "削除されます", pt: "Será removido", zh: "将被移除", es: "Se quitará", de: "Wird entfernt", fr: "Sera supprimé", tr: "Kaldırılacak", tw: "將會移除"), rm_col))
                } else if to_add.contains(&i) {
                    Some((t!("Будет установлен", "Will be installed", ja: "インストールされます", pt: "Será instalado", zh: "将被安装", es: "Se instalará", de: "Wird installiert", fr: "Sera installé", tr: "Yüklenecek", tw: "將會安裝"), ACCENT))
                } else if installed {
                    Some((if p.bulk { t!("Установлен", "Installed", ja: "インストール済み", pt: "Instalado", zh: "已安装", es: "Instalado", de: "Installiert", fr: "Installé", tr: "Yüklü", tw: "已安裝") } else { t!("Применён", "Applied", ja: "適用済み", pt: "Aplicado", zh: "已应用", es: "Aplicado", de: "Angewendet", fr: "Appliqué", tr: "Uygulandı", tw: "已套用") }, DIM))
                } else if is_arke_plugin(p.name) && !selected && probe == 1 {
                    Some((i18n::tables::extra("Verified", t!("Проверен", "Verified", ja: "検証済み", pt: "Verificado", zh: "已验证")), GOOD))
                } else if is_arke_plugin(p.name) && !selected && probe == 2 {
                    Some((i18n::tables::extra("Missing payload", t!("Нет пакета", "Missing payload", ja: "パッケージなし", pt: "Pacote ausente", zh: "缺少安装包")), ARKE_WARN_INK))
                } else {
                    None
                };
                let mut right = r[2] - 8.0;
                if let Some((st, c)) = status {
                    let sw = ui.width(st, 12.0, 400);
                    ui.text(st, [right - sw - 2.0, r[1], right, r[3]], 12.0, 400, c, DT_RIGHT | DT_SINGLELINE | DT_VCENTER);
                    right -= sw + 14.0;
                }
                if is_arke_plugin(p.name) {
                    let bw = draw_arke_license_badge(&ui, right, mid);
                    right -= bw + 8.0;
                }
                let desc = p.desc.get();
                let short = desc.split(". ").next().unwrap_or(desc).trim_end_matches('.');
                if right >= DESC_X + 36.0 {
                    ui.text(short, [DESC_X, r[1], right, r[3]], 12.0, 400, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                }
                if focused == Some(ID_CHECK + i) {
                    draw_focus_ring(&ui, [r[0] + 2.0, r[1] + 2.0, r[2] - 2.0, r[3] - 2.0], 2.0);
                }
            }
            // the hovered or keyboard-focused component's full description, else the status line
            let preview_idx = hover
                .or(focused)
                .filter(|&h| h >= ID_CHECK)
                .map(|h| h - ID_CHECK);
            match preview_idx {
                Some(i) => ui.text(PLUGINS[i].desc.get(), [X0, NOTE_Y, X1, FOOT_Y - 8.0], 12.0, 400, DIM, DT_LEFT | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS),
                None => note(&ui, t!("Наведите на компонент, чтобы прочитать, что он меняет.", "Point at a component to read what it changes.", ja: "コンポーネントにポインターを合わせると、何が変わるかが表示されます。", pt: "Aponte para um componente para ler o que ele altera.", zh: "将指针移到组件上，即可查看它会更改什么。", es: "Pasa el puntero por un componente para leer qué cambia.", de: "Zeigen Sie auf eine Komponente, um zu lesen, was sie ändert.", fr: "Survolez un composant pour voir les modifications qu’il apporte.", tr: "Neyi değiştirdiğini görmek için bileşenin üzerine gel.", tw: "將游標移至元件上方，即可檢視其變更內容。")),
            }
            button(&ui, back_box(), t!("Назад", "Back", ja: "戻る", pt: "Voltar", zh: "上一步", es: "Atrás", de: "Zurück", fr: "Retour", tr: "Geri", tw: "上一步", ko: "뒤로"), 1, hot(ID_BACK));
            if focused == Some(ID_BACK) {
                draw_focus_ring(&ui, back_box(), 3.0);
            }
            let (label, kind) = match (to_rm.len(), to_add.len()) {
                (0, 0) if n_inst == 0 => (t!("Ничего не выбрано", "Nothing selected", ja: "未選択", pt: "Nada selecionado", zh: "未选择", es: "No hay nada seleccionado", de: "Nichts ausgewählt", fr: "Aucun composant sélectionné", tr: "Hiçbir şey seçilmedi", tw: "未選取任何項目").to_string(), 3),
                (0, 0) => (t!("Обновить", "Update", ja: "更新", pt: "Atualizar", zh: "更新", es: "Actualizar", de: "Aktualisieren", fr: "Mettre à jour", tr: "Güncelle", tw: "更新", ko: "업데이트").to_string(), 0),
                (0, a) => (tf!("Установить ({a})", "Install ({a})", ja: "インストール ({a})", pt: "Instalar ({a})", zh: "安装（{a}）", es: "Instalar ({a})", de: "Installieren ({a})", fr: "Installer ({a})", tr: "Yükle ({a})", tw: "安裝（{a}）"), 0),
                (r, 0) => (tf!("Удалить ({r})", "Remove ({r})", ja: "削除 ({r})", pt: "Remover ({r})", zh: "移除（{r}）", es: "Quitar ({r})", de: "Entfernen ({r})", fr: "Supprimer ({r})", tr: "Kaldır ({r})", tw: "移除（{r}）"), 2),
                (r, a) => (tf!("Применить +{a} −{r}", "Apply +{a} −{r}", ja: "適用 +{a} −{r}", pt: "Aplicar +{a} −{r}", zh: "应用 +{a} −{r}", es: "Aplicar +{a} −{r}", de: "Anwenden +{a} −{r}", fr: "Appliquer +{a} −{r}", tr: "Uygula +{a} -{r}", tw: "套用 +{a} −{r}"), 0),
            };
            button(&ui, primary_box(), &label, kind, hot(ID_MAIN) && kind != 3);
            if focused == Some(ID_MAIN) && kind != 3 {
                draw_focus_ring(&ui, primary_box(), 3.0);
            }
        }
        2 => {
            let all = REMOVING_ALL.get();
            title(
                &ui,
                if all { t!("Удаление WinRust", "Removing WinRust", ja: "WinRust を削除しています", pt: "Removendo a WinRust", zh: "正在移除 WinRust", es: "Quitando WinRust", de: "WinRust wird entfernt", fr: "Désinstallation de WinRust", tr: "WinRust kaldırılıyor", tw: "正在移除 WinRust") } else { t!("Установка WinRust", "Installing WinRust", ja: "WinRust をインストールしています", pt: "Instalando a WinRust", zh: "正在安装 WinRust", es: "Instalando WinRust", de: "WinRust wird installiert", fr: "Installation de WinRust", tr: "WinRust yükleniyor", tw: "正在安裝 WinRust") },
                t!("Не закрывайте окно до конца. Экран может мигнуть, пока меняются части Windows.", "Keep the window open until it finishes. The screen may flicker while Windows parts are swapped.", ja: "完了するまでウィンドウを閉じないでください。Windows の部品を入れ替える間、画面がちらつくことがあります。", pt: "Mantenha a janela aberta até terminar. A tela pode piscar enquanto partes do Windows são trocadas.", zh: "完成之前请不要关闭窗口。替换 Windows 部件时屏幕可能会闪烁。", es: "Deja la ventana abierta hasta que termine. La pantalla puede parpadear mientras se cambian partes de Windows.", de: "Lassen Sie das Fenster geöffnet, bis der Vorgang abgeschlossen ist. Der Bildschirm kann flackern, während Windows-Teile ausgetauscht werden.", fr: "Gardez cette fenêtre ouverte jusqu’à la fin. L’écran peut clignoter pendant le remplacement des composants Windows.", tr: "İşlem bitene kadar pencereyi açık tut. Windows bileşenleri değişirken ekran titreyebilir.", tw: "完成前請勿關閉此視窗。替換 Windows 元件時，螢幕可能會閃爍。"),
            );
            let steps = STEPS.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let job = JOB.load(Relaxed);
            let pos = steps.iter().position(|&(i, _)| i == job);
            let total = steps.len().max(1);
            let bar = [X0, 186.0, X1, 194.0];
            ui.round(bar, 1.0, rgb(58, 58, 58), rgb(58, 58, 58));
            let (now_text, frac) = if all || pos.is_none() {
                // no steps to count: a segment sweeps along the track
                let t = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()) % 1400) as f32 / 1400.0;
                let (a, b) = ((-0.3 + 1.3 * t).max(0.0), (1.3 * t).min(1.0));
                let bw = bar[2] - bar[0];
                ui.round([bar[0] + bw * a, bar[1], bar[0] + bw * b, bar[3]], 1.0, ACCENT, ACCENT);
                (if all { t!("Возвращаются стандартные части Windows…", "Bringing the stock Windows parts back…", ja: "Windows 標準の部品を戻しています…", pt: "Trazendo de volta as partes originais do Windows…", zh: "正在恢复系统自带的 Windows 部件…", es: "Devolviendo las partes originales de Windows…", de: "Die Standardteile von Windows werden wiederhergestellt …", fr: "Restauration des composants Windows d’origine…", tr: "Windows'un kendi bileşenleri geri getiriliyor…", tw: "正在還原 Windows 原廠元件…").to_string() } else { t!("Подготовка и точка восстановления…", "Preparing and making a restore point…", ja: "準備と復元ポイントの作成中…", pt: "Preparando e criando um ponto de restauração…", zh: "正在准备并创建还原点…", es: "Preparando y creando un punto de restauración…", de: "Vorbereitung und Erstellen eines Wiederherstellungspunkts …", fr: "Préparation et création d’un point de restauration…", tr: "Hazırlanıyor ve geri yükleme noktası oluşturuluyor…", tw: "正在準備並建立還原點…").to_string() }, None)
            } else {
                let q = pos.unwrap_or(0);
                let f = (q as f32 + 0.5) / total as f32;
                ui.round([bar[0], bar[1], bar[0] + (bar[2] - bar[0]) * f, bar[3]], 1.0, ACCENT, ACCENT);
                let (i, install) = steps[q];
                let verb = if install { t!("Устанавливается", "Installing", ja: "インストール中", pt: "Instalando", zh: "正在安装", es: "Instalando", de: "Wird installiert", fr: "Installation en cours", tr: "Yükleniyor", tw: "正在安裝") } else { t!("Удаляется", "Removing", ja: "削除中", pt: "Removendo", zh: "正在移除", es: "Quitando", de: "Wird entfernt", fr: "Suppression", tr: "Kaldırılıyor", tw: "正在移除") };
                (format!("{verb}: {}  ({} / {total})", PLUGINS[i].name, q + 1), Some(f))
            };
            ui.text(&now_text, [X0, 160.0, X1 - 60.0, 182.0], 13.0, 400, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
            if let Some(f) = frac {
                ui.text(&format!("{}%", (f * 100.0) as u32), [X1 - 60.0, 160.0, X1, 182.0], 13.0, 600, ACCENT, DT_RIGHT | DT_SINGLELINE | DT_VCENTER);
            }
            for (k, &(i, install)) in steps.iter().enumerate() {
                let y = 216.0 + k as f32 * 30.0;
                let (glyph, gc, word) = match pos {
                    Some(q) if k < q => ("\u{E73E}", ACCENT, if install { t!("Готово", "Done", ja: "完了", pt: "Pronto", zh: "完成", es: "Listo", de: "Fertig", fr: "Terminé", tr: "Tamamlandı", tw: "完成") } else { t!("Удалён", "Removed", ja: "削除済み", pt: "Removido", zh: "已移除", es: "Quitado", de: "Entfernt", fr: "Supprimé", tr: "Kaldırıldı", tw: "已移除") }),
                    Some(q) if k == q => ("\u{E768}", ACCENT, if install { t!("Установка…", "Installing…", ja: "インストール中…", pt: "Instalando…", zh: "正在安装…", es: "Instalando…", de: "Installation läuft …", fr: "Installation…", tr: "Yükleniyor…", tw: "正在安裝…") } else { t!("Удаление…", "Removing…", ja: "削除中…", pt: "Removendo…", zh: "正在移除…", es: "Quitando…", de: "Wird entfernt …", fr: "Suppression…", tr: "Kaldırılıyor…", tw: "正在移除…") }),
                    _ => ("\u{E915}", rgb(90, 90, 90), t!("В очереди", "Queued", ja: "待機中", pt: "Na fila", zh: "已排队", es: "En cola", de: "In der Warteschlange", fr: "En attente", tr: "Sırada", tw: "已排入佇列")),
                };
                ui.text_in(glyph, [X0, y, X0 + 18.0, y + 24.0], 11.0, 700, gc, DT_LEFT | DT_SINGLELINE | DT_VCENTER, icons);
                ui.text(PLUGINS[i].name, [X0 + 26.0, y, X0 + 260.0, y + 24.0], 13.0, 400, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui.text(word, [X0 + 260.0, y, X1, y + 24.0], 12.5, 400, DIM, DT_RIGHT | DT_SINGLELINE | DT_VCENTER);
            }
            let _ = n;
        }
        _ => {
            let (msg, ok) = MSG.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let all = REMOVING_ALL.get();
            let results = RESULTS.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let c = [X0, 92.0, X0 + 44.0, 136.0];
            let col = if ok { ACCENT } else { BAD };
            ui.round(c, 22.0, col, col);
            ui.text_in(if ok { "\u{E73E}" } else { "\u{E711}" }, c, 18.0, 700, if ok { ON_ACCENT } else { rgb(255, 255, 255) }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, icons);
            let head = match (ok, all) {
                (true, true) => t!("WinRust удалён", "WinRust has been removed", ja: "WinRust を削除しました", pt: "A WinRust foi removida", zh: "WinRust 已移除", es: "WinRust se ha quitado", de: "WinRust wurde entfernt", fr: "WinRust a été désinstallé", tr: "WinRust kaldırıldı", tw: "WinRust 已移除"),
                (true, false) => t!("Установка WinRust завершена", "WinRust setup has finished", ja: "WinRust のセットアップが完了しました", pt: "A instalação da WinRust terminou", zh: "WinRust 安装已完成", es: "La instalación de WinRust ha terminado", de: "Das WinRust-Setup ist abgeschlossen", fr: "L’installation de WinRust est terminée", tr: "WinRust kurulumu tamamlandı", tw: "WinRust 安裝已完成"),
                (false, _) => t!("Готово, но не всё получилось", "Finished, but not everything worked", ja: "完了しましたが、一部失敗しました", pt: "Concluído, mas nem tudo funcionou", zh: "已完成，但有部分失败", es: "Terminó, pero no todo funcionó", de: "Abgeschlossen, aber nicht alles hat funktioniert", fr: "Terminé, mais certaines opérations ont échoué", tr: "Bitti ama bazı şeyler yolunda gitmedi", tw: "已完成，但部分項目發生問題"),
            };
            ui.text(head, [c[2] + 16.0, 92.0, X1, 118.0], 21.0, 600, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
            let r4_installed = results.iter().any(|(i, inst, err)| *inst && err.is_none() && PLUGINS[*i].name == RUST_EXPLORER);
            let arke_installed_ok = results.iter().any(|(i, inst, err)| *inst && err.is_none() && is_arke_plugin(PLUGINS[*i].name));
            let arke_failed = results.iter().any(|(i, _, err)| err.is_some() && is_arke_plugin(PLUGINS[*i].name));
            let sub = if !ok {
                t!("Ошибка указана ниже. Остальное установлено; можно вернуться к параметрам и повторить.", "The error is shown below. The rest is installed; go back to the options to try again.", ja: "エラーは下に表示されています。それ以外はインストール済みです。オプションに戻って再試行できます。", pt: "O erro aparece abaixo. O resto foi instalado; volte às opções para tentar de novo.", zh: "错误显示在下方。其余部分已安装；可以返回选项重试。", es: "El error se muestra abajo. El resto está instalado; vuelve a las opciones para intentarlo de nuevo.", de: "Der Fehler wird unten angezeigt. Der Rest ist installiert; gehen Sie zurück zu den Optionen, um es erneut zu versuchen.", fr: "L’erreur est indiquée ci-dessous. Le reste est installé ; revenez aux options pour réessayer.", tr: "Hata aşağıda. Diğerleri yüklendi; yeniden denemek için seçeneklere dön.", tw: "錯誤訊息顯示於下方。其餘項目已安裝；您可返回選項畫面重試。")
            } else if all {
                t!("Вернулись поиск Windows, стандартный диспетчер задач, панель задач и Проводник.", "Windows Search, the stock Task Manager, the taskbar and Explorer are back.", ja: "Windows 検索、標準のタスク マネージャー、タスクバー、エクスプローラーが戻りました。", pt: "A Pesquisa do Windows, o Gerenciador de Tarefas padrão, a barra de tarefas e o Explorer voltaram.", zh: "Windows 搜索、系统任务管理器、任务栏和资源管理器都已恢复。", es: "Volvieron la Búsqueda de Windows, el Administrador de tareas original, la barra de tareas y el Explorador.", de: "Die Windows-Suche, der Standard-Task-Manager, die Taskleiste und der Explorer sind wieder da.", fr: "La recherche Windows, le Gestionnaire des tâches, la barre des tâches et l’Explorateur sont restaurés.", tr: "Windows Arama, eski Görev Yöneticisi, görev çubuğu ve Explorer geri geldi.", tw: "Windows Search、系統工作管理員、工作列與檔案總管皆已還原。")
            } else if r4_installed {
                i18n::tables::extra(
                    "Components installed. Sign out and sign back in to activate Arke + rs-desktop.",
                    t!(
                        "Компоненты установлены. Выйдите из системы и войдите снова, чтобы включить Arke + rs-desktop.",
                        "Components installed. Sign out and sign back in to activate Arke + rs-desktop.",
                        ja: "コンポーネントをインストールしました。サインアウトして再サインインすると Arke + rs-desktop が有効になります。",
                        pt: "Componentes instalados. Saia e entre novamente para ativar Arke + rs-desktop.",
                        zh: "组件已安装。请注销并重新登录以启用 Arke + rs-desktop。"
                    ),
                )
            } else {
                t!("Компоненты уже работают. Перезагрузка не обязательна.", "The components are already running. No restart is needed.", ja: "コンポーネントはすでに動作しています。再起動は不要です。", pt: "Os componentes já estão funcionando. Não é preciso reiniciar.", zh: "组件已在运行，无需重启。", es: "Los componentes ya están en marcha. No hace falta reiniciar.", de: "Die Komponenten laufen bereits. Ein Neustart ist nicht nötig.", fr: "Les composants sont déjà actifs. Aucun redémarrage n’est nécessaire.", tr: "Bileşenler çalışıyor. Yeniden başlatmana gerek yok.", tw: "元件已在執行中，無須重新啟動。")
            };
            ui.text(sub, [c[2] + 16.0, 118.0, X1, 138.0], 12.5, 400, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
            if !results.is_empty() {
                ui.text(t!("Компонент", "Component", ja: "コンポーネント", pt: "Componente", zh: "组件", es: "Componente", de: "Komponente", fr: "Composant", tr: "Bileşen", tw: "元件"), [X0, 166.0, X0 + 260.0, 188.0], 12.0, 700, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui.text(t!("Состояние", "Status", ja: "状態", pt: "Status", zh: "状态", es: "Estado", fr: "État", tr: "Durum", tw: "狀態"), [X0 + 260.0, 166.0, X1, 188.0], 12.0, 700, DIM, DT_RIGHT | DT_SINGLELINE | DT_VCENTER);
                ui.shape([X0, 190.0, X1, 190.0 + hair], 0.0, argb(BORDER, 255));
            }
            let mut last_row_bottom = 196.0f32;
            for (k, (i, install, err)) in results.iter().enumerate() {
                let y = 196.0 + k as f32 * 28.0;
                if y + 26.0 > NOTE_Y {
                    break;
                }
                last_row_bottom = y + 26.0;
                let pname = PLUGINS[*i].name;
                let emphasized = pname == "topbar" || is_arke_plugin(pname);
                ui.text(pname, [X0, y, X0 + 260.0, y + 26.0], 13.0, if emphasized { 600 } else { 400 }, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                if pname == "topbar" {
                    let nw = ui.width("topbar", 13.0, 600);
                    ui.text("(MacDock Liquid Glass Dock & Menu Bar)", [X0 + nw + 8.0, y, X1 - 110.0, y + 26.0], 11.5, 400, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                } else if pname == RUST_EXPLORER {
                    let nw = ui.width(pname, 13.0, 600);
                    ui.text("(Arke v0.13.2 + rs-desktop · AGPL-3.0-only)", [X0 + nw + 8.0, y, X1 - 110.0, y + 26.0], 11.5, 400, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                } else if pname == "rust-explorer-app" {
                    let nw = ui.width(pname, 13.0, 600);
                    ui.text("(Arke v0.13.2 · AGPL-3.0-only)", [X0 + nw + 8.0, y, X1 - 110.0, y + 26.0], 11.5, 400, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                }
                let (word, c) = match err {
                    Some(_) => (t!("Ошибка", "Failed", ja: "失敗", pt: "Falhou", zh: "失败", es: "Falló", de: "Fehlgeschlagen", fr: "Échec", tr: "Başarısız", tw: "失敗"), BAD),
                    None if *install => (t!("Установлен", "Installed", ja: "インストール済み", pt: "Instalado", zh: "已安装", es: "Instalado", de: "Installiert", fr: "Installé", tr: "Yüklü", tw: "已安裝"), ACCENT),
                    None => (t!("Удалён", "Removed", ja: "削除済み", pt: "Removido", zh: "已移除", es: "Quitado", de: "Entfernt", fr: "Supprimé", tr: "Kaldırıldı", tw: "已移除"), DIM),
                };
                ui.text(word, [X0 + 260.0, y, X1, y + 26.0], 13.0, 600, c, DT_RIGHT | DT_SINGLELINE | DT_VCENTER);
            }
            // M-D6 Panel C1/C2 structured cards when space >= 180 DIP below result rows
            if ok && arke_installed_ok && last_row_bottom <= 340.0 {
                if r4_installed {
                    let card_so = [X0, 340.0, X1, 426.0];
                    ui.round(card_so, 3.0, ARKE_WARN_BG, ARKE_WARN_BORDER);
                    ui.text("SIGN OUT AND SIGN BACK IN REQUIRED (R4)", [X0 + 12.0, 348.0, X1 - 12.0, 366.0], 11.0, 700, ARKE_WARN_INK, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                    ui.text("Because ReplaceExplorer changed, perform a clean sign-out/sign-in so Windows IME candidate windows and Windows Settings activate cleanly with rs-desktop.exe.", [X0 + 12.0, 368.0, X1 - 12.0, 402.0], 11.0, 400, TEXT, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                    ui.text(r"Opt-out fallback: HKCU\Software\rs-shell\NativeDesktop = 1, then sign out/in.", [X0 + 12.0, 404.0, X1 - 12.0, 422.0], 10.5, 400, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                }
                let card_ok = [X0, 438.0, X1, 482.0];
                ui.round(card_ok, 3.0, ARKE_OK_BG, ARKE_OK_BORDER);
                ui.text(r"VERIFIED ARKE v0.13.2 · %ProgramFiles%\WinRust-Arke\arke.exe", [X0 + 12.0, 444.0, X1 - 12.0, 460.0], 10.5, 700, ARKE_OK_INK, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                ui.text("4-layer check passed (SHA-256 + .minisig + file: + version:). License bundle copied.", [X0 + 12.0, 462.0, X1 - 12.0, 478.0], 10.5, 400, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                // M-D7 Panel C inline non-blocking GPU fallback banner (`526 × 36`, `[242, 488, 768, 524]`)
                if !GPU_BANNER_DISMISSED.get() {
                    let banner = [X0, 488.0, X1, 524.0];
                    ui.round(banner, 3.0, ARKE_WARN_BG, ARKE_WARN_BORDER);
                    ui.text("Arke GPU fallback · ARKE_NO_MICA=1 / WARP", [X0 + 10.0, 492.0, X0 + 270.0, 520.0], 11.0, 600, ARKE_WARN_INK, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                    arke_dialog_button(&ui, [X0 + 276.0, 493.0, X0 + 392.0, 519.0], "Retry without Mica", 1, hot(ID_BANNER_RETRY));
                    arke_dialog_button(&ui, [X0 + 398.0, 493.0, X0 + 486.0, 519.0], "Open arke.log", 1, hot(ID_BANNER_LOG));
                    arke_dialog_button(&ui, [X0 + 492.0, 493.0, X1 - 6.0, 519.0], "×", 1, hot(ID_BANNER_DISMISS));
                }
            } else if !ok && arke_failed && last_row_bottom <= 316.0 {
                let card_err = [X0, 316.0, X1, 430.0];
                ui.round(card_err, 3.0, ARKE_ERR_BG, ARKE_ERR_BORDER);
                ui.text("ARKE VERIFICATION FAILED — ROLLED BACK SAFELY", [X0 + 12.0, 326.0, X1 - 12.0, 344.0], 11.5, 700, ARKE_ERR_INK, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui.text(r"arke-0.13.2.exe failed 4-layer SHA-256 / .minisig verification. The staging folder (%ProgramFiles%\WinRust\staging-<pid>\) was deleted before installation. Windows Explorer and existing folder bindings were NOT modified.", [X0 + 12.0, 348.0, X1 - 12.0, 420.0], 11.5, 400, TEXT, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                arke_dialog_button(&ui, [X0, 442.0, X0 + 210.0, 476.0], "Browse Companion Folder", 1, hot(ID_ARKE_OPEN_DIAG));
            }
            ui.text(&msg, [X0, NOTE_Y, X1, FOOT_Y - 8.0], 12.0, 400, if ok { DIM } else { BAD }, DT_LEFT | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS);
            button(&ui, back_box(), t!("К параметрам", "Options", ja: "オプション", pt: "Opções", zh: "选项", es: "Opciones", de: "Zu den Optionen", tr: "Seçenekler", tw: "選項"), 1, hot(ID_BACK));
            button(&ui, primary_box(), t!("Закрыть", "Close", ja: "閉じる", pt: "Fechar", zh: "关闭", es: "Cerrar", de: "Schließen", fr: "Fermer", tr: "Kapat", tw: "關閉"), 0, hot(ID_MAIN));
        }
    }

    // confirmation dialog over the dimmed window (`M-D6` Panel A1 / A2)
    let dialog = DIALOG.with_borrow(|d| d.as_ref().map(|d| (d.title.clone(), d.text.clone(), d.ok.clone(), d.danger, d.arke_mode)));
    if let Some((title, text, ok_label, danger, arke_mode)) = dialog {
        ui.shape([0.0, 0.0, w, WIN_H + 1.0], 0.0, argb(0, 160));
        let (d, cancel, okb) = dialog_boxes(w);
        ui.round(d, 4.0, PANEL, BORDER);
        ui.shape([d[0], d[1], d[2], d[1] + 3.0], 0.0, argb(if danger { BAD } else { ACCENT }, 255));
        let title_right = if arke_mode != ArkeConfirmMode::None {
            let bw = draw_arke_license_badge(&ui, d[2] - 24.0, d[1] + 35.0);
            d[2] - 24.0 - bw - 8.0
        } else {
            d[2] - 24.0
        };
        ui.text(&title, [d[0] + 24.0, d[1] + 22.0, title_right, d[1] + 50.0], 16.0, 600, TEXT, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        match arke_mode {
            ArkeConfirmMode::AppR3 => {
                ui.text(r"Installs Koimsurai/Arke v0.13.2 as a standalone file manager in %ProgramFiles%\WinRust-Arke\arke.exe with an 'Arke' Start menu shortcut. Windows Explorer, the taskbar, and folder defaults stay unchanged. No topbar is needed.", [d[0] + 24.0, d[1] + 60.0, d[2] - 24.0, d[1] + 148.0], 12.0, 400, DIM, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                let c_lic = [d[0] + 24.0, d[1] + 160.0, d[2] - 24.0, d[1] + 220.0];
                ui.round(c_lic, 3.0, ARKE_BADGE_BG, ARKE_BADGE_BORDER);
                ui.text("LICENSE & OFFICIAL SOURCE (MERE AGGREGATE)", [c_lic[0] + 10.0, c_lic[1] + 6.0, c_lic[2] - 10.0, c_lic[1] + 22.0], 10.5, 700, ARKE_BADGE_INK, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui.text("Arke is AGPL-3.0-only (separate from WinRust's MIT OR Apache-2.0). Official source: github.com/Koimsurai/Arke/releases (or verified companion).", [c_lic[0] + 10.0, c_lic[1] + 24.0, c_lic[2] - 10.0, c_lic[3] - 6.0], 11.0, 400, TEXT, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                let c_smart = [d[0] + 24.0, d[1] + 232.0, d[2] - 24.0, d[1] + 320.0];
                ui.round(c_smart, 3.0, ARKE_INFO_BG, ARKE_INFO_BORDER);
                ui.text("VERIFICATION & SMARTSCREEN NOTE (D2)", [c_smart[0] + 10.0, c_smart[1] + 6.0, c_smart[2] - 10.0, c_smart[1] + 22.0], 10.5, 700, ARKE_INFO_INK, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui.text("WinRust verifies SHA-256 + .minisig (Ed25519 / BLAKE2b-512) before install. The official binary is unsigned (no Authenticode); Windows SmartScreen may appear on first run. Avoid arke-explorer.com & github.com/arke-file-explorer.", [c_smart[0] + 10.0, c_smart[1] + 24.0, c_smart[2] - 10.0, c_smart[3] - 6.0], 11.0, 400, TEXT, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
            }
            ArkeConfirmMode::ShellR4 => {
                ui.text("Windows Explorer is DISABLED as the shell. Koimsurai/Arke v0.13.2 handles folders, Win+E, and Recycle Bin; rs-desktop.exe (MIT OR Apache-2.0) draws wallpaper, desktop icons, Alt+F4, and --settings. Requires topbar.", [d[0] + 24.0, d[1] + 60.0, d[2] - 24.0, d[1] + 126.0], 11.5, 400, DIM, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                let c_so = [d[0] + 24.0, d[1] + 136.0, d[2] - 24.0, d[1] + 180.0];
                ui.round(c_so, 3.0, ARKE_WARN_BG, ARKE_WARN_BORDER);
                ui.text("SIGN-OUT / SIGN-IN REQUIRED (ReplaceExplorer / NativeDesktop)", [c_so[0] + 10.0, c_so[1] + 4.0, c_so[2] - 10.0, c_so[1] + 20.0], 10.5, 700, ARKE_WARN_INK, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                ui.text("Sign out and sign back in after applying to avoid IME or Settings issues.", [c_so[0] + 10.0, c_so[1] + 20.0, c_so[2] - 10.0, c_so[3] - 4.0], 11.0, 400, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                let c_sec = [d[0] + 24.0, d[1] + 190.0, d[2] - 24.0, d[1] + 276.0];
                ui.round(c_sec, 3.0, ARKE_INFO_BG, ARKE_INFO_BORDER);
                ui.text("LICENSE, SOURCE & SECURITY (AGPL-3.0-only · UNSIGNED)", [c_sec[0] + 10.0, c_sec[1] + 5.0, c_sec[2] - 10.0, c_sec[1] + 21.0], 10.5, 700, ARKE_INFO_INK, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                ui.text("Arke is AGPL-3.0-only (separate from WinRust's MIT OR Apache-2.0). Fetched only from github.com/Koimsurai/Arke/releases (or verified companion) via SHA-256 + .minisig. Binary is unsigned (SmartScreen may appear). Never use arke-explorer.com or github.com/arke-file-explorer.", [c_sec[0] + 10.0, c_sec[1] + 22.0, c_sec[2] - 10.0, c_sec[3] - 4.0], 10.5, 400, TEXT, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                ui.text("Recovery: Ctrl+Alt+Del > Task Manager > Run new task > explorer.exe, then uninstall. InventorySvc disabled, DoSvc manual, svchost merged (reverted on uninstall).", [d[0] + 24.0, d[1] + 286.0, d[2] - 24.0, cancel[1] - 10.0], 11.0, 400, DIM, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
            }
            ArkeConfirmMode::None => {
                ui.text(&text, [d[0] + 24.0, d[1] + 60.0, d[2] - 24.0, cancel[1] - 14.0], 12.5, 400, DIM, DT_LEFT | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS);
            }
        }
        button(&ui, cancel, t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消"), 1, hot(ID_CANCEL));
        button(&ui, okb, &ok_label, if danger { 2 } else { 0 }, hot(ID_OK));
        if FOCUS_ID.get() == Some(ID_CANCEL) {
            draw_focus_ring(&ui, cancel, 3.0);
        } else if FOCUS_ID.get() == Some(ID_OK) {
            draw_focus_ring(&ui, okb, 3.0);
        }
    }

    // M-D7 dialogs (A1 GPU Fallback, B1 Integrity Error, B2 Offline Missing)
    if let Some(ak) = ARKE_DIALOG.get() {
        ui.shape([0.0, 0.0, w, WIN_H + 1.0], 0.0, argb(0, 160));
        let (d, cta1, cta2, cta3) = arke_dialog_cta_boxes(w, ak);
        ui.round(d, 4.0, PANEL, BORDER);
        match ak {
            ArkeDialogKind::GpuFallback => {
                ui.shape([d[0], d[1], d[2], d[1] + 3.0], 0.0, argb(ARKE_WARN_INK, 255));
                ui.text(i18n::tables::extra("Arke graphics fallback", "Arke graphics fallback"), [d[0] + 24.0, d[1] + 22.0, d[0] + 354.0, d[1] + 50.0], 16.0, 600, TEXT, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                let chip = [d[0] + 368.0, d[1] + 27.0, d[0] + 496.0, d[1] + 45.0];
                ui.round(chip, 9.0, ARKE_WARN_BG, ARKE_WARN_BORDER);
                ui.text("GPUI 0.3.14 · M2–M4", chip, 10.0, 600, ARKE_WARN_INK, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                ui.text("Arke could not render cleanly on the active Direct3D 11 adapter (for example VirtualBox VBoxSVGA with 256 MB VRAM or a driver rejecting Mica / DComp).", [d[0] + 24.0, d[1] + 56.0, d[2] - 24.0, d[1] + 90.0], 11.0, 400, DIM, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                let m3 = [d[0] + 24.0, d[1] + 96.0, d[2] - 24.0, d[1] + 152.0];
                ui.round(m3, 3.0, ARKE_WARN_BG, ARKE_WARN_BORDER);
                ui.text("M3 — RECOMMENDED: RETRY WITH ARKE_NO_MICA=1", [m3[0] + 10.0, m3[1] + 5.0, m3[2] - 10.0, m3[1] + 21.0], 10.5, 700, ARKE_WARN_INK, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui.text("Fixes blank, black, or flickering windows caused by Windows 11 Mica / DirectComposition swap chains while keeping hardware acceleration.", [m3[0] + 10.0, m3[1] + 21.0, m3[2] - 10.0, m3[3] - 3.0], 10.0, 400, TEXT, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                let m2 = [d[0] + 24.0, d[1] + 160.0, d[2] - 24.0, d[1] + 226.0];
                ui.round(m2, 3.0, ARKE_INFO_BG, ARKE_INFO_BORDER);
                ui.text("M2 — AUTOMATIC IMPLICIT WARP FALLBACK", [m2[0] + 10.0, m2[1] + 5.0, m2[2] - 10.0, m2[1] + 21.0], 10.5, 700, ARKE_INFO_INK, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui.text("If adapter 0 rejects D3D11 FL 10_1+ or StructuredBuffer, GPUI automatically falls back to Microsoft Basic Render Driver (WARP, software). Note: Arke has no built-in ARKE_FORCE_WARP env var; scrolling may be slower under WARP.", [m2[0] + 10.0, m2[1] + 21.0, m2[2] - 10.0, m2[3] - 3.0], 10.0, 400, TEXT, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                let m4 = [d[0] + 24.0, d[1] + 234.0, d[2] - 24.0, d[1] + 300.0];
                ui.round(m4, 3.0, BG, BORDER);
                ui.text("M4 — IF STILL BLANK OR DXGI_ERROR_DEVICE_REMOVED", [m4[0] + 10.0, m4[1] + 5.0, m4[2] - 10.0, m4[1] + 21.0], 10.5, 700, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui.text("1. Open dxcpl.exe, add arke.exe to Scope List, and check Force WARP. 2. Or in VirtualBox, disable 3D acceleration (3D acceleration off / --accelerate3d off) to force software WARP rendering.", [m4[0] + 10.0, m4[1] + 21.0, m4[2] - 10.0, m4[3] - 3.0], 10.0, 400, DIM, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                let logc = [d[0] + 24.0, d[1] + 308.0, d[2] - 24.0, d[1] + 366.0];
                ui.round(logc, 3.0, BG, BORDER);
                ui.text(r"DIAGNOSTIC LOG: %LOCALAPPDATA%\Arke\arke.log", [logc[0] + 10.0, logc[1] + 6.0, logc[2] - 10.0, logc[1] + 24.0], 10.5, 700, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                ui.text("Optional verbose trace: set RUST_LOG=gpui_windows=debug before launch.", [logc[0] + 10.0, logc[1] + 26.0, logc[2] - 10.0, logc[3] - 6.0], 10.5, 400, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                arke_dialog_button(&ui, cta1, i18n::tables::extra("Open Official Release", "Open Official Release"), 1, hot(ID_ARKE_CTA1));
                arke_dialog_button(&ui, cta2, i18n::tables::extra("Open arke.log", "Open arke.log"), 1, hot(ID_ARKE_CTA2));
                arke_dialog_button(&ui, cta3, i18n::tables::extra("Retry without Mica", "Retry without Mica"), 0, hot(ID_ARKE_CTA3));
            }
            ArkeDialogKind::IntegrityError => {
                ui.shape([d[0], d[1], d[2], d[1] + 3.0], 0.0, argb(BAD, 255));
                ui.text(i18n::tables::extra("Arke verification failed", "Arke verification failed"), [d[0] + 24.0, d[1] + 22.0, d[0] + 340.0, d[1] + 50.0], 16.0, 600, TEXT, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                let chip = [d[0] + 348.0, d[1] + 27.0, d[0] + 496.0, d[1] + 45.0];
                ui.round(chip, 9.0, ARKE_ERR_BG, ARKE_ERR_BORDER);
                ui.text("BLOCKED · NOT INSTALLED", chip, 9.5, 700, ARKE_ERR_INK, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                // Normal error text on PANEL `#282828` MUST use `BAD_TEXT_PANEL` (`#FF6961`, `5.23:1`)
                ui.text("Security check blocked installation of arke-0.13.2.exe.", [d[0] + 24.0, d[1] + 58.0, d[2] - 24.0, d[1] + 74.0], 12.0, 600, BAD_TEXT_PANEL, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                ui.text("The downloaded or local file did not match the pinned official digest or Koimsurai Minisign signature. It may be corrupted, tampered, or unofficial.", [d[0] + 24.0, d[1] + 78.0, d[2] - 24.0, d[1] + 108.0], 11.0, 400, DIM, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                let box4 = [d[0] + 24.0, d[1] + 114.0, d[2] - 24.0, d[1] + 248.0];
                ui.round(box4, 3.0, BG, BORDER);
                let rep = last_verify_report();
                let layers = [
                    ("1. Pinned SHA-256 (b502eac7…)", rep.as_ref().is_some_and(|r| r.sha256_ok)),
                    ("2. Minisign Ed25519 / BLAKE2b-512 (allow_legacy=false)", rep.as_ref().is_some_and(|r| r.minisig_ok)),
                    ("3. Trusted comment file:arke-0.13.2.exe", rep.as_ref().is_some_and(|r| r.file_ok)),
                    ("4. Trusted comment version:0.13.2", rep.as_ref().is_some_and(|r| r.version_ok)),
                ];
                for (idx, (lbl, pass)) in layers.iter().enumerate() {
                    let ly = box4[1] + 14.0 + idx as f32 * 28.0;
                    ui.text(lbl, [box4[0] + 12.0, ly, box4[2] - 78.0, ly + 22.0], 11.0, 400, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                    let pill = [box4[2] - 68.0, ly + 2.0, box4[2] - 12.0, ly + 20.0];
                    if *pass {
                        ui.round(pill, 9.0, ARKE_OK_BG, ARKE_OK_BORDER);
                        ui.text("PASS", pill, 10.0, 700, ARKE_OK_INK, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                    } else {
                        ui.round(pill, 9.0, ARKE_ERR_BG, ARKE_ERR_BORDER);
                        ui.text("FAIL", pill, 10.0, 700, ARKE_ERR_INK, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                    }
                }
                let safe_c = [d[0] + 24.0, d[1] + 258.0, d[2] - 24.0, d[1] + 314.0];
                ui.round(safe_c, 3.0, ARKE_OK_BG, ARKE_OK_BORDER);
                ui.text("NO CHANGES MADE TO YOUR SYSTEM", [safe_c[0] + 10.0, safe_c[1] + 5.0, safe_c[2] - 10.0, safe_c[1] + 21.0], 10.5, 700, ARKE_OK_INK, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui.text(r"Deleted staging folder %ProgramFiles%\WinRust\staging-<pid>\ without executing the file. Windows Explorer and folder bindings stay untouched.", [safe_c[0] + 10.0, safe_c[1] + 22.0, safe_c[2] - 10.0, safe_c[3] - 4.0], 10.5, 400, TEXT, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                let clone_c = [d[0] + 24.0, d[1] + 323.0, d[2] - 24.0, d[1] + 369.0];
                ui.round(clone_c, 3.0, ARKE_ERR_BG, ARKE_ERR_BORDER);
                ui.text("ONLY USE: github.com/Koimsurai/Arke/releases", [clone_c[0] + 10.0, clone_c[1] + 5.0, clone_c[2] - 10.0, clone_c[1] + 21.0], 10.5, 700, ARKE_ERR_INK, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui.text("Blocked fake sites: arke-explorer.com and github.com/arke-file-explorer.", [clone_c[0] + 10.0, clone_c[1] + 22.0, clone_c[2] - 10.0, clone_c[3] - 4.0], 10.5, 400, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                arke_dialog_button(&ui, cta1, i18n::tables::extra("Keep Windows Explorer", "Keep Windows Explorer"), 1, hot(ID_ARKE_CTA1));
                arke_dialog_button(&ui, cta2, i18n::tables::extra("Browse Companion Folder", "Browse Companion Folder"), 1, hot(ID_ARKE_CTA2));
                arke_dialog_button(&ui, cta3, i18n::tables::extra("Retry", "Retry"), 0, hot(ID_ARKE_CTA3));
            }
            ArkeDialogKind::OfflineMissing => {
                ui.shape([d[0], d[1], d[2], d[1] + 3.0], 0.0, argb(ARKE_WARN_INK, 255));
                ui.text(i18n::tables::extra("Arke package not found", "Arke package not found"), [d[0] + 24.0, d[1] + 22.0, d[0] + 364.0, d[1] + 50.0], 16.0, 600, TEXT, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                let chip = [d[0] + 376.0, d[1] + 27.0, d[0] + 496.0, d[1] + 45.0];
                ui.round(chip, 9.0, ARKE_WARN_BG, ARKE_WARN_BORDER);
                ui.text("MISSING PAYLOAD", chip, 10.0, 700, ARKE_WARN_INK, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                ui.text("WinRust could not reach GitHub Releases or find the Arke v0.13.2 files. Because Arke is AGPL-3.0-only (56,566,272 B), it is not embedded inside plugin-launcher.exe. Connect to the internet or pick a companion folder.", [d[0] + 24.0, d[1] + 58.0, d[2] - 24.0, d[1] + 106.0], 11.0, 400, DIM, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                let files_c = [d[0] + 24.0, d[1] + 114.0, d[2] - 24.0, d[1] + 220.0];
                ui.round(files_c, 3.0, BG, BORDER);
                ui.text("REQUIRED COMPANION FILES", [files_c[0] + 10.0, files_c[1] + 6.0, files_c[2] - 10.0, files_c[1] + 22.0], 10.5, 700, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui.text("• arke-0.13.2.exe (56,566,272 B · SHA-256 b502eac7…)\n• arke-0.13.2.exe.minisig (284 B · Ed25519 / BLAKE2b-512)\n• LICENSE, NOTICE, THIRD_PARTY_NOTICES.md, THIRD_PARTY_LICENSES.md, SOURCE_OFFER.txt", [files_c[0] + 10.0, files_c[1] + 26.0, files_c[2] - 10.0, files_c[3] - 6.0], 10.5, 400, DIM, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                let steps_c = [d[0] + 24.0, d[1] + 230.0, d[2] - 24.0, d[1] + 326.0];
                ui.round(steps_c, 3.0, ARKE_INFO_BG, ARKE_INFO_BORDER);
                ui.text("HOW TO INSTALL OFFLINE (SEC-03 SAFE)", [steps_c[0] + 10.0, steps_c[1] + 6.0, steps_c[2] - 10.0, steps_c[1] + 22.0], 10.5, 700, ARKE_INFO_INK, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui.text(r"1. Download arke-0.13.2.exe and arke-0.13.2.exe.minisig from github.com/Koimsurai/Arke/releases/tag/v0.13.2 (never clone sites). 2. Click Browse Companion Folder. WinRust copies files to admin-only staging and runs all 4 checks before moving to %ProgramFiles%\WinRust-Arke\.", [steps_c[0] + 10.0, steps_c[1] + 24.0, steps_c[2] - 10.0, steps_c[3] - 6.0], 10.5, 400, TEXT, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                ui.text("Offline distribution bundles must also keep LICENSE, NOTICE, THIRD_PARTY_* and SOURCE_OFFER.txt (AGPL-3.0-only §6 / LIC-07, LIC-08).", [d[0] + 24.0, d[1] + 334.0, d[2] - 24.0, d[1] + 372.0], 10.5, 400, DIM, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
                arke_dialog_button(&ui, cta1, i18n::tables::extra("Keep Windows Explorer", "Keep Windows Explorer"), 1, hot(ID_ARKE_CTA1));
                arke_dialog_button(&ui, cta2, i18n::tables::extra("Browse Companion Folder", "Browse Companion Folder"), 1, hot(ID_ARKE_CTA2));
                arke_dialog_button(&ui, cta3, i18n::tables::extra("Retry", "Retry"), 0, hot(ID_ARKE_CTA3));
            }
        }
        for (cid, cbox) in [(ID_ARKE_CTA1, cta1), (ID_ARKE_CTA2, cta2), (ID_ARKE_CTA3, cta3)] {
            if FOCUS_ID.get() == Some(cid) {
                draw_focus_ring(&ui, cbox, 3.0);
            }
        }
    }

    // settings panel of a plugin (topbar: OneDrive switch, which shell)
    if let Some(i) = SETTINGS.get() {
        ui.shape([0.0, 0.0, w, WIN_H + 1.0], 0.0, argb(0, 160));
        let (d, _, closeb) = dialog_boxes(w);
        ui.round(d, 4.0, PANEL, BORDER);
        ui.shape([d[0], d[1], d[2], d[1] + 3.0], 0.0, argb(ACCENT, 255));
        ui.text(&tf!("Настройки {}", "{} settings", ja: "{} の設定", pt: "Configurações de {}", zh: "{} 设置", es: "Configuración de {}", de: "{}-Einstellungen", fr: "Paramètres de {}", tr: "{} ayarları", tw: "{} 設定", PLUGINS[i].name), [d[0] + 24.0, d[1] + 22.0, d[2] - 24.0, d[1] + 50.0], 16.0, 600, TEXT, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        let group = [d[0] + 24.0, d[1] + 72.0, d[2] - 24.0, d[1] + 72.0 + 128.0];
        let inner = rgb(56, 56, 56);
        ui.round(group, 3.0, inner, inner);
        ui.shape([group[0] + 16.0, group[1] + 64.0, group[2], group[1] + 64.0 + hair], 0.0, argb(rgb(72, 72, 74), 255));
        let rows = [
            (t!("Скрыть значок OneDrive", "Hide the OneDrive icon", ja: "OneDrive アイコンを隠す", pt: "Ocultar o ícone do OneDrive", zh: "隐藏 OneDrive 图标", es: "Ocultar el ícono de OneDrive", de: "OneDrive-Symbol ausblenden", fr: "Masquer l’icône OneDrive", tr: "OneDrive simgesini gizle", tw: "隱藏 OneDrive 圖示"), t!("Синхронизация продолжает работать", "Sync keeps working", ja: "同期は引き続き動作します", pt: "A sincronização continua funcionando", zh: "同步功能仍可正常使用", es: "La sincronización sigue funcionando", de: "Die Synchronisierung läuft weiter", fr: "La synchronisation continue de fonctionner", tr: "Eşitleme çalışmaya devam eder", tw: "同步處理功能仍可正常運作"), od_hidden(), switch_box(w)),
            (t!("Заменить Проводник", "Replace Explorer", ja: "エクスプローラーを置き換える", pt: "Substituir o Explorer", zh: "替换资源管理器", es: "Reemplazar el Explorador", de: "Explorer ersetzen", fr: "Remplacer l’Explorateur", tr: "Explorer'ın yerini al", tw: "替換檔案總管"), t!("Arke + rs-desktop станут оболочкой (выход/вход)", "Arke + rs-desktop become the shell (sign out/in)", ja: "Arke + rs-desktop がシェルになります (サインアウト/再サインイン)", pt: "Arke + rs-desktop viram o shell (sair/entrar)", zh: "Arke + rs-desktop 将成为外壳（需注销重登）", es: "Arke + rs-desktop serán el shell (cerrar/iniciar sesión)", de: "Arke + rs-desktop werden zur Shell (Ab-/Anmelden)", fr: "Arke + rs-desktop deviennent le shell (déconnexion/reconnexion)", tr: "Arke + rs-desktop sistem kabuğu olur (oturumu kapat/aç)", tw: "Arke + rs-desktop 將成為殼層（需登出重登）"), explorer_idx().is_some_and(|e| SELECTED[e].load(Relaxed)), shell_switch_box(w)),
        ];
        for (k, (name, note, on, sw)) in rows.into_iter().enumerate() {
            let t = group[1] + k as f32 * 64.0;
            ui.text(name, [group[0] + 16.0, t + 12.0, sw[0] - 12.0, t + 32.0], 14.0, 500, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
            ui.text(note, [group[0] + 16.0, t + 32.0, sw[0] - 12.0, t + 52.0], 12.0, 400, SUB_INNER, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
            switch(&ui, sw, on, false);
        }
        let bar_ready = topbar_settings_ready();
        let cfg_caption = i18n::tables::extra(
            "MacDock configuration",
            t!("Настройка MacDock", "MacDock configuration", ja: "MacDock の設定", pt: "Configuração do MacDock", zh: "MacDock 配置"),
        );
        ui.text(cfg_caption, [d[0] + 24.0, d[1] + 216.0, d[2] - 24.0, d[1] + 236.0], 12.0, 700, DIM, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        let macdock_label = i18n::tables::extra(
            "Open MacDock Settings…",
            t!("Открыть настройки MacDock…", "Open MacDock Settings…", ja: "MacDock 設定を開く…", pt: "Abrir Configurações do MacDock…", zh: "打开 MacDock 设置…"),
        );
        let macdock_upper = macdock_label.to_uppercase();
        let macdock_box = open_macdock_box_for_width(w, ui.width(&macdock_upper, 12.0, 600));
        OPEN_MACDOCK_RECT.set(macdock_box);
        button_sized(&ui, macdock_box, macdock_label, if bar_ready { 1 } else { 3 }, bar_ready && hot(ID_OPEN_MACDOCK), 12.0);
        let macdock_helper = i18n::tables::extra(
            "Opens Liquid Glass, Dock size, Menu Bar & Spotlight hotkey settings via topbar.exe --settings. Disabled until topbar is installed.",
            t!(
                "Открывает настройки Liquid Glass, размера дока, строки меню и горячей клавиши Spotlight через topbar.exe --settings. Недоступно до установки topbar.",
                "Opens Liquid Glass, Dock size, Menu Bar & Spotlight hotkey settings via topbar.exe --settings. Disabled until topbar is installed.",
                ja: "topbar.exe --settings から Liquid Glass、ドックサイズ、メニューバー、Spotlight ホットキーを設定します。topbar 導入前は利用できません。",
                pt: "Abre as configurações de Liquid Glass, tamanho do Dock, Barra de Menus e atalho do Spotlight via topbar.exe --settings. Desativado até o topbar ser instalado.",
                zh: "通过 topbar.exe --settings 打开 Liquid Glass、程序坞大小、菜单栏和 Spotlight 快捷键设置。安装 topbar 前不可用。"
            ),
        );
        ui.text(macdock_helper, [d[0] + 24.0, d[1] + 284.0, d[2] - 24.0, d[1] + 329.0], 12.0, 400, DIM, DT_LEFT | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS);
        button(&ui, closeb, t!("Готово", "Done", ja: "完了", pt: "Concluído", zh: "完成", es: "Listo", de: "Fertig", fr: "Terminé", tr: "Tamamlandı", tw: "完成"), 0, hot(ID_CANCEL));
    }

    GdipDeleteGraphics(g);
    BitBlt(hdc, 0, 0, cw, ch, mem, 0, 0, SRCCOPY);
    SelectObject(mem, ob);
    DeleteObject(bmp);
    DeleteDC(mem);
    EndPaint(hwnd, &ps);
}

// Window event loop & hit-testing

/// What a confirmed dialog runs.
#[derive(Clone, Copy)]
pub(crate) enum Act {
    InstallAll,
    Rollback,
}
pub(crate) struct Dialog {
    title: String,
    text: String,
    ok: String,
    danger: bool,
    act: Act,
    arke_mode: ArkeConfirmMode,
}
thread_local! { pub(crate) static DIALOG: std::cell::RefCell<Option<Dialog>> = const { std::cell::RefCell::new(None) }; }

/// Clickable thing under the cursor (ID_*). While a panel is up only its buttons count; while a job runs nothing does.
pub(crate) unsafe fn hit(hwnd: HWND, lp: isize) -> Option<usize> {
    let (x, y) = ((lp & 0xFFFF) as i16 as f32, ((lp >> 16) & 0xFFFF) as i16 as f32);
    let mut rc: RECT = zeroed();
    let s = scale();
    GetClientRect(hwnd, &mut rc);
    let w = rc.right as f32 / s;
    let inside = |b: Box4| x >= b[0] * s && x <= b[2] * s && y >= b[1] * s && y <= b[3] * s;
    if let Some(ak) = ARKE_DIALOG.get() {
        let (_, cta1, cta2, cta3) = arke_dialog_cta_boxes(w, ak);
        return if inside(cta1) {
            Some(ID_ARKE_CTA1)
        } else if inside(cta2) {
            Some(ID_ARKE_CTA2)
        } else if inside(cta3) {
            Some(ID_ARKE_CTA3)
        } else {
            None
        };
    }
    if SETTINGS.get().is_some() {
        let (_, _, closeb) = dialog_boxes(w);
        let bar_ready = topbar_settings_ready();
        return if inside(switch_box(w)) {
            Some(ID_SWITCH)
        } else if inside(shell_switch_box(w)) {
            Some(ID_SHELL)
        } else if bar_ready && inside(OPEN_MACDOCK_RECT.get()) {
            Some(ID_OPEN_MACDOCK)
        } else if inside(closeb) {
            Some(ID_CANCEL)
        } else {
            None
        };
    }
    if DIALOG.with_borrow(|d| d.is_some()) {
        let (_, cancel, ok) = dialog_boxes(w);
        return if inside(ok) { Some(ID_OK) } else if inside(cancel) { Some(ID_CANCEL) } else { None };
    }
    if BUSY.load(Relaxed) {
        return None;
    }
    if inside(lang_box(w)) {
        return Some(ID_LANG);
    }
    if update::NEWER.lock().unwrap_or_else(|e| e.into_inner()).is_some() && inside(update_box(w)) {
        return Some(ID_UPDATE);
    }
    let n_inst = rows().any(|i| INSTALLED[i].load(Relaxed));
    match PAGE.get() {
        0 => {
            for (k, &id) in MODE_CARDS.iter().enumerate() {
                if inside(card_box(k)) {
                    return Some(id);
                }
            }
            if n_inst && inside(rollback_box(w)) {
                return Some(ID_ROLLBACK);
            }
            if !n_inst && inside(try_box()) {
                return Some(ID_TRY);
            }
            inside(primary_box()).then_some(ID_MAIN)
        }
        1 => {
            if gear_box(w).is_some_and(|(_, b)| inside(b)) {
                return Some(ID_GEAR);
            }
            if inside(all_box(w)) {
                return Some(ID_ALL);
            }
            if let Some(i) = rows().enumerate().find_map(|(k, i)| inside(row_box(k, w)).then_some(i)) {
                return Some(ID_CHECK + i);
            }
            if inside(back_box()) {
                return Some(ID_BACK);
            }
            (inside(primary_box()) && !(diff() == (vec![], vec![]) && !n_inst)).then_some(ID_MAIN)
        }
        3 => {
            let results = RESULTS.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let ok = MSG.lock().unwrap_or_else(|e| e.into_inner()).1;
            let arke_ok = results.iter().any(|(i, inst, err)| *inst && err.is_none() && is_arke_plugin(PLUGINS[*i].name));
            let arke_failed = results.iter().any(|(i, _, err)| err.is_some() && is_arke_plugin(PLUGINS[*i].name));
            if ok && arke_ok && !GPU_BANNER_DISMISSED.get() {
                if inside([X0 + 276.0, 493.0, X0 + 392.0, 519.0]) {
                    return Some(ID_BANNER_RETRY);
                }
                if inside([X0 + 398.0, 493.0, X0 + 486.0, 519.0]) {
                    return Some(ID_BANNER_LOG);
                }
                if inside([X0 + 492.0, 493.0, X1 - 6.0, 519.0]) {
                    return Some(ID_BANNER_DISMISS);
                }
            }
            if !ok && arke_failed && inside([X0, 442.0, X0 + 210.0, 476.0]) {
                return Some(ID_ARKE_OPEN_DIAG);
            }
            if inside(back_box()) {
                return Some(ID_BACK);
            }
            inside(primary_box()).then_some(ID_MAIN)
        }
        _ => None,
    }
}

/// Runs `job` off the UI thread; its Ok/Err text becomes the status line and the done page follows. `which` = plugin
/// index, n = rollback.
pub(crate) fn start(hwnd: HWND, which: usize, job: impl FnOnce() -> Result<String, String> + Send + 'static) {
    JOB.store(which, Relaxed);
    BUSY.store(true, Relaxed);
    REMOVING_ALL.set(which == PLUGINS.len());
    RESULTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    MSG.lock().unwrap_or_else(|e| e.into_inner()).0.clear();
    HOVER.set(None);
    PAGE.set(2);
    unsafe {
        SetTimer(hwnd, 1, 40, None); // the progress page animates while it waits
        InvalidateRect(hwnd, null(), 0);
    }
    let h = hwnd as isize;
    thread::spawn(move || {
        *MSG.lock().unwrap_or_else(|e| e.into_inner()) = match job() {
            Ok(m) => (m, true),
            Err(e) => (tf!("Ошибка: {e}", "Error: {e}", ja: "エラー: {e}", pt: "Erro: {e}", zh: "错误：{e}", de: "Fehler: {e}", fr: "Erreur : {e}", tr: "Hata: {e}", tw: "錯誤：{e}"), false),
        };
        refresh();
        BUSY.store(false, Relaxed);
        unsafe { PostMessageW(h as HWND, WM_DONE, 0, 0) };
    });
}

/// The job ended (WM_DONE): the done page.
pub(crate) unsafe fn finished(hwnd: HWND) {
    KillTimer(hwnd, 1);
    PAGE.set(3);
    GPU_BANNER_DISMISSED.set(false);
    // Surface M-D7 integrity/offline dialog automatically when an Arke install fails
    let arke_err = RESULTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find_map(|(i, inst, err)| (*inst && is_arke_plugin(PLUGINS[*i].name)).then_some(err.as_ref()).flatten().cloned());
    if let Some(e) = arke_err {
        let lower = e.to_ascii_lowercase();
        if lower.contains("missing") || lower.contains("not found") || lower.contains("download") {
            ARKE_DIALOG.set(Some(ArkeDialogKind::OfflineMissing));
        } else if lower.contains("verification") || lower.contains("minisig") || lower.contains("sha-256") || lower.contains("tamper") || lower.contains("impersonat") {
            ARKE_DIALOG.set(Some(ArkeDialogKind::IntegrityError));
        }
    }
    InvalidateRect(hwnd, null(), 0);
}

/// The button's job: removes what was unticked, installs what was ticked, nothing else. With no change it updates the
/// installed components from this installer (not the extras: purge would run again). A failed step does not stop the
/// others; the failures are listed at the end. `h` = window to repaint between steps.
pub(crate) fn apply(h: isize) -> Result<String, String> {
    let (rm, add) = diff();
    let update = rm.is_empty() && add.is_empty();
    let steps: Vec<(usize, bool)> = if update {
        ready().filter(|&i| INSTALLED[i].load(Relaxed)).map(|i| (i, true)).collect()
    } else {
        // removals in reverse install order: rust-explorer before topbar, else rs-shell restarts the bar or starts an Explorer that never becomes the shell (#324)
        rm.iter().rev().map(|&i| (i, false)).chain(add.iter().map(|&i| (i, true))).collect()
    };
    apply_steps(h, steps, update)
}

fn apply_steps(h: isize, steps: Vec<(usize, bool)>, update: bool) -> Result<String, String> {
    *STEPS.lock().unwrap_or_else(|e| e.into_inner()) = steps.clone();
    let (mut added, mut removed, mut failed, mut warned) = (Vec::new(), Vec::new(), Vec::new(), false);
    for (i, install) in steps {
        JOB.store(i, Relaxed);
        unsafe { InvalidateRect(h as HWND, null(), 0) };
        let r = if install { install_plugin(i) } else { uninstall_plugin(i) };
        match r {
            Ok(_) => {
                warned |= !WARN.lock().unwrap_or_else(|e| e.into_inner()).is_empty(); // each step clears the list first
                if install { added.push(PLUGINS[i].name) } else { removed.push(PLUGINS[i].name) }
                RESULTS.lock().unwrap_or_else(|e| e.into_inner()).push((i, install, None));
            }
            Err(e) => {
                failed.push(format!("{}: {e}", PLUGINS[i].name));
                RESULTS.lock().unwrap_or_else(|e| e.into_inner()).push((i, install, Some(e)));
            }
        }
        refresh();
    }
    STEPS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let mut done = vec![];
    if !added.is_empty() {
        done.push(format!("{} {}", if update { t!("Обновлено:", "Updated:", ja: "更新:", pt: "Atualizados:", zh: "已更新：", es: "Actualizado:", de: "Aktualisiert:", fr: "Mis à jour :", tr: "Güncellendi:", tw: "已更新：") } else { t!("Установлено:", "Installed:", ja: "インストール:", pt: "Instalados:", zh: "已安装：", es: "Instalado:", de: "Installiert:", fr: "Installé :", tr: "Yüklendi:", tw: "已安裝：") }, added.join(", ")));
    }
    if !removed.is_empty() {
        done.push(format!("{} {}", t!("Удалено:", "Removed:", ja: "削除:", pt: "Removidos:", zh: "已移除：", es: "Quitado:", de: "Entfernt:", fr: "Supprimé :", tr: "Kaldırıldı:", tw: "已移除："), removed.join(", ")));
    }
    let done = done.join(". ");
    if !failed.is_empty() {
        return Err(format!("{}.{}", failed.join("; "), if done.is_empty() { String::new() } else { format!(" {done}.") }));
    }
    let note = if warned { t!(" Есть предупреждения (см. %ProgramData%\\plugin-launcher\\install.log).", " There are warnings (see %ProgramData%\\plugin-launcher\\install.log).", ja: " 警告があります (%ProgramData%\\plugin-launcher\\install.log を参照)。", pt: " Há avisos (veja %ProgramData%\\plugin-launcher\\install.log).", zh: " 有警告（见 %ProgramData%\\plugin-launcher\\install.log）。", es: " Hay advertencias (consulta %ProgramData%\\plugin-launcher\\install.log).", de: " Es gibt Warnungen (siehe %ProgramData%\\plugin-launcher\\install.log).", fr: " Il y a des avertissements (voir %ProgramData%\\plugin-launcher\\install.log).", tr: " Uyarılar var (bkz. %ProgramData%\\plugin-launcher\\install.log).", tw: " 發生警告（請參閱 %ProgramData%\\plugin-launcher\\install.log）。") } else { "" };
    Ok(format!("{done}.{note}"))
}

/// A purge that has run stays on: unticking it would only delete purge.exe, the apps do not come back.
fn locked(i: usize) -> bool {
    PLUGINS[i].name == "purge" && INSTALLED[i].load(Relaxed)
}

pub(crate) unsafe fn ask(hwnd: HWND, d: Dialog) {
    let default_focus = if d.danger || d.arke_mode == ArkeConfirmMode::ShellR4 {
        Some(ID_CANCEL)
    } else {
        Some(ID_OK)
    };
    FOCUS_ID.set(default_focus);
    DIALOG.set(Some(d));
    HOVER.set(None);
    InvalidateRect(hwnd, null(), 0);
}

fn browse_companion_folder_async(hwnd: HWND) {
    let h = hwnd as isize;
    thread::spawn(move || {
        // Use a non-blocking FolderBrowserDialog helper via PowerShell STA; selected files are always
        // copied into admin-only staging `%ProgramFiles%\WinRust\staging-<pid>\` by `with_verified_arke` (`SEC-03`).
        let ps_cmd = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = 'Select Arke v0.13.2 companion folder'; if ($d.ShowDialog() -eq 'OK') { Write-Output $d.SelectedPath }";
        let picked = Command::new("powershell.exe")
            .args(["-NoProfile", "-STA", "-Command", ps_cmd])
            .creation_flags(0x0800_0000)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(dir) = picked {
            set_companion_bundle_dir(Some(PathBuf::from(&dir)));
            let code = match probe_companion_status() {
                ArkeCompanionStatus::VerifiedReady(_) => 1u8,
                ArkeCompanionStatus::MissingPayload => 2u8,
                ArkeCompanionStatus::OnlineOnly => 0u8,
            };
            ARKE_PROBE_STATE.store(code, Relaxed);
        }
        unsafe { PostMessageW(h as HWND, WM_ARKE_BROWSE_DONE, 0, 0) };
    });
}

fn open_arke_log_safe() {
    let log = arke_log_path();
    if log.is_file() {
        let _ = Command::new("notepad.exe").arg(&log).spawn();
    } else {
        *MSG.lock().unwrap_or_else(|e| e.into_inner()) = (
            format!("arke.log not created yet ({})", log.display()),
            false,
        );
    }
}

pub(crate) unsafe fn close_dialog(hwnd: HWND, run: bool) {
    let Some(d) = DIALOG.take() else { return };
    FOCUS_ID.set(None);
    HOVER.set(None);
    InvalidateRect(hwnd, null(), 0);
    if !run {
        return;
    }
    match d.act {
        Act::Rollback => start(hwnd, PLUGINS.len(), rollback),
        Act::InstallAll => {
            let h = hwnd as isize;
            start(hwnd, STARTING, move || apply(h))
        }
    }
}

pub(crate) unsafe fn click(hwnd: HWND, id: usize) {
    if let Some(ak) = ARKE_DIALOG.get() {
        match (ak, id) {
            (ArkeDialogKind::GpuFallback, ID_ARKE_CTA1) => {
                // Hardcoded official allowlist URL only (`LIC-04` / `M-D7`)
                let _ = Command::new("explorer.exe").arg(ARKE_RELEASE_PAGE_URL).spawn();
            }
            (ArkeDialogKind::GpuFallback, ID_ARKE_CTA2) => {
                open_arke_log_safe();
                InvalidateRect(hwnd, null(), 0);
            }
            (ArkeDialogKind::GpuFallback, ID_ARKE_CTA3) => {
                let _ = launch_arke_no_mica(None);
                ARKE_DIALOG.set(None);
                InvalidateRect(hwnd, null(), 0);
            }
            (ArkeDialogKind::IntegrityError | ArkeDialogKind::OfflineMissing, ID_ARKE_CTA1) => {
                ARKE_DIALOG.set(None);
                FOCUS_ID.set(None);
                InvalidateRect(hwnd, null(), 0);
            }
            (ArkeDialogKind::IntegrityError | ArkeDialogKind::OfflineMissing, ID_ARKE_CTA2) => {
                browse_companion_folder_async(hwnd);
            }
            (ArkeDialogKind::IntegrityError | ArkeDialogKind::OfflineMissing, ID_ARKE_CTA3) => {
                ARKE_DIALOG.set(None);
                FOCUS_ID.set(None);
                let h = hwnd as isize;
                start(hwnd, STARTING, move || apply(h));
            }
            _ => {}
        }
        return;
    }
    if SETTINGS.get().is_some() {
        if id == ID_SWITCH {
            if let Err(e) = set_od_hidden(!od_hidden()) {
                *MSG.lock().unwrap_or_else(|e| e.into_inner()) = (tf!("Ошибка: {e}", "Error: {e}", ja: "エラー: {e}", pt: "Erro: {e}", zh: "错误：{e}", de: "Fehler: {e}", fr: "Erreur : {e}", tr: "Hata: {e}", tw: "錯誤：{e}"), false);
            }
        } else if id == ID_SHELL {
            if let Some(e) = explorer_idx() {
                let on = !SELECTED[e].fetch_xor(true, Relaxed);
                if let Some((other, v)) = linked(PLUGINS[e].name, on) {
                    PLUGINS.iter().position(|p| p.name == other).inspect(|&o| SELECTED[o].store(v, Relaxed));
                }
            }
        } else if id == ID_OPEN_MACDOCK {
            if topbar_settings_ready() {
                let exe = bar_dir().join("topbar.exe");
                if let Err(e) = Command::new(&exe).arg("--settings").creation_flags(0x0800_0000).spawn() {
                    *MSG.lock().unwrap_or_else(|e| e.into_inner()) = (
                        tf!(
                            "Не удалось открыть настройки MacDock: {e}",
                            "Could not open MacDock Settings: {e}",
                            ja: "MacDock 設定を開けませんでした: {e}",
                            pt: "Não foi possível abrir as Configurações do MacDock: {e}",
                            zh: "无法打开 MacDock 设置：{e}",
                            es: "No se pudo abrir la configuración de MacDock: {e}",
                            de: "MacDock-Einstellungen konnten nicht geöffnet werden: {e}",
                            fr: "Impossible d’ouvrir les paramètres MacDock : {e}",
                            tr: "MacDock Ayarları açılamadı: {e}",
                            tw: "無法開啟 MacDock 設定：{e}"
                        ),
                        false,
                    );
                }
            }
        } else if id == ID_CANCEL {
            SETTINGS.set(None);
        }
        HOVER.set(None);
        InvalidateRect(hwnd, null(), 0);
        return;
    }
    if id == ID_OK || id == ID_CANCEL {
        return close_dialog(hwnd, id == ID_OK);
    }
    if BUSY.load(Relaxed) {
        return;
    }
    let repaint = || InvalidateRect(hwnd, null(), 0);
    match (PAGE.get(), id) {
        (_, ID_LANG) => {
            open_lang_list(hwnd);
            HOVER.set(None);
            repaint();
        }
        (_, ID_UPDATE) => {
            let _ = Command::new("explorer.exe").arg(format!("{}/latest", update::BASE)).spawn();
        }
        (0, ID_EXPRESS | ID_CUSTOM | ID_SAFE) => {
            INSTALL_MODE.set(id);
            repaint();
        }
        (0, ID_MAIN) if INSTALL_MODE.get() == ID_CUSTOM => {
            MSG.lock().unwrap_or_else(|e| e.into_inner()).0.clear();
            PAGE.set(1);
            FOCUS_ID.set(None);
            HOVER.set(None);
            trigger_arke_companion_probe(hwnd);
            repaint();
        }
        (0, ID_MAIN) if INSTALL_MODE.get() == ID_SAFE => {
            let (indices, update) = safe_steps();
            let steps = indices.into_iter().map(|i| (i, true)).collect();
            let h = hwnd as isize;
            start(hwnd, STARTING, move || apply_steps(h, steps, update));
        }
        (0, ID_MAIN) => {
            // Express: the recommended set on top of what is there, no questions (nothing is removed or replaced beyond
            // the components' own job); with everything there already it is an update
            for i in rows() {
                SELECTED[i].store(express_pick(PLUGINS[i].name, PLUGINS[i].bulk, INSTALLED[i].load(Relaxed)), Relaxed);
            }
            let h = hwnd as isize;
            start(hwnd, STARTING, move || apply(h));
        }
        (0, ID_TRY) => {
            // its own process: the trial outlives this window and always puts the taskbar back
            match env::current_exe().and_then(|e| Command::new(e).arg("try").spawn()) {
                Ok(_) => { ShowWindow(hwnd, SW_MINIMIZE); }
                Err(e) => *MSG.lock().unwrap_or_else(|e| e.into_inner()) = (tf!("Ошибка: {e}", "Error: {e}", ja: "エラー: {e}", pt: "Erro: {e}", zh: "错误：{e}", de: "Fehler: {e}", fr: "Erreur : {e}", tr: "Hata: {e}", tw: "錯誤：{e}"), false),
            }
            repaint();
        }
        (0, ID_ROLLBACK) => ask(hwnd, Dialog {
            title: t!("Удалить WinRust?", "Remove WinRust?", ja: "WinRust を削除しますか?", pt: "Remover a WinRust?", zh: "移除 WinRust？", es: "¿Quitar WinRust?", de: "WinRust entfernen?", fr: "Désinstaller WinRust ?", tr: "WinRust kaldırılsın mı?", tw: "要移除 WinRust 嗎？").into(),
            text: t!("Все компоненты будут удалены. Вернутся поиск Windows, стандартный диспетчер задач, панель задач и обычный Проводник.", "All components will be removed. Windows Search, the stock Task Manager, the taskbar and regular Explorer come back.", ja: "すべてのコンポーネントが削除されます。Windows 検索、標準のタスク マネージャー、タスクバー、通常のエクスプローラーが元に戻ります。", pt: "Todos os componentes serão removidos. A Pesquisa do Windows, o Gerenciador de Tarefas padrão, a barra de tarefas e o Explorer comum voltam.", zh: "所有组件都将被移除。Windows 搜索、系统自带的任务管理器、任务栏和常规资源管理器都会恢复。", es: "Se quitarán todos los componentes. Vuelven la Búsqueda de Windows, el Administrador de tareas original, la barra de tareas y el Explorador normal.", de: "Alle Komponenten werden entfernt. Die Windows-Suche, der Standard-Task-Manager, die Taskleiste und der normale Explorer kommen zurück.", fr: "Tous les composants seront supprimés. La recherche Windows, le Gestionnaire des tâches, la barre des tâches et l’Explorateur seront restaurés.", tr: "Tüm bileşenler kaldırılacak. Windows Arama, yerleşik Görev Yöneticisi, görev çubuğu ve normal Explorer geri gelecek.", tw: "所有元件都將被移除。Windows Search、系統內建的工作管理員、工作列與標準檔案總管將會還原。").into(),
            ok: t!("Удалить всё", "Remove all", ja: "すべて削除", pt: "Remover tudo", zh: "全部移除", es: "Quitar todo", de: "Alles entfernen", fr: "Tout supprimer", tr: "Hepsini kaldır", tw: "全部移除").into(),
            danger: true,
            act: Act::Rollback,
            arke_mode: ArkeConfirmMode::None,
        }),
        (1, ID_BACK) => {
            PAGE.set(0);
            HOVER.set(None);
            repaint();
        }
        (1, ID_GEAR) => {
            OPEN_MACDOCK_RECT.set(open_macdock_box(WIN_W));
            SETTINGS.set(PLUGINS.iter().position(|p| p.settings));
            HOVER.set(None);
            repaint();
        }
        (1, ID_ALL) => {
            let on = chosen().filter(|&i| PLUGINS[i].bulk).count() < N_READY;
            ready().for_each(|i| SELECTED[i].store(on, Relaxed));
            repaint();
        }
        (1, i) if i >= ID_CHECK => {
            let i = i - ID_CHECK;
            if !locked(i) {
                let on = !SELECTED[i].fetch_xor(true, Relaxed);
                if let Some((other, v)) = linked(PLUGINS[i].name, on) {
                    PLUGINS.iter().position(|p| p.name == other).inspect(|&o| SELECTED[o].store(v, Relaxed));
                }
            }
            repaint();
        }
        (1, ID_MAIN) if diff() == (vec![], vec![]) => ask(hwnd, Dialog {
            title: t!("Обновить WinRust?", "Update WinRust?", ja: "WinRust を更新しますか?", pt: "Atualizar a WinRust?", zh: "更新 WinRust？", es: "¿Actualizar WinRust?", de: "WinRust aktualisieren?", fr: "Mettre WinRust à jour ?", tr: "WinRust güncellensin mi?", tw: "要更新 WinRust 嗎？").into(),
            text: t!("Установленные компоненты будут переустановлены из этой версии установщика. Настройки сохранятся.", "The installed components will be reinstalled from this version of the installer. Settings are kept.", ja: "インストール済みのコンポーネントを、このバージョンのインストーラーから再インストールします。設定は保持されます。", pt: "Os componentes instalados serão reinstalados a partir desta versão do instalador. As configurações são mantidas.", zh: "已安装的组件将用此版本的安装程序重新安装。设置会被保留。", es: "Los componentes instalados se reinstalarán desde esta versión del instalador. La configuración se conserva.", de: "Die installierten Komponenten werden mit dieser Version des Installationsprogramms neu installiert. Die Einstellungen bleiben erhalten.", fr: "Les composants installés seront réinstallés depuis cette version de l’installeur. Vos réglages seront conservés.", tr: "Kurulu bileşenler kurucunun bu sürümünden yeniden yüklenecek. Ayarların korunacak.", tw: "已安裝的元件將使用此版本的安裝程式重新安裝，並保留所有設定。").into(),
            ok: t!("Обновить", "Update", ja: "更新", pt: "Atualizar", zh: "更新", es: "Actualizar", de: "Aktualisieren", fr: "Mettre à jour", tr: "Güncelle", tw: "更新", ko: "업데이트").into(),
            danger: false,
            act: Act::InstallAll,
            arke_mode: ArkeConfirmMode::None,
        }),
        (1, ID_MAIN) => {
            let (rm, add) = diff();
            let mut text = String::new();
            if !add.is_empty() {
                text.push_str(&tf!("Будет установлено: {}.", "To be installed: {}.", ja: "インストールされるもの: {}。", pt: "Serão instalados: {}.", zh: "将安装：{}。", es: "Se instalará: {}.", de: "Wird installiert: {}.", fr: "À installer : {}.", tr: "Yüklenecek: {}.", tw: "將安裝：{}。", names(&add)));
            }
            if !rm.is_empty() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&tf!("Будет удалено: {} (вернутся стандартные части Windows).", "To be removed: {} (the stock Windows parts come back).", ja: "削除されるもの: {} (Windows 標準の部品が元に戻ります)。", pt: "Serão removidos: {} (as partes originais do Windows voltam).", zh: "将移除：{}（系统自带的 Windows 部件会恢复）。", es: "Se quitará: {} (vuelven las partes originales de Windows).", de: "Wird entfernt: {} (die Standardteile von Windows kommen zurück).", fr: "À supprimer : {} (les composants Windows d’origine seront restaurés).", tr: "Kaldırılacak: {} (Windows'un kendi bileşenleri geri gelir).", tw: "將移除：{}（Windows 原廠元件將會還原）。", names(&rm)));
            }
            // what the big ones change gets its own warning
            for &i in add.iter().filter(|&&i| should_warn_on_install(PLUGINS[i].name, PLUGINS[i].bulk)) {
                text.push_str(&format!("\n\n{}: {}", PLUGINS[i].name, PLUGINS[i].warn.get()));
            }
            if !add.is_empty() {
                text.push_str(t!("\n\nТочка восстановления создаётся, если включена защита системы.", "\n\nA restore point is made if System Protection is on.", ja: "\n\nシステムの保護が有効なら復元ポイントを作成します。", pt: "\n\nUm ponto de restauração é criado se a Proteção do Sistema estiver ativa.", zh: "\n\n如果已开启系统保护，安装前会创建还原点。", es: "\n\nSe crea un punto de restauración si la Protección del sistema está activada.", de: "\n\nEin Wiederherstellungspunkt wird erstellt, wenn der Systemschutz aktiviert ist.", fr: "\n\nUn point de restauration est créé si la protection du système est activée.", tr: "\n\nSistem Koruması açıksa geri yükleme noktası oluşturulur.", tw: "\n\n如果已開啟系統保護，將會建立還原點。"));
            }
            let purge = add.iter().any(|&i| PLUGINS[i].name == "purge");
            let (title, ok, danger) = if purge {
                (t!("Удалить приложения навсегда?", "Remove apps for good?", ja: "アプリを完全に削除しますか?", pt: "Remover os apps de vez?", zh: "永久删除应用？", es: "¿Quitar las aplicaciones para siempre?", de: "Apps dauerhaft entfernen?", fr: "Supprimer définitivement les applications ?", tr: "Uygulamalar kalıcı olarak silinsin mi?", tw: "要永久移除應用程式嗎？"), t!("Удалить навсегда", "Remove for good", ja: "完全に削除", pt: "Remover de vez", zh: "永久删除", es: "Quitar para siempre", de: "Dauerhaft entfernen", fr: "Supprimer définitivement", tr: "Kalıcı olarak sil", tw: "永久移除"), true)
            } else if add.is_empty() {
                (t!("Удалить выбранное?", "Remove the selected?", ja: "選択したものを削除しますか?", pt: "Remover os selecionados?", zh: "移除所选项目？", es: "¿Quitar lo seleccionado?", de: "Auswahl entfernen?", fr: "Supprimer les éléments sélectionnés ?", tr: "Seçilenler kaldırılsın mı?", tw: "要移除選取的項目嗎？"), t!("Удалить", "Remove", ja: "削除", pt: "Remover", zh: "移除", es: "Quitar", de: "Entfernen", fr: "Supprimer", tr: "Kaldır", tw: "移除"), true)
            } else if rm.is_empty() {
                (t!("Установить выбранное?", "Install the selected?", ja: "選択したものをインストールしますか?", pt: "Instalar os selecionados?", zh: "安装所选项目？", es: "¿Instalar lo seleccionado?", de: "Auswahl installieren?", fr: "Installer les éléments sélectionnés ?", tr: "Seçilenler yüklensin mi?", tw: "要安裝選取的項目嗎？"), t!("Установить", "Install", ja: "インストール", pt: "Instalar", zh: "安装", es: "Instalar", de: "Installieren", fr: "Installer", tr: "Yükle", tw: "安裝", ko: "설치"), false)
            } else {
                (t!("Применить изменения?", "Apply the changes?", ja: "変更を適用しますか?", pt: "Aplicar as alterações?", zh: "应用更改？", es: "¿Aplicar los cambios?", de: "Änderungen anwenden?", fr: "Appliquer les modifications ?", tr: "Değişiklikler uygulansın mı?", tw: "要套用變更嗎？"), t!("Применить", "Apply", ja: "適用", pt: "Aplicar", zh: "应用", es: "Aplicar", de: "Anwenden", fr: "Appliquer", tr: "Uygula", tw: "套用"), false)
            };
            let arke_mode = if rm.is_empty() && !purge && add.len() <= 2 {
                if add.iter().any(|&i| PLUGINS[i].name == RUST_EXPLORER) {
                    ArkeConfirmMode::ShellR4
                } else if add.len() == 1 && PLUGINS[add[0]].name == "rust-explorer-app" {
                    ArkeConfirmMode::AppR3
                } else {
                    ArkeConfirmMode::None
                }
            } else {
                ArkeConfirmMode::None
            };
            ask(hwnd, Dialog { title: title.into(), text, ok: ok.into(), danger, act: Act::InstallAll, arke_mode });
        }
        (3, ID_BANNER_RETRY) => {
            let _ = launch_arke_no_mica(None);
        }
        (3, ID_BANNER_LOG) => {
            open_arke_log_safe();
            repaint();
        }
        (3, ID_BANNER_DISMISS) => {
            GPU_BANNER_DISMISSED.set(true);
            repaint();
        }
        (3, ID_ARKE_OPEN_DIAG) => {
            let kind = if last_verify_report().is_some() {
                ArkeDialogKind::IntegrityError
            } else {
                ArkeDialogKind::OfflineMissing
            };
            ARKE_DIALOG.set(Some(kind));
            FOCUS_ID.set(Some(ID_ARKE_CTA1));
            repaint();
        }
        (3, ID_BACK) => {
            reset_selection();
            MSG.lock().unwrap_or_else(|e| e.into_inner()).0.clear();
            PAGE.set(0);
            HOVER.set(None);
            repaint();
        }
        (3, ID_MAIN) => {
            DestroyWindow(hwnd);
        }
        _ => {}
    }
}

thread_local! { static LANG_OPEN: Cell<Option<HWND>> = const { Cell::new(None) }; } // the open language list
thread_local! { static LANG_PARENT: Cell<Option<HWND>> = const { Cell::new(None) }; } // the window it belongs to
thread_local! { static LANG_HOVER: Cell<usize> = const { Cell::new(usize::MAX) }; }
thread_local! { static LANG_ANIM: Cell<Option<(std::time::Instant, i32, i32)>> = const { Cell::new(None) }; } // opened at, final x, y
const LANG_ANIM_MS: f32 = 160.0;
pub(crate) const WM_LANG_DONE: u32 = WM_APP + 9; // a language was picked in the list: say that a restart is needed
const LANGS: [i18n::Lang; 12] = [i18n::Lang::En, i18n::Lang::Ru, i18n::Lang::Ja, i18n::Lang::Pt, i18n::Lang::Zh, i18n::Lang::Cs, i18n::Lang::Es, i18n::Lang::De, i18n::Lang::Fr, i18n::Lang::Tr, i18n::Lang::ZhTw, i18n::Lang::Ko];

unsafe fn lang_scale() -> f32 {
    let dc = GetDC(null_mut());
    let s = GetDeviceCaps(dc, LOGPIXELSX as i32) as f32 / 96.0;
    ReleaseDC(null_mut(), dc);
    s
}

/// The item of the open list under `y` (device px), if any.
fn lang_item_at(y: i32, s: f32) -> Option<usize> {
    let pad = (4.0 * s) as i32;
    let h = (LANG_ITEM_H * s) as i32;
    let i = (y - pad) / h.max(1);
    (y >= pad && (i as usize) < LANGS.len()).then_some(i as usize)
}

unsafe fn paint_lang_list(h: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(h, &mut ps);
    let mut rc: RECT = zeroed();
    GetClientRect(h, &mut rc);
    let s = lang_scale();
    let bg = CreateSolidBrush(PANEL);
    FillRect(dc, &rc, bg);
    DeleteObject(bg);
    let border = CreateSolidBrush(BORDER);
    FillRect(dc, &RECT { right: rc.right, bottom: (s as i32).max(1), ..rc }, border);
    FillRect(dc, &RECT { left: rc.left, top: rc.bottom - (s as i32).max(1), right: rc.right, bottom: rc.bottom }, border);
    FillRect(dc, &RECT { left: rc.left, top: rc.top, right: (s as i32).max(1), bottom: rc.bottom }, border);
    FillRect(dc, &RECT { left: rc.right - (s as i32).max(1), top: rc.top, right: rc.right, bottom: rc.bottom }, border);
    DeleteObject(border);
    let pad = (4.0 * s) as i32;
    let ih = (LANG_ITEM_H * s) as i32;
    let hover = LANG_HOVER.get();
    let font = CreateFontW(-(13.0 * s) as i32, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(winrust_common::style::sans_face()).as_ptr());
    for (i, l) in LANGS.iter().enumerate() {
        let r = RECT { left: (4.0 * s) as i32, top: pad + ih * i as i32, right: rc.right - (4.0 * s) as i32, bottom: pad + ih * (i as i32 + 1) };
        if i == hover {
            let b = CreateSolidBrush(lerp(PANEL, TEXT, 0.1));
            FillRect(dc, &r, b);
            DeleteObject(b);
        }
        let cur = *l == i18n::lang();
        let f = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, if cur { ACCENT } else { TEXT });
        let mut tr = r;
        DrawTextW(dc, wide(l.name()).as_ptr(), -1, &mut tr, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
        if cur {
            let icon = CreateFontW(-(12.0 * s) as i32, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(winrust_common::style::icon_face()).as_ptr());
            let fi = SelectObject(dc, icon);
            let mut tr = r;
            DrawTextW(dc, wide("\u{E73E}").as_ptr(), -1, &mut tr, DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
            SelectObject(dc, fi);
            DeleteObject(icon);
        }
        SelectObject(dc, f);
    }
    DeleteObject(font);
    EndPaint(h, &mut ps);
}

unsafe extern "system" fn lang_list_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_lang_list(h);
            0
        }
        WM_MOUSEMOVE => {
            let s = lang_scale();
            let y = (lp >> 16) as i16 as i32;
            let i = lang_item_at(y, s).unwrap_or(usize::MAX);
            if i != LANG_HOVER.get() {
                LANG_HOVER.set(i);
                InvalidateRect(h, null(), 0);
            }
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut t);
            0
        }
        WM_MOUSELEAVE => {
            LANG_HOVER.set(usize::MAX);
            InvalidateRect(h, null(), 0);
            0
        }
        WM_LBUTTONUP => {
            let s = lang_scale();
            let y = (lp >> 16) as i16 as i32;
            if let Some(i) = lang_item_at(y, s) {
                let written = i18n::set_lang(LANGS[i]);
                // the installer repaints itself; the other programs read lang.txt when they start
                if let Some(parent) = LANG_PARENT.get() {
                    PostMessageW(parent, WM_LANG_DONE, written as usize, 0);
                }
            }
            DestroyWindow(h);
            0
        }
        WM_KEYDOWN if wp as u16 == VK_ESCAPE => {
            DestroyWindow(h);
            0
        }
        WM_KILLFOCUS => {
            DestroyWindow(h);
            0
        }
        WM_TIMER => {
            // opening animation: fades in while sliding down into place, ease-out
            if let Some((t0, x, y)) = LANG_ANIM.get() {
                let t = (t0.elapsed().as_secs_f32() * 1000.0 / LANG_ANIM_MS).min(1.0);
                let e = 1.0 - (1.0 - t).powi(3);
                SetLayeredWindowAttributes(h, 0, (255.0 * e) as u8, LWA_ALPHA);
                SetWindowPos(h, null_mut(), x, y - (8.0 * lang_scale() * (1.0 - e)) as i32, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                if t >= 1.0 {
                    KillTimer(h, 1);
                    LANG_ANIM.set(None);
                }
            }
            0
        }
        WM_DESTROY => {
            LANG_OPEN.set(None);
            LANG_ANIM.set(None);
            if let Some(p) = LANG_PARENT.get() {
                InvalidateRect(p, null(), 0); // the caret points down again
            }
            0
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

/// Opens the language list under the drop-down box in the top right corner.
pub(crate) unsafe fn open_lang_list(hwnd: HWND) {
    if LANG_OPEN.get().is_some() {
        return;
    }
    let s = lang_scale();
    let hi = GetModuleHandleW(null());
    let cls = wide(LANG_LIST);
    let wc = WNDCLASSW { lpfnWndProc: Some(lang_list_proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: cls.as_ptr(), ..zeroed() };
    RegisterClassW(&wc);
    let b = lang_box(WIN_W);
    let mut pt = POINT { x: (b[0] * s) as i32, y: (b[3] * s) as i32 + 2 };
    ClientToScreen(hwnd, &mut pt);
    let w = ((b[2] - b[0]) * s) as i32;
    let h = ((LANG_ITEM_H * LANGS.len() as f32 + 8.0) * s) as i32;
    let list = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED, cls.as_ptr(), null(), WS_POPUP, pt.x, pt.y, w, h, null_mut(), null_mut(), hi, null());
    LANG_HOVER.set(usize::MAX);
    LANG_PARENT.set(Some(hwnd));
    LANG_OPEN.set(Some(list));
    SetLayeredWindowAttributes(list, 0, 0, LWA_ALPHA);
    LANG_ANIM.set(Some((std::time::Instant::now(), pt.x, pt.y)));
    SetTimer(list, 1, 10, None);
    ShowWindow(list, SW_SHOW);
    SetForegroundWindow(list);
    InvalidateRect(hwnd, null(), 0); // the caret points up while the list is open
}

/// The status line after a language switch: the other programs follow lang.txt at once. `written` is false
/// when lang.txt could not be written (the installer runs without administrator rights), which is said instead.
pub(crate) fn lang_changed(hwnd: HWND, written: bool) {
    let (text, ok) = if written {
        (
            t!(
                "Язык изменён во всех программах WinRust.",
                "Language changed in every WinRust program.",
                ja: "すべての WinRust プログラムの言語を変更しました。",
                pt: "Idioma alterado em todos os programas da WinRust.",
                zh: "所有 WinRust 程序的语言都已切换。", es: "Idioma cambiado en todos los programas de WinRust.", de: "Die Sprache wurde in allen WinRust-Programmen geändert.", fr: "La langue a été changée dans tous les programmes WinRust.", tr: "Dil bütün WinRust programlarında değiştirildi.", tw: "所有 WinRust 程式的語言均已切換。", ko: "모든 WinRust 프로그램의 언어가 변경되었습니다."
            ),
            true,
        )
    } else {
        (
            t!(
                "Язык переключён только в этом окне: %ProgramData%\\WinRust\\lang.txt защищён от записи. Запустите установщик от имени администратора, чтобы он применился везде.",
                "Only this window switched: %ProgramData%\\WinRust\\lang.txt could not be written. Run the installer as administrator to apply the language everywhere.",
                ja: "このウィンドウだけが切り替わりました: %ProgramData%\\WinRust\\lang.txt に書き込めません。すべてに反映するにはインストーラーを管理者として実行してください。",
                pt: "Somente esta janela mudou: não foi possível gravar %ProgramData%\\WinRust\\lang.txt. Execute o instalador como administrador para aplicar o idioma em todos.",
                zh: "只有这个窗口切换了：无法写入 %ProgramData%\\WinRust\\lang.txt。请以管理员身份运行安装程序，才能让所有程序都生效。", es: "Solo cambió esta ventana: no se pudo escribir %ProgramData%\\WinRust\\lang.txt. Ejecuta el instalador como administrador para aplicar el idioma en todas.", de: "Nur dieses Fenster wurde umgestellt: %ProgramData%\\WinRust\\lang.txt konnte nicht geschrieben werden. Führen Sie das Setup als Administrator aus, um die Sprache überall zu übernehmen.", fr: "La langue n’a changé que dans cette fenêtre : impossible d’écrire %ProgramData%\\WinRust\\lang.txt. Relancez l’installeur en tant qu’administrateur pour appliquer la langue partout.", tr: "Yalnızca bu pencerenin dili değişti: %ProgramData%\\WinRust\\lang.txt yazılamadı. Her yerde uygulamak için kurucuyu yönetici olarak aç.", tw: "僅切換此視窗：無法寫入 %ProgramData%\\WinRust\\lang.txt。請以系統管理員身分執行安裝程式，以套用至所有程式。", ko: "이 창에만 언어가 적용되었습니다. %ProgramData%\\WinRust\\lang.txt에 쓸 수 없습니다. 모든 프로그램에 적용하려면 설치 프로그램을 관리자 권한으로 실행하세요."
            ),
            false,
        )
    };
    *MSG.lock().unwrap_or_else(|e| e.into_inner()) = (text.into(), ok);
    unsafe { InvalidateRect(hwnd, null(), 0) };
}

pub(crate) unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => paint(hwnd),
        WM_ERASEBKGND => return 1,
        WM_MOUSEMOVE => {
            let h = hit(hwnd, lp);
            if h != HOVER.get() {
                HOVER.set(h);
                InvalidateRect(hwnd, null(), 0);
            }
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut t);
        }
        WM_SETCURSOR if (lp & 0xFFFF) as u32 == HTCLIENT => {
            SetCursor(LoadCursorW(null_mut(), if HOVER.get().is_some() { IDC_HAND } else { IDC_ARROW }));
            return 1;
        }
        WM_MOUSELEAVE => {
            HOVER.set(None);
            InvalidateRect(hwnd, null(), 0);
        }
        WM_LBUTTONUP => {
            if let Some(i) = hit(hwnd, lp) {
                click(hwnd, i);
            }
        }
        WM_KEYDOWN if ARKE_DIALOG.get().is_some() => match wp as u16 {
            VK_ESCAPE => {
                ARKE_DIALOG.set(None);
                FOCUS_ID.set(None);
                InvalidateRect(hwnd, null(), 0);
            }
            VK_TAB => {
                let order = [ID_ARKE_CTA1, ID_ARKE_CTA2, ID_ARKE_CTA3];
                let shift = (GetKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
                let next = match FOCUS_ID.get().and_then(|cur| order.iter().position(|&x| x == cur)) {
                    Some(i) if shift => order[(i + order.len() - 1) % order.len()],
                    Some(i) => order[(i + 1) % order.len()],
                    None => order[0],
                };
                FOCUS_ID.set(Some(next));
                InvalidateRect(hwnd, null(), 0);
            }
            VK_RETURN | VK_SPACE => {
                if let Some(cid) = FOCUS_ID.get() {
                    click(hwnd, cid);
                }
            }
            _ => {}
        },
        WM_KEYDOWN if SETTINGS.get().is_some() && wp as u16 == VK_ESCAPE => {
            SETTINGS.set(None);
            FOCUS_ID.set(None);
            InvalidateRect(hwnd, null(), 0);
        }
        WM_KEYDOWN if DIALOG.with_borrow(|d| d.is_some()) => match wp as u16 {
            VK_ESCAPE => close_dialog(hwnd, false),
            VK_TAB => {
                let next = if FOCUS_ID.get() == Some(ID_CANCEL) { ID_OK } else { ID_CANCEL };
                FOCUS_ID.set(Some(next));
                InvalidateRect(hwnd, null(), 0);
            }
            VK_RETURN => {
                let allow_ok = DIALOG.with_borrow(|d| d.as_ref().is_some_and(|d| !d.danger && d.arke_mode != ArkeConfirmMode::ShellR4));
                if FOCUS_ID.get() == Some(ID_CANCEL) {
                    close_dialog(hwnd, false);
                } else if FOCUS_ID.get() == Some(ID_OK) || allow_ok {
                    close_dialog(hwnd, true);
                }
            }
            _ => {}
        },
        WM_KEYDOWN if PAGE.get() == 1 && !BUSY.load(Relaxed) => match wp as u16 {
            VK_TAB => {
                let mut order: Vec<usize> = vec![ID_LANG, ID_ALL];
                for i in rows() {
                    order.push(ID_CHECK + i);
                    if PLUGINS[i].settings {
                        order.push(ID_GEAR);
                    }
                }
                order.push(ID_BACK);
                order.push(ID_MAIN);
                let shift = (GetKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
                let next = match FOCUS_ID.get().and_then(|cur| order.iter().position(|&x| x == cur)) {
                    Some(i) if shift => order[(i + order.len() - 1) % order.len()],
                    Some(i) => order[(i + 1) % order.len()],
                    None => order[0],
                };
                FOCUS_ID.set(Some(next));
                InvalidateRect(hwnd, null(), 0);
            }
            VK_SPACE | VK_RETURN => {
                if let Some(fid) = FOCUS_ID.get() {
                    click(hwnd, fid);
                }
            }
            _ => {}
        },
        WM_ARKE_PROBE | WM_ARKE_BROWSE_DONE => {
            InvalidateRect(hwnd, null(), 0);
        }
        WM_LANG_DONE => lang_changed(hwnd, wp != 0),
        WM_DONE => finished(hwnd),
        WM_TIMER if wp == 1 => {
            InvalidateRect(hwnd, null(), 0); // the progress page's animation
        }
        WM_CLOSE if BUSY.load(Relaxed) => {} // closing mid-install would leave the system half-changed
        WM_DESTROY => {
            LANG_OPEN.with(|o| {
                if let Some(h) = o.take() {
                    DestroyWindow(h);
                }
            });
            PostQuitMessage(0)
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

