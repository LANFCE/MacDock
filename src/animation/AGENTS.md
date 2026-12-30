# 动画与最小化特效（animation）

遵循[仓库开发约定](../../AGENTS.md)。本区负责 Genie 最小化/还原动画（CPU/GPU）、显示桌面平滑滑动（`desktop_slide`）、菜单栏降水与 Dock 积雪（`snow`/`dock_snow`）。实际焦点归属与窗口策略由调用方和 `windowing`/`runtime` 决定，设备创建/底层渲染工具复用 `rendering`。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 声明子模块 |
| [genie.rs](genie.rs) | `ROWS`、`WM_HOOK_DOWN`、`WM_STAGE_UP`、`GenieEv`、`loop_times`、`diagnostics`、`Genie`（`new`/`try_new`/`start`/`stop`/`cover_armed` 等） |
| `genie/{actions,playback,transitions,overlay}.rs` | 被隐藏窗口身份（`remember_hidden`/`take_hidden`/`minimize_all`/`restore_all`/`restore_async`）、帧时钟与反向（`reverse_click`/`frame`）、最小化/恢复转换、覆层表面与 GPU 降级 |
| `genie/{capture,cache,persistence,priming}.rs` | 限流截图（`grab`/`release_free_heap`/`overview_picture`/`window_picture`）、快照缓存、单线程磁盘快照编码队列、标题栏按钮预抓取 |
| `genie/{geometry,input,system}.rs` | CPU 光栅化与网格（`R`/`Pour`/`shape_toward`）、标题栏识别与 `WH_MOUSE_LL` 钩子线程（`stage_edge`）、Windows 系统最小化动画接管与归属恢复（`system_animation`/`saved_animation`/`restore_system_animation`/`recover_saved_animation`） |
| [genie_gpu.rs](genie_gpu.rs) | GPU 路径：`Look`、`Gpu`（`new`/`set_area`/`draw`/`draw_many`/`release_texture`/`release_buffers`） |
| [desktop_slide.rs](desktop_slide.rs) | `recent`/`active`/`participant`/`cancel`/`foreground_changed`/`toggle`/`frame`（Explorer 拥有实际最小化/还原集合） |
| [snow.rs](snow.rs) / [dock_snow.rs](dock_snow.rs) | 菜单栏降水与 Dock 顶沿积雪粒子/推雪状态，仅在活动期间更新，无全屏常驻窗口 |

## 状态所有者与允许依赖

- `Genie` 单一状态机持有播放、反向、抓取与真实动作；`actions::HIDDEN` 持有隐藏记录；`capture` 持有 `PRINTING`/`IN_FLIGHT`/`CONTOUR`；`input` 持有 `HOOK_THREAD`/`OVERLAY`/`STAGE_EDGE`/`ARMED_FOR`；`desktop_slide` 持有 `FRONT`/`FLIGHT`/`RETURN`/`LAST_SWITCH`。
- 允许依赖 `platform`、`config`、`rendering`（`gfx`）、`windowing::shell`、`dock`、`stage`、`flyout`、`widgets::{widget_cfg, widget_data}`、`integrations::qq`、`runtime::{is_desktop, system_desktop}`。

## 资源生命周期、风险与跨区规则

1. **钩子与线程退出**：`genie/input.rs` 的 `WH_MOUSE_LL` 钩子必须在安装线程卸载，通过 `HookTidGuard` 的 `compare_exchange` 回收 `HOOK_THREAD`（注意 `u32::MAX` 哨兵跨代次极小竞态，见审计报告）；`STAGE_EDGE` 非零时禁止提前停钩子。
2. **失败兜底**：GPU 或截图失败必须降级或继续兑现原窗口最小化/还原动作；`system.rs` 仅恢复本进程持有的系统动画设置，失败保留归属标志直至确认恢复。
3. **高冲突文件**：`genie.rs`、`genie/capture.rs`、`genie/input.rs`、`desktop_slide.rs`。修改 `GenieEv` 或 `WM_STAGE_UP` 时同步核对 `runtime`/`stage`。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- animation:: genie:: genie_gpu:: desktop_slide:: snow:: dock_snow::
```

性能基准（`genie_bench`、`grab_bench` 等）及带 `_live`/`snapshot` 的 `#[ignore]` 用例仅在指定隔离环境单项执行。
