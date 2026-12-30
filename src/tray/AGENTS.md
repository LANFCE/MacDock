# 托盘代理与浮窗（tray）

遵循[仓库开发约定](../../AGENTS.md)。本区在 `^` 托盘浮窗打开期间临时托管系统通知区域图标（注册 `Shell_TrayWnd` 并转发 `AppBar` 消息给 Explorer），并在关闭时销毁窗口、广播 `TaskbarCreated` 归还图标。禁止扩大低完整性消息范围，也不长期接管 `Shell_TrayWnd`（避免影响 Windows App SDK/WinUI 应用）。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `Key`、`Icon`（`key`/`belongs_to`/`visible`/`active`）、`running`、`owns_window`、`start`、`stop`、`with_icons`、`visible` 等；管理 `HOST` 与 `LAST_RESTORE` |
| [fly_tray.rs](fly_tray.rs) | `MenuWatch`（`new`/`dismiss`）与 `TrayFly`（`new`/`for_qq`/`for_wechat`）托盘网格内容及 QQ/微信唤起 |

## 状态所有者与允许依赖

- UI 线程 `thread_local!` 独占 `HOST`（当前 `hwnd`、`icons`、防重 `posted` 标志及通知目标）；`LAST_RESTORE` 记录最近一次恢复时刻。
- 允许依赖 `flyout`、`rendering::gfx`、`windowing::{shell, taskbar}`、`integrations::{qq, wechat}`、`menubar`、`i18n` 与 `runtime::{Ev, EVENTS, push}`。

## 资源生命周期、风险与跨区规则

1. **按需存在与完整归还**：仅在托盘浮窗打开期间托管 `Shell_TrayWnd`；关闭必须经 `stop()` 销毁窗口并广播 `TaskbarCreated`，让所有图标回归 Explorer。
2. **接收方校验**：点击、唤起及 GUID 复用必须校验 `belongs_to(pid)` 与 `alive()`（HWND/PID 一致），避免把操作误投到过期或被复用的窗口/动作/图标。
3. **高冲突文件**：`mod.rs`、`fly_tray.rs`。涉及 `WM_COPYDATA` 或消息范围改动须单独复核安全性。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- tray:: fly_tray::
```

`tray_right_release_live` 与 `native_tray_pixels_live` 为 `#[ignore]` 原生测试，仅在隔离桌面逐项运行。
