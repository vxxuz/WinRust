//! Update check gate (`SEC-01`, `AC-SEC-02`).
//!
//! In default WinRust builds (`upstream-updater` feature OFF), the upstream unsigned GitHub
//! self-updater is completely compiled out: all updates flow exclusively through WinRust's
//! Ed25519-signed `winrust-manifest 1` pipeline (`WinRust-update` task).

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[allow(dead_code)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub tag: String,
}

type Outcome = Result<String, (String, String, String)>;

#[cfg(not(feature = "upstream-updater"))]
mod disabled {
    use super::Outcome;

    pub fn begin_install() -> bool {
        false
    }

    pub fn finish_install(_r: Outcome) {}

    pub fn take_install() -> Option<Outcome> {
        None
    }

    pub fn check() -> Result<Option<(String, String)>, String> {
        Ok(None)
    }

    pub fn available() -> Option<(String, String)> {
        None
    }

    pub fn install(_version: &str) -> Result<(), String> {
        Err("Updates are managed exclusively by WinRust Ed25519 Updater.".into())
    }

    pub fn cleanup() {}

    pub fn start() {}
}

#[cfg(not(feature = "upstream-updater"))]
pub use disabled::*;

#[cfg(feature = "upstream-updater")]
mod upstream {
    use super::{Outcome, Release, CURRENT};
    use std::sync::Mutex;
    use std::time::Duration;

    const REPO: &str = "GodrezJr2/MacDock";
    const UA: &str = "User-Agent: MacDock\r\n";

    static LATEST: Mutex<Option<Release>> = Mutex::new(None);
    static INSTALLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    static OUTCOME: Mutex<Option<Outcome>> = Mutex::new(None);

    pub fn begin_install() -> bool {
        !INSTALLING.swap(true, std::sync::atomic::Ordering::SeqCst)
    }

    pub fn finish_install(r: Outcome) {
        if let Ok(mut slot) = OUTCOME.lock() {
            *slot = Some(r);
        }
    }

    pub fn take_install() -> Option<Outcome> {
        let r = OUTCOME.lock().ok()?.take()?;
        if r.is_err() {
            INSTALLING.store(false, std::sync::atomic::Ordering::SeqCst);
        }
        Some(r)
    }

    fn parse(v: &str) -> Vec<u64> {
        v.trim()
            .trim_start_matches(['v', 'V'])
            .split('.')
            .map(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0))
            .collect()
    }

    pub fn newer(a: &str, b: &str) -> bool {
        let (mut x, mut y) = (parse(a), parse(b));
        let n = x.len().max(y.len());
        x.resize(n, 0);
        y.resize(n, 0);
        x > y
    }

    pub fn check() -> Result<Option<(String, String)>, String> {
        let (status, body) = crate::claude_oauth::get(
            "api.github.com",
            &format!("/repos/{REPO}/releases/latest"),
            "Accept: application/vnd.github+json\r\nUser-Agent: MacDock\r\n",
        )?;
        if status != 200 {
            return Err(format!("GitHub answered {status}"));
        }
        let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| "bad answer".to_string())?;
        let tag = v["tag_name"].as_str().unwrap_or_default().to_string();
        let url = v["html_url"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("https://github.com/{REPO}/releases/latest"));
        let found = newer(&tag, CURRENT).then(|| (tag.trim_start_matches(['v', 'V']).to_string(), url));
        if let Ok(mut slot) = LATEST.lock() {
            *slot = found.clone().map(|(version, url)| Release { version, url, tag: tag.clone() });
        }
        Ok(found)
    }

    pub fn available() -> Option<(String, String)> {
        LATEST.lock().ok()?.as_ref().map(|r| (r.version.clone(), r.url.clone()))
    }

    pub fn install(_version: &str) -> Result<(), String> {
        Err("Upstream unsigned binary swap is disabled in WinRust.".into())
    }

    pub fn cleanup() {}

    pub fn start() {
        crate::winrust_adapter::spawn_guarded("upstream-update-check", || {
            std::thread::sleep(Duration::from_secs(20));
            loop {
                let _ = check();
                std::thread::sleep(Duration::from_secs(6 * 3600));
            }
        });
    }
}

#[cfg(feature = "upstream-updater")]
pub use upstream::*;
