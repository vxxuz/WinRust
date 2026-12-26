//! Bundled LibreHardwareMonitor (v0.9.6, MPL-2.0) + signed PawnIO (2.2.0) sensor provider
//! for Dynamic Island CPU/GPU hardware temperature monitoring (`root\LibreHardwareMonitor` WMI).
use crate::*;

const LHM_TASK_NAME: &str = "WinRust-LHM";

pub(crate) fn lhm_dir() -> PathBuf {
    program_files().join("WinRust-LHM")
}

pub(crate) fn lhm_exe() -> PathBuf {
    lhm_dir().join("LibreHardwareMonitor.exe")
}

/// Minimal silent configuration: starts minimized in tray, exposes CPU/GPU/Mainboard WMI sensors,
/// disables unused pollers & web server to keep idle RAM/CPU footprint minimal.
const LHM_DEFAULT_CONFIG: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<configuration>
  <appSettings>
    <add key="minTrayMenuItem" value="true" />
    <add key="minCloseMenuItem" value="true" />
    <add key="startMinMenuItem" value="true" />
    <add key="cpuMenuItem" value="true" />
    <add key="gpuMenuItem" value="true" />
    <add key="mainboardMenuItem" value="true" />
    <add key="ramMenuItem" value="false" />
    <add key="hddMenuItem" value="false" />
    <add key="nicMenuItem" value="false" />
    <add key="psuMenuItem" value="false" />
    <add key="controllerMenuItem" value="false" />
    <add key="batteryMenuItem" value="false" />
    <add key="runWebServerMenuItem" value="false" />
  </appSettings>
</configuration>
"#;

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

fn build_lhm_task_script(user_prelude: &str, exe: &Path, work_dir: &Path) -> String {
    let exe_esc = escape_ps_single_quoted(&exe.to_string_lossy());
    let dir_esc = escape_ps_single_quoted(&work_dir.to_string_lossy());
    format!(
        "{user_prelude} Register-ScheduledTask -TaskName {LHM_TASK_NAME} -Force -Action (New-ScheduledTaskAction -Execute '{exe_esc}' -WorkingDirectory '{dir_esc}') -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $u) -Principal (New-ScheduledTaskPrincipal -UserId $u -LogonType Interactive -RunLevel Highest) -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -Priority 4) | Out-Null"
    )
}

pub(crate) fn lhm_install() -> Result<(), String> {
    let stage = program_files().join(format!("plugin-launcher-lhm-{}", std::process::id()));
    fs::create_dir_all(&stage).map_err(|e| format!("{}: {e}", stage.display()))?;

    let result = (|| -> Result<(), String> {
        // 1. Silently install signed PawnIO driver if not already installed so LHM v0.9.6 never prompts.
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

        // 2. Stop any running LibreHardwareMonitor and unpack bundled v0.9.6 archive into Program Files\WinRust-LHM.
        let _ = run("taskkill", &["/f", "/im", "LibreHardwareMonitor.exe"]);
        thread::sleep(std::time::Duration::from_millis(300));
        let zip_path = stage.join("LibreHardwareMonitor.zip");
        fs::write(&zip_path, LHM_ZIP).map_err(|e| format!("write LibreHardwareMonitor.zip: {e}"))?;
        let dst = lhm_dir();
        let expand_script = build_expand_archive_script(&zip_path, &dst);
        let expand_enc = encode_ps_command(&expand_script);
        run("powershell", &["-NoProfile", "-NonInteractive", "-EncodedCommand", &expand_enc])?;

        // 3. Seed silent config if not already present (preserves existing user preferences on reinstall).
        let cfg = dst.join("LibreHardwareMonitor.config");
        if !cfg.is_file() {
            fs::write(&cfg, LHM_DEFAULT_CONFIG).map_err(|e| format!("{}: {e}", cfg.display()))?;
        }

        // 4. Register elevated interactive logon task (zero UAC at login) and start immediately.
        let exe = lhm_exe();
        if !exe.is_file() {
            return Err(format!("{} missing after extraction", exe.display()));
        }
        let task_script = build_lhm_task_script(&task_user(), &exe, &dst);
        let task_enc = encode_ps_command(&task_script);
        run("powershell", &["-NoProfile", "-NonInteractive", "-EncodedCommand", &task_enc])?;
        let _ = run("schtasks", &["/run", "/tn", LHM_TASK_NAME]);
        log("LibreHardwareMonitor v0.9.6 + PawnIO installed and started");
        Ok(())
    })();

    let _ = fs::remove_dir_all(&stage);
    result
}

pub(crate) fn lhm_uninstall() {
    let _ = run("schtasks", &["/delete", "/tn", LHM_TASK_NAME, "/f"]);
    let _ = run("taskkill", &["/f", "/im", "LibreHardwareMonitor.exe"]);
    thread::sleep(std::time::Duration::from_millis(200));
    let _ = fs::remove_dir_all(lhm_dir());
}
