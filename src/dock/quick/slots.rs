//! 快捷应用轮盘槽位校验、图标恢复、编辑交互与弹窗选择。

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::editor::{self, Edit};
#[cfg(test)]
use super::gfx;
use super::{disable, install, label, tr, Dock, Item, KEYS, STATE};
use crate::{shell, stage};

pub(super) use crate::config::quick::valid_spec as valid;

pub(super) fn assign(slots: &mut [String; 8], i: usize, s: String) {
    if !s.is_empty() {
        if let Some(j) = slots.iter().position(|t| shell::eq_ic(t, &s)) {
            slots.swap(i, j);
            return;
        }
    }
    slots[i] = s;
}

fn popup(h: HWND, at: (i32, i32), options: &[String], selected: Option<usize>) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (i, text) in options.iter().enumerate() {
            let label = shell::wide(&text.replace('&', "&&"));
            let flags = if Some(i) == selected { MF_STRING | MF_CHECKED } else { MF_STRING };
            if AppendMenuW(menu, flags, i + 1, PCWSTR(label.as_ptr())).is_err() {
                let _ = DestroyMenu(menu);
                return None;
            }
        }
        let n = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, at.0, at.1, 0, h, None).0;
        let _ = DestroyMenu(menu);
        (n as usize).checked_sub(1).filter(|i| *i < options.len())
    }
}
fn message(h: HWND, s: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(h, PCWSTR(shell::wide(s).as_ptr()), w!("Quick Switcher"), style) }
}
pub fn stage_blocked(h: HWND) {
    message(
        h,
        tr("Turn off Quick Switcher in Dock settings first.", "请先在「程序坞 → 快捷应用轮盘」将触发方式设为关闭。"),
        MB_OK,
    );
}
pub(super) fn conflict(h: HWND) {
    message(
        h,
        tr("Trigger unavailable. Choose another shortcut.", "触发键已被占用或不可用，请换一个。"),
        MB_OK | MB_ICONWARNING,
    );
}

pub fn editor_slots(d: &mut Dock) -> editor::Editor {
    let mut editor = editor_apps(d);
    editor.tap = d.cfg.quick.tap;
    editor
}
// A deleted desktop link is not a durable app identity. Only recover an
// exact, unambiguous packaged app; never guess an executable from a title.
fn registered_target<'a>(title: &str, apps: &'a [(String, String)]) -> Option<&'a str> {
    let mut matches = apps.iter().filter(|(name, _)| shell::eq_ic(name, title));
    let spec = matches.next()?.1.as_str();
    let id = spec.strip_prefix("shell:AppsFolder\\")?;
    let (package, app) = id.split_once('!')?;
    (package.contains('_')
        && !app.is_empty()
        && !id.contains(['\\', '/', ':'])
        && valid(spec)
        && matches.all(|(_, other)| shell::eq_ic(spec, other)))
    .then_some(spec)
}

#[derive(Default)]
pub(super) struct SlotIcons(Option<Vec<(String, String)>>);
impl SlotIcons {
    pub(super) fn item(&mut self, dock: &mut Dock, spec: &str) -> Item {
        let path = std::path::Path::new(spec);
        if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk")) {
            return dock.pinned_item(spec);
        }
        let title = path.file_stem().and_then(|n| n.to_str()).unwrap_or("");
        if matches!(path.try_exists(), Ok(false)) && !title.is_empty() {
            let apps = self.0.get_or_insert_with(crate::launchpad::registered_apps);
            if let Some(target) = registered_target(title, apps) {
                return dock.pinned_item(target);
            }
        }
        let mut item = dock.pinned_item(spec);
        if item.name.is_empty() || item.name == spec {
            item.name = title.to_owned();
        }
        // Prefer the target's own artwork but keep the link and its arguments for launch.
        let source =
            item.aumid.as_ref().filter(|id| id.contains('!')).map(|id| format!("shell:AppsFolder\\{id}")).or_else(
                || {
                    item.exe.clone().filter(|e| {
                        e.to_ascii_lowercase().ends_with(".exe") && !e.to_ascii_lowercase().ends_with("\\explorer.exe")
                    })
                },
            );
        if let Some(src) = source {
            if let Some(icon) = dock.app_icon(&item.key, &src, item.exe.as_deref()) {
                item.icon = Some(icon);
            }
        }
        item
    }
}

#[test]
fn slot_recovery_is_exact_and_unique() {
    let mut apps = vec![("画图".into(), r"shell:AppsFolder\Example_123!App".into())];
    assert_eq!(registered_target("画图", &apps), Some(apps[0].1.as_str()));
    assert_eq!(registered_target("画", &apps), None);
    apps.push(("画图".into(), r"shell:AppsFolder\Other_456!App".into()));
    assert_eq!(registered_target("画图", &apps), None);
    apps.truncate(1);
    apps[0].1 = r"shell:AppsFolder\C:\unknown.exe".into();
    assert_eq!(registered_target("画图", &apps), None);
}

#[test]
#[ignore = "requires Windows Paint installed"]
fn missing_paint_icon() {
    unsafe {
        use windows::Win32::System::Com::*;
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let mut d = Dock::new(HWND::default(), crate::config::Config::default(), crate::display::Display::primary());
    let apps = crate::launchpad::registered_apps();
    let (name, spec) = apps
        .iter()
        .find(|(_, s)| s.eq_ignore_ascii_case(r"shell:AppsFolder\Microsoft.Paint_8wekyb3d8bbwe!App"))
        .unwrap();
    let link = std::env::temp_dir().join("missing-fixture").join(format!("{name}.lnk"));
    let item = SlotIcons::default().item(&mut d, link.to_str().unwrap());
    assert_eq!(item.launch.as_ref(), Some(spec));
    let pm = item.icon.unwrap();
    assert!(pm.data().chunks_exact(4).any(|p| p[3] > 128));
    assert!(gfx::save_png("target/paint-slot.png", pm.width(), pm.height(), pm.data()));
}

fn editor_apps(d: &mut Dock) -> editor::Editor {
    let mut prefs = d.cfg.quick.clone();
    if let Some(ready) = STATE.with(|state| {
        let guard = state.borrow();
        let wheel = guard.as_ref()?;
        Some(editor::Editor::new(wheel.indices.map(|index| {
            let item = wheel.pins.get(index?)?;
            Some((item.name.clone(), item.icon.clone()))
        })))
    }) {
        return ready;
    }
    let apps = prefs.seed(&d.cfg.pinned);
    let mut icons = SlotIcons::default();
    editor::Editor::new(std::array::from_fn(|i| {
        if !valid(&apps[i]) {
            return None;
        }
        let item = icons.item(d, &apps[i]);
        Some((item.name, item.icon))
    }))
}

pub fn edit(d: &mut Dock, op: Edit, h: HWND, at: (i32, i32)) {
    let mut prefs = d.cfg.quick.clone();
    let slots = prefs.seed(&d.cfg.pinned);
    match op {
        Edit::Open => return,
        Edit::Tap => {
            d.cfg.quick.tap = !d.cfg.quick.tap;
            STATE.with(|s| {
                if let Some(w) = s.borrow_mut().as_mut() {
                    w.tap = d.cfg.quick.tap;
                }
            });
            d.persist();
            return;
        }
        Edit::Move(a, b) => {
            if a >= 8 || b >= 8 || a == b || slots[a].is_empty() {
                return;
            }
            slots.swap(a, b);
        }
        Edit::Set(i, s) => {
            if i >= 8 || (!s.is_empty() && (!valid(&s) || !std::path::Path::new(&s).is_file())) {
                return;
            }
            assign(slots, i, s);
        }
        Edit::Trigger => {
            let opts: Vec<_> = (0..KEYS.len()).map(|i| crate::i18n::t(label(i as u8)).to_owned()).collect();
            let Some(n) = popup(h, at, &opts, Some(prefs.trigger as usize)) else {
                return;
            };
            if n == 0 {
                disable(d);
                return;
            }
            prefs.trigger = n as u8;
        }
        Edit::Pick(i) => {
            if i >= 8 {
                return;
            }
            let mut choices =
                vec![tr("Clear slot", "清空此方向").to_string(), tr("Browse for app…", "选择程序…").to_string()];
            let mut specs = Vec::new();
            for it in &d.items {
                if let Some(s) = it.launch.as_ref().filter(|s| valid(s)) {
                    if !specs.contains(s) {
                        specs.push(s.clone());
                        choices.push(it.name.clone());
                    }
                }
            }
            for s in &d.cfg.pinned {
                if valid(s) && !specs.contains(s) {
                    specs.push(s.clone());
                    choices.push(shell::display_name(s).unwrap_or_else(|| s.clone()));
                }
            }
            let Some(j) = popup(h, at, &choices, specs.iter().position(|s| s == &slots[i]).map(|n| n + 2)) else {
                return;
            };
            let target = match j {
                0 => String::new(),
                1 => {
                    let Some(s) = pick(h).filter(|s| valid(s)) else {
                        return;
                    };
                    s
                }
                _ => specs[j - 2].clone(),
            };
            assign(slots, i, target);
        }
    }
    if prefs.trigger != 0 {
        if stage::enabled()
            && message(
                h,
                tr("Turn off Stage Manager and enable Quick Switcher?", "关闭台前调度并开启快捷应用轮盘？"),
                MB_YESNO | MB_DEFBUTTON2,
            ) != IDYES
        {
            return;
        }
        if !install(d, &prefs) {
            conflict(h);
            return;
        }
        if stage::enabled() {
            stage::off();
        }
        d.cfg.quick_chosen();
        d.cfg.stage_manager = false;
    }
    d.cfg.quick = prefs;
    d.persist();
}
fn pick(h: HWND) -> Option<String> {
    use windows::Win32::{
        System::Com::*,
        UI::Shell::{Common::COMDLG_FILTERSPEC, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH},
    };
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dlg.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Apps"), pszSpec: w!("*.exe;*.lnk") }]).ok()?;
        dlg.Show(h).ok()?;
        let ptr = dlg.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = ptr.to_string().ok();
        CoTaskMemFree(Some(ptr.0.cast()));
        s
    }
}
