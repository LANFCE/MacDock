# 快捷应用切换器（switcher）

遵循[仓库开发约定](../../AGENTS.md)。本区负责 Alt+Tab 风格切换器（及可选 Alt+` 同应用窗口轮换）、独立宿主窗口、独立低级键盘钩子线程与图标/玻璃背景异步加载。Dock 多窗口预览（Fan/Picker）可独立工作，不依赖本区。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `fit_name`、`set_backtick`、`start`、`shutdown`；内部包含 `Tabs` 票据状态机、`post_checked`、`is_shell_class`、`icon_loader`、`pacer`、`kb_proc`、`wndproc`、`hook_thread` |
| [switcher_probe.rs](switcher_probe.rs) | 可选 Windows 桌面探针，仅统计切换器私有消息（`probe_windows`、`switcher_live`） |
| [tests.rs](tests.rs) | 状态机、空 HWND 投递、shell 类名与幂等退出单测 |

## 状态所有者与允许依赖

- 跨线程原子/锁：`HWND_SW`、`STARTED`、`SW_TID`、`HOOK_TID`、`BACKTICK_OWNED`、`TABS`、`BACKTICK`、`ANIMATING`、`FRAME_QUEUED`、`LOADED`、`PACER`；窗口线程 `thread_local!` 持有 `STATE`。
- 允许依赖 `platform`（`com`/`messages`/`report_error`）、`windowing::shell`、`rendering::gfx`、`icons::tile`、`dock`、`stage`、`flyout`、`animation::genie`、`config`、`i18n`。

## 资源生命周期、风险与跨区规则

1. **禁止向空 HWND 投递**：必须走 `post_checked`，避免 Win32 把消息投递回钩子线程自身。
2. **退出与竞态风险**：`start()` 与 `shutdown()` 之间存在尚未发布 `SW_TID`/`HWND_SW` 时的竞态窗口；`pacer` 线程目前无退出条件，且 `kb_proc` 在 Alt 释放或 Esc/Enter 取消/提交时提前 `TABS.release()` 会泄漏配对 Tab key-up（详见 Phase 1 审计 P1-4/P1-5）。
3. **高冲突文件**：`mod.rs`。调整 `shutdown()` 时同步核对 `runtime/mod.rs` 退出顺序。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- switcher::
```

`switcher_snapshot`、`probe_windows`、`switcher_live` 为 `#[ignore]` 用例，仅在隔离桌面逐项执行。
