# 便签编辑器（editor）

遵循[仓库开发约定](../../AGENTS.md)。本区负责独立的桌面便签编辑窗口、输入法合成保护、冲突校验保存、退出草稿抢救与剪贴板/清空操作。桌面便签卡片展示与布局归 `widgets`，面板内 IMM 桥归 `flyout::ime`。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `notes` 模块 |
| [notes.rs](notes.rs) | 单主线程便签编辑器：`open`、`copy_all`、`clear`、`shutdown`；内部含 `read`/`encode`/`commit`/`persist`/`save` 及 `COMMIT_LOCK` 进程内互斥 |

## 状态所有者与允许依赖

- UI 线程通过 `thread_local!` 独占 `HOST`、`EDIT`、`FONT`、`BASE`、`DIRTY`、`IME` 与 `LAST_DRAFT`；任何借用不得跨越 Win32 回调或模态对话框。
- 允许依赖 `widgets::widget_data`（`notes_path`/`notes_saved`）、`windowing::shell`（`wide`/`launch`/`copy_text_owned`）、`platform::compat`、`i18n`；测试模式额外引用 `config::dir`。

## 资源生命周期、风险与跨区规则

1. **防外部覆盖**：`commit(path, Some(expected), text)` 使用 `FILE_SHARE_READ | FILE_SHARE_DELETE` + `try_lock()` 校验只读、符号链接与内容基线后再 `rename`；`None` 分支使用 `MoveFileW` 防止覆盖已有文件。注意当前 `symlink_metadata(path)` 二次查询存在 TOCTOU 窗口，且未带 `FILE_FLAG_OPEN_REPARSE_POINT`。
2. **输入法与退出**：IME 合成中（`IME == true`）不得向 `notes.txt` 写入拼音草稿；关机/退出时仅通过 `persist(..., exiting=true)` 落盘恢复草稿 `notes-draft-*.txt`，并保持 `DIRTY` 以防系统取消关机。
3. **句柄清理**：`WM_NCDESTROY` 释放 `FONT` 并清空全部 `thread_local!`；`open()` 中子类化或文本长度校验失败必须 `DestroyWindow`。
4. **高冲突文件**：`notes.rs`。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- editor::
```

`editor::notes::notes_live` 为 `#[ignore]` 原生测试，仅在隔离环境单项运行。
