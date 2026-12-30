# 第二轮 · 收拢折返、Release 失败和 P95 归因

2026-12-26。所有改动和测试都在 local/overdrive-1226，环境与[第一轮](benchmark.md)相同。独立 Win32 桌面从未激活，诊断程序只操作自己创建的窗口和内存中的像素。共同源码为 eba48d3，第一轮修复为 20b711b，574bf76 与其产品源码相同。未联调 THUNDERSTORM，未切换用户版本。

## 为什么 Release 失败

旧综合用例（574bf76 的 `src/stage.rs`，现对应[台前调度测试](../../src/stage/tests.rs)）先从深页收回，再跑 40 帧悬停和 25 帧退出。它为弹簧逐帧回拨 16 ms，重排却用真实时钟。原版从五张变四张时即便剩余顺序未变也触发半个卡位的补位，前一段重排还可能同时存在。对 574bf76 隔离插桩，观察释放断言前最后一帧。旧用例始终保留 `scratch.is_none()` 判据。

| 构建与控制 | 悬停开始时行运动年龄 | 65 帧真实用时 | 断言时行状态 | 结果 |
|---|---:|---:|---|---|
| Release，原计时 | 131.039 ms | 177.224 ms | 已走 308.256 ms，首行偏移 −0.01199，透明度 0.98237 | 仍在绘制，断言失败 |
| 同一 Release，只给行使用同一模拟时间 | 141.356 ms | 192.417 ms | 已结束，四行偏移为 0，缓冲已释放 | 通过 |
| Debug，原计时 | 已结束 | 3799.287 ms | 已结束，缓冲已释放 | 通过 |

第一行位移为负，延后 3 × 14 ms 开始，再跑 285 ms，总计 327 ms。失败时还剩 18.744 ms。其他弹簧速度均为零。这个断言失败没有提供持续泄漏的证据。原始观测分别在 `../evidence/p1-live-real.log`、`p1-live-clock.log` 和 `p1-debug-live.log`。

检查点 efa03d0 只调整测试时间。每一帧让在途行运动按此前已经过的时间再前进 16 ms，与原悬停的 1040 ms 在同一尺度。额外检查不得重新发起重排，行运动和悬停速度都必须结束。没有增加等待、强制清空或修改产品时钟。优化构建首次及四次重复均通过。另用 `native_row_clock` 交换两个窗口完成一次真实重排，全程使用实际时间，检查运动中保留缓冲，结束时释放。b466ed5 的优化构建在 31 帧后结束，实测 339.173 ms。五张变四张时的额外补位仍由 THUNDERSTORM 处理。

## P95 上升是否由悬停继承引起

第一轮两套独立构建的逐轮 P95 中位数为 5.252 和 5.672 ms。旧版有半数帧放大了不同窗口，运行负载也未锁定，原始样本没有分段数据。无法给历史的 0.420 ms 差值分派唯一原因。

为拆分原因，使用 [profile_build.py](../../tools/overdrive/profile_build.py) 从 574bf76 导出测试快照，加入 11 段时钟，用[同一进程](../../tools/overdrive/profile_arc.rs)做两组交叉对照。每个区块 20 帧预热、100 帧计时，每组 16 区块，顺序为 ABCDDCBABADCCADB 和 DCBAABCDCDABBADC。每种模式每组 400 帧。均有 5 个 DComp 投影。下表只列耗时 P95，最后一列按每个模式实际最慢的 20 帧选样后，数其中哪段时间最长。分段分位数不能相加。

| 模式 | 第一组 ms | 第二组 ms | 两组最慢样本中绘制为最大段 |
|---|---:|---:|---:|
| A 关闭悬停搬移，保留错位 | 5.9699 | 6.1265 | 38/40 |
| B 正常按窗口搬移 | 5.8757 | 5.0027 | 40/40 |
| C 计时前摆好与 B 一致的放大姿态，计时时关闭搬移 | 5.2601 | 5.4195 | 38/40 |
| D 同页运动，避免换入新缩略图 | 4.6865 | 6.7659 | 40/40 |

[逐段数据](phase-runs.csv)以微秒为单位。[统计方法](../../tools/overdrive/profile_report.py)检查 B/C 的帧序号、槽位和卡片边界一致。B 的映射区间 P95 为 0.5 和 0.8 **微秒**，低于历史差值两个数量级。B 与 C 的差值在两组中方向相反。B 最慢 5% 的平均绘制用时分别为 5.222 / 6.335 ms 和 4.726 / 6.074 ms，约占该组慢帧总时间的 82% 和 78%。同页 D 也出现较慢样本。现有证据指向绘制是优化重点，未复现悬停映射带来的稳定退化。整段包括软件卡片、图标及缩略图属性提交，后续通过只改变卡片绘制做对照。墙钟包含线程被抢占的时间，未测量实际呈现延迟。

## 收拢中再次展开

b466ed5 处理仍有五张的弧形视口。普通重排按槽位差计算，弧形坐标额外带有页原点。分页本身改变槽位，这个位移被重复计算，反向展开又会重置进行中的行运动。现在区分窗口相对顺序未变的分页与真实换位，分页时保留同一窗口的悬停值和速度，真实换位时换算旧页坐标并继续行运动。即将从顶部移出视口的卡片按距边缘的距离淡出，保证折返使用同一透明度。保留普通重排曲线、时长与焦点路径。

| 独立测试 | 之前 | b466ed5 |
|---|---|---|
| native_fold，四个分页边界 × 三种展开比例，滚动量差 0.0002 | 中心卡垂直跳动 41–124 px。立即回转时边缘不透明度从 0 跳到约 25%–75% | 12 组最大 0 px，视觉或命中错误 0，反向回到原尺寸与放大速度 |
| native_fold_reorder，先交换两个窗口，运动中翻页再立即反向 | 首版单纯分页修复仍跳 99 / 28 px | 0 / 0 px，保留当帧偏移并最终收敛 |
| 全量默认测试 | 第一轮 321 通过、106 忽略 | Debug 和 Release 各 322 通过、109 忽略。另跑 5 项隔离用例及两次优化版综合用例通过 |

## 绘制优化与可复验结果

6e6685d 将原软件阴影、边框和卡片底色绘制移入 [card.rs](../../src/stage/card.rs)。当矩形的两侧都是直线，且当前绘图表面从该行直到阴影尾部的输入字节逐行完全相同，只合成一次中段，再从下向上恢复底部圆角、阴影和边缘。没有增加常驻位图缓存。短卡、竖向模式、超出边界、下方有前卡或弧形点击遮罩改变背景时，仍走完整合成。未减少可见投影、窗口数、动画帧或背景层。

- 早期实验在 3200 组中有 2 个横向裁剪案例的 4 个字节不同，最大单字节误差 1。保留其中一例为回归，裁剪路径禁止缩短。另测存在单个不同背景字节的情况。
- 对[产品代码](../../src/stage/card/tests.rs)运行 32000 组常规与 2400 组大尺寸、高坐标样本。相同几何按完整高度与优化路径逐字节比较。快速分支分别命中 8097 和 2304 组，累计节省中段 1701089 行，零差异。两组的形状分布有意不同，命中率不能外推为用户桌面的真实比例。
- 在独立桌面创建 13 个临时窗口，覆盖单卡、双卡、三卡、展开、收起、部分显露、滚动和悬停。DComp 与平面备用路径分别在逻辑比例 1、1.25、1.5、2 下跑 48 对完整侧栏视图。原始软件表面和独立图标表面共 384 对、1021554048 字节逐一相同。未读取用户屏幕，未比较 DWM 将真实窗口叠加后的显示器像素。
- Release 默认用例 324 通过，111 忽略。另运行大样本像素、原生像素和真实时钟用例。相关日志为 `band2-raster.log`、`band2-pixels.log` 和 `band2-wall.log`。

### 交叉对照

两组对照均使用 1920×1080、缩放 1.0 的同一设备。所有版本都已修复悬停继承。每轮 3 × 100 次跨页，预热后保留 240 帧。每轮完成后才查询该测试进程的内核加用户态 CPU 用时，包含建窗、预热、校验和销毁，排除 DWM 进程。无其他 OVERDRIVE 编译并行，系统其他负载不受控。时间为每轮分位数的中位数，单位毫秒。没有把各轮样本池混合求分位数。

| 问题 | 源码 | 轮数 | P50 | P95 | P99 | 整个测试进程 CPU |
|---|---|---:|---:|---:|---:|---:|
| 只改绘制，A | b466ed5 | 12 | 3.2172 | 6.0019 | 7.2451 | 1109.375 |
| 只改绘制，B | 6e6685d | 12 | 1.9384 | 4.0741 | 5.2229 | 742.188 |
| 对比第一轮修复，A | 20b711b | 6 | 3.0454 | 5.7713 | 7.2186 | 1078.125 |
| 对比第一轮修复，B | 6e6685d | 6 | 1.9034 | 3.8435 | 4.8721 | 742.188 |

[绘制对照逐轮数据](paint-runs.csv)为 ABBAAB / BAABBA 两次循环，[第一轮修复复测](recheck-runs.csv)为单次循环。直接对照中 12/12 对相邻测试 P50、P95、P99 和进程 CPU 用时均下降，差值中位数分别为 −1.261、−1.617、−1.889 和 −359.375 ms。单轮最大耗时只有 10/12 对下降。另一组复测 6/6 对 P95、P99 均下降。两组共 10800 次翻页无错位，绘制对照每轮收起后 GDI/USER 为 33/23。该负载是快速反复越过单一边界。P99 仍高于 240 Hz 约 4.17 ms 的预算，不能替代真实输入到显示、整屏流畅性或竞品实测。

## 部分显露时翻页

实测侧栏刚出现或正在隐藏时，卡片带有按槽号错开的进度。即使滚动只变化 0.0002 个卡位，实际窗口槽号也会改变。旧路径在 96 组构造中有 76 组符合可见条件，其中 72 组位移或透明度超过容差，水平跳动最多 26 像素，最大透明度差 0.0455。

3012d27 将入场错峰绑定到连续滚动的视口原点，首尾和窄屏保持原槽序。固定 96 对输入全部验证，包括画面之外的坐标，不因 80 组满足可见条件而删减样本。横向最大差为 0 px，透明度最大差 0.000009。额外检查六个停留位置的错峰值、384 对软件表面、真实重排和 3 次优化版综合用例。默认 Release 套件 324 通过、112 忽略。

7 窗口切换夹具在 736.6 ms 内提交 22 次意图，提交耗时 P50/P95/P99 为 0.6268/1.4728/4.1656 ms，112 个 motion_tick 为 0.1218/0.2879/0.4429 ms。最终选择序号 3，其他窗口由夹具最小化，再恢复。目标销毁后无待处理意图，手动最小化状态保留。测试并未请求系统前台，foreground_fixture 为 None。这是单轮，不能据此比较输入性能，也不能替代 THUNDERSTORM 的 Flight、焦点和慢线程回归。

## 连续滚动与折返回放

c6edd55 的[回放](../../src/stage/overdrive/flow.rs)用 12 个临时窗口、21 次输入，在每个动作的精确时刻切分动效积分。每条轨迹模拟两秒，连续改变滚轮目标与折叠意图，最后校验展开完成与滚动停止。每个时钟分别跑完整高度、复用直边两种绘制，第二轮反转频率和绘制顺序。每次从 Rail::paint 调用到返回取实际墙钟，包含 23 次页变化。对每个位置同时核对窗口、缩略图来源、放大值、放大速度、命中和最后状态。每对路径检查槽矩形与透明度位模式一致。这不是物理显示器按这些频率运行，也没有在系统里改刷新率。

| 采样 Hz | 每种路径帧数 | 满高度超预算 | 优化后超预算 | 优化后两轮 P95 ms |
|---:|---:|---:|---:|---|
| 60 | 240 | 0 | 0 | 4.275 / 4.801 |
| 90 | 360 | 0 | 0 | 5.347 / 4.526 |
| 120 | 480 | 12 | 0 | 4.681 / 5.131 |
| 144 | 576 | 15 | 0 | 4.758 / 4.533 |
| 165 | 660 | 83 | 1 | 3.777 / 3.949 |
| 240 | 960 | 364 | 119 | 5.152 / 4.254 |

[逐轮记录](flow-runs.csv)。每个样本按 1000/Hz 毫秒预算检查。两条路径合计 6552 个绘制样本，3276 对位置和透明度一致，前后 GDI/USER 为 42/29。不能用超预算次数直接推断屏幕掉帧数，不同频率的样本数和内容分布也不同。

```powershell
$trace = "../evidence/flow-$(Get-Date -Format yyyyMMddHHmmss).log"
python -B tools/overdrive/isolate.py $exe stage::overdrive::flow::native_flow 2>&1 |
    Set-Content -Encoding UTF8 $trace
if ($LASTEXITCODE) { throw 'Trace failed' }
python -B tools/overdrive/flow_report.py $trace "$trace.csv"
```

另用独立构建目录从相同产品代码重新编译，重复上述完整负载。[复测数据](flow-recheck.csv)中 240 Hz 超预算为 115/960 → 21/960，165 Hz 为 11/660 → 0/660，144 Hz 为 4/576 → 0/576，60、90、120 Hz 两条路径均为零。两轮结果方向一致，但绝对数差异明显。第二次有低占空比的隔离长测并行，每 30 秒一次突发。两套数据不合并，不据此推断 CPU 调度或硬件上限。

### 六档采样在同一时刻的轨迹

在 b502fdc 上扩充测试，取任意两档共有的准确采样时刻，两秒内每对有 2 × 最大公约数个时间点。15 对、990 个时间点共 4950 次卡片比对。每次检查窗口身份、四个边缘与透明度。计时区间外再将本卡的 lift 临时设为零，取同一状态的矩形并立即还原。所有窗口身份相同。包含悬停放大的最大边缘差 3 px，移除该因素后最大为 0 px，最大透明度差 0.0000047。

夹具按当前滚动位置取整来选悬停行，采样时机影响放大目标变化。不能把 3 px 外推到真实指针。回归要求中性位置相差不超过 1 px，透明度差小于 1/255，所有身份相同。原始记录为 rate2-flow-1.log，可用上方 native_flow 命令与 flow_report.py 复测。最早不含这项检查的结果保留原统计，不补造样本。

### 240 Hz 慢帧拆解与取舍

在 c6edd55 上另建只做观测的测试快照，按完整/优化、优化/完整交替四轮。每条路径 1920 帧，按实际墙钟最慢的 96 帧统计，不能和上一表横向相加。快速路径的合并 P95 为 4.297 ms，P99 为 5.677 ms，超预算 110/1920。作为对照，完整路径为 5.920 ms、8.167 ms、319/1920。

- 96 个慢样本里，绘制 89 个占比最大，侧栏窗口提交 3 个，表面准备 2 个，缩略图来源、合成提交各 1 个。最慢 5% 样本总时长均值 5.935 ms，其中绘制 3.624、主表面提交 1.009、图标层提交 0.551、准备 0.478、DComp 提交 0.169、缩略图换入 0.076。不能给系统调度等待时间做单独归因。
- 全部优化样本的五张卡中，平均 3.74 张复用扫描行，0.93 张可省范围过短或垂直空间不够，0.32 张受边界限制，0.01 张因背景不一致退回原路径。每帧平均省 367.89 行。保留完整的遮挡检查。
- 对照实验曾将上、下圆角分别按实际倾斜的边缘计算，减少保守留白。独立 34400 组像素对照和原生 384 对画面均一致。两次六档回放中，24 对相邻样本 P50 改善 16 对、P95 改善 14 对、P99 仅改善 11 对，P99 配对差中位数反而增加 0.221 ms。165 Hz 超预算由 10 变为 17。该变体只留在试验输出，未加入产品源码。原始记录为 `ras4.log`、`ras5.log`、`shape1-pixels-1.log` 和 `shape1-fold-1/2.log`。这两个临时回放中的 full 是较保守的扫描行方案，fast 是收窄留白的实验，与常规对照的 full 含义不同。

```powershell
$tag = 'flow' + (Get-Date -Format yyyyMMddHHmmss)
python -B tools/overdrive/profile_flow.py $tag --pinned
if ($LASTEXITCODE) { throw 'Snapshot failed' }
$probe = Get-OverdriveTestBinary "target/od-$tag/Cargo.toml"
python -B tools/overdrive/isolate.py $probe stage::overdrive::flow::native_flow 2>&1 |
    Set-Content -Encoding UTF8 "../evidence/$tag.log"
if ($LASTEXITCODE) { throw 'Instrumented replay failed' }
python -B tools/overdrive/flow_report.py "../evidence/$tag.log"
```

## 收拢和反向的逐帧复现

使用相同虚拟行时钟，574bf76 与 3012d27 各输出 85 个时间点、每个时间点 5 张卡片。第 0 帧从滚动位置 3 开始，0 ms 开始收拢，150 ms 时反向并加一格。第 11 帧跨过页边界，第 19 帧是反向后的第一个样本。旧版被跟踪的卡片先突然向上 68 px，反向后的第一帧又向下 127 px。修复后这两帧分别继续向下 17 和 3 px。方向反转后保留原速度，因此该瞬间不应强制停住。全程最大相邻位移从 127 降至 25 px。两版逐帧核对窗口顺序、滚动和展开进度，首尾矩形相同。[原始槽位与透明度](poses.csv)只用临时窗口序号。坐标为侧栏客户区内的布局矩形，不包含 DWM 采样。

```powershell
$tag = 'positions' + (Get-Date -Format yyyyMMddHHmmss)
foreach ($side in 'before','after') {
    $name = "$tag$side"
    python -B tools/overdrive/profile_build.py $name --poses $side
    if ($LASTEXITCODE) { throw 'Snapshot failed' }
    $probe = Get-OverdriveTestBinary "target/od-$name/Cargo.toml" -DebugBuild
    python -B tools/overdrive/isolate.py $probe stage::overdrive::native_trace 2>&1 |
        Set-Content -Encoding UTF8 "../evidence/$name.log"
    if ($LASTEXITCODE) { throw 'Pose trace failed' }
}
python -B tools/overdrive/trace_report.py "../evidence/${tag}before.log" "../evidence/${tag}after.log" --csv "../evidence/$tag.csv"
```

## 第四卡片滚轮展开

b502fdc 修正了初始进入弧形时的一次提前翻页。原逻辑把指针行同时设为当前位置和滚动目标。第四行序号是 3，五张卡的列表视口会从第二张开始，六个或更多窗口时，顶部的原卡片在展开进度仍为 0 时就消失。现在只把初始位置限制在首屏，目标仍用指针所在行叠加实际滚动量。已展开时不修改现有速度。

在共同的隔离窗口夹具中对 4、5、6、12 个窗口、四个起始位置、有无悬停以及 −120、+120、−30 三种输入，直接调用滚轮处理函数。零增量首帧共 96 组。旧代码 12 组各丢失一张卡，均为第四行且至少六个窗口。Debug 与 Release 修复后均为 0，屏幕边缘坐标最大偏差 0 px，已显示窗口最低透明度 1。关闭动画后，第四行向下滚一格立即停在序号 4，临时表面释放。旧版调试记录为 entry0-1.log，修复记录为 entry1-1.log、entry1-rel-1.log，Release 另跑 stage_live 通过。雷霆分支合并同轮冲量，负责人联调时需用该分支的实际帧驱动重做相同验证。

## 如何复跑

使用[基准说明](benchmark.md)中的离线工具链、独立构建目录和 Get-OverdriveTestBinary 函数。用 Cargo JSON 核对清单和测试文件。每个快照有独立的构建目录。曾在同时导出两个同名同版本快照后共用目录，第二次 Cargo 报 fresh 并复用了首份测试程序，两者哈希相同。已弃用这次轨迹重复值，另建独立目录重编。性能对照的两侧均有不同文件摘要，分段和回归各次记录也显示重新编译。以下脚本只启动测试文件。测试目录和日志必须使用新名称，避免覆盖其他任务或旧样本。待测版本靠本地检查点，脚本不下载代码。

```powershell
$exe = Get-OverdriveTestBinary .\Cargo.toml
& $exe --ignored --exact stage::card::tests::many_backdrops --nocapture
if ($LASTEXITCODE) { throw 'Raster differential failed' }
$cases = 'native_fold', 'native_fold_reorder', 'native_row_clock', 'native_pixels', 'native_reveal', 'native_arc', 'native_switch'
foreach ($case in $cases) {
    python -B tools/overdrive/isolate.py $exe "stage::overdrive::$case"
    if ($LASTEXITCODE) { throw "Stage test failed $case" }
}
python -B tools/overdrive/isolate.py $exe stage::overdrive::entry::native_entry
if ($LASTEXITCODE) { throw 'First frame failed' }
python -B tools/overdrive/isolate.py $exe stage::tests::stage_live
```

下方 `--pinned` 插桩只重现第一轮和时钟定位，要求本地 Git 中存在 574bf76。当前 HEAD 的计时入口见[快照说明](../../tools/overdrive/README.md)。开启 OD_SYNC_CLOCK 只影响此观测快照。旧测试是否会失败取决于实际执行速度，已知失败不能计为通过。

```powershell
$tag = 'diag' + (Get-Date -Format yyyyMMddHHmmss)
python -B tools/overdrive/profile_build.py $tag --pinned
if ($LASTEXITCODE) { throw 'Snapshot failed' }
$probe = Get-OverdriveTestBinary "target/od-$tag/Cargo.toml"
$run = New-Item -ItemType Directory -Path "../evidence/$tag"
foreach ($order in 'ABCDDCBABADCCADB', 'DCBAABCDCDABBADC') {
    $env:OD_ORDER = $order
    $log = Join-Path $run.FullName "$order.log"
    python -B tools/overdrive/isolate.py $probe stage::overdrive::native_profile 2>&1 |
        Set-Content -Encoding UTF8 $log
    if ($LASTEXITCODE) { throw 'Profile failed' }
    python -B tools/overdrive/profile_report.py $log
}
Remove-Item Env:OD_ORDER
Remove-Item Env:OD_SYNC_CLOCK -ErrorAction SilentlyContinue
python -B tools/overdrive/isolate.py $probe stage::tests::stage_live
$env:OD_SYNC_CLOCK = '1'
try {
    python -B tools/overdrive/isolate.py $probe stage::tests::stage_live
} finally {
    Remove-Item Env:OD_SYNC_CLOCK
}
```

比较时使用两个已分别保存的测试二进制。其 SHA-256 记录在 CSV。脚本拒绝已有的运行目录、两份相同的程序、缺少计时和任务失败。下段演示只改变绘制时的对照。换入本地第一轮测试文件可重做另一组。

```powershell
$a = '../evidence/fold2-release.exe'
$b = '../evidence/band2-release.exe'
$tag = 'paint' + (Get-Date -Format yyyyMMddHHmmss)
$dirs = @()
foreach ($i in 1..4) {
    $dir = "../evidence/$tag-$i"
    $dirs += $dir
    $opts = @()
    if ($i % 2 -eq 0) { $opts = @('--reverse') }
    python -B tools/overdrive/compare.py $a $b $dir @opts
    if ($LASTEXITCODE) { throw 'Comparison failed' }
}
python -B tools/overdrive/paired.py @dirs --csv "../evidence/$tag.csv"
```
