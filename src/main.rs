// WinRust installer (plugin-launcher.exe): a small dark Win32 window and a command line that install / remove the plugins.
// The plugin exes are embedded (payload.txt, build.rs); payload\ next to this exe wins over them. Needs admin (see app.manifest).
//   main.rs     the plugin table (PLUGINS) and shared state
//   install/    what each plugin changes in the system and how it is undone
//   cli.rs      the command line;  ui.rs  the window
#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
#[macro_use]
extern crate winrust_common;
use winrust_common as i18n;
mod cli;
mod install;
mod selection;
mod ui;
mod update;
use {cli::*, install::*, selection::*, ui::*, update::*};
use std::{
    cell::Cell,
    env, fs,
    io::Write,
    mem::{size_of, zeroed},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{
        Dwm::DwmSetWindowAttribute,
        Gdi::*,
        GdiPlus::{
            FillModeAlternate, GdipAddPathArc, GdipClosePathFigure, GdipCreateFromHDC, GdipCreatePath, GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath, GdipFillPath,
            GdipSetSmoothingMode, GdiplusStartup, GdiplusStartupInput, GpBrush, GpGraphics, GpPath, GpSolidFill, SmoothingModeAntiAlias,
        },
    },
    System::{Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE}, LibraryLoader::GetModuleHandleW},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const BG: u32 = rgb(32, 32, 32); // a dark setup wizard: charcoal page, near-black header, one lime accent
const PANEL: u32 = rgb(40, 40, 40);
const BORDER: u32 = rgb(62, 62, 62);
const TEXT: u32 = rgb(240, 240, 240);
const DIM: u32 = rgb(160, 160, 160);
const ACCENT: u32 = rgb(118, 185, 0);
const GOOD: u32 = winrust_common::style::GOOD;
const BAD: u32 = winrust_common::style::BAD;
const WM_DONE: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3; // not exported by windows-sys under the enabled features

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

/// A text in all languages (ru, en, ja, pt, zh) for static tables: `.get()` picks the current one.
#[derive(Clone, Copy)]
struct Tr(&'static str, &'static str, &'static str, &'static str, &'static str);
impl Tr {
    fn get(&self) -> &'static str {
        i18n::tables::extra(self.1, t!(self.0, self.1, ja: self.2, pt: self.3, zh: self.4))
    }
}

struct Plugin {
    name: &'static str,
    desc: Tr,
    warn: Tr, // shown in a confirmation box before install
    installed: fn() -> bool,
    actions: Option<(fn() -> Result<(), String>, fn() -> Result<(), String>)>, // (install, uninstall); None = stub
    settings: bool, // shows a gear button that opens the plugin's settings panel
    bulk: bool, // visible in the window and eligible for bulk install; false = command line only
    glyph: &'static str, // Segoe MDL2 Assets icon
}
const PLUGINS: &[Plugin] = &[
    Plugin {
        name: "rust-search",
        desc: Tr("Быстрый поиск файлов по NTFS (Alt+Space). Заменяет поиск Windows: служба WSearch отключается, SearchHost блокируется.", "Fast NTFS file search (Alt+Space). Replaces Windows Search: the WSearch service is disabled and SearchHost is blocked.", "NTFS の高速ファイル検索 (Alt+Space)。Windows 検索を置き換えます: WSearch サービスは無効になり、SearchHost はブロックされます。", "Pesquisa rápida de arquivos no NTFS (Alt+Espaço). Substitui a Pesquisa do Windows: o serviço WSearch é desativado e o SearchHost é bloqueado.", "基于 NTFS 的快速文件搜索（Alt+Space）。取代 Windows 搜索：停用 WSearch 服务并拦截 SearchHost。"),
        warn: Tr("Служба поиска Windows (WSearch) будет ОТКЛЮЧЕНА, SearchHost.exe заблокирован, строка поиска на панели задач скрыта: поиск в Пуске, Проводнике и Outlook перестанет работать.", "The Windows Search service (WSearch) will be DISABLED, SearchHost.exe blocked and the taskbar search box hidden: search in Start, Explorer and Outlook will stop working.", "Windows Search サービス (WSearch) が無効になり、SearchHost.exe がブロックされ、タスクバーの検索ボックスが非表示になります。スタート、エクスプローラー、Outlook での検索は動作しなくなります。", "O serviço Pesquisa do Windows (WSearch) será DESATIVADO, o SearchHost.exe bloqueado e a caixa de pesquisa da barra de tarefas ocultada: a pesquisa no Iniciar, no Explorer e no Outlook vai parar de funcionar.", "Windows 搜索服务（WSearch）将被停用，SearchHost.exe 被拦截，任务栏搜索框被隐藏：开始菜单、资源管理器和 Outlook 里的搜索将不再可用。"),
        installed: || prog_dir().join("rs.exe").is_file(),
        actions: Some((install, uninstall)),
        settings: false,
        bulk: true,
        glyph: "\u{E721}", // search
    },
    Plugin {
        name: "rtaskmgr-win32",
        desc: Tr("Диспетчер задач на Rust. Заменяет стандартный: Ctrl+Shift+Esc и запуск taskmgr.exe открывают его.", "A task manager in Rust. Replaces the stock one: Ctrl+Shift+Esc and launching taskmgr.exe open it.", "Rust 製のタスク マネージャー。標準のものを置き換えます: Ctrl+Shift+Esc や taskmgr.exe の起動でこちらが開きます。", "Um gerenciador de tarefas em Rust. Substitui o padrão: Ctrl+Shift+Esc e a execução do taskmgr.exe abrem este.", "用 Rust 写的任务管理器。取代系统自带的：Ctrl+Shift+Esc 和启动 taskmgr.exe 都会打开它。"),
        warn: Tr("Стандартный диспетчер задач будет ЗАМЕНЁН: любой запуск taskmgr.exe откроет rtaskmgr-win32.", "The stock Task Manager will be REPLACED: any launch of taskmgr.exe opens rtaskmgr-win32.", "標準のタスク マネージャーが置き換えられます: taskmgr.exe を起動すると rtaskmgr-win32 が開きます。", "O Gerenciador de Tarefas padrão será SUBSTITUÍDO: qualquer execução do taskmgr.exe abre o rtaskmgr-win32.", "系统自带的任务管理器将被替换：任何启动 taskmgr.exe 的操作都会打开 rtaskmgr-win32。"),
        installed: tm_installed,
        actions: Some((tm_install, tm_uninstall)),
        settings: false,
        bulk: true,
        glyph: "\u{E9D9}", // diagnostic
    },
    Plugin {
        name: "topbar",
        desc: Tr("Док Liquid Glass и строка меню в стиле macOS вместо панели задач Windows. Стандартная панель скрывается и возвращается при удалении. Вместе ставятся хоткеи рабочих столов (Win+1/2/3, Win+`); при активном rust-search Spotlight автоматически использует Ctrl+Alt+Space.", "macOS-style Liquid Glass Dock & Menu Bar replacing the Windows taskbar. The stock taskbar is hidden and restored on uninstall. Desktop hotkeys (Win+1/2/3, Win+`) are installed with it; Spotlight switches to Ctrl+Alt+Space automatically when rust-search is active.", "Windows タスクバーを置き換える macOS 風 Liquid Glass ドック＆メニューバー。標準のタスクバーは非表示になり、アンインストールで復元されます。デスクトップのホットキー (Win+1/2/3、Win+`) も導入され、rust-search 有効時は Spotlight が自動的に Ctrl+Alt+Space に切り替わります。", "Dock Liquid Glass e Barra de Menus estilo macOS no lugar da barra de tarefas do Windows. A barra padrão fica oculta e volta ao desinstalar. Atalhos de área de trabalho (Win+1/2/3, Win+`) vêm junto; com rust-search ativo, o Spotlight muda automaticamente para Ctrl+Alt+Space.", "取代 Windows 任务栏的 macOS 风格 Liquid Glass 程序坞与菜单栏。系统任务栏将被隐藏，卸载时自动恢复。同时安装桌面快捷键（Win+1/2/3、Win+`）；启用 rust-search 时，Spotlight 会自动切换为 Ctrl+Alt+Space。"),
        warn: Tr("Панель задач Windows будет СКРЫТА и заменена на MacDock (док Liquid Glass + строка меню macOS). Хоткеи рабочих столов (Win+1/2/3, Win+`) ставятся вместе.\n\nНастройка горячих клавиш: при активном rust-search (Alt+Space) Spotlight в MacDock автоматически переключается на Ctrl+Alt+Space.\n\nОткат и защита: удаление topbar или запуск topbar.exe --restore немедленно возвращает стандартную панель задач; сторожевой процесс ReShell восстановит её при сбое.", "The Windows taskbar will be HIDDEN and replaced by MacDock (Liquid Glass Dock + macOS Menu Bar). Desktop hotkeys (Win+1/2/3, Win+`) are installed with it.\n\nHotkey adjustment: Because rust-search uses Alt+Space, MacDock Spotlight automatically switches to Ctrl+Alt+Space when rust-search is active.\n\nRollback & Watchdog: Uninstalling topbar or running topbar.exe --restore immediately brings the stock Windows taskbar back. ReShell watchdog restores the taskbar automatically if MacDock exits unexpectedly.", "Windows のタスクバーは非表示になり、MacDock (Liquid Glass ドック + macOS メニューバー) に置き換わります。デスクトップのホットキー (Win+1/2/3、Win+`) も同時に導入されます。\n\nホットキー調整: rust-search (Alt+Space) が有効な場合、MacDock Spotlight は競合回避のため自動的に Ctrl+Alt+Space に切り替わります。\n\nロールバックと監視: topbar のアンインストールまたは topbar.exe --restore で標準タスクバーが即座に復元され、異常終了時も ReShell ウォッチドッグが自動復旧します。", "A barra de tarefas do Windows será OCULTADA e substituída pelo MacDock (Dock Liquid Glass + Barra de Menus macOS). Atalhos de área de trabalho (Win+1/2/3, Win+`) são instalados junto.\n\nAjuste de atalho: com o rust-search ativo em Alt+Space, o Spotlight do MacDock muda automaticamente para Ctrl+Alt+Space sem conflitos.\n\nRollback e Watchdog: desinstalar o topbar ou executar topbar.exe --restore restaura a barra original na hora; o watchdog ReShell também recupera automaticamente em caso de falha.", "Windows 任务栏将被隐藏，并替换为 MacDock（Liquid Glass 程序坞 + macOS 菜单栏）。同时安装桌面快捷键（Win+1/2/3、Win+`）。\n\n快捷键协调：启用 rust-search（Alt+Space）时，MacDock Spotlight 会自动切换至 Ctrl+Alt+Space 以避免冲突。\n\n回滚与守护：卸载 topbar 或运行 topbar.exe --restore 可立即恢复系统任务栏；若 MacDock 意外退出，ReShell 守护进程会自动恢复。"),
        installed: || bar_dir().join("topbar.exe").is_file(),
        actions: Some((bar_install, bar_uninstall)),
        settings: true,
        bulk: true,
        glyph: "\u{E700}", // menu
    },
    Plugin {
        name: RUST_EXPLORER,
        desc: Tr(
            "Оболочка и файлы Arke. Заменяет Проводник на Koimsurai/Arke (AGPL-3.0-only) и rs-desktop.exe для рабочего стола. Отключает explorer.exe как оболочку; нужны topbar и выход/вход.",
            "Arke shell & files. Replaces Explorer with Koimsurai/Arke (AGPL-3.0-only) + rs-desktop.exe for the desktop. Disables explorer.exe shell; requires topbar & sign out/in.",
            "Arke シェル＆ファイル。エクスプローラーを Koimsurai/Arke (AGPL-3.0-only) とデスクトップ用 rs-desktop.exe に置き換えます。explorer.exe シェルは無効になり、topbar とサインアウト/再サインインが必要です。",
            "Shell e arquivos Arke. Substitui o Explorer por Koimsurai/Arke (AGPL-3.0-only) + rs-desktop.exe para a área de trabalho. Desativa o shell explorer.exe; requer topbar e sair/entrar.",
            "Arke 外壳与文件。用 Koimsurai/Arke（AGPL-3.0-only）和用于桌面的 rs-desktop.exe 取代资源管理器。停用 explorer.exe 外壳；需要 topbar 且需注销并重新登录。"
        ),
        warn: Tr(
            "Проводник Windows будет ОТКЛЮЧЁН как оболочка. Koimsurai/Arke v0.13.2 отвечает за папки, Win+E и Корзину; rs-desktop.exe (MIT OR Apache-2.0) рисует обои, значки рабочего стола, Alt+F4 и --settings. Нужен topbar.\n\nВыйдите из системы и войдите снова после изменения ReplaceExplorer или NativeDesktop, чтобы избежать проблем с IME и Параметрами Windows.\n\nЛицензия и безопасность: Arke распространяется под AGPL-3.0-only (отдельно от MIT OR Apache-2.0 в WinRust). Загружается только с github.com/Koimsurai/Arke/releases (или проверенного локального комплекта) с проверкой SHA-256 + .minisig. Файл без подписи Authenticode (может появиться SmartScreen). Не используйте arke-explorer.com и github.com/arke-file-explorer.\n\nСистема и восстановление: отключает InventorySvc, переводит DoSvc в ручной режим и объединяет svchost (возвращается при удалении). При необходимости: Ctrl+Alt+Del > Диспетчер задач > Запустить новую задачу > explorer.exe, затем удалите плагин.",
            "Windows Explorer is DISABLED as the shell. Koimsurai/Arke v0.13.2 handles folders, Win+E, and Recycle Bin; rs-desktop.exe (MIT OR Apache-2.0) draws wallpaper, desktop icons, Alt+F4, and --settings. Requires topbar.\n\nSign out and sign back in after changing ReplaceExplorer or NativeDesktop to avoid IME or Windows Settings issues.\n\nLicense & security: Arke is AGPL-3.0-only (separate from WinRust's MIT OR Apache-2.0). Fetched only from github.com/Koimsurai/Arke/releases (or verified companion) via SHA-256 + .minisig. Binary is unsigned (SmartScreen may appear). Never use arke-explorer.com or github.com/arke-file-explorer.\n\nSystem & recovery: Sets InventorySvc disabled, DoSvc manual, and merges svchost (reverted on uninstall). If needed: Ctrl+Alt+Del > Task Manager > Run new task > explorer.exe, then uninstall.",
            "Windows エクスプローラーはシェルとして無効になります。Koimsurai/Arke v0.13.2 がフォルダー、Win+E、ごみ箱を担当し、rs-desktop.exe (MIT OR Apache-2.0) が壁紙、デスクトップ アイコン、Alt+F4、--settings を描画します。topbar が必要です。\n\nIME や Windows 設定の不具合を防ぐため、ReplaceExplorer または NativeDesktop の変更後はサインアウトして再サインインしてください。\n\nライセンスと安全性: Arke は AGPL-3.0-only (WinRust の MIT OR Apache-2.0 とは別個) です。github.com/Koimsurai/Arke/releases (または検証済みコンパニオン) のみから取得し、SHA-256 + .minisig を検証します。Authenticode 未署名のため SmartScreen が表示される場合があります。arke-explorer.com や github.com/arke-file-explorer は使用しないでください。\n\nシステムと復旧: InventorySvc を無効、DoSvc を手動にし、svchost を統合します (アンインストールで復元)。必要時: Ctrl+Alt+Del > タスク マネージャー > 新しいタスクの実行 > explorer.exe の後にアンインストールしてください。",
            "O Windows Explorer será DESATIVADO como shell. O Koimsurai/Arke v0.13.2 gerencia pastas, Win+E e Lixeira; o rs-desktop.exe (MIT OR Apache-2.0) desenha o papel de parede, ícones da área de trabalho, Alt+F4 e --settings. Requer topbar.\n\nSaia e entre novamente na sessão após alterar ReplaceExplorer ou NativeDesktop para evitar problemas de IME ou Configurações do Windows.\n\nLicença e segurança: Arke é AGPL-3.0-only (separado de MIT OR Apache-2.0 do WinRust). Obtido apenas de github.com/Koimsurai/Arke/releases (ou pacote verificado) com SHA-256 + .minisig. O binário não possui assinatura Authenticode (o SmartScreen pode aparecer). Nunca use arke-explorer.com ou github.com/arke-file-explorer.\n\nSistema e recuperação: desativa InventorySvc, coloca DoSvc em manual e mescla svchost (revertido ao desinstalar). Se precisar: Ctrl+Alt+Del > Gerenciador de Tarefas > Executar nova tarefa > explorer.exe e depois desinstale.",
            "Windows 资源管理器将作为外壳被停用。Koimsurai/Arke v0.13.2 负责文件夹、Win+E 和回收站；rs-desktop.exe（MIT OR Apache-2.0）负责绘制壁纸、桌面图标、Alt+F4 与 --settings。需要 topbar。\n\n更改 ReplaceExplorer 或 NativeDesktop 后请注销并重新登录，以避免输入法（IME）或 Windows 设置异常。\n\n许可与安全：Arke 采用 AGPL-3.0-only（独立于 WinRust 的 MIT OR Apache-2.0）。仅从 github.com/Koimsurai/Arke/releases（或经验证的离线包）获取并校验 SHA-256 + .minisig。官方二进制未进行 Authenticode 签名（可能弹出 SmartScreen）。切勿使用 arke-explorer.com 或 github.com/arke-file-explorer。\n\n系统与恢复：将 InventorySvc 设为禁用、DoSvc 设为手动并合并 svchost（卸载时还原）。需要时请按 Ctrl+Alt+Del > 任务管理器 > 运行新任务 > explorer.exe，然后卸载插件。"
        ),
        installed: rx_installed,
        actions: Some((rx_install, rx_uninstall)),
        settings: false,
        bulk: true,
        glyph: "\u{E8B7}", // folder
    },
    Plugin {
        name: "wiztree",
        desc: Tr("Анализ диска: карта занятого места (treemap) по MFT за секунды. Ярлык «WinRust Disk» в меню Пуск, запускается от администратора.", "Disk analysis: a treemap of used space from the MFT in seconds. A 'WinRust Disk' shortcut in the Start menu, runs as administrator.", "ディスク分析: MFT から使用領域のツリーマップを数秒で表示します。スタート メニューに「WinRust Disk」のショートカットが作られ、管理者として実行されます。", "Análise de disco: um treemap do espaço usado, a partir da MFT, em segundos. Um atalho 'WinRust Disk' no menu Iniciar, executado como administrador.", "磁盘分析：几秒内从 MFT 画出已用空间的矩形树图。开始菜单里有「WinRust Disk」快捷方式，以管理员身份运行。"),
        warn: Tr("Ничего системного не меняется: файл в Program Files и ярлык в меню Пуск.", "Nothing in the system is changed: a file in Program Files and a Start menu shortcut.", "システムは何も変更されません: Program Files 内のファイルとスタート メニューのショートカットのみです。", "Nada no sistema é alterado: um arquivo em Program Files e um atalho no menu Iniciar.", "不更改系统里的任何东西：只在 Program Files 里放一个文件，并建一个开始菜单快捷方式。"),
        installed: || wz_dir().join("wiztree.exe").is_file() || wz_old_install(),
        actions: Some((wz_install, wz_uninstall)),
        settings: false,
        bulk: true,
        glyph: "\u{EDA2}", // hard drive
    },
    Plugin {
        name: "photoview",
        desc: Tr("Просмотр фото: открывается мгновенно, листает папку стрелками, учитывает поворот из EXIF. Появляется в «Открыть с помощью» (по умолчанию не назначается).", "Photo viewer: opens instantly, browses the folder with the arrow keys, honors EXIF rotation. Appears in 'Open with' (not set as the default).", "フォト ビューアー: 一瞬で開き、矢印キーでフォルダー内を移動し、EXIF の回転情報に対応します。「プログラムから開く」に表示されます (既定にはなりません)。", "Visualizador de fotos: abre na hora, percorre a pasta com as setas e respeita a rotação EXIF. Aparece em 'Abrir com' (não vira o padrão).", "图片查看器：瞬间打开，用方向键浏览整个文件夹，遵循 EXIF 旋转信息。会出现在「打开方式」里（不会设为默认程序）。"),
        warn: Tr("Программа добавляется в «Открыть с помощью» для jpg, png, bmp, gif, tiff, webp, heic, avif. Приложением по умолчанию её делаете вы сами в Параметрах.", "The program is added to 'Open with' for jpg, png, bmp, gif, tiff, webp, heic, avif. You make it the default app yourself in Settings.", "jpg、png、bmp、gif、tiff、webp、heic、avif の「プログラムから開く」にプログラムが追加されます。既定のアプリにするのは設定で自分で行ってください。", "O programa é adicionado a 'Abrir com' para jpg, png, bmp, gif, tiff, webp, heic e avif. Você mesmo o define como app padrão nas Configurações.", "程序会被加入 jpg、png、bmp、gif、tiff、webp、heic、avif 的「打开方式」。要不要设为默认应用，由你在「设置」里决定。"),
        installed: || pv_dir().join("photoview.exe").is_file(),
        actions: Some((pv_install, pv_uninstall)),
        settings: false,
        bulk: true,
        glyph: "\u{E91B}", // picture
    },
    Plugin {
        name: "rust-settings",
        desc: Tr("Параметры на Rust: экран (разрешение, частота), звук (громкость), тема, о системе. Win+I и меню панели открывают их, а не Параметры Windows, поэтому Проводник не нужен. Остальные разделы открывают системные.", "Settings in Rust: display (resolution, refresh rate), sound (volume), theme, about. Win+I and the bar menus open it instead of Windows Settings, so Explorer is not needed. Other pages open the system ones.", "Rust 製の設定: ディスプレイ (解像度、リフレッシュ レート)、サウンド (音量)、テーマ、バージョン情報。Win+I とバーのメニューが Windows の設定の代わりにこれを開くため、エクスプローラーは不要です。その他のページはシステムの設定を開きます。", "Configurações em Rust: tela (resolução, taxa de atualização), som (volume), tema, sobre. Win+I e os menus da barra a abrem no lugar das Configurações do Windows, então o Explorer não é necessário. As outras páginas abrem as do sistema.", "用 Rust 写的设置：显示（分辨率、刷新率）、声音（音量）、主题、关于。Win+I 和栏上的菜单会打开它而不是 Windows 设置，因此不需要资源管理器。其它页面仍然打开系统自带的。"),
        warn: Tr("Ничего системного не меняется: файл в Program Files и ярлык «WinRust Settings» в меню Пуск. Win+I начинает открывать это окно; удалите плагин, и всё вернётся.", "Nothing in the system is changed: a file in Program Files and a 'WinRust Settings' Start menu shortcut. Win+I starts opening this window; uninstall the plugin and it goes back.", "システムは何も変更されません: Program Files 内のファイルと、スタート メニューの「WinRust Settings」ショートカットのみです。Win+I でこのウィンドウが開くようになります。プラグインをアンインストールすると元に戻ります。", "Nada no sistema é alterado: um arquivo em Program Files e um atalho 'WinRust Settings' no menu Iniciar. O Win+I passa a abrir esta janela; desinstale o plugin e ele volta ao normal.", "不更改系统里的任何东西：只在 Program Files 里放一个文件，并建一个「WinRust Settings」开始菜单快捷方式。Win+I 会开始打开这个窗口；卸载插件后就会恢复原状。"),
        installed: || st_dir().join("rust-settings.exe").is_file(),
        actions: Some((st_install, st_uninstall)),
        settings: false,
        bulk: true,
        glyph: "\u{E713}", // settings
    },
    Plugin {
        name: "rust-explorer-app",
        desc: Tr(
            "Файловый менеджер Arke. Отдельный Koimsurai/Arke v0.13.2 (AGPL-3.0-only) с ярлыком «Arke» в меню Пуск рядом с панелью задач Windows. Проводник остаётся; topbar не нужен.",
            "Arke file manager. Standalone Koimsurai/Arke v0.13.2 (AGPL-3.0-only) with an 'Arke' Start menu shortcut beside the Windows taskbar. Keeps Explorer; no topbar needed.",
            "Arke ファイル マネージャー。通常の Windows タスクバーと併用できる単体版 Koimsurai/Arke v0.13.2 (AGPL-3.0-only) で、スタート メニューに「Arke」を作成します。エクスプローラーは保持され、topbar は不要です。",
            "Gerenciador de arquivos Arke. Koimsurai/Arke v0.13.2 independente (AGPL-3.0-only) com atalho 'Arke' no menu Iniciar ao lado da barra de tarefas do Windows. Mantém o Explorer; sem topbar.",
            "Arke 文件管理器。独立版 Koimsurai/Arke v0.13.2（AGPL-3.0-only），在开始菜单添加「Arke」快捷方式，与 Windows 任务栏共存。保留资源管理器；无需 topbar。"
        ),
        warn: Tr(
            "Устанавливает Koimsurai/Arke v0.13.2 как отдельный файловый менеджер в %ProgramFiles%\\WinRust-Arke\\arke.exe с ярлыком «Arke» в меню Пуск. Проводник Windows, панель задач и привязки папок не меняются. topbar не требуется.\n\nЛицензия и источник: Arke распространяется под AGPL-3.0-only (отдельно от MIT OR Apache-2.0 в WinRust). Официальный источник: github.com/Koimsurai/Arke/releases (или проверенный локальный комплект).\n\nПроверка и SmartScreen: WinRust проверяет SHA-256 + .minisig (Ed25519 / BLAKE2b-512) перед установкой. Официальный файл без подписи Authenticode; при первом запуске может появиться Windows SmartScreen. Избегайте поддельных сайтов: arke-explorer.com, github.com/arke-file-explorer.",
            "Installs Koimsurai/Arke v0.13.2 as a standalone file manager in %ProgramFiles%\\WinRust-Arke\\arke.exe with an 'Arke' Start menu shortcut. Windows Explorer, the taskbar, and folder defaults stay unchanged. No topbar is needed.\n\nLicense & source: Arke is AGPL-3.0-only (separate from WinRust's MIT OR Apache-2.0). Official source: github.com/Koimsurai/Arke/releases (or verified companion).\n\nVerification & SmartScreen: WinRust verifies SHA-256 + .minisig (Ed25519 / BLAKE2b-512) before install. The official binary is unsigned (no Authenticode); Windows SmartScreen may appear on first run. Avoid fake sites: arke-explorer.com, github.com/arke-file-explorer.",
            "Koimsurai/Arke v0.13.2 を単体ファイル マネージャーとして %ProgramFiles%\\WinRust-Arke\\arke.exe に導入し、スタート メニューに「Arke」ショートカットを作成します。Windows エクスプローラー、タスクバー、フォルダー既定設定は変更されません。topbar も不要です。\n\nライセンスと配布元: Arke は AGPL-3.0-only (WinRust の MIT OR Apache-2.0 とは別個) です。公式配布元: github.com/Koimsurai/Arke/releases (または検証済みコンパニオン)。\n\n検証と SmartScreen: WinRust はインストール前に SHA-256 + .minisig (Ed25519 / BLAKE2b-512) を検証します。公式バイナリは Authenticode 未署名のため初回起動時に Windows SmartScreen が表示される場合があります。偽サイト arke-explorer.com や github.com/arke-file-explorer を避けてください。",
            "Instala o Koimsurai/Arke v0.13.2 como gerenciador de arquivos independente em %ProgramFiles%\\WinRust-Arke\\arke.exe com atalho 'Arke' no menu Iniciar. O Windows Explorer, a barra de tarefas e as associações de pastas permanecem inalterados. Não requer topbar.\n\nLicença e origem: Arke é AGPL-3.0-only (separado de MIT OR Apache-2.0 do WinRust). Fonte oficial: github.com/Koimsurai/Arke/releases (ou pacote verificado).\n\nVerificação e SmartScreen: o WinRust valida SHA-256 + .minisig (Ed25519 / BLAKE2b-512) antes de instalar. O binário oficial não tem assinatura Authenticode; o Windows SmartScreen pode aparecer na primeira execução. Evite sites falsos: arke-explorer.com, github.com/arke-file-explorer.",
            "将 Koimsurai/Arke v0.13.2 作为独立文件管理器安装到 %ProgramFiles%\\WinRust-Arke\\arke.exe，并在开始菜单创建「Arke」快捷方式。Windows 资源管理器、任务栏与文件夹默认关联保持不变，不需要 topbar。\n\n许可与来源：Arke 采用 AGPL-3.0-only（独立于 WinRust 的 MIT OR Apache-2.0）。官方来源：github.com/Koimsurai/Arke/releases（或经验证的离线包）。\n\n校验与 SmartScreen：WinRust 在安装前会校验 SHA-256 + .minisig（Ed25519 / BLAKE2b-512）。官方二进制未进行 Authenticode 签名，首次运行时可能弹出 Windows SmartScreen。切勿访问假冒站点：arke-explorer.com、github.com/arke-file-explorer。"
        ),
        installed: files_installed,
        actions: Some((files_install, files_uninstall)),
        settings: false,
        bulk: false, // an extra: never part of "express" or "install everything"
        glyph: "\u{E8B7}", // folder
    },
    Plugin {
        name: "wintools",
        desc: Tr("Свои Блокнот, Калькулятор, редактор реестра, Просмотр событий, Диспетчер устройств, Управление дисками, плеер и уведомления: ярлыки «WinRust …» в меню Пуск.", "Own Notepad, Calculator, Registry Editor, Event Viewer, Device Manager, Disk Management, media player and notifications: 'WinRust ...' Start menu shortcuts.", "独自のメモ帳、電卓、レジストリ エディター、イベント ビューアー、デバイス マネージャー、ディスクの管理、メディア プレーヤー、通知: スタート メニューの「WinRust …」ショートカットです。", "Bloco de Notas, Calculadora, Editor do Registro, Visualizador de Eventos, Gerenciador de Dispositivos, Gerenciamento de Disco, player e notificações próprios: atalhos 'WinRust ...' no menu Iniciar.", "自带的记事本、计算器、注册表编辑器、事件查看器、设备管理器、磁盘管理、媒体播放器和通知：开始菜单中的「WinRust …」快捷方式。"),
        warn: Tr("Блокнот, Калькулятор, regedit, Просмотр событий, Диспетчер устройств, Управление дисками и Windows Media Player будут ЗАМЕНЕНЫ на программы WinRust (через реестр, системные файлы не меняются). Удаление wintools всё возвращает.", "Notepad, Calculator, regedit, Event Viewer, Device Manager, Disk Management and Windows Media Player will be REPLACED by the WinRust ones (through the registry, system files stay). Uninstalling wintools brings them back.", "メモ帳、電卓、regedit、イベント ビューアー、デバイス マネージャー、ディスクの管理、Windows Media Player は WinRust のものに置き換えられます (レジストリ経由、システム ファイルは変更しません)。wintools を削除すると元に戻ります。", "Bloco de Notas, Calculadora, regedit, Visualizador de Eventos, Gerenciador de Dispositivos, Gerenciamento de Disco e Windows Media Player serão SUBSTITUÍDOS pelos do WinRust (pelo registro, os arquivos do sistema não mudam). Desinstalar o wintools restaura tudo.", "记事本、计算器、regedit、事件查看器、设备管理器、磁盘管理和 Windows Media Player 将被 WinRust 版本替换（通过注册表，系统文件不变）。卸载 wintools 即可恢复。"),
        installed: || wt_dir().join("wintools.exe").is_file(),
        actions: Some((wt_install, wt_uninstall)),
        settings: false,
        bulk: false, // new and barely tried: only on request
        glyph: "\u{E71D}", // apps
    },
    Plugin {
        name: "debloat",
        desc: Tr("Отключает мусор Windows: телеметрию, Copilot, Recall, рекламу в Пуске, фон Edge. Только обратимое, старые значения запоминаются.", "Disables Windows junk: telemetry, Copilot, Recall, Start menu ads, the Edge background. Reversible changes only, old values are remembered.", "Windows の不要なものを無効にします: テレメトリ、Copilot、Recall、スタート メニューの広告、Edge のバックグラウンド動作。元に戻せる変更のみで、元の値は記憶されます。", "Desativa o lixo do Windows: telemetria, Copilot, Recall, anúncios no menu Iniciar, o segundo plano do Edge. Apenas alterações reversíveis; os valores antigos são lembrados.", "关闭 Windows 的垃圾功能：遥测、Copilot、Recall、开始菜单广告、后台 Edge。只做可逆的改动，旧值会被记住。"),
        warn: Tr("Будут ОТКЛЮЧЕНЫ несколько служб (телеметрия, карты, отчёты об ошибках, диагностика и средства устранения неполадок, AI Fabric) и выставлены политики реестра (Copilot, Recall, реклама, фон Edge; Edge покажет «управляется организацией»). Старые значения сохраняются, uninstall debloat возвращает всё. Приложения не удаляются.", "Several services will be DISABLED (telemetry, maps, error reporting, diagnostics and troubleshooters, AI Fabric) and registry policies set (Copilot, Recall, ads, Edge background; Edge will show 'managed by your organization'). Old values are saved, uninstall debloat restores everything. No apps are removed.", "いくつかのサービス (テレメトリ、マップ、エラー報告、診断とトラブルシューティング ツール、AI Fabric) が無効になり、レジストリ ポリシー (Copilot、Recall、広告、Edge のバックグラウンド動作) が設定されます (Edge には「組織によって管理されています」と表示されます)。元の値は保存され、debloat をアンインストールするとすべて元に戻ります。アプリは削除されません。", "Vários serviços serão DESATIVADOS (telemetria, mapas, relatório de erros, diagnósticos e solucionadores de problemas, AI Fabric) e políticas de registro serão definidas (Copilot, Recall, anúncios, segundo plano do Edge; o Edge mostrará 'gerenciado pela sua organização'). Os valores antigos são salvos; desinstalar o debloat restaura tudo. Nenhum app é removido.", "将停用若干服务（遥测、地图、错误报告、诊断与疑难解答、AI Fabric），并设置注册表策略（Copilot、Recall、广告、后台 Edge；Edge 会显示「由你的组织管理」）。旧值会被保存，卸载 debloat 会全部还原。不会删除任何应用。"),
        installed: || db_dir().join("debloat.exe").is_file(),
        actions: Some((db_install, db_uninstall)),
        settings: false,
        bulk: false, // changes system behaviour: only on request, never as part of "install everything"
        glyph: "\u{EA18}", // shield
    },
    Plugin {
        name: "purge",
        desc: Tr("БЕЗВОЗВРАТНО удаляет предустановленный мусор, как Tiny11: Clipchamp, Новости, Погода, Xbox-оверлеи, Teams, Cortana, виджеты, Skype, Solitaire и др., а также задачи телеметрии. Отката нет.", "PERMANENTLY removes the bundled junk like Tiny11 does: Clipchamp, News, Weather, Xbox overlays, Teams, Cortana, Widgets, Skype, Solitaire and more, plus telemetry tasks. There is no undo.", "Tiny11 のように、プリインストールの不要なアプリを完全に削除します: Clipchamp、ニュース、天気、Xbox オーバーレイ、Teams、Cortana、ウィジェット、Skype、ソリティアなどと、テレメトリ タスク。元に戻すことはできません。", "Remove DE VEZ o lixo pré-instalado, como o Tiny11 faz: Clipchamp, Notícias, Clima, sobreposições do Xbox, Teams, Cortana, Widgets, Skype, Paciência e mais, além de tarefas de telemetria. Não há como desfazer.", "像 Tiny11 那样永久移除捆绑的垃圾：Clipchamp、新闻、天气、Xbox 覆盖层、Teams、Cortana、小组件、Skype、纸牌等等，还有遥测任务。无法撤销。"),
        warn: Tr("НЕОБРАТИМО: приложения будут удалены для всех пользователей и из образа (новые пользователи их тоже не получат), задачи телеметрии удалены. Вернуть можно только из Store или winget. Магазин, Параметры, Пуск, Калькулятор, Фото и среды выполнения не затрагиваются. OneDrive и Edge не входят: purge.exe --apply --onedrive --edge. Сначала посмотрите список: purge.exe без параметров ничего не меняет.", "IRREVERSIBLE: apps are removed for all users and from the image (new users will not get them), telemetry tasks are deleted. They come back only from the Store or winget. The Store, Settings, Start, Calculator, Photos and runtimes are not touched. OneDrive and Edge are not included: purge.exe --apply --onedrive --edge. Look at the list first: purge.exe with no arguments changes nothing.", "元に戻せません: アプリはすべてのユーザーから、およびイメージから削除され (新しいユーザーにも入りません)、テレメトリ タスクも削除されます。復活するのは Store または winget からのみです。Store、設定、スタート、電卓、フォト、ランタイムは対象外です。OneDrive と Edge は含まれません: purge.exe --apply --onedrive --edge。まず一覧を確認してください: 引数なしの purge.exe は何も変更しません。", "IRREVERSÍVEL: os apps são removidos para todos os usuários e da imagem (novos usuários não os receberão) e as tarefas de telemetria são excluídas. Eles só voltam pela Store ou pelo winget. A Store, as Configurações, o Iniciar, a Calculadora, o Fotos e os runtimes não são afetados. OneDrive e Edge não estão incluídos: purge.exe --apply --onedrive --edge. Veja a lista primeiro: o purge.exe sem argumentos não altera nada.", "不可逆：应用会对所有用户并从镜像中移除（新用户也不会再得到它们），遥测任务会被删除。只能从应用商店或 winget 装回来。应用商店、设置、开始菜单、计算器、照片和运行库不受影响。不包括 OneDrive 和 Edge：`purge.exe --apply --onedrive --edge`。先看清单：不带参数的 purge.exe 不会改动任何东西。"),
        installed: || pu_dir().join("purge.exe").is_file(),
        actions: Some((pu_install, pu_uninstall)),
        settings: false,
        bulk: false, // destructive and permanent: only on request, never as part of "install everything"
        glyph: "\u{E74D}", // delete
    },
];

static BUSY: AtomicBool = AtomicBool::new(false);
static JOB: AtomicUsize = AtomicUsize::new(usize::MAX); // what BUSY is working on: plugin index, or PLUGINS.len() = rollback
static INSTALLED: [AtomicBool; PLUGINS.len()] = [const { AtomicBool::new(false) }; PLUGINS.len()];
fn refresh() {
    for (p, f) in PLUGINS.iter().zip(&INSTALLED) {
        f.store((p.installed)(), Relaxed);
    }
}
// Initialized when the window opens. Refreshing installed state preserves the user's checkbox choices.
static SELECTED: [AtomicBool; PLUGINS.len()] = [const { AtomicBool::new(false) }; PLUGINS.len()];
static MSG: Mutex<(String, bool)> = Mutex::new((String::new(), true));
thread_local! { static SETTINGS: Cell<Option<usize>> = const { Cell::new(None) }; } // plugin whose settings panel is open
thread_local! { static HOVER: Cell<Option<usize>> = const { Cell::new(None) }; }

fn main() {
    winrust_common::error_log::log_info("plugin-launcher", &format!("startup version=v{}", env!("CARGO_PKG_VERSION")));
    let mut args: Vec<String> = Vec::new();
    let mut ui_preview: Option<String> = None;
    let mut it = env::args().skip(1).peekable();
    while let Some(a) = it.next() {
        if let Some(dir) = a.strip_prefix("--arke-bundle=") {
            if !dir.trim().is_empty() {
                set_companion_bundle_dir(Some(PathBuf::from(dir.trim())));
            }
        } else if a == "--arke-bundle" {
            if let Some(dir) = it.next().filter(|d| !d.trim().is_empty()) {
                set_companion_bundle_dir(Some(PathBuf::from(dir.trim())));
            }
        } else if let Some(mode) = a.strip_prefix("--ui-preview=") {
            if !mode.trim().is_empty() {
                ui_preview = Some(mode.trim().to_string());
            }
        } else if a == "--ui-preview" {
            if let Some(mode) = it.next().filter(|m| !m.trim().is_empty()) {
                ui_preview = Some(mode.trim().to_string());
            }
        } else {
            args.push(a);
        }
    }
    if !args.is_empty() {
        std::process::exit(cli(&args));
    }
    refresh();
    reset_selection();
    unsafe {
        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, zeroed());
        input.GdiplusVersion = 1;
        GdiplusStartup(&mut token, &input, null_mut());
        let hi = GetModuleHandleW(null());
        let cls = wide("WinRust");
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: cls.as_ptr(), ..zeroed() };
        RegisterClassW(&wc);
        let s = ui::scale();
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut r = RECT { left: 0, top: 0, right: (WIN_W * s) as i32, bottom: (WIN_H * s) as i32 };
        AdjustWindowRect(&mut r, style, 0);
        let title = wide("WinRust");
        let (wx, wy) = if ui_preview.is_some() { (120, 80) } else { (CW_USEDEFAULT, CW_USEDEFAULT) };
        let hwnd = CreateWindowExW(0, cls.as_ptr(), title.as_ptr(), style | WS_VISIBLE, wx, wy, r.right - r.left, r.bottom - r.top, null_mut(), null_mut(), hi, null());
        if let Some(ref mode) = ui_preview {
            ui::apply_ui_preview_state(hwnd, mode);
        } else {
            let h = hwnd as isize;
            thread::spawn(move || {
                if update::look_for_update().is_some() {
                    InvalidateRect(h as HWND, null(), 0);
                }
            });
        }
        DwmSetWindowAttribute(hwnd, 20, &1i32 as *const i32 as *const _, 4); // dark title bar
        DwmSetWindowAttribute(hwnd, 35, &ui::HEAD as *const u32 as *const _, 4); // caption colour = the header's (Win11; ignored on Win10)
        let mut m: MSG = zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}
