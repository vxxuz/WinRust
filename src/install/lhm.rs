//! Bundled LibreHardwareMonitorLib (v0.9.6, MPL-2.0) + signed PawnIO (2.2.0) + headless
//! `WinRustLhmSensor.exe` daemon running under LocalSystem (`WinRust-LHM` task) to feed live
//! CPU temperatures to Dynamic Island via read-only shared memory `Global\WinRust_LHM_Temp`.
use crate::*;

const LHM_TASK_NAME: &str = "WinRust-LHM";

pub(crate) fn lhm_dir() -> PathBuf {
    program_files().join("WinRust-LHM")
}

pub(crate) fn lhm_sensor_exe() -> PathBuf {
    lhm_dir().join("WinRustLhmSensor.exe")
}

fn pawnio_installed() -> bool {
    out("sc", &["query", "PawnIO"]).is_ok()
}

fn build_expand_archive_script(zip_path: &Path, dst_dir: &Path) -> String {
    let z = escape_ps_single_quoted(&zip_path.to_string_lossy());
    let d = escape_ps_single_quoted(&dst_dir.to_string_lossy());
    format!(
        "New-Item -ItemType Directory -Force -Path '{d}' | Out-Null; Expand-Archive -LiteralPath '{z}' -DestinationPath '{d}' -Force"
    )
}

fn build_lhm_task_script(exe: &Path, work_dir: &Path) -> String {
    let exe_esc = escape_ps_single_quoted(&exe.to_string_lossy());
    let dir_esc = escape_ps_single_quoted(&work_dir.to_string_lossy());
    format!(
        "Register-ScheduledTask -TaskName {LHM_TASK_NAME} -Force -Action (New-ScheduledTaskAction -Execute '{exe_esc}' -WorkingDirectory '{dir_esc}') -Trigger (New-ScheduledTaskTrigger -AtStartup) -Principal (New-ScheduledTaskPrincipal -UserId 'NT AUTHORITY\\SYSTEM' -LogonType ServiceAccount -RunLevel Highest) -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -Priority 4) | Out-Null"
    )
}

pub(crate) fn lhm_install() -> Result<(), String> {
    let stage = program_files().join(format!("plugin-launcher-lhm-{}", std::process::id()));
    fs::create_dir_all(&stage).map_err(|e| format!("{}: {e}", stage.display()))?;

    let result = (|| -> Result<(), String> {
        // 1. Silently install signed PawnIO driver if not already installed.
        if !pawnio_installed() {
            let pawn_exe = stage.join("PawnIO_setup.exe");
            fs::write(&pawn_exe, PAWNIO_SETUP).map_err(|e| format!("write PawnIO_setup.exe: {e}"))?;
            let status = Command::new(&pawn_exe)
                .args(["-install", "-silent"])
                .creation_flags(0x0800_0000)
                .status()
                .map_err(|e| format!("PawnIO_setup.exe: {e}"))?;
            if !status.success() {
                log(&format!("PawnIO_setup.exe exited with {:?}", status.code()));
            }
        }

        // 2. Stop any running sensor instances and unpack bundled LibreHardwareMonitor v0.9.6 DLLs.
        let _ = run("taskkill", &["/f", "/im", "WinRustLhmSensor.exe"]);
        let _ = run("taskkill", &["/f", "/im", "LibreHardwareMonitor.exe"]);
        thread::sleep(std::time::Duration::from_millis(300));
        let zip_path = stage.join("LibreHardwareMonitor.zip");
        fs::write(&zip_path, LHM_ZIP).map_err(|e| format!("write LibreHardwareMonitor.zip: {e}"))?;
        let dst = lhm_dir();
        let expand_script = build_expand_archive_script(&zip_path, &dst);
        let expand_enc = encode_ps_command(&expand_script);
        run("powershell", &["-NoProfile", "-NonInteractive", "-EncodedCommand", &expand_enc])?;

        // 3. Install headless WinRustLhmSensor.exe + matching assembly binding redirect config.
        let exe = lhm_sensor_exe();
        fs::write(&exe, LHM_SENSOR_EXE).map_err(|e| format!("{}: {e}", exe.display()))?;
        let src_cfg = dst.join("LibreHardwareMonitor.exe.config");
        let dst_cfg = dst.join("WinRustLhmSensor.exe.config");
        if src_cfg.is_file() {
            let _ = fs::copy(&src_cfg, &dst_cfg);
        }

        // 4. Register LocalSystem startup task (headless, zero tray icon, zero UAC) and start immediately.
        let task_script = build_lhm_task_script(&exe, &dst);
        let task_enc = encode_ps_command(&task_script);
        run("powershell", &["-NoProfile", "-NonInteractive", "-EncodedCommand", &task_enc])?;
        let _ = run("schtasks", &["/run", "/tn", LHM_TASK_NAME]);
        log("WinRustLhmSensor (LibreHardwareMonitorLib v0.9.6 + PawnIO) installed and started");
        Ok(())
    })();

    let _ = fs::remove_dir_all(&stage);
    result
}

pub(crate) fn lhm_uninstall() {
    let _ = run("schtasks", &["/delete", "/tn", LHM_TASK_NAME, "/f"]);
    let _ = run("taskkill", &["/f", "/im", "WinRustLhmSensor.exe"]);
    let _ = run("taskkill", &["/f", "/im", "LibreHardwareMonitor.exe"]);
    thread::sleep(std::time::Duration::from_millis(200));
    let _ = fs::remove_dir_all(lhm_dir());
}
