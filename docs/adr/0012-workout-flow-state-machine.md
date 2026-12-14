---
status: accepted
date: 2026-12-10
---

# V1 训练流状态机与阶段契约（raiden-flow）

单动作跟练的阶段推进原本长在 `raiden-app::workout` 里，和 Bevy 资源、界面路由、系统时间混在同一个结构体中。V1 要在此之上叠加多动作训练日、无识别伴练和历史回顾，阶段规则如果再和渲染耦合，任何一次界面改动都可能悄悄改变「何时算一组、何时写盘、何时进总结」。

本 ADR 把这条规则线抽成纯 crate **`raiden-flow`**：输入是**事件 + 事件时间戳**，输出是阶段、计数、倒计时、待写记录与提示事件。它不依赖 Bevy、文件系统、音频或系统时钟；`raiden-app` 只负责把分析器/按键/帧时间喂进去，并按阶段渲染。

```text
PoseEngine ─► ExerciseAnalyzer ─► Rep / SetEnded(SetSummary)
按键 / 站位 / 帧时间 ─────────────────────────────┐
                                                  ▼
                                         raiden-flow::FlowMachine
                                                  │
        Stage / 计数 / 倒计时 / PendingRecord / FlowPrompt
                                                  ▼
                    raiden-app：屏幕路由、写盘、语音、渲染
```

## 模块边界

- `raiden-flow` 依赖 `raiden-domain`（`RestTimer` 与 60–90 秒钳制）、`raiden-exercise`（`SetSummary`、`SetEndReason`）和 `raiden-history`（`TrainingRecord`、`Feel`、`RecordMode`）。三者都是纯逻辑 crate。
- 输入统一为 `handle(at: Duration, event: FlowEvent)`。`at` 来自采集帧或 Bevy 帧时间，只用于计算「暂停了多久」；机器不调用 `Instant::now` / `SystemTime::now`。
- 计数判定仍然完全在分析器里（ADR-0006）；状态机只消费 `RepCompleted` 与 `SetFinished(SetSummary)`，不重新判断 rep。
- 休息倒计时复用 `raiden_domain::RestTimer`（ADR-0007），不复制计时规则。
- `raiden-app::WorkoutState` 保留 Bevy 资源、分析器实例、实时轻提示仲裁与写盘调用；它不再持有阶段规则或组列表。

## 事件表

所有事件都带时间戳（`handle` 的 `at` 参数）。不属于当前阶段的事件被忽略，界面可以无脑转发所有按钮。

| 事件 | 含义 | 生效阶段 |
| --- | --- | --- |
| `DemonstrationFinished` / `DemonstrationSkipped` | 开场示范播完 / 被跳过 | Demonstration |
| `ReviewDemonstration` | 「重新观看开场示范」 | StationCheck |
| `StationLocked` | 站位解锁，开始倒数或直接开练 | StationCheck |
| `StationLost` | 倒计时期间离开参考框 | Countdown（取消倒数） |
| `CountdownTick(dt)` | 自动倒数推进 | Countdown |
| `CountdownCancelled` | `Space` / 出框取消倒数 | Countdown |
| `RepCompleted` | 一次有效次数 | Training |
| `SetFinished(SetSummary)` | 达标或手动结束本组；`summary.reason` 区分 auto/manual | Training |
| `RestTick(dt)` | 组间休息推进 | Rest |
| `RestExtended` | 「+15 秒」，可叠加 | Rest |
| `RestSkipped` | 「提前开始下一组」 | Rest |
| `Pause` / `Resume` | 暂停 / 恢复 | Countdown、Training、Rest |
| `EndSession` | `Esc` / 结束训练 | 所有非终态 |
| `RedoSet` | 暂停浮层「重做本组」 | Training |
| `FeelSelected(Feel)` | 总结页一键体感 | AwaitingSave、Summary |
| `NoteEdited(String)` | 总结页可选备注（空白即清空） | AwaitingSave、Summary |
| `RecordSaved` / `RecordSaveFailed` | 调用方回填写盘结果 | AwaitingSave |

> 说明：`SetSummary` 随 `SetFinished` 一起进入状态机，是为了让「待保存记录」由状态机独占，而不是在 app 里再维护一份组列表。达标/手动由 `SetSummary::reason` 表达。

## 阶段与转换

```text
Demonstration ──► StationCheck ──► Countdown ──► Training ──► Rest ─┐
                       │               │            │              │
                       │               │            └──► AwaitingSave ├─► Summary
                       │               └──► StationCheck             │   (≥ 1 组)
                       └─────────────────────────────────────────────┴─► Ended
                                                                        (0 组)
```

| 当前阶段 | 事件 | 下一步 | 附带输出 |
| --- | --- | --- | --- |
| Demonstration | 示范结束/跳过 | StationCheck | 示范结束提示 |
| StationCheck | `StationLocked`，`countdown = 0` | Training | 开始第 N 组 |
| StationCheck | `StationLocked`，`countdown > 0` | Countdown | 倒数开始 |
| Countdown | `CountdownTick` 归零 | Training | 开始第 N 组 |
| Countdown | 取消 / 失框 | StationCheck | 倒数取消 |
| Training | `RepCompleted` | Training | 报数事件（第 3/5/8 次由语音层决定） |
| Training | `SetFinished`，组数 < 目标 | Rest | 本组总结 + 休息开始 |
| Training | `SetFinished`，组数 = 目标 | AwaitingSave | 待写记录 |
| Training | `RedoSet` | StationCheck | 本组作废，组号不变 |
| Rest | 倒计时归零 / `RestSkipped` | StationCheck | 休息结束 |
| Rest | `RestExtended` | Rest | 剩余秒数（可叠加 15 秒） |
| Rest | `RestTick` 跨过 10 / 5 秒 | Rest | 一次轻量语音提醒 |
| 任意非终态 | `EndSession`，已完成 ≥ 1 组 | AwaitingSave | 待写记录 |
| 任意非终态 | `EndSession`，0 组 | Ended | 不写记录，回首页 |
| AwaitingSave | `RecordSaved` | Summary | 保存成功 |
| AwaitingSave | `RecordSaveFailed` | Summary | 保存失败（页面明确显示） |
| Summary | `FeelSelected` / `NoteEdited` | Summary | 应用编辑到刚写入的记录 |

终态只有 `Summary` 与 `Ended`。`AwaitingSave` 不是页面：写盘在同一帧完成，用户停留在跟练/休息界面上，写完才路由到总结页。

### 组号与倒计时语义

- `current_set()`：跟练/站位/倒数期间是「已完成组数 + 1」并钳到总组数；休息、待保存、总结期间是「刚完成的组号」。
- 休息倒计时使用 `RestTimer`：60 秒默认、构造时钳到 60–90、超时钳到 0、`+15` 秒叠加、暂停不走表。
- 自动倒数（#21 的 3 秒语音+视觉倒数）建模为 `Countdown` 阶段。#26 起默认配置为 `with_auto_countdown()`（3 秒），站位解锁后进入倒数；手动模式仍用 `countdown = 0`，解锁后直接开练。
- `mode: demo_only` 是 #30 的入口：`FlowConfig::demo_only()` 改变写入记录的 `mode`，并跳过站位自检/倒数、用 `ManualRepCompleted` / `ManualSetFinished` 手动计数；record 转成零评估指标。完整降级语义见 ADR-0015。

## 暂停语义

暂停的入口仍是 `interrupt_training`（按钮、`Space` 共用）。状态机收到 `Pause` 后：

1. 冻结计次：`RepCompleted`、`SetFinished` 被忽略；
2. 冻结倒计时：`RestTick`、`CountdownTick` 不改变剩余时间；
3. 输出 `Paused`，app 立即 `CueArbiter::stop` 并销毁音频实体。

恢复时状态机只恢复阶段与倒计时，**不补算**暂停期间的时间或动作：

- app 调用 `ExerciseAnalyzer::interrupt()`，丢弃未完成的半程、清空站立基线；
- 暂停期间的时间戳不会进入 `RestTimer`；
- 已完成的有效次数保留；`FlowPrompt::Resumed { paused_for }` 只用于日志观测。

## 重做本组

`RedoSet` 仅在 Training 生效（含暂停中）：

- 当前组未完成的计数清零；
- 回到 `StationCheck`，组号不变（仍是同一组）；
- 不产生任何组总结，已完成的其他组保留；
- 输出 `SetDiscarded { set }`，app 丢弃分析器实例，下次进入跟练重新建组。

休息页与已完成的组不能重做，避免出现「记录里有第 1 组、却在重做第 1 组」的矛盾状态。

## 保存先于总结

交付顺序是**先写盘、再进总结**：

1. 最后一组达标/手动结束，或用户在有 ≥ 1 组时 `EndSession`，状态机进入 `AwaitingSave`；
2. 状态机暴露 `PendingRecord { exercise_id, mode, total_sets, sets }`；
3. app 用 `next_session_group()` 与本地 Unix 时间戳把 `PendingRecord` 转成 `TrainingRecord`，写入 `history.json`；
4. app 用 `RecordSaved` 或 `RecordSaveFailed` 回填，状态机才进入 `Summary`，`save_status()` 为 `Saved` / `Failed`。

`session_group`、`started_at`、`finished_at` 只能由 app 生成：状态机不读系统时钟，时间戳作为纯数据从外部注入。多动作训练日（#45）会在训练日开始取一次 `session_group` 并复用。

### 保存失败语义（owner 决策）

写入失败时**不把用户卡在训练页**：仍进入总结页，`SaveStatus::Failed`，页面显示与既有文案一致的「本次记录未能写入磁盘，仅当前运行可见」，体感/备注仍可编辑（只在本次运行可见）。0 组退出依旧不产生记录、不写盘、直接回首页。

这样「已保存」只可能来自真实成功的写盘；失败不会被静默成「已保存」，也不会让用户丢失本次训练回顾。

## 体感与备注

总结页的一次点击体感与可选备注通过 `FeelSelected` / `NoteEdited` 回到状态机；状态机保存 `feel` / `note` 并输出 `SummaryEdited`。app 把值应用到自己刚写入的那条 `TrainingRecord`（`session_group`、动作、结束时间均不变），用 `raiden-history::TrainingHistory::replace` 原地替换后整份原子写盘，因此重启后仍在。

- 备注首尾空白被裁剪；全空白等价于清空。
- 编辑不会新增记录，也不会改变 `session_group`。
- 记录写入失败时，编辑仍更新内存中的记录，页面继续显示失败状态。

## 提示/语音输出

`handle` 返回 `Vec<FlowPrompt>`，覆盖：示范结束、倒数开始/取消、开始第 N 组、第 N 次报数、本组结束、休息开始/延长/跳过/剩 10 秒/剩 5 秒/结束、暂停/恢复、重做本组、待写记录、保存成功/失败、体感备注变更、0 组退出。

本期 app 只把这些事件映射为既有日志与屏幕状态，不新增播报；后续语音 issue 可以直接消费同一事件流，不需要再改阶段规则。

## 测试

`crates/raiden-flow/tests/flow.rs` 只断言外部可观察行为，全部无窗口、无设备：

- 正常三组推进：两次休息、休息倒计时与 10/5 秒提醒、最后一次进入保存门；
- 暂停/恢复：计次、组结束、休息与倒数全部冻结；恢复只报告暂停时长；
- 提前结组：手动结束仍计入组数并进入休息；
- 重做本组：半组计数清零、回到站位、组号不变；已有组保留；
- 0 组退出：`Ended`、无待写记录、无保存请求；
- ≥ 1 组进总结：先 `AwaitingSave`，`RecordSaved` 后才 `Summary`；
- 保存失败：仍进入 `Summary`，状态为 `Failed`，待写记录仍可用于本次运行；
- 体感/备注：事件更新状态机，转换出的记录保持 `session_group`；`raiden-app` 用临时目录验证写盘→重启往返；
- 自动倒数：推进、暂停、取消、失框取消；
- `demo_only`：只改记录模式，评估指标为零；
- 确定性：同一事件序列重复运行，阶段、计数、保存状态、记录与提示序列完全一致。

`raiden-app` 既有集成测试 `session_timing`、`squat_benchmarks` 不改断言，接线后继续通过。

## V1 #26 自动倒数接线

- `FlowConfig::with_auto_countdown()` 固定 3 秒；`WorkoutState::begin_quick_start_with(quick_start, auto_countdown)` 从本地训练设置读取开关。关闭时 `countdown = 0`，`StationLocked` 直接进入 `Training`，站位页保留可点击的「开始跟练」。
- `Countdown` 阶段的页面仍是**站位自检页**：预览、人形参考框、4 秒站位引导和出框检测都还在同一块画面上。`drive_flow_screen` 把 `StationCheck | Countdown` 都映射到 `Screen::StationCheck`；倒数归零进入 `Training` 后才切到跟练页。
- `CountdownTick` 的 delta 来自采集帧时间戳；`CountdownStarted { seconds }` 与逐秒的 `CountdownSecond { remaining_seconds }` 是纯提示事件，站位页把它们交给语音仲裁（`StationGuidance`），画面显示同一秒数。
- 取消有两条入口，最终都发 `CountdownCancelled` / `StationLost`：`Space` 或「取消倒数」按钮，和倒数期间任一必需关键点离开画面/摄像头不可用。取消后回到 `StationCheck`、清空剩余倒数，并且 `PoseRuntime::reset_station()` 丢弃已累计的 1.5 秒，下一次必须是新的连续 1.5 秒。
- 取消的语音走 `CueArbiter::stop(Skipped)`；`pending_voice` 清空，被取消的数字不会补播。
- 设置读取只做行为：`AppSession::auto_countdown()` 来自 `session.json` 的 `training.auto_countdown`，`AppSession::camera_mirror()` 来自 `camera.mirror`。设置中心 UI 属 #34。

## V1 #27 远距 HUD、3D 节奏伴练小窗与性能守卫

`raiden-flow` 的事件语义与阈值在本票没有任何改动；跟练页只新增两类渲染侧内容（大字 HUD 与小窗），以及一个只读的 `WorkoutState::session_serial` 作为渲染侧会话标识。

### 远距 HUD

- 跟练页改为「读数优先」布局：`有效次数 / 目标` 用 72 px 数字、组数 `已完成 X / Y 组` 用 24 px、组进度条 14 px、单条实时轻提示横幅 30 px、状态行 26 px。调试 FPS / 延迟行默认 `display: none`，仅当 `camera.show_debug_metrics` 为真时显示。
- 所有大字数值来自新增的纯模型 `crate::hud::WorkoutHud`（reps、target、组号、已完成组数、两个进度比例与文案），屏幕只负责把它画出来。`hud` 的单测直接喂 `WorkoutState`，断言大字与 flow 状态一致，不测像素。
- 72 px 是刻意上限：debug 构建的文本管线在 ~80 px 以上会明显掉帧，进而误触发下面的性能守卫；远距可读性由 2–3 米手动验收与 25% 缩放对照截图记录。
- 实时轻提示仍是同一条 `raiden-cue` 输出：同屏 ≤1 条、每周期 ≤1 条、冷却 ≥5 秒，本票只放大字号与横幅高度。

### 3D 节奏伴练小窗

- 默认值来自 `session.json` 的 `training.companion_window`（默认 `true`）。运行期开关是 `CompanionRuntime::toggle()`，只影响本次会话；持久化默认值仍归设置中心（#34）。
- 时间轴来自动作元数据：`ExerciseSpec::tempo_seconds`（深蹲与箭步蹲 4 秒、推举 / 弯举 / 侧平举 3 秒）决定一次完整循环的秒数，`TempoClock` 只累加 Bevy `Time` 的帧间隔，不读系统时钟，也不参与计次判定。同一 `AvatarRig` 曲线按该循环驱动小窗角色，因此小窗与开场示范共用一套骨架契约。
- 渲染用一个额外的 `Camera3d` + viewport：每帧从 UI 卡片的 `ComputedNode` / `UiGlobalTransform` 读取物理矩形，填入 `Camera::viewport`，相机 `order = 1`。`Camera2d` 被标记为 `IsDefaultUiCamera`，否则 Bevy 会把「最高 order 的相机」当成默认 UI 目标，把整页 UI 画进小窗。
- 小窗是独立场景（自己的 `WorldAssetRoot` / 灯光 / 地面），不复用示范页实体；示范页与小窗互斥于不同屏幕，骨架与角色回退规则完全复用 `raiden-avatar` 校验与内置占位角色。
- 暂停、非跟练阶段或关闭状态时 `camera.is_active = false`，3D 不参与渲染；关闭小窗不影响 `Space`/`Esc`、计次、休息、总结或写盘。

### 性能守卫与降级

- `PerformanceGuard` 是纯结构：输入注入的帧时间、渲染 FPS 与推理 FPS（`None` 表示姿态管线未在分析，不能当作 0 FPS）。连续 3 秒渲染 < 30 FPS **或**推理 < 15 FPS 时触发一次。
- 每次训练会话有 3 秒启动宽限：首帧会编译 3D 管线、加载角色场景，这是瞬时抖动而非持续低帧；宽限结束后才累计。宽限同样在手动重新打开小窗后重新计时。
- 触发后只关闭一次：`triggered` 锁存，同一会话内不会二次自动关闭；小窗不会自动重开；一次性提示文案只出现一次（手动重开后也不重复）。手动关闭永远不显示性能提示。
- 守卫只隐藏渲染、不碰 flow；`CompanionRuntime` 用 `WorkoutState::session_serial` 区分「新会话」与「同会话下一组」，因此第 1 组被降级后，第 2 组进入跟练页仍保持关闭与已提示状态。
- 渲染 / 推理低于下限只是关闭小窗，计数、组后总结、休息与训练记录 **不降级**；这是本票唯一的用户可见性能策略。

### 测试

无窗口、无设备：连续 3 秒低渲染 / 低推理触发、恢复窗口重置、未知推理不按 0 计、一次性提示、恢复后不自动重开、手动关闭不提示、默认值来自配置、新一组保持守卫状态、新会话重置、关闭小窗后三组 flow 与记录不变；HUD 模型跟 flow 走；文案措辞测试。`cargo test` 同时覆盖既有 flow / 历史 / 存储回归。GUI 只做 15 秒短冒烟（基准视频回放、无真实摄像头），截图见 `docs/validation/v1-27/`。

## V1 #45 训练日串联与动作间休息

多动作训练日没有把阶段规则写进 app，而是在 `raiden-flow` 里新增 `DayFlow` 包住
每个动作自己的 `FlowMachine`：

- `Stage` 新增 `InterExerciseRest`（动作间休息页），其余阶段语义不变；单动作日
  完全不经过该阶段。
- 事件仍复用既有 `FlowEvent`：`RestTick / RestExtended / RestSkipped` 在休息页
  同时驱动组间与动作间倒计时，`EndSession` 在训练日里表示「结束整个训练日」，
  新增 `SkipExercise` 表示「跳过当前动作」。`FlowEvent::SkipExercise` 在单个
  `FlowMachine` 上是无操作。
- 每个动作到达保存门时，`DayFlow` 暴露该动作的 `PendingRecord`；调用方写盘并回
  `RecordSaved` / `RecordSaveFailed` 后，机器才进入动作间休息或训练日总结。
- 动作间休息结束进入下一动作的 `Demonstration`；自动跳过示范策略按动作各生效一次，
  「完整重看」不会被再次跳过。
- 训练日总结（`Stage::Summary`）只在至少完成过一组时出现；整日 0 组仍走
  `Stage::Ended` 直接回首页，不写记录。乱序事件（例如演示阶段收到 `RestTick`、
  总结页收到 `SkipExercise`）被忽略而不是推进阶段。

## Consequences

- `raiden-app` 不再持有阶段规则；屏幕路由由 `Stage` 映射，写盘由 `AwaitingSave` 驱动，`Space`/`Esc` 仍走唯一入口 `interrupt_training`。
- 阶段推进、暂停、重做、保存顺序都可以用一条事件序列回归；新增动作只接分析器，不复制训练流。
- 自动倒数在 #26 接线为默认 3 秒；手动开始只是把配置切回 `countdown = 0`，阶段规则没有分叉。
- 保存失败从「静默」变成「明确可见」，这是本期有意收紧的唯一用户可见行为。
- 多动作训练日的动作间 90 秒过渡与跳过动作已由 #45 接线（见上节）；无识别伴练与摄像头降级已在 ADR-0015 / #30 接线。
