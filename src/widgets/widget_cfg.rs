//! Widget layout v2: an ordered list of tiles, each with a kind, a size (small 1x1, wide 2x1, large 2x2 cells),
//! an accent colour and a couple of per-tile options, packed into a grid of 1 to 4 columns. Stored as one
//! "Widgets" object in config.json; a config from before 0.6.0 is read from its 4-slot WidgetItems.

use serde_json::{json, Map, Value};
use std::sync::Arc;

/// (id, name shown in menus, default size)
pub const KINDS: [(&str, &str, Size); 15] = [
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
    ("storage", "Storage", Size::Wide),
    ("traffic", "Network Speed", Size::Small),
    ("stocks", "Stocks", Size::Tall),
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
        "battery" | "stocks" => 4,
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
    Tall,
    ExtraTall,
}

impl Size {
    pub const ALL: [Size; 5] = [Size::Small, Size::Wide, Size::Large, Size::Tall, Size::ExtraTall];

    /// (columns, rows) of grid cells
    pub fn cells(self) -> (usize, usize) {
        match self {
            Size::Small => (1, 1),
            Size::Wide => (2, 1),
            Size::Large => (2, 2),
            Size::Tall => (2, 3),
            Size::ExtraTall => (2, 4),
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Size::Small => "s",
            Size::Wide => "w",
            Size::Large => "l",
            Size::Tall => "t",
            Size::ExtraTall => "x",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Size::Small => "Small",
            Size::Wide => "Wide",
            Size::Large => "Large",
            Size::Tall => "Tall",
            Size::ExtraTall => "Extra Tall",
        }
    }
    fn parse(s: &str) -> Size {
        match s {
            "w" | "wide" => Size::Wide,
            "l" | "large" => Size::Large,
            "t" | "tall" => Size::Tall,
            "x" | "extratall" | "extra_tall" => Size::ExtraTall,
            _ => Size::Small,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Tile {
    pub kind: String,
    pub origin: Option<(i32, i32)>,
    pub stack: u32,
    pub size: Size,
    /// index into ACCENTS, 0 = the kind's colour
    pub accent: u8,
    /// countdown: its label; weather: the city
    pub text: String,
    /// countdown: "YYYY-MM-DD", or "MM-DD" for every year
    pub date: String,
    /// 新版附加字段随卡片移动，不能按数组下标回填到另一张同类型的卡片。
    pub(crate) extra: Option<Arc<Map<String, Value>>>,
}

impl Tile {
    pub fn new(kind: &str) -> Tile {
        let size = KINDS.iter().find(|k| k.0 == kind).map_or(Size::Small, |k| k.2);
        Tile {
            kind: kind.into(),
            stack: 0,
            origin: None,
            size,
            accent: 0,
            text: String::new(),
            date: String::new(),
            extra: None,
        }
    }

    fn extra_fields(source: &Value) -> Option<Arc<Map<String, Value>>> {
        let mut fields = Map::new();
        for (key, value) in source.as_object()? {
            if !matches!(key.as_str(), "Kind" | "Origin" | "Stack" | "Size" | "Accent" | "Text" | "Date") {
                fields.insert(key.clone(), value.clone());
            }
        }
        (!fields.is_empty()).then(|| Arc::new(fields))
    }

    fn to_value(&self) -> Value {
        let mut value = json!({
            "Kind": self.kind, "Origin": self.origin, "Stack": self.stack,
            "Size": self.size.code(), "Accent": self.accent, "Text": self.text, "Date": self.date
        });
        if let Some(fields) = &self.extra {
            for (key, extra) in fields.iter() {
                value[key] = extra.clone();
            }
        }
        value
    }
    pub fn color(&self) -> (u8, u8, u8) {
        match self.accent as usize {
            0 => default_accent(&self.kind),
            i => ACCENTS[i.min(ACCENTS.len() - 1)],
        }
    }
}

pub const GLASSES: [&str; 6] = ["frosted", "clear", "ice", "dark", "tinted", "vivid"];
pub const GLASS_NAMES: [&str; 6] = ["Frosted", "Clear", "Liquid Glass", "Dark", "Tinted", "Vivid"];
pub const POSITIONS: [&str; 4] = ["top-left", "top-right", "bottom-left", "bottom-right"];
pub const SCALE: (f32, f32) = (0.7, 1.4);
/// 编辑器与新旧配置共用窗口数量上限，避免损坏的旧布局创建大量窗口。
pub(crate) const MAX_TILES: usize = 24;

#[derive(Clone, PartialEq, Debug)]
pub struct WidgetCfg {
    pub tiles: Vec<Tile>,
    pub columns: usize,
    pub scale: f32,
    pub glass: String,
    /// 0..=100: extra frost & dark smoked veil for glass readability (especially Liquid Glass)
    pub glass_opacity: u8,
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
            glass_opacity: 38,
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
    Some((a.first()?.as_i64()?.try_into().ok()?, a.get(1)?.as_i64()?.try_into().ok()?))
}

fn position_of(v: Option<&Value>) -> Option<String> {
    let p = v?.as_str()?;
    (POSITIONS.contains(&p) || p == "custom").then(|| p.to_string())
}

impl WidgetCfg {
    pub fn groups(&self) -> Vec<Vec<usize>> {
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for (i, t) in self.tiles.iter().enumerate() {
            if let Some(g) = groups.iter_mut().find(|g| t.stack != 0 && self.tiles[g[0]].stack == t.stack) {
                g.push(i);
            } else {
                groups.push(vec![i]);
            }
        }
        groups
    }

    pub fn resize_group(&mut self, i: usize, size: Size) {
        let id = self.tiles[i].stack;
        self.tiles[i].size = size;
        if id != 0 {
            for t in &mut self.tiles {
                if t.stack == id {
                    t.size = size;
                }
            }
        }
    }

    pub fn move_group(&mut self, i: usize, pos: (i32, i32)) {
        let id = self.tiles[i].stack;
        self.tiles[i].origin = Some(pos);
        if id != 0 {
            for t in &mut self.tiles {
                if t.stack == id {
                    t.origin = Some(pos);
                }
            }
        }
    }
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
                            extra: Tile::extra_fields(t),
                            origin: offset_of(t.get("Origin")),
                            stack: t["Stack"].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or_default(),
                            size: Size::parse(t.get("Size").and_then(Value::as_str).unwrap_or("s")),
                            accent: (t.get("Accent").and_then(Value::as_u64).unwrap_or(0) as usize)
                                .min(ACCENTS.len() - 1) as u8,
                            text: t.get("Text").and_then(Value::as_str).unwrap_or_default().chars().take(60).collect(),
                            date: t.get("Date").and_then(Value::as_str).unwrap_or_default().chars().take(10).collect(),
                        })
                    })
                    .take(MAX_TILES)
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
            if let Some(op) = w.get("GlassOpacity").and_then(Value::as_u64) {
                c.glass_opacity = op.min(100) as u8;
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
                    .take(MAX_TILES)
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
        // A stack is a single surface, with one size and screen origin.
        for members in c.groups() {
            let first = members[0];
            if members.len() == 1 {
                c.tiles[first].stack = 0;
            }
            for &i in &members[1..] {
                c.tiles[i].size = c.tiles[first].size;
                c.tiles[i].origin = c.tiles[first].origin;
            }
        }
        c
    }

    pub fn load() -> WidgetCfg {
        WidgetCfg::from_config(&crate::config::snapshot().unwrap_or(Value::Null))
    }

    pub fn to_value(&self) -> Value {
        let tiles: Vec<Value> = self.tiles.iter().map(Tile::to_value).collect();
        json!({
            "Tiles": tiles,
            "Columns": self.columns,
            "Scale": (self.scale * 100.0).round() / 100.0,
            "Glass": self.glass,
            "GlassOpacity": self.glass_opacity,
            "Position": self.position,
            "Offset": self.offset.map(|(x, y)| vec![x, y]),
        })
    }

    /// 展示时可跳过不认识的类型或超限部分。保存时严格检查最新的磁盘版本，
    /// 避免一次拖动或修改颜色就把未显示的数据永久删除。
    fn replacement(&self, root: &Value) -> Option<Value> {
        if self.tiles.len() > MAX_TILES {
            return None;
        }
        let invalid_position = |v: Option<&Value>| v.is_some_and(|p| !p.is_null()) && offset_of(v).is_none();
        let mut next = self.to_value();
        if let Some(widgets) = root.get("Widgets").filter(|v| !v.is_null()) {
            let prior = widgets.as_object()?;
            if invalid_position(prior.get("Offset")) {
                return None;
            }
            if let Some(tiles) = prior.get("Tiles") {
                let tiles = tiles.as_array()?;
                if tiles.len() > MAX_TILES
                    || tiles.iter().any(|t| !t["Kind"].as_str().is_some_and(known) || invalid_position(t.get("Origin")))
                {
                    return None;
                }
            }
            let obj = next.as_object_mut()?;
            for (key, value) in prior {
                if !obj.contains_key(key) {
                    obj.insert(key.clone(), value.clone());
                }
            }
        } else if let Some(items) = root.get("WidgetItems").filter(|v| !v.is_null()) {
            if items.as_array()?.len() > MAX_TILES || invalid_position(root.get("WidgetOffset")) {
                return None;
            }
        }
        Some(next)
    }

    /// Write just the "Widgets" object into config.json, leaving the rest as it is on disk.
    #[cfg(test)]
    pub fn save(&self) -> bool {
        save_widgets(|disk| self.replacement(disk))
    }

    /// Where each tile goes, see [`pack`].
    pub fn pack(&self) -> (Vec<(usize, usize, usize, usize)>, usize, usize) {
        pack(&self.tiles.iter().map(|t| t.size).collect::<Vec<_>>(), self.columns)
    }
}

// 编辑器可能跨过其他进程的保存，进程内的 SAVES 只用于通知，不能证明磁盘布局仍是所见版本。
// 单独保存组件区原始字段。比较时保留未识别字段和超出显示上限的内容，不受其他设置变化影响。
#[derive(PartialEq)]
pub(super) struct EditBaseline {
    layout: Value,
    position: Option<Value>,
    offset: Option<Value>,
}

impl EditBaseline {
    fn current(mut widgets: Map<String, Value>) -> Self {
        Self { position: widgets.remove("Position"), offset: widgets.remove("Offset"), layout: Value::Object(widgets) }
    }

    fn read(root: &Value) -> Self {
        if let Some(widgets) = root.get("Widgets").and_then(Value::as_object) {
            return Self::current(widgets.clone());
        }
        // 旧版沿用四槽位。数组与新版对象保持可区分，迁移后旧窗口不得回写。
        Self {
            layout: json!([root.get("WidgetItems")]),
            position: root.get("WidgetPosition").cloned(),
            offset: root.get("WidgetOffset").cloned(),
        }
    }

    pub(super) fn load() -> (WidgetCfg, Self) {
        let root = crate::config::snapshot().unwrap_or(Value::Null);
        (WidgetCfg::from_config(&root), Self::read(&root))
    }

    /// 在写锁内验证磁盘布局未发生外部变更后再应用局部修改，防止右键菜单或删除操作用旧快照覆盖外部新布局。
    pub(super) fn commit(&self, mutate: impl FnOnce(&mut WidgetCfg) -> bool) -> Option<WidgetCfg> {
        let mut committed = None;
        let saved = save_widgets(|root| {
            let latest = Self::read(root);
            if *self != latest {
                return None;
            }
            let mut disk = WidgetCfg::from_config(root);
            if !mutate(&mut disk) {
                return None;
            }
            let next = disk.replacement(root)?;
            committed = Some(disk);
            Some(next)
        });
        if !saved {
            return None;
        }
        committed
    }

    pub(super) fn save(&mut self, draft: &mut WidgetCfg, position_changed: bool) -> bool {
        let mut candidate = draft.clone();
        let mut committed = None;
        let saved = save_widgets(|root| {
            let latest = Self::read(root);
            if self.layout != latest.layout || (position_changed && *self != latest) {
                return None;
            }
            // 没在编辑器里选角落时，仍让桌面拖动决定位置。读取和写回必须在同一事务内。
            if !position_changed {
                let disk = WidgetCfg::from_config(root);
                candidate.position = disk.position;
                candidate.offset = disk.offset;
            }
            let next = candidate.replacement(root)?;
            committed = Some(Self::current(next.as_object()?.clone()));
            Some(next)
        });
        if !saved {
            return false;
        }
        let Some(baseline) = committed else {
            return false;
        };
        *self = baseline;
        *draft = candidate;
        true
    }
}

/// 桌面拖动保存：在配置写锁内验证磁盘对应卡片未被外部替换或移动后再更新位置。
pub(super) fn save_drag_position(
    index: usize,
    expected_kind: &str,
    expected_origin: Option<(i32, i32)>,
    new_pos: (i32, i32),
) -> bool {
    save_widgets(|root| {
        let mut disk = WidgetCfg::from_config(root);
        let Some(tile) = disk.tiles.get(index) else {
            return None;
        };
        if tile.kind != expected_kind || tile.origin != expected_origin {
            return None;
        }
        disk.move_group(index, new_pos);
        disk.replacement(root)
    })
}

fn save_widgets(update: impl FnOnce(&Value) -> Option<Value>) -> bool {
    // 写入失败时保留其他编辑窗口中的草稿，不能广播一次虚假的保存。
    if !crate::config::update_key("Widgets", update) {
        return false;
    }
    SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    true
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
    fn oversized_layouts_remain_recoverable_and_offsets_do_not_wrap() {
        for source in [
            json!({"WidgetItems":vec!["calendar"; MAX_TILES + 1]}),
            json!({"Widgets":{"Tiles":vec![json!({"Kind":"clock"}); MAX_TILES + 1]}}),
        ] {
            let visible = WidgetCfg::from_config(&source);
            assert_eq!(visible.tiles.len(), MAX_TILES);
            assert!(visible.replacement(&source).is_none());
        }
        let broken = json!({"Widgets":{"Position":"custom","Offset":[4294967312_i64,-3],
            "Tiles":[{"Kind":"date","Origin":[8,-2147483649_i64]}]}});
        let cfg = WidgetCfg::from_config(&broken);
        assert_eq!(cfg.position, "top-right");
        assert_eq!(cfg.tiles[0].origin, None);
        assert!(cfg.replacement(&broken).is_none());
        let newer = json!({"Widgets":{"Tiles":[{"Kind":"future"}]}});
        assert!(cfg.replacement(&newer).is_none());
        let valid = json!({"Widgets":{"Tiles":[],"Future":{"v":42}}});
        assert_eq!(cfg.replacement(&valid).unwrap()["Future"]["v"], 42);
    }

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
    fn tile_extensions_follow_their_card_and_old_layouts_remain_editable() {
        let old = json!({"Widgets":{"Tiles":[
            {"Kind":"date","Size":"s","Accent":0,"Text":"","Date":"","Future":{"id":1}},
            {"Kind":"date","Size":"s","Accent":0,"Text":"","Date":"","Future":{"id":2}}
        ],"Columns":2,"Offset":null}});
        let mut cfg = WidgetCfg::from_config(&old);
        cfg.tiles.swap(0, 1);
        cfg.tiles[0].accent = 2;
        cfg.tiles.push(Tile::new("date"));
        let saved = cfg.replacement(&old).unwrap();
        assert_eq!(saved["Tiles"][0]["Future"]["id"], 2);
        assert_eq!(saved["Tiles"][0]["Accent"], 2);
        assert_eq!(saved["Tiles"][1]["Future"]["id"], 1);
        assert!(saved["Tiles"][2].get("Future").is_none());
        assert_eq!(WidgetCfg::from_config(&json!({"Widgets":saved})), cfg);
    }

    #[test]
    fn migrates_old_slots_and_round_trips() {
        let old =
            json!({ "WidgetItems": ["digital_clock", "none", "calendar", "battery"], "WidgetPosition": "bottom-left" });
        let c = WidgetCfg::from_config(&old);
        assert!(c.replacement(&old).is_some());
        assert_eq!(
            c.tiles.iter().map(|t| t.kind.as_str()).collect::<Vec<_>>(),
            vec!["digital_clock", "date", "battery"]
        );
        assert_eq!(c.position, "bottom-left");
        let mut c2 = c.clone();
        c2.tiles.push(Tile {
            origin: Some((-440, 205)),
            size: Size::Wide,
            accent: 3,
            text: "Trip".into(),
            date: "2027-03-01".into(),
            ..Tile::new("countdown")
        });
        c2.columns = 3;
        c2.scale = 1.2;
        c2.glass = "tinted".into();
        let back = WidgetCfg::from_config(&json!({ "Widgets": c2.to_value() }));
        assert_eq!(back, c2);
        // nothing saved at all: the default
        assert_eq!(WidgetCfg::from_config(&Value::Null), WidgetCfg::default());
        // unknown kinds are dropped, numbers clamped
        let odd = WidgetCfg::from_config(
            &json!({ "Widgets": { "Tiles": [{ "Kind": "bogus" }, { "Kind": "notes", "Size": "l", "Accent": 99 }], "Columns": 9, "Scale": 5.0 } }),
        );
        assert_eq!(odd.tiles.len(), 1);
        assert_eq!(odd.tiles[0].size, Size::Large);
        assert_eq!(odd.tiles[0].accent as usize, ACCENTS.len() - 1);
        assert_eq!((odd.columns, odd.scale), (4, SCALE.1));
    }
}
