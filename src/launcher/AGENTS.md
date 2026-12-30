# 启动器开发约定

本目录遵循[根目录规范](../../AGENTS.md)。跨区改动先记录文件归属、生产者、消费者、兼容方式和迁移顺序，分别提交文件迁移、逻辑调整与缺陷修复。

## 入口和所有者

| 入口 | 维护职责 | 协作边界 |
| --- | --- | --- |
| `apps.rs` | 应用窗口的输入、滚动、选择、管理菜单 | 分类和命名在 `apps/categories.rs`，拖动排序在 `apps/ordering.rs`，绘制在 `apps/paint.rs` |
| `launchpad.rs` | 全屏启动台的筛选、焦点与命令 | 翻页、滑动与选中项在 `launchpad/paging.rs`，网格和命中区在 `launchpad/paint.rs` |
| `spotlight.rs` | 查询范围、结果混排、选择与打开命令 | 本地文件列表与图标在 `spotlight/documents.rs`，设置页在 `spotlight/pages.rs`，计算与单位换算在 `spotlight/calculator.rs`，绘制在 `spotlight/paint.rs` |
| `catalog.rs` | 共享 AppsFolder 枚举、图标队列、缓存和通知窗口 | 面板只持有可显示的副本。后台线程不读取 UI 状态，不回调面板 |
| `search.rs` | 应用名、本地化别名、缩写和近似匹配 | 排名函数保持纯计算，不查磁盘或注册表 |
| `history.rs` | 应用历史、排除规则和变更信号 | Dock 和窗口枚举通过现有 `apps` 导出读取，不另存一份历史 |

面板通过 `flyout::Content` 接受事件并返回 `Cmd`。窗口创建、聚焦、面板切换和命令分发由 `flyout` 与 `runtime` 负责。固定项目的持久化属于 Dock。管理菜单复用 `Cmd::Manage` 的屏幕坐标和工作区缩放，避免重复换算。输入框使用 `flyout::ime` 的组合文本与光标接口，候选文本在提交前不写入查询。

## 修改边界

- 允许依赖现有 `flyout`、`i18n`、`menu`、`display`、`gfx`、`shell`、`tile`、`platform::com` 和 `config` 服务。
- 保留 `crate::apps`、`crate::launchpad` 和 `crate::spotlight` 的调用契约。新增帮助函数优先私有，跨同级文件用 `pub(super)`。在面板内增加功能时优先改各自目录。
- `mod.rs`、`catalog.rs`、`history.rs`、`search.rs` 是共用文件。多分支先合公共契约及测试，再合面板，最后由一个集成分支协调 `runtime/panels.rs`、`runtime/dispatch.rs` 和 Dock 调用。路径变化同步更新[模块映射](../../docs/module-map.md) 与[重构记录](../../docs/refactoring-log.md)。
- 构造面板时不启动线程。`Content::opened` 登记窗口后启动刷新并读取当前数据，保证订阅之前完成的结果也能出现在第一帧。
- Shell 工作线程先取得 `platform::com::sta()` 守卫，COM 指针留在原线程，退出时由守卫释放。不要在目录锁内枚举、加载图标、排序、调用 UI 或等待其他线程。关闭面板时清空通知目标和待办队列。后台仅更新图标时保留手势进度，查询或列表改变后重建索引。
- 所有持久化通过[配置区](../config/AGENTS.md)提供的限定入口。写入时读取最新内容，保留未知项目和未安装应用的次序。解析失败保留原件，写入失败保留当前命名和排序。
- 分类上限为 70 个自建文件夹，已有更多条目时不得截断后回写。历史沿用 UTF-8、每行一项、最多 14 项。仅在内容成功改变后通知消费者，不额外保存历史副本。调试日志仅记录操作和错误种类，不记录文件名、搜索词或分组内容。

## 验证

1. 每次拆分运行 `cargo check --all-targets --locked` 和 `cargo test --locked -- launcher:: dock::groups:: config:: platform::com::`。变更历史和 JSON 写入还要在隔离配置下运行 `cargo test --locked config_recovery_and_interleaved_saves -- --ignored --test-threads=1`。
2. 运行 `cargo test --locked icon_batches_keep_catalog_string_storage -- --nocapture`，用 80 个模拟应用、8 批图标统计面板名称与启动路径缓冲区的替换次数。对 Spotlight 运行 `cargo test --locked spotlight_icon_batches_reuse_results_and_strings -- --nocapture`，同样的应用目录另加 600 个模拟文档。两项数值只衡量字符串复用。
3. 检查中文输入法候选与提交、Esc、键盘选择、快速开关、触控板滑动中图标陆续到达、反向翻页、重命名、拖动排序、失败重试及重开后的结果。多屏验证右键菜单锚点和焦点。
4. 原生焦点和管理菜单使用[隔离测试入口](../../tools/stability/native.py)。在 Windows 上把 `$testExe` 指向本地编译的 Rust 测试程序，运行 `python -B tools/stability/native.py $testExe app-menu --list` 确认唯一匹配 `runtime::monitor_tests::apps_context_live`，再去掉 `--list` 执行。该用例使用固定的应用目录、模拟指针和临时配置，验证未激活桌面的线程活动窗口与键盘焦点。真实桌面前台及中文输入法界面仍需人工验收。
5. 四个忽略的截图测试读取当前账户的 AppsFolder。使用无敏感数据的专用测试账户和独立源码副本，预建 `target`，逐个进程运行。单项命令可用 `cargo test --locked -- --ignored --exact launcher::apps::tests::apps_snapshot --test-threads=1`。临时目录无法隔离已安装应用，输出可含应用名和图标，不能直接对外发布。

| 测试全名 | 输出与要求 |
| --- | --- |
| `launcher::apps::tests::tahoe_sample` | 在当前工作目录写入 `target/tahoe_apps.png` |
| `launcher::apps::tests::apps_snapshot` | 在编译时仓库根目录写入 `target/apps.png`，需要超过 10 个应用，工作区取自光标所在屏幕 |
| `launcher::launchpad::tests::launchpad_snapshot` | 在编译时仓库根目录写入 `target/launchpad.png`，需要超过 10 个应用 |
| `launcher::spotlight::tests::spotlight_snapshot` | 在编译时仓库根目录的 `target` 下写入 `spotlight.png`、`spotlight_calc.png` 和 `spotlight_settings.png` |
