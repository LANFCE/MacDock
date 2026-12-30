# MacDock 开放 PR 审查与集成顺序

## 审查范围

2026-12-29 对 [Yuniuy/MacDock](https://github.com/Yuniuy/MacDock) 的 14 个开放 PR 逐一检查了正文、代码、相关 Issue 和代码测试。快照中只有 [#31 的讨论](https://github.com/Yuniuy/MacDock/pull/31) 有一条普通评论，维护者表示将分批审查。仓库级行内评论快照为空。文中保留贡献者和每个 PR 的头提交，均按读取时的版本判断。

- 远端默认分支为 `codex/v49.2`，读取时指向 `eba48d379a95`，内容为 V49.8。#12、#13、#14 的共同祖先为 `4b445d2`，较此远端落后 15 个提交。其余 11 个的共同祖先均为 `eba48d3`。
- 本地集成前基线为 `local/general-baseline`（`7a6660dd0f76`）。该基线已含 Thunderstorm、OVERDRIVE、Idle 以及 12 月 28 日 General 本地整合。已逐项核对 [既有整合记录](local-pr-integration.md) 和源码。下文所有旧路径均相对于这个提交，重构后请按 [迁移记录](refactoring-log.md) 和 [模块索引](module-map.md) 查找。
- **结论只涵盖静态审查和只读三方比较。** “已包含”指 General 中可查到对应改动。本文没有执行 GitHub 合并、关闭或评论。作者在 PR 中列出的通过数没有计入本轮验收。部分作者报告曾排除 PNG 或 PowerShell 更新助手用例，验收时须照常运行。后续补丁和执行结果见 [测试文档](testing.md) 及本轮进度记录。

## 逐项结论

表中“冲突”表示用 PR 和 General 的共同祖先进行文本三方比较时出现冲突的文件，省略 `src/` 前缀。14 个 PR 分别与远端快照做相同比较时均未出现冲突标记。GitHub 上的实际可合并状态、分支保护、CI 和跨补丁行为仍需在目标提交重新判断。

| PR、作者与头提交 | 关联与改动范围 | General 中的对应实现和处理建议 | 冲突 |
|---|---|---|---|
| [#12](https://github.com/Yuniuy/MacDock/pull/12) st-cx `08640ea0271b` | [#9](https://github.com/Yuniuy/MacDock/issues/9) 候选框。Cargo.toml、apps、launchpad、flyout、flyout/ime | 已有 `fly_ime` 内联组词和坐标转换，吸收了缩放用例。保留 [#20](https://github.com/Yuniuy/MacDock/issues/20) 需要的旧组合框抑制与 UTF-16 处理。仅补焦点、重入保护与候选变更，避免再建一套光标状态。 | apps.rs、flyout.rs、launchpad.rs |
| [#13](https://github.com/Yuniuy/MacDock/pull/13) st-cx `f4c091e05da2` | [#8](https://github.com/Yuniuy/MacDock/issues/8) 回调先于图像。tray、fly_tray | 已适配首字占位，按 PID 及接收窗口检查存活，复用 GUID 换接收方时清理旧回调与图像。应用完全不登记或权限不同时仍可能无入口。 | tray.rs |
| [#14](https://github.com/Yuniuy/MacDock/pull/14) st-cx `bc6ac47f6e25` | 独立 WIC 解码故障。gfx | 已包含。两种输入共用 `with_decoder`，按 COM 初始化结果配对释放。测试临时 PNG 脱离默认构建目录。未证明与任何特定随机崩溃有关。 | 无 |
| [#15](https://github.com/Yuniuy/MacDock/pull/15) st-cx `64e1b5a8a815` | [#3](https://github.com/Yuniuy/MacDock/issues/3) 便签编辑入口。fly_widgets | 已包含。编辑页复用 `notes::open`，保留默认编辑器和任务原有行为。仍需专测同时编辑、焦点和保存失败。 | 无 |
| [#16](https://github.com/Yuniuy/MacDock/pull/16) st-cx `18aaf4e62439` | [#7](https://github.com/Yuniuy/MacDock/issues/7) 浅色磨砂。fly_widgets、flyout、widgets | 已包含。打开前捕获样本并按宽高各缩至约四分之一，复用模糊结果。图层仍按面板像素大小分配，需测高 DPI、移动后背景和截图失败回退。 | 无 |
| [#17](https://github.com/Yuniuy/MacDock/pull/17) st-cx `7103503fcde0` | [#4](https://github.com/Yuniuy/MacDock/issues/4)、[#5](https://github.com/Yuniuy/MacDock/issues/5) 部分症状。Cargo.toml、config、fly_settings、gfx、i18n、main、stage、stage_desktop、stage_guard | 选择性整合。沿用 OVERDRIVE 的身份匹配、透视与过渡，已吸收图标兼容模式、首次中断保护、字母回退和 RAII 绘制。公开 DWM 路径另验。缺少原机崩溃栈及 Win10 整体验收。 | fly_settings.rs、main.rs、stage.rs |
| [#24](https://github.com/Yuniuy/MacDock/pull/24) st-cx `3ffa53d694bd` | [#11](https://github.com/Yuniuy/MacDock/issues/11) 中的浏览器资料。dock、pins、pins/profiles | 已包含。后台读取已有快捷方式，核对程序路径、AppID、目录并要求唯一命中。保留原链接和分组。缓存最长约一分钟后发起刷新，后台任务未返回前仍可能使用旧结果。常驻托盘与启动闪退须另验。 | 无 |
| [#25](https://github.com/Yuniuy/MacDock/pull/25) st-cx `83011a0d67aa` | [#10 第 8 项](https://github.com/Yuniuy/MacDock/issues/10) 再次提醒。dock | 已包含。区分持续闪烁、标题未读数增加和较新的系统通知。复用既有数据源，首次采样不补播。关闭角标、通知源没有变化或客户端未发送通知时，逐条提醒不可保证。 | 无 |
| [#27](https://github.com/Yuniuy/MacDock/pull/27) st-cx `d66310dcd36d` | [#23](https://github.com/Yuniuy/MacDock/issues/23) Windows 标志偏移。menubar | 已有 `windows_logo` 按 `LOGO_WIDTH` 计算中心并整体取整，吸收像素用例。保留已有宽度常量和其他图标命中范围。 | menubar.rs |
| [#28](https://github.com/Yuniuy/MacDock/pull/28) st-cx `35c644bc1522` | [#19](https://github.com/Yuniuy/MacDock/issues/19) 左侧音乐开关。config、dock、dock_controls、fly_settings、i18n | 已适配。旧配置 `MusicControls` 缺省开启。沿用右侧布局，关闭时移除左侧热区和 Dock 订阅，音乐组件保留独立订阅。[#44](https://github.com/Yuniuy/MacDock/issues/44) 封面延迟属于另一条数据更新路径。 | config.rs、fly_settings.rs、i18n.rs |
| [#30](https://github.com/Yuniuy/MacDock/pull/30) st-cx `b95b198a8cfc` | [#26](https://github.com/Yuniuy/MacDock/issues/26) 原尺寸托盘图像。gfx、tray | 已适配。单色双层掩码和普通位图分别校验，释放两张位图副本，保留应用持有的 HICON。原图边长上限 128，异常尺寸回退 32。保留同句柄像素更新。 | tray.rs |
| [#31](https://github.com/Yuniuy/MacDock/pull/31) st-cx `035ed6f4fe14` | [#29](https://github.com/Yuniuy/MacDock/issues/29) Wallpaper Engine 重复。tray、fly_tray | 已本地适配。保留每条登记，按已识别的同一进程在展示层择优合并。沿用包含窗口、UID、GUID、PID 的键验证点击，避免反复查询程序路径。 | fly_tray.rs、tray.rs |
| [#41](https://github.com/Yuniuy/MacDock/pull/41) Rido-codes `603af3f0025d` | 管理员托盘与无线鼠标。部分关联 [#8](https://github.com/Yuniuy/MacDock/issues/8)。tray、quick | [V2 本地适配](pr41-v2.md)。复用空帧与计时修正，点选需主动开启，普通权限视图独立。等待跨权限及无线鼠标实测。 | tray.rs |
| [#42](https://github.com/Yuniuy/MacDock/pull/42) Rido-codes `351510544011` | 双屏、自绘全屏和向日葵工作区错位。main | General 已有 `FullscreenHistory` 与客户区校验。仍需逐屏判断及边缘舍入处理。保留历史判据，先验证只读识别部分，单独评估自动移窗。 | main.rs |

## 风险较高的实现

### #17 · 预览窗口、降级和资源

PR 的公开 DWM 实现为失败的登记保留槽位，绘制失败后释放失效缩略图并显示标题。直接替换会丢失本地的透视效果与交互连续性。General 通过窗口和 PID 匹配 `sources`、`thumbs`，已能避免把后一张预览画到前一张。另有三处值得补测或移植。

1. `Rail::paint_at` 的维护条件包含 `live`。组数归零时，旧预览可能保留至折叠。图标模式的 `sync_sidebar` 仍比较没有登记的 `sources`，会产生多余刷新。
2. `Fan::show` 失败后只清绘制键，`Plane::place` 的返回值未处理。若登记仍存在，标题回退也不会触发。应覆盖源窗口刚销毁、DWM 更新失败、分页重排、清空最后一组及连续切换兼容模式。
3. `StageIconsOnly` 缺省关闭。异常标记只覆盖每屏首次实时预览的短暂窗口。必须保留其他配置和未知文件，回退后允许重新启用。测试子进程按 `stage::guard::tests::interrupted_preview_child` 定位，模块改名时要同步。General 仍保留可选私有图形调用，缺少目标设备数据时不能推断其兼容性。

### #41 · 将权限边界与轮盘行为分开

- `c227e00` 同时引入跨完整性级别的 `WM_COPYDATA` 接收、名称查询与图标回退。General 已在托盘登记时避免同步调用 Shell 显示名扩展，#13 已覆盖先有回调的空帧。PR 仍允许无回调的回退图像占位，并会为缺图像的登记同步取图。现有宿主还转发其他消息给 Explorer，不能将整个接收入口直接放宽。先验证普通权限启动、失效接收方、无效数据、重入和空图后到，再评估管理员方案。
- `603af3f` 将手势起点移至窗口枚举之后，避免慢枚举消耗 800 ms 的手势超时预算。这项修正可独立验证。其余改动会令正常鼠标长按后在中心松开也进入驻留点选，接管下一次按键和松开。默认交互需保留。重点复测慢枚举、轻按返回、中心取消、滑出再返回、Esc、焦点丢失、禁用后钩子清理，以及反馈中的绿联无线鼠标。

### #42 · 把几何识别与修改第三方窗口分开

- `0afa10b` 和 `3515105` 的有益部分包括 DWM 可见边界、兼顾工作区与显示器、按屏识别及移动结束时更新。需要与 General 既有的最大化历史、顶栏自动隐藏、独占全屏、截图覆盖层和台前调度协同验证。
- PR 的 `covers_monitor` 为单向覆盖，不限制越界距离，大型跨屏或放大的窗口也可能匹配。每个显示器分别沿 Z 序查找会重复读取同一窗口属性，新增位置事件钩子会增加调用机会。优先共用一次有界快照，合并重复事件，再测空闲、拖动和高刷新率成本。
- `align_top_appbar_window` 会移动第三方无边框最大化窗口。顶部预留仅 1–2 px 时，容差可能让已对齐窗口也命中。先用负坐标副屏、工作区等于屏幕、1–2 px 偏差、2560×1440 / 150% / 顶栏 45 px、普通最大化与 F11 切换做回归，标记需实机复核的应用。未经明确验证，不启用通用自动移窗。

## 依赖关系与推荐顺序

此顺序供**从公开分支重建补丁集或复核本地分支**时使用。General 已含前 12 个 PR 的全部或部分效果，重新套用会重叠。未发现必须先合另一 PR 才能应用的 Git 祖先依赖。以下顺序是为了减少冲突和隔离故障。

1. 先核对 #14 解码和 #27 标志定位。#14 使 PNG 往返用例可独立运行，后续图库、图标和快捷方式验证可以沿用同一解码入口。
2. 托盘按 #13 → #30 → #31 检查接收、采样、展示，再单独处理 #41 的托盘部分。保留 General 的接收方复核、重复通知合并和按下/松开身份一致性。
3. 输入与编辑按 #12 → #15 → #16 检查候选位置、便签入口和背景。#15 与 #16 共享编辑器，#12 与 #16 共享浮窗绘制，三者合并后重测 DPI 和焦点。
4. Dock 按 #24 → #25 检查窗口身份、固定、通知和前台确认。台前调度单独处理 #17 后，再复核 #28 的设置与三语文案。一次合并设置键全集和测试计数，保留旧配置未知字段。
5. #41 轮盘计时可独立验证。#42 在台前调度和顶栏稳定后，先集成判定与几何测试。管理员接收范围、默认手势改变和强制移动其他程序窗口分别保留决策点。

按改动路径交集筛出 **17 对**，逐对用各自共同祖先执行三方比较。其中 **3 对** 显示文本冲突，#13 × #41 与 #31 × #41 均在 `tray.rs`，#17 × #28 在 `fly_settings.rs`。同文件无冲突的组合也要测试。尤其两份设置补丁各自修改键数组、面板项数和预期总数，直接选任意一侧都会丢项。

| 旧公共文件 | 相关 PR |
|---|---|
| `src/tray.rs`、`src/fly_tray.rs` | 宿主 #13、#30、#31、#41。浮窗 #13、#31 |
| `src/gfx.rs` | #14、#17、#30 |
| `src/dock.rs` | #24、#25、#28 |
| `src/flyout.rs`、`src/fly_widgets.rs` | 通用浮窗 #12、#16。小组件编辑器 #15、#16 |
| `src/config.rs`、`src/fly_settings.rs`、`src/i18n.rs` | #17、#28 |
| `src/main.rs`、`Cargo.toml` | 主入口 #17、#42。依赖特性 #12、#17 |

## 可复核的证据和测试入口

在保留审查引用的本地仓库中可按下列方式复核。将 `review/41` 换成另一 PR 即可检查其他补丁，将左侧改为另一 PR 引用可核对两份补丁的文本重叠。三参数 `merge-tree` 只输出比较结果。它不执行重命名追踪，重构后的分支应按本表原路径与迁移记录重新核对。返回码不足以判断冲突，需要查看冲突标记和上下文。

```powershell
$left = 'local/general-baseline'
$right = 'review/41'
$base = git merge-base $left $right
git rev-list --left-right --count "$left...$right"
git diff --stat $base $right
git diff $base $right -- src/tray.rs
git merge-tree $base $left $right
```

以下为基线中的测试名或过滤词。执行前用 `cargo test --locked -- --list` 核对实际测试名，过滤后零命中不能算通过。带 `live` 的窗口、权限和消息测试仅在隔离环境单独运行。模拟窗口或数值断言不能替代原设备验收。

| PR | 重点测试词 | 实机或组合验收 |
|---|---|---|
| #12 | `ime_client_coordinates`、`compose_does_not_change`、`ime_native_anchor_live` | 微软拼音，浮窗与全屏中输入、切走、再输入，候选框跟随且不多出旧组合框 |
| #13、#30、#31 | `fallback_requires_a_live_receiver`、`reusing_a_guid`、`tray_keeps_the_native_size`、`wallpaper_aliases`、`tray_right_release_live`、`native_tray_pixels_live` | FluidCursor 2.4.2，两种启动顺序。Wallpaper Engine 2.9.0.74 与普通多图标进程并存，登记撤销、左右键与动态角标正常 |
| #14 | `image_decode_keeps_the_workers`、`png_roundtrip`、`ico_selects` | 新线程、已有 STA、嵌套 MTA、坏图及自定义构建目录 |
| #15、#16 | `native_note_action`、`editor_reuses_frost`、`frosted_filters` | 改变编辑面板高度及缩放，内置便签与默认编辑器分离，浅色背景可读 |
| #17 | `interrupted_first_frame`、`preview_modes_live`、`stage_preview_switch_fits` | 真实多屏、图标模式、首次预览被打断、恢复后再开启、窗口销毁及资源回收 |
| #24、#25 | `chrome_pins_keep`、`periodic_flash_is_not`、`newer_toast_counts` | Chrome 双资料、快捷方式同名歧义、QQ 新通知与持续闪烁、减弱动效 |
| #27、#28 | `windows_glyph_is_centered`、`hidden_music`、`four_pages_route` | 100% 至 200% 分数缩放，三语言设置、旧配置、窄屏、左右控制区独立、反复开关 |
| #41、#42 | `fast_release_coordinates`、`fullscreen_tracks_frame_changes`、`fullscreen_geometry_live` | 仅为原有行为基线，新增场景按上文分别验收 |
