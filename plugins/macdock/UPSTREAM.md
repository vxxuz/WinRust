# Upstream Provenance & WinRust Integration Notes

| Field | Value |
| --- | --- |
| **Upstream Project** | `GodrezJr2/MacDock` |
| **Upstream Repository** | `https://github.com/GodrezJr2/MacDock` |
| **Pinned Version / Tag** | `v0.8.0` |
| **Pinned Commit SHA (40-hex)** | `d8faa702e286294121ca916303bbdfcce9756c68` |
| **Source Archive SHA-256 (`git archive --prefix=MacDock-0.8.0/ tar.gz`)** | `fa0cc8012a57de6ac30ac9232be4551049f879c381db99c415a16c66010cf9d7` |
| **Upstream License** | `MIT` — `Copyright (c) 2026 Jayson Christopher Lim` (preserved verbatim in `plugins/macdock/LICENSE`) |
| **Vendored Location** | `plugins/macdock/` (excluded from WinRust root workspace in `/Cargo.toml`) |

## Secondary Upstream Provenance (`Rover1218/PixelPerch`, Selective Adaptation)

| Field | Value |
| --- | --- |
| **Secondary Upstream Project** | `Rover1218/PixelPerch` (selective logic adaptation only) |
| **Upstream Repository** | `https://github.com/Rover1218/PixelPerch` |
| **Pinned Version (`Cargo.toml`)** | `1.3.0` |
| **Pinned Commit SHA (40-hex)** | `c73b9271dc6e2d974fab979589a619cfcec0ab83` |
| **Upstream Tag Note (`v1.3.0`)** | Upstream git tag `v1.3.0` points to `1a185647ab010a7fdb2444cc28c166a5509524a5`; `LICENSE` SHA-256 is identical on both commits (`cd772b87419ff1b08c720eb7ef1a241d04467062b2d7bc31b1086235c1621499`). |
| **Source Archive SHA-256 (`git archive --format=tar HEAD`)** | `a7cab4893a6d7d461e660fa0ddfc07583da152f0a6796037f97cb9bcbd34b49a` (`6,993,920` B) |
| **Upstream License** | `MIT` — `Copyright (c) 2026 Rover1218` (`1,066` B verbatim in `THIRD_PARTY_LICENSES`, SHA-256 `cd772b87419ff1b08c720eb7ef1a241d04467062b2d7bc31b1086235c1621499`) |
| **Adapted Scope** | Selective patterns from `src/music/{session,timeline}.rs`, `src/notifications/{listener,windows_settings,store}.rs`, `src/calendar/dates.rs`, `src/taskmgr/{sys,calc,sampler}.rs`, and `src/widgets/drives.rs` (rewritten to `windows 0.58.0`, `edition 2021`, `tiny-skia`, and `LOAD_LIBRARY_SEARCH_SYSTEM32`) |
| **Excluded Scope** | `setup/identity.rs`, `package/pixelperch.{cer,msix}`, `res/brands/`, `music/lyrics.rs`, `calendar/{feeds,ics,repeat,remind,words,zone}.rs`, `wallpaper/`, `update/`, `ai/`, `clipboard/`, `screentime/`, `search/`, `shelf/`, `tools/`, `taskbar/`, `preview/`, `render/` |

## Summary of WinRust Integration Modifications (Apache-2.0 §4(b) Notice)

To integrate MacDock v0.8.0 cleanly as WinRust's drop-in `topbar.exe` taskbar replacement while preserving upstream license boundaries and security guarantees, the following targeted changes are applied on top of `d8faa702e286294121ca916303bbdfcce9756c68`:

1. **Cargo & Build Pipeline (`Cargo.toml`, `.cargo/config.toml`, `build.rs`):**
   - Package renamed locally to `macdock-winrust` with `[lib] name = "macdock_winrust"` (pure-Rust testable tokens & adapter helpers) and `[[bin]] name = "topbar"`.
   - `license = "MIT"` preserved strictly without unilateral relicensing.
   - `panic = "unwind"` enabled in `[profile.release]` so worker threads (`backdrop`, WMI/WinRT) are isolated via `std::panic::catch_unwind`.
   - Feature gates: `default = ["winrust-integration"]`, with `upstream-updater` (GitHub self-updater) and `claude-usage` (Anthropic OAuth) compiled out by default.
   - `build.rs` extended to emit COFF `.rsrc` (`VS_VERSION_INFO` for `topbar.exe` + `PerMonitorV2` manifest) on both `x86_64-pc-windows-msvc` (`+crt-static`) and `x86_64-pc-windows-gnu`.
   - `[dev-dependencies]` enables `tiny-skia` `png-format` only for tests/examples (zero bloat in release `topbar.exe`).
2. **WinRust Ecosystem Adapter (`src/winrust_adapter.rs`, `src/lib.rs`, `src/main.rs`, `src/config.rs`, `src/taskbar.rs`, `src/tray.rs`, `src/update.rs`, `src/claude_oauth.rs`, `src/dropfiles.rs`, `src/shell.rs`):**
   - Registers WinRust sentinel window class `"topbar"` (`FindWindowW("topbar", null)` compatible with `ReShell`, `rs-shell`, and `rust-explorer`), dual single-instance mutex (`Local\topbar-single` + `MacDock.Singleton`), and idempotent `--restore` CLI contract.
   - Adds de-elevated child app launching via `winrust_common::launch`, `ms-settings:*` routing via `winrust_common::settings::open`, scoped UIPI drag-and-drop on `MacDockRs`, `MemAuto`/`Eco` loops, `topbar.cfg` `hide_onedrive=1` polling, and deterministic `SpotlightHotkeyMode` (`Ctrl+Alt+Space` when `rust-search` is installed).
   - Disables upstream `HKCU\...\Run\MacDock` autorun registration when `winrust-integration` is active (managed centrally by WinRust Scheduled Task `"topbar"`).
3. **1:1 Visual Engine Parity & Windows 10 Fallback (`src/visual_tokens.rs`, `src/{dock,backdrop,menubar,flyout,fly_cc,fly_tray,spotlight,launchpad,apps,gfx,tile,fan,display,badges}.rs`):**
   - Locks design tokens (`DSG-M01`–`DSG-M06`, `DSG-M11`), Windows 10 graceful visual fallback (`LiveGlass = false`, `#241F1CE0` / `#F9F7F5E0`, hairline `1px`, zero WGC yellow border), `fly_tray.rs` OneDrive filter banner, `spotlight.rs` active hotkey badge, and `ReduceMotion` timing guarantees.
4. **WinRust Settings Tab (`src/fly_settings.rs`, `src/i18n.rs`):**
   - Adds WinRust Integration controls (`SpotlightHotkeyMode`, read-only Ed25519 updates status, privacy opt-in toggles default OFF, restart banner, and bilingual `en`/`id` copy).
5. **Grouped Apps Menu & Click-Only Dynamic Island (`v3.0.0`, `DSG4-M01`–`DSG4-M14`):**
   - Refactors `Apps` (`src/apps_model.rs`, `src/apps.rs`, `src/launchpad.rs`) to a grouped vertical list (`Recent` + 14 Windows-native A-Z categories, zero filter chips, 3-step `Escape` FSM, inline RMB context menu, `0` changes to `spotlight.rs` / `menu.rs`).
   - Adds a 100% click-only `Dynamic Island` centered in the top bar (`src/island_layout.rs`, `src/island_fsm.rs`, `src/island.rs`, `src/menubar.rs`) with 4 fixed tabs (`Music`, `Notifications` Option A without self-signed cert/MSIX, `Calendar` 6×7, `Hardware Monitor` 2×2 with click-to-cycle `IslandDiskDrive` and `N/A` thermal fallback), DLL search-order hardening (`SetDefaultDllDirectories` + `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)`), and High Contrast / Windows 10 fallback compliance (`v3.0.0`).
6. **MacDock Hardening, Diagnostics, & Arke Arms-Length Integration (`v3.1.0`, `R1`–`R4`, `M-D1`–`M-D8`):**
   - Eliminates UI-thread stalls & hangs (`src/diag_trace.rs`, `src/hang.rs` v2 startup/HWND watchdog, off-UI `FramePacer` `DwmFlush` with `8 ms` floor, `MAX_EVENTS_PER_TICK = 64`, off-UI `D3DCompile`/WGC/SHGetPropertyStoreForWindow/Shell_NotifyIcon/Bluetooth/WiFi/WMI workers, `D3D_DRIVER_TYPE_WARP` fallback, `gfx::solid_background` BGRA swap, `Segoe MDL2 Assets` Win10 glyph fallback, scoped `panic_hook`, `EVENT_SYSTEM_MINIMIZEEND`, non-modal `PowerFly` inline confirmation, `3`-mode `AutoHide`, `LOG_LOCK`).
   - Implements `CEO-DIR-2026-12-17-TRANSPARENT` (`0.84` glass fill opacity floor across Dark/Light/High-Contrast/Win10 surfaces, `1.0` DIP outer border, `>= 7:1` AAA contrast, `ADV-01`..`ADV-05` audit tokens in `src/visual_tokens.rs` & `design-tokens.json`).
   - Integrates `Koimsurai/Arke v0.13.2` (`AGPL-3.0-only`, mere aggregate, never embedded) via arms-length CLI launch (`reveal_deelevated` -> `arke.exe "<path>"`, never `/select,`) and replaces `plugins/rust-explorer` desktop shell hosting with lightweight `plugins/rs-desktop` (`MIT OR Apache-2.0`).
   - Always-on unified runtime error log: `%LOCALAPPDATA%\WinRust\logs\winrust-error.log` (512 KiB auto-rotation to `.1`, single-line PII-free format) alongside `%LOCALAPPDATA%\MacDock\{hang.log,adapter.log,click-trace.jsonl}` and `%APPDATA%\MacDock\panic.log`.
