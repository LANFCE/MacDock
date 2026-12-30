# Yunine Command Center V2 与本地分支

重构后的源码可以用明确路径核对，调查表可以在本地预览。**工作台的自动构建仍会因项目规则暂停，尚未实现端到端自动验收。** 外部工作台、任务状态和 GitHub 均未写入。

## 从任务找代码

在 MacDock 仓库根目录执行。只需 Python 3 和 Git，无需工作台、登录或联网。[核对脚本](../tools/stability/control_center.py) 固定本地 `HEAD` 的完整提交号，通过 `ls-tree` 和 `cat-file` 读取普通文件。未提交改动、暂存区、外部数据库和远端动态都不在结果中。若本地对象缺失，命令会失败。

```powershell
python -B -X utf8 tools/stability/control_center.py
python -B -X utf8 tools/stability/control_center.py --old src/dock.rs --old src/config.rs src/dock/events.rs src/config/storage.rs
python -B -X utf8 tools/stability/control_center.py --report
python -B -X utf8 tools/stability/test_control_center.py
```

- 对照 [Issue 表](issues.md)、[PR 审查](pr-review.md) 和作用域的原始提交。旧路径用 `--old` 逐个传入，按 [迁移映射](module-paths.json) 取回候选，首项为主要入口。某些入口仍存在，部分实现已经迁出。参照模块地图和实际调用链缩小范围。
- 不带选项的路径是这次要核对的现存文件。路径从仓库根目录开始，区分大小写，以 `/` 分隔。旧任务与当前范围的可能交集显示在 `possible_overlap`。上例应包括两个目标文件。候选只提示复查，不会自动扩大任务范围。没有文件交集也要检查跨模块事件、配置和资源所有权。
- 分别阅读 `current_rules` 和 `candidate_rules` 中的规范。V2 按目录祖先查找，单选 `src/config.rs` 不会自动带出旁边的 [配置规范](../src/config/AGENTS.md)。同理修改 `src/update.rs` 时还要显式阅读[更新规范](../src/update/AGENTS.md)。
- `--report` 只在标准输出打印四列 Issue 和五列 PR 表。它保留编号、问题优先级、原作者、PR 头提交、关联及证据位置，将同仓内嵌链接转成编号。重复编号、链接不符、其他来源或列数变化会报错。旧公开版本和本地提交需分开判断。

V2 的 `reports.parse` 将每条 PR 调查设置为阻挡重复开发。此预览的 Issue 判断以优先级开头，不自动推断解决状态。真正登记会改变共享协调记录，须另行核实覆盖范围并获得授权。本轮未登记报告、未认领或发布任务。

## 外部系统的实际边界

|工作台入口|核对结果与协作规则|
|---|---|
|`autopilot.catalog`、`github_sync.source_check`|根据同步快照中的远端 SHA 取树和文件，最后再检查远端最新提交。V2 的 `isolated.checkout` 也只尝试从本地镜像或远端取得指定 SHA。工作台不会随本地分支切换。远端仍使用旧目录时，按远端树保留旧范围，单独记录本地迁移。|
|`planner.propose`、`workflow.overlap`|主题提示仍尝试 `src/{name}.rs`，旧任务范围、PR 文件与正文显式路径都必须在目标提交存在。冲突检查按完整路径忽略大小写比较，无法推断迁移。目标提交已含新布局后，重新核对现行文件、任务和 PR 的交集。|
|`github_sync.source_check`、`patcher.snapshot`|前者最多核对 20 个精确路径。自动补丁另有限制，最多 12 个既有普通 `.rs` 或 `.txt` 文件，不含 `build.rs`。不能拿候选集合直接派发。涉及脚本、构建或规范变更时单独安排审查。|
|`checks_v2._guard`、`autopilot.execute`|发现上级、根目录或子目录的 AGENTS.md 时，固定检查的结果为 `unknown`，会阻挡自动作业通过。保留全部规则，在本仓按 [AGENTS.md](../AGENTS.md) 独立验证。工作台维护者需另行支持对指定提交规则和测试命令的审核，再复验自动流程。|
|`github_sync`、`packaging_v2`|两者仍读取 `src/update.rs` 的版本声明。改入口或声明语法时须先协调工作台、打包及签名流程。|

## 可复核证据

2026-12-29 以本地 `70f34c09c13d` 和当时的 V2 源码在内存中模拟索引。未访问真实任务库、凭据或网络。以下数量仅适用于该快照。

- 已核对 88 个旧路径、148 个现行文件。V2 的 18 组主题共引用 27 个旧模块，其中 4 个仍保有原路径。11 组没有直接命中，7 组仅部分命中。按映射显式给出入口后，18 组都保留了这些候选。入口存在不代表功能已完成。
- 用 Git 对象模拟树、文件内容与提交查询。V2 原始 `source_check` 核对 `src/dock/events.rs`、`src/config/storage.rs`、`src/update.rs` 和 `src/update/package.ps1` 时读取到当时全部三份适用规则。旧 `src/dock.rs` 返回缺失，大小写错误被拒绝。版本读取为 `v49.8`，README 仍含工作台要求的两条构建测试命令。隔离路径夹具触发了项目规则保护。
- 原两份 Markdown 直接传给 V2 解析器得到 0 行。转换后 `reports.build` 接受 31 条 Issue 和 14 条 PR。模拟看板用调查表中的开放状态得到 44 项，已关闭的 #2 只留在历史报告。P-12 保留 I-9 与 I-20 的引用。真实工作台的存量登记不在本次验证范围内。
- 本地适配测试通过 7 项。V2 的 `test_planner`、`test_workflow`、`test_github` 三组共 26 项测试通过。没有执行实际任务、下载仓库或启动服务。

若已有核对过的 V2 源码，可在命令行临时指定其目录，使用原始报告解析器做只读复核。以下示例使用代码目录中的纯解析函数，执行前先核对外部版本。

```powershell
$center = (Resolve-Path -LiteralPath '..\yunine-command-center').Path
python -I -B -X utf8 -c "import sys; sys.path.insert(0,'tools/stability'); import control_center as c; sys.path.insert(0,sys.argv[1]); import reports; h=c.Head(); r=reports.build('Yuniuy/MacDock','本地核对','fixture','仅预览',c.report(h)); print(h.sha,len(r['rows']))" $center
```
