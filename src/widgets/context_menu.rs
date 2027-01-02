//! 右键菜单内容、叠放和布局操作。弹出期间的 HWND 与版本检查由窗口过程负责。
use super::{each, preserve_positions, reload, Size, WidgetCfg, Widgets};
use crate::menu::Entry;

impl Widgets {
    pub(super) fn build_context_menu(cfg: &WidgetCfg, i: usize, page: WidgetMenu) -> (Vec<Entry>, Vec<Option<Act>>) {
        let mut entries = Vec::new();
        let mut acts = Vec::new();
        let mut add = |e: Entry, a: Option<Act>| {
            entries.push(e);
            acts.push(a);
        };
        let n = cfg.tiles.len();
        if let Some(tile) = cfg.tiles.get(i) {
            let zh = crate::i18n::lang() == crate::i18n::Lang::ZhCn;
            let label = |cn: &str, en: &str| Entry::named(if zh { cn } else { en });
            if matches!(page, WidgetMenu::Root) {
                if tile.kind == "notes" {
                    add(Entry::item("Edit Note").symbol("\u{E70F}"), Some(Act::EditNote));
                    add(Entry::item("Copy All").symbol("\u{E8C8}"), Some(Act::CopyNote));
                    add(Entry::item("Clear Note…").symbol("\u{E75C}"), Some(Act::ClearNote));
                    add(Entry::Sep, None);
                }
                if tile.kind == "stocks" {
                    add(label("编辑自选股…", "Edit Watchlist…").symbol("\u{E70F}"), Some(Act::EditStocks));
                    add(Entry::Sep, None);
                }
                add(label("编辑小组件", "Edit Widget").symbol("\u{E70F}"), Some(Act::Edit(i)));
                add(label("调整大小", "Resize").symbol("\u{E740}").gesture("›"), Some(Act::Page(WidgetMenu::Size)));
                add(
                    label("更多选项", "More Options").symbol("\u{E712}").gesture("›"),
                    Some(Act::Page(WidgetMenu::More)),
                );
                add(Entry::Sep, None);
                add(label("删除小组件", "Delete Widget").delete_button(), Some(Act::Remove(i)));
                return (entries, acts);
            }
            add(label("返回", "Back").gesture("‹"), Some(Act::Page(WidgetMenu::Root)));
            add(Entry::Sep, None);
            if matches!(page, WidgetMenu::Size) {
                for sz in Size::ALL {
                    add(Entry::item(sz.name()).checked(tile.size == sz), Some(Act::Size(i, sz)));
                }
                return (entries, acts);
            }
            if tile.stack != 0 {
                add(Entry::item("移出叠放"), Some(Act::Detach(i)));
            } else {
                for group in cfg.groups() {
                    let j = group[0];
                    if j != i && cfg.tiles[j].size == tile.size {
                        let label = crate::widget_cfg::kind_name(&cfg.tiles[j].kind);
                        add(
                            Entry::item(format!("叠放到 {} · {}", crate::i18n::t(label), j + 1)),
                            Some(Act::Stack(i, j)),
                        );
                    }
                }
            }
            add(Entry::item("Move Earlier").enabled(i > 0), (i > 0).then_some(Act::Move(i, -1)));
            add(Entry::item("Move Later").enabled(i + 1 < n), (i + 1 < n).then_some(Act::Move(i, 1)));
        } else {
            return (entries, acts);
        }
        add(Entry::Sep, None);

        for (p, name) in crate::widget_cfg::POSITIONS.iter().zip([
            "Snap: Top Left",
            "Snap: Top Right",
            "Snap: Bottom Left",
            "Snap: Bottom Right",
        ]) {
            add(Entry::item(name), Some(Act::SetPos(i, p)));
        }
        add(Entry::Sep, None);
        add(Entry::item("Reset Widgets Layout"), Some(Act::Reset));
        add(Entry::item("Dock Settings…"), Some(Act::OpenSettings));
        (entries, acts)
    }

    pub(super) fn apply_act(mut cfg: WidgetCfg, baseline: crate::widget_cfg::EditBaseline, act: Act) -> bool {
        if matches!(act, Act::SetPos(i, _) | Act::Remove(i) | Act::Size(i, _) if i >= cfg.tiles.len()) {
            return false;
        }
        let frozen = match act {
            Act::EditNote => {
                crate::notes::open();
                return false;
            }
            Act::EditStocks => {
                crate::widget_data::edit_file(&crate::widget_data::stocks_path(), crate::widget_data::stocks_header());
                return false;
            }
            Act::CopyNote => return false, // handled by the menu with its clipboard owner
            Act::ClearNote => {
                crate::notes::clear();
                return false;
            }
            Act::Page(_) => return false,
            Act::Edit(i) => {
                crate::push(crate::Ev::Settings(crate::fly_settings::Change::EditWidgets(i)));
                return false;
            }
            Act::OpenSettings => {
                crate::push(crate::Ev::Settings(crate::fly_settings::Change::Open));
                return false;
            }
            // 在配置写锁外先采集当前桌面卡片位置，避免持锁期间访问 UI 线程状态。
            Act::Stack(..) | Act::Remove(_) => {
                preserve_positions(&mut cfg);
                Some(cfg.tiles.iter().map(|t| t.origin).collect::<Vec<_>>())
            }
            _ => None,
        };
        let target_pos = match act {
            Act::SetPos(i, p) => {
                let mut pos = None;
                each(|w| {
                    if w.index == i {
                        pos = Some(w.corner_origin(p));
                    }
                });
                pos
            }
            _ => None,
        };
        let saved = baseline.commit(|disk| {
            match act {
                Act::Size(i, sz) => {
                    if i >= disk.tiles.len() {
                        return false;
                    }
                    disk.resize_group(i, sz);
                }
                Act::Stack(i, j) => {
                    if i >= disk.tiles.len()
                        || j >= disk.tiles.len()
                        || i == j
                        || disk.tiles[i].size != disk.tiles[j].size
                    {
                        return false;
                    }
                    if let Some(origins) = &frozen {
                        for (tile, origin) in disk.tiles.iter_mut().zip(origins) {
                            if origin.is_some() {
                                tile.origin = *origin;
                            }
                        }
                    }
                    let id = if disk.tiles[j].stack != 0 {
                        disk.tiles[j].stack
                    } else {
                        (1..=u32::MAX).find(|&n| disk.tiles.iter().all(|t| t.stack != n)).unwrap_or(1)
                    };
                    disk.tiles[j].stack = id;
                    disk.tiles[i].stack = id;
                    disk.tiles[i].origin = disk.tiles[j].origin;
                    disk.move_group(j, disk.tiles[j].origin.unwrap_or_default());
                }
                Act::Detach(i) => {
                    if i >= disk.tiles.len() {
                        return false;
                    }
                    disk.tiles[i].stack = 0;
                    disk.tiles[i].origin =
                        disk.tiles[i].origin.map(|(x, y)| (x.saturating_add(40), y.saturating_add(40)));
                }
                Act::Move(i, by) => {
                    let j = i as isize + by;
                    if j < 0 || i >= disk.tiles.len() || (j as usize) >= disk.tiles.len() {
                        return false;
                    }
                    disk.tiles.swap(i, j as usize);
                }
                Act::Remove(i) => {
                    if i >= disk.tiles.len() {
                        return false;
                    }
                    if let Some(origins) = &frozen {
                        for (tile, origin) in disk.tiles.iter_mut().zip(origins) {
                            if origin.is_some() {
                                tile.origin = *origin;
                            }
                        }
                    }
                    disk.tiles.remove(i);
                }
                Act::SetPos(i, _) => {
                    let (Some(pos), true) = (target_pos, i < disk.tiles.len()) else {
                        return false;
                    };
                    disk.move_group(i, pos);
                }
                Act::Reset => {
                    disk.offset = None;
                    disk.position = "top-left".into();
                    for t in &mut disk.tiles {
                        t.origin = None;
                        t.stack = 0;
                    }
                }
                _ => return false,
            }
            true
        });
        let Some(saved) = saved else {
            return false;
        };
        reload();
        if saved.tiles.is_empty() {
            // nothing left to right-click: show the editor so one can be added back
            crate::push(crate::Ev::Settings(crate::fly_settings::Change::EditWidgets(usize::MAX)));
        }
        true
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum WidgetMenu {
    Root,
    Size,
    More,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Act {
    EditNote,
    EditStocks,
    CopyNote,
    ClearNote,
    Page(WidgetMenu),
    Stack(usize, usize),
    Detach(usize),
    Size(usize, Size),
    Move(usize, isize),
    Remove(usize),
    Edit(usize),
    SetPos(usize, &'static str),
    Reset,
    OpenSettings,
}
