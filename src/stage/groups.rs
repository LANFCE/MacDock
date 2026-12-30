//! 窗口枚举、显式拆组与跨应用分组。保持 Rail 为每屏窗口列表和暂离成员的唯一所有者。
use super::{contains, eligible, height, width, Entry, Id, Rail};
use crate::shell;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect, IsIconic, WINDOWPLACEMENT};

pub(super) type Group = Vec<Entry>;
// 即使代表窗口和顺序相同，标题、画面尺寸和组内数量仍会影响侧栏卡片。
pub(super) fn reconcile(groups: &mut Vec<Group>, mut list: Vec<Entry>) -> bool {
    let mut changed = false;
    for group in groups.iter_mut() {
        group.retain_mut(|e| {
            let Some(i) = list.iter().position(|a| a.id == e.id) else {
                changed = true;
                return false;
            };
            let mut fresh = list.remove(i);
            changed |= e.title != fresh.title
                || width(e.bounds) != width(fresh.bounds)
                || height(e.bounds) != height(fresh.bounds);
            fresh.layout = e.layout;
            *e = fresh;
            true
        });
    }
    groups.retain(|g| !g.is_empty());
    // Only attach new members. Explicit splits and mixed-app groups survive scans.
    changed |= !list.is_empty();
    for e in list {
        if let Some(group) = groups.iter_mut().find(|g| g.iter().any(|v| v.app == e.app)) {
            group.push(e);
        } else {
            groups.push(vec![e]);
        }
    }
    changed
}
pub(super) fn select(groups: &mut Vec<Group>, id: Id, join: bool) -> bool {
    let Some(i) = groups.iter().position(|g| g.iter().any(|e| e.id == id)) else { return false };
    let mut g = groups.remove(i);
    let j = g.iter().position(|e| e.id == id).unwrap();
    g.rotate_left(j);
    if join && i != 0 {
        g.append(&mut groups[0]);
        groups[0] = g;
    } else {
        groups.insert(0, g);
    }
    true
}
pub(super) fn split(groups: &mut Vec<Group>, id: Id) -> bool {
    for g in groups.iter_mut() {
        if g.len() < 2 {
            continue;
        }
        if let Some(i) = g.iter().position(|e| e.id == id) {
            let moved = g.remove(i);
            groups.insert(1, vec![moved]);
            return true;
        }
    }
    false
}

// The shell omits cloaked windows and may briefly omit disabled or
// untitled ones. Keep only the placement and group identity while our
// per-window parking mark survives. No retained DWM surface or screenshot.
pub(super) struct Absent {
    pub(super) id: Id,
    pub(super) bounds: RECT,
    pub(super) layout: Option<WINDOWPLACEMENT>,
    pub(super) peer: Option<Id>,
}

impl Rail {
    pub(super) fn scan(&mut self) {
        if self.pending().is_some() {
            return;
        }
        let apps = self.shell.app_windows();
        self.update_entries(apps);
    }
    pub(super) fn update_entries(&mut self, apps: Vec<shell::AppWindow>) {
        self.prune_restores();
        self.absent.retain(|e| e.id.marked());
        let mut found = Vec::new();
        for a in apps {
            let id = Id(a.hwnd, a.pid);
            let mut bounds = RECT::default();
            unsafe {
                if !eligible(a.hwnd) {
                    continue;
                }
                if IsIconic(a.hwnd).as_bool() {
                    if !id.marked() && !self.restoring.iter().any(|v| v.0 == id) {
                        continue;
                    }
                    let Some(saved) = self
                        .groups
                        .iter()
                        .flatten()
                        .find(|e| e.id == id)
                        .map(|e| e.bounds)
                        .or_else(|| self.absent.iter().find(|e| e.id == id).map(|e| e.bounds))
                    else {
                        continue;
                    };
                    bounds = saved;
                } else if GetWindowRect(a.hwnd, &mut bounds).is_err() {
                    continue;
                }
            }
            let center = POINT { x: bounds.left + width(bounds) / 2, y: bounds.top + height(bounds) / 2 };
            if width(bounds) < 90 || height(bounds) < 60 || !contains(self.screen, center) {
                continue;
            }
            found.push(Entry { id, bounds, app: crate::dock::running_identity(&a), layout: None, title: a.title });
        }
        for g in &self.groups {
            for e in g {
                if !found.iter().any(|a| a.id == e.id) && e.id.marked() {
                    self.absent.push(Absent {
                        id: e.id,
                        bounds: e.bounds,
                        layout: e.layout,
                        peer: g.iter().find(|a| a.id != e.id).map(|a| a.id),
                    });
                }
            }
        }
        self.sync_groups(found);
        let fg = unsafe { GetForegroundWindow() };
        if let Some(id) = self.groups.iter().flatten().find(|e| e.id.0 == fg).map(|e| e.id) {
            select(&mut self.groups, id, false);
        }
    }

    pub(super) fn sync_groups(&mut self, found: Vec<Entry>) {
        // 返回的窗口要先回到原组。此时即便后续比对完全相同，徽章上的数量也已改变。
        self.absent.retain(|saved| {
            let Some(fresh) = found.iter().find(|a| a.id == saved.id) else { return true };
            let mut prior = fresh.clone();
            prior.layout = saved.layout;
            if let Some(g) = self.groups.iter_mut().find(|g| g.iter().any(|a| Some(a.id) == saved.peer)) {
                g.push(prior);
            } else {
                self.groups.push(vec![prior]);
            }
            self.sidebar_dirty = true;
            false
        });
        self.sidebar_dirty |= reconcile(&mut self.groups, found);
    }
}
