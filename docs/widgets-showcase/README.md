# 桌面小组件全面升级展示（基于 v1.0.1）

> 继冰块液态玻璃 Dock（[#56](https://github.com/Yuniuy/MacDock/issues/56)）与启动展开开关（[#62](https://github.com/Yuniuy/MacDock/issues/62)）之后，基于上游 **v1.0.1**（`7a2ee4b`）针对 **桌面小组件** 进行了一轮较完整的体验与视觉升级。本目录收录了 4K 实拍图与对应提交记录（分支 [`LANFCE/MacDock` · `custom/v1.0.1-port`](https://github.com/LANFCE/MacDock/tree/custom/v1.0.1-port)），欢迎作者与社区参考或合并。

---

## 一、全桌面整体效果（4K · 200% DPI）

桌面所有小组件与底部程序坞现已统一为同源 **V4 液态玻璃（`ice`）** 质感，带厚边折射、彩虹色散与柔和磨砂不透明度调节；音乐卡片右侧可平滑展开独立 `1×1` **「播放列表」** 卡片：

![4K 全桌面整体效果（液态玻璃小组件 + 展开的播放列表 + 液态玻璃程序坞）](https://raw.githubusercontent.com/LANFCE/MacDock/custom/v1.0.1-port/docs/widgets-showcase/01_desktop_full.jpg)

---

## 二、本次新增与改造亮点总览

### 1. 新增两种竖向布局尺寸（共五档：`1×1` / `2×1` / `2×2` / `3×2` / `4×2`）
- 在原有 `小 (1×1)`、`宽 (2×1)`、`大 (2×2)` 的基础上，新增 **`竖 (3×2)`（`Size::Tall`）** 与 **`长 (4×2)`（`Size::ExtraTall`）** 两档竖向布局。
- 网格排版、右键菜单「调整大小」和「编辑小组件」尺寸按钮均已同步补全为 5 档（`小 / 宽 / 大 / 竖 / 长`），方便在屏幕侧边竖排展示行情或长歌词。

### 2. 全小组件新增 Dock 同款「液态玻璃」样式 + 实时「不透明度（磨砂感）」调节
- 在小组件的玻璃效果中新增第 6 种材质 **「液态玻璃（`ice`）」**（编辑面板中升级为清爽的 `2×3` 网格：`磨砂 / 透明 / 液态玻璃` + `深色 / 着色 / 鲜明`）。
- 全部桌面小组件及弹出的 `1×1` 播放列表卡片在选为「液态玻璃」时，直接复用与程序坞相同的 `gfx::ice_liquid_glass` 光学引擎（斯涅尔厚边折射、RGB 色散、通透冰面与双峰菲涅耳亮边），并与主设置中的 **「冰块折射强度」** 实时联动。
- 为兼顾亮色壁纸下的白色文字可读性，在「编辑小组件 → 布局」中新增实时预览的 **「不透明度（磨砂感）」滑块（`0%–100%`）**：在折射透镜之前叠加轻度微磨砂与柔暗底色，保留外圈锐利折射与亮边高光的同时让文字更清晰，同时增强了液态玻璃下的文字接触阴影。

![天气小组件（2×1 液态玻璃实拍）](https://raw.githubusercontent.com/LANFCE/MacDock/custom/v1.0.1-port/docs/widgets-showcase/02_widget_weather.png)

### 3. 「正在播放」音乐小组件：实时同步折行歌词 + 排版对齐 + 动画展开「播放列表」
- **实时同步 LRC 歌词**：自动读取 SMTC 曲目 ID（如网易云 `NCM-{id}`）拉取同步歌词，并以 `lrclib.net` 与本地 `.lrc` 兜底。
  - `2×1` 卡片：歌名与进度条之间展示实时滚动歌词，**长句自动折行**（单句最多折为 2 行、总计最多 4 行，不再轻易截断为 `...`），当前句加粗 + 高亮色 + 左侧指示竖条；
  - `2×2` 及以上大卡：上半区放封面、曲名、进度条与控制键，下半区独立展示多行滚动折行歌词。
- **细节与对齐优化**：
  - 将 `⏮` / `▶` / `⏭` 柔化为与进度条未播轨道一致的半透明磨砂白，并与歌名、歌词、进度条**严格左对齐**；
  - 在「编辑小组件」点击颜色圆点即可**实时更改当前歌词与进度条高亮色**（同时也支持主设置中的暖金/纯白/蓝/粉/绿与 Windows 原生取色器），并可调节 **歌词字号（`60%–140%`）**。
- **右对齐 `≡` 按钮 + 动画滑出「播放列表」`1×1` 独立卡片**：
  - 进度条右端正下方新增右对齐 `≡` 按钮，点击后在卡片右侧平滑滑出并淡入一张同款玻璃材质的 `1×1` **「播放列表」** 独立卡片（显示当前位置与总数，如 `16/84`），再次点击或右键卡片平滑收回；
  - 完整读取网易云本地 `playingList` 全部歌单，支持 **鼠标滚轮丝滑滚动**（缓存玻璃底图免重复模糊 + 离屏视口裁剪 + 右侧圆角滚动条 + 悬停手型高亮）；
  - **点击列表任意歌曲静默秒切**：配套极简零外部依赖的本地 BetterNCM 桥接插件 [`tools/betterncm-macdock-playlist`](https://github.com/LANFCE/MacDock/tree/custom/v1.0.1-port/tools/betterncm-macdock-playlist)，通过本机回环 `127.0.0.1` HTTP 长轮询即时推送（绕开 CEF 后台窗口定时器节流，最小化到托盘也能毫秒直达），同时支持 `⏮ / ▶ / ⏭` 极速切歌与三连快速刷封面；未安装插件时自动回退 `orpheus://song/<id>`。

![正在播放（2×1 折行同步歌词 + 左对齐控制键 + 右对齐 ≡）与右侧展开的 1×1 播放列表卡片](https://raw.githubusercontent.com/LANFCE/MacDock/custom/v1.0.1-port/docs/widgets-showcase/03_widget_music_playlist.png)

> 播放列表平滑展开 → 滚轮滚动 → 平滑收回实录动图（24fps）：
>
> ![点击 ≡ 展开播放列表、滚轮滚动与平滑收回动图](https://raw.githubusercontent.com/LANFCE/MacDock/custom/v1.0.1-port/docs/widgets-showcase/playlist_toggle_demo.gif)

### 4. 新增「自选行情（Stocks）」小组件：分时走势图 + 饱和度可调 + 内置图形化搜索管理
- 适配 `1×1` 至 `4×2` 全五档尺寸（推荐 `3×2` 或 `2×2`），展示标的简称、当日 5 分钟分时走势图（带昨收虚线基准）、实时价与柔和低饱和度红绿涨跌胶囊，界面无冗余底栏。
- **内置图形化自选股管理**：点击行情卡片直达「编辑小组件」，无需手动改文本文件，即可直接在面板内**按中文名或代码实时搜索**（如输入 `苹果` / `AAPL` / `7203`），一键添加、上下排序或删除；在「编辑小组件」顶部也直接提供 **「行情颜色饱和度（`20%–100%`）」** 实时滑块。
- **多数据源 & 实时桥接**：内置免配置公开行情，并支持优先读取本地只读 `moomoo OpenD` 实时桥接脚本 [`tools/moomoo_opend_bridge.py`](https://github.com/LANFCE/MacDock/blob/custom/v1.0.1-port/tools/moomoo_opend_bridge.py) 输出的 `moomoo_quotes.json`。

![自选行情小组件（3×2 液态玻璃 + 分时走势图 + 柔和红绿胶囊）](https://raw.githubusercontent.com/LANFCE/MacDock/custom/v1.0.1-port/docs/widgets-showcase/04_widget_stocks.png)

---

## 三、新增设置项一览（附各面板实拍图）

### 1. 编辑小组件 — 自选行情面板
> 包含五档尺寸按钮（`小/宽/大/竖/长`）、**行情颜色饱和度** 滑块、内置 **股票搜索与自选股排序/删除**、`2×3` **玻璃效果**（新增 `液态玻璃`）以及 **不透明度（磨砂感）** 滑块：

![编辑小组件 — 自选行情面板](https://raw.githubusercontent.com/LANFCE/MacDock/custom/v1.0.1-port/docs/widgets-showcase/05_edit_widgets_stocks.png)

### 2. 编辑小组件 — 正在播放面板
> 包含单卡 11 色实时高亮圆点、**歌词字号** 滑块，以及右侧统一的玻璃材质与不透明度设置：

![编辑小组件 — 正在播放面板](https://raw.githubusercontent.com/LANFCE/MacDock/custom/v1.0.1-port/docs/widgets-showcase/06_edit_widgets_music.png)

### 3. 程序坞设置 → 桌面
> 新增全局 **歌词字号**（`LyricSize`）、**歌词高亮颜色**（`LyricColor`，5 预设 + 原生自定义取色器）与 **行情颜色饱和度**（`StockSat`），修改后跨线程实时刷新桌面卡片：

![程序坞设置 — 桌面页新增小组件设置项](https://raw.githubusercontent.com/LANFCE/MacDock/custom/v1.0.1-port/docs/widgets-showcase/07_settings_desktop.png)

### 4. 程序坞设置 → 液态玻璃
> **冰块液态玻璃** 开关与 **冰块折射强度** 滑块现已同步驱动底部 Dock 与全部「液态玻璃」小组件，拖动滑块可实时观察 Dock 与桌面小组件一起改变折射效果：

![程序坞设置 — 液态玻璃折射强度（同步驱动 Dock 与小组件）](https://raw.githubusercontent.com/LANFCE/MacDock/custom/v1.0.1-port/docs/widgets-showcase/08_settings_liquid_glass.png)

---

## 四、配套开源插件致谢 & 代码提交记录

如果同样使用 **网易云音乐 3.x PC 客户端** 希望让「正在播放」小组件支持实时同步歌词、进度条和播放列表静默切歌，可以搭配：
- **BetterNCM**（`BetterNCM` 1.3.4 x64）+ **[InfLink-rs](https://github.com/apoint123/InfLink-rs)**（为网易云 3.x 补全原生 Windows SMTC 曲目 ID 与毫秒进度，非常感谢作者！）
- 本分支附带的零配置本地桥接脚本：[`tools/betterncm-macdock-playlist`](https://github.com/LANFCE/MacDock/tree/custom/v1.0.1-port/tools/betterncm-macdock-playlist)（播放列表点击静默切歌）与 [`tools/moomoo_opend_bridge.py`](https://github.com/LANFCE/MacDock/blob/custom/v1.0.1-port/tools/moomoo_opend_bridge.py)（可选 `moomoo OpenD` 实时行情桥接）。

### 本次改动提交清单（分支 `LANFCE/MacDock` · `custom/v1.0.1-port`，共 8 个提交，23 个文件，`+3377 / -101`，578 项单元测试全通过）
- `da70f50`：新增竖向尺寸与可编辑自选行情小组件（含分时走势图与 `moomoo OpenD` 桥接）
- `40a15a8`：「正在播放」接入实时同步 LRC 歌词（`2×1` / `2×2`），调整竖向尺寸为 `3×2` 并柔和化行情配色
- `0af329c`：新增 `LyricSize` / `LyricColor` / `StockSat` 设置项、补全五档小组件尺寸、柔化媒体控制键、内置股票搜索与排序/删除编辑 UI
- `7cb8f60`：长歌词自动回行（单句最多 2 行，`2×1` 最多显示 4 行）
- `70b17cc`：控制键左对齐、新增 `≡` 动画滑出队列卡片、修复单卡配色与跨线程实时刷新、在编辑面板置入行情饱和度与歌词字号滑块
- `53ea0d4`：`≡` 按钮与进度条右对齐、完整读取歌单支持滚轮滚动的「播放列表」卡片与点击静默切歌
- `cf76532`：全桌面小组件与播放列表卡片新增 Dock 同源「液态玻璃（`ice`）」材质并联动折射滑块
- `2b63c9c`：编辑面板新增实时「不透明度（磨砂感）」滑块 + 升级本机 `127.0.0.1` 长轮询即时切歌通道解决后台延迟
