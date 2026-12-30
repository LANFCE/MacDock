# 源码分区记录

本次以 `local/general-baseline`（`7a6660d`）对比最终发布候选提交 `8ee770c`（标签 `local/wave4-audited`，已含全仓 `cargo fmt` 与 Wave 1–4 全部拆分、解耦和修复）。按 `src` 下已跟踪的 Rust 文件统计，含测试与注释，不含脚本和着色器。用 `python -B tools/stability/architecture.py` 复算，完整路径映射见 [module-paths.json](module-paths.json)。

| 指标 | 基线（`7a6660d`） | Codex 交接（`1d0b574`） | Wave 1（`7e973c6`） | Wave 2（`9f146b8`） | 最终 RC（`8ee770c`，fmt 后） |
| --- | ---: | ---: | ---: | ---: | ---: |
| Rust 文件数 | 82 | 229 | 243 | 262 | **262** |
| 总行数 | 65,245 | 74,601 | 75,894 | 76,431 | **88,251** |
| 非空行数 | 62,061 | 70,577 | — | — | **84,199** |
| 跨区显式有向引用 | 186 | 189 | 186 | 186 | **186** |
| 双向引用区域对 | 42 | 42 | 39 | 39 | **39** |
| `unmapped_current` / `unknown` | — | `[]` | `[]` | `[]` | **`[]` / `[]`** |

注：最终行数跃升主要来自 `d7ca973` 全仓 `cargo fmt --all`（将原紧凑单行代码展开为标准多行 rustfmt 格式）以及新增的回归测试与安全守卫代码，**并非功能膨胀**；Wave 2 拆分前后格式化前净增仅约 537 行。

## 双向依赖治理变化

相对 `local/general-baseline`（42 对）：
- **已解除的 8 对双向依赖**：`animation <-> config`、`config <-> dock`（Wave 2 将 `dock::quick::Prefs` 迁至 `config::quick`）、`config <-> windowing`、`flyout <-> rendering`、`menubar <-> rendering`、`platform <-> rendering`（Wave 1 迁移 `win10_backdrop_disabled`）、`platform <-> windowing`（Wave 1 迁移 `win10_spaces_disabled`）、`rendering <-> windowing`。
- **现存净增的 5 对（待后续按需继续解耦）**：`config <-> platform`、`config <-> widgets`、`diagnostics <-> rendering`（因新增 `soak_tests.rs` 调用 `gfx::Surface`）、`dock <-> switcher`、`launcher <-> windowing`。
- 净变化：**42 → 39**（净减 3 对）。

## 24 个区域目录统计（`8ee770c`，fmt 后）

| 区域 | Rust 文件 | 总行数 | 区域 | Rust 文件 | 总行数 |
| --- | ---: | ---: | --- | ---: | ---: |
| animation | 24 | 8,786 | menubar | 15 | 6,918 |
| config | 5 | 1,803 | pins | 2 | 495 |
| diagnostics | 4 | 1,406 | platform | 13 | 3,042 |
| dock | 33 | 11,975 | rendering | 26 | 5,557 |
| editor | 2 | 647 | runtime | 12 | 2,163 |
| flyout | 8 | 5,092 | settings | 5 | 2,347 |
| i18n | 1 | 1,228 | stage | 22 | 8,745 |
| icons | 3 | 504 | switcher | 6 | 1,806 |
| input | 4 | 652 | tray | 2 | 1,380 |
| integrations | 9 | 2,274 | update | 2 | 189 |
| launcher | 19 | 5,088 | widgets | 22 | 8,818 |
| main | 1 | 54 | windowing | 22 | 7,282 |

## 最大 20 个文件变化（基线主入口 vs 最终入口 & 现前 20 排名）

| 基线文件 | 原行数 | 现入口 | 入口行数（fmt 后） | 关联文件数 | 现前 20 文件 | 行数（fmt 后） |
| --- | ---: | --- | ---: | ---: | --- | ---: |
| `src/dock.rs` | 5,463 | `src/dock/mod.rs` | 1,453 | 23 | `src/widgets/paint.rs` | 1,551 |
| `src/genie.rs` | 3,966 | `src/animation/genie.rs` | 723 | 16 | `src/dock/mod.rs` | 1,453 |
| `src/widgets.rs` | 3,695 | `src/widgets/mod.rs` | 760 | 11 | `src/stage/probes.rs` | 1,400 |
| `src/stage.rs` | 2,813 | `src/stage/mod.rs` | 782 | 14 | `src/dock/controls/paint.rs` | 1,320 |
| `src/gfx.rs` | 2,434 | `src/rendering/gfx.rs` | 134 | 15 | `src/i18n.rs` | 1,228 |
| `src/menubar.rs` | 2,387 | `src/menubar/mod.rs` | 692 | 10 | `src/windowing/shell.rs` | 1,033 |
| `src/flyout.rs` | 2,031 | `src/flyout/mod.rs` | 1,002 | 4 | `src/tray/mod.rs` | 1,014 |
| `src/quick.rs` | 2,026 | `src/dock/quick/mod.rs` | 403 | 6 | `src/flyout/menu.rs` | 1,010 |
| `src/fly_settings.rs` | 1,681 | `src/settings/fly_settings.rs` | 931 | 3 | `src/flyout/mod.rs` | 1,002 |
| `src/main.rs` | 1,669 | `src/main.rs` | 54 | 26 | `src/flyout/glass.rs` | 978 |
| `src/dock_controls.rs` | 1,605 | `src/dock/controls.rs` | 662 | 3 | `src/settings/fly_settings.rs` | 931 |
| `src/stage_probes.rs` | 1,487 | `src/stage/probes.rs` | 1,400 | 1 | `src/widgets/tests.rs` | 931 |
| `src/fly_cc.rs` | 1,346 | `src/menubar/fly_cc.rs` | 698 | 3 | `src/platform/wireless/providers.rs` | 886 |
| `src/apps.rs` | 1,236 | `src/launcher/apps.rs` | 641 | 9 | `src/diagnostics/mod.rs` | 882 |
| `src/i18n.rs` | 1,210 | `src/i18n.rs` | 1,228 | 1 | `src/dock/paint.rs` | 877 |
| `src/config.rs` | 1,198 | `src/config.rs` | 661 | 5 | `src/widgets/lighting.rs` | 876 |
| `src/snow.rs` | 1,145 | `src/animation/snow.rs` | 593 | 3 | `src/widgets/fly_widgets.rs` | 800 |
| `src/switcher.rs` | 1,132 | `src/switcher/mod.rs` | 699 | 5 | `src/stage/mod.rs` | 782 |
| `src/wireless.rs` | 1,127 | `src/platform/wireless/mod.rs` | 138 | 3 | `src/stage/tests.rs` | 775 |
| `src/picker.rs` | 1,097 | `src/windowing/picker.rs` | 523 | 7 | `src/widgets/mod.rs` | 760 |

## 并行开发体系与公共冲突区变化

- **局部 `AGENTS.md`**：由交接时 5 份补齐至 **22 份**（覆盖全部核心功能区，均已明确负责/不负责边界、状态所有者、允许依赖、资源生命周期与必跑测试）。
- **独立并行区域**：至少 **14–16 条**实现线可独立修改各自文件边界（Dock 项目/控制条/轮盘、菜单栏/控制中心、启动器、Stage、Genie/降雪动画、窗口总览/预览、桌面组件、便签、设置、渲染、切换器、平台设备、输入、更新、诊断、集成）。
- **仍需单人串行集成的公共热点文件**：`src/main.rs`（54 行）、`src/runtime/{events,dispatch}.rs`、`src/config.rs`、`src/dock/mod.rs`、`docs/module-paths.json` 与共享 Win32 消息定义。
- **后续可选细化**：`widgets/paint.rs`、`dock/controls/paint.rs`、`i18n.rs`（词典文件）及剩余 219 条非高风险风格/复杂度 Clippy 项（如 `chunks_exact_to_as_chunks`、`field_reassign_with_default`）可在未来常规迭代按需演进。
