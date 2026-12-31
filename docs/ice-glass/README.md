# MacDock 冰块液态玻璃（V4 Crystal-Ice Liquid Glass）

在 `MacDock`（基于 `V49.8`）上新增的一套**可选清透冰块液态玻璃 Dock 材质**，参考开源项目 [`iyinchao/liquid-glass-studio`](https://github.com/iyinchao/liquid-glass-studio) 的光学折射公式，并针对 CPU 分层渲染做了查找表与零分支优化。

> - **分支**：[`LANFCE/MacDock` (`custom/music-ime-glass`)](https://github.com/LANFCE/MacDock/tree/custom/music-ime-glass)
> - **改动差分**：[compare/60e917a...3278bd9](https://github.com/LANFCE/MacDock/compare/60e917a...3278bd9)（`357e0ba` 功能实现 + `3278bd9` 性能优化）

## 实拍效果（多彩窗口滑过底部 Dock 的实时折射与边缘色散）

### 完整桌面实拍
![冰块液态玻璃完整桌面实拍](./ice-desktop-full.jpg)

### 底部 Dock 实时折射特写
![冰块液态玻璃 Dock 实拍特写](./ice-dock-closeup.png)

## 功能亮点
- **双模式随时切换**（设置 → 液态玻璃 / `config.json`）：
  - `DockIceGlass = false`：保留原版经典无边框浅磨砂 Dock；
  - `DockIceGlass = true`：启用清透冰块液态玻璃。
- **可调折射强度滑块**：
  - `DockIceRefract`：范围 **`0%`–`300%`**（显示倍数 `0.0×`–`3.0×`，拖动实时生效，免重启）。
- **核心光学特性**：
  - **斯涅尔窄边缘折射**：仅在最外约 `18dp` 唇边弯折光线，中间区域平整通透不畸变；
  - **极克制棱镜色散**：`N_R / N_G / N_B = 0.975 / 1.0 / 1.025`，高反差画面滑过边缘时出现自然青/橙微色散；
  - **清透冰感（非牛奶白雾）**：色彩饱和度 `1.24×` 提亮 + 仅 `6.5%` 淡冰色罩染 + 细微上下拱面厚度明暗；
  - **双向菲涅耳湿玻璃亮边 + 阴影侧暗轮廓**：去掉硬白死框，亮/暗背景上都晶莹立体。

## 性能优化（[`3278bd9`](https://github.com/LANFCE/MacDock/commit/3278bd9)）
- **中间平直区域零分支直通**：约 60%～75% 像素跳过 SDF / 模糊 / 查找表，单次读取背景像素即可完成色彩提亮与冰透微调；
- **256 项预计算光学 LUT**：将 `asin` / `sin` / `tan` / `powf` 移出像素循环；
- **无三角双峰高光**：用恒等式 `sin(2·atan2(ny, nx) - π/2) ≡ ny² - nx²` 消除 `atan2` 与 `sin`；
- **边缘精简采样**：仅做 3 次移位双线性 RGB 采样（取代 30 次模糊采样），边缘更锐利；
- **滑块免重建背景**：拖动 `DockIceRefract` 时仅清空 `glass_layer`，不重建 `self.behind`。

## 提交与文件
- [`357e0ba`](https://github.com/LANFCE/MacDock/commit/357e0ba)：`feat: add V4 ice crystal Liquid Glass Dock mode and refraction strength slider`（`src/config.rs`, `src/gfx.rs`, `src/dock.rs`, `src/fly_settings.rs`, `src/i18n.rs`）
- [`3278bd9`](https://github.com/LANFCE/MacDock/commit/3278bd9)：`perf: optimize ice_liquid_glass with LUTs, trig-free glare, and interior fast path`（`src/gfx.rs`, `src/dock.rs`）

## 致谢
- [Yuniuy/MacDock](https://github.com/Yuniuy/MacDock)（MIT，上游 [GodrezJr2/MacDock](https://github.com/GodrezJr2/MacDock)）
- [iyinchao/liquid-glass-studio](https://github.com/iyinchao/liquid-glass-studio)（光学折射公式参考）
