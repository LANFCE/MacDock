# 浮窗框架、菜单与输入法桥（flyout）

遵循[仓库开发约定](../../AGENTS.md)。本区负责浮窗/设置窗口宿主生命周期、即时绘制 UI 与命中测试、模态弹出菜单、输入法内联合成桥（IMM）、通知中心角标与缩放动画。具体面板业务内容由各所属区域（`menubar`/`launcher`/`widgets`/`settings`/`tray`）通过 `Content` 委托。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `MARGIN`/`ACCENT`/`WM_FLY_DATA`/`GLASS_R`、`FlyEv`、`Content`/`Ui`、`Flyout`（`open`/`above_dock` 均返回 `Option<Flyout>`、`close`/`shutdown`/`active_origin`/`inherit_origin`/`restore_focus`）、`finish_exit`/`exiting`/`exit_frame`、`set_motion`/`motion`、`release_closed_panels`/`forget_backdrop` |
| [menu.rs](menu.rs) | 模态弹出菜单：`Entry`、`Anchor`、`MenuResult`、`BarSession`、`popup`/`apps_popup`/`bar_popup`、`fit_height` |
| [ime.rs](ime.rs) | 三大搜索框（Apps/Launchpad/Spotlight）内联 IME 桥：`attach`/`detach`/`append`/`inline`/`caret`（不触碰密码框） |
| [badges.rs](badges.rs) | 通知未读角标与通知中心：`from_title`、`toasts`、`Center`、`Seen`（`now_filetime`/`load`/`at`/`mark`） |
| [zoom.rs](zoom.rs) | 亚像素缩放合成与无损回退 |

## 状态所有者与允许依赖

- UI 线程 `thread_local!` 持有 `EXIT`、`PANEL_CLOSED`、`LAST_COMPACT`、`SCALED`、`menu::STATE`；跨线程缓存仅限 `BACKDROP`/`SEED` 与 `MOTION`。
- 允许依赖 `platform`（`capture`/`display`/`com`/`report_error`）、`rendering`（`gfx`/`backdrop`）、`windowing::shell`、`menubar::Extra`、`dock`、`animation::genie`、`launcher::launchpad`、`tray::fly_tray`、`config`、`i18n` 与 `runtime::{Ev, EVENTS, push, ensure_no_activate}`。

## 资源生命周期、风险与跨区规则

1. **窗口创建与关闭**：`create_window` 返回 `windows::core::Result<HWND>`，`open`/`above_dock` 返回 `Option<Flyout>`。`close_panel` 须先 `release_if_owned`、停 `TIMER_TRAY_MENU`/`PANEL_TIMER`、`ime::detach`、调用一次 `content.closing()`，再同步或淡出销毁窗口。
2. **已知高风险项（Phase 1 审计）**：
   - `menu.rs::register()` 失败后 `Once` 已完成会永久返回 `true`（P1-1）；
   - `menu.rs` 关闭应用列表菜单时 `GetActiveWindow() == hwnd` 分支可能抢占外部前台（P1-2）；
   - `mod.rs` 的 `WM_CAPTURECHANGED` 推进 `FlyEv::CancelPress` 缺少 `!owns_capture(self.hwnd)` 校验（P1-3）。
3. **高冲突文件**：`mod.rs`、`menu.rs`、`ime.rs`。修改 `FlyEv` 或 `Content` trait 须同步 `launcher`/`menubar`/`widgets`/`settings`/`runtime`。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- flyout:: menu:: ime:: badges::
```

`panel_shutdown_commits_once_live`、`glass_cut_time`、`ime_native_anchor_live`、`bar_reopen_live`、`center_layout`、`notification_probe` 为 `#[ignore]` 测试，仅在隔离桌面逐项执行。
