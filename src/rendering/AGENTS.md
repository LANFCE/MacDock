# 渲染与实时背景

遵循[仓库开发约定](../../AGENTS.md)。本区提供软件绘制、图像编解码、壁纸采样和实时背景捕获。Dock、浮窗、台前调度、组件和动画模块拥有各自的交互、业务状态与绘制时机。图标查询和持久化仍由 `src/icons` 负责。

## 文件边界与状态所有权

| 入口或文件 | 职责与约束 |
| --- | --- |
| [mod.rs](mod.rs) | 声明两条渲染路径。共用的 `ShellClass` 直接识别 UTF-16 窗口类名，桌面与任务栏的过滤条件不同。 |
| [gfx.rs](gfx.rs) | 保持 `crate::gfx` 的既有调用方式。提供共享颜色、形状、字体描述和材质参数快照。只为已有跨区调用者导出接口。 |
| [surface.rs](gfx/surface.rs) 与 [text.rs](gfx/text.rs) | `Surface` 拥有内存 DC、DIB、选中对象和真实分配长度。字体选择、字形和测量缓存归文字模块。 |
| [desktop.rs](gfx/desktop.rs) 与 [wallpaper.rs](gfx/wallpaper.rs) | 前者唯一持有桌面快照、渲染标记与失效代次，后者负责屏幕裁切、壁纸文件与背景色回退。不得持锁等待 Explorer。 |
| [image.rs](gfx/image.rs) 与 [icons.rs](gfx/icons.rs) | WIC 管理文件、流和 PNG 写入。保留原有 COM 单元，先验证像素长度，完整提交至同目录独占临时文件后替换。HICON 仅借用，GetIconInfo 返回的两张位图由本区释放。 |
| [pixels.rs](gfx/pixels.rs)、[lens.rs](gfx/lens.rs)、[glass.rs](gfx/glass.rs) | 分别负责预乘像素处理及阴影缓存、边缘折射采样、面板和 Dock 高光及涂层。三者可分别修改。 |
| [gfx/device.rs](gfx/device.rs) 与 [backdrop/device.rs](backdrop/device.rs) | 动画设备归 UI 线程，采集设备按独立代次共享。禁止将采集驱动调用并入 UI 设备生命周期。 |
| [backdrop.rs](backdrop.rs) 与 [layout.rs](backdrop/layout.rs) | `crate::backdrop` 持有 UI 侧区域、代次、消息和面板定时器。逻辑主 Dock 的 Hook 必须在安装线程解除。 |
| [worker.rs](backdrop/worker.rs) 与 [regions.rs](backdrop/regions.rs) | 采集线程独占会话列表、次序和暂存纹理。区域模块处理可见窗口枚举、边界和脏区。屏幕使用物理像素，纹理使用源内坐标，允许负屏幕原点。 |
| [session.rs](backdrop/session.rs)、[readback.rs](backdrop/readback.rs) | 单窗口回调只提交有效帧。像素回读按 RowPitch 逐行处理，成功 Map 的每条退出路径都必须 Unmap。 |
| [cleanup.rs](backdrop/cleanup.rs) 与 [retirement.rs](backdrop/retirement.rs) | 后台关闭会话并合并设备提交，跟踪单工作线程与全局的待回收数。禁止在 UI 上同步 Close、Flush 或等待采集线程退出。 |

## 跨区变更

1. 区内使用私有接口，兄弟模块间按需使用 `pub(super)`。跨区调用经过 `crate::gfx` 和 `crate::backdrop`。可依赖现有 Windows 绑定、tiny-skia、平台 COM、Shell 宽字符串转换、显示器、兼容性、语言和诊断接口。避免渲染反向依赖浮窗或 Dock 的界面实现。
2. `mod.rs`、`gfx.rs`、`backdrop.rs` 为公共冲突文件。先约定调用者和状态所有者，先合并兼容入口，再合并各私有实现和调用方，最后清理旧入口。并行任务分别认领子模块，接口变更由一人集成。
3. 调整 `WM_BACKDROP` 时同步核对 Dock 与浮窗的消息消费。参数 0 表示新帧、1 表示布局变化、2 表示完成读回。保留 Windows 10 不支持无边框捕获时的壁纸回退。旧代次输出不得覆盖新窗口。
4. 更改颜色、透明度或采样时检查预乘 BGRA 和边缘覆盖率。不要靠减帧或缩小采集范围掩盖性能问题。性能对照应记录输入、构建模式、采样周期与进程隔离方式。

## 验证

从仓库根目录运行以下定向回归。缺少网络时可在 Cargo 的 `--` 前加 `--offline`。

```powershell
rustfmt --edition 2021 --check src/rendering/mod.rs
cargo check --locked --all-targets
cargo test --locked -- gfx::dib_tests desktop_tests solid_background_is_the_desktop_colour smooth_text_tests wall_crop_preserves_bounds blank_capture_ignores_alpha reveal_settles_without_overshoot gfx::icons:: gfx::image:: gfx::pixels:: gfx::glass:: gfx::lens:: backdrop:: shell_class_keeps_desktop flyout:: platform::com::
```

GDI、设备和回读相关改动还要分别运行对应离屏探针。GDI 和 HANDLE 按进程计数，每个探针独立启动。WGC 和 D3D11 需要支持的 Windows 设备。

```powershell
cargo test --locked dib_lifetime_live -- --ignored --nocapture --test-threads=1
cargo test --locked capture_device_cross_thread_live -- --ignored --nocapture --test-threads=1
cargo test --locked staging_readback_live -- --ignored --nocapture --test-threads=1
```

字体相关改动需在测试可执行文件旁准备仓库原版 `fonts` 目录，单独运行 `private_faces_resolve_in_gdi --ignored --test-threads=1`。此测试只在进程内加载字体。若 `AddFontResourceExW` 返回 0，先检查文件内容、路径、进程权限和字体策略。已观察到同一程序及字体在低完整性 AppContainer 中失败，在普通 Windows 桌面进程中通过。记录两种结果，勿安装系统字体或变更安全策略。

真实桌面验收在隔离环境进行。核对壁纸切换、Explorer 重启、主屏变更、混合 DPI、显示器热插拔、跨屏拖动、隐藏恢复及高刷新率。完整 `gfx::` 回归中的 `wallpaper_loads_here` 会读取壁纸。仅在可捕获两个测试窗口的隔离桌面运行 `capture_switch_live`。禁止批量运行所有忽略项。
