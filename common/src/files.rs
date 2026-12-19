//! Only the file-system subset of Explorer's commands belongs to the replacement.
use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    Default,
    Directory(String),
    Select(String),
}

impl Target {
    pub fn directory(path: &str) -> Option<Self> {
        let path = path.trim().trim_matches('"');
        let path = std::path::absolute(path).ok()?;
        path.is_dir().then(|| Self::Directory(path.to_string_lossy().into_owned()))
    }

    pub fn explorer_args(args: &str) -> Option<Self> {
        let args = args.trim();
        if args.is_empty() {
            return Some(Self::Default);
        }
        if let Some((verb, target)) = args.split_once(',') {
            if verb.eq_ignore_ascii_case("/select") {
                let path = std::path::absolute(target.trim().trim_matches('"')).ok()?;
                return path.is_file().then(|| Self::Select(path.to_string_lossy().into_owned()));
            }
            if verb.eq_ignore_ascii_case("/e") || verb.eq_ignore_ascii_case("/n") {
                return Self::directory(target);
            }
        }
        Self::directory(args)
    }

    /// Returns the `Arke v0.13.2`-compatible CLI arguments for launching `self` (never emits `--select`).
    pub fn launch_args(&self, new_window: bool) -> Vec<&str> {
        let mut args = match self {
            Self::Default => vec![],
            Self::Directory(path) => vec![path.as_str()],
            // Arke opens the parent directory and highlights a plain file path (`open_request.rs`),
            // and also honors `--new-window`; `--select` is not a valid Arke flag.
            Self::Select(path) => vec![path.as_str()],
        };
        if new_window {
            args.push("--new-window");
        }
        args
    }

    pub fn launch(&self, executable: &Path, new_window: bool) -> bool {
        if let Self::Select(path) = self
            && !new_window
            && let Some(json) = crate::arke_reveal_json(path)
            && crate::spawn_arke_api(executable, &json)
        {
            return true;
        }
        let args = self.launch_args(new_window);
        crate::launch::executable_args(executable, &args)
    }
}

pub fn windows_explorer(exe: &str) -> bool {
    exe.eq_ignore_ascii_case("explorer")
        || exe.eq_ignore_ascii_case("explorer.exe")
        || std::env::var("windir").is_ok_and(|dir| exe.eq_ignore_ascii_case(&format!(r"{dir}\explorer.exe")))
}

#[cfg(test)]
mod tests {
    use super::Target;

    #[test]
    fn a_real_file_and_directory_are_supported_but_namespaces_stay_in_windows() {
        let dir = std::env::current_dir().unwrap();
        let file = dir.join("Cargo.toml");
        assert_eq!(Target::explorer_args(&format!("/select,\"{}\"", file.display())), Some(Target::Select(file.to_string_lossy().into())));
        assert_eq!(Target::explorer_args(&format!("/e,\"{}\"", dir.display())), Some(Target::Directory(dir.to_string_lossy().into())));
        for address in ["shell:MyComputerFolder", "shell:ControlPanelFolder", "ms-settings:", "/factory,{1234} -Embedding"] {
            assert_eq!(Target::explorer_args(address), None);
        }
    }

    #[test]
    fn arke_launch_args_never_emit_legacy_select_flag() {
        let sel = Target::Select(r"C:\Windows\notepad.exe".into());
        assert_eq!(sel.launch_args(false), vec![r"C:\Windows\notepad.exe"]);
        assert_eq!(sel.launch_args(true), vec![r"C:\Windows\notepad.exe", "--new-window"]);
        assert!(!sel.launch_args(false).contains(&"--select"));
        assert!(!sel.launch_args(true).contains(&"--select"));
        assert_eq!(Target::Default.launch_args(false), Vec::<&str>::new());
        assert_eq!(Target::Default.launch_args(true), vec!["--new-window"]);
        assert_eq!(Target::Directory(r"D:\Work".into()).launch_args(true), vec![r"D:\Work", "--new-window"]);
    }
}
