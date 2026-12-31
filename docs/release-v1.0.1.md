## MacDock 1.0.1 for Windows 11 x64

This maintenance release focuses on everyday window switching, notifications and desktop recovery.

- After an idle period, the Dock prepares the graphics device ahead of the first minimize. The transition keeps a cover over the real window until the first moving frames are ready. Stage Manager hands off to apps that restore themselves and keeps the sidebar moving smoothly when you reverse direction.
- The Dock and menu bar yield to windows that cover the reserved edges. Auto-hide uses the wallpaper treatment over title bars. Moving to media buttons across the gap keeps the Dock open.
- Show Desktop rechecks the visibility of widgets and bars. Side docks follow the primary display. MacDock also rechecks the Windows taskbar when Explorer starts.
- The Dock matches more QQ and WeChat notification sources. A minimized or hidden client no longer clears the badge just because it has a window. Clients that only animate their tray icon may still provide no usable signal.
- Repeated clicks reuse a detected Recycle Bin window. Recent apps launch from the correct folder, and changing a Launchpad category refreshes the view immediately.

**Install or upgrade** — Back up settings and widgets. On V1.0.0 or V49.8, use Settings → General → Check for updates. For a manual installation, exit MacDock, extract the entire ZIP to a new directory and start `macdock.exe`. Keep the scripts and fonts together. Existing update preferences are preserved.

**Limits** — This build is unsigned. Verify the ZIP against SHA256.txt and keep Windows protections enabled. If blocked, stop. [#43](https://github.com/Yuniuy/MacDock/issues/43) remains under investigation. Extended use, exclusive games, Steam, touchpad gestures, mixed-DPI hardware and live chat notifications still need broader testing.

## MacDock 1.0.1 中文更新日志

- **窗口动画**　空闲后提前准备图形设备，减少第一次点击程序坞时窗口先消失、动画后出现的间隙。应用自行恢复时，台前调度及时撤掉重复的窗口预览。侧栏在卡片换位时收起或反向展开，继续沿用原来的位置和速度。
- **自动隐藏和全屏**　遇到侵入预留区域、接近铺满屏幕的窗口时，顶栏和程序坞临时让出边缘。自动隐藏的顶栏覆盖标题栏时使用壁纸底色。鼠标从程序坞移向播放控制按钮时，经过间隙也能保持展开。
- **桌面和多屏**　显示桌面后复核组件、顶栏和程序坞的显示状态。修正左右侧程序坞的主屏定位，改善资源管理器启动期间系统任务栏与程序坞重叠的问题。
- **消息提醒**　改善 QQ、微信等应用的系统通知、任务栏闪烁与固定图标匹配，减少后台窗口误清红点。仅闪烁托盘图标且没有其他通知信号的客户端仍可能没有红点。
- **日常操作**　再次点击回收站时优先复用已识别的窗口。改善 QQ 退到后台后的窗口唤回和最近使用应用的再次启动。启动台更改分类后即时刷新。

**升级方式**　请先备份设置和组件数据。V1.0.0 和 V49.8 可在「设置 → 通用 → 立即检查更新」升级。手动安装请先退出 MacDock，将完整 ZIP 解压到新目录，保留脚本及字体，运行 `macdock.exe`。原来的更新偏好会保留。

**尚待验证**　本版未签名，请核对 SHA256.txt。若遭系统拦截，请暂停运行并保留系统防护。频繁预览后出现的资源增长与卡顿仍在 [#43](https://github.com/Yuniuy/MacDock/issues/43) 跟踪。独占游戏、Steam 特殊窗口、三指手势、不同缩放的多屏组合和真实聊天来信仍需更多实机反馈。

### Credits / 致谢

Based on [GodrezJr2/MacDock](https://github.com/GodrezJr2/MacDock) 0.8.4 (MIT). Thanks to [st-cx](https://github.com/st-cx) and [Rido-codes](https://github.com/Rido-codes) for their contributions, including the work adapted from [PR 41](https://github.com/Yuniuy/MacDock/pull/41) and [PR 42](https://github.com/Yuniuy/MacDock/pull/42), and to everyone who reported and tested issues.
