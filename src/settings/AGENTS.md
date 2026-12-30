# 设置界面与回归矩阵（settings）

遵循[仓库开发约定](../../AGENTS.md)。本区负责设置浮窗的视图、选项键枚举（`Key`/`Change`）、默认值对比与设置组合回归矩阵。不直接注册系统热键（归 `runtime::settings`），不自行读写磁盘 JSON（归 `config`）。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `fly_settings` 与测试模块 `settings_matrix` |
| [fly_settings.rs](fly_settings.rs) | `Key`、`Change`、`EFFECTS`、`EFFECT_NAMES`、`apply`、`reset_animations`、`defaults_differing`、`Settings`（`new`/`set_started`）、绘制原语（`slider`/`button` 等） |
| [settings_matrix.rs](settings_matrix.rs) | 枚举可见开关组合与重启/重置序列，无钩子或系统写入 |

## 状态所有者与允许依赖

- `Settings` 仅持有视图编辑副本与当前页面状态（`fly_settings.rs::SLOTS`），实际配置权威在 `config` 与 `runtime::App.dock.cfg`。
- 允许依赖 `config`、`dock`、`flyout`、`rendering::gfx`、`platform::display`、`windowing::{overview, shell}`、`diagnostics`、`update`、`i18n` 与 `runtime::{Ev, EVENTS, push}`。

## 资源生命周期、风险与跨区规则

1. **新增设置闭环**：新增 `Key` 必须同步检查 `config.rs`/`config/codec.rs` 默认值与兼容别名、`runtime/settings.rs` 应用/冲突回退、`i18n.rs` 文案及 `settings_matrix.rs`。
2. **禁止覆盖不可用项**：热键瞬时冲突不得持久化写成用户主动关闭选项（见 `transient_hotkey_conflicts_do_not_write_an_opt_out`）。
3. **高冲突文件**：`fly_settings.rs`。修改 `Change` 变体须同步 `runtime/dispatch.rs` 和 `runtime/settings.rs`。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- settings:: fly_settings:: settings_matrix::
```

写盘矩阵 `settings_disk_matrix` 须独立进程执行：`cargo test --locked settings_disk_matrix -- --ignored --test-threads=1`；截图/交互项（`snapshot`、`editor_snapshot`、`rendered_controls_dispatch`、`stage_preview_switch_fits_with_the_widget_editor`）仅在隔离环境单项运行。
