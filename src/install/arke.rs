//! Verified on-demand fetch, optional offline companion handling, 4-layer cryptographic
//! verification (`SHA-256` + `.minisig` Ed25519/BLAKE2b-512 `allow_legacy=false` + `file:` + `version:`),
//! shared `R3`/`R4` refcounting, license bundle copy (`LIC-01..10`), and GPU fallback helpers
//! for `Koimsurai/Arke v0.13.2` (`AGPL-3.0-only`, *mere aggregate* per `ADR-006` & `ADR-007`).
//!
//! Self-contained module (zero `crate::*` imports) so it compiles both inside `plugin-launcher`
//! (`mod arke; pub(crate) use arke::*;`) and as a standalone `[[test]]` target on host Linux/Windows.
#![cfg_attr(not(windows), allow(dead_code))]

use minisign_verify::{PublicKey, Signature};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    thread,
    time::Duration,
};
#[cfg(windows)]
use std::time::Instant;

#[allow(dead_code)]
pub(crate) const ARKE_VERSION: &str = "0.13.2";
#[allow(dead_code)]
pub(crate) const ARKE_COMMIT: &str = "4cad40ee2b63a7b6bec084c3e57eff5e8dc6f7a3";
#[allow(dead_code)]
pub(crate) const ARKE_EXE_NAME: &str = "arke-0.13.2.exe";
#[allow(dead_code)]
pub(crate) const ARKE_MINISIG_NAME: &str = "arke-0.13.2.exe.minisig";
#[allow(dead_code)]
pub(crate) const ARKE_SHA256: &str = "b502eac7cdc6e5ba76c9e73735e1626cf428c5a70b63474f16b0e678d7a21a98";
#[allow(dead_code)]
pub(crate) const ARKE_MINISIGN_PUBKEY: &str = "RWTaWSr3SFSSunIocrKdQcaM3w3q2qEHs+gw6rfwWnfmm41uuixOzGNm";
#[allow(dead_code)]
pub(crate) const ARKE_OFFICIAL_BASE_URL: &str = "https://github.com/Koimsurai/Arke/releases/download/v0.13.2/";
#[allow(dead_code)]
pub(crate) const ARKE_LATEST_BASE_URL: &str = "https://github.com/Koimsurai/Arke/releases/latest/download/";
#[allow(dead_code)]
pub(crate) const ARKE_LATEST_EXE_NAME: &str = "arke.exe";
#[allow(dead_code)]
pub(crate) const ARKE_LATEST_MINISIG_NAME: &str = "arke.exe.minisig";
#[allow(dead_code)]
pub(crate) const ARKE_LATEST_SHA256_NAME: &str = "arke.exe.sha256";
#[allow(dead_code)]
pub(crate) const ARKE_RELEASE_PAGE_URL: &str = "https://github.com/Koimsurai/Arke/releases/tag/v0.13.2";
#[allow(dead_code)]
pub(crate) const ARKE_RAW_BASE_URL: &str = "https://raw.githubusercontent.com/Koimsurai/Arke/4cad40ee2b63a7b6bec084c3e57eff5e8dc6f7a3/";
#[allow(dead_code)]
pub(crate) const ARKE_STATE_KEY: &str = r"HKLM\SOFTWARE\plugin-launcher\arke";
#[allow(dead_code)]
pub(crate) const ARKE_AUMID: &str = "Koimsurai.Arke";
#[allow(dead_code)]
pub(crate) const ARKE_COM_CLSID: &str = "{8F3B6C21-4E7A-4D2B-9C5E-A1D04F7E3340}";
#[allow(dead_code)]
pub(crate) const ARKE_LICENSE_FILES: [&str; 5] = [
    "LICENSE",
    "NOTICE",
    "THIRD_PARTY_NOTICES.md",
    "THIRD_PARTY_LICENSES.md",
    "SOURCE_OFFER.txt",
];

const BLOCKED_IMPERSONATORS: [&str; 2] = ["arke-explorer.com", "github.com/arke-file-explorer"];

/// Which WinRust component holds a reference to the shared `%ProgramFiles%\WinRust-Arke\arke.exe` binary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArkeOwner {
    /// Standalone `R3` (`rust-explorer-app` / `Arke (App)`).
    App,
    /// Shell replacement `R4` (`rust-explorer` / `Arke + rs-desktop`).
    Shell,
}

impl ArkeOwner {
    pub(crate) const fn reg_value(self) -> &'static str {
        match self {
            Self::App => "App",
            Self::Shell => "Shell",
        }
    }
}

/// Non-blocking status probe for `M-D5` row badges (`Verified`, `Missing payload`, or default online).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ArkeCompanionStatus {
    VerifiedReady(PathBuf),
    MissingPayload,
    OnlineOnly,
}

/// Result of the 4-layer cryptographic verification check (`ADR-007`, `M-D7` Panel B1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ArkeVerifyReport {
    pub sha256_ok: bool,
    pub minisig_ok: bool,
    pub file_ok: bool,
    pub version_ok: bool,
    pub detail: String,
}

impl ArkeVerifyReport {
    pub(crate) fn all_passed(&self) -> bool {
        self.sha256_ok && self.minisig_ok && self.file_ok && self.version_ok
    }
}

/// Machine-readable classification for Arke acquisition, security, and verification failures (`M-D7`).
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArkeErrorKind {
    BlockedImpersonatorUrl,
    InvalidUrl,
    StagingUntrusted,
    ReparsePointDetected,
    DownloadFailed,
    MissingCompanionPayload,
    VerificationFailed,
    SmokeCheckFailed,
    InstallIoFailed,
}

static COMPANION_BUNDLE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
static LAST_VERIFY_REPORT: Mutex<Option<ArkeVerifyReport>> = Mutex::new(None);

fn program_files_root() -> PathBuf {
    PathBuf::from(env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into()))
}

/// Shared installation directory: `%ProgramFiles%\WinRust-Arke` (avoids conflicts with standalone user installs).
pub(crate) fn arke_dir() -> PathBuf {
    program_files_root().join("WinRust-Arke")
}

/// Shared executable path: `%ProgramFiles%\WinRust-Arke\arke.exe`.
pub(crate) fn arke_exe() -> PathBuf {
    arke_dir().join("arke.exe")
}

/// Returns the last 4-layer verification report captured during installation (for `M-D7` Panel B1 UI).
#[allow(dead_code)]
pub(crate) fn last_verify_report() -> Option<ArkeVerifyReport> {
    LAST_VERIFY_REPORT.lock().ok().and_then(|g| g.clone())
}

/// Configures an explicit offline companion folder (used by `--arke-bundle <dir>` and `M-D7` `Browse Companion Folder`).
#[allow(dead_code)]
pub(crate) fn set_companion_bundle_dir(dir: Option<PathBuf>) {
    if let Ok(mut g) = COMPANION_BUNDLE_DIR.lock() {
        *g = dir;
    }
}

/// Reads the currently configured offline companion folder, if any.
pub(crate) fn companion_bundle_dir() -> Option<PathBuf> {
    COMPANION_BUNDLE_DIR.lock().ok().and_then(|g| g.clone())
}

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

fn norm_win_path(p: &Path) -> String {
    let raw = p.to_string_lossy();
    let s = raw.trim().trim_matches('"');
    let stripped = s.strip_prefix(r"\\?\").or_else(|| s.strip_prefix("//?/")).unwrap_or(s);
    stripped.replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase()
}

fn is_strictly_under(path_norm: &str, root_norm: &str) -> bool {
    if root_norm.is_empty() || path_norm.len() <= root_norm.len() {
        return false;
    }
    path_norm.starts_with(root_norm) && path_norm.as_bytes().get(root_norm.len()) == Some(&b'\\')
}

/// `SEC-03`: verifies that the staging directory sits strictly under `%ProgramFiles%\WinRust\staging-*`
/// and rejects UNC shares, path traversal (`..`), and user-writable locations.
pub(crate) fn is_trusted_arke_staging(staging: &Path, program_files: &Path) -> bool {
    let raw = staging.to_string_lossy();
    if raw.trim().is_empty() || raw.starts_with(r"\\") || raw.starts_with("//") || raw.contains("..") {
        return false;
    }
    let cand = norm_win_path(staging);
    if cand.contains(r"\users\")
        || cand.contains(r"\downloads")
        || cand.contains(r"\appdata\")
        || cand.contains(r"\temp")
        || cand.contains(r"\tmp")
    {
        return false;
    }
    let pf_root = norm_win_path(&program_files.join("WinRust"));
    if !is_strictly_under(&cand, &pf_root) {
        return false;
    }
    let leaf = cand.rsplit('\\').next().unwrap_or("");
    leaf.starts_with("staging-") && leaf.len() > "staging-".len()
}

/// Pure refcount state transition for `HKLM\SOFTWARE\plugin-launcher\arke` (`App` / `Shell`).
/// Returns `(new_app, new_shell, should_remove_binary)`.
pub(crate) fn decide_refcount_after_uninstall(app: bool, shell: bool, removing: ArkeOwner) -> (bool, bool, bool) {
    let (new_app, new_shell) = match removing {
        ArkeOwner::App => (false, shell),
        ArkeOwner::Shell => (app, false),
    };
    (new_app, new_shell, !new_app && !new_shell)
}

/// Strict URL allowlist for official `Koimsurai/Arke v0.13.2` release assets (`LIC-04`, `ADR-007`).
/// Explicitly rejects known malware impersonator domains (`arke-explorer.com`, `github.com/arke-file-explorer`),
/// non-HTTPS URLs, query strings, fragments, and path traversal.
pub(crate) fn validate_official_url(url: &str) -> Result<(), ArkeErrorKind> {
    validate_pinned_url_with_base(url, ARKE_OFFICIAL_BASE_URL)
}

/// Strict URL allowlist for official `Koimsurai/Arke` latest release assets (`releases/latest/download/`).
pub(crate) fn validate_official_latest_url(url: &str) -> Result<(), ArkeErrorKind> {
    validate_pinned_url_with_base(url, ARKE_LATEST_BASE_URL)
}

fn validate_license_raw_url(url: &str) -> Result<(), ArkeErrorKind> {
    validate_pinned_url_with_base(url, ARKE_RAW_BASE_URL)
}

fn validate_pinned_url_with_base(url: &str, allowed_base: &str) -> Result<(), ArkeErrorKind> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed != url || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(ArkeErrorKind::InvalidUrl);
    }
    let lower = trimmed.to_ascii_lowercase();
    if BLOCKED_IMPERSONATORS.iter().any(|bad| lower.contains(bad)) {
        return Err(ArkeErrorKind::BlockedImpersonatorUrl);
    }
    let Some(asset) = trimmed.strip_prefix(allowed_base) else {
        return Err(ArkeErrorKind::InvalidUrl);
    };
    if asset.is_empty()
        || asset.contains("..")
        || asset.contains('/')
        || asset.contains('\\')
        || asset.contains('?')
        || asset.contains('#')
        || !asset.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(ArkeErrorKind::InvalidUrl);
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn parse_trusted_comment_claims(comment: &str, expected_file: &str, expected_version: &str) -> (bool, bool) {
    let mut files = Vec::new();
    let mut versions = Vec::new();
    for tok in comment.split_whitespace() {
        if let Some(f) = tok.strip_prefix("file:") {
            files.push(f);
        } else if let Some(v) = tok.strip_prefix("version:") {
            versions.push(v);
        }
    }
    let file_ok = files.len() == 1 && files[0] == expected_file;
    let version_ok = versions.len() == 1
        && versions[0] == expected_version
        && !versions[0].contains('-')
        && !versions[0].contains('+');
    (file_ok, version_ok)
}

/// Verifies all 4 pinned cryptographic layers against `Koimsurai/Arke v0.13.2` (`ADR-007`):
/// 1. Exact `SHA-256` digest match (`ARKE_SHA256`)
/// 2. `.minisig` Ed25519 / BLAKE2b-512 signature (`alg="ED"`, `allow_legacy=false`) against `ARKE_MINISIGN_PUBKEY`
/// 3. Cryptographically protected trusted comment token `file:arke-0.13.2.exe`
/// 4. Cryptographically protected trusted comment token `version:0.13.2` (rejects downgrades and `-rc` prereleases)
pub(crate) fn verify_arke_four_layers(exe_bytes: &[u8], minisig_text: &str) -> ArkeVerifyReport {
    verify_arke_four_layers_expected(
        exe_bytes,
        minisig_text,
        ARKE_SHA256,
        ARKE_MINISIGN_PUBKEY,
        ARKE_EXE_NAME,
        ARKE_VERSION,
    )
}

/// Parameterized 4-layer verifier used both by `verify_arke_four_layers` and unit tests with synthetic keypairs.
pub(crate) fn verify_arke_four_layers_expected(
    exe_bytes: &[u8],
    minisig_text: &str,
    expected_sha256: &str,
    expected_pubkey: &str,
    expected_file: &str,
    expected_version: &str,
) -> ArkeVerifyReport {
    let actual_sha256 = sha256_hex(exe_bytes);
    let sha256_ok = actual_sha256.eq_ignore_ascii_case(expected_sha256);

    let pk = match PublicKey::from_base64(expected_pubkey) {
        Ok(pk) => pk,
        Err(e) => {
            return ArkeVerifyReport {
                sha256_ok,
                minisig_ok: false,
                file_ok: false,
                version_ok: false,
                detail: format!("invalid pinned minisign public key: {e}"),
            };
        }
    };

    let sig = match Signature::decode(minisig_text) {
        Ok(sig) => sig,
        Err(e) => {
            return ArkeVerifyReport {
                sha256_ok,
                minisig_ok: false,
                file_ok: false,
                version_ok: false,
                detail: format!("invalid .minisig format: {e}"),
            };
        }
    };

    // `allow_legacy = false` strictly requires prehashed BLAKE2b-512 (`alg = "ED"`), matching Arke `update_sig.rs:56`.
    let minisig_res = pk.verify(exe_bytes, &sig, false);
    let minisig_ok = minisig_res.is_ok();

    let (file_ok, version_ok) = if minisig_ok {
        parse_trusted_comment_claims(sig.trusted_comment(), expected_file, expected_version)
    } else {
        (false, false)
    };

    let detail = if sha256_ok && minisig_ok && file_ok && version_ok {
        format!("4-layer check passed (SHA-256 + .minisig ED + file:{expected_file} + version:{expected_version})")
    } else {
        let mut reasons = Vec::new();
        if !sha256_ok {
            reasons.push(format!("SHA-256 mismatch (got {actual_sha256}, expected {expected_sha256})"));
        }
        if let Err(e) = minisig_res {
            reasons.push(format!(".minisig Ed25519/BLAKE2b-512 verification failed (allow_legacy=false): {e}"));
        } else {
            if !file_ok {
                reasons.push(format!(
                    "trusted comment file: mismatch (expected file:{expected_file}, got {:?})",
                    sig.trusted_comment()
                ));
            }
            if !version_ok {
                reasons.push(format!(
                    "trusted comment version: mismatch or prerelease rejected (expected version:{expected_version}, got {:?})",
                    sig.trusted_comment()
                ));
            }
        }
        reasons.join("; ")
    };

    ArkeVerifyReport {
        sha256_ok,
        minisig_ok,
        file_ok,
        version_ok,
        detail,
    }
}

fn parse_semver_triple(v: &str) -> Option<(u64, u64, u64)> {
    let v = v.trim().strip_prefix('v').unwrap_or(v.trim());
    if v.contains('-') || v.contains('+') {
        return None;
    }
    let mut it = v.split('.');
    let major = it.next()?.parse::<u64>().ok()?;
    let minor = it.next()?.parse::<u64>().ok()?;
    let patch = it.next()?.parse::<u64>().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn parse_sha256_file_hex(sha256_text: &str) -> Option<String> {
    let tok = sha256_text.split_whitespace().next()?;
    if tok.len() == 64 && tok.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(tok.to_ascii_lowercase())
    } else {
        None
    }
}

fn parse_trusted_comment_latest_claims(comment: &str, expected_file: &str, min_version: &str) -> (bool, Option<String>) {
    let mut files = Vec::new();
    let mut versions = Vec::new();
    for tok in comment.split_whitespace() {
        if let Some(f) = tok.strip_prefix("file:") {
            files.push(f);
        } else if let Some(v) = tok.strip_prefix("version:") {
            versions.push(v);
        }
    }
    let file_ok = files.len() == 1 && files[0] == expected_file;
    let min_sem = parse_semver_triple(min_version);
    let valid_ver = if versions.len() == 1 {
        let ver_str = versions[0];
        match (parse_semver_triple(ver_str), min_sem) {
            (Some(got), Some(min)) if got >= min => Some(ver_str.to_string()),
            _ => None,
        }
    } else {
        None
    };
    (file_ok, valid_ver)
}

/// Verifies an official `Koimsurai/Arke` latest release binary against the pinned Minisign public key
/// (`ARKE_MINISIGN_PUBKEY`, Ed25519/BLAKE2b-512 `allow_legacy=false`), the release `.sha256` file,
/// `file:arke.exe`, and a stable semver `version:X.Y.Z >= min_version` (rejecting downgrades and prereleases).
pub(crate) fn verify_arke_latest_release(
    exe_bytes: &[u8],
    minisig_text: &str,
    sha256_text: &str,
    expected_pubkey: &str,
    expected_file: &str,
    min_version: &str,
) -> (ArkeVerifyReport, Option<String>) {
    let actual_sha256 = sha256_hex(exe_bytes);
    let expected_sha = parse_sha256_file_hex(sha256_text);
    let sha256_ok = expected_sha
        .as_deref()
        .is_some_and(|exp| actual_sha256.eq_ignore_ascii_case(exp));

    let pk = match PublicKey::from_base64(expected_pubkey) {
        Ok(pk) => pk,
        Err(e) => {
            return (
                ArkeVerifyReport {
                    sha256_ok,
                    minisig_ok: false,
                    file_ok: false,
                    version_ok: false,
                    detail: format!("invalid pinned minisign public key: {e}"),
                },
                None,
            );
        }
    };

    let sig = match Signature::decode(minisig_text) {
        Ok(sig) => sig,
        Err(e) => {
            return (
                ArkeVerifyReport {
                    sha256_ok,
                    minisig_ok: false,
                    file_ok: false,
                    version_ok: false,
                    detail: format!("invalid .minisig format: {e}"),
                },
                None,
            );
        }
    };

    let minisig_res = pk.verify(exe_bytes, &sig, false);
    let minisig_ok = minisig_res.is_ok();
    let (file_ok, verified_version) = if minisig_ok {
        parse_trusted_comment_latest_claims(sig.trusted_comment(), expected_file, min_version)
    } else {
        (false, None)
    };
    let version_ok = verified_version.is_some();

    let detail = if sha256_ok && minisig_ok && file_ok && version_ok {
        format!(
            "4-layer check passed (SHA-256 + .minisig ED + file:{expected_file} + version:{})",
            verified_version.as_deref().unwrap_or("?")
        )
    } else {
        let mut reasons = Vec::new();
        if !sha256_ok {
            reasons.push(format!("SHA-256 mismatch (got {actual_sha256}, expected {expected_sha:?})"));
        }
        if let Err(e) = minisig_res {
            reasons.push(format!(".minisig Ed25519/BLAKE2b-512 verification failed: {e}"));
        } else {
            if !file_ok {
                reasons.push(format!("trusted comment file: mismatch (expected file:{expected_file})"));
            }
            if !version_ok {
                reasons.push(format!(
                    "trusted comment version: invalid, prerelease, or older than {min_version} (got {:?})",
                    sig.trusted_comment()
                ));
            }
        }
        reasons.join("; ")
    };

    (
        ArkeVerifyReport {
            sha256_ok,
            minisig_ok,
            file_ok,
            version_ok,
            detail,
        },
        verified_version,
    )
}

/// Validates `arke.exe --version` stdout (`arke 0.13.2 (<commit>)`).
pub(crate) fn validate_arke_version_output(stdout: &str) -> bool {
    validate_arke_version_output_for(stdout, ARKE_VERSION)
}

/// Validates `arke.exe --version` stdout against a specific expected version (e.g. `0.15.0`).
pub(crate) fn validate_arke_version_output_for(stdout: &str, expected_version: &str) -> bool {
    let lower = stdout.to_ascii_lowercase();
    lower.contains("arke") && lower.contains(&expected_version.to_ascii_lowercase())
}

/// Generates the `AGPL-3.0-only` §6 `SOURCE_OFFER.txt` placed alongside `arke.exe` (`LIC-07`, `LIC-08`, `D1`, `D2`, `D4`).
pub(crate) fn source_offer_text() -> String {
    format!(
        "Koimsurai/Arke v{ARKE_VERSION} — Corresponding Source & Compliance Notice (AGPL-3.0-only)\r\n\
         =====================================================================================\r\n\
         \r\n\
         Component:     Koimsurai/Arke v{ARKE_VERSION} (unmodified official release binary)\r\n\
         Commit:        {ARKE_COMMIT}\r\n\
         License:       GNU Affero General Public License v3.0 only (AGPL-3.0-only)\r\n\
         Boundary:      Mere aggregate alongside WinRust (MIT OR Apache-2.0) per AGPL-3.0 §5.\r\n\
                        WinRust communicates with arke.exe solely via OS process execution,\r\n\
                        CLI arguments, and Arke's public local API (--api / WM_COPYDATA 0x454B5241).\r\n\
         \r\n\
         Official Upstream Release & Corresponding Source (AGPL-3.0 §6):\r\n\
         - Release page:  {ARKE_RELEASE_PAGE_URL}\r\n\
         - Source tree:   https://github.com/Koimsurai/Arke/tree/{ARKE_COMMIT}\r\n\
         - Source archive: https://github.com/Koimsurai/Arke/archive/{ARKE_COMMIT}.tar.gz\r\n\
         - Pinned SHA-256 (arke-{ARKE_VERSION}.exe): {ARKE_SHA256}\r\n\
         - Pinned Minisign PubKey (ED / BLAKE2b-512): {ARKE_MINISIGN_PUBKEY}\r\n\
         \r\n\
         Written Offer (AGPL-3.0 §6(b), valid for at least 3 years from distribution):\r\n\
         If you received arke-{ARKE_VERSION}.exe in an offline WinRust companion bundle, the complete\r\n\
         Corresponding Source for commit {ARKE_COMMIT} is distributed alongside the release\r\n\
         and may also be requested in full at no charge beyond physical distribution cost.\r\n\
         \r\n\
         Transparency Notes (Gate 1 Audit Discrepancies D1, D2, D4):\r\n\
         - D1 (MPL-2.0 patched crate): Upstream THIRD_PARTY_NOTICES.md states nucleo-matcher\r\n\
           is unmodified, whereas commit {ARKE_COMMIT} applies a local patch in\r\n\
           third_party/nucleo-matcher/src/exact.rs (nucleo-matcher 0.3.1, MPL-2.0, #1648).\r\n\
           The patched file is included in the Corresponding Source archive (MPL-2.0 §3.2).\r\n\
         - D2 (Unsigned Authenticode): Official Koimsurai/Arke v{ARKE_VERSION} binaries are not\r\n\
           Authenticode-signed; Windows SmartScreen may prompt on first run. WinRust enforces\r\n\
           cryptographic integrity via pinned SHA-256 + Minisign Ed25519/BLAKE2b-512.\r\n\
         - D4 (AGPL-3.0 §6): Corresponding Source obligations apply to conveying unmodified\r\n\
           binaries as well as modified versions.\r\n\
         \r\n\
         Security Warning (#1034): NEVER download Arke from arke-explorer.com or\r\n\
         github.com/arke-file-explorer. Only use github.com/Koimsurai/Arke/releases.\r\n"
    )
}

/// Non-admin `D3` guard: creates `%APPDATA%\Arke\settings.json` with `{"update_auto": false}`
/// ONLY when `is_non_admin` is true AND the settings file does not already exist (never overwrites user preferences).
/// Returns `Ok(true)` if the file was created, `Ok(false)` if skipped.
pub(crate) fn ensure_non_admin_update_auto_false(settings_path: &Path, is_non_admin: bool) -> Result<bool, String> {
    if !is_non_admin {
        return Ok(false);
    }
    if settings_path.exists() || is_reparse_point(settings_path) {
        return Ok(false);
    }
    if let Some(parent) = settings_path.parent() {
        if parent.exists() && is_reparse_point(parent) {
            return Err(format!("SEC-09: refused reparse point {}", parent.display()));
        }
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::write(settings_path, "{\n  \"update_auto\": false\n}\n")
        .map_err(|e| format!("{}: {e}", settings_path.display()))?;
    Ok(true)
}

fn companion_search_dirs() -> Vec<(PathBuf, bool)> {
    let mut dirs = Vec::new();
    if let Some(explicit) = companion_bundle_dir() {
        dirs.push((explicit, true));
    }
    if let Ok(exe) = env::current_exe()
        && let Some(parent) = exe.parent()
    {
        dirs.push((parent.to_path_buf(), false));
        dirs.push((parent.join("arke"), false));
    }
    dirs
}

/// Non-blocking file-existence probe for `M-D5` (`PAGE = 1`).
/// Performs zero network I/O and zero 56 MB hashing on the UI thread.
pub(crate) fn probe_companion_status() -> ArkeCompanionStatus {
    let mut saw_partial_or_explicit = false;
    for (dir, is_explicit) in companion_search_dirs() {
        if is_explicit {
            saw_partial_or_explicit = true;
        }
        if !dir.is_dir() || is_reparse_point(&dir) {
            continue;
        }
        let exe = dir.join(ARKE_EXE_NAME);
        let sig = dir.join(ARKE_MINISIG_NAME);
        let has_exe = exe.is_file() && !is_reparse_point(&exe);
        let has_sig = sig.is_file() && !is_reparse_point(&sig);
        if has_exe && has_sig {
            return ArkeCompanionStatus::VerifiedReady(dir);
        }
        if has_exe || has_sig {
            saw_partial_or_explicit = true;
        }
    }
    if saw_partial_or_explicit {
        ArkeCompanionStatus::MissingPayload
    } else {
        ArkeCompanionStatus::OnlineOnly
    }
}

fn cmd_no_window(prog: &str) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cmd = Command::new(prog);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

fn curl_download(url: &str, dst: &Path) -> Result<(), String> {
    let curl = PathBuf::from(env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
        .join(r"System32\curl.exe");
    let out = cmd_no_window(&curl.to_string_lossy())
        .args([
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--tlsv1.2",
            "-fsSL",
            "--retry",
            "2",
            "--max-time",
            "600",
            "-o",
            &dst.to_string_lossy(),
            url,
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("curl.exe: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "curl.exe failed ({url}): {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn copy_with_retry(src: &Path, dst: &Path) -> Result<(), String> {
    let mut r = fs::copy(src, dst).map(|_| ());
    for _ in 0..30 {
        if !matches!(&r, Err(e) if e.raw_os_error() == Some(32) || e.raw_os_error() == Some(5)) {
            break;
        }
        thread::sleep(Duration::from_millis(200));
        r = fs::copy(src, dst).map(|_| ());
    }
    r.map_err(|e| format!("{}: {e}", dst.display()))
}

fn remove_dir_with_retry(dir: &Path) -> Result<(), String> {
    let mut r = fs::remove_dir_all(dir);
    for _ in 0..30 {
        match &r {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound && matches!(e.raw_os_error(), Some(5 | 32 | 145)) => {}
            _ => break,
        }
        thread::sleep(Duration::from_millis(200));
        r = fs::remove_dir_all(dir);
    }
    match r {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", dir.display())),
        _ => Ok(()),
    }
}

/// Acquires official Arke (`arke.exe` latest release when online, or verified offline companion)
/// into an admin-only staging folder (`%ProgramFiles%\WinRust\staging-<pid>\`), runs 4-layer
/// cryptographic verification **on the staged copy** (anti-TOCTOU, `SEC-03`), invokes `f`,
/// and always removes staging (fail-closed on any verification or I/O error).
pub(crate) fn with_verified_arke<T>(
    f: impl FnOnce(&Path, &ArkeVerifyReport, &str) -> Result<T, String>,
) -> Result<T, String> {
    let pf = program_files_root();
    let parent = pf.join("WinRust");
    let staging = parent.join(format!("staging-{}", std::process::id()));

    if !is_trusted_arke_staging(&staging, &pf) {
        return Err(format!(
            "SEC-03: rejected untrusted Arke staging directory {}",
            staging.display()
        ));
    }
    if parent.exists() && is_reparse_point(&parent) {
        return Err(format!("SEC-03: rejected reparse point {}", parent.display()));
    }
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    if is_reparse_point(&staging) {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("SEC-03: rejected reparse point {}", staging.display()));
    }

    let result = (|| -> Result<T, String> {
        let staged_exe = staging.join(ARKE_EXE_NAME);
        let staged_sig = staging.join(ARKE_MINISIG_NAME);
        let staged_sha = staging.join(ARKE_LATEST_SHA256_NAME);

        let (report, verified_version) = match probe_companion_status() {
            ArkeCompanionStatus::VerifiedReady(src_dir) => {
                let src_exe = src_dir.join(ARKE_EXE_NAME);
                let src_sig = src_dir.join(ARKE_MINISIG_NAME);
                if is_reparse_point(&src_exe) || is_reparse_point(&src_sig) {
                    return Err("SEC-03: refused reparse-point companion Arke asset".into());
                }
                // Copy companion assets into admin-only staging BEFORE hashing/verifying (anti-TOCTOU).
                fs::copy(&src_exe, &staged_exe).map_err(|e| format!("staging {}: {e}", src_exe.display()))?;
                fs::copy(&src_sig, &staged_sig).map_err(|e| format!("staging {}: {e}", src_sig.display()))?;
                for lic in ARKE_LICENSE_FILES {
                    let src_lic = src_dir.join(lic);
                    if src_lic.is_file() && !is_reparse_point(&src_lic) {
                        let _ = fs::copy(&src_lic, staging.join(lic));
                    }
                }
                let exe_bytes = fs::read(&staged_exe).map_err(|e| format!("read staged exe: {e}"))?;
                let sig_text = fs::read_to_string(&staged_sig).map_err(|e| format!("read staged .minisig: {e}"))?;
                (verify_arke_four_layers(&exe_bytes, &sig_text), ARKE_VERSION.to_string())
            }
            ArkeCompanionStatus::MissingPayload if companion_bundle_dir().is_some() => {
                return Err(format!(
                    "Arke companion folder is missing {ARKE_EXE_NAME} or {ARKE_MINISIG_NAME}"
                ));
            }
            ArkeCompanionStatus::MissingPayload | ArkeCompanionStatus::OnlineOnly => {
                // Online path: fetch latest official Koimsurai/Arke release (verified via pinned Minisign PubKey + SHA-256).
                let exe_url = format!("{ARKE_LATEST_BASE_URL}{ARKE_LATEST_EXE_NAME}");
                let sig_url = format!("{ARKE_LATEST_BASE_URL}{ARKE_LATEST_MINISIG_NAME}");
                let sha_url = format!("{ARKE_LATEST_BASE_URL}{ARKE_LATEST_SHA256_NAME}");
                validate_official_latest_url(&exe_url).map_err(|k| format!("blocked URL ({k:?}): {exe_url}"))?;
                validate_official_latest_url(&sig_url).map_err(|k| format!("blocked URL ({k:?}): {sig_url}"))?;
                validate_official_latest_url(&sha_url).map_err(|k| format!("blocked URL ({k:?}): {sha_url}"))?;
                curl_download(&exe_url, &staged_exe)?;
                curl_download(&sig_url, &staged_sig)?;
                curl_download(&sha_url, &staged_sha)?;

                let exe_bytes = fs::read(&staged_exe).map_err(|e| format!("read staged exe: {e}"))?;
                let sig_text = fs::read_to_string(&staged_sig).map_err(|e| format!("read staged .minisig: {e}"))?;
                let sha_text = fs::read_to_string(&staged_sha).map_err(|e| format!("read staged .sha256: {e}"))?;
                let (rep, ver) = verify_arke_latest_release(
                    &exe_bytes,
                    &sig_text,
                    &sha_text,
                    ARKE_MINISIGN_PUBKEY,
                    ARKE_LATEST_EXE_NAME,
                    ARKE_VERSION,
                );
                (rep, ver.unwrap_or_else(|| ARKE_VERSION.to_string()))
            }
        };

        if let Ok(mut slot) = LAST_VERIFY_REPORT.lock() {
            *slot = Some(report.clone());
        }
        if !report.all_passed() {
            let err = format!(
                "Arke verification failed (SHA-256 / .minisig mismatch): {}",
                report.detail
            );
            winrust_common::error_log::log_error("arke-verify", &err);
            return Err(err);
        }
        winrust_common::error_log::log_info(
            "arke-verify",
            &format!("4-layer cryptographic verification passed (arke v{verified_version})"),
        );
        f(&staging, &report, &verified_version)
    })();

    let _ = fs::remove_dir_all(&staging);
    result
}

/// Returns true when `arke.exe` is installed AND `owner` (`App` or `Shell`) is marked `1` in `ARKE_STATE_KEY`.
pub(crate) fn arke_installed_for(owner: ArkeOwner) -> bool {
    if !arke_exe().is_file() {
        return false;
    }
    #[cfg(windows)]
    {
        winrust_common::reg::get_dword(ARKE_STATE_KEY, owner.reg_value()) == Some(1)
    }
    #[cfg(not(windows))]
    {
        let _ = owner;
        false
    }
}

fn read_refcount_flags() -> (bool, bool) {
    #[cfg(windows)]
    {
        let app = winrust_common::reg::get_dword(ARKE_STATE_KEY, ArkeOwner::App.reg_value()) == Some(1);
        let shell = winrust_common::reg::get_dword(ARKE_STATE_KEY, ArkeOwner::Shell.reg_value()) == Some(1);
        (app, shell)
    }
    #[cfg(not(windows))]
    {
        (false, false)
    }
}

fn set_owner_flag(owner: ArkeOwner, enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        let ok = if enabled {
            winrust_common::reg::set_dword(ARKE_STATE_KEY, owner.reg_value(), 1)
        } else {
            winrust_common::reg::delete_value(ARKE_STATE_KEY, owner.reg_value())
        };
        if ok {
            Ok(())
        } else {
            Err(format!("{ARKE_STATE_KEY}\\{}: registry update failed", owner.reg_value()))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (owner, enabled);
        Ok(())
    }
}

/// Resolves the signed-in user's profile directory when `WINRUST_SID` is set (cross-SID UAC elevation),
/// falling back to `USERPROFILE`.
fn target_user_profile() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Ok(sid) = env::var(winrust_common::reg::SID_ENV)
            && winrust_common::reg::valid_sid(&sid)
        {
            let key = format!(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\{sid}");
            if let Some(p) = winrust_common::reg::get_text(&key, "ProfileImagePath")
                && !p.trim().is_empty()
            {
                return Some(PathBuf::from(p));
            }
        }
    }
    env::var_os("USERPROFILE").map(PathBuf::from)
}

/// Path to Arke's official GPUI/DirectX diagnostic log (`%LOCALAPPDATA%\Arke\arke.log`, `M-D7` A1).
#[allow(dead_code)]
pub(crate) fn arke_log_path() -> PathBuf {
    #[cfg(windows)]
    {
        if env::var(winrust_common::reg::SID_ENV).ok().is_some_and(|s| winrust_common::reg::valid_sid(&s))
            && let Some(profile) = target_user_profile()
        {
            return profile.join(r"AppData\Local\Arke\arke.log");
        }
    }
    PathBuf::from(env::var("LOCALAPPDATA").unwrap_or_else(|_| r"C:\Users\Default\AppData\Local".into()))
        .join(r"Arke\arke.log")
}

fn target_user_arke_settings() -> Option<(PathBuf, bool)> {
    #[cfg(windows)]
    {
        let cross_sid = env::var(winrust_common::reg::SID_ENV)
            .ok()
            .is_some_and(|s| winrust_common::reg::valid_sid(&s));
        if cross_sid {
            let profile = target_user_profile()?;
            return Some((profile.join(r"AppData\Roaming\Arke\settings.json"), true));
        }
        let appdata = env::var_os("APPDATA").map(PathBuf::from)?;
        let non_admin = unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() == 0 };
        Some((appdata.join(r"Arke\settings.json"), non_admin))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn copy_license_bundle(staging: &Path, dst_dir: &Path) -> Result<(), String> {
    // 1. Always write SOURCE_OFFER.txt (AGPL-3.0-only §6 + D1/D2/D4 transparency notes).
    let offer_src = staging.join("SOURCE_OFFER.txt");
    let offer_dst = dst_dir.join("SOURCE_OFFER.txt");
    if offer_src.is_file() && !is_reparse_point(&offer_src) {
        copy_with_retry(&offer_src, &offer_dst)?;
    } else {
        fs::write(&offer_dst, source_offer_text())
            .map_err(|e| format!("{}: {e}", offer_dst.display()))?;
    }

    // 2. Copy verbatim upstream license files from companion staging; if missing (online fetch),
    //    fetch verbatim from pinned official commit / v0.13.2 release (strict allowlist).
    let online_sources: [(&str, String, bool); 4] = [
        ("LICENSE", format!("{ARKE_RAW_BASE_URL}LICENSE"), true),
        ("NOTICE", format!("{ARKE_RAW_BASE_URL}NOTICE"), true),
        ("THIRD_PARTY_NOTICES.md", format!("{ARKE_RAW_BASE_URL}THIRD_PARTY_NOTICES.md"), true),
        ("THIRD_PARTY_LICENSES.md", format!("{ARKE_OFFICIAL_BASE_URL}THIRD_PARTY_LICENSES.md"), false),
    ];
    for (name, url, is_raw) in online_sources {
        let src = staging.join(name);
        let dst = dst_dir.join(name);
        if src.is_file() && !is_reparse_point(&src) {
            copy_with_retry(&src, &dst)?;
            continue;
        }
        let valid = if is_raw {
            validate_license_raw_url(&url)
        } else {
            validate_official_url(&url)
        };
        if valid.is_ok() {
            let tmp = staging.join(format!("{name}.dl"));
            if curl_download(&url, &tmp).is_ok() {
                let _ = copy_with_retry(&tmp, &dst);
            }
        }
    }
    Ok(())
}

/// Gracefully requests any resident `arke.exe` at our install path to exit (`arke.exe --quit`),
/// waiting up to `timeout_secs` seconds (`ADR-005`). Returns true if no instance remains running.
pub(crate) fn arke_quit_graceful(timeout_secs: u64) -> bool {
    let exe = arke_exe();
    if !exe.is_file() {
        return true;
    }
    let _ = cmd_no_window(&exe.to_string_lossy())
        .arg("--quit")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    #[cfg(windows)]
    {
        let deadline = Instant::now() + Duration::from_secs(timeout_secs);
        let target_norm = norm_win_path(&exe);
        while Instant::now() < deadline {
            let still_running = winrust_common::proc::pids("arke.exe").into_iter().any(|pid| {
                winrust_common::proc::cmdline(pid)
                    .is_some_and(|c| c.to_ascii_lowercase().replace('/', "\\").contains(&target_norm))
            });
            if !still_running {
                return true;
            }
            thread::sleep(Duration::from_millis(200));
        }
        false
    }
    #[cfg(not(windows))]
    {
        let _ = timeout_secs;
        true
    }
}

/// Invokes `arke.exe --restore-explorer` before WinRust restores `folders-{0..2}.reg` (`ADR-005`).
pub(crate) fn arke_restore_explorer() -> Result<(), String> {
    let exe = arke_exe();
    if !exe.is_file() {
        return Ok(());
    }
    let out = cmd_no_window(&exe.to_string_lossy())
        .arg("--restore-explorer")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("arke.exe --restore-explorer: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "arke.exe --restore-explorer failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Grants Modify permission on `%ProgramFiles%\WinRust-Arke` to the signed-in user (or `BUILTIN\Users`
/// via language-independent SID `S-1-5-32-545`) so Arke's own built-in updater can replace `arke.exe`
/// in-place without Access Denied.
fn grant_arke_self_update_permissions(dir: &Path) {
    #[cfg(windows)]
    {
        let sid_grant = env::var(winrust_common::reg::SID_ENV)
            .ok()
            .filter(|s| winrust_common::reg::valid_sid(s))
            .map(|s| format!("*{s}:(OI)(CI)M"))
            .unwrap_or_else(|| "*S-1-5-32-545:(OI)(CI)M".to_string());
        let icacls = PathBuf::from(env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
            .join(r"System32\icacls.exe");
        let _ = cmd_no_window(&icacls.to_string_lossy())
            .args([&dir.to_string_lossy(), "/grant", &sid_grant, "/T", "/Q"])
            .stdin(Stdio::null())
            .output();
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
    }
}

/// Verifies and installs the latest official `Koimsurai/Arke` release into `%ProgramFiles%\WinRust-Arke\arke.exe`,
/// runs `arke.exe --version` smoke check, copies the license files, grants self-update permissions,
/// and sets `owner` refcount in `HKLM\SOFTWARE\plugin-launcher\arke`.
pub(crate) fn install_shared_arke(owner: ArkeOwner) -> Result<ArkeVerifyReport, String> {
    with_verified_arke(|staging, report, verified_version| {
        let dir = arke_dir();
        if dir.exists() && is_reparse_point(&dir) {
            let err = format!("SEC-03: rejected reparse point {}", dir.display());
            winrust_common::error_log::log_error("arke-install", &err);
            return Err(err);
        }
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let dst = arke_exe();
        if dst.is_file() {
            let _ = arke_quit_graceful(10);
            #[cfg(windows)]
            winrust_common::proc::kill_exe(&dst);
        }
        copy_with_retry(&staging.join(ARKE_EXE_NAME), &dst)?;

        // Post-install smoke check: `arke.exe --version` must exit 0 and report the verified version.
        let out = cmd_no_window(&dst.to_string_lossy())
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("arke.exe --version smoke check failed to launch: {e}"))?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        if !out.status.success() || !validate_arke_version_output_for(&stdout, verified_version) {
            let err = format!(
                "arke.exe --version smoke check failed (exit {:?}, output: {:?})",
                out.status.code(),
                stdout.trim()
            );
            winrust_common::error_log::log_error("arke-install", &err);
            return Err(err);
        }

        copy_license_bundle(staging, &dir)?;
        grant_arke_self_update_permissions(&dir);
        set_owner_flag(owner, true)?;

        Ok(report.clone())
    })
}

/// Updates an existing Arke installation in `%ProgramFiles%\WinRust-Arke\arke.exe` to the latest
/// cryptographically verified official `Koimsurai/Arke` release without touching Explorer/shell hooks.
#[allow(dead_code)]
pub(crate) fn update_arke_latest() -> Result<String, String> {
    if !arke_exe().is_file() {
        return Err("Arke is not installed yet (install rust-explorer or rust-explorer-app first)".into());
    }
    with_verified_arke(|staging, _report, verified_version| {
        let dir = arke_dir();
        if dir.exists() && is_reparse_point(&dir) {
            return Err(format!("SEC-03: rejected reparse point {}", dir.display()));
        }
        let dst = arke_exe();
        let _ = arke_quit_graceful(10);
        #[cfg(windows)]
        winrust_common::proc::kill_exe(&dst);
        copy_with_retry(&staging.join(ARKE_EXE_NAME), &dst)?;

        let out = cmd_no_window(&dst.to_string_lossy())
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("arke.exe --version smoke check failed: {e}"))?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        if !out.status.success() || !validate_arke_version_output_for(&stdout, verified_version) {
            return Err(format!(
                "arke.exe --version smoke check failed (exit {:?}, output: {:?})",
                out.status.code(),
                stdout.trim()
            ));
        }

        copy_license_bundle(staging, &dir)?;
        grant_arke_self_update_permissions(&dir);
        Ok(format!("Arke updated to v{verified_version}"))
    })
}

/// Decrements `owner`'s refcount in `HKLM\SOFTWARE\plugin-launcher\arke`.
/// Removes `%ProgramFiles%\WinRust-Arke\` and the `"Arke"` Start Menu shortcut ONLY when both `App == 0 && Shell == 0`.
pub(crate) fn uninstall_shared_arke(owner: ArkeOwner) -> Result<(), String> {
    let (app, shell) = read_refcount_flags();
    let (_, _, remove_binary) = decide_refcount_after_uninstall(app, shell, owner);
    set_owner_flag(owner, false)?;

    if !remove_binary {
        return Ok(());
    }

    let _ = arke_quit_graceful(10);
    #[cfg(windows)]
    {
        let exe = arke_exe();
        if exe.is_file() {
            winrust_common::proc::kill_exe(&exe);
        }
        let lnk = PathBuf::from(env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into()))
            .join(r"Microsoft\Windows\Start Menu\Programs\Arke.lnk");
        let _ = fs::remove_file(lnk);
        let _ = cmd_no_window("reg").args(["delete", ARKE_STATE_KEY, "/f"]).output();
    }
    remove_dir_with_retry(&arke_dir())
}

/// Launches `arke.exe` with `ARKE_NO_MICA=1` (`M-D7` Panel A1 CTA `Retry without Mica`, `M3` / `M6`),
/// using the unelevated desktop session user token when invoked from an elevated installer.
#[allow(dead_code)]
pub(crate) fn launch_arke_no_mica(path: Option<&str>) -> Result<(), String> {
    let exe = arke_exe();
    if !exe.is_file() {
        return Err(format!("{} is not installed", exe.display()));
    }
    #[cfg(windows)]
    {
        let args: Vec<&str> = path.into_iter().collect();
        if winrust_common::launch::executable_with_env(&exe, &args, &[("ARKE_NO_MICA", "1")]) {
            Ok(())
        } else {
            Err(format!("could not launch {} with ARKE_NO_MICA=1", exe.display()))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("launch_arke_no_mica is only supported on Windows".into())
    }
}

/// Escapes a string for safe embedding inside a PowerShell single-quoted literal `'...'` (`SEC-04`).
fn escape_ps_single(s: &str) -> String {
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

fn encode_ps_utf16le_b64(script: &str) -> String {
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

/// Creates the `"Arke"` Start Menu shortcut pointing to `target` (`%ProgramFiles%\WinRust-Arke\arke.exe`)
/// and attaches `System.AppUserModel.ID = Koimsurai.Arke` (`ARKE_AUMID`) via `SEC-04` `-EncodedCommand`.
pub(crate) fn arke_shortcut_aumid(lnk: &Path, target: &Path) -> Result<(), String> {
    let lnk_esc = escape_ps_single(&lnk.to_string_lossy());
    let target_esc = escape_ps_single(&target.to_string_lossy());
    let aumid_esc = escape_ps_single(ARKE_AUMID);
    let script = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{lnk_esc}'); \
         $s.TargetPath='{target_esc}'; \
         $s.Description='Koimsurai/Arke v{ARKE_VERSION} (AGPL-3.0-only)'; \
         $s.Save(); \
         try {{ \
           $code='using System; using System.Runtime.InteropServices; \
             [StructLayout(LayoutKind.Sequential)] public struct PKey {{ public Guid fmtid; public uint pid; }} \
             [StructLayout(LayoutKind.Explicit)] public struct PVar {{ [FieldOffset(0)] public ushort vt; [FieldOffset(8)] public IntPtr p; }} \
             [ComImport, Guid(\"886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99\"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)] \
             public interface IPropStore {{ int GetCount(out uint c); int GetAt(uint i, out PKey k); int GetValue(ref PKey k, out PVar v); int SetValue(ref PKey k, ref PVar v); int Commit(); }} \
             public static class LnkAumid {{ \
               [DllImport(\"shell32.dll\", CharSet=CharSet.Unicode)] static extern int SHGetPropertyStoreFromParsingName(string p, IntPtr bc, uint f, ref Guid riid, out IPropStore ps); \
               public static void Set(string path, string id) {{ \
                 Guid g = new Guid(\"886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99\"); IPropStore ps; \
                 if (SHGetPropertyStoreFromParsingName(path, IntPtr.Zero, 2, ref g, out ps) == 0 && ps != null) {{ \
                   PKey k = new PKey {{ fmtid = new Guid(\"9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3\"), pid = 5 }}; \
                   PVar v = new PVar {{ vt = 31, p = Marshal.StringToCoTaskMemUni(id) }}; \
                   try {{ ps.SetValue(ref k, ref v); ps.Commit(); }} finally {{ Marshal.FreeCoTaskMem(v.p); Marshal.ReleaseComObject(ps); }} \
                 }} \
               }} \
             }}'; \
           if (-not ([System.Management.Automation.PSTypeName]'LnkAumid').Type) {{ Add-Type -TypeDefinition $code -ErrorAction Stop }}; \
           [LnkAumid]::Set('{lnk_esc}', '{aumid_esc}') \
         }} catch {{ [Console]::Error.WriteLine($_.Exception.Message) }}"
    );
    let encoded = encode_ps_utf16le_b64(&script);
    let out = cmd_no_window("powershell")
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("powershell shortcut: {e}"))?;
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if !stderr.is_empty() {
        winrust_common::error_log::log_warn("arke-shortcut", &format!("AUMID helper warning: {stderr}"));
    }
    if !out.status.success() {
        return Err(format!("powershell shortcut failed: {stderr}"));
    }
    // Flush shortcut bytes to disk so an immediate hard reset cannot leave a zero-filled .lnk file.
    if let Ok(f) = fs::OpenOptions::new().write(true).open(lnk) {
        let _ = f.sync_all();
    }
    let header = fs::read(lnk).map_err(|e| format!("reading {}: {e}", lnk.display()))?;
    if header.len() < 4 || header[..4] != [0x4C, 0x00, 0x00, 0x00] {
        return Err(format!("{}: invalid or corrupted .lnk header after save", lnk.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Deterministic test-only Ed25519 / BLAKE2b-512 minisign vectors (not a production key).
    const TEST_PK: &str = "RWQRIjNEVWZ3iCFS+NGbeR0kRTJC4V8uq2y3z/p7al7TAJeWDgaYgdsS";
    const TEST_DATA: &[u8] = b"WinRust-Arke-v0.13.2-deterministic-test-binary";
    const TEST_SHA256: &str = "3fb25277d39d5d7fda21df7dc87444c0a7ec555dadaac9e8aa5f6d7d2f346dca";
    const TEST_SIG_VALID: &str = "untrusted comment: test minisign signature\n\
        RUQRIjNEVWZ3iP4zj5yQlGEU0Bdpiz19y5S7C5eH5cHEC3EAp44Bt4yeGLLhFMw1fR89hSB8tImKXdEvKwjmNMqWej/RLlNR5wo=\n\
        trusted comment: file:arke-0.13.2.exe version:0.13.2\n\
        56go57e7YC38tX6BIaELDw4eqWIMscqWVLlLw/Rpki1g7m3vpx/b8iUclFTCw9aYSH5Vec+6nL2hahvBwSb4Cw==\n";
    const TEST_SIG_LEGACY: &str = "untrusted comment: test minisign signature\n\
        RWQRIjNEVWZ3iOEvKUUWJd47SfL8I8oEh0jGPRtFr4VM0wBcrtOMo7OCYYhUtgX86xlxP9BiAexRikhX5dgU10lqiXm/fgxmPQk=\n\
        trusted comment: file:arke-0.13.2.exe version:0.13.2\n\
        k8txCjqs2QXUDy4DZHUzfdYSNZQxSWDzEEqxjmksNkIdr3iAOMwDMUeBfpC6yNmuvJMW2+mUDQMKL92J9XeEAw==\n";
    const TEST_SIG_WRONG_FILE: &str = "untrusted comment: test minisign signature\n\
        RUQRIjNEVWZ3iP4zj5yQlGEU0Bdpiz19y5S7C5eH5cHEC3EAp44Bt4yeGLLhFMw1fR89hSB8tImKXdEvKwjmNMqWej/RLlNR5wo=\n\
        trusted comment: file:arke-0.13.2-setup.exe version:0.13.2\n\
        DOzaVk3mxfeXDIJWw6JI4p6a6bYSR5CnQmg7PX6N7P8BgwSaYW9aOEKTQ7shRbOjcwlB1olQJafoyowP6sNXCQ==\n";
    const TEST_SIG_DOWNGRADE: &str = "untrusted comment: test minisign signature\n\
        RUQRIjNEVWZ3iP4zj5yQlGEU0Bdpiz19y5S7C5eH5cHEC3EAp44Bt4yeGLLhFMw1fR89hSB8tImKXdEvKwjmNMqWej/RLlNR5wo=\n\
        trusted comment: file:arke-0.13.2.exe version:0.13.1\n\
        llXWF4/XHQfSbRayHcqtuWsfq1hAu1RZaXSj6CODEGlQDlwJdYg7kt4cPgMWhy9jnUsXRWVLqn0EgstBFLPWAA==\n";
    const TEST_SIG_RC: &str = "untrusted comment: test minisign signature\n\
        RUQRIjNEVWZ3iP4zj5yQlGEU0Bdpiz19y5S7C5eH5cHEC3EAp44Bt4yeGLLhFMw1fR89hSB8tImKXdEvKwjmNMqWej/RLlNR5wo=\n\
        trusted comment: file:arke-0.13.2.exe version:0.13.2-rc1\n\
        +K0ODALOWFlYrtGwdSZa7ALVpHVldGd9/Ap0OCGsL4+hiZsFXTpO4/QlV1Q7EML16mFWTnQb59lKLT3Up2LRCw==\n";

    #[test]
    fn pinned_official_pubkey_decodes_cleanly() {
        assert!(PublicKey::from_base64(ARKE_MINISIGN_PUBKEY).is_ok());
        assert_eq!(ARKE_SHA256.len(), 64);
        assert_eq!(ARKE_VERSION, "0.13.2");
        assert_eq!(ARKE_COMMIT, "4cad40ee2b63a7b6bec084c3e57eff5e8dc6f7a3");
    }

    #[test]
    fn four_layer_verification_accepts_valid_prehashed_asset() {
        let report = verify_arke_four_layers_expected(
            TEST_DATA,
            TEST_SIG_VALID,
            TEST_SHA256,
            TEST_PK,
            ARKE_EXE_NAME,
            ARKE_VERSION,
        );
        assert!(report.all_passed(), "unexpected failure: {}", report.detail);
        assert!(report.sha256_ok && report.minisig_ok && report.file_ok && report.version_ok);
    }

    #[test]
    fn four_layer_verification_rejects_one_byte_tamper() {
        let mut tampered = TEST_DATA.to_vec();
        tampered[10] ^= 0x01;
        let report = verify_arke_four_layers_expected(
            &tampered,
            TEST_SIG_VALID,
            TEST_SHA256,
            TEST_PK,
            ARKE_EXE_NAME,
            ARKE_VERSION,
        );
        assert!(!report.all_passed());
        assert!(!report.sha256_ok);
        assert!(!report.minisig_ok);
        assert!(!report.file_ok);
        assert!(!report.version_ok);
    }

    #[test]
    fn four_layer_verification_rejects_legacy_non_prehashed_signature() {
        let report = verify_arke_four_layers_expected(
            TEST_DATA,
            TEST_SIG_LEGACY,
            TEST_SHA256,
            TEST_PK,
            ARKE_EXE_NAME,
            ARKE_VERSION,
        );
        assert!(!report.all_passed());
        assert!(report.sha256_ok);
        assert!(!report.minisig_ok, "allow_legacy=false must reject legacy Ed signatures");
    }

    #[test]
    fn four_layer_verification_rejects_wrong_file_downgrade_rc_and_tampered_comment() {
        let wrong_file = verify_arke_four_layers_expected(
            TEST_DATA,
            TEST_SIG_WRONG_FILE,
            TEST_SHA256,
            TEST_PK,
            ARKE_EXE_NAME,
            ARKE_VERSION,
        );
        assert!(!wrong_file.all_passed());
        assert!(wrong_file.sha256_ok && wrong_file.minisig_ok && !wrong_file.file_ok && wrong_file.version_ok);

        let downgrade = verify_arke_four_layers_expected(
            TEST_DATA,
            TEST_SIG_DOWNGRADE,
            TEST_SHA256,
            TEST_PK,
            ARKE_EXE_NAME,
            ARKE_VERSION,
        );
        assert!(!downgrade.all_passed());
        assert!(downgrade.sha256_ok && downgrade.minisig_ok && downgrade.file_ok && !downgrade.version_ok);

        let rc = verify_arke_four_layers_expected(
            TEST_DATA,
            TEST_SIG_RC,
            TEST_SHA256,
            TEST_PK,
            ARKE_EXE_NAME,
            ARKE_VERSION,
        );
        assert!(!rc.all_passed());
        assert!(rc.sha256_ok && rc.minisig_ok && rc.file_ok && !rc.version_ok);

        let tampered_comment = TEST_SIG_VALID.replace("version:0.13.2", "version:0.13.1");
        let forged = verify_arke_four_layers_expected(
            TEST_DATA,
            &tampered_comment,
            TEST_SHA256,
            TEST_PK,
            ARKE_EXE_NAME,
            ARKE_VERSION,
        );
        assert!(!forged.all_passed());
        assert!(!forged.minisig_ok);
    }

    #[test]
    fn url_allowlist_accepts_official_release_and_blocks_impersonators_and_http() {
        assert_eq!(
            validate_official_url("https://github.com/Koimsurai/Arke/releases/download/v0.13.2/arke-0.13.2.exe"),
            Ok(()),
        );
        assert_eq!(
            validate_official_url("https://github.com/Koimsurai/Arke/releases/download/v0.13.2/arke-0.13.2.exe.minisig"),
            Ok(()),
        );
        assert_eq!(
            validate_official_latest_url("https://github.com/Koimsurai/Arke/releases/latest/download/arke.exe"),
            Ok(()),
        );
        assert_eq!(
            validate_official_latest_url("https://github.com/Koimsurai/Arke/releases/latest/download/arke.exe.minisig"),
            Ok(()),
        );
        assert_eq!(
            validate_official_latest_url("https://arke-explorer.com/arke.exe"),
            Err(ArkeErrorKind::BlockedImpersonatorUrl),
        );
        // Blocked confirmed malware impersonators (#1034)
        assert_eq!(
            validate_official_url("https://arke-explorer.com/download/arke-0.13.2.exe"),
            Err(ArkeErrorKind::BlockedImpersonatorUrl),
        );
        assert_eq!(
            validate_official_url("https://github.com/arke-file-explorer/Arke/releases/download/v0.13.2/arke-0.13.2.exe"),
            Err(ArkeErrorKind::BlockedImpersonatorUrl),
        );
        // Reject non-HTTPS, wrong version, traversal, query strings
        for bad in [
            "http://github.com/Koimsurai/Arke/releases/download/v0.13.2/arke-0.13.2.exe",
            "https://github.com/Koimsurai/Arke/releases/download/v0.13.1/arke-0.13.1.exe",
            "https://github.com/Koimsurai/Arke/releases/download/v0.13.2/../v0.13.1/arke.exe",
            "https://github.com/Koimsurai/Arke/releases/download/v0.13.2/arke-0.13.2.exe?foo=bar",
            "https://evil.example/arke-0.13.2.exe",
        ] {
            assert_eq!(validate_official_url(bad), Err(ArkeErrorKind::InvalidUrl), "{bad}");
        }
    }

    #[test]
    fn sec03_staging_policy_allows_only_program_files_winrust_staging() {
        let pf = Path::new(r"C:\Program Files");
        assert!(is_trusted_arke_staging(Path::new(r"C:\Program Files\WinRust\staging-1234"), pf));
        for bad in [
            r"C:\Users\victim\Downloads\staging-1234",
            r"C:\Users\victim\AppData\Local\Temp\staging-1234",
            r"C:\Program Files\WinRust\..\Users\victim\staging-1234",
            r"\\attacker\share\WinRust\staging-1234",
            r"C:\Program Files\WinRust\other",
            r"C:\Program Files\WinRust\staging-",
        ] {
            assert!(!is_trusted_arke_staging(Path::new(bad), pf), "{bad}");
        }
    }

    #[test]
    fn shared_refcount_removes_binary_only_when_both_owners_are_zero() {
        assert_eq!(decide_refcount_after_uninstall(true, true, ArkeOwner::App), (false, true, false));
        assert_eq!(decide_refcount_after_uninstall(true, true, ArkeOwner::Shell), (true, false, false));
        assert_eq!(decide_refcount_after_uninstall(true, false, ArkeOwner::App), (false, false, true));
        assert_eq!(decide_refcount_after_uninstall(false, true, ArkeOwner::Shell), (false, false, true));
    }

    #[test]
    fn non_admin_update_auto_guard_writes_only_when_absent_and_never_overwrites() {
        let dir = env::temp_dir().join(format!("winrust-arke-d3-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let settings = dir.join("Arke").join("settings.json");

        assert_eq!(ensure_non_admin_update_auto_false(&settings, false), Ok(false));
        assert!(!settings.exists());

        assert_eq!(ensure_non_admin_update_auto_false(&settings, true), Ok(true));
        let body = fs::read_to_string(&settings).unwrap();
        assert!(body.contains("\"update_auto\": false"));

        fs::write(&settings, "{\"update_auto\": true}\n").unwrap();
        assert_eq!(ensure_non_admin_update_auto_false(&settings, true), Ok(false));
        assert!(fs::read_to_string(&settings).unwrap().contains("\"update_auto\": true"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn latest_release_verification_accepts_newer_semver_and_rejects_downgrade_or_bad_sha() {
        let sha_line = format!("{TEST_SHA256}  arke-0.13.2.exe\n");
        let (ok_rep, ok_ver) = verify_arke_latest_release(
            TEST_DATA,
            TEST_SIG_VALID,
            &sha_line,
            TEST_PK,
            ARKE_EXE_NAME,
            "0.13.0",
        );
        assert!(ok_rep.all_passed(), "unexpected failure: {}", ok_rep.detail);
        assert_eq!(ok_ver.as_deref(), Some("0.13.2"));

        let (down_rep, down_ver) = verify_arke_latest_release(
            TEST_DATA,
            TEST_SIG_DOWNGRADE,
            &sha_line,
            TEST_PK,
            ARKE_EXE_NAME,
            "0.13.2",
        );
        assert!(!down_rep.all_passed());
        assert_eq!(down_ver, None);

        let (bad_sha_rep, _) = verify_arke_latest_release(
            TEST_DATA,
            TEST_SIG_VALID,
            "0000000000000000000000000000000000000000000000000000000000000000  arke-0.13.2.exe\n",
            TEST_PK,
            ARKE_EXE_NAME,
            "0.13.0",
        );
        assert!(!bad_sha_rep.all_passed());
        assert!(!bad_sha_rep.sha256_ok);
    }

    #[test]
    fn version_smoke_check_and_source_offer_include_required_disclosures() {
        assert!(validate_arke_version_output("arke 0.13.2 (4cad40ee2)"));
        assert!(!validate_arke_version_output("arke 0.13.1 (deadbeef)"));
        let offer = source_offer_text();
        for marker in [
            "AGPL-3.0-only",
            ARKE_COMMIT,
            ARKE_SHA256,
            ARKE_MINISIGN_PUBKEY,
            "nucleo-matcher 0.3.1",
            "MPL-2.0",
            "#1648",
            "arke-explorer.com",
            "github.com/arke-file-explorer",
        ] {
            assert!(offer.contains(marker), "SOURCE_OFFER.txt missing `{marker}`");
        }
    }
}
