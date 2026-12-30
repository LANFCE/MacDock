# 菜单栏与系统控制面板（menubar）

遵循[仓库开发约定](../../AGENTS.md)。本区负责顶部菜单栏宿主窗口、前台应用菜单、系统动作（会话/电源/开机启动）以及控制中心/Wi-Fi/电池/日历/AI 用量面板内容。底层硬件读写归 `platform`，浮窗窗口创建与关闭归 `flyout`，图片采集不依赖本区服务。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `BarEv`、`BarAct`、`BarOpt`、`Extra`（`centred`/`is_window`）、`try_create_window`/`create_window`、`MenuBar`（`new`/`start`/`shutdown`/`bottom_px`/`dpi`/`set_open_extra` 等） |
| [foreground.rs](foreground.rs) | `on_foreground`（前台菜单身份按 `(HWND, PID)` 缓存，执行命令前仍复核当前窗口） |
| [status.rs](status.rs) / [glyphs.rs](glyphs.rs) | 共享电源/网络/时钟读数（`power`/`Net`/`dock_net`/`net_now`）及纯缓冲状态图形（`WINDOWS_LOGO`/`draw_cc`/`draw_wifi`/`draw_battery` 等） |
| [system_actions.rs](system_actions.rs) | `key`、`login_command`、`startup_flag`、`matches_login`（电源/会话操作必须保留确认与错误传播） |
| [fly_cc.rs](fly_cc.rs) / [fly_wifi.rs](fly_wifi.rs) / [fly_battery.rs](fly_battery.rs) / [fly_cal.rs](fly_cal.rs) / [fly_ai.rs](fly_ai.rs) | `ControlCenter`、`WifiFly`（含 `adapter`/`is_on`/`set_on`/`spawn`）、`BatteryFly`、`CalFly`、`AiFly` 面板内容 |

## 状态所有者与允许依赖

- `MenuBar` 由 `runtime::App` 持有；各 `fly_*` 面板自行管理后台工作线程与忙标记（`fly_battery::METER`、`fly_wifi::{ADAPTER, ASKED}`、`fly_cc::{LAST_SAVER, LAST_WIFI}`、`status::{NET, INIT, ONCE}`）。
- 允许依赖 `platform`（`display`/`power`/`sysctl`/`wireless`/`com`/`report_error`）、`flyout`、`menu`、`rendering::gfx`、`windowing::{shell, taskbar}`、`dock`、`stage`、`animation::genie`、`settings::fly_settings`、`integrations::{ai_usage, music}`、`widgets::widget_data`、`diagnostics::support`、`config`、`i18n`。

## 资源生命周期、风险与跨区规则

1. **后台线程与复位**：`fly_battery`/`fly_wifi` 均须通过命名线程和 `Drop` 守卫复位 `reading`/`busy`，线程创建失败立即回退并 `report_error`；`PostMessageW` 前检查 `hwnd != 0`（注意窗口销毁后极低概率的 HWND 复用）。
2. **焦点与菜单**：菜单栏打开面板失败时由 `runtime/panels.rs` 回退 `set_open_extra(None)`；系统菜单项切勿越权执行未确认电源操作。
3. **高冲突文件**：`mod.rs`、`fly_cc.rs`、`fly_wifi.rs`。修改 `Extra` 枚举须同步 `flyout` 与 `runtime/panels.rs`。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- menubar:: fly_cc:: fly_cal::
```

带 `_live`/`snapshot`/`probe`/`ethernet_only_flyout`/`home_devices_read_only` 的 `#[ignore]` 用例仅在对应硬件或隔离桌面逐项运行。
