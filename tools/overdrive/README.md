# 台前调度性能快照

在仓库根目录执行。两个生成器从本地 Git 读取已提交的产品源码，默认用当前 `HEAD`。探针模板来自工作树的 `tools/overdrive/`，记录对比结果时一并核对工具版本。导出到新的 `target/od-<ID>/`，ID 仅用字母和数字，不复用已存在目录。`OD_REVISION.txt` 记录本次实际使用的完整提交号。源码插桩仅存在于导出的测试工程，生成器不编译、不运行程序，不改变系统显示设置。

| 复现目标 | 当前已提交源码 | 历史实验 | 测试入口 |
| --- | --- | --- | --- |
| 轮换观察重排、绘制与提交的 11 段耗时 | `profile_build.py Arc01` | `profile_build.py ArcOld01 --pinned` 固定 574bf76 | `stage::overdrive::native_profile` |
| 120 Hz 收拢再展开时的逐帧几何 | `profile_build.py Pose01 --poses current` | `--poses before` 固定 574bf76，`--poses after` 固定 3012d27 | `stage::overdrive::native_trace` |
| 240 Hz 连续回放和底图路径计时 | `profile_flow.py Flow01` | `profile_flow.py FlowOld01 --pinned` 固定 c6edd55 | `stage::overdrive::flow::native_flow` |
| 同一回放，覆盖模拟分辨率及缩放 | `profile_flow.py Dpi01 --dpi` | `profile_flow.py DpiOld01 --dpi --pinned` 固定 e72a3db | 同上 |

表中命令都加前缀 `python -B tools/overdrive/`。历史实验要求本地已经存在指定 Git 对象，缺少时会失败。不会改用其他版本补数据。历史 `OD_SYNC_CLOCK` 诊断仅对 574bf76 的 `--pinned` 计时快照生效。当前重排可来自两条调用路径，重排计时取本帧各次调用的总和，行更新计时扣除该部分。当前探针在计时区间外检查主侧栏提交是否失败、是否有本帧绘制记录。此检查不能证明像素已由显示器呈现。同一版内用相同显示和环境做交叉对照，分段边界已随源码改变，不直接拼接不同版本的分位数。

## 变更后的检查

先用当前工作树执行无桌面的生成测试，再从已提交源码生成测试工程。编译列举用例时检查输出中确有表内的完整名称。`--list` 不执行桌面测试。各快照的包名与版本相同，使用独立的 `--target-dir` 避免误用旧探针。

```powershell
python -B tools/overdrive/test_profiles.py -v
if ($LASTEXITCODE) { throw 'Profile regression tests failed' }
$id = 'Arc' + [guid]::NewGuid().ToString('N')
python -B tools/overdrive/profile_build.py $id
if ($LASTEXITCODE) { throw 'Profile export failed' }
$manifest = "target/od-$id/Cargo.toml"
$target = "target/od-$id/target"
cargo check --locked --all-targets --manifest-path $manifest --target-dir $target
if ($LASTEXITCODE) { throw 'Profile check failed' }
$case = 'stage::overdrive::native_profile'
$listed = cargo test --locked --manifest-path $manifest --target-dir $target -- $case --exact --list
if ($LASTEXITCODE -or $listed -notcontains "${case}: test") { throw 'Expected profile test missing' }
```

改动 `src/stage/{mod,layout,paint,card}.rs`、`src/stage/overdrive.rs` 或 `src/stage/overdrive/flow.rs` 后按上表复核相关快照。探针按唯一代码片段定位，容许 Rust 格式化产生的空白、换行和末尾逗号变化。找不到位置或找到多处都会停止导出。调整探针后必须重新检查生成的 Rust 和命名测试，避免无效计时。

真实回放依赖 Windows 隔离桌面、专用测试二进制和测试创建的窗口。按[基准说明](../../docs/overdrive/benchmark.md)、[分段实验](../../docs/overdrive/iteration-2.md)及[高缩放计时](../../docs/overdrive/paint-dpi.md)执行。不要将 `macdock.exe`、外部下载的程序或当前用户桌面用于隔离测试。模拟几何不证明实机 DPI、刷新率或真实输入表现。

## 隔离桌面短测

仅在已允许创建独立测试桌面的 Windows 机器上执行。按[基准构建说明](../../docs/overdrive/benchmark.md)完成环境配置并定义 `Get-OverdriveTestBinary`，沿用上面的 `$id` 和 `$manifest`。下例选用本地匹配的测试二进制，在未激活的独立桌面上创建九个临时窗口。ABCD 每组 120 帧，其中 20 帧预热。四组应产出 400 条有效帧，四个模式各 100 条。

```powershell
$probe = Get-OverdriveTestBinary $manifest -DebugBuild
$oldOrder = $env:OD_ORDER
$log = "target/od-$id/arc-smoke.log"
if (Test-Path -LiteralPath $log) { throw 'Choose a new snapshot ID' }
try {
    $env:OD_ORDER = 'ABCD'
    python -B tools/overdrive/isolate.py $probe stage::overdrive::native_profile 2>&1 |
        Set-Content -Encoding UTF8 -LiteralPath $log
    if ($LASTEXITCODE) { throw 'Isolated profile failed' }
    if (@(Select-String -LiteralPath $log -Pattern '^OD_FRAME,').Count -ne 400) { throw 'Missing profile frames' }
    python -B tools/overdrive/profile_report.py $log
    if ($LASTEXITCODE) { throw 'Frame validation failed' }
} finally {
    $env:OD_ORDER = $oldOrder
}
```

轨迹短测用 `--poses current` 并选 `stage::overdrive::native_trace`，应有 85 个时刻、每个时刻 5 张卡片。Debug 短测只验证插桩链路。正式性能对比使用 Release 构建，保持既有预热、采样轮次及测试环境。原始六档 `native_flow` 有 6552 次绘制，默认 120 秒超时。隔离脚本在子进程退出后输出日志。超时或桌面创建失败须保留失败记录，不要改在用户桌面运行。
