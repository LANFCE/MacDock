# 第三方集成与授权元数据（integrations）

遵循[仓库开发约定](../../AGENTS.md)。本区负责音乐播放器适配、微信/QQ 隐藏托盘会话识别与唤起、App Execution Alias 解析以及可选本地 AI 用量/Claude OAuth 额度查询。UI 层禁止直接读取凭据文件；诊断输出与测试严禁打印令牌或会话敏感内容。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出各集成子模块 |
| [music.rs](music.rs) | 播放器识别与优先级选择：`wait`/`wait_result`/`known`/`music_kind`/`select`/`candidates`/`confirmed`/`menu`/`choose` |
| [wechat.rs](wechat.rs) / [qq.rs](qq.rs) | 客户端识别与唯一托盘会话唤起（避免误启多开或误匹配企业微信）：`is_client`/`is_tray_receiver`/`Session`（`restore`/`invoke_tray`/`find`） |
| [app_alias.rs](app_alias.rs) | `resolve`（解析 Windows App Execution Alias 且不启动应用） |
| [ai_usage.rs](ai_usage.rs) | 可选本地 AI 用量统计（Claude Code / Codex 等）：`Limit`、`Provider`、`Session`、`Summary` |
| [ai_usage/antigravity.rs](ai_usage/antigravity.rs) | 只读 Antigravity 本地单步元数据 `Stats`，禁止读取 `step_payload` |
| [claude_oauth.rs](claude_oauth.rs) | 可选（`ClaudeUsageOAuth`）Claude 5h/周额度读取：`Window`、`fetch`/`parse`/`get`/`get_bytes` |

## 状态所有者与允许依赖

- 本区管理 `ai_usage::{SUMMARY, GEN, PAUSED, STARTED, ENABLED}`、`antigravity::LIB`、`music::{CHOICE, MANAGER}`。
- 允许依赖 `windowing::shell`、`tray`、`widgets::widget_data`、`flyout::menu`、`i18n` 与标准库/已有依赖；不得反向依赖 `dock` 或 `runtime::App`。

## 资源生命周期、风险与跨区规则

1. **凭据与隐私红线**：`claude_oauth` 默认关闭（须显式 opt-in）；`ai_usage` 只读取用量元数据，日志、错误与测试输出不得泄露 token、提示词或对话内容。
2. **模糊匹配拒绝**：QQ/微信存在多实例或歧义句柄时禁止自动激活，仅在精确匹配客户端与唯一主会话时唤起。
3. **高冲突文件**：`ai_usage.rs`、`music.rs`、`wechat.rs`、`qq.rs`。变更 `Summary`/`Session` 字段须同步 `menubar::fly_ai` 与 `widgets`。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- integrations:: ai_usage:: claude_oauth:: music:: qq:: wechat:: app_alias::
```

`antigravity_live`、`large_usage_probe`、`ai_real`、`oauth_live` 为 `#[ignore]` 实机/联网测试，不得纳入离线自动回归。
