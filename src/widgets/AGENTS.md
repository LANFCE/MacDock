# 桌面小组件（widgets）

遵循[仓库开发约定](../../AGENTS.md)。本区负责独立分层窗口桌面卡片（时钟、天气、媒体、任务、便签预览、系统计数、电量等）、布局磁吸、右键菜单、编辑器视图与后台数据订阅。主配置读写归 `config`，便签正文写入与冲突处理归 `editor::notes`。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `window_motion`、`check_weather_animation`、`work_area_settled`、`set_raised`、`preserve_positions`、`FROST_RADIUS`、`reload`、`pause`、`reduce_motion`、`editing`、`preview`、`civil` |
| [window.rs](window.rs) | 窗口注册、Win32 消息分派、定时器与 UI 退出清理（`start`、`shutdown`） |
| [interaction.rs](interaction.rs) / [layout.rs](layout.rs) | 命中、拖动、位置写回与工作区避让/磁吸；捕获通过 `platform::capture` |
| [context_menu.rs](context_menu.rs) | 右键菜单内容、叠放、`Act` 与 `apply_act`（经 `EditBaseline::commit` 事务提交） |
| [widget_cfg.rs](widget_cfg.rs) | `KINDS`、`ACCENTS`、`Size`、`Tile`、`WidgetCfg`、`EditBaseline`（`load`/`commit`/`save`）、`save_drag_position`、`saves`、`pack` |
| [fly_widgets.rs](fly_widgets.rs) | 组件编辑面板 `EditWidgets`（在 `runtime::App.win` 槽位显示） |
| [widget_data.rs](widget_data.rs) | `WM_WIDGET_DATA`、`set_paused`、`can`、`Media`、`kick_media`、`dock_listen`、`song_changed`、`dock_song`/`dock_times`/`dock_progress`/`control_song` |
| `widget_data/{artwork,counters,likes,media_wake,note_file,notifications,task_file,weather,weather_cache}.rs` | 封面防重、网卡/磁盘读数、网易云本地喜欢只读快照、媒体单次唤醒、便签只读路径与通知（`notes_path`/`notes_saved`）、订阅撤销、任务勾选防旧快照覆盖、天气解析与缓存 |

## 状态所有者与允许依赖

- UI 线程独占 `STATE`、`STARTED`、`PAUSE`、`RAISED`、`REDUCED`、`EDITING`、`LAST_GEOMETRY`、`WINDOW_MOTION` 与 `SNAP`；`widget_cfg::SAVES` 仅作进程内通知计数，不可替代磁盘基线校验。
- 允许依赖 `config`、`platform`、`rendering::gfx`、`flyout`、`windowing::shell`、`editor::notes`、`animation::snow`、`menubar::fly_cc`、`settings::fly_settings`、`integrations::{ai_usage, claude_oauth, music}`、`i18n` 与 `runtime::{Ev, push}`。

## 资源生命周期、风险与跨区规则

1. **防并发覆盖**：所有布局修改必须走 `EditBaseline::commit` / `EditBaseline::save` / `save_drag_position`，在 `config::update_key("Widgets", ...)` 写锁内校验磁盘状态并保留未知字段。写锁内禁止访问 UI 状态。
2. **失败回滚注意**：`context_menu.rs`（`SetPos`）和 `interaction.rs`（`snap_or_save_drag`）须确保写盘被拒绝时不残留“半提交”内存位置或已跳变窗口（见 Phase 1 审计 P1-6）。
3. **订阅与退出**：销毁 HWND 前通过 `notifications` 撤销异步订阅；`media_wake` 暂停或无订阅时不得保留周期心跳。
4. **高冲突文件**：`mod.rs`、`widget_cfg.rs`、`widget_data.rs`、`window.rs`。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- widgets:: widget_cfg:: widget_data::
```

隔离配置测试 `widget_context_menu_and_drag_reject_external_layout_changes` 与 `widget_editor_rejects_external_layout_replacement`、以及带 `_live`/`snapshot`/`preview` 的 `#[ignore]` 测试须在独立进程逐个运行。
