# 只读诊断与卡顿看门狗（diagnostics）

遵循[仓库开发约定](../../AGENTS.md)。本区提供独立只读诊断进程、UI 线程卡顿看门狗（`hang.log`）以及控制中心内联支持提示。只读诊断路径禁止启动 Dock、修改注册表/AppBar/钩子、发起网络请求或执行设置迁移，且严禁记录凭据、文稿或用户隐私。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `integrity`、`open`、`run`；只向 UI/导出报告输出固定描述、数字状态码与计数 |
| [hang.rs](hang.rs) | 卡顿看门狗：`IDLE`/`DISPATCH`/`EVENT`/`FRAME`/`GENIE`/`FLUSH`、`mark`、`watch`、`register`、`report_threads`、`panic_report`、`event` |
| [support.rs](support.rs) | 仅本地一次性提示：`start`、`tick`、`offer`、`open`（不得擅自打开浏览器） |

## 状态所有者与允许依赖

- `hang.rs` 维护 `PHASE`、`DETAIL`、`TARGET`、`THREADS`、`LOC` 等全局原子/注册表供崩溃或卡死快照读取；`support.rs` 仅维护一次性提示状态。
- 允许依赖 `platform::{compat, sysctl}`、`config`、`animation::genie`、`windowing::shell`、`widgets::widget_data`、`update`、`i18n`。

## 资源生命周期、风险与跨区规则

1. **阶段数值兼容**：`hang` 与 `runtime/events.rs::ev_kind` 对应历史 `hang.log` 数值，禁止擅自重排已有常量含义。
2. **隐私红线与创建语义**：诊断导出必须 UTF-8 且独占新建（不覆盖已有文件）；媒体/启动项/服务探测失败须区分“禁用/停止/缺失/无权限/超时”，不得记录用户名、歌曲标题、令牌或完整敏感路径。
3. **高冲突文件**：`mod.rs`、`hang.rs`。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- diagnostics:: hang:: support::
```

`system_diagnostics_live` 为 `#[ignore]` 实机探针，仅在需要时单项执行。
