---
status: accepted
date: 2026-12-11
---

# 摄像头降级与无识别伴练（demo_only）语义

#30 补齐沉浸式训练的硬件兜底：没有摄像头、拒绝授权或运行中断连时，训练不能把用户挡在门外，也不能偷偷记下没有发生过的姿态评估。本 ADR 固定降级入口、`demo_only` 记录语义和它与历史趋势的边界。

## 摄像头故障契约

- 故障仍由 `raiden-pose::camera::CameraError` 分类，`CameraSource` 故障注入（`fault:no-camera`、`fault:permission-denied`、`fault:disconnected` 等）与真实设备走同一条错误路径。UI 不读取设备 API，只渲染 `CameraState::Failed(error)`。
- 三类必须覆盖的故障：
  - `NoCamera`：未检测到摄像头；
  - `PermissionDenied`：Windows 隐私开关或应用权限拒绝；
  - `Disconnected`：已经出过画面后 USB / 驱动断开。
- 用户可见内容由 `raiden-app::demo_only` 统一生成：故障标题（`fault_title`）+ 可操作指引（`fault_guidance`）。指引固定包含 Windows「设置 → 隐私和安全性 → 摄像头」路径、开启「摄像头访问」与「让桌面应用访问你的摄像头」，并明确「3D 开场示范与语音教练始终可用」。
- 站位页与跟练页都提供「重试摄像头」和「切换到无识别伴练」；重试只重启采集/推理线程，不清空 `WorkoutState`，因此已完成组数保留。任何摄像头错误都不得 panic 或结束应用。
- 语音不可用或模型不可用不属于摄像头降级；它们沿用既有 fallback，不影响本 ADR。

## 无识别伴练模式

- 入口有三处：首页「无识别伴练（不启用姿态评估）」、站位/跟练页的「切换到无识别伴练」、以及演示/自动跳过后的手动继续。入口通过 `WorkoutLaunch::request_demo_only` 或 `FlowEvent::SwitchToDemoOnly` 进入同一个 `RecordMode::DemoOnly` 流程。
- `raiden-flow` 负责模式语义：
  - `FlowConfig::demo_only()` 从演示结束直接进入 `Training`，跳过站位自检和 3 秒倒数；
  - `FlowEvent::ManualRepCompleted` 增加「完成次数」，`FlowEvent::ManualSetFinished` 生成零指标的 `SetSummary` 并照常进入休息或保存门；
  - `FlowEvent::SwitchToDemoOnly` 可在演示、站位、倒数、跟练、休息中触发；已完成组、当前组的手动计数和暂停状态保留；`AwaitingSave` / `Summary` / `Ended` 之后不再切换；
  - 休息结束或提前开始时，`demo_only` 直接进入下一组手动计数，不回到站位自检；
  - `demo_only` 下分析器永不创建，`RepCompleted` / `SetFinished(assessed summary)` 被忽略，避免评估指标混入。
- 跟练页显示「未启用姿态评估 · 无识别伴练模式」，主读数改为「完成次数 / 目标次数」，提供「完成一次」与「完成本组（Enter）」；`Space` 仍是全局暂停/继续，`Esc` 仍是结束训练。休息页、总结页与开场示范都带同一模式标识。
- 3D 节奏伴练小窗沿用 #27 的 `ExerciseSpec::tempo_seconds`。新增可选「节拍提示音」：默认关闭，用户在本组内开启；纯 `BeatClock` 每完成一个建议周期发一拍，Bevy 层合成一段短 PCM 点击声。全局静音同时关闭点击声；节拍只影响听感，不参与计数。

## 记录与统计口径

- 只有完成 ≥ 1 组才进入保存门；0 组退出仍写空、回首页。完成组数包含手动结束的组，`reps` 是该组的完成次数。
- 记录 `mode = demo_only`；`TrainingRecord::from_summaries` 对每个 set 写 `values = [0.0; 3]`、`average_phase_seconds = [0.0; 2]`，因此磁盘与导出都不会伪造姿态指标。体感、备注、组数、完成次数、本地时间与时长照常保存。
- 统计沿用 #23/#33 已定口径，不新增第二套规则：
  - `TrainingHistory::summary` 的会话数、完成组数、完成次数包含 `demo_only`；训练时长由每条记录的时间戳计算，同样包含；
  - `TrainingHistory::exercise_trend`、`HistorySummary::averages/trends` 只取同一动作最近 30 条 `assessed` 记录，`demo_only` 永不进入；
  - `history_view::summarize` 的「有效次数」只统计 `assessed`，`demo_only` 的完成次数不冒充有效次数；
  - 历史卡片、下钻、CSV/JSON 导出继续以「无识别伴练」标注并留空姿态指标。
- 计划完成判定（#45）把 `demo_only` 的完成组数视作真实组数，因此计划日不会因为没摄像头永远卡住；它只是不产生动作质量趋势。

## 与既有 ADR 的关系

- 扩展 ADR-0012 的阶段事件表：新增 `ManualRepCompleted`、`ManualSetFinished`、`SwitchToDemoOnly` 与 `DemoOnlyEnabled`；`demo_only` 从「仅记录模式」升级为完整可用的流程分支。
- 不改 ADR-0005 的站位阈值、ADR-0006 的分析器判定、ADR-0007 的语音全序、ADR-0008/#23 的趋势窗口，也不改 `raiden-pose` 推理实现。
- ADR-0014 的动作详情、历史与导出口径保持不变；`demo_only` 的展示与排除在该 ADR 中已定义。

## 测试

无窗口、无设备：

- `raiden-pose`：`FaultyCameraSource` 注入无设备、拒权、断连，错误分类与中文原因稳定；
- `raiden-app::demo_only`：三种故障的标题、Windows 隐私路径、3D/语音可用说明与重试/切换文案；措辞测试禁止「标准 / 错误 / 不达标 / 诊断 / 治疗 / 处方 / 打分」；
- `raiden-flow`：`demo_only` 直接从演示进入计数、0 组不写、手动组写入零指标、站立页切换、断连中切换保留已完成组并让后续组按 `demo_only` 记录；
- `raiden-app::workout`：`WorkoutLaunch` 模式携带、0 组不产生记录、≥1 组写 `demo_only`、中途切换保留组数；
- `raiden-app::history`：`demo_only` 写盘→重启往返、指标为空、会话数计数而趋势会话为 0；
- `raiden-app::beat`：节拍时钟按周期发拍、跨帧补齐、新组重置、开关默认关闭、录制桩断言、合成 WAV 头有效；
- 既有 `raiden-history` / `history_view` / `history_export` 的 demo-only 排除测试继续作为口径回归。

GUI 冒烟只用 `RAIDEN_CAMERA_SOURCE=fault:no-camera`，不占用真实摄像头；无窗口 `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings` 与两轮 CI 必须为绿。
