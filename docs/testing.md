# 发布候选版（RC）验证记录

## 1.0.1 紧急修复

[回归报告、性能对照与实机清单](hotfix-1.0.1.md) 覆盖程序提交 `6870c2b`。常规 Rust 测试 573 项、Python 测试 30 项、Release 隔离桌面 71 项通过。另有默认忽略项和待实机复核的应用场景，详见报告。

## 2026-12-29 本地日用复审（程序 16e49e5）

从 6c1c50e 接手。Windows x64 GNU。下文此前的 52 项记录属于上一版。

- 在隔离桌面复现了同步释放捕获造成的 down / cancel / up。调整入队次序后检查 down / up / cancel，并验证关闭只提交一次。
- cargo fmt --all -- --check、check --all-targets、Release 主程序和测试构建均通过。cargo test 常规 543 通过，181 默认忽略。Clippy 全目标成功，普通 141 条、测试 219 条（含 139 条重复）。编译仍提示 Swatches 未构造。
- tools/stability 25 项、tools/overdrive 5 项通过。Release 15 组隔离桌面 53/53（含换卡再拖、配置恢复与 192 次设置写入重启循环）。多屏 independent_widget_windows 需实机。未人为制造 WinRT 注册失败。
- 本机从仓库上级 logs 查看 codex-rc-*.log、codex-rc-dense2/reviewed.md。使用 python -B tools/stability/soak_dense.py <Release测试EXE> <新目录> 16e49e5 可复查。需 Windows 和本地 psutil。首轮预览仅 4 点，未过样本门槛。第二轮 C 2000 次成功登记缩略图，90 点中最初 328、348、398，之后 87 点都为 428。D 800 次合成循环，118 点 428–429。停止后 20 秒 77 点均 429，未回到建窗前水平。初始阶跃仍待长测，勿据此关闭 #43。
- 日用监测以 pythonw -B daily.py run <独立目录> <日用EXE> <版本> 运行。mark、stop 加同一目录可标记和提前结束。15 秒采样，标记后 120 秒内间隔 3 秒，GPU 约每分钟采样。重启 MacDock 后按 PID 与启动时间分段。系统重启、注销或关闭监测进程后不会自启，已有数据可用 daily.py report <目录> 汇总。

## 上一版验证记录

最终候选代码提交为 `8ee770c`（标签 `local/wave4-audited`），`src` 树对象 `7fa8200bd91a3ec3478c5dd61e706fdb54af70fa`。Windows x64 GNU 离线工具链，锁定 `Cargo.lock`。常规测试、离屏夹具、受控隔离桌面和实机验收严格分开记录。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | **通过**（退出码 0，全仓 204 个 `.rs` 文件已于 `d7ca973` 独立机械格式化） |
| `cargo check --locked --offline --all-targets` | **通过**（普通目标 1 条警告、测试目标 1 条重复警告：仅 `src/settings/schema.rs:376` 的 `Row::Swatches`，因被既有单测断言匹配而保留） |
| `cargo clippy --all-targets --locked --offline --no-deps --message-format=json` | **通过**（`errors: 0`、`correctness: 0`、`high_hits: 0`——原 29 条高风险项全部清零；去重告警由 263 降至 **219**，其中 `chunks_exact_to_as_chunks` 96、`field_reassign_with_default` 29、`too_many_arguments` 27、`type_complexity` 14 占 75.8%） |
| `cargo test --locked --offline` | **542 通过，0 失败，180 默认忽略**（较交接基线 519 新增 23 项常规测试与 5 项隔离/压测 ignored 项） |
| `cargo build --release --locked --offline` | **通过**，产物 `../target/release/macdock.exe`（4,259,840 字节，SHA-256 `A9C42720A68D4107B4D52981F3ED37E941DA850851FCBAF8382EDB575B4C635D`），未覆盖日用程序 |
| `python -B -m unittest discover -s tools/stability` | **21 通过** |
| `python -B -m unittest discover -s tools/overdrive` | **5 通过** |
| `python -B tools/stability/architecture.py` | **通过**（`unmapped_current: []`、`unknown: []`） |
| `python -B tools/stability/control_center.py --report` | **通过**（退出码 0） |
| `git diff --check` | **通过** |

## 最终 Release 隔离原生终验（52/52 全部通过）

使用同一最终 Release 测试二进制（`SHA-256: 66A595BE8FBEA685DC18C034BE934C3EE0E9177C8D20A6F5133CA0B962575EED`），在临时创建的未激活私有 Windows 桌面上串行执行 `tools/stability/native.py` 全部 **15 组共 52 项**测试：

- **`stage`（15/15 通过）**：含 `native_flow` 长流程、`native_arc`、`native_dpi`、`native_badge_targets`（16 组矩阵 `52,416` 次采样 0 漏判 0 错判）等全套 Stage 原生回归。
- **核心 11 组（32/32 通过）**：`rendering overview animation widget-input stage-input shutdown storage display input app-menu dock`（含 DIB/WGC/读回、缩略图降级、动画中断反向、捕获归属、配置恢复、候选框定位、应用列表右键 `apps_context_live`、托盘释放、全屏与自动隐藏）。
- **Wave 2 新增 3 组（5/5 通过）**：`widget-safety`（`widget_context_menu_and_drag_reject_external_layout_changes`、`widget_editor_rejects_external_layout_replacement`、`hidden_widget_primary_handoff_live`）、`tray-accounting`（`native_tray_pixels_live`，1536 次 GDI `4 → 4`）、`settings-layout`（`stage_preview_switch_fits_with_the_widget_editor`，Release 2.35s）。

## 180 项 `#[ignore]` 测试分类口径

Wave 2 对当时 179 项 `#[ignore]` 完成全量互斥 5 类审计（详见 `../logs/agent-d-ignored-audit.md`），Wave 2 后新增 1 项隔离多阶段压测夹具 `diagnostics::soak_tests::multi_phase_resource_soak_live`（亦已在 Wave 3 静默窗口实测通过，未并入日常 `native.py`）：

1. 已由 `native.py` 覆盖：**52**（本轮全部 Release 实测通过）。
2. 可安全新增自动化候选：**31**（以 `stage::probes::*` 28 项为主，尚未逐项实跑）。
3. 需硬件 / Win10 / 环境门控：**25**（如 `MACDOCK_TEST_WIN10`、WGC 离屏、字体资源等）。
4. 需真实客户端 / 个人数据 / 网络 / 全局桌面：**20**（QQ/微信/网易云/浏览器多资料/OAuth/全局键盘钩子等）。
5. 视觉快照 / 微基准 / 人工交互：**51**（PNG 快照对比、人工检查等）。
6. 多阶段压测夹具（Wave 2 新增）：**1**（`multi_phase_resource_soak_live`，已在 `d7ca973` 静默窗口完成 509.2s 实测）。

## 独立审查与未验证边界

- **Wave 4 独立全仓代码终审**（`../logs/wave4-final-code-audit.md`，基线 `d7ca973`）：P0=0、P1=1（已于 `8ee770c` 修复并补单测）、P2=4（其中 `providers.rs` 临时文件碰撞已于 `8ee770c` 修复，其余 3 项记录为低风险）、P3=5。
- **尚未验证**：真实 Win10 22H2、物理多显示器热插拔/高刷新率、RTX 3060 Laptop 7 小时真实桌面前台场景、真实输入法（微软拼音/百度输入法）、真实 QQ/微信/网易云/Wallpaper Engine/FluidCursor 客户端、管理员 UIPI 差异、真实签名与线上更新发布流程。

详见 [实机验收清单](windows-acceptance.md) 与 [性能与资源记录](performance.md)。相关日志保存在工作区外层 `../logs/`。
