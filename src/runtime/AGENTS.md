# 运行时协调（runtime）

遵循[仓库开发约定](../../AGENTS.md)。本区是主 UI 线程的唯一事件循环和跨区域协调中枢。业务状态、像素绘制、配置持久化、Shell 枚举与系统硬件读写分别由对应区域持有。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `pub(crate) fn run`，定义 `App` 结构体及 `awake()`；统一管理启动、清理顺序（先停按键钩子/切换器/编辑器/组件，再停面板、桌面滑动、台前调度、总览、WinEvent 钩子与 Genie） |
| [events.rs](events.rs) | `Ev`、`EVENTS`、`push` 与 `ev_kind`（数值与 `hang.log` 历史兼容，禁止重排）；双缓冲轮换且限制保留容量 `64 KiB` |
| [pump.rs](pump.rs) | 显示帧与 Win32 消息循环，空闲阻塞在 `GetMessageW`，动画活跃时为消息泵保留时限 |
| [dispatch.rs](dispatch.rs) | 消费 `Ev` 批次并分发跨区域动作；处理完毕后将本轮配置同步至其他屏幕 Dock |
| [actions.rs](actions.rs) | 执行 Dock 产生的 `Act` 命令，协调窗口归属、QQ/微信唤起与台前调度联动 |
| [displays.rs](displays.rs) | 跟踪各显示器覆盖状态、桌面层级与副屏 Dock 生命周期 |
| [panels.rs](panels.rs) | 统一打开、替换、收起浮窗面板与设置/组件编辑窗口；`Flyout::open`/`above_dock` 失败时必须回退 `open_extra` 等状态 |
| [settings.rs](settings.rs) | 将已提交设置应用到各窗口与服务，处理热键/运行态冲突与回退 |
| [geometry.rs](geometry.rs) | UI 线程合并位置变化，计时、失败回退和卸载。回调只标记状态，不借用 App。 |
| [hooks.rs](hooks.rs) | `toggle_desktop`、`system_desktop` 及同线程 `WinEvent` 钩子处理 |
| [desktop.rs](desktop.rs) | `ensure_no_activate`、`class_of`、`is_desktop`、`desktop_raised`（仅修改 MacDock 自有窗口样式） |
| [instance.rs](instance.rs) | 与历史版本共享内核互斥体，早退与异常终止均须释放/恢复所有权 |

## 状态所有者与允许依赖

- UI 线程独占 `App`（主/副屏 `Dock`、`Genie`、`MenuBar`、`Flyout`、设置/组件窗口、`FullscreenHistory` 及启动快照）。Win32 回调仅投递 `push(Ev::...)` 或标记位置变化，禁止在回调内借用 `App` 或在持有 `EVENTS` 借用时分发事件。
- 允许协调现有 `dock`、`windowing`、`stage`、`animation`、`rendering`、`widgets`、`editor`、`settings`、`config`、`pins`、`flyout`、`launcher`、`switcher`、`menubar`、`tray`、`input`、`platform`、`integrations`、`update`、`diagnostics` 与 `i18n`。

## 生命周期、风险与跨区规则

1. **退出顺序**：消息泵停止后先撤销 `winkey::shutdown()`、`switcher::shutdown()`，再 `notes::shutdown()`、`widgets::shutdown()`，最后销毁 `win`/`fly`、`stage::off()`、`UnhookWinEvent` 与 `genie.stop()`；调整顺序须防止异步写回或回调重入。
2. **高冲突文件**：`mod.rs`、`events.rs`、`dispatch.rs`、`panels.rs`、`settings.rs`。修改 `Ev` 变体或 `ev_kind` 映射时须先定兼容方案并由单一集成者合入。
3. **可失败创建**：`Flyout::open` / `above_dock` 返回 `Option<Flyout>`，所有调用点必须清理关联菜单栏高亮或编辑标志。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- runtime::
```

涉及多屏/应用菜单原生焦点时，按[隔离测试入口](../../tools/stability/native.py)单独运行 `runtime::monitor_tests::apps_context_live` 或 `runtime::monitor_tests::secondary_toggle_preserves_primary_and_does_not_quit`（均为 `#[ignore]`，勿批量执行）。
