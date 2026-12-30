# OVERDRIVE · 运行中进程的资源观测

**用途仅限核对采样方法和当前资源量级。** 2026-12-26 14:00:05 UTC 开始，既有 MacDock PID 53200，已运行约 3.5 小时，12 个约 5 秒的区间共 60.584 秒。THUNDERSTORM 与开发工作并行，交互、窗口、特效和电源配置未受控，未读取用户配置。无法将这次记录归类为静置或活动基线，也无法用于 OVERDRIVE 构建前后或竞品对比。

- Windows 11 家庭版 10.0.26300，Core Ultra 7 251HX，18 个逻辑处理器，系统可见 16,119,948 KiB 内存。Intel Graphics、RTX 5060 Laptop GPU、OrayIddDriver。显卡驱动回报一个 240 Hz 项，不能据此推断应用呈现速率。
- 运行路径核对为 `D:\MacDock-Preview-V2\macdock.exe`，磁盘文件 SHA-256 为 `25253EC005D4FA68B6D8B79A52F19F06C8302BACEC4E261D78373FE7CE65FB13`，未推断对应提交。原始日志保存在工作树外的 `../resources/ambient-v1.json`。先前试采 `ambient.json` 存在空值被序列化为空对象的问题。下表仅取修复后完整重测的数据，已核对点数、空值与时钟顺序。

| 进程指标 | 实测 | 有效记录 |
|---|---|---:|
| CPU，占整机 | 全程 0.291%，区间 0.017%–1.344% | 12 |
| 工作集 | 56.26–87.49 MiB，末值 58.58 MiB | 13 |
| 私有字节 | 34.02–93.75 MiB，末值 36.62 MiB | 13 |
| 句柄、线程 | 789–834、27–29 | 13 |
| 专用、共享显存 | 186.31–193.52 MiB、0–0.29 MiB | 12 |
| GPU 引擎利用率 | 此 PID 未返回有效引擎实例，未知 | 0 |
| 进程传输量 | 读 3,306,911 B，写 179,000 B | 1 段 |

第 10.48 秒采样点的私有字节约为 93.75 MiB，第 20.51 秒回落至 38.41 MiB。没有动作标记，无法定位原因，也无法据此判断长期泄漏。冷启动、热启动、图标加载时间、后台唤醒、物理磁盘读写和真实输入到显示的延迟仍待测。

## 独立侧栏活动样本

2026-12-26 15:49 UTC 单独跑 777382c 的 Release native_flow。主机与上表一致，测试文件 SHA-256 为 `7F2D8E47D0E7D795F53C641E32B91ED9BE4B515BAB4941041B7C17B06287264B`。隔离测试进程反复提交画面，不按现实 2 秒轨迹节拍等待，混合完整与优化绘制。另有每 30 秒一次的长测在运行。不能把这次耗时用来判断空闲负荷、日常使用功耗、帧率或对比竞品。

- 6552 个绘制样本，3276 对布局相同。完整进程墙钟 17.734 s，内核态和用户态共 16.484 CPU 秒。[活动采样](gpu-sample.csv)覆盖其中约 9.89 秒，共 10 点。18 个逻辑处理器按首尾增量折算为整机 5.21%。工作集 20.21–23.07 MiB，私有字节 4.41–7.26 MiB，线程 7，句柄 209。I/O 读取的首尾另计，在稍宽时段内读 0 B、写 2484 B，包含测试输出。
- 在受测进程活动时按同一映像、PID 与启动时间核对身份。Get-Counter 的 GPU Engine 和 GPU Process Memory 类别可见，PathsWithInstances 中对应 PID 各有 0 项。CIM 的同名引擎、进程内存计数查询也没有返回此 PID 的实例。CSV 中 engine_n 是有效实例数。GPU 利用率、专用和共享显存留空，不能把 DWM 的消耗记作本进程耗用。不能据此判断 GPU 为零。
- 复测时单独运行一次 [native_flow](iteration-2.md)，不要在正式帧计时轮次加采样器。仅找名称和路径匹配该测试文件的进程，用启动时间排除 PID 复用。按 1 秒间隔同时取 10 组 Process.TotalProcessorTime、WorkingSet64、PrivateMemorySize64、Threads.Count、HandleCount 和下方脚本列出的三个 GPU 计数。保留实际 Stopwatch 读数。首次采集 GPU 计数可能增加间隔。没有实例时继续采其他项目。机器全局帧时间需要在负责人可见桌面验收。

## 复跑和解释

在 Windows PowerShell 5.1 或 PowerShell 7 的 Windows 主机上，从独立工作树根目录执行。先确认受测的是目标构建，使用已存在的输出目录和全新文件名。下例只允许一个同名进程，多个实例时须按路径和进程号明确选择。

```powershell
$targets = @(Get-Process -Name macdock)
if ($targets.Count -ne 1) { throw 'Check target process and path.' }
$targets[0] | Select-Object Id,Path,StartTime
$log = Join-Path $env:TEMP ("macdock-ambient-" + (Get-Date -Format yyyyMMdd-HHmmss) + ".json")
.\tools\overdrive\sample.ps1 -ProcessId $targets[0].Id -ImagePath $targets[0].Path -OutputFile $log -Samples 12 -IntervalSeconds 5 -Scenario ambient
```

- 脚本按进程名、路径和启动时间核对身份，读取磁盘映像散列，拒绝覆盖现有日志。采样不启动应用，不采集屏幕、窗口标题、命令行或用户配置，也不改变桌面设置。错误进程与已有输出文件拒绝路径已在 Windows PowerShell 5.1 验证。
- 首点记录累计值。CPU 占比按进程 CPU 时间增量除以单调时钟实际间隔和逻辑处理器数，整段均值按总时长计算。工作集含共享页。私有字节包括当前未驻留的提交量。各项范围仅覆盖采样瞬间。
- GPU 用计数器匹配此 PID，显存按可见实例合计，利用率报告有效引擎中的最大值。计数器不可用或本地化名称不匹配时保留空值，可用 `-SkipGpu` 关闭探测。显存读数不能代表帧数、带宽或功耗。
- 进程 I/O 为首尾两次系统累计传输字节的差，采样窗口略宽，可能含缓存、网络和设备流量，无法据此判断物理磁盘负载。5 秒采样不能检测逐帧延迟和后台唤醒。
- 正式 A/B 需使用隔离桌面，固定系统版本、电源、分辨率、DPI、刷新率、窗口数量、台前调度、动画、特效与同一份脱敏配置。等待无关编译完成后，交替测试两构建各三次。预热后分别使用 `-Scenario idle -Samples 60` 静置和 `-Scenario active -Samples 60` 重放同一操作序列，均按 5 秒间隔。场景标签由操作者指定，脚本不会控制桌面或推断场景。长测可用 `-Samples 2880 -IntervalSeconds 10` 记录 8 小时，退出时才写入文件，进程中途退出会中断本次采集。另用帧级追踪实测切换延迟、帧时间 P95/P99、唤醒与磁盘 I/O。
