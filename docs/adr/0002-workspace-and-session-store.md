---
status: accepted
date: 2026-12-06
---

# Cargo workspace 分层与版本化 SessionStore

为 MVP-1 及后续 3D 示范、语音、姿态管线建立可扩展边界，仓库采用三个 crate 的 Cargo workspace：

- **`raiden-domain`**：纯领域规则，包括安全门禁状态机、`Exercise`、目标次数与组间休息的范围钳制。不依赖 Bevy、渲染、文件系统或存储格式。
- **`raiden-store`**：版本化本地 JSON 持久化。`SessionStore` 通过构造参数接收文件路径，UI 不感知路径；测试用临时目录重建 store 模拟关闭重启。
- **`raiden-app`**：唯一的 Bevy/窗口/渲染层，负责中文字体回退、屏幕状态与点击事件，将领域与存储组合起来。

`session.json` 的 schema 当前为 `version: 1`，显式保存 `safety_acknowledged` 与 `preferences`。写入使用同目录临时文件后原子改名；读取遇到缺失、损坏、非 UTF-8、未知版本或越界字段时回退默认值，不崩溃。越界值在加载时钳制到 8–12 次、60–90 秒。

## Consequences

- 后续 `CameraSource`、`PoseEstimator`、`SquatAnalyzer`、`LiveCueArbitrator`、`VoiceCoach`、`AvatarLoader` 应继续以 Trait 或独立 crate 收口在硬件/OS 边界，核心状态机只消费结构化输入。
- 只有 `raiden-app` 依赖 Bevy；`cargo test` 无需打开窗口即可验证安全门禁、范围钳制与重启持久化。
- 按钮文本使用 `Pickable::IGNORE`，点击落在文字上时会穿透到按钮本体；交互由按钮实体上的 `PointerClick` 观察者处理，不依赖文本子节点。
- 本期不实现任何网络客户端、遥测、云同步或远端资源加载，断网运行与联网运行完全等价。
- 训练参数写入为同步小文件操作（< 1 KB）；后续本地训练记录增长或引入更多 I/O 时，再迁移到工作线程/异步写入。
