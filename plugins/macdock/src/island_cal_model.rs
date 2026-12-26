//! Pure-Rust calendar arithmetic and fixed `6×7` month grid builder shared by
//! Dynamic Island `Tab #3 / Calendar = 2` and legacy `fly_cal.rs` (`ADR-08`, `H-06`).

/// Earliest navigable calendar year (inclusive).
pub const MIN_YEAR: i32 = 1700;
/// Latest navigable calendar year (inclusive).
pub const MAX_YEAR: i32 = 2500;
/// Fixed number of cells in the `6×7` month grid.
pub const GRID_CELLS: usize = 42;

/// One cell in the fixed `6×7` month grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalCell {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    /// Day of week (`0 = Sunday ..= 6 = Saturday`), independent of `week_start`.
    pub weekday: u8,
    /// `true` when this cell belongs to the requested display month.
    pub inside: bool,
    /// `true` when this cell matches `today` (`(year, month, day)`).
    pub is_today: bool,
}

/// Returns `true` when `y` is a Gregorian leap year.
pub const fn leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// Number of days in Gregorian month `m` (`1..=12`) of year `y` (`0` for out-of-range `m`).
pub const fn days_in(y: i32, m: i32) -> i32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap(y) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Day of week using Sakamoto's algorithm (`0 = Sunday ..= 6 = Saturday`).
pub fn weekday(y: i32, m: i32, d: i32) -> i32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let m = m.clamp(1, 12);
    let y = if m < 3 { y - 1 } else { y };
    (y + y / 4 - y / 100 + y / 400 + T[(m - 1) as usize] + d).rem_euclid(7)
}

/// Steps `(year, month)` by `by` months, clamped strictly to `1700-01..=2500-12`.
pub fn step_month(year: i32, month: i32, by: i32) -> (i32, i32) {
    let cur = year.saturating_mul(12).saturating_add(month.clamp(1, 12) - 1);
    let min_idx = MIN_YEAR * 12;
    let max_idx = MAX_YEAR * 12 + 11;
    let next = cur.saturating_add(by).clamp(min_idx, max_idx);
    (next.div_euclid(12), next.rem_euclid(12) + 1)
}

/// Converts Windows `LOCALE_IFIRSTDAYOFWEEK` (`0 = Monday ..= 6 = Sunday`) into
/// `week_start` (`0 = Sunday ..= 6 = Saturday`).
pub const fn windows_first_day_to_week_start(win_first_day: u32) -> u8 {
    ((win_first_day + 1) % 7) as u8
}

/// Returns the `7` Sunday-based weekday indices (`0..7`) rotated to start at `week_start`.
pub const fn weekday_order(week_start: u8) -> [usize; 7] {
    let s = (week_start % 7) as usize;
    [
        s % 7,
        (s + 1) % 7,
        (s + 2) % 7,
        (s + 3) % 7,
        (s + 4) % 7,
        (s + 5) % 7,
        (s + 6) % 7,
    ]
}

/// Shifts `(y, m, d)` by `delta` days across month/year boundaries (clamped to `MIN_YEAR..=MAX_YEAR`).
pub fn add_days(mut y: i32, mut m: i32, mut d: i32, mut delta: i32) -> (i32, i32, i32) {
    m = m.clamp(1, 12);
    d = d.clamp(1, days_in(y, m).max(1));
    while delta > 0 {
        let dim = days_in(y, m);
        if d + delta <= dim {
            d += delta;
            delta = 0;
        } else {
            delta -= dim - d + 1;
            d = 1;
            if m == 12 {
                if y >= MAX_YEAR {
                    return (MAX_YEAR, 12, 31);
                }
                y += 1;
                m = 1;
            } else {
                m += 1;
            }
        }
    }
    while delta < 0 {
        if d + delta >= 1 {
            d += delta;
            delta = 0;
        } else {
            delta += d;
            if m == 1 {
                if y <= MIN_YEAR {
                    return (MIN_YEAR, 1, 1);
                }
                y -= 1;
                m = 12;
            } else {
                m -= 1;
            }
            d = days_in(y, m);
        }
    }
    (y, m, d)
}

/// Returns a 5-day strip centered on `today` (`-2..=+2`) as `(year, month, day, weekday_sun0, is_today)`.
pub fn week_strip(today: (i32, i32, i32)) -> [(i32, i32, i32, u8, bool); 5] {
    let mut out = [(today.0, today.1, today.2, 0u8, false); 5];
    for (idx, offset) in (-2..=2).enumerate() {
        let (y, m, d) = add_days(today.0, today.1, today.2, offset);
        let wd = weekday(y, m, d) as u8;
        out[idx] = (y, m, d, wd, offset == 0);
    }
    out
}

/// Builds the fixed `42`-cell (`6×7`) grid for `(year, month)` starting each row on `week_start`
/// (`0 = Sunday`, `1 = Monday`).
pub fn build_month_grid(
    year: i32,
    month: i32,
    today: (i32, i32, i32),
    week_start: u8,
) -> [CalCell; GRID_CELLS] {
    let (y, m) = step_month(year, month, 0);
    let ws = (week_start % 7) as i32;
    let first = weekday(y, m, 1);
    let offset = (first - ws).rem_euclid(7);
    let cur_n = days_in(y, m);
    let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
    let prev_n = days_in(py, pm);
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };

    let mut cells = [CalCell {
        year: y,
        month: m,
        day: 1,
        weekday: 0,
        inside: false,
        is_today: false,
    }; GRID_CELLS];

    for (idx, slot) in cells.iter_mut().enumerate() {
        let d = idx as i32 - offset + 1;
        let (cy, cm, cd, inside) = if d < 1 {
            (py, pm, prev_n + d, false)
        } else if d > cur_n {
            (ny, nm, d - cur_n, false)
        } else {
            (y, m, d, true)
        };
        let wd = ((ws + idx as i32).rem_euclid(7)) as u8;
        *slot = CalCell {
            year: cy,
            month: cm,
            day: cd,
            weekday: wd,
            inside,
            is_today: inside && (cy, cm, cd) == today,
        };
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leap_days_and_sakamoto_weekday() {
        assert!(!leap(1900));
        assert!(leap(2000));
        assert!(!leap(2026));
        assert!(leap(2028));
        assert_eq!(days_in(2026, 2), 28);
        assert_eq!(days_in(2028, 2), 29);
        assert_eq!(days_in(2026, 12), 31);
        assert_eq!(days_in(2026, 0), 0);
        assert_eq!(weekday(2026, 12, 1), 2); // Tuesday
        assert_eq!(weekday(2026, 12, 16), 3); // Wednesday
        assert_eq!(weekday(2026, 12, 25), 5); // Friday
    }

    #[test]
    fn step_month_wraps_and_clamps() {
        assert_eq!(step_month(2026, 12, 1), (2027, 1));
        assert_eq!(step_month(2026, 1, -1), (2025, 12));
        assert_eq!(step_month(1700, 1, -1), (1700, 1));
        assert_eq!(step_month(2500, 12, 1), (2500, 12));
        assert_eq!(step_month(1600, 5, 0), (1700, 1));
        assert_eq!(step_month(3000, 5, 0), (2500, 12));
    }

    #[test]
    fn build_month_grid_handles_sunday_and_monday_start() {
        // Dec 2026 starts on Tuesday (2), has 31 days.
        let sun = build_month_grid(2026, 12, (2026, 12, 16), 0);
        assert_eq!(sun.len(), 42);
        assert_eq!((sun[0].month, sun[0].day, sun[0].inside), (11, 29, false));
        assert_eq!((sun[2].month, sun[2].day, sun[2].inside, sun[2].weekday), (12, 1, true, 2));
        assert!(sun[17].is_today && sun[17].day == 16 && sun[17].weekday == 3);
        assert_eq!((sun[33].month, sun[33].day, sun[33].inside), (1, 1, false));
        assert_eq!(sun.iter().filter(|c| c.is_today).count(), 1);

        let mon = build_month_grid(2026, 12, (2026, 12, 16), 1);
        assert_eq!(mon.len(), 42);
        assert_eq!((mon[0].month, mon[0].day, mon[0].weekday), (11, 30, 1));
        assert_eq!((mon[1].month, mon[1].day, mon[1].inside, mon[1].weekday), (12, 1, true, 2));
        assert!(mon[16].is_today && mon[16].day == 16);
        // Saturday is col 5 (weekday 6), Sunday is col 6 (weekday 0).
        assert_eq!((mon[5].weekday, mon[6].weekday), (6, 0));
        assert_eq!(weekday_order(1), [1, 2, 3, 4, 5, 6, 0]);
        assert_eq!(windows_first_day_to_week_start(0), 1);
        assert_eq!(windows_first_day_to_week_start(6), 0);
    }

    #[test]
    fn week_strip_rolls_across_month_and_year_boundaries() {
        let s = week_strip((2026, 12, 31));
        assert_eq!((s[0].1, s[0].2, s[0].4), (12, 29, false));
        assert_eq!((s[2].0, s[2].1, s[2].2, s[2].4), (2026, 12, 31, true));
        assert_eq!((s[3].0, s[3].1, s[3].2, s[3].4), (2027, 1, 1, false));
        assert_eq!((s[4].0, s[4].1, s[4].2, s[4].4), (2027, 1, 2, false));
    }
}
