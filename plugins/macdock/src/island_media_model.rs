//! Pure-Rust media session picker, timeline interpolation, anti-jitter, and thumbnail
//! validation helpers for Dynamic Island `Tab #1 / Music = 0` (`R4`, `STR-D1`).
//!
//! Selective logic adaptation from `Rover1218/PixelPerch` 1.3.0 (`src/music/{timeline,session}.rs`,
//! MIT); excludes lyrics lookup, web shortcuts, and Direct2D rendering.

/// Maximum accepted GSMTC thumbnail payload size in bytes (`4 MiB`).
pub const MAX_ART_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum accepted pre-decode artwork width or height in pixels (`STR-D1`).
pub const MAX_ART_DIM: u32 = 4096;
/// Maximum accepted pre-decode artwork pixel count (`16 MP`, `STR-D1`).
pub const MAX_ART_PIXELS: u64 = 16_777_216;
/// Largest backward jump (ms) held back while playing to absorb late GSMTC reports.
pub const BACK_JITTER_MS: u64 = 1_500;
/// Number of delayed retries for album art that arrives after the track title.
pub const ART_RETRIES: u8 = 4;
/// Delay between late-art retries in milliseconds.
pub const ART_RETRY_MS: u64 = 700;
/// WinRT 100-nanosecond ticks per millisecond.
pub const TICKS_PER_MS: i64 = 10_000;

const APPLE_MUSIC_ID: &str = "applemusic";
const APPLE_SEPARATORS: [&str; 2] = [" \u{2014} ", " \u{2013} "];

/// One GSMTC media session as seen by [`pick_session`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionState {
    pub id: String,
    pub playing: bool,
    /// Tick timestamp (ms) when this session last started playing or changed track.
    pub last_active_ms: u64,
}

/// Transport actions dispatched asynchronously to the `island-media` worker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MusicAction {
    PlayPause,
    Next,
    Prev,
    /// Normalized playback position in `[0.0, 1.0]`.
    Seek(f32),
}

/// Platform-independent metadata and timeline fields for the active media track.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaMeta {
    pub app_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub can_seek: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub updated_at_ms: u64,
    pub rate: f64,
}

impl Default for MediaMeta {
    fn default() -> Self {
        Self {
            app_id: String::new(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            playing: false,
            can_seek: false,
            position_ms: 0,
            duration_ms: 0,
            updated_at_ms: 0,
            rate: 1.0,
        }
    }
}

/// Validates a GSMTC thumbnail stream size as `u64` BEFORE narrowing to `u32` (`STR-D1`).
///
/// Rejects `0`, values above [`MAX_ART_BYTES`], and values that would truncate on `u64 as u32`
/// (such as `(1u64 << 32) + 16`).
pub const fn valid_art_size(size: u64) -> Option<u32> {
    if size == 0 || size > MAX_ART_BYTES {
        None
    } else {
        Some(size as u32)
    }
}

/// Pre-decode image dimension guard matching `gfx::decode` (`STR-D1`).
pub const fn is_valid_art_dims(w: u32, h: u32, max_px: u32) -> bool {
    max_px > 0
        && w > 0
        && h > 0
        && w <= MAX_ART_DIM
        && h <= MAX_ART_DIM
        && (w as u64) * (h as u64) <= MAX_ART_PIXELS
}

/// Clamps a user seek fraction to `[0.0, 1.0]`, mapping non-finite inputs to `0.0`.
pub fn clamp_seek_fraction(frac: f32) -> f32 {
    if frac.is_finite() {
        frac.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Computes the target WinRT `TimeSpan` position (100 ns ticks) for a clamped seek fraction.
pub fn seek_target_ticks(start_ticks: i64, duration_ms: u64, frac: f32) -> i64 {
    let f = clamp_seek_fraction(frac) as f64;
    let ms = (f * duration_ms as f64).round().clamp(0.0, i64::MAX as f64) as i64;
    start_ticks.saturating_add(ms.saturating_mul(TICKS_PER_MS))
}

/// Estimates playback position at `now_ms`, advancing by `elapsed * rate` only while playing
/// with a finite positive rate, clamped to `duration_ms` when non-zero.
pub fn estimate_position(s: &MediaMeta, now_ms: u64) -> u64 {
    let mut pos = s.position_ms;
    if s.playing && s.rate.is_finite() && s.rate > 0.0 {
        let elapsed = now_ms.saturating_sub(s.updated_at_ms) as f64;
        pos = pos.saturating_add((elapsed * s.rate) as u64);
    }
    if s.duration_ms > 0 {
        pos.min(s.duration_ms)
    } else {
        pos
    }
}

/// Holds back small backward position reports (`<= BACK_JITTER_MS`) while playing so the
/// displayed timestamp does not jump backwards; genuine seeks apply immediately.
pub const fn steady_position(last_shown: Option<u64>, estimate: u64, playing: bool) -> u64 {
    match last_shown {
        Some(prev) if playing && estimate < prev && prev - estimate <= BACK_JITTER_MS => prev,
        _ => estimate,
    }
}

/// Selects the session to display: most recently active playing session, else Windows' current
/// session (case-insensitive AUMID), else the most recently active paused session.
pub fn pick_session(list: &[SessionState], current: Option<&str>) -> Option<usize> {
    let is_current = |s: &SessionState| current.is_some_and(|id| id.eq_ignore_ascii_case(&s.id));
    list.iter()
        .enumerate()
        .max_by_key(|(_, s)| {
            let active = is_current(s);
            (s.playing, !s.playing && active, s.last_active_ms, active)
        })
        .map(|(i, _)| i)
}

/// Returns `true` while another delayed album-art check is still allowed for the current track.
pub const fn art_retry_due(tries: u8) -> bool {
    tries < ART_RETRIES
}

/// Picks the thumbnail to retain after a read: rejects the previous track's identical image
/// (`before`) until the final settled retry (`settled`), and keeps `current` when `read` is `None`.
pub fn choose_art<T: PartialEq>(
    read: Option<T>,
    current: Option<T>,
    before: Option<&T>,
    settled: bool,
) -> Option<T> {
    match read {
        None => current,
        Some(art) if !settled && before == Some(&art) => current,
        Some(art) => Some(art),
    }
}

/// Splits Apple Music's combined `"Artist — Album"` / `"Artist – Album"` string when `album` is
/// empty, while keeping hyphenated names like `"AC-DC"` and other players untouched.
pub fn artist_and_album(app_id: &str, artist: &str, album: &str) -> (String, String) {
    let whole = (artist.to_string(), album.to_string());
    if !album.is_empty() || !app_id.to_ascii_lowercase().contains(APPLE_MUSIC_ID) {
        return whole;
    }
    APPLE_SEPARATORS
        .iter()
        .find_map(|sep| artist.split_once(sep))
        .map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
        .filter(|(a, _)| !a.is_empty())
        .unwrap_or(whole)
}

/// Formats a duration in milliseconds as `M:SS` (or `H:MM:SS` when at least one hour).
pub fn format_mm_ss(ms: u64) -> String {
    let total_secs = ms / 1_000;
    let hours = total_secs / 3_600;
    let mins = (total_secs % 3_600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

/// Normalized playback fraction in `[0.0, 1.0]` (`0.0` when `duration_ms == 0`).
pub fn timeline_progress(position_ms: u64, duration_ms: u64) -> f32 {
    if duration_ms == 0 {
        return 0.0;
    }
    (position_ms as f64 / duration_ms as f64).clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sess(id: &str, playing: bool, last_active_ms: u64) -> SessionState {
        SessionState { id: id.into(), playing, last_active_ms }
    }

    fn meta(playing: bool, pos: u64, dur: u64, at: u64, rate: f64) -> MediaMeta {
        MediaMeta {
            playing,
            position_ms: pos,
            duration_ms: dur,
            updated_at_ms: at,
            rate,
            ..Default::default()
        }
    }

    #[test]
    fn pick_session_prefers_playing_then_current_then_latest() {
        let list = [sess("Spotify.exe", false, 90), sess("chrome.exe", true, 10)];
        assert_eq!(pick_session(&list, Some("Spotify.exe")), Some(1));

        let multi = [sess("a", true, 10), sess("b", true, 80), sess("c", true, 40)];
        assert_eq!(pick_session(&multi, None), Some(1));

        let paused = [sess("Tunes.EXE", false, 10), sess("other", false, 90)];
        assert_eq!(pick_session(&paused, Some("tunes.exe")), Some(0));
        assert_eq!(pick_session(&paused, None), Some(1));
        assert_eq!(pick_session(&[], Some("a")), None);
    }

    #[test]
    fn estimate_position_handles_rates_and_bounds() {
        assert_eq!(estimate_position(&meta(false, 30_000, 200_000, 1_000, 1.0), 61_000), 30_000);
        assert_eq!(estimate_position(&meta(true, 30_000, 200_000, 1_000, 1.5), 11_000), 45_000);
        assert_eq!(estimate_position(&meta(true, 190_000, 200_000, 0, 1.0), 60_000), 200_000);
        assert_eq!(estimate_position(&meta(true, 5_000, 200_000, 10_000, 1.0), 9_000), 5_000);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0] {
            assert_eq!(estimate_position(&meta(true, 4_200, 8_000, 50, bad), 5_050), 4_200);
        }
        assert_eq!(estimate_position(&meta(true, u64::MAX - 1, 0, 0, 2.0), 3), u64::MAX);
    }

    #[test]
    fn steady_position_suppresses_small_backward_jitter_only() {
        assert_eq!(steady_position(Some(10_000), 10_000 - BACK_JITTER_MS, true), 10_000);
        assert_eq!(steady_position(Some(10_000), 10_000 - BACK_JITTER_MS - 1, true), 8_499);
        assert_eq!(steady_position(Some(10_000), 9_500, false), 9_500);
        assert_eq!(steady_position(None, 9_500, true), 9_500);
        assert_eq!(steady_position(Some(10_000), 10_500, true), 10_500);
    }

    #[test]
    fn choose_art_rejects_stale_cover_until_settled() {
        assert!(art_retry_due(0));
        assert!(art_retry_due(ART_RETRIES - 1));
        assert!(!art_retry_due(ART_RETRIES));
        let (old, new) = (1u64, 2u64);
        assert_eq!(choose_art(Some(old), None, Some(&old), false), None);
        assert_eq!(choose_art(Some(new), None, Some(&old), false), Some(new));
        assert_eq!(choose_art(Some(old), None, Some(&old), true), Some(old));
        assert_eq!(choose_art(None, Some(new), Some(&old), false), Some(new));
    }

    #[test]
    fn artist_and_album_splits_apple_music_only() {
        const APPLE: &str = "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App";
        assert_eq!(
            artist_and_album(APPLE, "Queen \u{2014} A Night at the Opera", ""),
            ("Queen".into(), "A Night at the Opera".into())
        );
        assert_eq!(
            artist_and_album(APPLE, "Queen \u{2013} Jazz", ""),
            ("Queen".into(), "Jazz".into())
        );
        assert_eq!(artist_and_album(APPLE, "AC-DC", ""), ("AC-DC".into(), String::new()));
        assert_eq!(
            artist_and_album(APPLE, "Queen \u{2014} Live", "Live Killers"),
            ("Queen \u{2014} Live".into(), "Live Killers".into())
        );
        assert_eq!(
            artist_and_album("Spotify.exe", "Queen \u{2014} Jazz", ""),
            ("Queen \u{2014} Jazz".into(), String::new())
        );
    }

    #[test]
    fn art_size_and_dims_reject_truncation_and_bombs() {
        assert_eq!(valid_art_size(0), None);
        assert_eq!(valid_art_size(1), Some(1));
        assert_eq!(valid_art_size(MAX_ART_BYTES), Some(4_194_304));
        assert_eq!(valid_art_size(MAX_ART_BYTES + 1), None);
        assert_eq!(valid_art_size((1u64 << 32) + 16), None);
        assert!(is_valid_art_dims(4096, 4096, 256));
        assert!(!is_valid_art_dims(4097, 1, 256));
        assert!(!is_valid_art_dims(0, 100, 256));
        assert!(!is_valid_art_dims(100, 100, 0));
    }

    #[test]
    fn seek_and_format_mm_ss_handle_edges() {
        assert_eq!(clamp_seek_fraction(-0.5), 0.0);
        assert_eq!(clamp_seek_fraction(0.5), 0.5);
        assert_eq!(clamp_seek_fraction(2.0), 1.0);
        assert_eq!(clamp_seek_fraction(f32::NAN), 0.0);
        assert_eq!(clamp_seek_fraction(f32::INFINITY), 0.0);
        assert_eq!(seek_target_ticks(5_000, 100_000, 0.25), 5_000 + 25_000 * TICKS_PER_MS);
        assert_eq!(timeline_progress(50, 0), 0.0);
        assert_eq!(timeline_progress(150, 100), 1.0);
        assert_eq!(format_mm_ss(0), "0:00");
        assert_eq!(format_mm_ss(102_000), "1:42");
        assert_eq!(format_mm_ss(3_661_000), "1:01:01");
    }
}
