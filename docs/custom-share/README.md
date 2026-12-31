# 基于 MacDock V49.8 的自用定制与开源插件组合分享

首先非常感谢 **[Yuniuy/MacDock](https://github.com/Yuniuy/MacDock)**（以及上游 **[GodrezJr2/MacDock](https://github.com/GodrezJr2/MacDock)**，MIT）做出这么轻快好看的桌面程序坞！也感谢下面所有配合使用的开源项目作者。

> - **源码分支**：[`LANFCE/MacDock` (`custom/music-ime-glass`)](https://github.com/LANFCE/MacDock/tree/custom/music-ime-glass)
> - **完整差分对比（基于 `V49.8` `eba48d3`）**：[compare/eba48d3...bf4055c](https://github.com/LANFCE/MacDock/compare/eba48d3...bf4055c)（11 个文件，`+496 / -50`）

## 效果截图

### 完整 4K 桌面效果（顶栏 `[● EN]` + 铃铛 + 底部无边框磨砂 Dock + 双态垃圾桶）
![完整 4K 桌面效果](./desktop-full.jpg)

### 顶部菜单栏特写（中文 `[● 中]` 状态胶囊 + 通知中心铃铛）
![顶部菜单栏输入法胶囊与通知中心铃铛](./menubar-ime-zh.png)

### 通知中心面板（当前代码内置示例数据渲染，含单条 `×` 与「清除全部」）
![通知中心示例预览](./notification-center-demo.png)

## 本分支 5 个提交的更新内容

| 提交 | 修改说明 | 主要文件 |
| :--- | :--- | :--- |
| [`ccc579e`](https://github.com/LANFCE/MacDock/commit/ccc579ea27fee12c70eb17732223952fa301921e) | 新增左侧音乐控制器显示开关（`DockMusic`）、顶栏输入法状态胶囊（`MenuBarIme`）及无边框高透明玻璃调节（边框接入 `GlassLevels[3]` 并放宽透明下限） | `Cargo.toml`, `src/config.rs`, `src/dock.rs`, `src/dock_controls.rs`, `src/fly_settings.rs`, `src/gfx.rs`, `src/i18n.rs`, `src/main.rs`, `src/menubar.rs` |
| [`af1a43e`](https://github.com/LANFCE/MacDock/commit/af1a43e09952fe6878d72987c5ff1af726fbe2cc) | 支持在 `icon-adjustments` 中自定义空/满双态回收站图标（`SHQueryRecycleBinW`） | `src/icon_adjustments.rs`, `src/dock.rs` |
| [`6c72699`](https://github.com/LANFCE/MacDock/commit/6c726997c6b113551fb63202b2a376965d2ac50a) | 新增顶部菜单栏不透明度滑块（`MenuBarOpacity`）及无边框模式下 Dock 的浅磨砂底雾 | `src/config.rs`, `src/dock.rs`, `src/fly_settings.rs`, `src/i18n.rs`, `src/main.rs`, `src/menubar.rs` |
| [`47f82da`](https://github.com/LANFCE/MacDock/commit/47f82daa203865c73441407b735a057bff1206e4) | 在顶部菜单栏右侧新增通知中心铃铛按钮与未读红点 | `src/menubar.rs` |
| [`bf4055c`](https://github.com/LANFCE/MacDock/commit/bf4055c6136ac0640ac5e34c4ba06a2cb6a12736) | 修复通知中心无法永久清除的问题：新增每卡 `×` 按钮、「清除全部」持久化至 `notifications-cleared.json`（不改写系统只读库）、同步熄灭顶栏未读红点、避免点击 `×` 误触发滑动 | `src/badges.rs`, `src/menubar.rs` |

> 说明：本分支基于 `V49.8`（`eba48d3`）。上游 `v1.0.0` 已官方吸收了 `DockMusic` 开关并重构了目录结构；如需移植输入法胶囊、菜单栏不透明度或通知中心持久化清除到 `v1.0.0`，直接参考上方各 commit 差分即可。

## `git diff --stat eba48d3..bf4055c`

```text
 Cargo.toml              |   1 +
 src/badges.rs           | 128 +++++++++++++++++++----
 src/config.rs           |  14 +++
 src/dock.rs             |  32 ++++--
 src/dock_controls.rs    |  32 ++++--
 src/fly_settings.rs     |  25 ++++-
 src/gfx.rs              |  19 ++--
 src/i18n.rs             |   3 +
 src/icon_adjustments.rs |  18 ++++
 src/main.rs             |   9 +-
 src/menubar.rs          | 265 ++++++++++++++++++++++++++++++++++++++++++++++--
 11 files changed, 496 insertions(+), 50 deletions(-)
```

## 搭配使用的开源工具与致谢

> 下面这些工具均为各自作者的开源作品，我只是搭配使用（实测全部常驻组件合计仅约 ~209 MB 内存，非常轻快）：

| 功能 | 项目 | 协议 | 说明 |
| :--- | :--- | :--- | :--- |
| **光标旁输入法圆点** | [HaujetZhao/IME-Indicator](https://github.com/HaujetZhao/IME-Indicator) | MIT | 在闪动的输入光标下方显示红/蓝/粉/深蓝状态圆点（可关闭鼠标随动圆点，仅留文本光标） |
| **macOS 磨砂右键菜单** | [moudey/Shell](https://github.com/moudey/Shell)（Nilesoft Shell） | MIT | 无独立后台进程（`shell.dll` 仅 1.85 MB），深色亚克力圆角 + 苹果蓝高亮；**踩坑提示**：4K 200% 缩放下请勿显式设置 `font.size` |
| **Finder 风格文件管理器** | [Koimsurai/Arke](https://github.com/Koimsurai/Arke) | AGPL-3.0 | 可关联到 Dock 最左侧 Finder 图标，速度很快、支持文件夹容量显示 |
| **macOS 风格鼠标指针** | [ful1e5/apple_cursor](https://github.com/ful1e5/apple_cursor) | GPL-3.0 | 静态指针配置，零后台内存占用 |
| **空/满双态回收站图标** | [vinceliuice/WhiteSur-icon-theme](https://github.com/vinceliuice/WhiteSur-icon-theme) | GPL-3.0 | `user-trash.svg` / `user-trash-full.svg` 渲染为透明 PNG 配合 `af1a43e` 使用 |
| **Chrome / VS Code 等圆角图标** | [donavon/big-sur-icons](https://github.com/donavon/big-sur-icons) | MIT | 仅替换个人 Dock 显示图标 |

*另注：Finder / Terminal / Music / 设置等部分图标参考了 `zagnut531/macOS-26-Icons`（该仓库未附开源协议且包含 Apple 版权素材，仅限个人研究，请勿打包二次分发）。*

再次感谢以上所有开源项目的作者！
