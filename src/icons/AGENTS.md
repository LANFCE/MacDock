# 图标外观与平铺（icons）

遵循[仓库开发约定](../../AGENTS.md)。本区负责将 Windows 原始图标规整为统一圆角方形（squircle）外观及可选的自定义图标替换/视觉校正。实际 Shell 取图在 `windowing::shell`，成品缓存由 `dock::icon_cache` 持有。

## 核心文件与入口

| 文件 | 职责与公开入口 |
| --- | --- |
| [mod.rs](mod.rs) | 导出 `tile` 与 `icon_adjustments` |
| [tile.rs](tile.rs) | `native`、`native_sized`、`make`、`fit`（无 `unsafe` 纯像素运算） |
| [icon_adjustments.rs](icon_adjustments.rs) | `render`（独立于主 `config.json` 的可选自定义 Dock 图标规则加载与渲染） |

## 状态所有者与允许依赖

- 本区无窗口、无线程、无 `unsafe` 代码；仅 `icon_adjustments::RULES` 缓存只读规则。
- 允许依赖 `config`、`rendering::gfx`、`windowing::shell` 与 `tiny_skia` / 标准库。

## 资源生命周期、风险与跨区规则

1. **安全与兜底**：`icon_adjustments.rs` 必须忽略损坏文件、非法缩放值与非本地图像路径；缺失 PNG 时回退原始图标且不改变槽位尺寸。精确固定项规则优先于 exe 级规则。
2. **预乘像素不变量**：`tile.rs` 输出须严格满足预乘 Alpha 不变量且保持白色标识与背景覆盖率不溢出。
3. **高冲突文件**：`tile.rs`。调整尺寸算法时同步跑 `dock::` 图标快照检查与 `icons::` 全测。

## 必跑测试

```powershell
cargo check --locked --all-targets
cargo test --locked -- icons:: tile:: icon_adjustments::
```

本区当前全部单元测试均为纯内存/临时文件测试，无 `#[ignore]` 依赖。
