//! Windows 原生入口。进程生命周期和消息分发由 runtime 管理。

#![windows_subsystem = "windows"]
// 配置序列化仍保留与旧版一致的全部字段。
#![recursion_limit = "256"]

mod animation;
mod config;
mod diagnostics;
mod dock;
mod editor;
mod flyout;
mod i18n;
mod icons;
mod input;
mod integrations;
mod launcher;
mod menubar;
mod pins;
mod platform;
mod rendering;
mod runtime;
mod settings;
mod stage;
mod switcher;
mod tray;
mod update;
mod widgets;
mod windowing;

// 迁移期间原调用方仍可经 crate 根访问。新增接口直接从所属区域引入。
use animation::{desktop_slide, dock_snow, genie, genie_gpu, snow};
use diagnostics::{hang, support};
use editor::notes;
use flyout::{badges, menu};
use icons::{icon_adjustments, tile};
use input::{dropfiles, winkey};
use integrations::{ai_usage, app_alias, claude_oauth, music, qq, wechat};
use launcher::{apps, launchpad, spotlight};
use menubar::{fly_ai, fly_battery, fly_cal, fly_cc, fly_wifi};
use platform::{compat, display, power, sysctl, wireless};
use rendering::{backdrop, gfx};
use settings::fly_settings;
use tray::fly_tray;
use widgets::{fly_widgets, widget_cfg, widget_data};
use windowing::{fan, overview, picker, shell, spaces, taskbar};

#[cfg(test)]
use runtime::EVENTS;
use runtime::{class_of, desktop_raised, ensure_no_activate, is_desktop, push, system_desktop, toggle_desktop, Ev};

fn main() {
    runtime::run();
}
