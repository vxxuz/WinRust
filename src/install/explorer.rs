//! Arke + rs-desktop (`R4`, CLI ID `rust-explorer`): replaces Explorer as folder handler (`Koimsurai/Arke v0.13.2`)
//! and (with `rs-shell.exe` + `rs-desktop.exe`) as the desktop shell (`ADR-005`).
use crate::*;
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_EXPAND_SZ,
    RRF_RT_REG_SZ, RegCloseKey, RegDeleteValueW, RegFlushKey, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};

mod dword_snapshot;
mod service_control;
mod service_state;
use dword_snapshot::{Dword, backup_and_set, restore};
use service_control::{change_start, current_state, ensure_state, is_stopped};
use service_state::{ServiceState, restore_start_and_state};

pub(crate) fn rx_dir() -> PathBuf {
    program_files().join("rust-explorer")
}

pub(crate) const RX_STATE: &str = r"HKLM\SOFTWARE\plugin-launcher\rust-explorer";
pub(crate) const WINLOGON_KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon";
const RX_SETUP_PENDING: Dword<'static> = (RX_STATE, "SetupPending");
const AUTO_RESTART_SHELL: dword_snapshot::OptionalDwordBackup<'static> = dword_snapshot::OptionalDwordBackup {
    target: (WINLOGON_KEY, "AutoRestartShell"),
    saved: (RX_STATE, "AutoRestartShell"),
    absent: (RX_STATE, "AutoRestartShellAbsent"),
};
const WINLOGON_SHELL: dword_snapshot::OptionalStringBackup<'static> = dword_snapshot::OptionalStringBackup {
    target: (WINLOGON_KEY, "Shell"),
    saved: (RX_STATE, "WinlogonShell"),
    absent: (RX_STATE, "WinlogonShellAbsent"),
};
const EXPLORER_ADVANCED_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const HKCU_WINLOGON_KEY: &str = r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon";
const MISSING_AUTO_RESTART_BACKUP: Tr = Tr(
    "нет копии AutoRestartShell: значение оставлено как есть",
    "no AutoRestartShell backup: the value was left in place",
    "AutoRestartShell のバックアップがないため、現在の値を維持しました",
    "não há backup de AutoRestartShell; o valor atual foi mantido",
    "未备份 AutoRestartShell；已保留当前值",
);
pub(crate) const RX_SWITCH: &str = r"HKCU\Software\rs-shell";
pub(crate) const RX_FOLDERS: [&str; 3] = [r"HKCU\Software\Classes\Directory\shell\open", r"HKCU\Software\Classes\Folder\shell\open", r"HKCU\Software\Classes\Drive\shell\open"];

// The original DWORDs are saved in the installer's HKLM state key before changing them.
const RX_SVCS: [(&str, u32); 5] = [("PcaSvc", 4), ("InventorySvc", 4), ("lfsvc", 4), ("cbdhsvc", 4), ("DoSvc", 3)];
const SPLIT_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control";
const SPLIT_VALUE: &str = "SvcHostSplitThresholdInKB";

fn trim_subkey(key: &str) -> Vec<u16> {
    wide(key.strip_prefix(r"HKLM\").expect("service settings live under HKLM"))
}

fn trim_registry_error(key: &str, name: &str, code: u32) -> String {
    format!(r"{key}\{name}: {}", std::io::Error::from_raw_os_error(code as i32))
}

fn trim_read((key, name): Dword<'_>) -> Result<Option<u32>, String> {
    let subkey = trim_subkey(key);
    let value_name = wide(name);
    let mut value = 0u32;
    let mut len = size_of::<u32>() as u32;
    let code = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), value_name.as_ptr(), RRF_RT_REG_DWORD,
            null_mut(), (&mut value as *mut u32).cast(), &mut len)
    };
    match code {
        ERROR_SUCCESS if len == size_of::<u32>() as u32 => Ok(Some(value)),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
        ERROR_SUCCESS => Err(trim_registry_error(key, name, ERROR_INVALID_DATA)),
        _ => Err(trim_registry_error(key, name, code)),
    }
}

fn trim_write((key, name): Dword<'_>, value: u32) -> Result<(), String> {
    let subkey = trim_subkey(key);
    let value_name = wide(name);
    let mut handle = null_mut();
    // Open an existing key so a removed service is not recreated during uninstall.
    let code = unsafe {
        RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), 0, KEY_QUERY_VALUE | KEY_SET_VALUE, &mut handle)
    };
    if code != ERROR_SUCCESS {
        return Err(trim_registry_error(key, name, code));
    }
    let bytes = value.to_le_bytes();
    let mut code = unsafe { RegSetValueExW(handle, value_name.as_ptr(), 0, REG_DWORD, bytes.as_ptr(), bytes.len() as u32) };
    if code == ERROR_SUCCESS && (key == RX_STATE || key == WINLOGON_KEY) {
        // Flush both backup and Winlogon keys to disk immediately so a hard reset never reverts shell changes.
        code = unsafe { RegFlushKey(handle) };
    }
    unsafe { RegCloseKey(handle) };
    if code != ERROR_SUCCESS {
        return Err(trim_registry_error(key, name, code));
    }
    if trim_read((key, name))? != Some(value) {
        return Err(tf!("{key}: не удалось подтвердить запись {name}", "{key}: could not verify the write to {name}", ja: "{key}: {name} への書き込みを確認できませんでした", pt: "{key}: não foi possível verificar a gravação em {name}", zh: "{key}：无法确认对 {name} 的写入", es: "{key}: no se pudo verificar la escritura en {name}", de: "{key}: Schreibvorgang auf {name} konnte nicht überprüft werden", fr: "{key} : impossible de vérifier l’écriture de {name}", tr: "{key}: yazma işlemi tamamlanamadı {name}", tw: "{key}：無法驗證寫入至 {name} 的結果"));
    }
    Ok(())
}

fn trim_read_sz((key, name): Dword<'_>) -> Result<Option<String>, String> {
    let subkey = trim_subkey(key);
    let value_name = wide(name);
    let mut data = vec![0u16; 32_767];
    let mut bytes = (data.len() * size_of::<u16>()) as u32;
    let code = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), value_name.as_ptr(), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            null_mut(), data.as_mut_ptr().cast(), &mut bytes)
    };
    match code {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => return Ok(None),
        ERROR_SUCCESS => {}
        _ => return Err(trim_registry_error(key, name, code)),
    }
    let count = bytes as usize / size_of::<u16>();
    if !bytes.is_multiple_of(size_of::<u16>() as u32) || count == 0 || count > data.len() || data[count - 1] != 0 {
        return Err(trim_registry_error(key, name, ERROR_INVALID_DATA));
    }
    String::from_utf16(&data[..count - 1]).map(Some).map_err(|_| trim_registry_error(key, name, ERROR_INVALID_DATA))
}

fn trim_write_sz((key, name): Dword<'_>, value: &str) -> Result<(), String> {
    let subkey = trim_subkey(key);
    let value_name = wide(name);
    let mut handle = null_mut();
    let code = unsafe {
        RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), 0, KEY_QUERY_VALUE | KEY_SET_VALUE, &mut handle)
    };
    if code != ERROR_SUCCESS {
        return Err(trim_registry_error(key, name, code));
    }
    let wval = wide(value);
    let bytes = (wval.len() * size_of::<u16>()) as u32;
    let mut code = unsafe { RegSetValueExW(handle, value_name.as_ptr(), 0, REG_SZ, wval.as_ptr().cast(), bytes) };
    if code == ERROR_SUCCESS && (key == RX_STATE || key == WINLOGON_KEY) {
        // Flush both backup and Winlogon\Shell immediately so an instant reset never loses the shell switch.
        code = unsafe { RegFlushKey(handle) };
    }
    unsafe { RegCloseKey(handle) };
    if code != ERROR_SUCCESS {
        return Err(trim_registry_error(key, name, code));
    }
    if trim_read_sz((key, name))?.as_deref() != Some(value) {
        return Err(tf!("{key}: не удалось подтвердить запись {name}", "{key}: could not verify the write to {name}", ja: "{key}: {name} への書き込みを確認できませんでした", pt: "{key}: não foi possível verificar a gravação em {name}", zh: "{key}：无法确认对 {name} 的写入", es: "{key}: no se pudo verificar la escritura en {name}", de: "{key}: Schreibvorgang auf {name} konnte nicht überprüft werden", fr: "{key} : impossible de vérifier l’écriture de {name}", tr: "{key}: yazma işlemi tamamlanamadı {name}", tw: "{key}：無法驗證寫入至 {name} 的結果"));
    }
    Ok(())
}

fn flush_user_key(sid: &str, hkcu_key: &str) {
    use windows_sys::Win32::System::Registry::HKEY_USERS;
    let Some(rest) = hkcu_key.strip_prefix("HKCU\\") else { return };
    let subkey = format!(r"{sid}\{rest}");
    let mut handle = null_mut();
    if unsafe { RegOpenKeyExW(HKEY_USERS, wide(&subkey).as_ptr(), 0, KEY_QUERY_VALUE, &mut handle) } == ERROR_SUCCESS {
        unsafe {
            let _ = RegFlushKey(handle);
            RegCloseKey(handle);
        }
    }
}

fn saved_service_state(name: &str) -> Result<Option<ServiceState>, String> {
    let Some(value) = trim_read((RX_STATE, &format!("{name}State")))? else { return Ok(None) };
    ServiceState::from_status(value).map(Some).ok_or_else(|| tf!("{name}: неверное сохранённое состояние {value}",
        "{name}: invalid saved service state {value}", es: "{name}: estado guardado del servicio no válido {value}", de: "{name}: ungültiger gespeicherter Dienstzustand {value}", fr: "{name} : état de service enregistré invalide {value}", tr: "{name}: geçersiz kayıtlı hizmet durumu {value}", tw: "{name}：已儲存的服務狀態 {value} 無效"))
}

fn write_service_start(name: &str, start: u32) -> Result<(), String> {
    change_start(name, start)?;
    if trim_read((&svc_key(name), "Start"))? != Some(start) {
        return Err(tf!("{name}: не удалось подтвердить тип запуска", "{name}: could not verify the startup mode", es: "{name}: no se pudo comprobar el tipo de inicio", de: "{name}: Starttyp konnte nicht überprüft werden", fr: "{name} : impossible de vérifier le mode de démarrage", tr: "{name}: başlangıç modu doğrulanamadı", tw: "{name}：無法驗證啟動模式"));
    }
    Ok(())
}

fn apply_service_setting(name: &str, start: u32) -> Result<(), String> {
    let key = svc_key(name);
    let changed = backup_and_set((&key, "Start"), (RX_STATE, name), start, trim_read, |address, value| {
        if address.0 == RX_STATE {
            return trim_write(address, value);
        }
        if saved_service_state(name)?.is_none() {
            let original = current_state(name)?;
            trim_write((RX_STATE, &format!("{name}State")), original as u32)?;
        }
        write_service_start(name, value)
    })?;
    if changed && start == 4 {
        ensure_state(name, ServiceState::Stopped)?;
    }
    Ok(())
}

fn restore_service_setting(name: &str) -> Result<bool, String> {
    let Some(start) = trim_read((RX_STATE, name))? else { return Ok(false) };
    let key = svc_key(name);
    let Some(state) = saved_service_state(name)? else {
        return restore((&key, "Start"), (RX_STATE, name), trim_read, trim_write);
    };
    let needs_temporary_enable = || {
        if trim_read((&key, "Start"))? == Some(4) {
            return is_stopped(name);
        }
        Ok(false)
    };
    restore_start_and_state(start, state, needs_temporary_enable, |start| {
        if trim_read((&key, "Start"))? != Some(start) {
            write_service_start(name, start)?;
        }
        Ok(())
    }, |state| ensure_state(name, state))?;
    Ok(true)
}

/// Still restored on uninstall (older versions turned them off), never turned off any more: cbdhsvc is the clipboard history
/// (Win+V), PcaSvc the compatibility assistant older games lean on (#102), lfsvc the location Windows 11 24H2 needs to list
/// Wi-Fi networks (#279).
const NO_LONGER_TRIMMED: [&str; 3] = ["cbdhsvc", "PcaSvc", "lfsvc"];

fn apply_service_trim() {
    // an update gives back what an older version turned off
    for name in NO_LONGER_TRIMMED {
        soft(name, restore_service_setting(name).map(|_| ()));
    }
    for (name, start) in RX_SVCS.into_iter().filter(|(name, _)| !NO_LONGER_TRIMMED.contains(name)) {
        soft(name, apply_service_setting(name, start));
    }
    soft(SPLIT_VALUE, backup_and_set((SPLIT_KEY, SPLIT_VALUE), (RX_STATE, SPLIT_VALUE),
        0x4000000, trim_read, trim_write).map(|_| ()));
}

fn restore_service_trim() -> Result<(), String> {
    let mut restored = false;
    let mut errors = Vec::new();
    for result in RX_SVCS.into_iter().map(|(name, _)| restore_service_setting(name))
        .chain(std::iter::once_with(|| restore((SPLIT_KEY, SPLIT_VALUE), (RX_STATE, SPLIT_VALUE), trim_read, trim_write)))
    {
        match result {
            Ok(saved) => restored |= saved,
            Err(e) => errors.push(e),
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("; "));
    }
    if !restored && (rx_dir().join("rs-desktop.exe").is_file() || rx_dir().join("rust-explorer.exe").is_file()) {
        WARN.lock().unwrap().push(t!(
            "исходные настройки служб не сохранены; текущие значения оставлены как есть",
            "no service settings were backed up; the current values were left in place", ja: "サービス設定のバックアップがありません。現在の値はそのままにしました", pt: "nenhuma configuração de serviço foi salva em backup; os valores atuais foram mantidos", zh: "未备份服务设置；已保留当前值", es: "no se guardó copia de la configuración de los servicios; se dejaron los valores actuales", de: "Es wurden keine Dienst-Einstellungen gesichert; die aktuellen Werte bleiben unverändert", fr: "aucun paramètre de service n’a été sauvegardé ; les valeurs actuelles ont été conservées", tr: "hiçbir hizmet ayarı yedeklenmedi; mevcut değerler olduğu gibi bırakıldı", tw: "未備份任何服務設定；已保留目前的值"
        ).into());
    }
    Ok(())
}

mod folder_backup;

/// In our Program Files folder (admin-only): a .reg a user could plant would be imported by the elevated uninstall.
pub(crate) fn rx_folders_bak(i: usize) -> PathBuf {
    rx_dir().join(format!("folders-{i}.reg"))
}

fn folder_subkey(sid: &str, verb: &str) -> String {
    format!(r"{sid}\{}", verb.strip_prefix("HKCU\\").expect("per-user folder binding"))
}

fn folder_verb_exists(sid: &str, verb: &str) -> Result<bool, String> {
    use windows_sys::Win32::System::Registry::HKEY_USERS;
    let subkey = folder_subkey(sid, verb);
    let mut handle = null_mut();
    let code = unsafe { RegOpenKeyExW(HKEY_USERS, wide(&subkey).as_ptr(), 0, KEY_QUERY_VALUE, &mut handle) };
    match code {
        ERROR_SUCCESS => {
            unsafe { RegCloseKey(handle) };
            Ok(true)
        }
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(false),
        _ => Err(format!(r"HKU\{subkey}: {}", std::io::Error::from_raw_os_error(code as i32))),
    }
}

fn folder_string(subkey: &str, name: &str) -> Result<folder_backup::RegistryString, String> {
    use folder_backup::RegistryString;
    use windows_sys::Win32::System::Registry::{HKEY_USERS, RRF_RT_REG_SZ};

    let value_name = wide(name);
    // Read the whole value, up to the Windows process command-line limit (including NUL).
    let mut data = vec![0u16; 32_767];
    let mut bytes = (data.len() * size_of::<u16>()) as u32;
    let code = unsafe {
        RegGetValueW(HKEY_USERS, wide(subkey).as_ptr(), value_name.as_ptr(), RRF_RT_REG_SZ, null_mut(),
            data.as_mut_ptr().cast(), &mut bytes)
    };
    let key = format!(r"HKU\{subkey}");
    let label = if name.is_empty() { "(Default)" } else { name };
    match code {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => return Ok(RegistryString::Absent),
        ERROR_UNSUPPORTED_TYPE => return Ok(RegistryString::OtherType),
        ERROR_SUCCESS => {}
        _ => return Err(trim_registry_error(&key, label, code)),
    }
    let count = bytes as usize / size_of::<u16>();
    if !bytes.is_multiple_of(size_of::<u16>() as u32) || count == 0 || count > data.len() || data[count - 1] != 0 {
        return Err(trim_registry_error(&key, label, ERROR_INVALID_DATA));
    }
    String::from_utf16(&data[..count - 1]).map(RegistryString::Text).map_err(|e| format!(r"{key}\{label}: {e}"))
}

fn our_folder_binding(sid: &str, verb: &str) -> Result<bool, String> {
    use folder_backup::RegistryString;
    let subkey = format!(r"{}\command", folder_subkey(sid, verb));
    let delegate = folder_string(&subkey, "DelegateExecute")?;
    if delegate.is_arke_com_delegate() {
        return Ok(true);
    }
    let RegistryString::Text(command) = folder_string(&subkey, "")? else { return Ok(false) };
    let arke = arke_exe();
    let legacy = rx_dir().join("rust-explorer.exe");
    if !folder_backup::uses_executable(&command, &arke.to_string_lossy())
        && !folder_backup::uses_executable(&command, &legacy.to_string_lossy())
    {
        return Ok(false);
    }
    Ok(delegate.allows_direct_command())
}

fn clear_folder_binding(sid: &str, verb: &str) -> Result<(), String> {
    if !folder_verb_exists(sid, verb)? {
        return Ok(());
    }
    let key = i18n::reg::for_user(verb, sid);
    run("reg", &["delete", &key, "/f"])?;
    if folder_verb_exists(sid, verb)? {
        return Err(tf!("{key}: не удалось удалить текущую привязку", "{key}: could not remove the current binding", ja: "{key}: 現在の関連付けを削除できませんでした", pt: "{key}: não foi possível remover a associação atual", zh: "{key}：无法删除当前关联", es: "{key}: no se pudo quitar la asociación actual", de: "{key}: Die aktuelle Zuordnung konnte nicht entfernt werden", fr: "{key} : impossible de supprimer l’association actuelle", tr: "{key}: mevcut bağlamayı kaldıramadı", tw: "{key}：無法移除目前的關聯"));
    }
    Ok(())
}

fn staged_folder_backup(backup: &Path) -> Result<PathBuf, String> {
    let timestamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?.as_nanos();
    Ok(backup.with_extension(format!("stage-{}-{timestamp}.reg", std::process::id())))
}

fn export_folder_binding(verb: &str, backup: &Path) -> Result<(), String> {
    let staging = staged_folder_backup(backup)?;
    let result = (|| {
        run("reg", &["export", verb, &staging.display().to_string(), "/y"])?;
        fs::OpenOptions::new().write(true).open(&staging)
            .and_then(|file| file.sync_all()).map_err(|e| e.to_string())?;
        // Publish a complete export and never overwrite the first copy.
        match fs::hard_link(&staging, backup) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    })();
    let _ = fs::remove_file(&staging);
    result.map_err(|e| format!("{}: {e}", backup.display()))
}

fn restore_folder_binding(sid: &str, verb: &str, backup: &Path) -> Result<(), String> {
    let source = match fs::read(backup) {
        Ok(source) => source,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Older installs had no export when the verb originally did not exist.
            // With no snapshot, only remove a binding that still points to our executable.
            return if our_folder_binding(sid, verb)? { clear_folder_binding(sid, verb) } else { Ok(()) };
        }
        Err(e) => return Err(format!("{}: {e}", backup.display())),
    };
    let staging = staged_folder_backup(backup)?;
    let result = folder_backup::restore_export(
        &source,
        sid,
        verb.strip_prefix("HKCU\\").expect("per-user folder binding"),
        |data| {
            let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&staging).map_err(|e| e.to_string())?;
            f.write_all(&data).map_err(|e| e.to_string())
        },
        || clear_folder_binding(sid, verb),
        |()| {
            run("reg", &["import", &staging.display().to_string()])?;
            if !folder_verb_exists(sid, verb)? {
                return Err(tf!("{verb}: привязка не найдена после импорта", "{verb}: binding missing after import", ja: "{verb}: インポート後に関連付けが見つかりませんでした", pt: "{verb}: associação ausente após a importação", zh: "{verb}：导入后未找到关联", es: "{verb}: falta la asociación después de importar", de: "{verb}: Zuordnung nach dem Import nicht gefunden", fr: "{verb} : association manquante après l’importation", tr: "{verb}: bağlamadan sonra içeri aktarma kayıp", tw: "{verb}：匯入後找不到關聯"));
            }
            Ok(())
        },
    );
    let _ = fs::remove_file(&staging);
    result.map_err(|e| format!("{}: {e}", backup.display()))
}

fn restore_folder_bindings() -> Result<(), String> {
    let sid = &init()?.sid;
    let errors: Vec<_> = RX_FOLDERS.iter().enumerate()
        .filter_map(|(i, verb)| restore_folder_binding(sid, verb, &rx_folders_bak(i)).err()).collect();
    if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
}

pub(crate) fn rx_lnk() -> PathBuf {
    program_data().join(r"plugin-launcher\rs-overlay.lnk")
}

fn remove_dword((key, name): Dword<'_>) -> Result<(), String> {
    let subkey = trim_subkey(key);
    let value_name = wide(name);
    let mut handle = null_mut();
    let code = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), 0, KEY_SET_VALUE, &mut handle) };
    match code {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => return Ok(()),
        ERROR_SUCCESS => {}
        _ => return Err(trim_registry_error(key, name, code)),
    }
    let code = unsafe { RegDeleteValueW(handle, value_name.as_ptr()) };
    unsafe { RegCloseKey(handle) };
    if !matches!(code, ERROR_SUCCESS | ERROR_FILE_NOT_FOUND) {
        return Err(trim_registry_error(key, name, code));
    }
    if trim_read((key, name))?.is_some() {
        return Err(tf!("{key}: не удалось подтвердить удаление {name}", "{key}: could not verify the deletion of {name}", es: "{key}: no se pudo comprobar la eliminación de {name}", de: "{key}: Löschen von {name} konnte nicht überprüft werden", fr: "{key} : impossible de vérifier la suppression de {name}", tr: "{key}: silme işlemi doğrulanamadı {name}", tw: "{key}：無法驗證 {name} 的刪除結果"));
    }
    Ok(())
}

pub(crate) fn rx_installed() -> bool {
    // An interrupted or damaged installation can still have registry changes to undo.
    rx_dir().join("rs-desktop.exe").is_file()
        || rx_dir().join("rust-explorer.exe").is_file()
        || arke_installed_for(ArkeOwner::Shell)
        || !matches!(AUTO_RESTART_SHELL.load(trim_read), Ok(None))
        || !matches!(WINLOGON_SHELL.load(trim_read_sz, trim_read), Ok(None))
}

pub(crate) fn rx_install() -> Result<(), String> {
    if !bar_dir().join("topbar.exe").is_file() {
        return Err(t!("сначала установите topbar: без него после отключения Explorer не будет панели", "install topbar first: without it there will be no bar after Explorer is disabled", ja: "先に topbar をインストールしてください。ないとエクスプローラーを無効にした後にバーがなくなります", pt: "instale a topbar primeiro: sem ela não haverá barra depois que o Explorer for desativado", zh: "请先安装 topbar：否则禁用 Explorer 后将没有任务栏", es: "instala primero la topbar: sin ella no habrá barra cuando se desactive el Explorador", de: "Installieren Sie zuerst topbar: Ohne topbar gibt es nach dem Deaktivieren des Explorers keine Leiste", fr: "installez d’abord topbar : sans lui, aucune barre ne sera disponible après la désactivation de l’Explorateur", tr: "önce üst çubuğu yükleyin: Bu yükleme olmazsa, Explorer devre dışı bırakıldıktan sonra çubuğa veda etmeniz gerekecek", tw: "請先安裝 topbar：否則停用檔案總管後將沒有工作列").into());
    }
    // An older installation may already have applied the tweaks without saving the originals.
    let has_snapshot = AUTO_RESTART_SHELL.load(trim_read)?.is_some();
    let setup_pending = trim_read(RX_SETUP_PENDING)? == Some(1);
    let has_desktop_bin = rx_dir().join("rs-desktop.exe").is_file() || rx_dir().join("rust-explorer.exe").is_file();
    let first_setup = setup_pending || (!has_desktop_bin && !has_snapshot);

    // Acquire & verify Koimsurai/Arke v0.13.2 (4-layer crypto, SEC-03 staging) BEFORE touching shell or folder bindings.
    install_shared_arke(ArkeOwner::Shell)?;

    with_payload(&["rs-desktop.exe", "rs-shell.exe"], |d| {
        for n in ["rs-shell.exe", "rs-desktop.exe", "rust-explorer.exe"] {
            let _ = run("taskkill", &["/f", "/im", n]); // an update: a running exe cannot be overwritten
        }
        fs::create_dir_all(rx_dir()).map_err(|e| e.to_string())?;
        run("reg", &["add", RX_STATE, "/f"])?;
        if first_setup && !setup_pending {
            trim_write(RX_SETUP_PENDING, 1)?;
        }
        let (desk, sh) = (rx_dir().join("rs-desktop.exe"), rx_dir().join("rs-shell.exe"));
        put(&d.join("rs-desktop.exe"), &desk)?;
        put(&d.join("rs-shell.exe"), &sh)?;
        let _ = fs::remove_file(rx_dir().join("rust-explorer.exe"));
        let fm = arke_exe();
        // folders and drives opened by other programs, the desktop, Win+R: Arke (single writer policy, ADR-005).
        // DelegateExecute is emptied on purpose: while it is set, Windows ignores the command and uses Explorer's handler.
        // Another file manager's verbs (Directory Opus, Total Commander) are exported first, once, and imported back on uninstall.
        let sid = &init()?.sid;
        for (i, k) in RX_FOLDERS.iter().enumerate() {
            let bak = rx_folders_bak(i);
            let exists = bak.try_exists().map_err(|e| format!("{}: {e}", bak.display()))?;
            if exists || (folder_verb_exists(sid, k)? && !our_folder_binding(sid, k)?) {
                if !exists {
                    export_folder_binding(&i18n::reg::for_user(k, sid), &bak)?;
                }
                // Check the same format and scope that uninstall requires before replacing a binding.
                let bytes = fs::read(&bak).map_err(|e| format!("{}: {e}", bak.display()))?;
                let verb = k.strip_prefix("HKCU\\").expect("per-user folder binding");
                folder_backup::retarget(&bytes, sid, verb).map_err(|e| format!("{}: {e}", bak.display()))?;
            }
        }
        // Save the baseline after staging the files, immediately before the first shell change.
        if first_setup && !has_snapshot {
            AUTO_RESTART_SHELL.capture(trim_read, trim_write)?;
        }
        if WINLOGON_SHELL.load(trim_read_sz, trim_read)?.is_none() {
            if trim_read_sz(WINLOGON_SHELL.target)?.as_deref().is_some_and(dword_snapshot::is_rs_shell_command) {
                trim_write_sz(WINLOGON_SHELL.saved, "explorer.exe")?;
            } else {
                WINLOGON_SHELL.capture(trim_read_sz, trim_write_sz, trim_read, trim_write)?;
            }
        }
        for k in RX_FOLDERS {
            let key = i18n::reg::for_user(k, sid);
            let c = format!(r"{key}\command");
            run("reg", &["add", &c, "/ve", "/t", "REG_SZ", "/d", &format!("\"{}\" \"%1\"", fm.display()), "/f"])?;
            run("reg", &["add", &c, "/v", "DelegateExecute", "/t", "REG_SZ", "/d", "", "/f"])?;
        }
        // A logon task starts the overlay right at sign-in; Explorer runs the Run key only after its own startup delay (~20 s of
        // plain Windows on screen). Limited run level: the shell side must never run elevated. Fallback: the Run key.
        let task = format!("{} Register-ScheduledTask -TaskName rs-overlay -Force -Action (New-ScheduledTaskAction -Execute '{}' -Argument '--overlay') -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $u) -Principal (New-ScheduledTaskPrincipal -UserId $u -LogonType Interactive -RunLevel Limited) -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -Priority 4) | Out-Null", task_user(), sh.display());
        let task_ok = run("powershell", &["-NoProfile", "-Command", &task]).is_ok();
        if task_ok {
            let _ = run("reg", &["delete", RUN_KEY, "/v", "rs-overlay", "/f"]);
        } else {
            WARN.lock().unwrap().push(t!("задача rs-overlay не создана: запуск через Run, с задержкой Windows", "rs-overlay task was not created: it starts via Run, with a Windows startup delay", ja: "rs-overlay タスクを作成できませんでした: Windows の起動遅延付きで Run 経由で起動します", pt: "a tarefa rs-overlay não foi criada: ela inicia pelo Run, com o atraso de inicialização do Windows", zh: "rs-overlay 计划任务未创建：它将通过 Run 启动，会有 Windows 启动延迟", es: "no se creó la tarea rs-overlay: se inicia mediante Run, con el retraso de inicio de Windows", de: "Aufgabe rs-overlay wurde nicht erstellt: Sie startet über Run, mit Windows-Startverzögerung", fr: "la tâche rs-overlay n’a pas été créée : elle démarre via Run, avec un délai au démarrage de Windows", tr: "rs-overlay görevi oluşturulmadı: Bu görev, “Çalıştır” üzerinden başlatılıyor ve Windows’un açılışında bir gecikme yaşanıyor", tw: "未建立 rs-overlay 排程工作：它將透過 Run 機碼啟動，並會有 Windows 啟動延遲").into());
            run("reg", &["add", RUN_KEY, "/v", "rs-overlay", "/t", "REG_SZ", "/d", &format!("\"{}\" --overlay", sh.display()), "/f"])?;
        }
        // on by default, but an update keeps the user's choice: turning it off in the gear menu must survive a reinstall
        let user_switch = i18n::reg::for_user(RX_SWITCH, sid);
        if first_setup || winrust_common::reg::get_dword(&user_switch, "ReplaceExplorer").is_none() {
            run("reg", &["add", RX_SWITCH, "/v", "ReplaceExplorer", "/t", "REG_DWORD", "/d", "1", "/f"])?;
        }
        if first_setup || winrust_common::reg::get_dword(&user_switch, "BlockFileExplorer").is_none() {
            run("reg", &["add", RX_SWITCH, "/v", "BlockFileExplorer", "/t", "REG_DWORD", "/d", "1", "/f"])?;
        }
        // Prevent Explorer from ever restoring previous folder windows at logon (backed up once for uninstall).
        let user_adv = i18n::reg::for_user(EXPLORER_ADVANCED_KEY, sid);
        if winrust_common::reg::get_dword(&user_switch, "OrigPersistBrowsers").is_none()
            && winrust_common::reg::get_dword(&user_switch, "OrigPersistBrowsersAbsent").is_none()
        {
            match winrust_common::reg::get_dword(&user_adv, "PersistBrowsers") {
                Some(old) => {
                    let _ = run("reg", &["add", RX_SWITCH, "/v", "OrigPersistBrowsers", "/t", "REG_DWORD", "/d", &old.to_string(), "/f"]);
                }
                None => {
                    let _ = run("reg", &["add", RX_SWITCH, "/v", "OrigPersistBrowsersAbsent", "/t", "REG_DWORD", "/d", "1", "/f"]);
                }
            }
        }
        let _ = run("reg", &["add", EXPLORER_ADVANCED_KEY, "/v", "PersistBrowsers", "/t", "REG_DWORD", "/d", "0", "/f"]);
        flush_user_key(sid, RX_SWITCH);
        flush_user_key(sid, EXPLORER_ADVANCED_KEY);
        let replace_enabled = first_setup || winrust_common::reg::get_dword(&user_switch, "ReplaceExplorer").unwrap_or(1) == 1;
        let native_desktop = winrust_common::reg::get_dword(&user_switch, "NativeDesktop") == Some(1);
        if replace_enabled && !native_desktop {
            // Replace HKLM Winlogon\Shell with rs-shell.exe so Windows never spawns explorer.exe on first boot or restart.
            trim_write_sz(WINLOGON_SHELL.target, &dword_snapshot::format_shell_command(&sh))?;
        } else {
            let _ = WINLOGON_SHELL.restore(trim_read_sz, trim_write_sz, trim_read, remove_dword);
        }
        if first_setup || has_snapshot {
            trim_write(AUTO_RESTART_SHELL.target, 0)?;
        } else {
            WARN.lock().unwrap().push(MISSING_AUTO_RESTART_BACKUP.get().into());
        }
        if first_setup {
            apply_service_trim();
            remove_dword(RX_SETUP_PENDING)?;
        }
        let _ = fs::remove_file(start_lnk("Rust Explorer"));
        // the bar's Start panel and search list Start Menu shortcuts only: without one Arke has no entry (and no icon) there
        soft(t!("ярлык «Arke» в меню Пуск не создан", "Start menu shortcut 'Arke' was not created", ja: "スタート メニューのショートカット「Arke」を作成できませんでした", pt: "O atalho 'Arke' do menu Iniciar não foi criado", zh: "开始菜单快捷方式「Arke」未创建", es: "no se creó el acceso directo «Arke» del menú Inicio", de: "Die Startmenü-Verknüpfung „Arke“ wurde nicht erstellt", fr: "le raccourci « Arke » du menu Démarrer n’a pas été créé", tr: "Başlat menüsünde 'Arke' kısayolu oluşturulamadı", tw: "未建立「開始」功能表捷徑「Arke」"), arke_shortcut_aumid(&start_lnk("Arke"), &fm));
        // Start it now, with the user's normal token. The logon task does exactly that (the user's limited token, --overlay);
        // `explorer.exe <shortcut>` is only the fallback: with Explorer not the shell it shows "File system error
        // (-2147219195)" instead of opening the shortcut.
        let lnk = rx_lnk();
        let _ = fs::create_dir_all(lnk.parent().unwrap());
        soft(t!("overlay не запущен сейчас: он стартует при следующем входе", "overlay is not running now: it starts at the next logon", ja: "オーバーレイは現在動作していません: 次回のログオン時に起動します", pt: "o overlay não está em execução agora: ele inicia no próximo logon", zh: "rs-overlay 当前未运行：它会在下次登录时启动", es: "el overlay no está en marcha ahora: se iniciará en el próximo inicio de sesión", de: "overlay läuft derzeit nicht: Es startet bei der nächsten Anmeldung", fr: "la surcouche n’est pas active pour le moment : elle démarrera à la prochaine ouverture de session", tr: "Arayüz şuan çalışmıyor:bir sonraki açışında belki gözükür", tw: "overlay 目前未執行：它將在下次登入時啟動"), shortcut(&lnk, &sh, "--overlay"));
        if !(task_ok && run("schtasks", &["/run", "/tn", "rs-overlay"]).is_ok()) {
            let _ = Command::new("explorer.exe").arg(&lnk).spawn();
        }
        Ok(())
    })
}

pub(crate) fn rx_uninstall() -> Result<(), String> {
    let has_snapshot = AUTO_RESTART_SHELL.load(trim_read)?.is_some();
    let has_shell_snapshot = WINLOGON_SHELL.load(trim_read_sz, trim_read)?.is_some();
    let has_desktop_bin = rx_dir().join("rs-desktop.exe").is_file() || rx_dir().join("rust-explorer.exe").is_file();
    if !has_snapshot && !has_shell_snapshot && trim_read(RX_SETUP_PENDING)? == Some(1) {
        // The installer writes the shell associations only after it captures the baseline.
        let _ = uninstall_shared_arke(ArkeOwner::Shell);
        let dir = rx_dir();
        match fs::remove_dir_all(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        }
        return remove_dword(RX_SETUP_PENDING);
    }
    if !has_snapshot && !has_shell_snapshot && !has_desktop_bin && !arke_installed_for(ArkeOwner::Shell) {
        return Ok(());
    }
    let service_restore = restore_service_trim();
    // Restore HKLM Winlogon\Shell first so Windows always boots back into explorer.exe (or the user's previous shell).
    let shell_restored = WINLOGON_SHELL.restore(trim_read_sz, trim_write_sz, trim_read, remove_dword)?;
    if !shell_restored
        && trim_read_sz(WINLOGON_SHELL.target)?.as_deref().is_some_and(dword_snapshot::is_rs_shell_command)
    {
        trim_write_sz(WINLOGON_SHELL.target, "explorer.exe")?;
    }
    // Also clean up any legacy per-user HKCU Winlogon\Shell override pointing to rs-shell.exe.
    if let Ok(session) = init() {
        let user_wl = i18n::reg::for_user(HKCU_WINLOGON_KEY, &session.sid);
        if winrust_common::reg::get_text(&user_wl, "Shell").as_deref().is_some_and(dword_snapshot::is_rs_shell_command) {
            let _ = run("reg", &["delete", HKCU_WINLOGON_KEY, "/v", "Shell", "/f"]);
        }
        let user_switch = i18n::reg::for_user(RX_SWITCH, &session.sid);
        if let Some(old) = winrust_common::reg::get_dword(&user_switch, "OrigPersistBrowsers") {
            let _ = run("reg", &["add", EXPLORER_ADVANCED_KEY, "/v", "PersistBrowsers", "/t", "REG_DWORD", "/d", &old.to_string(), "/f"]);
        } else if winrust_common::reg::get_dword(&user_switch, "OrigPersistBrowsersAbsent") == Some(1) {
            let _ = run("reg", &["delete", EXPLORER_ADVANCED_KEY, "/v", "PersistBrowsers", "/f"]);
        }
    }
    // Windows may restart its shell again; our hooks off; then the shell back, unelevated, only if none is running
    if !AUTO_RESTART_SHELL.restore(trim_read, trim_write, remove_dword)? && has_desktop_bin {
        WARN.lock().unwrap().push(MISSING_AUTO_RESTART_BACKUP.get().into());
    }
    let _ = run("reg", &["delete", RUN_KEY, "/v", "rs-overlay", "/f"]);
    let _ = run("schtasks", &["/delete", "/tn", "rs-overlay", "/f"]);
    let _ = run("reg", &["delete", RX_SWITCH, "/f"]);
    // Gracefully stop Arke (when Shell is the last owner) and clear any Arke UI handler before restoring `.reg` backups.
    if !arke_installed_for(ArkeOwner::App) {
        let _ = arke_quit_graceful(10);
    }
    let _ = arke_restore_explorer();
    let folder_restore = restore_folder_bindings();
    for n in ["rs-shell.exe", "rs-desktop.exe", "rust-explorer.exe"] {
        let _ = run("taskkill", &["/f", "/im", n]);
    }
    winrust_common::settings::ensure_explorer_shell();
    // Hand back the shell even on a failed import. Keep the executable and every export for retry.
    folder_restore?;
    let _ = fs::remove_file(rx_lnk());
    // Complete the shell hand-off even if a service failed to return to its saved state.
    service_restore?;
    let _ = fs::remove_file(start_lnk("Rust Explorer"));
    uninstall_shared_arke(ArkeOwner::Shell)?;
    let remove_snapshot = run("reg", &["delete", RX_STATE, "/f"]);
    if has_snapshot || has_shell_snapshot {
        remove_snapshot?;
    }
    let _ = fs::remove_dir_all(rx_dir());
    Ok(())
}
