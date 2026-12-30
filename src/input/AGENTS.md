# 系统输入与拖放（input）

遵循[仓库开发约定](../../AGENTS.md)。本区负责低级键盘钩子基础设施、独立轻按 Win 键触发以及 Dock 拖放文件接收/打开/回收。业务动作均经事件队列交由 `runtime` 与 `dock` 执行，钩子回调内禁止枚举窗口、截图、写盘或阻塞。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `dropfiles`、`keyboard`、`winkey` |
| [keyboard.rs](keyboard.rs) | `KeyboardHook`（`start`/`current`/`stop`）、`mark_shortcut`（统一处理安装失败重试与取消代次隔离） |
| [winkey.rs](winkey.rs) | `SPOTLIGHT_TAP`、`set`、`shutdown`（仅独立轻按 Win 时投递启动器/Spotlight；系统组合键、注入按键与投递失败均放行 Windows） |
| [dropfiles.rs](dropfiles.rs) | `Zone`、`set_zones`、`register`、`unregister`、`open_with`、`recycle` |

## 状态所有者与允许依赖

- 本区管理 `winkey::{HOOK, MAIN_THREAD, TAP}` 与 `dropfiles::ZONES`；按键策略归 `config`/`settings`。
- 允许依赖 `platform`、`dock`、`pins`、`windowing::shell` 与 `runtime::{Ev, push}`。

## 资源生命周期、风险与跨区规则

1. **钩子防抢占**：`KeyboardHook` 确保取消后的旧安装线程无法认领下一次启动的钩子槽位；`winkey::shutdown()` 必须在 `runtime/mod.rs` 消息泵退出后第一时间调用，防止退出期间仍拦截 Win 键。
2. **拖放区同步**：Dock 布局或固定项变更后必须更新 `dropfiles::set_zones`；窗口销毁前配对 `unregister`。
3. **高冲突文件**：`keyboard.rs`、`winkey.rs`、`dropfiles.rs`。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- input:: dropfiles:: keyboard:: winkey::
```

本区当前全部单元测试均无 `#[ignore]` 实桌面依赖，每次改动必须全通过。
