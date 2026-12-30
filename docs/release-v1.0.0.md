## MacDock 1.0.0 for Windows 11 x64

[Watch the 71-second tour](https://github.com/Yuniuy/MacDock/releases/download/v1.0.0/MacDock-1.0.0.mp4) · [完整中文更新日志](https://github.com/Yuniuy/MacDock/blob/v1.0.0/docs/release-v2.zh-CN.md)

- Keep a video in full screen on one display and work on another. The Dock and Stage Manager track full-screen windows by display, including custom frames in Chromium, Electron and Qt.
- Customize the menu bar with auto-hide, clock seconds and optional music controls. Choose whether to reveal the Dock in full screen and whether to confirm exit.
- See app icons and titles in Stage Manager. Mouse side-button switching is optional. Browser profile handling and tray access when running elevated have also changed.
- This build improves Chinese text input, note draft recovery and file writes. It also reduces repeated window scans during movement.

**Install or upgrade** — Back up settings and widgets, then exit MacDock before replacing files. Extract the entire Windows x64 ZIP into a new folder and run `macdock.exe`. Keep the fonts and scripts together. On V49.8, use Settings → General → Check for updates. Older versions should use the full ZIP. New configurations check GitHub by default. Saved preferences are preserved.

**Known limits** — This portable build is unsigned. Verify the ZIP against SHA256.txt and keep Windows protections enabled. If blocked, stop. [#43](https://github.com/Yuniuy/MacDock/issues/43) remains open for investigation of resource growth and stutter after frequent previews. The 24-hour run was incomplete. Windows 10, mixed-DPI setups, exclusive games and elevated tray interactions still need device testing.

## 中文说明

- 双屏可以分别识别全屏窗口。改善 Chromium、Electron 和 Qt 自绘窗口切换焦点时 Dock 与台前调度的显示，减少拖动时的重复扫描。
- 顶栏支持自动隐藏、秒钟和可选音乐控制，可设置全屏唤出 Dock 和退出确认。台前调度增加图标和标题，鼠标侧键切换可按需启用。
- 改进浏览器多配置、提权运行时的托盘交互、中文输入、便笺草稿恢复及文件写入。

**安装与升级**　建议先备份配置和组件数据。V49.8 可在「设置 → 通用 → 立即检查更新」升级。更早版本请手动下载完整 ZIP。手动安装时先退出 MacDock，将全部文件解压到新目录，保留字体和脚本，运行 `macdock.exe`。新配置默认检查 GitHub 更新，已有选择保留。

**已知限制**　本版未签名，请核对 SHA256.txt。若遭拦截，请停止运行并保留系统防护。#43 频繁预览后的资源增长和卡顿仍在排查，24 小时监测未跑满。Windows 10、混合 DPI、独占游戏和提权托盘仍待实机验证。

### Credits / 致谢

Based on [GodrezJr2/MacDock](https://github.com/GodrezJr2/MacDock) 0.8.4 (MIT). Thanks to [st-cx](https://github.com/st-cx) and [Rido-codes](https://github.com/Rido-codes) for their contributions, including the work adapted from [PR 41](https://github.com/Yuniuy/MacDock/pull/41) and [PR 42](https://github.com/Yuniuy/MacDock/pull/42), and to everyone who reported and tested issues.
