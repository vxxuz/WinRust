//! Widget layout v2: an ordered list of tiles, each with a kind, a size (small 1x1, wide 2x1, large 2x2 cells),
//! an accent colour and a couple of per-tile options, packed into a grid of 1 to 4 columns. Stored as one
//! "Widgets" object in config.json; a config from before 0.6.0 is read from its 4-slot WidgetItems.

use serde_json::{json, Value};

/// (id, name shown in menus, default size)
pub const KINDS: [(&str, &str, Size); 12] = [
    ("clock", "Analog Clock", Size::Small),
    ("digital_clock", "Digital Clock", Size::Small),
    ("date", "Date", Size::Small),
    ("month", "Calendar", Size::Small),
    ("battery", "Battery", Size::Small),
    ("system", "System", Size::Small),
    ("countdown", "Countdown", Size::Small),
    ("now_playing", "Now Playing", Size::Wide),
    ("ai_usage", "AI Usage", Size::Small),
    ("notes", "Notes", Size::Wide),
    ("tasks", "Daily Tasks", Size::Small),
    ("weather", "Weather", Size::Small),
];

pub fn kind_name(id: &str) -> &'static str {
    KINDS.iter().find(|k| k.0 == id).map_or("Widget", |k| k.1)
}

/// Accent colours (RGB), index 0 = the kind's own colour.
pub const ACCENTS: [(u8, u8, u8); 11] = [
    (0, 0, 0),
    (0xFF, 0x45, 0x3A), // red
    (0xFF, 0x9F, 0x0A), // orange
    (0xFF, 0xD6, 0x0A), // yellow
    (0x30, 0xD1, 0x58), // green
    (0x63, 0xE6, 0xE2), // mint
    (0x0A, 0x84, 0xFF), // blue
    (0x5E, 0x5C, 0xE6), // indigo
    (0xBF, 0x5A, 0xF2), // purple
    (0xFF, 0x37, 0x5F), // pink
    (0x98, 0x98, 0x9D), // graphite
];

/// The colour a kind uses when its accent is left on 0.
pub fn default_accent(kind: &str) -> (u8, u8, u8) {
    ACCENTS[match kind {
        "clock" | "digital_clock" | "ai_usage" => 2,
        "date" | "month" | "countdown" => 1,
        "battery" => 4,
        "now_playing" => 9,
        "notes" => 3,
        _ => 6,
    }]
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Small,
    Wide,
    Large,
}

impl Size {
    pub const ALL: [Size; 3] = [Size::Small, Size::Wide, Size::Large];

    /// (columns, rows) of grid cells
    pub fn cells(self) -> (usize, usize) {
        match self {
            Size::Small => (1, 1),
            Size::Wide => (2, 1),
            Size::Large => (2, 2),
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Size::Small => "s",
            Size::Wide => "w",
            Size::Large => "l",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Size::Small => "Small",
            Size::Wide => "Wide",
            Size::Large => "Large",
        }
    }
    fn parse(s: &str) -> Size {
        match s {
            "w" | "wide" => Size::Wide,
            "l" | "large" => Size::Large,
            _ => Size::Small,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Tile {
    pub kind: String,
    pub size: Size,
    /// index into ACCENTS, 0 = the kind's colour
    pub accent: u8,
    /// countdown: its label; weather: the city
    pub text: String,
    /// countdown: "YYYY-MM-DD", or "MM-DD" for every year
    pub date: String,
}

impl Tile {
    pub fn new(kind: &str) -> Tile {
        let size = KINDS.iter().find(|k| k.0 == kind).map_or(Size::Small, |k| k.2);
        Tile { kind: kind.into(), size, accent: 0, text: String::new(), date: String::new() }
    }
    pub fn color(&self) -> (u8, u8, u8) {
        match self.accent as usize {
            0 => default_accent(&self.kind),
            i => ACCENTS[i.min(ACCENTS.len() - 1)],
        }
    }
}

pub const GLASSES: [&str; 5] = ["frosted", "clear", "dark", "tinted", "vivid"];
pub const GLASS_NAMES: [&str; 5] = ["Frosted", "Clear", "Dark", "Tinted", "Vivid"];
pub const POSITIONS: [&str; 4] = ["top-left", "top-right", "bottom-left", "bottom-right"];
pub const SCALE: (f32, f32) = (0.7, 1.4);

#[derive(Clone, PartialEq, Debug)]
pub struct WidgetCfg {
    pub tiles: Vec<Tile>,
    pub columns: usize,
    pub scale: f32,
    pub glass: String,
    /// "top-right", "top-left", "bottom-right", "bottom-left" or "custom" (then the offset)
    pub position: String,
    pub offset: Option<(i32, i32)>,
}

impl Default for WidgetCfg {
    fn default() -> WidgetCfg {
        WidgetCfg {
            tiles: ["clock", "date", "battery", "system"].iter().map(|k| Tile::new(k)).collect(),
            columns: 2,
            scale: 1.0,
            glass: "frosted".into(),
            position: "top-right".into(),
            offset: None,
        }
    }
}

fn known(kind: &str) -> bool {
    KINDS.iter().any(|k| k.0 == kind)
}

fn offset_of(v: Option<&Value>) -> Option<(i32, i32)> {
    let a = v?.as_array()?;
    Some((a.first()?.as_i64()? as i32, a.get(1)?.as_i64()? as i32))
}

fn position_of(v: Option<&Value>) -> Option<String> {
    let p = v?.as_str()?;
    (POSITIONS.contains(&p) || p == "custom").then(|| p.to_string())
}

impl WidgetCfg {
    /// From the whole config.json object.
    pub fn from_config(root: &Value) -> WidgetCfg {
        let mut c = WidgetCfg::default();
        if let Some(w) = root.get("Widgets").filter(|w| w.is_object()) {
            if let Some(tiles) = w.get("Tiles").and_then(Value::as_array) {
                c.tiles = tiles
                    .iter()
                    .filter_map(|t| {
                        let kind = t.get("Kind")?.as_str()?;
                        known(kind).then(|| Tile {
                            kind: kind.into(),
                            size: Size::parse(t.get("Size").and_then(Value::as_str).unwrap_or("s")),
                            accent: (t.get("Accent").and_then(Value::as_u64).unwrap_or(0) as usize).min(ACCENTS.len() - 1) as u8,
                            text: t.get("Text").and_then(Value::as_str).unwrap_or_default().chars().take(60).collect(),
                            date: t.get("Date").and_then(Value::as_str).unwrap_or_default().chars().take(10).collect(),
                        })
                    })
                    .take(24)
                    .collect();
            }
            if let Some(n) = w.get("Columns").and_then(Value::as_u64) {
                c.columns = (n as usize).clamp(1, 4);
            }
            if let Some(s) = w.get("Scale").and_then(Value::as_f64) {
                c.scale = (s as f32).clamp(SCALE.0, SCALE.1);
            }
            if let Some(g) = w.get("Glass").and_then(Value::as_str).filter(|g| GLASSES.contains(g)) {
                c.glass = g.into();
            }
            if let Some(p) = position_of(w.get("Position")) {
                c.position = p;
            }
            c.offset = offset_of(w.get("Offset"));
        } else {
            // before 0.6.0: four slots in a 2x2 grid, "none" for a hidden one
            if let Some(items) = root.get("WidgetItems").and_then(Value::as_array) {
                let tiles: Vec<Tile> = items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|k| if k == "calendar" { "date" } else { k })
                    .filter(|k| known(k))
                    .map(Tile::new)
                    .collect();
                if !tiles.is_empty() {
                    c.tiles = tiles;
                }
            }
            if let Some(p) = position_of(root.get("WidgetPosition")) {
                c.position = p;
            }
            c.offset = offset_of(root.get("WidgetOffset"));
        }
        if c.position == "custom" && c.offset.is_none() {
            c.position = "top-right".into();
        }
        c
    }

    pub fn load() -> WidgetCfg {
        WidgetCfg::from_config(&crate::config::read_disk().unwrap_or(Value::Null))
    }

    pub fn to_value(&self) -> Value {
        let tiles: Vec<Value> = self
            .tiles
            .iter()
            .map(|t| json!({ "Kind": t.kind, "Size": t.size.code(), "Accent": t.accent, "Text": t.text, "Date": t.date }))
            .collect();
        json!({
            "Tiles": tiles,
            "Columns": self.columns,
            "Scale": (self.scale * 100.0).round() / 100.0,
            "Glass": self.glass,
            "Position": self.position,
            "Offset": self.offset.map(|(x, y)| vec![x, y]),
        })
    }

    /// Write just the "Widgets" object into config.json, leaving the rest as it is on disk.
    pub fn save(&self) {
        crate::config::save_key("Widgets", self.to_value());
        SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Where each tile goes, see [`pack`].
    pub fn pack(&self) -> (Vec<(usize, usize, usize, usize)>, usize, usize) {
        pack(&self.tiles.iter().map(|t| t.size).collect::<Vec<_>>(), self.columns)
    }
}

static SAVES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// How many times the layout has been saved: a window holding its own copy (Edit Widgets) compares this to
/// notice that the desktop's right-click menu changed it meanwhile.
pub fn saves() -> u32 {
    SAVES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Where each tile goes: (column, row, columns wide, rows tall) in grid cells, and the grid's (columns, rows)
/// as used. Tiles go in order, each into the first free spot from the top left that fits (a small tile after
/// a wide one fills the gap beside it, as on iPadOS).
pub fn pack(sizes: &[Size], cols: usize) -> (Vec<(usize, usize, usize, usize)>, usize, usize) {
    let cols = cols.max(1);
    let mut used: Vec<Vec<bool>> = Vec::new();
    let mut out = Vec::with_capacity(sizes.len());
    let (mut max_c, mut max_r) = (0, 0);
    for sz in sizes {
        let (mut w, mut h) = sz.cells();
        if w > cols {
            // a 1-column grid has no room for wide tiles: they become small
            w = cols;
            h = h.min(cols);
        }
        let free = |used: &Vec<Vec<bool>>, c: usize, r: usize| {
            (r..r + h).all(|rr| (c..c + w).all(|cc| used.get(rr).is_none_or(|row| !row[cc])))
        };
        let mut r = 0;
        let (c, r) = 'find: loop {
            for c in 0..=cols - w {
                if free(&used, c, r) {
                    break 'find (c, r);
                }
            }
            r += 1;
        };
        while used.len() < r + h {
            used.push(vec![false; cols]);
        }
        for row in used.iter_mut().skip(r).take(h) {
            for cell in row.iter_mut().skip(c).take(w) {
                *cell = true;
            }
        }
        max_c = max_c.max(c + w);
        max_r = max_r.max(r + h);
        out.push((c, r, w, h));
    }
    (out, max_c.max(1), max_r.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_in_order_filling_gaps() {
        use Size::*;
        // wide, small, small in 3 columns: the second small goes on the next row
        let (p, c, r) = pack(&[Wide, Small, Small], 3);
        assert_eq!(p, vec![(0, 0, 2, 1), (2, 0, 1, 1), (0, 1, 1, 1)]);
        assert_eq!((c, r), (3, 2));
        // large then two smalls in 3 columns: they stack beside it
        let (p, _, r) = pack(&[Large, Small, Small], 3);
        assert_eq!(p, vec![(0, 0, 2, 2), (2, 0, 1, 1), (2, 1, 1, 1)]);
        assert_eq!(r, 2);
        // one column: everything becomes small
        let (p, c, r) = pack(&[Large, Wide], 1);
        assert_eq!(p, vec![(0, 0, 1, 1), (0, 1, 1, 1)]);
        assert_eq!((c, r), (1, 2));
        // the default 2x2
        let (p, c, r) = pack(&[Small; 4], 2);
        assert_eq!(p[3], (1, 1, 1, 1));
        assert_eq!((c, r), (2, 2));
    }

    #[test]
    fn migrates_old_slots_and_round_trips() {
        let old = json!({ "WidgetItems": ["digital_clock", "none", "calendar", "battery"], "WidgetPosition": "bottom-left" });
        let c = WidgetCfg::from_config(&old);
        assert_eq!(c.tiles.iter().map(|t| t.kind.as_str()).collect::<Vec<_>>(), vec!["digital_clock", "date", "battery"]);
        assert_eq!(c.position, "bottom-left");
        let mut c2 = c.clone();
        c2.tiles.push(Tile { kind: "countdown".into(), size: Size::Wide, accent: 3, text: "Trip".into(), date: "2027-03-01".into() });
        c2.columns = 3;
        c2.scale = 1.2;
        c2.glass = "tinted".into();
        let back = WidgetCfg::from_config(&json!({ "Widgets": c2.to_value() }));
        assert_eq!(back, c2);
        // nothing saved at all: the default
        assert_eq!(WidgetCfg::from_config(&Value::Null), WidgetCfg::default());
        // unknown kinds are dropped, numbers clamped
        let odd = WidgetCfg::from_config(&json!({ "Widgets": { "Tiles": [{ "Kind": "bogus" }, { "Kind": "notes", "Size": "l", "Accent": 99 }], "Columns": 9, "Scale": 5.0 } }));
        assert_eq!(odd.tiles.len(), 1);
        assert_eq!(odd.tiles[0].size, Size::Large);
        assert_eq!(odd.tiles[0].accent as usize, ACCENTS.len() - 1);
        assert_eq!((odd.columns, odd.scale), (4, SCALE.1));
    }
}
