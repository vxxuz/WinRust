//! Install logic, shared by the window and the command line so both do exactly the same thing:
//! process/registry helpers, the embedded payload, and one file per plugin with its install/uninstall pair.
use crate::*;
mod arke;
mod explorer;
mod journal;
mod lhm;
mod search;
mod session;
mod taskmgr;
mod tools;
mod topbar;
mod trial;
pub(crate) use {arke::*, explorer::*, journal::*, lhm::*, search::*, session::*, taskmgr::*, tools::*, topbar::*, trial::*};

pub(crate) fn out(prog: &str, args: &[&str]) -> Result<String, String> {
    // reg.exe: HKCU means the signed-in user's, not the elevated account's (see session.rs)
    let owned: Vec<String> = if prog == "reg" { i18n::reg::user_args(args) } else { args.iter().map(|a| a.to_string()).collect() };
    let o = Command::new(prog).args(&owned).creation_flags(0x0800_0000).output().map_err(|e| format!("{prog}: {e}"))?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        Err(format!("{prog} {}: {}{}", owned.join(" "), String::from_utf8_lossy(&o.stdout).trim(), String::from_utf8_lossy(&o.stderr).trim()))
    }
}

pub(crate) fn run(prog: &str, args: &[&str]) -> Result<(), String> {
    out(prog, args).map(|_| ())
}

// Non-fatal failures of one install: shown as a count in the status line, spelled out in install.log.
pub(crate) static WARN: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub(crate) fn soft(what: &str, r: Result<(), String>) {
    if let Err(e) = r {
        WARN.lock().unwrap().push(format!("{what}: {e}"));
    }
}

pub(crate) fn program_data() -> PathBuf {
    PathBuf::from(env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into()))
}

/// Start Menu shortcut: search and the bar's Start panel list Start Menu shortcuts only.
pub(crate) fn start_lnk(name: &str) -> PathBuf {
    program_data().join(format!(r"Microsoft\Windows\Start Menu\Programs\{name}.lnk"))
}

/// Escapes a string for safe embedding inside a PowerShell single-quoted literal `'...'` (SEC-04).
/// Strips NUL/CR/LF control characters and doubles every single quote (`'` -> `''`).
pub(crate) fn escape_ps_single_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\'' => out.push_str("''"),
            '\0' | '\r' | '\n' => {}
            _ => out.push(ch),
        }
    }
    out
}

/// Encodes a PowerShell script as Base64 UTF-16LE for `-EncodedCommand` (SEC-04).
pub(crate) fn encode_ps_command(script: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Builds a PowerShell shortcut creation script with safely escaped single-quoted literals (SEC-04).
pub(crate) fn build_shortcut_script(lnk: &Path, target: &Path, args: &str) -> String {
    let lnk_esc = escape_ps_single_quoted(&lnk.to_string_lossy());
    let target_esc = escape_ps_single_quoted(&target.to_string_lossy());
    let args_esc = escape_ps_single_quoted(args);
    format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{lnk_esc}'); $s.TargetPath='{target_esc}'; $s.Arguments='{args_esc}'; $s.Save()"
    )
}

pub(crate) fn shortcut(lnk: &Path, target: &Path, args: &str) -> Result<(), String> {
    let script = build_shortcut_script(lnk, target, args);
    let encoded = encode_ps_command(&script);
    run("powershell", &["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
}

/// Formats Unix epoch seconds into ISO-8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`) without external dependencies (SEC-10).
pub(crate) fn format_iso8601_utc(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(mo <= 2);
    format!("{year:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

/// Redacts accidental secret tokens and collapses control chars for structured audit logging (SEC-10).
fn sanitize_log_msg(msg: &str) -> String {
    let single_line = msg.replace(['\r', '\n', '\0'], " ");
    let mut out = Vec::new();
    let mut redact_next = false;
    for tok in single_line.split_whitespace() {
        if redact_next {
            out.push("[REDACTED]".to_string());
            redact_next = false;
            continue;
        }
        if tok.eq_ignore_ascii_case("bearer") {
            out.push("Bearer".to_string());
            redact_next = true;
            continue;
        }
        if tok.starts_with("sk-ant-") || tok.starts_with("ghp_") || tok.starts_with("gho_") {
            out.push("[REDACTED]".to_string());
            continue;
        }
        out.push(tok.to_string());
    }
    out.join(" ")
}

/// Formats one structured audit log line (`[ISO-8601] pid=... sid=... msg=...`) (SEC-10).
pub(crate) fn format_log_line(unix_secs: u64, pid: u32, sid: Option<&str>, msg: &str) -> String {
    let ts = format_iso8601_utc(unix_secs);
    let sid_val = sid.filter(|s| i18n::reg::valid_sid(s)).unwrap_or("current");
    let clean = sanitize_log_msg(msg);
    format!("[{ts}] pid={pid} sid={sid_val} msg={clean}")
}

pub(crate) fn log(s: &str) {
    let d = program_data().join("plugin-launcher");
    let _ = fs::create_dir_all(&d);
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(d.join("install.log")) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let sid = env::var(i18n::reg::SID_ENV).ok();
        let _ = writeln!(f, "{}", format_log_line(t, std::process::id(), sid.as_deref(), s));
    }
    let low = s.to_ascii_lowercase();
    let lvl = if low.contains("error") || low.contains("fail") || low.contains("ошибк") || low.contains("mismatch") {
        "ERROR"
    } else if low.contains("warn") || low.contains("предупрежд") {
        "WARN"
    } else {
        "INFO"
    };
    i18n::error_log::log_event(lvl, "plugin-launcher", s);
}

/// Copies over an exe that was just killed: taskkill returns before Windows (or an antivirus scan) releases the file, so retry ~6 s.
pub(crate) fn put(src: &Path, dst: &Path) -> Result<(), String> {
    let mut r = fs::copy(src, dst).map(|_| ());
    for _ in 0..30 {
        if !matches!(&r, Err(e) if e.raw_os_error() == Some(32) || e.raw_os_error() == Some(5)) {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(200));
        r = fs::copy(src, dst).map(|_| ());
    }
    r.map_err(|e| format!("{}: {e}", dst.display()))
}

pub(crate) fn reg_dword(key: &str, name: &str) -> Option<u32> {
    i18n::reg::dword(&out("reg", &["query", key, "/v", name]).ok()?)
}

/// A REG_SZ (or any string-like) value as text.
pub(crate) fn reg_str(key: &str, name: &str) -> Option<String> {
    i18n::reg::value(&out("reg", &["query", key, "/v", name]).ok()?).map(|(_, d)| d.to_string())
}

include!(concat!(env!("OUT_DIR"), "/payload.rs")); // PAYLOAD: the exes listed in payload.txt, embedded by build.rs

/// Normalizes a Windows path for trust-root prefix comparison (SEC-03).
fn norm_win_dir(p: &Path) -> String {
    let raw = p.to_string_lossy();
    let s = raw.trim().trim_matches('"');
    let stripped = s.strip_prefix(r"\\?\").or_else(|| s.strip_prefix("//?/")).unwrap_or(s);
    stripped.replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase()
}

/// True when `path` sits strictly inside `root` (at least one component below `root`).
fn is_strictly_under(path_norm: &str, root_norm: &str) -> bool {
    if root_norm.is_empty() || path_norm.len() <= root_norm.len() {
        return false;
    }
    path_norm.starts_with(root_norm) && path_norm.as_bytes().get(root_norm.len()) == Some(&b'\\')
}

/// SEC-03: Pure-Rust policy rejecting user-writable payload override directories (e.g., `%USERPROFILE%\Downloads`,
/// `%TEMP%`, `\Users\`, UNC shares, traversal `..`). Only admin-writable `%ProgramFiles%` / `%ProgramFiles(x86)%`
/// subdirectories are accepted in release builds.
pub(crate) fn is_trusted_payload_dir(
    candidate: &Path,
    program_files: &Path,
    program_files_x86: Option<&Path>,
    user_profile: Option<&Path>,
    temp_dir: Option<&Path>,
) -> bool {
    let raw = candidate.to_string_lossy();
    if raw.trim().is_empty()
        || raw.starts_with(r"\\")
        || raw.starts_with("//")
        || raw.contains("..")
    {
        return false;
    }
    let cand = norm_win_dir(candidate);
    // Explicitly block user-writable areas even if env overrides are unusual
    if cand.contains(r"\users\")
        || cand.contains(r"\downloads")
        || cand.contains(r"\appdata\")
        || cand.contains(r"\temp")
        || cand.contains(r"\tmp")
    {
        return false;
    }
    for blocked in [user_profile, temp_dir].into_iter().flatten() {
        let b = norm_win_dir(blocked);
        if !b.is_empty() && (cand == b || is_strictly_under(&cand, &b)) {
            return false;
        }
    }
    let pf = norm_win_dir(program_files);
    if is_strictly_under(&cand, &pf) {
        return true;
    }
    if let Some(pf86) = program_files_x86 {
        let p86 = norm_win_dir(pf86);
        if is_strictly_under(&cand, &p86) {
            return true;
        }
    }
    false
}

/// Returns true if `path` is an NTFS symlink/junction (`FILE_ATTRIBUTE_REPARSE_POINT`).
fn is_reparse_point(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        fs::symlink_metadata(path).is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
    }
    #[cfg(not(windows))]
    {
        fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
    }
}

/// Update without rebuilding the launcher: an exe in `payload\` next to this one wins over the embedded copy ONLY
/// when the payload directory sits under an admin-writable Program Files root and is not a reparse point (SEC-03).
/// When the installer is launched from a user-writable directory (such as `%USERPROFILE%\Downloads\`), external
/// `payload\` overrides are rejected so a non-admin process cannot inject trojan binaries into an elevated install.
pub(crate) fn disk_payload() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    let d = exe.parent()?;
    let pf = program_files();
    let pf86 = env::var_os("ProgramFiles(x86)").map(PathBuf::from);
    let user_profile = env::var_os("USERPROFILE").map(PathBuf::from);
    let temp_dir = env::var_os("TEMP").or_else(|| env::var_os("TMP")).map(PathBuf::from);
    let candidates: [Option<PathBuf>; 2] = [
        Some(d.join("payload")),
        #[cfg(debug_assertions)]
        d.ends_with(r"target\release").then(|| d.join(r"..\..\payload")),
        #[cfg(not(debug_assertions))]
        None,
    ];
    for cand in candidates.into_iter().flatten() {
        if !cand.is_dir() {
            continue;
        }
        if is_reparse_point(&cand) || is_reparse_point(d) {
            log(&format!("SEC-03: rejected reparse-point payload directory {}", cand.display()));
            continue;
        }
        if !is_trusted_payload_dir(&cand, &pf, pf86.as_deref(), user_profile.as_deref(), temp_dir.as_deref()) {
            log(&format!("SEC-03: rejected untrusted user-writable payload directory {}", cand.display()));
            continue;
        }
        return Some(cand);
    }
    None
}

/// Unpacks the `need`ed bundled plugins, runs `f` on them, deletes them. The folder is under Program Files (admin-only writable),
/// not %TEMP%: a user-level process must not be able to swap an exe that is about to be installed as a SYSTEM task.
pub(crate) fn with_payload<T>(need: &[&str], f: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
    let d = program_files().join(format!("plugin-launcher-tmp-{}", std::process::id()));
    fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let disk = disk_payload();
    let unpack = |n: &&str| -> Result<(), String> {
        let bytes = PAYLOAD.iter().find(|(m, _)| m == n).ok_or(tf!("нет {n} в сборке", "{n} is missing from the build", ja: "{n} がビルドに含まれていません", pt: "{n} não está na compilação", zh: "构建中缺少 {n}", es: "falta {n} en la compilación", de: "{n} fehlt im Build", fr: "{n} est absent de la compilation", tr: "Derlemede {n} eksik", tw: "組建中缺少 {n}"))?.1;
        match disk.as_ref().map(|p| p.join(n)).filter(|p| p.is_file() && !is_reparse_point(p)) {
            Some(src) => {
                log(&tf!("{n}: из {}", "{n}: from {}", ja: "{n}: {} から", pt: "{n}: de {}", zh: "{n}：来自 {}", es: "{n}: desde {}", de: "{n}: aus {}", fr: "{n} : depuis {}", tr: "{n}: buradan {}", tw: "{n}：來自 {}", src.display()));
                fs::copy(src, d.join(n)).map(|_| ())
            }
            None => fs::write(d.join(n), bytes),
        }
        .map_err(|e| tf!("распаковка {n}: {e}", "unpacking {n}: {e}", ja: "{n} を展開中: {e}", pt: "descompactando {n}: {e}", zh: "正在解压 {n}：{e}", es: "desempaquetando {n}: {e}", de: "{n} wird entpackt: {e}", fr: "décompression de {n} : {e}", tr: "çıkarılıyor {n}: {e}", tw: "正在解壓縮 {n}：{e}"))
    };
    let r = need.iter().try_for_each(unpack).and_then(|_| f(&d));
    let _ = fs::remove_dir_all(&d);
    r
}

pub(crate) fn program_files() -> PathBuf {
    PathBuf::from(env::var("ProgramFiles").unwrap_or(r"C:\Program Files".into()))
}

// shortcut: Windows makes at most one restore point per 24 h and it needs System Protection on; failures are ignored.
pub(crate) fn checkpoint() -> Result<(), String> {
    // a stuck System Restore must not hold the whole install (#331); powershell is left to finish on its own
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(run("powershell", &["-NoProfile", "-Command", "Checkpoint-Computer -Description 'Plugin Launcher' -RestorePointType MODIFY_SETTINGS"])));
    rx.recv_timeout(std::time::Duration::from_secs(120)).unwrap_or_else(|_| Err("Checkpoint-Computer: > 120 s".into()))
}

/// The "Installed apps" entry: WinRust can be removed from Windows Settings even when the downloaded exe is gone (#178).
const ARP: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\WinRust";
const LEGACY_UPDATE_TASK: &str = "WinRust-update";

fn winrust_home() -> PathBuf {
    program_files().join("WinRust")
}

fn self_exe() -> PathBuf {
    winrust_home().join("WinRust.exe")
}

/// After install / uninstall: keeps the "Installed apps" entry and installer copy while at least one plugin is installed,
/// and removes any leftover `WinRust-update` auto-update scheduled task.
pub(crate) fn arp_sync() {
    let _ = run("schtasks", &["/delete", "/tn", LEGACY_UPDATE_TASK, "/f"]);
    if PLUGINS.iter().any(|p| (p.installed)()) {
        let _ = run("reg", &["delete", ARP, "/v", "AutoUpdate", "/f"]);
        soft(
            t!("нет записи в «Установленных приложениях»", "no entry in Installed apps", ja: "インストール済みアプリに登録されませんでした", pt: "sem entrada em Aplicativos instalados", zh: "未添加到“已安装的应用”", es: "no hay entrada en Aplicaciones instaladas", de: "kein Eintrag unter „Installierte Apps“", fr: "aucune entrée dans les applications installées", tr: "Yüklü uygulamalar listesinde kayıt yok", tw: "「已安裝的應用程式」中沒有項目"),
            register_arp(),
        );
    } else {
        let _ = run("reg", &["delete", ARP, "/f"]);
        let _ = fs::remove_dir_all(winrust_home()); // fails harmlessly if this very copy is running
    }
}

fn register_arp() -> Result<(), String> {
    let me = env::current_exe().map_err(|e| e.to_string())?;
    fs::create_dir_all(winrust_home()).map_err(|e| e.to_string())?;
    let same = me.canonicalize().ok().zip(self_exe().canonicalize().ok()).is_some_and(|(a, b)| a == b);
    if !same {
        put(&me, &self_exe())?;
    }
    let exe = self_exe().display().to_string();
    let uninstall = format!("\"{exe}\" rollback --yes");
    let vals = [
        ("DisplayName", "REG_SZ", "WinRust"),
        ("DisplayVersion", "REG_SZ", env!("CARGO_PKG_VERSION")),
        ("Publisher", "REG_SZ", "Lemxy"),
        ("DisplayIcon", "REG_SZ", &exe),
        ("UninstallString", "REG_SZ", &uninstall),
        ("NoModify", "REG_DWORD", "1"),
        ("NoRepair", "REG_DWORD", "1"),
    ];
    for (name, kind, data) in vals {
        run("reg", &["add", ARP, "/v", name, "/t", kind, "/d", data, "/f"])?;
    }
    Ok(())
}

// Shared by the window and the command line, so both do exactly the same thing.
pub(crate) fn install_plugin(i: usize) -> Result<String, String> {
    let p = &PLUGINS[i];
    let (inst, uninst) = p.actions.ok_or(t!("установка недоступна", "installation is not available", ja: "インストールは利用できません", pt: "a instalação não está disponível", zh: "安装不可用", es: "la instalación no está disponible", de: "Installation nicht verfügbar", fr: "l’installation n’est pas disponible", tr: "yükleme maalesef mevcut değil", tw: "安裝功能無法使用"))?;
    init().inspect_err(|e| log(&tf!("{}: ОШИБКА {e}", "{}: ERROR {e}", ja: "{}: エラー {e}", pt: "{}: ERRO {e}", zh: "{}：错误 {e}", de: "{}: FEHLER {e}", fr: "{} : ERREUR {e}", tr: "{}: HATA {e}", tw: "{}：錯誤 {e}", p.name)))?; // before anything is written: no user, no install
    let was = (p.installed)(); // already installed = an update: a failure must not remove the working copy
    WARN.lock().unwrap().clear();
    soft(t!("точка восстановления не создана", "restore point was not created", ja: "復元ポイントを作成できませんでした", pt: "o ponto de restauração não foi criado", zh: "未创建还原点", es: "no se creó el punto de restauración", de: "Wiederherstellungspunkt wurde nicht erstellt", fr: "le point de restauration n’a pas été créé", tr: "geri yükleme noktası oluşturulmadı", tw: "未建立還原點"), checkpoint());
    if let Err(e) = inst() {
        log(&tf!("{}: ОШИБКА {e}", "{}: ERROR {e}", ja: "{}: エラー {e}", pt: "{}: ERRO {e}", zh: "{}：错误 {e}", de: "{}: FEHLER {e}", fr: "{} : ERREUR {e}", tr: "{}: HATA {e}", tw: "{}：錯誤 {e}", p.name));
        if was {
            return Err(e);
        }
        let rollback = match uninst() {
            Ok(()) => t!("автоматический откат завершён", "automatic rollback completed", ja: "自動ロールバックが完了しました", pt: "reversão automática concluída", zh: "自动回滚已完成", es: "reversión automática completada", de: "automatisches Zurücksetzen abgeschlossen", fr: "la restauration automatique est terminée", tr: "otomatik geri yüklersin diye halletik", tw: "自動復原已完成").to_string(),
            Err(u) => tf!("ошибка автоматического отката: {u}", "automatic rollback failed: {u}", ja: "自動ロールバックに失敗しました: {u}", pt: "a reversão automática falhou: {u}", zh: "自动回滚失败：{u}", es: "falló la reversión automática: {u}", de: "automatisches Zurücksetzen fehlgeschlagen: {u}", fr: "échec de la restauration automatique : {u}", tr: "otomatik yüklersin diye yapacaktık hata aldık: {u}", tw: "自動復原失敗：{u}"),
        };
        log(&format!("{}: {rollback}", p.name));
        return Err(format!("{e} ({rollback})"));
    }
    arp_sync(); // first install: registers the Installed apps entry (a failure is a warning)
    let w = WARN.lock().unwrap().clone();
    log(&format!("{}: {} {}", p.name, if was { t!("обновлён", "updated", ja: "更新済み", pt: "atualizado", zh: "已更新", es: "actualizado", de: "aktualisiert", fr: "mis à jour", tr: "güncellendi", tw: "已更新") } else { t!("установлен", "installed", ja: "インストール済み", pt: "instalado", zh: "已安装", es: "instalado", de: "installiert", fr: "installé", tr: "yüklendi", tw: "已安裝") }, w.join(" | ")));
    let note = if w.is_empty() { String::new() } else { tf!(" Предупреждений: {} (см. %ProgramData%\\plugin-launcher\\install.log).", " Warnings: {} (see %ProgramData%\\plugin-launcher\\install.log).", ja: " 警告: {} 件 (%ProgramData%\\plugin-launcher\\install.log を参照)。", pt: " Avisos: {} (veja %ProgramData%\\plugin-launcher\\install.log).", zh: " 警告：{}（见 %ProgramData%\\plugin-launcher\\install.log）。", es: " Advertencias: {} (consulta %ProgramData%\\plugin-launcher\\install.log).", de: " Warnungen: {} (siehe %ProgramData%\\plugin-launcher\\install.log).", fr: " Avertissements : {} (voir %ProgramData%\\plugin-launcher\\install.log).", tr: " Uyarılar: {} (bkz. %ProgramData%\\plugin-launcher\\install.log).", tw: " 警告：{}（請參閱 %ProgramData%\\plugin-launcher\\install.log）。", w.len()) };
    Ok(format!("{} {}.{note}", p.name, if was { t!("обновлён", "updated", ja: "更新済み", pt: "atualizado", zh: "已更新", es: "actualizado", de: "aktualisiert", fr: "mis à jour", tr: "güncellendi", tw: "已更新") } else { t!("установлен", "installed", ja: "インストール済み", pt: "instalado", zh: "已安装", es: "instalado", de: "installiert", fr: "installé", tr: "yüklendi", tw: "已安裝") }))
}

pub(crate) fn uninstall_plugin(i: usize) -> Result<String, String> {
    let p = &PLUGINS[i];
    let (_, uninst) = p.actions.ok_or(t!("удаление недоступно", "uninstall is not available", ja: "アンインストールは利用できません", pt: "a desinstalação não está disponível", zh: "卸载不可用", es: "la desinstalación no está disponible", de: "Deinstallation nicht verfügbar", fr: "la désinstallation n’est pas disponible", tr: "gerikaldırma'n mümkün değil", tw: "解除安裝功能無法使用"))?;
    WARN.lock().unwrap().clear();
    init_soft();
    uninst().inspect_err(|e| log(&tf!("{}: ОШИБКА удаления {e}", "{}: uninstall ERROR {e}", ja: "{}: アンインストール エラー {e}", pt: "{}: ERRO ao desinstalar {e}", zh: "{}：卸载错误 {e}", es: "{}: ERROR al desinstalar {e}", de: "{}: FEHLER bei der Deinstallation {e}", fr: "{} : ERREUR de désinstallation {e}", tr: "{}: kaldırma HATASI {e}", tw: "{}：解除安裝錯誤 {e}", p.name)))?;
    arp_sync();
    let w = WARN.lock().unwrap().clone();
    log(&format!("{}: {} {}", p.name, t!("удалён", "removed", ja: "削除済み", pt: "removido", zh: "已移除", es: "quitado", de: "entfernt", fr: "supprimé", tr: "kaldırıldı", tw: "已移除"), w.join(" | ")));
    let note = if w.is_empty() { String::new() } else { tf!(" Предупреждений: {} (см. %ProgramData%\\plugin-launcher\\install.log).", " Warnings: {} (see %ProgramData%\\plugin-launcher\\install.log).", ja: " 警告: {} 件 (%ProgramData%\\plugin-launcher\\install.log を参照)。", pt: " Avisos: {} (veja %ProgramData%\\plugin-launcher\\install.log).", zh: " 警告：{}（见 %ProgramData%\\plugin-launcher\\install.log）。", es: " Advertencias: {} (consulta %ProgramData%\\plugin-launcher\\install.log).", de: " Warnungen: {} (siehe %ProgramData%\\plugin-launcher\\install.log).", fr: " Avertissements : {} (voir %ProgramData%\\plugin-launcher\\install.log).", tr: " Uyarılar: {} (bkz. %ProgramData%\\plugin-launcher\\install.log).", tw: " 警告：{}（請參閱 %ProgramData%\\plugin-launcher\\install.log）。", w.len()) };
    Ok(tf!("{} удалён.{note}", "{} removed.{note}", ja: "{} を削除しました。{note}", pt: "{} removido.{note}", zh: "{} 已移除。{note}", es: "{} quitado.{note}", de: "{} entfernt.{note}", fr: "{} supprimé.{note}", tr: "{} kaldırıldı.{note}", tw: "{} 已移除。{note}", p.name))
}

pub(crate) fn rollback() -> Result<String, String> {
    WARN.lock().unwrap().clear();
    init_soft();
    // reverse install order: rust-explorer (which switched Explorer off) goes before topbar, else the session is left with no panel and no shell
    let errs: Vec<String> = PLUGINS.iter().rev().filter(|p| (p.installed)()).filter_map(|p| p.actions.and_then(|a| a.1().err().map(|e| format!("{}: {e}", p.name)))).collect();
    arp_sync(); // nothing left: the Installed apps entry and installer copy go too
    let warnings = WARN.lock().unwrap().join(" | ");
    let note = if warnings.is_empty() { "" } else {
        log(&format!("rollback: {warnings}"));
        t!(" Есть предупреждения (см. %ProgramData%\\plugin-launcher\\install.log).", " See warnings in %ProgramData%\\plugin-launcher\\install.log.", ja: " 警告は %ProgramData%\\plugin-launcher\\install.log を参照してください。", pt: " Veja os avisos em %ProgramData%\\plugin-launcher\\install.log.", zh: " 警告请见 %ProgramData%\\plugin-launcher\\install.log。", es: " Consulta las advertencias en %ProgramData%\\plugin-launcher\\install.log.", de: " Warnungen siehe %ProgramData%\\plugin-launcher\\install.log.", fr: " Voir les avertissements dans %ProgramData%\\plugin-launcher\\install.log.", tr: " %ProgramData%\\plugin-launcher\\install.log dosyasındaki uyarıları inceleyin.", tw: " 請參閱 %ProgramData%\\plugin-launcher\\install.log 中的警告。")
    };
    if errs.is_empty() {
        Ok(tf!("Все плагины удалены.{note}", "All plugins removed.{note}", ja: "すべてのプラグインを削除しました。{note}", pt: "Todos os plugins foram removidos.{note}", zh: "所有插件已移除。{note}", es: "Se quitaron todos los plugins.{note}", de: "Alle Plugins entfernt.{note}", fr: "Tous les composants ont été supprimés.{note}", tr: "Bütün pluginler yok edildi 💥.{note}", tw: "所有外掛程式已移除。{note}"))
    } else {
        Err(format!("{}{note}", errs.join("; ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_b64_utf16le(b64: &str) -> String {
        fn val(b: u8) -> Option<u8> {
            match b {
                b'A'..=b'Z' => Some(b - b'A'),
                b'a'..=b'z' => Some(b - b'a' + 26),
                b'0'..=b'9' => Some(b - b'0' + 52),
                b'+' => Some(62),
                b'/' => Some(63),
                _ => None,
            }
        }
        let mut bytes = Vec::new();
        for chunk in b64.as_bytes().chunks(4) {
            if chunk.len() < 4 {
                break;
            }
            let a = val(chunk[0]).unwrap_or(0) as u32;
            let b = val(chunk[1]).unwrap_or(0) as u32;
            let c = val(chunk[2]).unwrap_or(0) as u32;
            let d = val(chunk[3]).unwrap_or(0) as u32;
            bytes.push(((a << 2) | (b >> 4)) as u8);
            if chunk[2] != b'=' {
                bytes.push((((b & 0x0F) << 4) | (c >> 2)) as u8);
            }
            if chunk[3] != b'=' {
                bytes.push((((c & 0x03) << 6) | d) as u8);
            }
        }
        let u16s: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u16s)
    }

    #[test]
    fn sec03_disk_payload_rejects_user_writable_and_accepts_program_files() {
        let pf = Path::new(r"C:\Program Files");
        let pf86 = Path::new(r"C:\Program Files (x86)");
        let user = Path::new(r"C:\Users\victim");
        let tmp = Path::new(r"C:\Users\victim\AppData\Local\Temp");

        // Trusted admin-only locations
        assert!(is_trusted_payload_dir(Path::new(r"C:\Program Files\WinRust\payload"), pf, Some(pf86), Some(user), Some(tmp)));
        assert!(is_trusted_payload_dir(Path::new(r"C:\Program Files (x86)\WinRust\payload"), pf, Some(pf86), Some(user), Some(tmp)));

        // Untrusted user-writable / traversal / UNC locations MUST be rejected
        assert!(!is_trusted_payload_dir(Path::new(r"C:\Users\victim\Downloads\payload"), pf, Some(pf86), Some(user), Some(tmp)));
        assert!(!is_trusted_payload_dir(Path::new(r"C:\Users\victim\AppData\Local\Temp\payload"), pf, Some(pf86), Some(user), Some(tmp)));
        assert!(!is_trusted_payload_dir(Path::new(r"C:\payload"), pf, Some(pf86), Some(user), Some(tmp)));
        assert!(!is_trusted_payload_dir(Path::new(r"\\attacker\share\payload"), pf, Some(pf86), Some(user), Some(tmp)));
        assert!(!is_trusted_payload_dir(Path::new(r"C:\Program Files\..\Users\victim\payload"), pf, Some(pf86), Some(user), Some(tmp)));
        assert!(!is_trusted_payload_dir(Path::new(r"C:\Program Files"), pf, Some(pf86), Some(user), Some(tmp)));
    }

    #[test]
    fn sec04_shortcut_escapes_quotes_and_encodes_utf16le_base64() {
        let lnk = Path::new(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\O'Brien; $(calc).lnk");
        let target = Path::new(r"C:\Program Files\WinRust\O'Tool\app.exe");
        let args = "--mode 'safe'; Start-Process calc\r\n";
        let script = build_shortcut_script(lnk, target, args);
        assert!(script.contains("O''Brien; $(calc).lnk"));
        assert!(script.contains("O''Tool\\app.exe"));
        assert!(script.contains("--mode ''safe''; Start-Process calc"));
        assert!(!script.contains('\r') && !script.contains('\n'));
        let encoded = encode_ps_command(&script);
        assert_eq!(decode_b64_utf16le(&encoded), script);
    }

    #[test]
    fn sec10_structured_iso8601_log_formats_and_redacts_secrets() {
        assert_eq!(format_iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_iso8601_utc(1_765_819_430), "2025-12-15T17:23:50Z");
        let line = format_log_line(
            1_765_819_430,
            4242,
            Some("S-1-5-21-100-200-300-1001"),
            "topbar installed\nBearer secret-token-value sk-ant-api03-leak",
        );
        assert!(line.starts_with("[2025-12-15T17:23:50Z] pid=4242 sid=S-1-5-21-100-200-300-1001 msg="));
        assert!(!line.contains('\n'));
        assert!(!line.contains("secret-token-value"));
        assert!(!line.contains("sk-ant-api03-leak"));
        assert!(line.contains("Bearer [REDACTED] [REDACTED]"));
    }
}
