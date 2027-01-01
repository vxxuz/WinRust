//! Interface language: English (the source strings), Indonesian or Simplified Chinese. Strings stay English in the code and go
//! through `t` where they are shown; anything missing from the table shows in English.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Id,
    ZhCn,
}

/// Configuration values and the language names shown in Settings.
pub const LANGUAGES: &[(&str, &str)] = &[("auto", "Auto"), ("en", "English"), ("id", "Indonesia"), ("zh-CN", "简体中文")];

static LANG: AtomicU8 = AtomicU8::new(0);
/// Clock format override: 0 = Auto (Windows), 1 = 24-hour, 2 = 12-hour.
static CLOCK_FMT: AtomicU8 = AtomicU8::new(0);
static CLOCK_SECS: AtomicBool = AtomicBool::new(false);
static CLOCK_DATE: AtomicBool = AtomicBool::new(true);

pub fn set_clock_options(fmt: &str, show_seconds: bool, show_date: bool) {
    let code = match fmt {
        "24h" => 1,
        "12h" => 2,
        _ => 0,
    };
    CLOCK_FMT.store(code, Ordering::Relaxed);
    CLOCK_SECS.store(show_seconds, Ordering::Relaxed);
    CLOCK_DATE.store(show_date, Ordering::Relaxed);
}

pub fn clock_show_date() -> bool {
    CLOCK_DATE.load(Ordering::Relaxed)
}

/// Config value ("auto", "en", "id", "zh-CN") → the language to show. Auto follows the Windows display language.
pub fn resolve(setting: &str) -> Lang {
    match setting {
        "zh-CN" => Lang::ZhCn,
        "id" => Lang::Id,
        "en" => Lang::En,
        _ => {
            #[cfg(windows)]
            {
                from_windows_ui_language(unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() })
            }
            #[cfg(not(windows))]
            {
                Lang::En
            }
        }
    }
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn from_windows_ui_language(id: u16) -> Lang {
    match id {
        // Windows simplified Chinese IDs: zh-Hans, zh-CN, zh-SG and neutral zh.
        0x0004 | 0x0804 | 0x1004 | 0x7804 => Lang::ZhCn,
        id if id & 0x03ff == 0x21 => Lang::Id,
        _ => Lang::En,
    }
}

pub fn set(setting: &str) {
    LANG.store(resolve(setting) as u8, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        n if n == Lang::ZhCn as u8 => Lang::ZhCn,
        n if n == Lang::Id as u8 => Lang::Id,
        _ => Lang::En,
    }
}

/// `s` in a specific interface language, falling back to `s` (English) if untranslated.
pub fn translate(language: Lang, s: &str) -> &str {
    match language {
        Lang::En => s,
        Lang::Id => id(s).unwrap_or(s),
        Lang::ZhCn => zh(s).unwrap_or(s),
    }
}

/// `s` in the interface language.
pub fn t(s: &str) -> &str {
    translate(lang(), s)
}

// Keep both format strings checked by Rust, including numeric precision and named arguments.
#[allow(unused_macros)]
macro_rules! localized_format {
    ($english:literal, $chinese:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::lang() == $crate::i18n::Lang::ZhCn {
            format!($chinese $(, $arg)*)
        } else {
            format!($english $(, $arg)*)
        }
    };
}

#[allow(unused_imports)]
pub(crate) use localized_format as fmt;

/// A template with one `{}` (e.g. "Hide {}"), translated, then filled in.
pub fn fill(template: &str, v: &str) -> String {
    t(template).replacen("{}", v, 1)
}

/// Formats the centered top menu bar clock string (`ADR-10`, three spaces before `hm`).
pub fn format_clock_text(language: Lang, wday: usize, day: u16, month: u16, hm: &str) -> String {
    const DAYS_EN: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS_EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    const DAYS_ID: [&str; 7] = ["Min", "Sen", "Sel", "Rab", "Kam", "Jum", "Sab"];
    const MONTHS_ID: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "Mei", "Jun", "Jul", "Agu", "Sep", "Okt", "Nov", "Des"];
    const DAYS_ZH: [&str; 7] = ["日", "一", "二", "三", "四", "五", "六"];
    let d_idx = wday % 7;
    let m_idx = (month.clamp(1, 12) - 1) as usize;
    match language {
        Lang::Id => format!("{} {day} {}   {hm}", DAYS_ID[d_idx], MONTHS_ID[m_idx]),
        Lang::ZhCn => format!("{}月{day}日 周{}   {hm}", m_idx + 1, DAYS_ZH[d_idx]),
        Lang::En => format!("{} {day} {}   {hm}", DAYS_EN[d_idx], MONTHS_EN[m_idx]),
    }
}

fn id(s: &str) -> Option<&'static str> {
    Some(match s {
        // Control Center pages (0.8)
        "Efficiency" => "Efisiensi",
        "Balanced" => "Seimbang",
        "Performance" => "Performa",
        "Power Mode" => "Mode Daya",
        "Output" => "Output",
        "Loading…" => "Memuat…",
        "No output devices" => "Tidak ada perangkat output",
        "Built-in Display" => "Layar Bawaan",
        "Looking for displays…" => "Mencari layar…",
        "This display's brightness can't be changed from Windows (DDC/CI is off or unsupported)." => "Kecerahan layar ini tidak bisa diatur dari Windows (DDC/CI mati atau tidak didukung).",
        "Dark Mode" => "Mode Gelap",
        "Light Mode" => "Mode Terang",
        "Bright light interface for Dock, menu bar & settings" => "Tampilan terang untuk Dock, menu bar & pengaturan",
        "CLOCK & TIME" => "JAM & WAKTU",
        "Time format" => "Format waktu",
        "24-hour" => "24 jam",
        "12-hour" => "12 jam",
        "Show seconds" => "Tampilkan detik",
        "Show date" => "Tampilkan tanggal",
        "System date & time" => "Tanggal & waktu sistem",
        "Display Settings…" => "Pengaturan Layar…",
        "Sound Settings…" => "Pengaturan Suara…",
        "Power Settings…" => "Pengaturan Daya…",
        "Bluetooth Settings…" => "Pengaturan Bluetooth…",
        "No Bluetooth adapter found." => "Adaptor Bluetooth tidak ditemukan.",
        "Bluetooth is off." => "Bluetooth mati.",
        "My Devices" => "Perangkat Saya",
        "Looking for devices…" => "Mencari perangkat…",
        "No paired devices" => "Belum ada perangkat yang dipasangkan",
        "Not Connected" => "Tidak Terhubung",
        "Energy Saver is on, so Windows runs at Efficiency until it turns off." => "Penghemat Energi menyala, jadi Windows tetap di mode Efisiensi sampai dimatikan.",
        "Speakers" => "Speaker",
        // menu bar
        "File" => "File",
        "Edit" => "Edit",
        "View" => "Tampilan",
        "Window" => "Jendela",
        "Help" => "Bantuan",
        "Hide {}" => "Sembunyikan {}",
        "Quit {}" => "Keluar dari {}",
        "{} Help" => "Bantuan {}",
        "Update Available: MacDock {}…" => "Pembaruan Tersedia: MacDock {}…",
        "About This PC" => "Tentang PC Ini",
        "Check for MacDock Updates…" => "Periksa Pembaruan MacDock…",
        "System Settings…" => "Pengaturan Sistem…",
        "MacDock Settings…" => "Pengaturan MacDock…",
        "Force Quit…" => "Paksa Keluar…",
        "Sleep" => "Tidur",
        "Restart…" => "Mulai Ulang…",
        "Shut Down…" => "Matikan…",
        "Lock Screen" => "Kunci Layar",
        "Quit MacDock" => "Keluar dari MacDock",
        "Open MacDock at Login" => "Buka MacDock saat Login",
        "Automatically Hide Dock" => "Sembunyikan Dock Otomatis",
        "Show AI Usage" => "Tampilkan Pemakaian AI",
        "Show Battery Percentage" => "Tampilkan Persentase Baterai",
        "Show Tray Icons" => "Tampilkan Ikon Tray",
        "Hide Others" => "Sembunyikan Lainnya",
        "New Window" => "Jendela Baru",
        "New Tab" => "Tab Baru",
        "Open…" => "Buka…",
        "Open" => "Buka",
        "Run as administrator" => "Jalankan sebagai administrator",
        "Save" => "Simpan",
        "Save As…" => "Simpan Sebagai…",
        "Print…" => "Cetak…",
        "Close Window" => "Tutup Jendela",
        "Undo" => "Urungkan",
        "Redo" => "Ulangi",
        "Cut" => "Potong",
        "Copy" => "Salin",
        "Paste" => "Tempel",
        "Select All" => "Pilih Semua",
        "Find…" => "Cari…",
        "Emoji & Symbols" => "Emoji & Simbol",
        "Zoom In" => "Perbesar",
        "Zoom Out" => "Perkecil",
        "Actual Size" => "Ukuran Asli",
        "Enter Full Screen" => "Masuk Layar Penuh",
        "Minimize" => "Minimalkan",
        "Zoom" => "Zoom",
        "Move to Left Half" => "Pindah ke Separuh Kiri",
        "Move to Right Half" => "Pindah ke Separuh Kanan",
        "Windows Tips" => "Tips Windows",
        // dock
        "Turn Hiding On" => "Nyalakan Sembunyi Otomatis",
        "Turn Hiding Off" => "Matikan Sembunyi Otomatis",
        "Show Recent Apps" => "Tampilkan App Terbaru",
        "Show Downloads Stack" => "Tampilkan Tumpukan Unduhan",
        "Dock Settings…" => "Pengaturan Dock…",
        "Keep in Dock" => "Simpan di Dock",
        "Remove from Dock" => "Hapus dari Dock",
        "Remove from Recents" => "Hapus dari Terbaru",
        "Change Icon…" => "Ubah Ikon…",
        "Reset Icon" => "Kembalikan Ikon",
        "Quit" => "Keluar",
        "Open in Explorer" => "Buka di Explorer",
        "Show in Explorer" => "Tampilkan di Explorer",
        "Open Downloads" => "Buka Unduhan",
        "No files" => "Tidak ada file",
        "Empty Recycle Bin" => "Kosongkan Recycle Bin",
        "Batteries" => "Baterai",
        "charging" => "mengisi daya",
        "asleep" => "tidur",
        "Show Batteries" => "Tampilkan Baterai",
        "Bluetooth & devices…" => "Bluetooth & perangkat…",
        "No wireless devices found" => "Tidak ada perangkat nirkabel",
        "Wireless device batteries" => "Baterai perangkat nirkabel",
        "Rain likely at" => "Kemungkinan hujan pukul",
        "Heavier at" => "Lebih deras pukul",
        "Clearing up soon" => "Segera reda",
        "Light Drizzle" => "Gerimis ringan",
        "Freezing Drizzle" => "Gerimis beku",
        "Light Rain" => "Hujan ringan",
        "Heavy Rain" => "Hujan lebat",
        "Freezing Rain" => "Hujan beku",
        "Light Showers" => "Hujan lokal ringan",
        "Heavy Showers" => "Hujan lokal lebat",
        "Vivid" => "Cerah",
        // launchpad
        "Search" => "Cari",
        "Loading apps…" => "Memuat app…",
        "No Results" => "Tidak Ada Hasil",
        // the Apps window and its categories
        "Applications" => "Aplikasi",
        "Apps" => "Apps",
        "Spotlight Search" => "Cari dengan Spotlight",
        "Application" => "Aplikasi",
        "Search the Web for" => "Cari di web",
        "System Settings" => "Pengaturan Sistem",
        "Calculator" => "Kalkulator",
        "Document" => "Dokumen",
        "Bluetooth & devices" => "Bluetooth & perangkat",
        "Network & internet" => "Jaringan & internet",
        "Mobile hotspot" => "Hotspot seluler",
        "Airplane mode" => "Mode pesawat",
        "Display" => "Layar",
        "Night light" => "Cahaya malam",
        "Graphics" => "Grafis",
        "Sound" => "Suara",
        "Volume mixer" => "Mixer volume",
        "Notifications" => "Notifikasi",
        "Power & battery" => "Daya & baterai",
        "Storage" => "Penyimpanan",
        "Multitasking" => "Multitugas",
        "Remote Desktop" => "Desktop Jarak Jauh",
        "Activation" => "Aktivasi",
        "Recovery" => "Pemulihan",
        "Troubleshoot" => "Pemecahan masalah",
        "About" => "Tentang",
        "Personalization" => "Personalisasi",
        "Background" => "Latar belakang",
        "Colors" => "Warna",
        "Themes" => "Tema",
        "Lock screen" => "Layar kunci",
        "Taskbar" => "Bilah tugas",
        "Fonts" => "Font",
        "Installed apps" => "Aplikasi terinstal",
        "Default apps" => "Aplikasi default",
        "Startup apps" => "Aplikasi startup",
        "Optional features" => "Fitur opsional",
        "Your info" => "Info Anda",
        "Sign-in options" => "Opsi masuk",
        "Date & time" => "Tanggal & waktu",
        "Language & region" => "Bahasa & wilayah",
        "Printers & scanners" => "Printer & pemindai",
        "Game Mode" => "Mode Game",
        "Accessibility" => "Aksesibilitas",
        "Text size" => "Ukuran teks",
        "Privacy & security" => "Privasi & keamanan",
        "Camera" => "Kamera",
        "Microphone" => "Mikrofon",
        "Location" => "Lokasi",
        "Utilities" => "Utilitas",
        "Productivity & Finance" => "Produktivitas & Keuangan",
        "Entertainment" => "Hiburan",
        "Information & Reading" => "Informasi & Bacaan",
        "Social" => "Sosial",
        "Creativity" => "Kreativitas",
        "Developer Tools" => "Alat Developer",
        "Games" => "Game",
        "Other" => "Lainnya",
        "All apps" => "Semua app",
        "Apps window" => "Jendela Apps",
        "Full screen" => "Layar penuh",
        // settings
        "MacDock Settings" => "Pengaturan MacDock",
        "Live Apply" => "Terap Langsung",
        "WinRust Mode" => "Mode WinRust",
        "PREFERENCES" => "PREFERENSI",
        "Appearance & Dock" => "Tampilan & Dock",
        "WinRust Integration" => "Integrasi WinRust",
        "Menu Bar & Flyouts" => "Menu Bar & Flyout",
        "Hotkeys & Switcher" => "Pintasan & Switcher",
        "Language & Font" => "Bahasa & Font",
        "Appearance, Dock & Behavior" => "Tampilan, Dock & Perilaku",
        "Changes apply immediately via Ev::Settings and save atomically to %APPDATA%\\MacDock\\config.json" => "Perubahan langsung diterapkan dan disimpan aman ke %APPDATA%\\MacDock\\config.json",
        "DOCK GEOMETRY" => "GEOMETRI DOCK",
        "Icon Size" => "Ukuran Ikon",
        "Dock Gap" => "Jarak Tepi Bawah",
        "DOCK TINT & SURFACE MATERIAL" => "WARNA KACA & MATERIAL DOCK",
        "Dock Tint" => "Warna Kaca",
        "Tint Palette" => "Palet Warna",
        "BEHAVIOR & VISUAL EFFECTS (7 TOGGLES)" => "PERILAKU & EFEK VISUAL (7 TOGGLE)",
        "Live Glass" => "Live Glass",
        "Win11 WGC capture (auto-OFF Win10)" => "Refraksi WGC Win11 (otomatis OFF di Win10)",
        "Icon Tiles" => "Ubin Ikon",
        "macOS squircle tile normalization" => "Normalisasi bentuk squircle macOS",
        "Auto-Hide" => "Sembunyi Otomatis",
        "Edge trigger 2px · delay 350ms" => "Pemicu tepi 2px · jeda 350ms",
        "Genie Minimize" => "Animasi Genie",
        "D3D11 128-row GPU mesh (560ms)" => "Mesh GPU D3D11 128-baris (560ms)",
        "Top 30 DIP bar · requires restart" => "Bilah atas 30 DIP · perlu mulai ulang",
        "Secondary Docks" => "Dock Sekunder",
        "Show dock on extra monitors" => "Tampilkan dock di monitor tambahan",
        "Reduce Motion" => "Kurangi Gerakan",
        "WCAG motion cap (0ms / 150ms)" => "Batas animasi WCAG (0ms / 150ms)",
        "Reset All" => "Reset Semua",
        "Reset MacDock settings to WinRust defaults?" => "Kembalikan pengaturan MacDock ke bawaan aman WinRust?",
        "Icon size, tint, and behavior return to safe defaults. Privacy toggles stay OFF and your pinned apps stay intact." => "Ukuran ikon, warna kaca, dan perilaku kembali ke bawaan aman. Pengaturan privasi tetap OFF dan aplikasi tersemat tidak dihapus.",
        "Cancel" => "Batal",
        "Live Dock Preview" => "Pratinjau Dock Langsung",
        "Invalid hex colour (#RRGGBB required)" => "Format warna hex tidak valid (wajib #RRGGBB)",
        "WinRust Integration, Hotkeys & Privacy" => "Integrasi WinRust, Pintasan & Privasi",
        "Deterministic conflict resolution, Ed25519 trust boundary, opt-in privacy & runtime hygiene" => "Resolusi konflik pintasan otomatis, batas kepercayaan Ed25519, privasi opt-in & kebersihan runtime",
        "SPOTLIGHT HOTKEY MODE" => "MODE PINTASAN SPOTLIGHT",
        "rust-search detected" => "rust-search terdeteksi",
        "rust-search not installed" => "rust-search tidak terpasang",
        "Alt+Space" => "Alt+Space",
        "Ctrl+Alt+Space" => "Ctrl+Alt+Space",
        "Disabled" => "Nonaktif",
        "Alt+Space is used by WinRust Search → Ctrl+Alt+Space" => "Alt+Space dipakai WinRust Search → Ctrl+Alt+Space",
        "Standalone mode — Spotlight uses Alt+Space" => "Mode mandiri — Spotlight aktif pada Alt+Space",
        "Spotlight hotkey is disabled" => "Pintasan Spotlight dinonaktifkan",
        "Could not register Alt+Space because another app (WinRust Search) already owns it. Switch back to Auto or Ctrl+Alt+Space." => "Gagal mendaftarkan Alt+Space karena sedang dipakai aplikasi lain (WinRust Search). Ubah kembali ke Otomatis atau Ctrl+Alt+Space.",
        "WinRust Managed Updates" => "Pembaruan Terkelola WinRust",
        "Ed25519 Verified" => "Terverifikasi Ed25519",
        "UpdateCheck=OFF" => "UpdateCheck=OFF",
        "Updated securely via WinRust Ed25519 Updater — external GitHub self-updater is disabled." => "Diperbarui aman melalui WinRust Ed25519 Updater — self-updater eksternal dinonaktifkan.",
        "PRIVACY & OPT-IN FEATURES" => "PRIVASI & FITUR OPT-IN",
        "Default OFF (Zero Cloud)" => "Bawaan OFF (Tanpa Cloud)",
        "AI Usage" => "Penggunaan AI",
        "Scan local ~/.claude & ~/.codex JSONL logs for desktop widget" => "Pindai log lokal ~/.claude & ~/.codex untuk widget desktop",
        "Claude OAuth" => "Claude OAuth",
        "Opt-in network query to api.anthropic.com (0 calls by default)" => "Kueri jaringan opt-in ke api.anthropic.com (0 panggilan bawaan)",
        "Desktop Widgets" => "Widget Desktop",
        "Disabled by default to prevent overlap with WinRust desktop" => "Dimatikan bawaan agar tidak menimpa desktop WinRust",
        "Guard: WinKeySpotlight = OFF (protects ReShell Win+1/2/3, Win+`, Win+I) · Weather Open-Meteo inactive" => "Penjaga: WinKeySpotlight = OFF (melindungi ReShell Win+1/2/3, Win+`, Win+I) · Cuaca Open-Meteo nonaktif",
        "DE-ELEVATION LAUNCH" => "PELUNCURAN DE-ELEVASI",
        "MEDIUM" => "MEDIUM",
        "STANDARD" => "STANDAR",
        "Child apps never inherit High IL Admin token" => "Aplikasi anak tidak pernah mewarisi hak Administrator",
        "MEMAUTO & ECO LOOPS" => "LOOP MEMAUTO & ECO",
        "SYNCED" => "SINKRON",
        "IDLE" => "SIAGA",
        "autopurge.txt (10s) & profile.txt (Game Mode)" => "autopurge.txt (10 dtk) & profile.txt (Mode Game)",
        "Ecosystem Contracts" => "Kontrak Ekosistem",
        "Restart required to apply startup-only settings" => "Perlu mulai ulang untuk menerapkan pengaturan startup",
        "Pending changes: MenuBar, AppSwitcher, or DesktopWidgets (uses --restart mutex handoff)" => "Perubahan tertunda: MenuBar, AppSwitcher, atau DesktopWidgets (transisi --restart aman)",
        "Windows 11 Liquid Glass active (WGC borderless capture)." => "Liquid Glass Windows 11 aktif (tangkapan WGC tanpa bingkai).",
        "Live Glass is disabled on Windows 10 to prevent the yellow capture border. Frosted translucent mode is active." => "Live Glass dimatikan otomatis di Windows 10 untuk mencegah bingkai kuning tangkapan layar. Mode frosted translucent aktif.",
        "Hardware GPU acceleration is unavailable (RDP/VM or driver reset). MacDock switched automatically to CPU Frosted mode." => "Akselerasi GPU tidak tersedia (RDP/VM atau reset driver). MacDock beralih otomatis ke mode CPU Frosted.",
        "Dock" => "Dock",
        "Size" => "Ukuran",
        "Magnification" => "Pembesaran Hover",
        "Distance from the screen edge" => "Jarak dari tepi layar",
        "Off" => "Mati",
        "On" => "Nyala",
        "Automatically hide the dock" => "Sembunyikan dock otomatis",
        "Show recent apps" => "Tampilkan app terbaru",
        "Show Downloads stack" => "Tampilkan tumpukan Unduhan",
        "Icons on rounded tiles" => "Ikon di atas kotak bulat",
        "Notification badges" => "Lencana notifikasi",
        "Menu Bar & Desktop" => "Menu Bar & Desktop",
        "Hide the Windows taskbar" => "Sembunyikan taskbar Windows",
        "Menu bar" => "Menu bar",
        "Battery percentage" => "Persentase baterai",
        "Docks on secondary monitors" => "Dock di monitor sekunder",
        "AI usage in the menu bar" => "Pemakaian AI di menu bar",
        "Claude limits from your Claude login" => "Batas Claude dari login Claude",
        "Tray icons in the menu bar" => "Ikon tray di menu bar",
        "Solid menu bar when a window is maximized" => "Menu bar solid saat jendela dimaksimalkan",
        "Desktop widgets" => "Widget desktop",
        "Mac-style Alt+Tab" => "Alt+Tab ala Mac",
        "Alt+Tab: windows on this screen only" => "Alt+Tab: jendela di layar ini saja",
        "Alt+Tab: one entry per window" => "Alt+Tab: satu entri per jendela",
        "restart" => "restart",
        "Animation" => "Animasi",
        "Appearance" => "Tampilan",
        "Menu Bar" => "Menu Bar",
        "Desktop" => "Desktop",
        "Glass" => "Kaca",
        "Genie effect when minimizing" => "Efek Genie saat minimize",
        "Minimize duration" => "Durasi minimize",
        "Magnification speed" => "Kecepatan pembesaran",
        "Dock show / hide speed" => "Kecepatan muncul dock",
        "Hide delay" => "Jeda sembunyi",
        "Reduce motion" => "Kurangi gerakan",
        "Bounce icons while apps open" => "Ikon memantul saat app dibuka",
        "Show windows through the glass" => "Tampilkan jendela di balik kaca",
        "Reduce motion snaps the dock instead of animating it. Turn the Genie effect off to minimize with the Windows animation." => "Kurangi gerakan membuat dock langsung berubah tanpa animasi. Matikan efek Genie untuk memakai animasi minimize bawaan Windows.",
        "Language" => "Bahasa",
        "Interface font" => "Font antarmuka",
        "Auto" => "Otomatis",
        "Glass tint" => "Warna kaca",
        "Tint colour" => "Warna",
        "Tint strength" => "Kekuatan warna",
        "None" => "Polos",
        "Dark" => "Gelap",
        "Light" => "Terang",
        "Colour" => "Warna",
        "Blue" => "Biru",
        "Purple" => "Ungu",
        "Pink" => "Merah muda",
        "Orange" => "Oranye",
        "Green" => "Hijau",
        "Custom…" => "Kustom…",
        "General" => "Umum",
        "Restart MacDock to apply the menu bar, widgets and Alt+Tab changes." => "Restart MacDock untuk menerapkan perubahan menu bar, widget dan Alt+Tab.",
        "Changes apply right away and are saved to config.json." => "Perubahan langsung berlaku dan tersimpan di config.json.",
        "Restart MacDock" => "Mulai Ulang MacDock",
        "Reset Animations" => "Reset Animasi",
        "Reset to Defaults" => "Reset ke Bawaan",
        "Click again to reset" => "Klik lagi untuk reset",
        "Fan out windows on hover" => "Kipas jendela saat hover",
        "Windows key opens Spotlight" => "Tombol Windows membuka Spotlight",
        // Wi-Fi
        "Wi-Fi is off" => "Wi-Fi mati",
        "Searching…" => "Mencari…",
        "No networks found" => "Tidak ada jaringan",
        "Other Networks" => "Jaringan Lain",
        "Wi-Fi Settings…" => "Pengaturan Wi-Fi…",
        "Connected" => "Terhubung",
        "Password" => "Kata sandi",
        "Join" => "Gabung",
        "Wrong password." => "Kata sandi salah.",
        "Not connected · using Ethernet" => "Tidak terhubung · memakai Ethernet",
        "Open config.json" => "Buka config.json",
        // calendar, widgets & window actions
        "December" => "Desember",
        "Event" => "Acara",
        "Enter MM-DD to repeat every year, or YYYY-MM-DD for a single date." => "Masukkan MM-DD untuk berulang tiap tahun, atau YYYY-MM-DD untuk satu tanggal.",
        "Set a date in Edit Widgets" => "Atur tanggal di Edit Widget",
        "Countdown" => "Hitung Mundur",
        "Restore" => "Pulihkan",
        "Maximize" => "Maksimalkan",
        "Close" => "Tutup",
        // network, tray, power & battery (DSG4-M03, M05, M06, M07, M09)
        "Ethernet" => "Ethernet",
        "Network" => "Jaringan",
        "Disconnected" => "Terputus",
        "No internet" => "Tanpa internet",
        "Action needed" => "Perlu tindakan",
        "Wi-Fi On" => "Wi-Fi nyala",
        "Wi-Fi Off" => "Wi-Fi mati",
        "Unavailable" => "Tidak tersedia",
        "Not connected" => "Tidak terhubung",
        "Not connected · Ethernet" => "Tidak terhubung · Ethernet",
        "Wi-Fi unavailable" => "Wi-Fi tidak tersedia",
        "Wi-Fi unavailable · using Ethernet" => "Wi-Fi tidak tersedia · memakai Ethernet",
        "Wi-Fi adapter not detected." => "Adaptor Wi-Fi tidak terdeteksi.",
        "Allow radio access in Settings › Privacy › Radios." => "Izinkan akses radio di Pengaturan › Privasi › Radio.",
        "Network Settings…" => "Pengaturan Jaringan…",
        "Checking Wi-Fi…" => "Memeriksa Wi-Fi…",
        "Turning on…" => "Menyalakan…",
        "Turning off…" => "Mematikan…",
        "Windows could not change Wi-Fi state" => "Windows tidak dapat mengubah status Wi-Fi",
        "Background apps" => "Aplikasi latar belakang",
        "Background apps in Control Center & Dock" => "Aplikasi latar belakang di Control Center & Dock",
        "Tray apps" => "Aplikasi tray",
        "No apps hidden in tray" => "Tidak ada aplikasi yang disembunyikan di tray",
        "Right-click a Dock icon → Hide in Tray" => "Klik kanan ikon Dock → Sembunyikan ke Tray",
        "Hide in Tray" => "Sembunyikan ke Tray",
        "Restore from Tray" => "Pulihkan dari Tray",
        "Restore all" => "Pulihkan semua",
        "Tray apps ({})" => "Aplikasi tray ({})",
        "Taskbar Settings…" => "Pengaturan Taskbar…",
        "The notification area could not be hosted." => "Area notifikasi tidak dapat dimuat.",
        "Nothing running in the background." => "Tidak ada yang berjalan di latar belakang.",
        "Power" => "Daya",
        "Restart" => "Mulai Ulang",
        "Shut Down" => "Matikan",
        "Restart now?" => "Mulai ulang sekarang?",
        "Shut down now?" => "Matikan sekarang?",
        "Shown in Control Center" => "Ditampilkan di Control Center",
        "Date & Time Settings…" => "Pengaturan Tanggal & Waktu…",
        "Edit Widgets…" => "Edit Widget…",
        "Saver" => "Hemat",
        "Battery" => "Baterai",
        "Charging" => "Mengisi daya",
        "Plugged in" => "Tersambung daya",
        "Low" => "Rendah",
        "Critical" => "Kritis",
        "On battery" => "Mode baterai",
        "Holding charge" => "Menahan daya",
        "Estimating…" => "Memperkirakan…",
        "Charging…" => "Mengisi daya…",
        "Fully charged" => "Terisi penuh",
        " remaining" => " tersisa",
        " until full" => " hingga penuh",
        // Grouped Apps (R1): 6 new
        "Recent" => "Terbaru",
        "Windows System" => "Sistem Windows",
        "Windows Tools" => "Alat Windows",
        "Windows Accessories" => "Aksesori Windows",
        "Internet & Browsers" => "Internet & Browser",
        "Search Results" => "Hasil Pencarian",
        // Dynamic Island 4-tab & HWMon (R4-R5): 12 new + 2 id-only
        "Music" => "Musik",
        "Hardware" => "Perangkat",
        "Hardware Monitor" => "Monitor Perangkat Keras",
        "Nothing playing" => "Tidak ada yang diputar",
        "No notifications" => "Tidak ada notifikasi",
        "Notifications require package identity" => "Notifikasi memerlukan identitas paket",
        "Notification access denied" => "Akses notifikasi ditolak",
        "Open Notification Center" => "Buka Pusat Notifikasi",
        "Notification Settings…" => "Pengaturan Notifikasi…",
        "Clear all" => "Hapus semua",
        "Click to switch drive" => "Klik untuk ganti drive",
        "No drives" => "Tidak ada drive",
        "Calendar" => "Kalender",
        "Today" => "Hari ini",
        // v3.1.0 M-D4 async & M-D8 PowerFly / Diagnostics keys
        "Timed out" => "Waktu habis",
        "DIAGNOSTICS & WATCHDOG" => "DIAGNOSTIK & WATCHDOG",
        "Open Crash/Hang Log" => "Buka Log Crash/Hang",
        "Click Trace" => "Jejak Klik",
        "Restart this PC?" => "Mulai ulang PC ini?",
        "Shut down this PC?" => "Matikan PC ini?",
        _ => return None,
    })
}

fn zh(s: &str) -> Option<&'static str> {
    Some(match s {
        // Control Center pages (0.8)
        "Output" => "输出",
        "No output devices" => "没有输出设备",
        "Built-in Display" => "内置显示器",
        "Looking for displays…" => "正在查找显示器…",
        "This display's brightness can't be changed from Windows (DDC/CI is off or unsupported)." => "无法从 Windows 调整此显示器的亮度（DDC/CI 已关闭或不受支持）。",
        "Display Settings…" => "显示设置…",
        "Sound Settings…" => "声音设置…",
        "Power Settings…" => "电源设置…",
        "Bluetooth Settings…" => "蓝牙设置…",
        "No Bluetooth adapter found." => "未找到蓝牙适配器。",
        "Bluetooth is off." => "蓝牙已关闭。",
        "My Devices" => "我的设备",
        "Looking for devices…" => "正在查找设备…",
        "No paired devices" => "没有已配对的设备",
        "Not Connected" => "未连接",
        "Energy Saver is on, so Windows runs at Efficiency until it turns off." => "节能模式已开启，Windows 将保持最佳能效，直到其关闭。",
        "Speakers" => "扬声器",
        "File" => "文件",
        "Edit" => "编辑",
        "View" => "显示",
        "Window" => "窗口",
        "Help" => "帮助",
        "Hide {}" => "隐藏 {}",
        "Quit {}" => "退出 {}",
        "{} Help" => "{} 帮助",
        "Update Available: MacDock {}…" => "发现新版本 MacDock {}…",
        "About This PC" => "关于这台电脑",
        "Check for MacDock Updates…" => "检查 MacDock 更新…",
        "System Settings…" => "系统设置…",
        "MacDock Settings…" => "MacDock 设置…",
        "Force Quit…" => "强制退出…",
        "Sleep" => "睡眠",
        "Restart…" => "重新启动…",
        "Shut Down…" => "关机…",
        "Lock Screen" => "锁定屏幕",
        "Quit MacDock" => "退出 MacDock",
        "Open MacDock at Login" => "登录时启动 MacDock",
        "Automatically Hide Dock" => "自动隐藏程序坞",
        "Show AI Usage" => "显示 AI 用量",
        "Show Battery Percentage" => "显示电池百分比",
        "Show Tray Icons" => "显示托盘图标",
        "Hide Others" => "隐藏其他应用",
        "New Window" => "新建窗口",
        "New Tab" => "新建标签页",
        "Open…" => "打开…",
        "Open" => "打开",
        "Run as administrator" => "以管理员身份运行",
        "Save" => "保存",
        "Save As…" => "另存为…",
        "Print…" => "打印…",
        "Close Window" => "关闭窗口",
        "Undo" => "撤销",
        "Redo" => "重做",
        "Cut" => "剪切",
        "Copy" => "复制",
        "Paste" => "粘贴",
        "Select All" => "全选",
        "Find…" => "查找…",
        "Emoji & Symbols" => "表情与符号",
        "Zoom In" => "放大",
        "Zoom Out" => "缩小",
        "Actual Size" => "实际大小",
        "Enter Full Screen" => "进入全屏",
        "Minimize" => "最小化",
        "Zoom" => "缩放",
        "Move to Left Half" => "移到屏幕左半边",
        "Move to Right Half" => "移到屏幕右半边",
        "Windows Tips" => "Windows 使用技巧",
        "Turn Hiding On" => "开启自动隐藏",
        "Turn Hiding Off" => "关闭自动隐藏",
        "Show Recent Apps" => "显示最近使用的应用",
        "Show Downloads Stack" => "显示下载文件堆栈",
        "Dock Settings…" => "程序坞设置…",
        "Keep in Dock" => "保留在程序坞中",
        "Remove from Dock" => "从程序坞移除",
        "Remove from Recents" => "从最近使用中移除",
        "Change Icon…" => "更改图标…",
        "Reset Icon" => "还原图标",
        "Quit" => "退出",
        "Open in Explorer" => "在文件资源管理器中打开",
        "Show in Explorer" => "在文件资源管理器中显示",
        "Open Downloads" => "打开下载文件夹",
        "No files" => "没有文件",
        "Empty Recycle Bin" => "清空回收站",
        "Search" => "搜索",
        "Loading apps…" => "正在加载应用…",
        "No Results" => "无结果",
        "Applications" => "应用程序",
        "Apps" => "应用",
        "Spotlight Search" => "聚焦搜索",
        "Application" => "应用程序",
        "Search the Web for" => "在网上搜索",
        "Utilities" => "实用工具",
        "Productivity & Finance" => "效率与财务",
        "Entertainment" => "娱乐",
        "Information & Reading" => "资讯与阅读",
        "Social" => "社交",
        "Creativity" => "创意",
        "Developer Tools" => "开发工具",
        "Games" => "游戏",
        "Other" => "其他",
        "All apps" => "所有应用",
        "Apps window" => "应用窗口",
        "Full screen" => "全屏",
        "MacDock Settings" => "MacDock 设置",
        "Live Apply" => "实时生效",
        "WinRust Mode" => "WinRust 模式",
        "PREFERENCES" => "偏好设置",
        "Appearance & Dock" => "外观与程序坞",
        "WinRust Integration" => "WinRust 集成",
        "Menu Bar & Flyouts" => "菜单栏与弹出面板",
        "Hotkeys & Switcher" => "快捷键与切换器",
        "Language & Font" => "语言与字体",
        "Appearance, Dock & Behavior" => "外观、程序坞与行为",
        "DOCK GEOMETRY" => "程序坞几何",
        "Icon Size" => "图标大小",
        "Dock Gap" => "程序坞间距",
        "DOCK TINT & SURFACE MATERIAL" => "程序坞着色与材质",
        "Dock Tint" => "程序坞着色",
        "Tint Palette" => "调色板",
        "BEHAVIOR & VISUAL EFFECTS (7 TOGGLES)" => "行为与视觉效果（7 项开关）",
        "Live Glass" => "实时玻璃",
        "Icon Tiles" => "图标底板",
        "Auto-Hide" => "自动隐藏",
        "Genie Minimize" => "神奇最小化",
        "Secondary Docks" => "副屏程序坞",
        "Reduce Motion" => "减弱动态效果",
        "Reset All" => "全部重置",
        "Cancel" => "取消",
        "WinRust Integration, Hotkeys & Privacy" => "WinRust 集成、快捷键与隐私",
        "SPOTLIGHT HOTKEY MODE" => "聚焦搜索快捷键模式",
        "rust-search detected" => "已检测到 rust-search",
        "Disabled" => "已禁用",
        "Alt+Space is used by WinRust Search → Ctrl+Alt+Space" => "Alt+Space 已被 WinRust Search 占用 → Ctrl+Alt+Space",
        "Standalone mode — Spotlight uses Alt+Space" => "独立模式 — 聚焦搜索使用 Alt+Space",
        "WinRust Managed Updates" => "WinRust 托管更新",
        "Ed25519 Verified" => "Ed25519 已验证",
        "PRIVACY & OPT-IN FEATURES" => "隐私与可选功能",
        "Default OFF (Zero Cloud)" => "默认关闭（零云端）",
        "Claude OAuth" => "Claude OAuth",
        "Desktop Widgets" => "桌面小组件",
        "DE-ELEVATION LAUNCH" => "降权启动",
        "MEMAUTO & ECO LOOPS" => "内存自动清理与节能循环",
        "Restart required to apply startup-only settings" => "需要重启以应用启动项设置",
        "Dock" => "程序坞",
        "Size" => "大小",
        "Magnification" => "图标放大",
        "Distance from the screen edge" => "距屏幕边缘的距离",
        "Off" => "关闭",
        "Automatically hide the dock" => "自动隐藏程序坞",
        "Show recent apps" => "显示最近使用的应用",
        "Show Downloads stack" => "显示下载文件堆栈",
        "Icons on rounded tiles" => "使用圆角图标底板",
        "Notification badges" => "通知角标",
        "Menu Bar & Desktop" => "菜单栏与桌面",
        "Hide the Windows taskbar" => "隐藏 Windows 任务栏",
        "Menu bar" => "菜单栏",
        "Battery percentage" => "电池百分比",
        "Docks on secondary monitors" => "在副显示器上显示程序坞",
        "AI usage in the menu bar" => "在菜单栏显示 AI 用量",
        "Claude limits from your Claude login" => "使用 Claude 账号获取额度",
        "Tray icons in the menu bar" => "在菜单栏显示托盘图标",
        "Solid menu bar when a window is maximized" => "窗口最大化时菜单栏显示为实色",
        "Desktop widgets" => "桌面小组件",
        "Mac-style Alt+Tab" => "Mac 风格的 Alt+Tab",
        "restart" => "需重启",
        "Animation" => "动画",
        "Appearance" => "外观",
        "Menu Bar" => "菜单栏",
        "Desktop" => "桌面",
        "Genie effect when minimizing" => "最小化时使用神奇效果",
        "Minimize duration" => "最小化动画时长",
        "Magnification speed" => "图标放大速度",
        "Dock show / hide speed" => "程序坞显示与隐藏速度",
        "Hide delay" => "隐藏延迟",
        "Reduce motion" => "减弱动态效果",
        "Bounce icons while apps open" => "打开应用时图标跳动",
        "Reduce motion snaps the dock instead of animating it. Turn the Genie effect off to minimize with the Windows animation." => "开启后，程序坞会直接切换状态。关闭神奇效果可使用 Windows 的最小化动画。",
        "Language" => "语言",
        "Auto" => "自动",
        "Glass tint" => "玻璃着色",
        "Tint colour" => "着色颜色",
        "Tint strength" => "着色强度",
        "None" => "无",
        "Light" => "浅色",
        "Blue" => "蓝色",
        "Purple" => "紫色",
        "Pink" => "粉色",
        "Orange" => "橙色",
        "Green" => "绿色",
        "Custom…" => "自定义…",
        "General" => "通用",
        "Restart MacDock to apply the menu bar, widgets and Alt+Tab changes." => "重启 MacDock 后，菜单栏、小组件和 Alt+Tab 的更改将生效。",
        "Changes apply right away and are saved to config.json." => "更改立即生效，并保存到 config.json。",
        "Restart MacDock" => "重启 MacDock",
        "Reset to Defaults" => "恢复默认设置",
        "Click again to reset" => "再次点击以重置",
        "Fan out windows on hover" => "悬停时展开窗口预览",
        "Windows key opens Spotlight" => "按 Windows 键打开聚焦搜索",
        "Reset Animations" => "重置动画",
        "Open config.json" => "打开 config.json",
        "On" => "开启",
        "Bluetooth" => "蓝牙",
        "Unavailable" => "不可用",
        "Dark Mode" => "深色模式",
        "Power Mode" => "电源模式",
        "Efficiency" => "最佳能效",
        "Balanced" => "平衡",
        "Performance" => "最佳性能",
        "Saver" => "节能",
        "Display" => "显示",
        "Sound" => "声音",
        "Not connected · Ethernet" => "未连接 · 使用以太网",
        "Not connected" => "未连接",
        "Turning on…" => "正在开启…",
        "Wi-Fi unavailable" => "Wi-Fi 不可用",
        "Wi-Fi unavailable · using Ethernet" => "Wi-Fi 不可用 · 正在使用以太网",
        "Network Settings…" => "网络设置…",
        "Checking Wi-Fi…" => "正在检测 Wi-Fi…",
        "Windows could not change Wi-Fi state" => "Windows 未能切换 Wi-Fi 状态",
        "Wi-Fi is off" => "Wi-Fi 已关闭",
        "Not connected · using Ethernet" => "未连接 · 使用以太网",
        "No access to Wi-Fi. Allow location for desktop apps in Settings › Privacy › Location." => "无法访问 Wi-Fi。请在 Windows 隐私设置中允许桌面应用访问位置。",
        "Searching…" => "正在搜索…",
        "No networks found" => "未找到网络",
        "Wrong password." => "密码错误。",
        "Other Networks" => "其他网络",
        "Password" => "密码",
        "Join" => "连接",
        "Connected" => "已连接",
        "Wi-Fi Settings…" => "Wi-Fi 设置…",
        "Notifications" => "通知",
        "Date & Time Settings…" => "日期和时间设置…",
        "Background apps" => "后台应用",
        "Background apps in Control Center & Dock" => "控制中心与程序坞中的后台应用",
        "Tray apps" => "托盘应用",
        "No apps hidden in tray" => "没有隐藏到托盘的应用",
        "Right-click a Dock icon → Hide in Tray" => "右键单击程序坞图标 → 隐藏到托盘",
        "Hide in Tray" => "隐藏到托盘",
        "Restore from Tray" => "从托盘恢复",
        "Restore all" => "全部恢复",
        "Tray apps ({})" => "托盘应用（{}）",
        "Taskbar Settings…" => "任务栏设置…",
        "The notification area could not be hosted." => "无法加载通知区域。",
        "Loading…" => "正在加载…",
        "Nothing running in the background." => "没有正在运行的后台应用。",
        "Battery" => "电池",
        "No battery" => "未检测到电池",
        "Charging" => "正在充电",
        "Plugged in" => "已接通电源",
        "Low" => "电量低",
        "On battery" => "使用电池",
        "Charging…" => "正在充电…",
        "Fully charged" => "已充满",
        "Holding charge" => "维持电量",
        "Estimating…" => "正在估算…",
        "DC in" => "直流输入",
        "Total draw" => "总功耗",
        "From battery" => "电池输出",
        "Into battery" => "电池输入",
        "adapter" => "电源适配器",
        "measured" => "实测",
        "estimated" => "估算",
        "charging" => "充电中",
        "Reading sensors…" => "正在读取传感器…",
        "AI Usage" => "AI 用量",
        "Reading logs…" => "正在读取日志…",
        "Sessions" => "会话",
        "Burning" => "使用中",
        "Idle" => "空闲",
        "Today" => "今天",
        "No Claude Code or Codex logs from the last 7 days." => "最近 7 天没有 Claude Code 或 Codex 日志。",
        "Total draw measured at the battery. Rest = everything besides CPU and GPU (screen, RAM, SSD, fans)." => "总功耗由电池实测。其他功耗包括屏幕、内存、固态硬盘和风扇等组件。",
        "On the adapter nothing measures the input, so it is CPU + GPU sensors plus the rest, learned while on battery." => "接通电源时无法测量输入功率。总功耗根据 CPU、GPU 传感器读数和电池供电时测得的其他功耗估算。",
        "Estimated: CPU + GPU sensors plus a default for the rest. Run on battery with this open for a minute to calibrate." => "总功耗根据 CPU、GPU 传感器和其他组件的默认功耗估算。使用电池供电并保持此面板打开一分钟即可校准。",
        "Read from local logs. Claude Code logs no limit: turn on ClaudeUsageOAuth in config.json for its real 5-hour and weekly limits, or set ClaudeLimit5h for an estimate." => "数据来自本地日志。可在 config.json 中开启 ClaudeUsageOAuth 以查看 Claude 的实际五小时和每周额度，或设置 ClaudeLimit5h 进行估算。",
        "Tokens from local logs. Claude limits from Anthropic's usage endpoint (your Claude Code login), Codex limits from its own reports." => "用量来自本地日志。Claude 额度通过已登录的 Claude Code 账号获取，Codex 额度来自其服务端报告。",
        "Read from local logs. Codex limits are its own server reports; Claude's percentage is estimated from ClaudeLimit5h." => "用量来自本地日志。Codex 额度来自服务端报告，Claude 百分比根据 ClaudeLimit5h 估算。",
        "unplugged" => "未接电源",
        "discharging" => "放电中",
        "idle" => "空闲",
        "active now" => "正在使用",
        "At this pace it lasts until the reset" => "按当前速度，额度可用到下次重置",
        "5 min" => "5 分钟",
        "30 min" => "30 分钟",
        "24 h ago" => "24 小时前",
        "now" => "现在",
        "tok/s" => "词元/秒",
        "AccessRevoked" => "访问权限已撤销",
        "InvalidCredential" => "凭据无效",
        "NetworkNotAvailable" => "网络不可用",
        "Timeout" => "连接超时",
        "UnsupportedAuthenticationProtocol" => "不支持此身份验证协议",
        "UnspecifiedFailure" => "未知错误",
        "the download does not match its checksum" => "下载文件的校验和不匹配",
        "the download is not a program" => "下载的文件不是有效的程序",
        "bad answer" => "服务器响应无效",
        "no Claude Code login" => "尚未登录 Claude Code",
        "unreadable credentials" => "无法读取登录凭据",
        "no OAuth token (API key login?)" => "未找到 OAuth 令牌，可能使用了 API 密钥登录",
        "login expired; open Claude Code to renew it" => "登录已过期，请打开 Claude Code 重新登录",
        "login rejected; open Claude Code to renew it" => "登录被拒绝，请打开 Claude Code 重新登录",
        "rate limited, retrying later" => "请求过于频繁，稍后重试",
        "unexpected answer" => "服务器响应格式异常",
        "no limits in the answer" => "服务器未返回额度信息",
        "network unavailable" => "网络不可用",
        "request failed" => "请求失败",
        "offline" => "网络已断开",
        "no answer" => "服务器未响应",
        "the download broke off" => "下载中断",
        "answer too large" => "响应内容过大",
        " until full" => "后充满",
        " remaining" => "可用",
        "GPU off" => "GPU 已关闭",
        "Rest —" => "其他 —",
        "Restart now?" => "现在重新启动电脑吗？",
        "Shut down now?" => "现在关闭电脑吗？",
        "File Explorer" => "文件资源管理器",
        "Session" => "会话",
        "Analog Clock" => "模拟时钟",
        "Digital Clock" => "数字时钟",
        "Calendar & Date" => "日历与日期",
        "System" => "系统",
        "Memory" => "内存",
        "Disk C:" => "C 盘",
        "Plugged In" => "已接通电源",
        "AC Power" => "交流电源",
        "Top Left" => "左上角",
        "Top Right" => "右上角",
        "Bottom Left" => "左下角",
        "Bottom Right" => "右下角",
        "Tile" => "组件",
        "Hidden" => "已隐藏",
        "System (CPU / RAM / Disk)" => "系统（处理器 / 内存 / 磁盘）",
        "Hide this tile" => "隐藏此组件",
        "Restore All Hidden Tiles" => "恢复所有隐藏组件",
        "Snap: Top Right" => "贴靠右上角",
        "Snap: Top Left" => "贴靠左上角",
        "Snap: Bottom Right" => "贴靠右下角",
        "Snap: Bottom Left" => "贴靠左下角",
        "Reset Widgets Layout" => "重置组件布局",
        "Recycle Bin" => "回收站",
        "Downloads" => "下载",
        "Launchpad" => "启动台",
        "Icons and images" => "图标和图片",
        "All files" => "所有文件",
        "Choose an icon" => "选择图标",
        "Weekly" => "每周",
        "Weekly Opus" => "Opus 每周",
        "Weekly Sonnet" => "Sonnet 每周",
        "5-hour" => "5 小时",
        "30-day" => "30 天",
        "Limit" => "用量",
        "Microsoft Store…" => "微软应用商店…",
        "SUNDAY" => "星期日",
        "MONDAY" => "星期一",
        "TUESDAY" => "星期二",
        "WEDNESDAY" => "星期三",
        "THURSDAY" => "星期四",
        "FRIDAY" => "星期五",
        "SATURDAY" => "星期六",
        "MacDock is running at low integrity, so it cannot reserve screen space or save settings.\n\nCopy macdock.exe to a normal folder (for example %LOCALAPPDATA%\\Programs\\MacDock) and start it from there." => "MacDock 正在低完整性级别下运行，无法预留屏幕空间或保存设置。\n\n请将 macdock.exe 复制到普通文件夹（例如 %LOCALAPPDATA%\\Programs\\MacDock），再从该位置启动。",
        "Interface font" => "界面字体",
        "Mission Control" => "任务视图",
        "Batteries" => "设备电量",
        "asleep" => "休眠中",
        "Show Batteries" => "显示设备电量",
        "Bluetooth & devices…" => "蓝牙和设备…",
        "No wireless devices found" => "未发现无线设备",
        "Wireless device batteries" => "无线设备电量",
        "Gamepad" => "游戏手柄",
        "Wireless device" => "无线设备",
        "Wireless mouse" => "无线鼠标",
        "Bluetooth device" => "蓝牙设备",
        "Headset" => "耳机",
        "Mouse" => "鼠标",
        "Keyboard" => "键盘",
        "Touchpad" => "触摸板",
        "Show windows through the glass" => "透过玻璃背景显示窗口",
        "Alt+Tab: windows on this screen only" => "Alt+Tab 仅显示当前屏幕的窗口",
        "Alt+Tab: one entry per window" => "Alt+Tab 每个窗口单独显示",
        "System Settings" => "系统设置",
        "Calculator" => "计算器",
        "Document" => "文档",
        "Folder" => "文件夹",
        "Bluetooth & devices" => "蓝牙和设备",
        "Network & internet" => "网络和 Internet",
        "Mobile hotspot" => "移动热点",
        "Airplane mode" => "飞行模式",
        "Proxy" => "代理",
        "Night light" => "夜间模式",
        "Graphics" => "图形",
        "Volume mixer" => "音量合成器",
        "Power & battery" => "电源和电池",
        "Storage" => "存储",
        "Multitasking" => "多任务处理",
        "Clipboard" => "剪贴板",
        "Remote Desktop" => "远程桌面",
        "Activation" => "激活",
        "Recovery" => "恢复",
        "Troubleshoot" => "疑难解答",
        "About" => "系统信息",
        "Personalization" => "个性化",
        "Background" => "背景",
        "Colors" => "颜色",
        "Themes" => "主题",
        "Lock screen" => "锁屏界面",
        "Taskbar" => "任务栏",
        "Fonts" => "字体",
        "Installed apps" => "已安装的应用",
        "Default apps" => "默认应用",
        "Startup apps" => "启动应用",
        "Optional features" => "可选功能",
        "Your info" => "账户信息",
        "Sign-in options" => "登录选项",
        "Date & time" => "日期和时间",
        "Language & region" => "语言和区域",
        "Printers & scanners" => "打印机和扫描仪",
        "Game Mode" => "游戏模式",
        "Accessibility" => "辅助功能",
        "Text size" => "文本大小",
        "Privacy & security" => "隐私和安全性",
        "Camera" => "摄像头",
        "Microphone" => "麦克风",
        "Location" => "位置",
        "Windows Update" => "Windows 更新",
        "Widget" => "小组件",
        "Widgets" => "小组件",
        "Add Widget" => "添加小组件",
        "Edit Widgets" => "编辑小组件",
        "Edit Widgets…" => "编辑小组件…",
        "Reset Widgets" => "重置小组件",
        "Done" => "完成",
        "No widgets yet. Add one below." => "还没有小组件，可在下方添加。",
        "Pick a widget on the left to set its colour and options." => "在左侧选择小组件，即可设置颜色和其他选项。",
        "Colour" => "颜色",
        "Enter MM-DD to repeat every year, or YYYY-MM-DD for a single date." => "输入 MM-DD 可每年重复，或输入 YYYY-MM-DD 表示单次日期。",
        "Open in Notepad" => "用记事本打开",
        "Label" => "标题",
        "Date" => "日期",
        "City" => "城市",
        "MM-DD or YYYY-MM-DD" => "MM-DD 或 YYYY-MM-DD",
        "e.g. Jakarta" => "例如：北京",
        "Layout" => "布局",
        "Columns" => "列数",
        "Glass" => "玻璃效果",
        "Corner" => "贴靠位置",
        "Moved by hand" => "手动定位",
        "Small" => "小",
        "Wide" => "宽",
        "Large" => "大",
        "Move Earlier" => "前移",
        "Move Later" => "后移",
        "Remove Widget" => "移除小组件",
        "Frosted" => "磨砂",
        "Clear" => "透明",
        "Dark" => "深色",
        "Tinted" => "着色",
        "Vivid" => "鲜明",
        "Calendar" => "日历",
        "Countdown" => "倒计时",
        "Set a date in Edit Widgets" => "请在“编辑小组件”中设置日期",
        "day to go" => "天后",
        "days to go" => "天后",
        "day ago" => "天前",
        "days ago" => "天前",
        "Now Playing" => "正在播放",
        "Not Playing" => "未在播放",
        "Turn on AI usage in the menu bar settings" => "请在菜单栏设置中开启 AI 用量显示",
        "tokens today" => "今日词元数",
        "Notes" => "便笺",
        "Click to write a note" => "点击写便笺",
        "Daily Tasks" => "每日任务",
        "Tasks" => "任务",
        "Click to add tasks" => "点击添加任务",
        "Weather" => "天气",
        "Set a city in Edit Widgets" => "请在“编辑小组件”中设置城市",
        "Can't get the weather" => "无法获取天气",
        "city not found" => "未找到该城市",
        "no reading" => "暂无温度数据",
        "Clearing up soon" => "即将放晴",
        "Mostly Clear" => "大部晴朗",
        "Partly Cloudy" => "晴间多云",
        "Cloudy" => "多云",
        "Fog" => "雾",
        "Light Drizzle" => "零星毛毛雨",
        "Drizzle" => "毛毛雨",
        "Freezing Drizzle" => "冻毛毛雨",
        "Light Rain" => "小雨",
        "Rain" => "雨",
        "Heavy Rain" => "大雨",
        "Freezing Rain" => "冻雨",
        "Snow" => "雪",
        "Light Showers" => "小阵雨",
        "Showers" => "阵雨",
        "Heavy Showers" => "强阵雨",
        "Snow Showers" => "阵雪",
        "Thunderstorm" => "雷暴",
        "January" => "1月",
        "February" => "2月",
        "March" => "3月",
        "April" => "4月",
        "May" => "5月",
        "June" => "6月",
        "July" => "7月",
        "August" => "8月",
        "September" => "9月",
        "October" => "10月",
        "November" => "11月",
        "December" => "12月",
        // widgets, window actions, network, power & settings (DSG4-M03..M10)
        "Event" => "事件",
        "Restore" => "还原",
        "Maximize" => "最大化",
        "Close" => "关闭",
        "Ethernet" => "以太网",
        "Network" => "网络",
        "Disconnected" => "已断开",
        "No internet" => "无网络",
        "Action needed" => "需要操作",
        "Wi-Fi On" => "Wi-Fi 已开启",
        "Wi-Fi Off" => "Wi-Fi 已关闭",
        "Wi-Fi adapter not detected." => "未检测到 Wi-Fi 适配器。",
        "Allow radio access in Settings › Privacy › Radios." => "请在“设置 › 隐私 › 无线电”中允许访问。",
        "Turning off…" => "正在关闭…",
        "Spotlight hotkey is disabled" => "聚焦搜索快捷键已禁用",
        "Power" => "电源",
        "Restart" => "重新启动",
        "Shut Down" => "关机",
        "Shown in Control Center" => "在控制中心显示",
        "Critical" => "电量极低",
        "Scan local ~/.claude & ~/.codex JSONL logs for desktop widget" => "扫描本地 ~/.claude 与 ~/.codex 日志用于桌面小组件",
        // Grouped Apps (R1): 6 new
        "Recent" => "最近使用",
        "Windows System" => "Windows 系统",
        "Windows Tools" => "Windows 工具",
        "Windows Accessories" => "Windows 附件",
        "Internet & Browsers" => "网络与浏览器",
        "Search Results" => "搜索结果",
        // Dynamic Island 4-tab & HWMon (R4-R5): 12 new ("Calendar" & "Today" already exist above)
        "Music" => "音乐",
        "Hardware" => "硬件",
        "Hardware Monitor" => "硬件监控",
        "Nothing playing" => "未在播放",
        "No notifications" => "暂无通知",
        "Notifications require package identity" => "通知需要应用包标识",
        "Notification access denied" => "通知权限被拒绝",
        "Open Notification Center" => "打开通知中心",
        "Notification Settings…" => "通知设置…",
        "Clear all" => "全部清除",
        "Click to switch drive" => "点击切换磁盘",
        "No drives" => "无可用磁盘",
        // v3.1.0 M-D4 async, M-D8 PowerFly / Diagnostics, & WinRust desktop copy
        "Disabled by default to prevent overlap with WinRust desktop" => "默认禁用，以避免与 WinRust 桌面重叠",
        "Timed out" => "请求超时",
        "DIAGNOSTICS & WATCHDOG" => "诊断与看门狗",
        "Open Crash/Hang Log" => "打开崩溃/卡死日志",
        "Click Trace" => "点击追踪",
        "Restart this PC?" => "重新启动此电脑？",
        "Shut down this PC?" => "关闭此电脑？",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_distinguishes_chinese_scripts() {
        for id in [0x0804, 0x1004, 0x0004, 0x7804] {
            assert_eq!(from_windows_ui_language(id), Lang::ZhCn);
        }
        for id in [0x0404, 0x0c04, 0x1404, 0x7c04, 0x0409] {
            assert_eq!(from_windows_ui_language(id), Lang::En);
        }
        assert_eq!(from_windows_ui_language(0x0421), Lang::Id);
        assert_eq!(resolve("zh-CN"), Lang::ZhCn);
    }

    #[test]
    fn falls_back_to_english() {
        set("id");
        assert_eq!(t("Copy"), "Salin");
        assert_eq!(t("Something new"), "Something new");
        assert_eq!(fill("Hide {}", "Chrome"), "Sembunyikan Chrome");
        set("zh-CN");
        assert_eq!(t("Copy"), "复制");
        assert_eq!(fill("Quit {}", "Chrome"), "退出 Chrome");
        set("en");
        assert_eq!(t("Copy"), "Copy");
        assert_eq!(fill("Quit {}", "Chrome"), "Quit Chrome");
    }

    #[test]
    fn settings_m07_m08_bilingual_keys_are_complete() {
        const REQUIRED_KEYS: &[(&str, &str)] = &[
            ("MacDock Settings", "Pengaturan MacDock"),
            ("Live Apply", "Terap Langsung"),
            ("WinRust Mode", "Mode WinRust"),
            ("PREFERENCES", "PREFERENSI"),
            ("Appearance & Dock", "Tampilan & Dock"),
            ("WinRust Integration", "Integrasi WinRust"),
            ("Menu Bar & Flyouts", "Menu Bar & Flyout"),
            ("Hotkeys & Switcher", "Pintasan & Switcher"),
            ("Language & Font", "Bahasa & Font"),
            ("Appearance, Dock & Behavior", "Tampilan, Dock & Perilaku"),
            ("DOCK GEOMETRY", "GEOMETRI DOCK"),
            ("Icon Size", "Ukuran Ikon"),
            ("Magnification", "Pembesaran Hover"),
            ("Dock Gap", "Jarak Tepi Bawah"),
            ("DOCK TINT & SURFACE MATERIAL", "WARNA KACA & MATERIAL DOCK"),
            ("None", "Polos"),
            ("Auto", "Otomatis"),
            ("Dark", "Gelap"),
            ("Light", "Terang"),
            ("Colour", "Warna"),
            ("Custom…", "Kustom…"),
            ("BEHAVIOR & VISUAL EFFECTS (7 TOGGLES)", "PERILAKU & EFEK VISUAL (7 TOGGLE)"),
            ("Live Glass", "Live Glass"),
            ("Icon Tiles", "Ubin Ikon"),
            ("Auto-Hide", "Sembunyi Otomatis"),
            ("Genie Minimize", "Animasi Genie"),
            ("Menu Bar", "Menu Bar"),
            ("Secondary Docks", "Dock Sekunder"),
            ("Reduce Motion", "Kurangi Gerakan"),
            ("Reset All", "Reset Semua"),
            ("Open config.json", "Buka config.json"),
            ("Reset MacDock settings to WinRust defaults?", "Kembalikan pengaturan MacDock ke bawaan aman WinRust?"),
            ("Cancel", "Batal"),
            ("Reset to Defaults", "Reset ke Bawaan"),
            ("WinRust Integration, Hotkeys & Privacy", "Integrasi WinRust, Pintasan & Privasi"),
            ("SPOTLIGHT HOTKEY MODE", "MODE PINTASAN SPOTLIGHT"),
            ("rust-search detected", "rust-search terdeteksi"),
            ("Disabled", "Nonaktif"),
            ("Alt+Space is used by WinRust Search → Ctrl+Alt+Space", "Alt+Space dipakai WinRust Search → Ctrl+Alt+Space"),
            ("Standalone mode — Spotlight uses Alt+Space", "Mode mandiri — Spotlight aktif pada Alt+Space"),
            ("WinRust Managed Updates", "Pembaruan Terkelola WinRust"),
            ("Ed25519 Verified", "Terverifikasi Ed25519"),
            ("PRIVACY & OPT-IN FEATURES", "PRIVASI & FITUR OPT-IN"),
            ("Default OFF (Zero Cloud)", "Bawaan OFF (Tanpa Cloud)"),
            ("AI Usage", "Penggunaan AI"),
            ("Claude OAuth", "Claude OAuth"),
            ("Desktop Widgets", "Widget Desktop"),
            ("DE-ELEVATION LAUNCH", "PELUNCURAN DE-ELEVASI"),
            ("MEMAUTO & ECO LOOPS", "LOOP MEMAUTO & ECO"),
            ("Restart required to apply startup-only settings", "Perlu mulai ulang untuk menerapkan pengaturan startup"),
            ("Restart MacDock", "Mulai Ulang MacDock"),
            (
                "Live Glass is disabled on Windows 10 to prevent the yellow capture border. Frosted translucent mode is active.",
                "Live Glass dimatikan otomatis di Windows 10 untuk mencegah bingkai kuning tangkapan layar. Mode frosted translucent aktif.",
            ),
        ];

        for &(en, expected_id) in REQUIRED_KEYS {
            assert_eq!(translate(Lang::En, en), en);
            assert_eq!(translate(Lang::Id, en), expected_id, "mismatched id copy for {en}");
            assert!(!translate(Lang::Id, en).trim().is_empty());
        }
    }

    #[test]
    fn r1_keys_removed_false_positives_kept_and_new_copy_complete() {
        let holiday = ["Christ", "mas"].concat();
        let removed = [
            holiday.clone(),
            format!("{holiday} theme"),
            format!("{}{} in the menu bar", "Sn", "ow"),
            format!("days until {holiday}"),
            format!("1 day until {holiday}"),
            format!("Merry {holiday}!"),
        ];
        for key in &removed {
            assert_eq!(id(key), None, "expected removed id key: {key}");
            assert_eq!(zh(key), None, "expected removed zh key: {key}");
        }

        // False-positive guards & preserved entries
        assert_eq!(translate(Lang::Id, "December"), "Desember");
        assert_eq!(translate(Lang::ZhCn, "December"), "12月");
        assert_eq!(translate(Lang::Id, "On"), "Nyala");
        assert_eq!(translate(Lang::ZhCn, "On"), "开启");
        assert_eq!(translate(Lang::Id, "Off"), "Mati");
        assert_eq!(translate(Lang::ZhCn, "Off"), "关闭");
        assert_eq!(translate(Lang::ZhCn, "Snow"), "雪");
        assert_eq!(translate(Lang::ZhCn, "Snow Showers"), "阵雪");
        assert_eq!(translate(Lang::ZhCn, "File Explorer"), "文件资源管理器");
        assert_eq!(translate(Lang::Id, "Not connected · using Ethernet"), "Tidak terhubung · memakai Ethernet");

        // New DSG4 trilingual keys (spot-check all domains)
        let checks = [
            ("Event", "Acara", "事件"),
            ("Countdown", "Hitung Mundur", "倒计时"),
            ("Set a date in Edit Widgets", "Atur tanggal di Edit Widget", "请在“编辑小组件”中设置日期"),
            ("Restore", "Pulihkan", "还原"),
            ("Maximize", "Maksimalkan", "最大化"),
            ("Close", "Tutup", "关闭"),
            ("Ethernet", "Ethernet", "以太网"),
            ("Network", "Jaringan", "网络"),
            ("Disconnected", "Terputus", "已断开"),
            ("No internet", "Tanpa internet", "无网络"),
            ("Action needed", "Perlu tindakan", "需要操作"),
            ("Wi-Fi On", "Wi-Fi nyala", "Wi-Fi 已开启"),
            ("Wi-Fi Off", "Wi-Fi mati", "Wi-Fi 已关闭"),
            ("Unavailable", "Tidak tersedia", "不可用"),
            ("Turning on…", "Menyalakan…", "正在开启…"),
            ("Turning off…", "Mematikan…", "正在关闭…"),
            ("Spotlight hotkey is disabled", "Pintasan Spotlight dinonaktifkan", "聚焦搜索快捷键已禁用"),
            ("Shown in Control Center", "Ditampilkan di Control Center", "在控制中心显示"),
            ("Power", "Daya", "电源"),
            ("Restart", "Mulai Ulang", "重新启动"),
            ("Shut Down", "Matikan", "关机"),
            ("Restart now?", "Mulai ulang sekarang?", "现在重新启动电脑吗？"),
            ("Shut down now?", "Matikan sekarang?", "现在关闭电脑吗？"),
            ("Saver", "Hemat", "节能"),
            ("Battery", "Baterai", "电池"),
            ("Charging", "Mengisi daya", "正在充电"),
            ("Plugged in", "Tersambung daya", "已接通电源"),
            ("Low", "Rendah", "电量低"),
            ("Critical", "Kritis", "电量极低"),
            ("On battery", "Mode baterai", "使用电池"),
            ("Holding charge", "Menahan daya", "维持电量"),
            ("Estimating…", "Memperkirakan…", "正在估算…"),
            ("Charging…", "Mengisi daya…", "正在充电…"),
            ("Fully charged", "Terisi penuh", "已充满"),
            (" remaining", " tersisa", "可用"),
            (" until full", " hingga penuh", "后充满"),
            ("Background apps", "Aplikasi latar belakang", "后台应用"),
            ("Date & Time Settings…", "Pengaturan Tanggal & Waktu…", "日期和时间设置…"),
            ("Edit Widgets…", "Edit Widget…", "编辑小组件…"),
        ];
        for (en, exp_id, exp_zh) in checks {
            assert_eq!(translate(Lang::Id, en), exp_id, "id mismatch for {en}");
            assert_eq!(translate(Lang::ZhCn, en), exp_zh, "zh mismatch for {en}");
        }
    }

    #[test]
    fn format_clock_text_trilingual_and_bounds() {
        assert_eq!(format_clock_text(Lang::Id, 3, 16, 12, "18:11"), "Rab 16 Des   18:11");
        assert_eq!(format_clock_text(Lang::En, 3, 16, 12, "18:11"), "Wed 16 Dec   18:11");
        assert_eq!(format_clock_text(Lang::ZhCn, 3, 16, 12, "18:11"), "12月16日 周三   18:11");
        // Out-of-range guards (wday wraps mod 7, month clamps 1..=12)
        assert_eq!(format_clock_text(Lang::Id, 7, 1, 0, "00:00"), "Min 1 Jan   00:00");
        assert_eq!(format_clock_text(Lang::En, 13, 31, 99, "23:59"), "Sat 31 Dec   23:59");
        assert_eq!(format_clock_text(Lang::ZhCn, 0, 5, 1, "09:05"), "1月5日 周日   09:05");
    }

    #[test]
    fn v3_apps_and_dynamic_island_copy_complete_and_no_optional_v1() {
        let checks = [
            // 6 R1 new
            ("Recent", "Terbaru", "最近使用"),
            ("Windows System", "Sistem Windows", "Windows 系统"),
            ("Windows Tools", "Alat Windows", "Windows 工具"),
            ("Windows Accessories", "Aksesori Windows", "Windows 附件"),
            ("Internet & Browsers", "Internet & Browser", "网络与浏览器"),
            ("Search Results", "Hasil Pencarian", "搜索结果"),
            // 12 R4-R5 new
            ("Music", "Musik", "音乐"),
            ("Hardware", "Perangkat", "硬件"),
            ("Hardware Monitor", "Monitor Perangkat Keras", "硬件监控"),
            ("Nothing playing", "Tidak ada yang diputar", "未在播放"),
            ("No notifications", "Tidak ada notifikasi", "暂无通知"),
            ("Notifications require package identity", "Notifikasi memerlukan identitas paket", "通知需要应用包标识"),
            ("Notification access denied", "Akses notifikasi ditolak", "通知权限被拒绝"),
            ("Open Notification Center", "Buka Pusat Notifikasi", "打开通知中心"),
            ("Notification Settings…", "Pengaturan Notifikasi…", "通知设置…"),
            ("Clear all", "Hapus semua", "全部清除"),
            ("Click to switch drive", "Klik untuk ganti drive", "点击切换磁盘"),
            ("No drives", "Tidak ada drive", "无可用磁盘"),
            // 2 id-only additions (zh retained)
            ("Calendar", "Kalender", "日历"),
            ("Today", "Hari ini", "今天"),
        ];
        for (en, exp_id, exp_zh) in checks {
            assert_eq!(translate(Lang::Id, en), exp_id, "id mismatch for {en}");
            assert_eq!(translate(Lang::ZhCn, en), exp_zh, "zh mismatch for {en}");
        }
        for opt in ["Dismiss", "Notifications unavailable", "Retry"] {
            assert_eq!(id(opt), None, "optional v1 key must remain absent in id: {opt}");
            assert_eq!(zh(opt), None, "optional v1 key must remain absent in zh: {opt}");
        }
    }
}

/// The time formatted per MacDock's clock options (or Windows Region > short time when `auto`).
pub fn hm(hour: u16, minute: u16) -> String {
    format_time_now(hour, minute, 0, false)
}

/// The time formatted per MacDock's clock options, including seconds when `ClockSeconds` is enabled.
pub fn hms(hour: u16, minute: u16, second: u16) -> String {
    format_time_now(hour, minute, second, CLOCK_SECS.load(Ordering::Relaxed))
}

fn format_time_now(hour: u16, minute: u16, second: u16, show_seconds: bool) -> String {
    let fmt = CLOCK_FMT.load(Ordering::Relaxed);
    #[cfg(windows)]
    {
        fn locale(kind: u32) -> String {
            let mut buf = [0u16; 80];
            let n = unsafe { windows::Win32::Globalization::GetLocaleInfoEx(windows::core::PCWSTR::null(), kind, Some(&mut buf)) };
            String::from_utf16_lossy(&buf[..(n.max(1) as usize - 1).min(buf.len())])
        }
        const LOCALE_SSHORTTIME: u32 = 0x79;
        const LOCALE_S1159: u32 = 0x28;
        const LOCALE_S2359: u32 = 0x29;
        let pattern = match fmt {
            1 => "HH:mm".to_string(),
            2 => "h:mm tt".to_string(),
            _ => locale(LOCALE_SSHORTTIME),
        };
        format_hms(&pattern, hour, minute, second, show_seconds, || {
            let m = locale(if hour < 12 { LOCALE_S1159 } else { LOCALE_S2359 });
            if m.trim().is_empty() && fmt == 2 {
                if hour < 12 { "AM".into() } else { "PM".into() }
            } else {
                m
            }
        })
    }
    #[cfg(not(windows))]
    {
        let pattern = match fmt {
            1 => "HH:mm",
            2 => "h:mm tt",
            _ => "HH:mm",
        };
        format_hms(pattern, hour, minute, second, show_seconds, || if hour < 12 { "AM".into() } else { "PM".into() })
    }
}

/// `hm` for a given short-time pattern ("h:mm tt", "HH:mm", "tt h:mm"...); `mark` gives the AM/PM text.
#[cfg_attr(not(test), allow(dead_code))]
fn format_hm(pattern: &str, hour: u16, minute: u16, mark: impl FnOnce() -> String) -> String {
    format_hms(pattern, hour, minute, 0, false, mark)
}

fn format_hms(pattern: &str, hour: u16, minute: u16, second: u16, show_seconds: bool, mark: impl FnOnce() -> String) -> String {
    let twelve = pattern.contains('h') && !pattern.contains('H');
    let pad = pattern.contains(if twelve { "hh" } else { "HH" }) || pattern.is_empty();
    let h = if twelve { (hour + 11) % 12 + 1 } else { hour };
    let t = match (pad, show_seconds) {
        (true, true) => format!("{h:02}:{minute:02}:{second:02}"),
        (false, true) => format!("{h}:{minute:02}:{second:02}"),
        (true, false) => format!("{h:02}:{minute:02}"),
        (false, false) => format!("{h}:{minute:02}"),
    };
    if !twelve {
        return t;
    }
    let mark = mark();
    let mark = mark.trim();
    if mark.is_empty() {
        t
    } else if pattern.find('t').is_some_and(|i| pattern.find('h').is_some_and(|j| i < j)) {
        format!("{mark}{t}") // zh-CN and others put it first, with no space ("下午3:05")
    } else {
        format!("{t} {mark}")
    }
}

#[cfg(test)]
mod hm_tests {
    use super::format_hm;
    #[test]
    fn follows_the_windows_time_pattern() {
        assert_eq!(format_hm("HH:mm", 9, 5, || "AM".into()), "09:05");
        assert_eq!(format_hm("H:mm", 9, 5, || "AM".into()), "9:05");
        assert_eq!(format_hm("h:mm tt", 0, 7, || "AM".into()), "12:07 AM");
        assert_eq!(format_hm("h:mm tt", 23, 42, || "PM".into()), "11:42 PM");
        assert_eq!(format_hm("hh:mm tt", 13, 0, || "PM".into()), "01:00 PM");
        assert_eq!(format_hm("tt h:mm", 15, 5, || "下午".into()), "下午3:05");
        assert_eq!(format_hm("h:mm", 12, 30, || String::new()), "12:30");
        assert_eq!(format_hm("", 8, 1, || "AM".into()), "08:01");
    }
}
