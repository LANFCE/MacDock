# 配置与迁移

遵循[仓库开发约定](../../AGENTS.md)。本区包括[配置入口](../config.rs)及其私有子模块。设置页负责采集操作，各功能模块负责把选项应用到窗口、热键和动画。

## 入口与所有权

- `Config` 保存运行中的选项、默认值和每个编辑副本上一次成功保存的快照。不可变扩展数据可以共享。每个副本独立判断哪些字段改过。
- [codec.rs](codec.rs) 处理 JSON 编解码、兼容别名、统一外观预设及一次性迁移。它可使用上层配置类型与常量、语言表、应用记录判定和轮盘偏好解析接口。保持转换无磁盘副作用。
- [storage.rs](storage.rs) 只依赖标准库和已有的 `serde_json`，负责路径、严格读取、进程内互斥、文件锁、备份和同目录原子替换。校验或替换失败时交由调用方处理。
- [tests.rs](tests.rs) 覆盖默认值、历史格式、交错保存和恢复。测试程序通过专用临时目录访问磁盘。

## 变更与风险

1. 新增或改名字段时，先列出设置界面、运行时消费者和旧配置的行为，再同步默认值、读写、迁移及回归。区分 `clean_visuals` 有意清理的历史键与仍在使用的选项。跨区改动先提交兼容读取，再接入写入方。
2. 运行时的独立读取者共用 `snapshot` 的恢复策略。诊断通过 `read_disk` 检查主文件。损坏时只读备份，保留原件。主文件缺失沿用首次启动行为。
3. 在 `transaction` 锁内以最新文件合并变更。闭包只做数据处理，避免递归保存、弹窗或消息循环。组合选项需保持一致，也要保留其他窗口修改过的独立子字段。
4. 组件布局由组件模块通过 `update_key` 写入。主配置保存保留布局原值。不能无损表达的布局应拒绝覆盖。台前调度保护模式需同步已保存的字段基线，防止用户恢复实时预览后重启又被切回。
5. 独立的 `display-profiles.json` 通过 `read_display_profiles` 严格读取，使用 `update_display_profiles` 持锁更新。Dock 负责显示器标识及字段合并。保持该文件的备份和文件锁与 `config.json` 分离，路径构造保留在存储模块。

## 验证

从仓库根目录运行以下命令。后三个写盘测试分别在独立进程中执行。

```powershell
cargo check --locked --all-targets
cargo test --locked -- config:: widget_cfg::
cargo test --locked config_recovery_and_interleaved_saves -- --ignored --test-threads=1
cargo test --locked dock_edge_disk_cycle -- --ignored --test-threads=1
cargo test --locked settings_disk_matrix -- --ignored --test-threads=1
```

涉及保护标志时运行 `cargo test --locked interrupted_first_frame_is_detected_once`。涉及副本开销时运行 `cargo test --locked config_clones_share_widget_payload_but_not_save_state -- --nocapture`，比较相同数量副本和卡片的文本缓冲区数。进程内存和 CPU 需另行实测。
