# MacDock 运行架构

适用于当前本地稳定性分支。历史问题与贡献对应 [Issue 清单](issues.md)、[PR 审查](pr-review.md)。文件移动用 [路径清单](module-paths.json) 查找。旧版发布说明不能代替本分支的运行时约定。

## 一次交互怎样到达屏幕

```mermaid
flowchart TD
    entry["main.rs"] --> rt["runtime · 单实例、启动、退出"]
    hook["平台回调 / 窗口过程 / 系统热键"] --> events["runtime/events · UI 线程事件"]
    rt --> pump["runtime/pump · 等待消息、按帧推进"]
    events --> pump
    pump --> dispatch["runtime/dispatch · App"]
    dispatch --> dock["dock · 每屏一个 Dock"]
    dispatch --> stage["stage · 组、侧栏、窗口交接"]
    dispatch --> animation["animation · Genie、桌面切换"]
    dispatch --> ui["menubar / flyout / settings / launcher"]
    dispatch --> displays["runtime/displays · 主副屏与全屏状态"]
    displays --> dock
    ui --> config["config · 校验、事务与迁移"]
    dock --> windowing["windowing · Shell、预览和 Explorer"]
    stage --> windowing
    animation --> windowing
    dock --> rendering["rendering · 图像、材质、合成与捕获"]
    stage --> rendering
    ui --> rendering
    animation --> rendering
    rendering --> platform["platform · Win32、COM 与设备能力"]
    windowing --> platform
    services["tray / switcher / widgets / integrations"] -->|消息、结果、失效通知| hook
    services --> config
    services --> rendering
    config --> disk["用户数据与分区文件"]
```

图表示主要运行路径。真实静态引用还包含设置类型、绘制回调、兼容导出和测试。用 `python -B tools/stability/architecture.py --base local/general-baseline --ref HEAD` 核对两棵提交树。入口辅助函数按迁移后的区域归类，工具只分析 Rust 显式 `crate::` 和入口中的直接模块路径，不能据此断言整个类型图无环。

### 进程与线程

- `main.rs` 只建立模块和进入 `runtime::run`。诊断、GPU 采集子进程和手工恢复先分流。常规实例须先获得 `MacDock.Singleton`，包括前所有者异常退出后的放弃状态。此前存在驱动退出挂起记录，保留完成清理、释放互斥体后直接结束进程的兼容路径。
- `runtime::App` 只在 UI 线程访问。`push(Ev)` 放入当前线程的队列，不会自动唤醒其他线程。工作线程向拥有窗口的线程投递消息，窗口过程把消息翻译为事件。处理批次前交换缓冲区并释放借用，重入产生的事件留在下一批。阻塞时区别正常消息、退出与错误。模态菜单收到退出时归还原退出码。
- 主屏 Dock 持有运行配置。副屏是视图与局部覆盖，不能各自覆盖整份配置。拓扑变化经去抖后核对显示器，撤销失效的预览锚点、AppBar 和拖放注册。常驻、自动隐藏、全屏与桌面层级由各自状态机处理。渲染器只接受绘制任务。
- `stage` 持有分组、停放记录、预览和已交付的卡片几何。`animation` 持有本轮动作、快照和反向播放状态。主机窗口句柄可能被系统复用，异步操作应携带 PID 或请求序号。焦点归最新请求，完成清理不能把旧窗口重新抢到前台。
- 切换器、预览和桌面组件有自己的线程与窗口。钩子回调只做轻量判定和投递。避免在持有 `Mutex`、`RefCell` 借用或映射像素期间调用可能进入消息循环的接口。COM 初始化与释放必须在同一线程，对嵌套初始化也要配对。

### 数据和故障恢复

| 资源 | 写入或所有权 | 失败路径 |
|---|---|---|
| 配置、显示器覆盖、启动器资料 | 通过 `config` 的路径专用接口和写入锁读取最新状态 | 校验失败保留原件。最近使用历史不额外生成明文备份 |
| 任务清单、便签 | 组件与编辑器持有本次编辑，配置层提供持久化 | 写回核对编辑依据，输入合成期间保留文本。外部非协作进程仍可能抢写 |
| 临时图像、窗口快照 | `rendering::gfx` 管理编码和内存。`animation::genie` 管理快照发布、取消与淘汰 | 同目录临时文件成功完成后才替换，旧图不能被失败写入截断 |
| 任务栏和动画开关 | `windowing::taskbar` 保存恢复依据，`animation::genie::system` 记录本进程对动画的临时修改 | 未获得依据时不得替用户开启设置。`--restore` 属于显式恢复路径 |
| 图层与帧池 | `rendering` 持有设备、映射和提交，业务区域持有可见性与逻辑内容 | 成功提交后才更新交互依据。设备失效先释放帧引用，再重建或使用现有回退 |
| 更新信任链 | `update.rs` 与 `update/` 脚本，发布侧遵守 [签名要求](code-signing.md) | 不允许以跳过验证代替恢复。签名和真实发布另行验收 |

### 改动从哪里开始

先在 [模块地图](module-map.md) 确认唯一所有者，再按 [并行开发约定](parallel-development.md) 确认跨区契约，最后执行 [回归指南](testing.md)。通用接口仅限稳定的数据结构和系统能力。新功能直接在所属目录注册子模块，不必为内部帧逻辑增加全局事件。
