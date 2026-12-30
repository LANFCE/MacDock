# 平台与系统能力（platform）

遵循[仓库开发约定](../../AGENTS.md)。本区封装 Win32 消息泵、窗口宿主创建、COM 公寓守卫、UI 线程鼠标捕获、显示器坐标、系统版本兼容与电源/音量/亮度/无线设备读取。不包含 Dock 业务决策、任务栏隐藏或分组策略。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `require_fixture_desktop`、`report_error` 及子模块 |
| [capture.rs](capture.rs) | UI 线程捕获封装：`owns_capture`、`try_capture`、`release_if_owned`（禁止抢占同线程其他控件捕获） |
| [com.rs](com.rs) | `Apartment`、`mta`、`sta`（不覆盖已有公寓，退出按本守卫所有权配对释放） |
| [messages.rs](messages.rs) | `next`、`next_nested`（仅 `GetMessageW > 0` 派发，嵌套退出原样保留 `WM_QUIT` 退出码一次） |
| [window.rs](window.rs) / [window_class.rs](window_class.rs) | `LayerKind`、`layered`（创建隐藏分层宿主，不抢焦点）与 `ShellClass`、`of`（零分配 UTF-16 类名识别） |
| [display.rs](display.rs) | `Display`、`primary`、`dimensions`、`bottom_strip`/`left_strip`/`right_strip`、`at_bottom`/`at_left`/`at_right`/`at_point`、`cursor_work_area`、`work_at` |
| [compat.rs](compat.rs) | `Desktop`、`build_number`、`desktop`（未知系统版本回退可移植路径） |
| [power.rs](power.rs) / [sysctl.rs](sysctl.rs) / [wireless.rs](wireless.rs) | 电池与 GPU 功耗采样（`PowerMeter`/`GpuReader`/`serve_gpu`）、系统音量/亮度/蓝牙/暗色控制、无线外设电量（`Device`/`want`/`devices`/`card`） |

## 状态所有者与允许依赖

- 本区仅保留硬件/兼容性只读缓存（`compat::CAPS`、`sysctl::POWER`、`wireless::{DEVICES, GEN, WANTED, START, CACHE}`）；不得持有业务窗口清单或用户设置副本。
- 允许依赖 `windows`、`config`、`rendering::{gfx, backdrop}`（仅 `wireless` 卡片等）、`windowing::{shell, spaces}` 与 `i18n`；基础模块（`capture`/`com`/`messages`/`window`/`window_class`）须保持低耦合、无反向业务依赖。

## 资源生命周期、风险与跨区规则

1. **消息泵与借用**：调用 `messages::next` 前必须释放全部 `RefCell` 借用，防止 Win32 回调重入 panic。
2. **COM 与句柄**：所有新工作线程显式获取 `com::sta()` 或 `com::mta()`；电源/驱动异常不得阻塞电池状态读取。
3. **高冲突文件**：`mod.rs`、`display.rs`、`sysctl.rs`、`capture.rs`。修改公共契约前先核对全仓消费者。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- platform::
```

`win10_fallback` 与 `batteries_live` 为 `#[ignore]` 测试，仅在对应 Windows 版本/硬件环境单独执行。
