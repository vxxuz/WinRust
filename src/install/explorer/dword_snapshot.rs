//! Snapshot and restore the DWORDs and string settings changed by Arke + rs-desktop (`R4`).

pub(crate) type Dword<'a> = (&'a str, &'a str);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OriginalDword {
    Present(u32),
    Absent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OriginalString {
    Present(String),
    Absent,
}

pub(crate) struct OptionalStringBackup<'a> {
    pub(crate) target: Dword<'a>,
    pub(crate) saved: Dword<'a>,
    pub(crate) absent: Dword<'a>,
}

impl<'a> OptionalStringBackup<'a> {
    pub(crate) fn load(
        &self,
        read_sz: impl Fn(Dword<'a>) -> Result<Option<String>, String>,
        read_dword: impl Fn(Dword<'a>) -> Result<Option<u32>, String>,
    ) -> Result<Option<OriginalString>, String> {
        match (read_sz(self.saved)?, read_dword(self.absent)?) {
            (Some(old), None) => Ok(Some(OriginalString::Present(old))),
            (None, Some(1)) => Ok(Some(OriginalString::Absent)),
            (None, None) => Ok(None),
            _ => Err(format!("{}: invalid snapshot for {}", self.saved.0, self.target.1)),
        }
    }

    pub(crate) fn capture(
        &self,
        read_sz: impl Fn(Dword<'a>) -> Result<Option<String>, String>,
        write_sz: impl Fn(Dword<'a>, &str) -> Result<(), String>,
        read_dword: impl Fn(Dword<'a>) -> Result<Option<u32>, String>,
        write_dword: impl Fn(Dword<'a>, u32) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.load(&read_sz, &read_dword)?.is_some() {
            return Ok(());
        }
        let original = read_sz(self.target)?;
        // Keep a baseline that was saved while we read the live setting.
        if self.load(&read_sz, &read_dword)?.is_some() {
            return Ok(());
        }
        match original {
            Some(old) => write_sz(self.saved, &old),
            None => write_dword(self.absent, 1),
        }
    }

    pub(crate) fn restore(
        &self,
        read_sz: impl Fn(Dword<'a>) -> Result<Option<String>, String>,
        write_sz: impl Fn(Dword<'a>, &str) -> Result<(), String>,
        read_dword: impl Fn(Dword<'a>) -> Result<Option<u32>, String>,
        remove: impl Fn(Dword<'a>) -> Result<(), String>,
    ) -> Result<bool, String> {
        match self.load(&read_sz, &read_dword)? {
            Some(OriginalString::Present(old)) => write_sz(self.target, &old)?,
            Some(OriginalString::Absent) => remove(self.target)?,
            None => return Ok(false),
        }
        Ok(true)
    }
}

/// Formats an executable path for `Winlogon\Shell` with explicit quotes to avoid unquoted-path interception when
/// the path contains spaces (e.g., `C:\Program Files\rust-explorer\rs-shell.exe`).
pub(crate) fn format_shell_command(exe: &std::path::Path) -> String {
    let raw = exe.to_string_lossy();
    let trimmed = raw.trim().trim_matches('"');
    format!("\"{trimmed}\"")
}

/// True when a `Winlogon\Shell` string points to `rs-shell.exe` (quoted or unquoted, with or without arguments).
pub(crate) fn is_rs_shell_command(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    let first = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next().unwrap_or("")
    } else {
        let low = trimmed.to_ascii_lowercase();
        if let Some(idx) = low.find(".exe") {
            &trimmed[..idx + 4]
        } else {
            trimmed.split_whitespace().next().unwrap_or("")
        }
    };
    let name = first.rsplit(['\\', '/']).next().unwrap_or(first);
    name.eq_ignore_ascii_case("rs-shell.exe")
}

pub(crate) struct OptionalDwordBackup<'a> {
    pub(crate) target: Dword<'a>,
    pub(crate) saved: Dword<'a>,
    pub(crate) absent: Dword<'a>,
}

impl<'a> OptionalDwordBackup<'a> {
    pub(crate) fn load(&self, read: impl Fn(Dword<'a>) -> Result<Option<u32>, String>) -> Result<Option<OriginalDword>, String> {
        match (read(self.saved)?, read(self.absent)?) {
            (Some(old), None) => Ok(Some(OriginalDword::Present(old))),
            (None, Some(1)) => Ok(Some(OriginalDword::Absent)),
            (None, None) => Ok(None),
            _ => Err(format!("{}: invalid snapshot for {}", self.saved.0, self.target.1)),
        }
    }

    pub(crate) fn capture(
        &self,
        read: impl Fn(Dword<'a>) -> Result<Option<u32>, String>,
        write: impl Fn(Dword<'a>, u32) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.load(&read)?.is_some() {
            return Ok(());
        }
        let original = read(self.target)?;
        // Keep a baseline that was saved while we read the live setting.
        if self.load(&read)?.is_some() {
            return Ok(());
        }
        match original {
            Some(old) => write(self.saved, old),
            None => write(self.absent, 1),
        }
    }

    pub(crate) fn restore(
        &self,
        read: impl Fn(Dword<'a>) -> Result<Option<u32>, String>,
        write: impl Fn(Dword<'a>, u32) -> Result<(), String>,
        remove: impl Fn(Dword<'a>) -> Result<(), String>,
    ) -> Result<bool, String> {
        match self.load(read)? {
            Some(OriginalDword::Present(old)) => write(self.target, old)?,
            Some(OriginalDword::Absent) => remove(self.target)?,
            None => return Ok(false),
        }
        Ok(true)
    }
}

pub(crate) fn backup_and_set<'a>(
    setting: Dword<'a>,
    backup: Dword<'a>,
    new: u32,
    read: impl Fn(Dword<'a>) -> Result<Option<u32>, String>,
    write: impl Fn(Dword<'a>, u32) -> Result<(), String>,
) -> Result<bool, String> {
    let Some(old) = read(setting)? else { return Ok(false) };
    if old == new {
        return Ok(false);
    }
    if read(backup)?.is_none() {
        write(backup, old)?;
    }
    write(setting, new)?;
    Ok(true)
}

pub(crate) fn restore<'a>(
    setting: Dword<'a>,
    backup: Dword<'a>,
    read: impl Fn(Dword<'a>) -> Result<Option<u32>, String>,
    write: impl Fn(Dword<'a>, u32) -> Result<(), String>,
) -> Result<bool, String> {
    let Some(old) = read(backup)? else { return Ok(false) };
    if read(setting)? != Some(old) {
        write(setting, old)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::HashMap};

    const START: Dword<'static> = ("Services\\Example", "Start");
    const BACKUP: Dword<'static> = ("Installer", "Example");

    #[derive(Default)]
    struct Registry {
        values: RefCell<HashMap<Dword<'static>, u32>>,
        write_error: Option<Dword<'static>>,
    }

    impl Registry {
        fn get(&self, key: Dword<'static>) -> Option<u32> {
            self.values.borrow().get(&key).copied()
        }

        fn write(&self, key: Dword<'static>, value: u32) -> Result<(), String> {
            if self.write_error == Some(key) {
                return Err("access denied".into());
            }
            self.values.borrow_mut().insert(key, value);
            Ok(())
        }

        fn apply(&self, new: u32) -> Result<bool, String> {
            backup_and_set(START, BACKUP, new, |key| Ok(self.get(key)), |key, value| self.write(key, value))
        }

        fn undo(&self) -> Result<bool, String> {
            restore(START, BACKUP, |key| Ok(self.get(key)), |key, value| self.write(key, value))
        }
    }

    const SHELL: OptionalDwordBackup<'static> = OptionalDwordBackup {
        target: ("Winlogon", "AutoRestartShell"),
        saved: ("Installer", "AutoRestartShell"),
        absent: ("Installer", "AutoRestartShellAbsent"),
    };

    fn capture_shell(reg: &Registry) -> Result<(), String> {
        SHELL.capture(|key| Ok(reg.get(key)), |key, value| reg.write(key, value))
    }

    fn restore_shell(reg: &Registry) -> Result<bool, String> {
        SHELL.restore(|key| Ok(reg.get(key)), |key, value| reg.write(key, value), |key| {
            if reg.write_error == Some(key) {
                return Err("access denied".into());
            }
            reg.values.borrow_mut().remove(&key);
            Ok(())
        })
    }

    #[test]
    fn shell_value_returns_to_its_first_snapshot() {
        let reg = Registry::default();
        reg.write(SHELL.target, u32::MAX).unwrap();
        capture_shell(&reg).unwrap();
        reg.write(SHELL.target, 0).unwrap();
        capture_shell(&reg).unwrap();
        assert!(restore_shell(&reg).unwrap());
        assert_eq!(reg.get(SHELL.target), Some(u32::MAX));
    }

    #[test]
    fn shell_value_originally_absent_is_deleted_even_on_retry() {
        let reg = Registry::default();
        capture_shell(&reg).unwrap();
        reg.write(SHELL.target, 0).unwrap();
        capture_shell(&reg).unwrap();
        assert!(restore_shell(&reg).unwrap());
        assert!(restore_shell(&reg).unwrap());
        assert_eq!(reg.get(SHELL.target), None);
        assert_eq!(reg.get(SHELL.absent), Some(1));
    }

    #[test]
    fn missing_snapshot_leaves_shell_value_alone_and_legacy_backup_is_read() {
        let reg = Registry::default();
        reg.write(SHELL.target, 0).unwrap();
        assert!(!restore_shell(&reg).unwrap());
        assert_eq!(reg.get(SHELL.target), Some(0));
        reg.write(SHELL.saved, 1).unwrap();
        assert!(restore_shell(&reg).unwrap());
        assert_eq!(reg.get(SHELL.target), Some(1));
    }

    #[test]
    fn unknown_or_inconsistent_registry_state_is_not_treated_as_absent() {
        let reg = Registry::default();
        assert!(SHELL.capture(|key| {
            if key == SHELL.target { Err("access denied".into()) } else { Ok(reg.get(key)) }
        }, |key, value| reg.write(key, value)).is_err());
        assert!(reg.values.borrow().is_empty());
        reg.write(SHELL.target, 0).unwrap();
        reg.write(SHELL.saved, 1).unwrap();
        reg.write(SHELL.absent, 1).unwrap();
        assert!(restore_shell(&reg).is_err());
        assert_eq!(reg.get(SHELL.target), Some(0));
    }

    #[test]
    fn a_failed_delete_leaves_the_absence_marker_for_retry() {
        let reg = Registry { write_error: Some(SHELL.target), ..Registry::default() };
        reg.write(SHELL.absent, 1).unwrap();
        reg.values.borrow_mut().insert(SHELL.target, 0);
        assert!(restore_shell(&reg).is_err());
        assert_eq!(reg.get(SHELL.absent), Some(1));
        assert_eq!(reg.get(SHELL.target), Some(0));
    }

    #[test]
    fn keeps_the_original_across_retries_and_restores_it() {
        let reg = Registry::default();
        reg.write(START, 3).unwrap();
        assert!(reg.apply(4).unwrap());
        assert!(reg.apply(2).unwrap());
        assert_eq!(reg.get(BACKUP), Some(3));
        assert!(reg.undo().unwrap());
        assert_eq!(reg.get(START), Some(3));
    }

    #[test]
    fn leaves_missing_targets_and_legacy_installations_alone() {
        let reg = Registry::default();
        assert!(!reg.apply(4).unwrap());
        assert!(reg.values.borrow().is_empty());
        reg.write(START, 4).unwrap();
        assert!(!reg.undo().unwrap());
        assert_eq!(reg.get(START), Some(4));
    }

    #[test]
    fn a_failed_snapshot_prevents_the_system_write() {
        let reg = Registry { write_error: Some(BACKUP), ..Registry::default() };
        reg.write(START, 3).unwrap();
        assert!(reg.apply(4).is_err());
        assert_eq!(reg.get(START), Some(3));
    }

    #[test]
    fn a_failed_restore_leaves_the_backup_for_retry() {
        let reg = Registry { write_error: Some(START), ..Registry::default() };
        reg.write(BACKUP, 3).unwrap();
        reg.values.borrow_mut().insert(START, 4);
        assert!(reg.undo().is_err());
        assert_eq!(reg.get(BACKUP), Some(3));
    }

    #[test]
    fn a_read_error_is_not_treated_as_a_missing_value() {
        let reg = Registry::default();
        let result = backup_and_set(START, BACKUP, 4, |_| Err("access denied".into()), |key, value| reg.write(key, value));
        assert!(result.is_err());
        assert!(reg.values.borrow().is_empty());
    }

    #[test]
    fn winlogon_shell_string_snapshot_captures_and_restores_cleanly() {
        const WINLOGON_SHELL: OptionalStringBackup<'static> = OptionalStringBackup {
            target: ("Winlogon", "Shell"),
            saved: ("Installer", "WinlogonShell"),
            absent: ("Installer", "WinlogonShellAbsent"),
        };
        let dwords = RefCell::new(HashMap::<Dword<'static>, u32>::new());
        let strings = RefCell::new(HashMap::<Dword<'static>, String>::new());
        strings.borrow_mut().insert(WINLOGON_SHELL.target, "explorer.exe".into());

        let read_sz = |k: Dword<'static>| Ok(strings.borrow().get(&k).cloned());
        let write_sz = |k: Dword<'static>, v: &str| {
            strings.borrow_mut().insert(k, v.to_string());
            Ok(())
        };
        let read_dw = |k: Dword<'static>| Ok(dwords.borrow().get(&k).copied());
        let write_dw = |k: Dword<'static>, v: u32| {
            dwords.borrow_mut().insert(k, v);
            Ok(())
        };
        let remove = |k: Dword<'static>| {
            strings.borrow_mut().remove(&k);
            Ok(())
        };

        WINLOGON_SHELL.capture(read_sz, write_sz, read_dw, write_dw).unwrap();
        let shell_cmd = format_shell_command(std::path::Path::new(r"C:\Program Files\rust-explorer\rs-shell.exe"));
        assert_eq!(shell_cmd, r#""C:\Program Files\rust-explorer\rs-shell.exe""#);
        write_sz(WINLOGON_SHELL.target, &shell_cmd).unwrap();
        // Second capture on reinstall/update must preserve the original explorer.exe baseline.
        WINLOGON_SHELL.capture(read_sz, write_sz, read_dw, write_dw).unwrap();
        assert_eq!(read_sz(WINLOGON_SHELL.saved).unwrap().as_deref(), Some("explorer.exe"));
        assert!(WINLOGON_SHELL.restore(read_sz, write_sz, read_dw, remove).unwrap());
        assert_eq!(read_sz(WINLOGON_SHELL.target).unwrap().as_deref(), Some("explorer.exe"));
    }

    #[test]
    fn rs_shell_command_detection_handles_quotes_paths_and_args() {
        assert!(is_rs_shell_command(r#""C:\Program Files\rust-explorer\rs-shell.exe""#));
        assert!(is_rs_shell_command(r#"C:\Program Files\rust-explorer\RS-SHELL.EXE --overlay"#));
        assert!(is_rs_shell_command("rs-shell.exe"));
        assert!(!is_rs_shell_command("explorer.exe"));
        assert!(!is_rs_shell_command(r"C:\Windows\explorer.exe"));
        assert!(!is_rs_shell_command(""));
    }
}
