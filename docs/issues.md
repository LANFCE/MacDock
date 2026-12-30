# Issue 验收对照

2026-12-29 对照 [Yuniuy/MacDock](https://github.com/Yuniuy/MacDock/issues) 的 32 个开放 Issue 和 1 个已关闭 Issue（含增量发现的新 Issue `#47` 与 `#43` 的 2 条新评论）。逐条查阅正文、讨论与 25 个附件。#11 的动图能说明界面瞬时变化，不能证明进程崩溃。链接指向原始复现步骤，避免再次散发截图里的个人信息。

P0 为数据丢失、崩溃或严重系统异常，P1 为窗口、核心功能或明显资源问题，P2 为交互与兼容性，P3 为建议。多项反馈按最高风险归类。下表所称基线指本地 General 7a6660d，公开 V49.8 是 eba48d3，两者并不相同。“已有”仅说明代码中存在该路径，实测结论见 [测试报告](testing.md)。建议与真实故障分开验收，没有改动 GitHub 状态。

|编号|级别|影响与来源|原因、已有实现或调查边界|处理状态与验收标准|
|---|---|---|---|---|
|[#1](https://github.com/Yuniuy/MacDock/issues/1)|P3|状态栏和 Dock 选项|多个既有入口分散，Windows 标志、图标尺寸和滚轮调音量已实现。蓝牙电量取决于设备。|基线已有。逐个验证对外设的支持，不能承诺所有键鼠均返回电量。|
|[#2](https://github.com/Yuniuy/MacDock/issues/2)|P1|最大化的 Chrome 最小化后变小|旧路径可能重复还原，faf49c8 收敛了指令。报告人在 V49.8 确认恢复正常。|唯一已关闭。保留单窗、多窗、动画开关与原为小窗的回归。|
|[#3](https://github.com/Yuniuy/MacDock/issues/3)|P3|编辑便签|桌面内置编辑器和编辑页直达入口已在 General。#15 保留外部文本编辑器。|保留两条入口。实测中文、焦点、外部改动、关机草稿。|
|[#4](https://github.com/Yuniuy/MacDock/issues/4)|P0|Win10 偶发退出和 Chrome 恢复|同一用户在 #2 表示两种现象均未再发生。没有足够的故障栈判断退出根因。|未复现。Win10 22H2 复测并在再现时收集诊断，保持开放。|
|[#5](https://github.com/Yuniuy/MacDock/issues/5)|P2|Win10 兼容|依赖 WGC 无框捕获能力的路径有降级，系统支持范围仍需逐项验证。|待独立 Win10 系统冷启动、睡眠、屏幕切换和退出验证。|
|[#6](https://github.com/Yuniuy/MacDock/issues/6)|P3|启动台分组、便携应用、网络与常驻图标|分类与系统枚举已有，额外收纳与实时网络信息会改变交互和采样。|延期。无新增联网或用户 IP 查询。|
|[#7](https://github.com/Yuniuy/MacDock/issues/7)|P2|浅色磨砂|浅色与深色背景的对比不同。General 吸收 #16 的磨砂与编辑预览改动。|现有图像检查外，仍需在明暗壁纸对比编辑页与桌面。|
|[#8](https://github.com/Yuniuy/MacDock/issues/8)|P1|FluidCursor 托盘缺失|先启动 MacDock 后启动 FluidCursor 2.4.2。原来入口要求已有图像，#13 处理先有有效回调的情况。未收到登记时原因不同。|基线部分覆盖。验证原生可见、占位可点、补图、退出移除、两种启动顺序和权限差异。|
|[#9](https://github.com/Yuniuy/MacDock/issues/9)|P2|候选窗跑到屏幕角落|百度输入法、100%、浮窗应用列表。既有 IME 布局使用搜索光标定位，另见 #12。|六档坐标回读通过，待真输入法确认候选跟随，光标移动和候选翻页不丢字。|
|[#10](https://github.com/Yuniuy/MacDock/issues/10)|P1|QQ 第二条消息与八项建议|通知中心有第二条时，#25 使用新时间戳重新提醒。持续闪烁不是新消息。顶栏自动隐藏、关闭确认、玻璃预设、秒显示和窗口按钮已有。|测 QQ 9.9.35-52892。额外中英文指示、时长滑块、倒影、任意时钟格式与回收站删除暂缓。|
|[#11](https://github.com/Yuniuy/MacDock/issues/11)|P1|Chrome 多资料与固定项|资料快捷方式不可按同一 exe 随意合并。General 吸收 #24 的唯一匹配和参数保留，系统固定项有手动导入。|a4dee85 覆盖句柄换进程后的身份清理。多资料、二次启动、固定重启待验。GIF 的瞬时消失无法断言为崩溃。常驻托盘另议。|
|[#18](https://github.com/Yuniuy/MacDock/issues/18)|P2|应用列表右键后面板消失|截图确认菜单仍在，呼出原生菜单可能改变焦点。General 已对 Manage 命令和菜单切换作调整。|Wave 1 已修 `menu.rs` `register()` 重试与精准焦点归还（`3d31ad9`），`apps_context_live` 在 Release 隔离桌面通过。待实机验证来源窗口、固定与取消固定。|
|[#19](https://github.com/Yuniuy/MacDock/issues/19)|P3|音乐控制器开关|General 已吸收 #28 的开关和布局。|关闭时无残留热区，检查右侧按钮、小组件和重新启动。|
|[#20](https://github.com/Yuniuy/MacDock/issues/20)|P2|旧式白色拼音窗|微软拼音 10.0.26100.5074 / Win11 26200.6584，组合串与旧式系统窗口同时出现。基线支持内联并抑制旧组合窗。|独立于 #9，需确认候选正常、拼音只出现一次、退格选词正常。|
|[#21](https://github.com/Yuniuy/MacDock/issues/21)|P1|全屏启动台及切换动画流畅度|已有启动台缩放与 Stage 动效优化。另发现图标模式用实时预览列表判脏，竖屏可见行口径不一致。|5a65309 修复重复绘制条件。4299b10 另修启动台图标批次打断翻页，不能推定动效卡顿已解决。需物理显示帧、重负载与高刷验收。|
|[#22](https://github.com/Yuniuy/MacDock/issues/22)|P2|深色设置窗口白色矩形|背景边缘透明度和 DWM 窗口边框均会影响深色外观，基线已有调整。|位图与真实合成分开，需深浅桌面跨 DPI 检查边角。|
|[#23](https://github.com/Yuniuy/MacDock/issues/23)|P2|Win 标志高亮偏移|此前图标与选中底框布局不一致，General 采用共同中心，#27 做相同方向调整。|已自动化实测通过（分数 DPI 居中回归通过），待实屏目视确认。|
|[#26](https://github.com/Yuniuy/MacDock/issues/26)|P2|托盘图标被重复缩放|小图先拉伸再下采样丢细节。已使用源尺寸读取并设上限，参考 #30。|已自动化实测通过（`native_tray_pixels_live` 1536 次 GDI 4→4）。实测单色、彩色、动态图标及时刷新待实屏确认。|
|[#29](https://github.com/Yuniuy/MacDock/issues/29)|P2|Wallpaper Engine 图标重复|同进程可能多次登记。#31 仅合并展示，不删除真实回调。|在 2.9.0.74 和多屏验证只展示一次，其他多功能托盘仍可单独点击。|
|[#32](https://github.com/Yuniuy/MacDock/issues/32)|P2|跨年倒数跳过元旦|原日期集不足。基线中文标记和倒数共用节日表，变动节日覆盖 2025 至 2036。|已自动化实测通过（2026-12-26 至 2027-01-01 为 6 天）。非调休表，时效需维护。|
|[#33](https://github.com/Yuniuy/MacDock/issues/33)|P1|台前调度与 Dock 动画起点|基线有同屏点击起点和跨屏回退。另发现最后一组关闭后旧资源滞留及 DWM 提交失败缺降级。|55e73f6、48c7ce1 分别处理释放和单卡降级。Steam 闪烁和预览质量需实测。|
|[#34](https://github.com/Yuniuy/MacDock/issues/34)|P3|时钟显示秒|General 已有菜单栏秒开关。|验证开关保存、跨分钟、自动隐藏后重显。|
|[#35](https://github.com/Yuniuy/MacDock/issues/35)|P3|自定义音乐、图标、间距及提醒|音乐开关、消息提醒与旧 IconOverrides 读取已有。e82378a 已移除右键更改图标入口，自定义图标界面和间距控件仍是建议。|复用 #10、#19、#21 流程，暂缓新布局控件。|
|[#36](https://github.com/Yuniuy/MacDock/issues/36)|P3|顶部材质|玻璃或磨砂属于外观设计取舍。|暂缓，保留现有视觉语言。|
|[#37](https://github.com/Yuniuy/MacDock/issues/37)|P2|菜单重复及全屏边缘唤出|General 已精简重复入口。非独占全屏有独立唤出开关，完全隐藏优先。|按开关组合与独占游戏分开验收。通知入口重新布局延期。|
|[#38](https://github.com/Yuniuy/MacDock/issues/38)|P3|退出应用的确认|General 已有关闭确认开关且默认保留确认。|验证关闭当前和退出全部窗口，两种状态重启后均一致。|
|[#39](https://github.com/Yuniuy/MacDock/issues/39)|P1|QQ 闪烁及重复登录|General 对匹配 QQ 窗口走系统动画，后台会话优先用唯一托盘回调，歧义时显示选择面板。|未经真实 QQ 验收。验证多账号、退出至后台、最小化与再次激活，不强推登录。|
|[#40](https://github.com/Yuniuy/MacDock/issues/40)|P3|维护者关于功能取舍的说明|项目希望轻量且避免大量长尾选项。|记录为产品约束，非故障。|
|[#43](https://github.com/Yuniuy/MacDock/issues/43)|P1|DSH 报告句柄、内存及负载上升|12 月 29 日 `TomoyoIsPower` 补充 V49.8、Win11 专业版 25H2 26200.8457、功能包 1000.26100.304.0，后台运行可能频繁切窗或预览；`Yuniuy` 回复列为最高优先级稳定性问题并公布 646→382 句柄对照。|已修复多条路径（`88865d2`、`04fc56c`、`a2b047b`、`fafe3b9`、`19787e1`、`0e6d308`、`c8853de`），静默窗口 WGC 180s Batch 保持 376–377 句柄（少约 264 个）、Release `native_endurance` 36 轮净增 -1、多阶段压测 H 120s 平台 411.0。仍待 RTX 3060 7 小时真机验证，不要关闭。|
|[#44](https://github.com/Yuniuy/MacDock/issues/44)|P2|网易云封面停留在上一曲|标题更新时缩略图可能尚未更新，同一标题下原代码不再解码，比较时只看封面是否存在。|251f070 增加属性通知刷新、两次限时复查与内容去重。测试通过，客户端连续切歌待验。红心已按本地记录匹配，尚待客户端版本与未匹配曲目样例。|
|[#45](https://github.com/Yuniuy/MacDock/issues/45)|P2|底部后台应用小面板贴屏幕右侧|Dock 入口把横向锚点丢弃，所有面板都按工作区右对齐。|已自动化实测通过（96c87d9 五档缩放、负坐标、紧凑入口几何测试通过），待实屏目视确认。|
|[#46](https://github.com/Yuniuy/MacDock/issues/46)|P3|专用快捷方式页，收纳便携程序|现有轮盘容量与系统应用目录不满足自定义清单需求，和 #6 部分重叠。无附件或评论。|按用户决定暂缓。后续先确认容量、拖放排序、便携路径与重启持久化。|
|[#47](https://github.com/Yuniuy/MacDock/issues/47)|P3|建议增加本地字体选择（StephenLin9，2026-12-29）|反馈默认中文字体显示效果一般，建议增加本地字体选择选项。无附件或评论。|需要用户决策。待评估与已有 `Row::Dropdown(Key::InterfaceFont)` 及字体回退策略的关系，未擅自改动产品设计。|
