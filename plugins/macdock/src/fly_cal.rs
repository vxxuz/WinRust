//! Legacy clock flyout (`CalFly`): retired as a standalone flyout in favor of Dynamic Island
//! `Tab #3 / Calendar = 2` (`ADR-08`), retained compile-clean and delegating pure date helpers
//! to `crate::island_cal_model`.

use windows::Win32::System::SystemInformation::GetLocalTime;

#[allow(unused_imports)]
use crate::flyout::{white, Cmd, Content, Ui, ACCENT4};
use crate::i18n::Lang;
use crate::island_cal_model::{days_in, step_month, weekday};
#[cfg(test)]
use crate::island_cal_model::leap;
use crate::visual_tokens::{COLOR_CAL_WEEKDAY_INK, FLYOUT_CAL_WIDTH_DIP};

#[allow(dead_code)]
const CELL: f32 = 36.0;
#[allow(dead_code)]
const ID_PREV: u32 = 1;
#[allow(dead_code)]
const ID_NEXT: u32 = 2;
#[allow(dead_code)]
const ID_TITLE: u32 = 3;
#[allow(dead_code)]
const ID_NOTIF: u32 = 4;
#[allow(dead_code)]
const ID_SETTINGS: u32 = 5;

pub(crate) const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];
#[allow(dead_code)]
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
pub(crate) const MONTHS_ID: [&str; 12] = [
    "Januari", "Februari", "Maret", "April", "Mei", "Juni", "Juli", "Agustus", "September", "Oktober", "November", "Desember",
];
#[allow(dead_code)]
const DAYS_ID: [&str; 7] = ["Minggu", "Senin", "Selasa", "Rabu", "Kamis", "Jumat", "Sabtu"];

pub(crate) fn today() -> (i32, i32, i32) {
    // SAFETY: `GetLocalTime` returns the current local `SYSTEMTIME` by value with no preconditions.
    let t = unsafe { GetLocalTime() };
    (t.wYear as i32, t.wMonth as i32, t.wDay as i32)
}

#[allow(dead_code)]
pub struct CalFly {
    year: i32,
    month: i32,
}

#[allow(dead_code)]
impl CalFly {
    pub fn new() -> CalFly {
        let (y, m, _) = today();
        CalFly { year: y, month: m }
    }

    fn step(&mut self, by: i32) {
        let (y, m) = step_month(self.year, self.month, by);
        self.year = y;
        self.month = m;
    }
}

impl Content for CalFly {
    fn width(&self) -> f32 {
        FLYOUT_CAL_WIDTH_DIP
    }

    /// the day can roll over while open
    fn period_ms(&self) -> u32 {
        30_000
    }

    fn draw(&mut self, ui: &mut Ui) -> f32 {
        let w = ui.w;
        let (ty, tm, td) = today();

        // today in full
        let weekday_index = weekday(ty, tm, td) as usize;
        let lang = crate::i18n::lang();
        let heads = match lang {
            Lang::ZhCn => ["日", "一", "二", "三", "四", "五", "六"],
            Lang::Id => ["M", "S", "S", "R", "K", "J", "S"],
            Lang::En => ["S", "M", "T", "W", "T", "F", "S"],
        };
        let date = match lang {
            Lang::ZhCn => format!("{ty}年{tm}月{td}日 星期{}", heads[weekday_index]),
            Lang::Id => format!("{}, {td} {} {ty}", DAYS_ID[weekday_index], MONTHS_ID[(tm - 1) as usize]),
            Lang::En => format!("{}, {td} {} {ty}", DAYS[weekday_index], MONTHS[(tm - 1) as usize]),
        };
        ui.text_mid(2.0, 9.0, &date, 13.0, 600, white(0xF2), w - 4.0);
        let mut y = 26.0;
        ui.divider(y);
        y += 10.0;

        // month title (click = back to today) and arrows
        let title = match lang {
            Lang::ZhCn => format!("{}年{}月", self.year, self.month),
            Lang::Id => format!("{} {}", MONTHS_ID[(self.month - 1) as usize], self.year),
            Lang::En => format!("{} {}", MONTHS[(self.month - 1) as usize], self.year),
        };
        let tw = ui.text_w(&title, 14.0, 600);
        let away = (self.year, self.month) != (ty, tm);
        if ui.hit(ID_TITLE, 0.0, y, tw + 12.0, 26.0) && away {
            ui.fill(0.0, y, tw + 12.0, 26.0, 7.0, white(0x1E));
        }
        ui.text_mid(6.0, y + 13.0, &title, 14.0, 600, if away { ACCENT4 } else { white(0xF2) }, 0.0);
        for (id, x, g) in [(ID_PREV, w - 56.0, '\u{E76B}'), (ID_NEXT, w - 28.0, '\u{E76C}')] {
            if ui.hit(id, x, y, 26.0, 26.0) {
                ui.fill(x, y, 26.0, 26.0, 7.0, white(0x1E));
            }
            ui.glyph(x + 13.0, y + 13.0, g, 11.0, white(0xC8));
        }
        y += 32.0;

        // weekday heads (R-C4: COLOR_CAL_WEEKDAY_INK = #FFFFFF80, 5.19:1 on #1C1C1F)
        let wk_col = (COLOR_CAL_WEEKDAY_INK[0], COLOR_CAL_WEEKDAY_INK[1], COLOR_CAL_WEEKDAY_INK[2], COLOR_CAL_WEEKDAY_INK[3]);
        for (i, d) in heads.iter().enumerate() {
            let cw = ui.text_w(d, 11.0, 600);
            ui.text_mid(i as f32 * CELL + (CELL - cw) / 2.0, y + 8.0, d, 11.0, 600, wk_col, 0.0);
        }
        y += 20.0;

        // the grid: always 6 rows so the panel never changes height while stepping months
        let first = weekday(self.year, self.month, 1);
        let n = days_in(self.year, self.month);
        let (py, pm) = if self.month == 1 { (self.year - 1, 12) } else { (self.year, self.month - 1) };
        let prev_n = days_in(py, pm);
        let rh = CELL - 4.0;
        for cell in 0..42 {
            let (col, row) = (cell % 7, cell / 7);
            let d = cell - first + 1;
            let (num, inside) = if d < 1 {
                (prev_n + d, false)
            } else if d > n {
                (d - n, false)
            } else {
                (d, true)
            };
            let (cx, cy) = (col as f32 * CELL + CELL / 2.0, y + row as f32 * rh + rh / 2.0);
            let is_today = inside && (self.year, self.month, d) == (ty, tm, td);
            // R-C6 audited 1:1 parity exception: DSG4-M03 SVG uses #0A84FF circle + #FFFFFF label.
            if is_today {
                ui.circle(cx, cy, 13.0, ACCENT4);
            }
            let s = num.to_string();
            let c = if is_today {
                white(0xFF)
            } else if !inside {
                white(0x48)
            } else if col == 0 || col == 6 {
                white(0x98)
            } else {
                white(0xE6)
            };
            let sw = ui.text_w(&s, 12.5, if is_today { 600 } else { 400 });
            ui.text_mid(cx - sw / 2.0, cy, &s, 12.5, if is_today { 600 } else { 400 }, c, 0.0);
        }
        y += 6.0 * rh + 6.0;

        ui.divider(y);
        y += 6.0;
        for (id, label) in [(ID_NOTIF, "Notifications"), (ID_SETTINGS, "Date & Time Settings…")] {
            ui.row(id, 0.0, y, w, 28.0);
            ui.text_mid(8.0, y + 14.0, crate::i18n::t(label), 13.0, 400, white(0xE6), w - 16.0);
            y += 28.0;
        }
        y
    }

    fn click(&mut self, id: u32, _fx: f32) -> Cmd {
        match id {
            ID_PREV => self.step(-1),
            ID_NEXT => self.step(1),
            ID_TITLE => (self.year, self.month) = { let (y, m, _) = today(); (y, m) },
            ID_NOTIF => return Cmd::Launch("ms-actioncenter:".into()),
            ID_SETTINGS => return Cmd::Launch("ms-settings:dateandtime".into()),
            _ => {}
        }
        Cmd::None
    }

    fn wheel(&mut self, delta: i32) {
        self.step(if delta > 0 { -1 } else { 1 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_days_and_weekday() {
        assert!(!leap(2026));
        assert!(leap(2028));
        assert!(!leap(1900));
        assert!(leap(2000));
        assert_eq!(days_in(2026, 2), 28);
        assert_eq!(days_in(2028, 2), 29);
        assert_eq!(days_in(2026, 12), 31);
        assert_eq!(weekday(2026, 12, 1), 2); // Tuesday
        assert_eq!(weekday(2026, 12, 16), 3); // Wednesday
        assert_eq!(weekday(2026, 12, 25), 5); // Friday
        assert_eq!(FLYOUT_CAL_WIDTH_DIP, 306.0);
        assert_eq!(7.0 * CELL + 2.0 * 14.0 + 2.0 * 13.0, FLYOUT_CAL_WIDTH_DIP);
    }
}
