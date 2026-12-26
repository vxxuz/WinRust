//! topbar: MacDock (Liquid Glass Dock + macOS Menu Bar) replacing the Windows taskbar, plus reshell hotkeys and the PowerShell profile block.
use crate::*;

#[allow(dead_code)]
pub(crate) const FILE_ATTRIBUTE_REPARSE_POINT_FLAG: u32 = 0x0400;

pub(crate) fn bar_dir() -> PathBuf {
    program_files().join("topbar")
}

pub(crate) const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

// topbar.cfg next to topbar.exe (the bar re-reads it every few seconds). Missing file = OneDrive hidden.
pub(crate) fn cfg_path() -> PathBuf {
    bar_dir().join("topbar.cfg")
}

pub(crate) fn od_hidden() -> bool {
    fs::read_to_string(cfg_path()).map_or(true, |c| !c.contains("hide_onedrive=0"))
}

pub(crate) fn set_od_hidden(v: bool) -> Result<(), String> {
    fs::create_dir_all(bar_dir()).and_then(|_| fs::write(cfg_path(), format!("hide_onedrive={}\n", v as u8))).map_err(|e| e.to_string())
}

/// SEC-04: escapes single quotes for PowerShell single-quoted literals (`'` -> `''`).
pub(crate) fn ps_single_quote_escape(value: &str) -> String {
    value.replace('\'', "''")
}

/// SEC-04: encodes a PowerShell script as UTF-16LE Base64 for `-EncodedCommand`.
pub(crate) fn ps_encode_utf16le_base64(script: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = String::with_capacity(utf16.len().div_ceil(3) * 4);
    for chunk in utf16.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}

/// SEC-09: checks whether Win32 file attributes include `FILE_ATTRIBUTE_REPARSE_POINT` (symlink/junction).
#[allow(dead_code)]
pub(crate) fn is_reparse_point_attributes(attrs: u32) -> bool {
    (attrs & FILE_ATTRIBUTE_REPARSE_POINT_FLAG) != 0
}

/// SEC-09: PowerShell preamble refusing to read, write, or remove `$PROFILE` if either its parent directory or file is a reparse point.
pub(crate) fn ps_reparse_guard() -> &'static str {
    r"$d=Split-Path -Parent $p; foreach($cand in @($d,$p)){if($cand -and (Test-Path -LiteralPath $cand)){$it=Get-Item -LiteralPath $cand -Force -ErrorAction Stop; if(($it.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw ('SEC-09: refused reparse point: ' + $cand)}}};"
}

/// SEC-04: builds the Scheduled Task registration script with safe single-quote escaping and explicit `-Priority 4`.
pub(crate) fn build_topbar_task_script(user_prelude: &str, exe: &Path) -> String {
    let escaped = ps_single_quote_escape(&exe.to_string_lossy());
    format!(
        "{user_prelude} Register-ScheduledTask -TaskName topbar -Force -Action (New-ScheduledTaskAction -Execute '{escaped}') -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $u) -Principal (New-ScheduledTaskPrincipal -UserId $u -LogonType Interactive -RunLevel Highest) -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -Priority 4) | Out-Null"
    )
}

fn run_ps_encoded(shell: &str, script: &str) -> Result<(), String> {
    let encoded = ps_encode_utf16le_base64(script);
    run(shell, &["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
}

// PowerShell profile block (profile.ps1 next to this file: zoxide, grep->rg, ll->eza, cat->bat) that lives exactly as long as topbar is installed.
// Written to Windows PowerShell 5.1 and, if installed, pwsh 7 (each has its own $PROFILE).
// The profile is the signed-in user's (session.rs), also when UAC was answered with another administrator.
pub(crate) fn ps_strip() -> String {
    format!(
        r"{} {} $t=[string]$(if(Test-Path -LiteralPath $p){{Get-Content -LiteralPath $p -Raw}}); $t=[regex]::Replace($t,'(?s)# >>> topbar >>>.*?# <<< topbar <<<\r?\n?','');",
        profile_path(),
        ps_reparse_guard()
    )
}
pub(crate) const PS_BLOCK: &str = include_str!("profile.ps1");
pub(crate) const SHELLS: [&str; 2] = ["powershell", "pwsh"];

pub(crate) fn profile_install() -> Result<(), String> {
    shells_run(&format!(
        "{}$b=@'\n{PS_BLOCK}'@; New-Item -Force -ItemType Directory -Path (Split-Path -Parent $p) | Out-Null; {} Set-Content -LiteralPath $p ($t.TrimEnd() + [Environment]::NewLine + $b) -Encoding utf8",
        ps_strip(),
        ps_reparse_guard()
    ))
}

pub(crate) fn profile_uninstall() -> Result<(), String> {
    // delete the file if nothing but our block was in it
    shells_run(&format!(
        "{} if($t.Trim()){{Set-Content -LiteralPath $p $t -Encoding utf8}}elseif(Test-Path -LiteralPath $p){{Remove-Item -LiteralPath $p}}",
        ps_strip()
    ))
}

/// Runs `script` in every shell via `-EncodedCommand` (SEC-04). Only the first (always present) can fail the call: a missing pwsh is not an error.
pub(crate) fn shells_run(script: &str) -> Result<(), String> {
    let r = run_ps_encoded(SHELLS[0], script);
    let _ = run_ps_encoded(SHELLS[1], script);
    r
}

pub(crate) fn bar_install() -> Result<(), String> {
    with_payload(&["topbar.exe", "rs-du.exe", "reshell.exe"], |d| {
        let dst = bar_dir().join("topbar.exe");
        let _ = run("taskkill", &["/f", "/im", "topbar.exe"]);
        fs::create_dir_all(bar_dir()).map_err(|e| e.to_string())?;
        put(&d.join("topbar.exe"), &dst)?;
        fs::create_dir_all(tm_dir()).map_err(|e| e.to_string())?;
        put(&d.join("rs-du.exe"), &tm_dir().join("rs-du.exe"))?; // topbar menu "Чистильщик диска"
        let rsh = bar_dir().join("reshell.exe"); // Win+1/2/3 desktop hotkeys, no args = hotkeys
        let _ = run("taskkill", &["/f", "/im", "reshell.exe"]);
        put(&d.join("reshell.exe"), &rsh)?;
        if logon_task("reshell", &rsh) {
            let _ = run("reg", &["delete", RUN_KEY, "/v", "reshell", "/f"]);
        } else {
            run("reg", &["add", RUN_KEY, "/v", "reshell", "/t", "REG_SZ", "/d", &format!("\"{}\"", rsh.display()), "/f"])?; // fallback
        }
        let _ = winrust_common::launch::program(&rsh.to_string_lossy());
        run(&dst.to_string_lossy(), &["--restore"])?; // clean state in case a killed instance left the taskbar hidden
        // The bar runs elevated (a task with the highest run level starts it at logon without a UAC prompt): that lets it close
        // elevated windows and click elevated apps' tray icons. It starts everything else through explorer, i.e. unelevated.
        // Fallback when the task cannot be made: the plain Run key and a normal-rights bar.
        let task = build_topbar_task_script(&task_user(), &dst);
        if run_ps_encoded("powershell", &task).is_ok() && run("schtasks", &["/run", "/tn", "topbar"]).is_ok() {
            let _ = run("reg", &["delete", RUN_KEY, "/v", "topbar", "/f"]);
        } else {
            WARN.lock().unwrap_or_else(|e| e.into_inner()).push(t!("задача topbar не создана: запуск через Run, без прав администратора", "topbar task was not created: it starts via Run, without administrator rights", ja: "topbar タスクを作成できませんでした: 管理者権限なしで Run 経由で起動します", pt: "a tarefa topbar não foi criada: ela inicia pelo Run, sem direitos de administrador", zh: "topbar 计划任务未创建：它将通过 Run 启动，没有管理员权限", es: "no se creó la tarea topbar: se inicia mediante Run, sin permisos de administrador", de: "Aufgabe topbar wurde nicht erstellt: Sie startet über Run, ohne Administratorrechte", fr: "la tâche topbar n’a pas été créée : elle démarre via Run, sans droits d’administrateur", tr: "topbar görevi oluşturulamadı: yönetici izni olmadan Çalıştır üzerinden başlayacak", tw: "未建立 topbar 排程工作：它將透過 Run 機碼啟動，且不具系統管理員權限").into());
            run("reg", &["add", RUN_KEY, "/v", "topbar", "/t", "REG_SZ", "/d", &format!("\"{}\"", dst.display()), "/f"])?;
            let _ = winrust_common::launch::program(&dst.to_string_lossy()); // normal user token, like rs-launcher
        }
        soft(t!("профиль PowerShell не записан", "PowerShell profile was not written", ja: "PowerShell プロファイルを書き込めませんでした", pt: "o perfil do PowerShell não foi gravado", zh: "PowerShell 配置文件未写入", es: "no se escribió el perfil de PowerShell", de: "Das PowerShell-Profil wurde nicht geschrieben", fr: "le profil PowerShell n’a pas été écrit", tr: "PowerShell profili yazılamadı", tw: "未寫入 PowerShell 設定檔"), profile_install()); // a shell nicety, must not fail the bar install
        soft("LibreHardwareMonitor", lhm_install());
        Ok(())
    })
}

pub(crate) fn bar_uninstall() -> Result<(), String> {
    let _ = run("reg", &["delete", RUN_KEY, "/v", "topbar", "/f"]);
    let _ = run("schtasks", &["/delete", "/tn", "topbar", "/f"]);
    let _ = run("reg", &["delete", RUN_KEY, "/v", "reshell", "/f"]);
    let _ = run("schtasks", &["/delete", "/tn", "reshell", "/f"]);
    let _ = run("taskkill", &["/f", "/im", "reshell.exe"]);
    let _ = run("taskkill", &["/f", "/im", "topbar.exe"]);
    lhm_uninstall();
    let _ = profile_uninstall();
    let topbar_exe = bar_dir().join("topbar.exe");
    let r = if topbar_exe.is_file() {
        run(&topbar_exe.to_string_lossy(), &["--restore"]) // a killed bar cannot restore the taskbar itself
    } else {
        Ok(())
    };
    if !(rx_installed() || rx_dir().join("rs-desktop.exe").is_file()) {
        winrust_common::settings::ensure_explorer_shell(); // with Arke + rs-desktop still there, rs-shell keeps the session
    }
    let _ = fs::remove_dir_all(bar_dir()); // preserves %APPDATA%\MacDock\config.json for future reinstalls
    cleaner_release(tm_dir().join("rtaskmgr-win32.exe").is_file());
    r
}
