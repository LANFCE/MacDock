# 窗口身份与多窗预览（windowing）

遵循[仓库开发约定](../../AGENTS.md)。本区负责窗口/进程身份枚举、全屏判定、任务栏隐藏与恢复、虚拟桌面、以及 Fan/Picker/Overview 多窗预览界面。不维护第二份 Dock 固定项，也不负责台前调度分组停放（归 `stage`）或 Genie 最小化动画（归 `animation`）。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 模块导出入口 |
| [shell.rs](shell.rs) | Shell 胶水：`system_directory`、`wide`、`eq_ic`、`link_target`、`item_aumid`、`profile_directory`、`shortcut_identity`、`window_identity`、`window_aumid`、`display_name`、`icon`、`friendly_name` 等；`hbitmap_pixels` 经 `checked_dib_layout` 校验 32bpp/单平面/尺寸 `<=4096`/stride/溢出 |
| [shell/enumeration.rs](shell/enumeration.rs) / [shell/process.rs](shell/process.rs) | `AppWindow`、`Shell`、`process_info`、`app_windows`、`overview_windows` 及单次借用句柄的 `query_process`/`exe_name`（缓存不持有系统句柄） |
| [fullscreen.rs](fullscreen.rs) | `snapshot::scan`、`Snapshot`、`FullscreenHistory`（仅读取外部窗口状态，跨屏保留全屏记录） |
| [taskbar.rs](taskbar.rs) / [taskbar/recovery.rs](taskbar/recovery.rs) | `explorer_taskbar`、`explorer_pid`、`appbar_message`、`recover`、`hide`、`keep_hidden`、`ensure_hidden`、`restore`、`retry_restore`；原始状态 1 字节可靠持久化，损坏/不可读时禁止隐藏 |
| [spaces.rs](spaces.rs) | Win11 虚拟桌面 `Spaces`（`cleanup`/`read`/`ids`/`of`/`names`/`rename`/`reorder`/`remove`/`switch`/`create`/`move_to`），严格绑定精确 COM 接口 ID |
| [preview_worker.rs](preview_worker.rs) | `Request`、`WM_FAN_PICK`；Fan/Picker 单收件箱跨线程请求，窗口/键/待办一起交接，防 HWND 复用误投 |
| [fan.rs](fan.rs) + `fan/{cards,layout,tests}.rs` | `show`/`hide`/`is_open`/`open_for`/`fit`/`start`；工作线程采集快照卡片，每张卡片独立降级 |
| [picker.rs](picker.rs) + `picker/{layout,paint,picture,tests}.rs` | `WM_DOCK_REFRESH`、`running`/`show`/`hide`/`is_open`/`open_for`/`start`；每格独占 DWM 缩略图或静态回退 |
| [overview.rs](overview.rs) + `overview/tests.rs` | `opening`/`opening_frame`/`expand`/`panel`/`label`/`awake`/`frame`/`close`/`open`；仅可见页持有 DWM 缩略图 |

## 状态所有者与允许依赖

- `Shell` 实例持有进程/窗口缓存，不留存 `HANDLE`；`fan`/`picker` 各有独立 `WORKER` 与 `STATE`；`overview` 持有 `VIEW`/`OPENING`；`taskbar` 持有 `STATE`/`RETRY_AFTER`/`WATCH` 与 `recovery::SEQ`。
- 允许依赖 `platform`、`config`、`rendering::gfx`、`icons::tile`、`animation::genie`、`flyout`、`menubar`、`tray`、`launcher::apps`、`i18n` 与 `runtime::{Ev, push}`。

## 资源生命周期、风险与跨区规则

1. **异步窗口身份**：对外部窗口执行关闭、激活、恢复等操作前必须复核 HWND 与 PID/归属，防止 HWND 复用误操作其他进程。
2. **任务栏恢复安全**：Explorer 重启不得覆盖首次记录的原始任务栏状态，亦不得在待恢复态重新隐藏；任何 `restore` 失败路径需走 `retry_restore`。
3. **高冲突文件**：`shell.rs`、`taskbar.rs`、`preview_worker.rs`、`overview.rs`。修改 `AppWindow` 字段或 `hbitmap_pixels` 前同步检查 `dock`/`stage`/`switcher` 消费者。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- windowing:: shell:: taskbar:: fullscreen:: fan:: picker:: overview:: preview_worker::
```

带 `_live`、`snapshot`、`spaces_read`、`myterm_dock_icon`、`unassociated_file_opens_in_notepad` 的 `#[ignore]` 测试仅在隔离桌面/专用环境单项执行。
