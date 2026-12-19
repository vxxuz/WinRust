//! Trial: the bar runs for a while from a temporary folder and is then closed and the taskbar put back. Nothing is
//! installed: no tasks, no Run keys, no services, no files left in Program Files.
use crate::*;


fn title() -> &'static str {
    t!("WinRust: пробный режим", "WinRust trial", ja: "WinRust: 試用", pt: "WinRust: teste", zh: "WinRust 试用", es: "Prueba de WinRust", de: "WinRust-Test", fr: "Essai WinRust", tr: "WinRust deneme sürümü", tw: "WinRust 試用")
}

pub(crate) fn trial_body(minutes: u64) -> String {
    tf!(
        "WinRust запущен на пробу на {minutes} мин: MacDock (док, строка меню и быстрые настройки).\n\nНажмите ОК, чтобы закончить раньше. Тогда MacDock закроется, а панель задач Windows сразу вернётся.",
        "WinRust is running as a trial for {minutes} min: MacDock (Dock, Menu Bar, and quick settings).\n\nPress OK to end it sooner. Then MacDock closes and the Windows taskbar comes back immediately.",
        ja: "WinRust を {minutes} 分間試用中です: MacDock (ドック、メニューバー、クイック設定)。\n\n早く終えるには OK を押してください。その後 MacDock が閉じ、Windows のタスクバーがすぐに戻ります。",
        pt: "A WinRust está em teste por {minutes} min: MacDock (Dock, Barra de Menus e configurações rápidas).\n\nPressione OK para terminar antes. Depois o MacDock fecha e a barra de tarefas do Windows volta imediatamente.",
        zh: "WinRust 正在试用 {minutes} 分钟：MacDock（程序坞、菜单栏和快速设置）。\n\n按“确定”可提前结束。之后 MacDock 会关闭，Windows 任务栏会立即恢复。",
        es: "WinRust se está ejecutando como prueba durante {minutes} min: MacDock (Dock, barra de menús y configuración rápida).\n\nPulsa Aceptar para terminarla antes. Entonces MacDock se cierra y la barra de tareas de Windows vuelve de inmediato.",
        de: "WinRust läuft {minutes} Min. im Testmodus: MacDock (Dock, Menüleiste und Schnelleinstellungen).\n\nKlicken Sie auf OK, um früher zu beenden. Danach schließt sich MacDock, und die Windows-Taskleiste kehrt sofort zurück.",
        fr: "WinRust fonctionne en mode d’essai pendant {minutes} min : MacDock (Dock, barre de menus et paramètres rapides).\n\nAppuyez sur OK pour mettre fin à l’essai plus tôt. MacDock se fermera et la barre des tâches Windows réapparaîtra immédiatement.",
        tr: "WinRust {minutes} dakika deneme modunda çalışıyor: MacDock (Dock, Menü Çubuğu ve hızlı ayarlar).\n\nDaha erken bitirmek için Tamam'a bas. MacDock kapanınca Windows görev çubuğu hemen geri gelecek.",
        tw: "WinRust 正在試用 {minutes} 分鐘：MacDock（Dock、選單列與快速設定）。\n\n按「確定」可提前結束。結束後 MacDock 將會關閉，並立即恢復原本的 Windows 工作列。"
    )
}

pub(crate) fn trial(minutes: u64) -> Result<String, String> {
    if bar_dir().join("topbar.exe").is_file() || !winrust_common::proc::pids("topbar.exe").is_empty() {
        return Err(t!("topbar уже установлен: пробный режим не нужен", "topbar is already installed: no trial needed", ja: "topbar は既にインストール済みです: 試用は不要です", pt: "o topbar já está instalado: não precisa de teste", zh: "topbar 已安装：无需试用", es: "topbar ya está instalado: no hace falta la prueba", de: "topbar ist bereits installiert: Kein Test nötig", fr: "topbar est déjà installé : aucun essai n’est nécessaire", tr: "topbar zaten yüklü: denemeye gerek yok", tw: "topbar 已安裝：無須試用").into());
    }
    // the folder of with_payload: under Program Files, so a user process cannot swap the exe while it runs
    with_payload(&["topbar.exe"], |d| {
        let bar = d.join("topbar.exe");
        if !winrust_common::launch::program(&bar.to_string_lossy()) {
            return Err(t!("не удалось запустить topbar", "could not start topbar", ja: "topbar を起動できませんでした", pt: "não foi possível iniciar o topbar", zh: "无法启动 topbar", es: "no se pudo iniciar topbar", de: "topbar konnte nicht gestartet werden", fr: "impossible de démarrer topbar", tr: "topbar başlatılamadı", tw: "無法啟動 topbar").into());
        }
        log(&format!("trial: {minutes} min"));
        // the box ends the trial early; after `minutes` it is closed for the user
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(minutes * 60));
            unsafe {
                let h = FindWindowW(null(), wide(title()).as_ptr());
                if !h.is_null() {
                    PostMessageW(h, WM_CLOSE, 0, 0);
                }
            }
        });
        let text = trial_body(minutes);
        unsafe { MessageBoxW(null_mut(), wide(&text).as_ptr(), wide(title()).as_ptr(), MB_OK | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND) };
        let _ = run("taskkill", &["/f", "/im", "topbar.exe"]);
        run(&bar.to_string_lossy(), &["--restore"])?; // the killed bar cannot put the taskbar back itself
        log("trial: ended");
        Ok(t!("Пробный режим закончен, всё как было", "Trial ended, everything is as it was", ja: "試用を終了しました。すべて元どおりです", pt: "Teste encerrado, tudo está como antes", zh: "试用已结束，一切恢复原样", es: "Prueba terminada, todo está como antes", de: "Testmodus beendet, alles ist wieder wie vorher", fr: "L’essai est terminé, tout est revenu à l’état initial", tr: "Deneme bitti; her şey eski hâlinde", tw: "試用已結束，一切已恢復原狀").into())
    })
}

/// "15" from `try 15`: 1..=120 minutes, 15 by default.
pub(crate) fn minutes(arg: Option<&str>) -> Option<u64> {
    match arg {
        None => Some(15),
        Some(a) => a.parse().ok().filter(|m| (1..=120).contains(m)),
    }
}

