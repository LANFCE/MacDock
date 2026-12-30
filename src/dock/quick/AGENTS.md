# 快捷轮盘（dock/quick）

遵循[仓库开发约定](../../AGENTS.md)与 [Dock 约定](../AGENTS.md)。本区负责可选的径向应用快捷轮盘及其编辑设置页；台前调度与轮盘入口互斥。主配置持久化归 `config`，实际窗口切换与图标枚举由 `Dock`/`windowing`/`switcher` 提供。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `label`、`Prefs`（`read`/`json`）、`stage_blocked`、`editor_slots`、`edit`、`startup`、`disable`、`foreground`、`stop`、`event` |
| [editor.rs](editor.rs) | 按需加载的轮盘编辑页：`Edit`、`DONE`、`TAP`、`Editor`（`new`/`index`/`remove`/`move_to`/`file`/`draw`） |

## 状态所有者与允许依赖

- 本区管理 `SCROLL_OWNER`、`HELD`、`STATE`、`ABORT`、`ACTIVE`、`SIDE` 等轮盘运行状态与 `PRESS` 线程局部按下记录；仅在手势/淡出期间由覆层窗口持有定时器。
- 编辑页 `Editor` 独占其额外图标引用，关闭编辑页即释放。
- 允许依赖父模块 `dock`、`config`、`platform::display`、`rendering::gfx`、`flyout`、`launcher::launchpad`、`switcher`、`stage`、`i18n` 与 `runtime::{Ev, push}`。

## 资源生命周期、风险与跨区规则

1. **输入监听与钩子**：`keyboard_scroll` 低级滚轮钩子只向 `SCROLL_OWNER` 投递 `SCROLL` 消息且跳过注入事件；停止或禁用轮盘时必须清零 `SCROLL_OWNER`/`HELD` 并确保不遗留定时器或挂起手势。
2. **坐标与多屏**：负原点副屏与混合 DPI 须保持物理像素与局部 DIP 分离；快松手/回中心取消须在 `is_tap` 窗口内立即生效，避免慢初始化触发看门狗误取消。
3. **高冲突文件**：`mod.rs`。涉及 `Prefs` JSON 字段变更时同步 `config/codec.rs` 与 `settings`。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- dock::quick::
```

`missing_paint_icon`、`quick_window_cycle`、`quick_probe` 为 `#[ignore]` 测试，仅在需要时单独指定运行。
