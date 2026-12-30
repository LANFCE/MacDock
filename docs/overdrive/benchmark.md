# MacDock Benchmark · OVERDRIVE

> 以下性能和失败结论保留第一轮时间点。**后续见[第三轮复测](iteration-3.md)及[第二轮诊断和实测](iteration-2.md)**。旧 Release 断言已定位并复验，新增跨页折返和绘制对照。

2026-12-26，本地分支 local/overdrive-1226。样本均为本机数据。原始日志放在工作树上一级 evidence。归区后的代码入口见 [stage/mod.rs](../../src/stage/mod.rs)、[专项测试](../../src/stage/overdrive.rs)和 [隔离运行器](../../tools/overdrive/isolate.py)。版本边界见[进度记录](PROGRESS.md)。

## 结论与方法

- 功能基线为 `eba48d3`，对照 A 是 `79fb6a6`（为原表达式提取可测试的入口，未修复），候选 B 是 `20b711b`。A 的编译结果和调试构建都实际复现两项缺陷。调试和优化构建分开报告。故障复现不计为通过。
- 系统为 Windows 11 家庭版 10.0.26300，Core Ultra 7 251HX，18 个逻辑处理器，约 15.37 GiB 可见内存，Intel Graphics 和 RTX 5060 Laptop GPU。实验桌面 1920×1080、缩放 1.0，屏幕物理呈现率未测。Rust 1.100.1，x86_64-pc-windows-gnu，离线锁定依赖，未引入新库。应用进程与用户配置没有切换。
- 进程采样见[资源观测](resources.md)。运行中版本共载 60.584 秒，CPU 占整机均值 0.291%，工作集 56.26–87.49 MiB，私有字节 34.02–93.75 MiB。GPU 引擎采集缺值。未控制其他用户活动，不能当作隔离空闲、游戏、A/B 或竞品基线。
- 新测试只在独立的 Win32 桌面创建自己的临时窗口。程序未切换用户输入桌面。测试进程主动核对桌面名，使用临时配置，并禁用传统脚本的可选取屏参数。激活请求使用 `launch(false)`，不向系统发送模拟按键。实验包含 DWM 缩略图和 Win32 窗口状态，不能证明肉眼无闪烁、手势触感好或显示器真正接收每一帧。

## 两个修复

1. 原侧栏正常重排按窗口移动放大状态，但弧形浏览经过非重排路径，放大和速度仍留在原数组下标。现在仅在展开浏览且 ID 序列有变化时，用 HWND 和 PID 将放大值及速度移交给相同窗口，移出列表的项不再传给替补。最多五项，无新堆缓存。未解决同一进程复用相同 HWND 的所有情况。
2. 原折返通过缩放时间步切换 0.88 和 0.79 倍速度，导致同一个内部速度在反向瞬间对应不同的真实速度。现在使用临界阻尼解，响应系数为 24 乘方向倍率，速度用真实秒表示，收敛速度阈值同步缩放。其余弹簧保持旧参数。展开 50 ms 后立即折回，以 0.1 ms 单边差分测得 A 为 7.7587 → 6.9463，B 为 7.7587 → 7.7382。B 反向展开为 −6.9648 → −6.9451。单位是每秒相对进度。有限差分包含加速度，非零差不等于瞬时跳变，验收差值小于 0.08。本项适用于侧栏，不代表完整窗口飞行动画。

60 / 90 / 120 / 144 / 165 / 240 Hz 采用固定事件时刻切分积分步长。688 ms 内翻转目标 14 次，三分之一秒时各轨迹位置与参考差小于 0.00001，最后收敛，关闭动效可立即到目标。另比较两个方向无打断时每个时刻的位置、速度和结束帧，未改原时长。这里只验证运动方程，未通过 Windows 消息计时器驱动这些模拟频率。

## 构建和回归

| 用例 | A 或原基线 | 最终 B |
|---|---|---|
| 默认 debug 全量 | eba48d3，316 通过，104 忽略 | 321 通过，106 忽略，零失败 |
| 默认 release 全量 | 未跑全部 | 321 通过，106 忽略，零失败 |
| 五项新增默认测试 | 已复现悬停错位及速度跳变，其他未作逐项 A/B | 全通过，含窗口关闭后相同 HWND 不同 PID 重建 |
| 原 stage_live，release | 失败于 r.scratch.is_none() | 同一断言失败。已过位置修复、全屏阻断、深页收拢和中途折返，后续断言未执行 |
| native_arc，release | 每轮 150/300 错位 | 6 轮共 0/1800 错位，300 次每轮均检查命中和缩略图来源 |
| native_switch，release | 未运行 | 7 窗口、22 次请求、目标中途关闭和手动最小化保护通过 |

初跑两边的 png_roundtrip 与 packaged_icons 都找不到固定的 target 输出目录。原因是把 Cargo 构建目录独立放在工作树外，两个测试仍往树内 target 写。创建空目录后原样重跑。关闭目标的测试初版选到了已经在前台的窗口，未形成待切换状态，改用真实后台组并断言已标记后才计入结果。构建存在既有警告，未把它们静默关掉。

综合用例失败与基线相同。侧栏动画释放临时绘图表面的检查仍未达到要求，单次失败不足以证明泄漏。THUNDERSTORM 的进度记录 14:09 UTC 提到其自身 st2 有五卡收拢修复并通过该项，它使用不同源码与时钟，不能抵消本分支失败。保留断言，等待负责人协调联调，不移植或重复修改另一任务的补丁。

## 计时结果

`native_arc` 每轮 9 个窗口，分 3 组各 100 次在滚动位置 2.49 / 2.51 间往返，每组前 20 次预热，保留 240 次。人为固定同一张卡片的放大值和速度，隔离翻页身份问题。每次从调用 Rail::paint 到返回计墙钟，包含绘制与提交，不含下一次屏幕扫描。按最近秩报告 P50、P95、P99，毫秒。每轮结束记录 GDI/USER。A 的退出码 101 只接受最后 150 对 0 的既定失败，候选任意失败都终止比较。复跑器检查样本量和桌面参数。
[逐轮 CSV](runs.csv) 为本次自身编译结束后的交替 A B B A A B 和反向 B A A B B A 两组，共 12 轮。顺序为事先确定，其他桌面负载未锁定。下表是各组中每轮分位数的中位数，不能视为合并所有帧后的分位数。

| 顺序 | 构建 | P50 ms | P95 ms | P99 ms | 错位次数 |
|---|---|---:|---:|---:|---:|
| ABBAAB | A | 2.5640 | 4.4229 | 6.7403 | 450/900 |
| ABBAAB | B | 2.7770 | 5.5935 | 6.8121 | 0/900 |
| BAABBA | A | 2.7555 | 5.6991 | 7.6142 | 450/900 |
| BAABBA | B | 2.6099 | 5.7510 | 6.7081 | 0/900 |
| 两组各 6 轮 | A | 2.660 | 5.252 | 7.293 | 900/1800 |
| 两组各 6 轮 | B | 2.693 | 5.672 | 6.807 | 0/1800 |

候选 P95 变长约 0.42 ms，P99 变短约 0.49 ms。两组中位数方向不完全一致，且两版本在一半样本中的放大位置本来就不同。此前和编译并行的一组 `20b711b-ab` 的 A/B P95 分别为 5.9761 / 5.4422 ms，与编译后趋势相反，单列不混算。能确认的是错位消失，无法认定性能领先。240 Hz 的整帧预算只有约 4.17 ms，绘制提交 P95 已超过它，实屏高刷未通过验收。下一步单独记录 DWM 缩略图创建、边缘绘制和表面提交三段，先确认哪一段在尾部样本中占主导。每轮收起时 GDI/USER 均为 33/23，未见本项计数递增，不排除其他泄漏。

优化版 `native_switch` 的 22 次请求在 728.4 ms 内完成，包含 A/B/A、连续同目标和固定种子多目标。处理请求耗时 P50 / P95 / P99 为 0.4376 / 1.1593 / 1.4139 ms，112 次 motion_tick 耗时为 0.1089 / 0.2683 / 0.3916 ms。最终选择零基序号 3，只有其为非最小化状态，其他六个带标记且最小化，待切换和动画对象均清空。系统实际前台未匹配任何临时窗口，测试没有请求抢焦点。测试走 select、redirect / start 和 launch(false)，未经过真实鼠标按下和系统显示。后续验证阻断中取消、显式释放后各窗口原尺寸、销毁待选目标、手动最小化不接管。GDI/USER 为 27/19 → 27/21，关闭目标后 24/18，销毁夹具后 6/2。此数值受窗口数量影响，不用于断言长期无泄漏。

调试版同一 `stage_live` 在隔离桌面另跑通过，覆盖了 80 次切换、移动命中、慢交接、反向、最大化保留和 25 次重开。关闭调度后 GDI/USER 回到 27/18，25 次重开前后均 66/60。调试版 40 次悬停耗时 2185.94 ms，优化版 71.74 ms。测试同时用了模拟的 16 ms 步长和真实时间，可能来不及结束重排，需在同一时钟下进一步定位。保留原断言和两份结果。

## 复跑

在 Windows x64、GNU Rust、w64devkit 环境从工作树根运行，需可用的 Cargo 包缓存或本地 vendor。使用 `cargo test` 生成的本仓测试程序，不能把应用 exe 传给运行器。示例按本机目录写，测试输出每次用新目录。隔离桌面创建失败时应停止该项，不能回退到当前桌面。

[插桩快照](../../tools/overdrive/README.md)的 Cargo 包名和版本号相同。下方函数依照目录名隔离构建产物，请为每个快照使用唯一的新 ID，并保留 `--target-dir`。复用其他快照的产物可能得到上一套探针，务必按完整测试名检查生成的二进制。

```powershell
$env:Path = "D:\MacDock-build\rustup\toolchains\stable-x86_64-pc-windows-gnu\bin;D:\toolchain\w64devkit\bin;$env:Path"
$env:RUSTFLAGS = '-C link-self-contained=yes'
$env:CARGO_BUILD_JOBS = '1'
$root = (Resolve-Path ..).Path
$env:CARGO_HOME = Join-Path $root 'cargo'
$env:CARGO_TARGET_DIR = Join-Path $root 'od-verified'
$localTarget = Join-Path $env:CARGO_TARGET_DIR (Get-Item .).Name
New-Item -ItemType Directory -Path target -Force | Out-Null
cargo test --offline --locked --target-dir $localTarget -- --test-threads=1
cargo test --release --offline --locked --target-dir $localTarget -- --test-threads=1
cargo build --release --offline --locked --target-dir $localTarget
function Get-OverdriveTestBinary([string] $Manifest, [switch] $DebugBuild) {
    $file = Get-Item -LiteralPath $Manifest
    $target = Join-Path $env:CARGO_TARGET_DIR $file.Directory.Name
    $options = @()
    if (!$DebugBuild) { $options = @('--release') }
    $records = cargo test --offline --locked --no-run @options --manifest-path $file.FullName --target-dir $target --message-format=json-render-diagnostics
    if ($LASTEXITCODE) { throw 'Cargo test build failed' }
    $tests = @($records | ConvertFrom-Json | Where-Object {
        $_.reason -eq 'compiler-artifact' -and $_.profile.test -and
        $_.target.name -eq 'macdock' -and $_.executable
    })
    if ($tests.Count -ne 1) { throw 'Expected exactly one MacDock test file' }
    if ((Get-Item -LiteralPath $tests[0].manifest_path).FullName -ne $file.FullName) { throw 'Unexpected manifest' }
    (Get-Item -LiteralPath $tests[0].executable).FullName
}
$exe = Get-OverdriveTestBinary .\Cargo.toml
python -B tools/overdrive/isolate.py $exe stage::overdrive::native_arc
python -B tools/overdrive/isolate.py $exe stage::overdrive::native_switch
python -B tools/overdrive/isolate.py $exe stage::tests::stage_live
```

下段复用本机保存的 A、B 测试快照。新对照若两个版本均已修复，移除复现参数，两个版本都须零错位。脚本会拒绝已有输出目录。采样器命令另见[资源观测](resources.md)。

```powershell
$a = '../evidence/baseline-optimized.exe'
$b = '../evidence/final-optimized.exe'
$stamp = Get-Date -Format yyyyMMdd-HHmmss
python -B tools/overdrive/compare.py $a $b "../evidence/$stamp-forward" --reproduce-79fb6a6
python -B tools/overdrive/compare.py $a $b "../evidence/$stamp-reverse" --reverse --reproduce-79fb6a6
```

## 手工和后续自动化

| 项目 | 操作与记录 | 阻断条件或缺口 |
|---|---|---|
| 真实焦点与连续性 | 在隔离测试机用浏览器、终端、记事本和同应用多窗口，各做 30 组 A/B/A、A/B/C 和连续同目标。记录每次输入、首帧、最终系统前台、普通/最大化位置、组和缩略图 ID，结束后再等 2 秒查旧回调 | 错误焦点、残影、丢窗、跳变均阻断。尚无真实光学输入延迟、焦点与逐帧画面证据 |
| 生命周期 | 在展开 25%、50%、90% 分别手动最小化、最大化、销毁、同进程重建、显示模态框、停用调度。确认激活目标有效且只释放本程序收起的项 | 关闭目标已有隔离覆盖。原生开关、同 PID 复用和中途最小化/最大化仍待测 |
| 刷新、DPI、速度 | 单屏各 60/120/144/165/240 Hz 和可用附加档，双屏混刷、负坐标、100% 与 150% 缩放互移，切换中拔插、改分辨率和关闭动画。分别用呈现跟踪和高速录像核对输入到首帧、P95/P99、尾帧、合成丢帧及 CPU/GPU | 单独设置调度倍率未核实，不把数学参数当用户入口。跨屏和速度变更需实机 |
| 空闲与启动 | 干净测试账号固定配置，冷启动按重启分组，热启动重复 10 次，记进程创建到可点击、首图标与全部就绪时间。预热后各测 5 分钟空闲及循环交互，另取 8 小时趋势，记唤醒、磁盘、线程、句柄和 GPU | 禁止清工作集、关常用功能换数字。未测启动、图标延迟、实际磁盘、长期泄漏 |
| 兼容与恢复 | 独立测试机做视频、幻灯片、游戏、睡眠唤醒、Explorer 重启、正常退出、强制中止、损坏配置、升级失败和卸载，比较状态快照及 import 两次增量 | 用户后续更改被覆盖、残留自启、错位或找不回窗口均阻断。用户桌面未执行破坏性项目 |
| 可用性 | 从第一次解压到导入、打开调度、切组、撤回、退出，各记录点击数、等待、卡点和误触。每位新用户单列，不合并模拟数据 | 步数、学习成本、默认值理解和干净卸载无真人结果 |
| 竞品实测 | 获得合法安装与独立账号环境后，同机同系统同刷新率、相同窗口与功能、互斥运行、交替顺序复测以上公共路径。口径不一致的项拆开 | 未安装竞品，不填对方 CPU、帧率、切换耗时、领先幅度 |
