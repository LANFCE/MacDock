# 模块地图和状态所有权

源码入口均相对 `src/`。`mod.rs` 管理区域内的模块可见性，运行入口保留在 [main.rs](../src/main.rs)。新增行为先找下表中的持有者。历史路径与现在的候选范围见 [module-paths.json](module-paths.json)。

| 区域 | 首先查看 | 主要接口和状态 | 边界 |
|---|---|---|---|
| [runtime](../src/runtime/) | `mod.rs`、`pump.rs`、`geometry.rs`、`dispatch.rs`、`displays.rs` | `run`、`App`、`Ev` 和 UI 事件队列。持有 Dock 集合、窗口、服务与显示协调 | 仅此处协调跨区域动作。不要在窗口回调中借用整个 App |
| [dock](../src/dock/) | `events.rs`、`frame.rs`、`layout.rs`、`paint.rs`、`reservation.rs`、`recycle.rs`、`attention.rs`、`batteries.rs`、`controls.rs` 与 `controls/{layout,paint}.rs` | 每屏 `Dock` 持有布局、悬停、固定项视图、图标样本、控制条、电池磁贴渲染与 AppBar，事件通过 `DockEv`，动作通过 `Act` | 应用枚举归 Shell，实际切换与确认走窗口和动画接口 |
| [dock/quick](../src/dock/quick/) | `mod.rs`、`slots.rs`、`layout.rs`、`paint.rs`、`gesture.rs`、`click_pick.rs`、`editor.rs`、`tests.rs` | 快捷轮盘的触发、手势、槽位、几何布局、绘制和编辑临时值（`Prefs` 已迁至 `config::quick` 并兼容重导出） | 台前调度和轮盘入口互斥，配置写回按最新快照合并 |
| [windowing](../src/windowing/) | `shell.rs`、`shell/enumeration.rs`、`shell/recycle.rs`、`preview_worker.rs`、`fullscreen.rs`、`fullscreen/snapshot.rs`、`taskbar.rs`、`fan.rs`、`picker.rs`、`overview.rs` 与 `overview/{layout,paint}.rs` | 窗口身份、焦点令牌、全屏覆盖判定、Explorer 恢复标志、预览线程与窗口总览 | 不维护第二份 Dock 项。异步命令核对 HWND 与 PID |
| [stage](../src/stage/) | `groups.rs`、`switching.rs`、`preview.rs`、`flight.rs`、`sidebar.rs` | 持有窗口组、停放、卡片、DWM 预览与恢复状态 | 当前布局和最后提交的命中几何须分清。只由此区决定停放与恢复 |
| [animation](../src/animation/) | `genie.rs` 与 `genie/`、`genie_gpu.rs`、`desktop_slide.rs`、`snow.rs` 与 `snow/{paint,physics}.rs` | `Genie` 的单一状态机管理播放、反向、抓取、快照和真实动作；降雪物理与绘制分离，`snow::active` 供配置/绘制判断 | 设备绘制不决定焦点。失败路径继续兑现合法的原窗口动作 |
| [rendering](../src/rendering/) | `gfx.rs`、`backdrop.rs` 及其子目录 | `Surface`、图像编解码、材质、文字、WGC 采集和映射 | 不直接读取面板状态。拥有 GDI 对象和 GPU 映射的一方负责释放 |
| [widgets](../src/widgets/) | `mod.rs`、`dates.rs`、`lighting.rs`、`paint.rs`、`context_menu.rs`、`interaction.rs`、`layout.rs`、`window.rs`、`widget_cfg.rs`、`widget_data.rs`、`fly_widgets.rs` | 桌面卡片、日期/光照/绘制、布局、数据快照、编辑视图和任务文件版本 | 使用编辑器的草稿和配置事务。外部数据不改变未提交正文 |
| [editor](../src/editor/) | `notes.rs` | 编辑会话、正文输入、保存和退出清理 | 面板的 IMM 桥在 `flyout/ime.rs`。新增输入框要覆盖合成和焦点 |
| [settings](../src/settings/) | `fly_settings.rs`、`schema.rs`、`widgets_ui.rs`、`settings_matrix.rs` | `Key`、`Change`、设置项声明、UI 控件、视图值和变更映射 | 不注册系统热键。应用由 `runtime/settings.rs` 负责，持久化归 config |
| [config](../src/config.rs) | `config.rs`、`config/codec.rs`、`config/quick.rs`、`config/storage.rs` | 配置模型、兼容字段、快捷轮盘 `Prefs`、路径（含 4 MiB 上限与 `USERPROFILE` 回退）、事务、校验、备份与原子替换 | 禁止用默认对象覆盖先前读取失败的存档。新增写入通过专用数据接口 |
| [pins](../src/pins.rs) | `pins.rs`、`pins/profiles.rs` | 固定项目标与配置档的匹配 | 运行窗口识别归 Dock 和 Shell，图标处理归 icons |
| [icons](../src/icons/) | `tile.rs`、`icon_adjustments.rs` | 图标平铺、可见内容边界与视觉校正 | 不接管进程枚举和生命周期。Dock 成品缓存由 `dock/icon_cache.rs` 管理 |
| [input](../src/input/) | `keyboard.rs`、`winkey.rs`、`dropfiles.rs` | Win 键组合识别、拖放注册与文件消息 | 业务逻辑只消费事件，不在钩子里枚举、截图或写盘 |
| [platform](../src/platform/) | `messages.rs`、`window.rs`、`text.rs`、`com.rs`、`display.rs`、`power.rs`、`sysctl.rs`、`wireless/{mod,providers}.rs` | 消息返回值、宿主创建、UTF-16 文本原语、线程公寓、显示与无线电量采集（含碰撞重试原子缓存） | 不根据应用设置改变任务栏或管理分组 |
| [flyout](../src/flyout/) | `mod.rs`、`content.rs`、`ui.rs`、`glass.rs`、`menu.rs`、`ime.rs`、`badges.rs` | 浮窗生命周期、内容协议、UI 原语、玻璃渲染、上下文菜单、焦点与合成事件、通知角标 | 内容委托拥有该业务的区域。模态退出只归还真正的 WM_QUIT |
| [launcher](../src/launcher/) | `apps.rs`、`history.rs`、`launchpad.rs`、`spotlight.rs` | 程序目录、启动排序和最近使用、搜索结果 | 应用记录只从一处读写。真实应用及搜索历史不可写入测试附件 |
| [switcher](../src/switcher/) | `mod.rs`、`hook.rs`、`layout.rs`、`paint.rs`、`switcher_probe.rs`、`tests.rs` | 快捷应用切换会话、低级键盘钩子线程、按键票据、几何布局、绘制和独立宿主 | Dock 多窗口预览可在切换器关闭时独立工作 |
| [menubar](../src/menubar/) | `mod.rs`、`appbar.rs`、`app_menu.rs`、`paint.rs`、`foreground.rs`、`status.rs`、`glyphs.rs`、`system_actions.rs`、`fly_cc.rs` 与 `fly_cc/{system,paint}.rs`、`fly_*.rs` | 菜单栏占位、前台菜单、绘制、单一网络监听协调和控制中心面板 | 系统读写归平台接口，图像采集不依赖菜单栏服务 |
| [tray](../src/tray/) | `mod.rs`、`fly_tray.rs`、`standard.rs`、`runtime/standard_tray.rs` | 托盘图标身份、接收方校验、点击及浮窗 | 不扩大低完整性消息范围，按下和释放之间校验目标 |
| [integrations](../src/integrations/) | `music.rs`、`wechat.rs`、`qq.rs`、`ai_usage.rs` 与 `ai_usage/{providers,antigravity}.rs`、`claude_oauth.rs` | 第三方进程适配、媒体与授权元数据 | 不让 UI 直接读取凭据，不在诊断或测试输出记录令牌 |
| [update](../src/update.rs) | `update.rs`、`update/signed.rs`、`update/*.ps1` | 版本、更新开关、签名检查、替换与回滚 | 保留打包与签名路径。不在常规测试使用日用程序目录 |
| [diagnostics](../src/diagnostics/) | `mod.rs`、`hang.rs`、`support.rs`、`soak_tests.rs` | 独立诊断、阶段记录、线程健康、支持提示与隔离多阶段压测夹具 | 不在只读诊断路径启动 Dock 或重写设置 |
| [i18n](../src/i18n.rs) | `i18n.rs` | 语言选择和文案映射 | 仅提供翻译，不实现界面行为 |

## 常见跨区域改动

- 回收站入口由 `dock/recycle.rs` 的 `TrashClick` 合并重复点击，`windowing/shell/recycle.rs` 在独立线程查找已有窗口，只返回窗口身份。UI 线程复核目标、时效和前台是否改变，经现有 Dock 动作分发最小化与还原。
- 未读提醒由 `flyout/badges.rs` 提供系统通知来源，`dock/attention.rs` 做图标匹配。多屏共用通知已读时间。不能把失败或忙碌当成空通知列表。

- DPI 或热插拔由 `platform/display` 提供监视器信息，`runtime/displays` 做增删，`dock/reservation` 重建本屏资源，`stage` 重算卡片。旧 AppBar 和旧预览不能被遗留。
- 新设置从字段和默认值开始，依次覆盖反序列化、设置键、运行时应用、界面同步、重启回读和回滚。只修改 UI 开关不足以完成一项设置。
- 新动画把时间轴或几何添加到 `animation`。调用点负责应用行为，图形区负责像素。每次回退都要观察真实窗口和覆盖层两侧。
- 文字编辑先识别正在合成、已提交和已持久化三种状态。输入处理、编辑器和数据所有者分开测试，再在同一个真实输入法会话验收。
