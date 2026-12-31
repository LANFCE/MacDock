# 基于 MacDock V49.8 的完整自用定制与开源插件组合分享

把在 **`MacDock V49.8`** 上完成的全部 **7 个代码提交**（`11` 个文件，`+824 / -67` 行）以及配套开源工具组合完整汇总在这里。

> - **源码分支**：[`LANFCE/MacDock` (`custom/music-ime-glass`)](https://github.com/LANFCE/MacDock/tree/custom/music-ime-glass)
> - **完整代码差分（基于 `V49.8` `eba48d3`）**：[compare/eba48d3...3278bd9](https://github.com/LANFCE/MacDock/compare/eba48d3...3278bd9)
> - **上游展示帖**：[`Yuniuy/MacDock#56`](https://github.com/Yuniuy/MacDock/issues/56)

## 效果截图

### 1. 冰块清透液态玻璃 Dock（多彩网页滑过，折射强度 `194%`）
![冰块液态玻璃完整桌面实拍](../ice-glass/ice-desktop-full.jpg)

### 2. 底部 Dock 实时折射与棱镜色散特写
![冰块液态玻璃 Dock 实拍特写](../ice-glass/ice-dock-closeup.png)

### 3. 经典无边框浅磨砂对比（纯壁纸，顶栏 `[● EN]` + 隐藏左侧音乐栏 + 双态垃圾桶）
![纯壁纸桌面效果（经典浅磨砂对照）](./desktop-full.jpg)

### 4. 顶部菜单栏特写（中文 `[● 中]` 状态胶囊 + 通知中心铃铛）
![顶部菜单栏输入法胶囊与通知中心铃铛](./menubar-ime-zh.png)

### 5. 通知中心面板（当前代码内置示例数据渲染，含单条 `×` 与「清除全部」）
![通知中心示例预览](./notification-center-demo.png)

### 6. 顶栏输入法胶囊 + `IME-Indicator` 光标圆点双联动（中 / 英实拍）
![中文输入状态联动：顶栏红点 + 光标下红点](./ime-zh-combo.jpg)
![英文输入状态联动：顶栏蓝点 + 光标下蓝点](./ime-en-combo.jpg)

### 7. `Nilesoft Shell` macOS 深色磨砂圆角 + 苹果蓝高亮右键菜单
![Nilesoft Shell macOS 磨砂右键菜单](./nilesoft-menu.jpg)

### 8. `ful1e5/apple_cursor` macOS 风格鼠标指针（悬停冰块 Dock 实拍）
![ful1e5/apple_cursor macOS 指针实拍](./apple-cursor-live.png)

## 全部 7 个代码提交汇总

| 提交 | 修改说明 | 主要文件 |
| :--- | :--- | :--- |
| [`ccc579e`](https://github.com/LANFCE/MacDock/commit/ccc579ea27fee12c70eb17732223952fa301921e) | 新增左侧音乐控制器显示开关（`DockMusic`）、顶栏输入法状态胶囊（`MenuBarIme`）及无边框高透明玻璃调节（边框接入 `GlassLevels[3]` 并放宽透明下限） | `Cargo.toml`, `src/config.rs`, `src/dock.rs`, `src/dock_controls.rs`, `src/fly_settings.rs`, `src/gfx.rs`, `src/i18n.rs`, `src/main.rs`, `src/menubar.rs` |
| [`af1a43e`](https://github.com/LANFCE/MacDock/commit/af1a43e09952fe6878d72987c5ff1af726fbe2cc) | 支持在 `icon-adjustments` 中自定义空/满双态回收站图标（`SHQueryRecycleBinW`） | `src/icon_adjustments.rs`, `src/dock.rs` |
| [`6c72699`](https://github.com/LANFCE/MacDock/commit/6c726997c6b113551fb63202b2a376965d2ac50a) | 新增顶部菜单栏不透明度滑块（`MenuBarOpacity`）及无边框模式下 Dock 的浅磨砂底雾 | `src/config.rs`, `src/dock.rs`, `src/fly_settings.rs`, `src/i18n.rs`, `src/main.rs`, `src/menubar.rs` |
| [`47f82da`](https://github.com/LANFCE/MacDock/commit/47f82daa203865c73441407b735a057bff1206e4) | 在顶部菜单栏右侧新增通知中心铃铛按钮与未读红点 | `src/menubar.rs` |
| [`bf4055c`](https://github.com/LANFCE/MacDock/commit/bf4055c6136ac0640ac5e34c4ba06a2cb6a12736) | 修复通知中心无法永久清除的问题：新增每卡 `×` 按钮、「清除全部」持久化至 `notifications-cleared.json`（不改写系统只读库）、同步熄灭顶栏未读红点、避免点击 `×` 误触发滑动 | `src/badges.rs`, `src/menubar.rs` |
| [`357e0ba`](https://github.com/LANFCE/MacDock/commit/357e0ba) | 新增 V4 冰块清透液态玻璃 Dock 模式（`DockIceGlass`）与折射强度滑块（`DockIceRefract` `0%`–`300%`） | `src/config.rs`, `src/gfx.rs`, `src/dock.rs`, `src/fly_settings.rs`, `src/i18n.rs` |
| [`3278bd9`](https://github.com/LANFCE/MacDock/commit/3278bd9) | 性能优化 `ice_liquid_glass()`：256 项预计算光学 LUT + 无三角高光 + 中间平直区零分支直通 + 滑块拖动免重建 `self.behind` | `src/gfx.rs`, `src/dock.rs` |

## `git diff --stat eba48d3..3278bd9 -- Cargo.toml src/`

```text
 Cargo.toml              |   1 +
 src/badges.rs           | 128 +++++++++++++++++++---
 src/config.rs           |  24 +++++
 src/dock.rs             |  84 +++++++++++----
 src/dock_controls.rs    |  32 ++++--
 src/fly_settings.rs     |  45 +++++++-
 src/gfx.rs              | 280 ++++++++++++++++++++++++++++++++++++++++++++++--
 src/i18n.rs             |   5 +
 src/icon_adjustments.rs |  18 ++++
 src/main.rs             |   9 +-
 src/menubar.rs          | 265 +++++++++++++++++++++++++++++++++++++++++++--
 11 files changed, 824 insertions(+), 67 deletions(-)
```

## 搭配使用的开源工具与致谢

| 功能 | 项目 | 协议 | 说明 |
| :--- | :--- | :--- | :--- |
| **Dock 主体** | [Yuniuy/MacDock](https://github.com/Yuniuy/MacDock)（上游 [GodrezJr2/MacDock](https://github.com/GodrezJr2/MacDock)） | MIT | 核心程序坞与顶部菜单栏 |
| **液态玻璃光学公式参考** | [iyinchao/liquid-glass-studio](https://github.com/iyinchao/liquid-glass-studio) | 开源 | 斯涅尔窄边缘折射与双峰斜向高光公式参考 |
| **光标旁输入法圆点** | [HaujetZhao/IME-Indicator](https://github.com/HaujetZhao/IME-Indicator) | MIT | 在闪动的输入光标下方显示红/蓝/粉/深蓝状态圆点（可关闭鼠标随动圆点，仅留文本光标） |
| **macOS 磨砂右键菜单** | [moudey/Shell](https://github.com/moudey/Shell)（Nilesoft Shell） | MIT | 无独立后台进程（`shell.dll` 仅 1.85 MB），深色亚克力圆角 + 苹果蓝高亮；**踩坑提示**：4K 200% 缩放下请勿显式设置 `font.size` |
| **Finder 风格文件管理器** | [Koimsurai/Arke](https://github.com/Koimsurai/Arke) | AGPL-3.0 | 可关联到 Dock 最左侧 Finder 图标，速度快、支持文件夹容量显示 |
| **macOS 风格鼠标指针** | [ful1e5/apple_cursor](https://github.com/ful1e5/apple_cursor) | GPL-3.0 | 静态指针配置，零后台内存占用 |
| **空/满双态回收站图标** | [vinceliuice/WhiteSur-icon-theme](https://github.com/vinceliuice/WhiteSur-icon-theme) | GPL-3.0 | `user-trash.svg` / `user-trash-full.svg` 渲染为透明 PNG 配合 `af1a43e` 使用 |
| **Chrome / VS Code 等圆角图标** | [donavon/big-sur-icons](https://github.com/donavon/big-sur-icons) | MIT | 仅替换个人 Dock 显示图标 |

*另注：Finder / Terminal / Music / 设置等部分图标仅个人自用参考了无协议的 `zagnut531/macOS-26-Icons`（含 Apple 版权素材，未打包分发）。*

再次感谢以上所有开源项目的作者！
