# Dock 主栏（dock）

遵循[仓库开发约定](../../AGENTS.md)。本区负责每块显示器上的 Dock 实例：布局、放大波形、悬停/点击/拖动、图标成品缓存、AppBar 预留、隐藏/避让与菜单触发。应用枚举归 `windowing::shell`，实际窗口切换/最小化动画归 `windowing`/`animation`，主配置持久化归 `config`，快捷轮盘归[quick](quick/AGENTS.md)。

## 核心文件与入口

| 文件 | 职责与关键入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `Dock`、`DockEv`、`Act`、`try_create_window`、`create_window`、`running_identity`、`primary_screen`、`confirm_exit`、`set_close_confirmation`、`confirm_close_all` |
| [events.rs](events.rs) | `library_start`、`on_foreground`、`handle`；消费 `DockEv`，其中 `CancelPress` 必须检查 `!platform::capture::owns_capture(self.hwnd)` 防连击吞点击 |
| [frame.rs](frame.rs) / [motion.rs](motion.rs) | `frame` 每帧推进放大波形、拖动回弹、启动跳跃与悬停状态 |
| [layout.rs](layout.rs) / [paint.rs](paint.rs) | `pour`、`stage_inset` 坐标转换与托板/图标/徽章/控件分层合成 |
| [controls.rs](controls.rs) | 底部 Dock 内建控制区（音乐、状态条等），布局与命中共用 DIP 矩形 |
| [pointer.rs](pointer.rs) | 按下、拖动、释放与命中（`aim_apps`）；统一经 `platform::capture::{try_capture, release_if_owned}` 管理捕获 |
| [applications.rs](applications.rs) / [groups.rs](groups.rs) / [activation.rs](activation.rs) / [window_cycle.rs](window_cycle.rs) | 合并固定项/运行窗口/最近使用、进程分组、`icon_rect_for`、`insert_pins`/`unpin_spec`/`pin` 及应用内窗口轮换 |
| [attention.rs](attention.rs) / [menus.rs](menus.rs) | 未读/提醒状态合并与系统、应用、下载、外设菜单 |
| [glass.rs](glass.rs) / [icon_cache.rs](icon_cache.rs) / [shell_tiles.rs](shell_tiles.rs) | 壁纸失效调度（`check_wallpaper`）、UI 线程独占图标缓存（`release_unused_icons`）与回收站/下载磁贴缓存 |
| [reservation.rs](reservation.rs) / [visibility.rs](visibility.rs) / [preferences.rs](preferences.rs) / [profile.rs](profile.rs) | AppBar 预留（`shell_restarted`、`ensure_reservation`、`place_on`、`apply_display`）、自动隐藏与全屏避让（`peek`、`set_fullscreen`）、设置增量与分屏配置档（`display-profiles.json`） |

## 状态所有者与允许依赖

- 每块屏幕的 `Dock` 由 `runtime::App` 独占；UI 线程持有 `icon_cache` 与 `TRACKING`/`PRIMARY_HWND`/`SHELLHOOK`/`CONFIRM_CLOSE` 等局部状态。`shell_tiles::CACHE` 仅按尺寸共享磁贴结果。
- 允许依赖 `config`、`pins`、`platform`、`windowing`（`shell`/`taskbar`/`fan`/`picker`/`overview`）、`rendering`（`gfx`/`backdrop`）、`animation`（`genie`/`desktop_slide`/`snow`/`dock_snow`）、`icons`、`input::dropfiles`、`flyout`、`menubar`、`widgets::widget_data`、`integrations`、`launcher` 与 `i18n`。

## 资源生命周期、风险与跨区规则

1. **鼠标捕获**：严禁裸调 `SetCapture`/`ReleaseCapture`，必须通过 `platform::capture` 检查归属并在 `try_capture` 失败时清理 `pressed`/`control_press`。
2. **显示与 AppBar**：热插拔、DPI 或 Explorer 重启时须经 `reservation` 重建 AppBar 并清理旧预留；`profile.rs` 更新 `display-profiles.json` 必须保留未知字段，不得截断未来格式。
3. **高冲突文件**：`mod.rs`、`events.rs`、`controls.rs`、`paint.rs`。新增跨区命令先扩充 `DockEv`/`Act` 并由 `runtime` 集成。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- dock::
```

`dock::display_tests::*`、`dock::item_identity_tests::{drag_regions_live,paint_alias_live}`、`dock::controls::*snapshot*`、`dock::mod::*preview*` 等为 `#[ignore]` 原生/截图测试，仅在隔离桌面逐项执行。
