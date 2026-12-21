//! Pure-Rust geometry, adapter classification, and pixel-alpha helpers for live dock backdrop capture.
//!
//! Shared between the Win32 `backdrop` worker and cross-platform unit tests so virtual-GPU routing,
//! `GetWindowRect` vs `DWMWA_EXTENDED_FRAME_BOUNDS` cropping, and opaque black-console alpha
//! normalization are verified deterministically.

/// Minimum dedicated VRAM required before enabling Windows.Graphics.Capture (64 MiB).
pub const LOW_VRAM_THRESHOLD_BYTES: usize = 64 * 1024 * 1024;

/// Screen-space rectangle (`left..right`, `top..bottom`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PxRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PxRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }

    pub const fn is_empty(self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    pub fn intersect(self, other: Self) -> Option<Self> {
        let r = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (!r.is_empty()).then_some(r)
    }
}

/// Cropped rectangle inside a `PrintWindow` DIB (`src`) and its corresponding screen coordinates (`screen`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrintWindowCrop {
    pub src: PxRect,
    pub screen: PxRect,
}

/// Returns `true` when a DXGI adapter is a virtual/software display driver or low-VRAM device
/// where `PrintWindow(PW_RENDERFULLCONTENT)` should be used instead of Windows.Graphics.Capture.
pub fn should_bypass_wgc_for_adapter(adapter_name: &str, dedicated_vram_bytes: usize) -> bool {
    let lower = adapter_name.to_ascii_lowercase();
    let is_virtual_or_sw = lower.contains("microsoft basic render")
        || lower.contains("virtualbox")
        || lower.contains("vbox")
        || lower.contains("svga")
        || lower.contains("vmware")
        || lower.contains("qxl")
        || lower.contains("bochs")
        || lower.contains("hyper-v");
    is_virtual_or_sw || dedicated_vram_bytes < LOW_VRAM_THRESHOLD_BYTES
}

/// Computes the exact DIB-local crop (`src`) and screen rect (`screen`) for a `PrintWindow` capture.
///
/// `PrintWindow` renders starting at `GetWindowRect` (`win_rect`), which on Windows 11 includes
/// ~7 px invisible resize margins around `DWMWA_EXTENDED_FRAME_BOUNDS` (`ext_rect`). Intersecting
/// `ext_rect` with the dock `region` and offsetting by `win_rect` aligns the captured window 1:1.
pub fn compute_print_window_crop(
    win_rect: PxRect,
    ext_rect: PxRect,
    region: PxRect,
) -> Option<PrintWindowCrop> {
    let ww = win_rect.right - win_rect.left;
    let wh = win_rect.bottom - win_rect.top;
    if ww <= 0 || wh <= 0 || ww > 8192 || wh > 8192 {
        return None;
    }
    let vis = ext_rect.intersect(region)?;
    let sx0 = (vis.left - win_rect.left).clamp(0, ww);
    let sy0 = (vis.top - win_rect.top).clamp(0, wh);
    let sx1 = (vis.right - win_rect.left).clamp(0, ww);
    let sy1 = (vis.bottom - win_rect.top).clamp(0, wh);
    if sx1 <= sx0 || sy1 <= sy0 {
        return None;
    }
    Some(PrintWindowCrop {
        src: PxRect::new(sx0, sy0, sx1, sy1),
        screen: PxRect::new(
            win_rect.left + sx0,
            win_rect.top + sy0,
            win_rect.left + sx1,
            win_rect.top + sy1,
        ),
    })
}

/// Normalizes captured BGRA pixels for premultiplied `tiny-skia` compositing.
///
/// - GDI/conhost windows (such as a pitch-black PowerShell console where every pixel is `[0,0,0,0]`)
///   are non-layered (`is_layered == false`) and leave the alpha byte at `0`. When no alpha is
///   present on a non-layered window, every pixel is made opaque (`alpha = 255`) so black apps
///   properly cover the wallpaper behind the dock.
/// - Layered windows (`is_layered == true`) with all-zero pixels stay transparent so invisible
///   overlays never paint a black box over the wallpaper.
/// - Any semi-transparent pixel has `b/g/r` clamped to `<= a` so premultiplied invariants hold.
pub fn normalize_captured_bgra(bgra: &mut [u8], is_layered: bool) {
    let mut any_alpha = false;
    let mut any_colour = false;
    for p in bgra.chunks_exact(4) {
        if p[3] != 0 {
            any_alpha = true;
        }
        if p[0] != 0 || p[1] != 0 || p[2] != 0 {
            any_colour = true;
        }
    }
    if !any_alpha && (!is_layered || any_colour) {
        for p in bgra.chunks_exact_mut(4) {
            p[3] = 255;
        }
    } else if any_alpha {
        for p in bgra.chunks_exact_mut(4) {
            let a = p[3];
            if a < 255 {
                p[0] = p[0].min(a);
                p[1] = p[1].min(a);
                p[2] = p[2].min(a);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtualbox_and_low_vram_bypass_wgc_for_print_window() {
        assert!(should_bypass_wgc_for_adapter("VirtualBox Graphics Adapter (WDDM)", 128 * 1024 * 1024));
        assert!(should_bypass_wgc_for_adapter("VBoxSVGA 3D Adapter", 256 * 1024 * 1024));
        assert!(should_bypass_wgc_for_adapter("Microsoft Basic Render Driver", 512 * 1024 * 1024));
        assert!(should_bypass_wgc_for_adapter("Intel(R) UHD Graphics", 32 * 1024 * 1024));
        assert!(!should_bypass_wgc_for_adapter("NVIDIA GeForce RTX 4070", 8 * 1024 * 1024 * 1024));
        assert!(!should_bypass_wgc_for_adapter("AMD Radeon RX 7800 XT", 16 * 1024 * 1024 * 1024));
    }

    #[test]
    fn print_window_crop_accounts_for_dwm_resize_shadow_margin() {
        // Standard Win11 window: GetWindowRect is 7 px wider on left/right/bottom than extended bounds.
        let win_rect = PxRect::new(93, 100, 1107, 1087);
        let ext_rect = PxRect::new(100, 100, 1100, 1080);
        let dock_region = PxRect::new(400, 1000, 1520, 1072);
        let crop = compute_print_window_crop(win_rect, ext_rect, dock_region).unwrap();
        // Screen intersection is [400..1100, 1000..1072], offset by win_rect (93, 100).
        assert_eq!(crop.screen, PxRect::new(400, 1000, 1100, 1072));
        assert_eq!(crop.src, PxRect::new(307, 900, 1007, 972));
    }

    #[test]
    fn pitch_black_non_layered_powershell_becomes_opaque_not_invisible() {
        // Non-layered black console: GDI PrintWindow leaves [0, 0, 0, 0].
        let mut ps_black = vec![0u8; 16];
        normalize_captured_bgra(&mut ps_black, false);
        assert!(ps_black.chunks_exact(4).all(|p| p == [0, 0, 0, 255]));

        // Layered invisible overlay: stays transparent so it never paints a black box.
        let mut overlay = vec![0u8; 16];
        normalize_captured_bgra(&mut overlay, true);
        assert!(overlay.chunks_exact(4).all(|p| p == [0, 0, 0, 0]));

        // Non-premultiplied semi-transparent pixel is clamped cleanly.
        let mut semi = vec![200, 100, 50, 128, 255, 255, 255, 255];
        normalize_captured_bgra(&mut semi, false);
        assert_eq!(&semi[0..4], &[128, 100, 50, 128]);
        assert_eq!(&semi[4..8], &[255, 255, 255, 255]);
    }
}
