---
status: accepted
date: 2026-12-07
---

# MVP-6 实时轻提示仲裁、急停控制与三组组间休息闭环

MVP-6 要在单组计数与组后总结之上，把跟练串成完整的三组训练：跟练中同屏最多一条**实时轻提示**并与语音同步；任意时刻都能暂停或结束；每组结束后自动进入组间休息，并在休息页展示上一组的三项总结、支持「+15 秒」与「提前开始下一组」。

和 MVP-4 / MVP-5 一样，最容易被“看起来能跑”掩盖的部分是时间与边界。因此本期把三块决策全部放进无 Bevy、无系统时钟的纯逻辑：

- `raiden-cue`：同屏单条、每周期 1 条、5 秒冷却、四类问题优先级、静音与显示显示状态。
- `raiden-domain::RestTimer`：60 秒默认值、60–90 秒钳制、+15 叠加、暂停不走表、提前结束。
- `raiden-app::WorkoutState`：只做事件排序、三组状态推进与界面快照，不重新判定。

## 模块边界

```text
CameraSource ─► PoseEngine ─► Pose + frame timestamp
                                   │
                                   ▼
                         raiden-squat::SquatAnalyzer
                                   │
                  Rep / Attempt / Paused / Resumed / SetEnded
                                   │
                                   ▼
                  raiden-cue::LiveCueArbitrator + CueDisplay
                       │ show / cooldown / drop
                       ▼
       raiden-app::WorkoutState ──► UI text
                       │ same event
                       ▼
       raiden-voice::CueArbiter<VoiceCoach> ──► neural / system TTS
```

- `raiden-cue` 只依赖 `std::time::Duration`，输入是 `CueObservation { timestamp, cycle, issues, cue_visible, muted }`，输出是 `Show / CoolingDown / Dropped / Idle`。没有系统时钟、随机数或渲染帧率。
- `raiden-app` 的 `WorkoutState::advance` 与 `observe_attempt` 是唯一把分析器事件映射成问题集合的地方；`LiveCueArbitrator` 不依赖 `raiden-squat`，所以仲裁矩阵可以用合成问题集合单独压测。
- 语音仍走 MVP-3 的 `CueArbiter` / `VoiceCoach`，没有第二条播报路径。显示与语音来自同一个 `CueDecision::Show`；静音时只丢掉 `PendingLiveCue`，界面提示照常显示。
- `RestTimer` 放在 `raiden-domain`：它和 8–12 次、60–90 秒配置同属产品规则，且不需要 `raiden-squat` 的几何类型。

## 实时问题的来源

| 问题 | 来源 | 触发时机 |
| --- | --- | --- |
| 全身失框 | 当前帧任一必需关键点（肩/髋/膝/踝）不可见 | 连续缺失满 **500 ms**；早于分析器 2 秒暂停，先提醒调整站位 |
| 下放过快 | `SquatEvent::Attempt` 的 `fast_descent` | 一个下蹲周期结束时（最低点已过） |
| 膝盖内扣 | `Attempt` 的 `knee_inward` | 同一周期结束时 |
| 深度不足 | `Attempt` 的 `depth_insufficient` | 同一周期结束时；未计入的浅蹲尝试也会发出 `Attempt` |

`SquatAnalyzer` 新增 `SquatEvent::Attempt(AttemptRecord)`：每个完成的下蹲周期（有效或浅蹲）都会发一次，携带 `counted / depth / fast_descent / knee_inward / depth_insufficient`。它不改变 `Rep` 与 `SetEnded` 的语义，只给实时提示提供“刚刚这一下发生了什么”。`Attempt` 总是排在对应的 `Rep` 之前。

## 仲裁矩阵

`LiveIssue::ALL` 的顺序就是唯一优先级来源：

```text
全身失框 > 下放过快 > 膝盖内扣 > 深度不足
```

每帧按以下顺序判断，命中即返回：

| 条件 | 结果 |
| --- | --- |
| 本帧没有问题 | `Idle`（不消耗任何状态） |
| 当前已有提示在显示 | `Dropped(CueVisible)` |
| 当前 `cycle` 已经触发过提示 | `Dropped(CycleAlreadyUsed)` |
| 距上一条提示 `< 5 秒` | `CoolingDown { remaining }` |
| 以上都不满足 | 选最高优先级问题，`Show { cue, speak }` |

- `cycle` 由调用方给出：分析器完成一个周期后使用 `AttemptRecord.index`；两次周期之间使用 `attempts + 1`。暂停/恢复或长丢帧恢复后 `cycle_offset` 递增，被丢弃的半程不会与下一条提示共享预算。
- 冷却边界是**开区间**：恰好 5.000 秒允许下一条，4.999 秒返回 `CoolingDown { remaining: 1 ms }`。
- 显示时长独立于冷却：默认显示 4 秒，显示中不替换、不叠加；冷却到 5 秒才允许下一条。`CueDisplay` 统一定义“当前是否可见”，避免 UI 自己维护第二套计时。
- **静音语义**：静音只抑制语音，不改变显示、周期预算或冷却计时。这样静音既不会“攒”出一串提示，解除静音也不会重播过期建议。对应测试覆盖了 `speak: false`、同一周期仍被拒绝、冷却仍按 5 秒计算。
- 时间戳倒退视为新的回放时间线，清空冷却与周期状态，避免负时长。

### 裁决矩阵测试

`crates/raiden-cue/tests/arbitration.rs` 用纯 `Duration` 驱动：

- 同帧 2–4 个问题、四类组合与全部两两组合；
- 60 帧连续有问题：只在第一帧产生 1 条提示，之后全部 `CueVisible`；
- 同一周期 60 秒后仍拒绝；不同周期 4.999 秒拒绝、5.000 秒允许；
- 静音显示、静音不攒提示、解除静音后到冷却点才重新播报；
- 2,000 帧高密度序列：不变量为“相邻 Show ≥ 5 秒、每个 cycle 最多 1 条、显示中不 Show、Show 的问题确实在本帧集合中”。

## 急停与暂停

`raiden-app::workout::interrupt_training(state, voice, commands, Interrupt::{Pause, End})` 是按钮和快捷键的唯一入口：

- 暂停按钮 / `Space` → `Interrupt::Pause`；再按一次恢复。
- 结束训练按钮 / `Esc` → `Interrupt::End`，停止后回到首页。
- `Pause`：置暂停态、暂停 `RestTimer`、清空当前轻提示与待播队列、立即 `CueArbiter::stop` 并销毁 Bevy 音频实体。
- 恢复时调用 `SquatAnalyzer::interrupt()`：丢弃未完成的半程、清空站立基线/平滑值，但保留已完成次数。下一帧从新的站姿重新建立基线，因此暂停期间的下蹲不会被补算成 rep，也不会把暂停时长算进下放/起身节奏。
- `End`：清空分析器、倒计时与提示，计次器不再接受任何帧；界面回到首页。三条急停路径（暂停按钮、Space、Esc）都经过同一个 `interrupt_training`，UI 只决定 `Interrupt` 的类型。

## 组间休息与三组闭环

`RestTimer`：

| 行为 | 规则 |
| --- | --- |
| 默认 | 60 秒 |
| 配置 | 构造时钳制到 60–90 秒 |
| 计时 | `tick(delta)`，delta 来自 Bevy 帧时间；到 0 后保持 0 并返回“刚结束”一次 |
| +15 秒 | 每次 `extend()` 累加 15 秒，可叠多次；暂停中也可累加 |
| 暂停 | `pause()` 后 `tick` 完全不改变 remaining |
| 提前开始 | `finish_early()` 立即置 0 |
| 0 秒边界 | 一次 tick 超过剩余时间时钳制到 0，不产生负数 |

`WorkoutState` 的三组状态机：

```text
Set 1 结束 ─► Rest(60–90s) ─► StationCheck ─► Set 2
Set 2 结束 ─► Rest(60–90s) ─► StationCheck ─► Set 3
Set 3 结束 ─► Complete（本轮不做历史/趋势结束页）
```

- 第 1、2 组结束（达到目标或手动「结束本组」）立即进入休息页；休息页展示刚结束这组的三项总结。
- 倒计时归零自动进入**下一组站位准备**（`Screen::StationCheck`）；「提前开始下一组」走同一条路径。
- 「+15 秒」只延长当前倒计时，不改变组数。
- 第 3 组结束直接进入跟练页的「3 组训练完成」面板；不额外休息，也不实现 MVP-7 的结束总结页与 30 条历史趋势。
- 休息页也支持暂停与结束；暂停时倒计时停走，恢复后从剩余秒数继续。

## 语音同步与延迟测量

- 显示和语音由同一个 `CueDecision::Show` 产生：`WorkoutState` 把同一份 `LiveCue.text` 放进 `PendingLiveCue`，UI 读 `LiveCue`，`forward_live_cue` 读同一事件并调用 `VoiceRuntime::submit_live_cue`。
- `submit_live_cue` 走现有 `CueArbiter`：正在播报时低优先级提示直接丢弃，不排队；更高优先级可抢占；静音直接丢弃。没有第二条播报路径。
- 延迟测量使用 `std::time::Instant`，**只用于观测**，不参与仲裁。检测点在 `LiveCueRuntime::observe` 产生 `PendingLiveCue` 时记录；播报开始点：
  - 神经网络语音：`WorkerEvent::Clip` 到达后 `spawn_clip` 创建 Bevy 音频实体，记录 `检测 → WAV 就绪`；音频实际开始最多再差一个渲染帧。
  - 系统语音：`VoiceCoach::speak` 同步开始，直接记录 `检测 → speak`。
- 日志格式：`实时提示端到端延迟：{issue} 检测到播报开始 {x} ms`；跟练页指标行也会显示最近一次延迟。
- 开发机实测（bundled VITS，debug）：`153.3 ms`（检测 → WAV 就绪），小于 500 ms；详见 `docs/validation/mvp-6/README.md`。

## V1 声音全序（#26）

V1 的语音不再只有跟练轻提示一种来源。站位引导、自动倒数、休息收尾提醒与里程碑报数都要经过同一个 `raiden_voice::CueArbiter`，所以优先级必须是**全序**，而不是“轻提示内部再排一次”。唯一来源是 `raiden_cue::SpeechPriority::ALL`：

```text
急停 / 失框 > 动作纠偏 > 站位引导 > 休息收尾提醒 > 报数 > 开场讲解
```

| 档位 | 典型来源 | 映射 |
| --- | --- | --- |
| `Emergency` | 急停、全身失框 | `LiveIssue::FullBodyLost` |
| `Correction` | 下放过快、膝盖内扣、深度不足 | 其余 `LiveIssue` |
| `StationGuidance` | 4 秒未入框引导、3 秒自动倒数 | `PendingVoice` / 站位页 |
| `RestReminder` | 休息剩 10 / 5 秒（#28 接线） | `FlowPrompt::RestTenSeconds` / `RestFiveSeconds` |
| `RepCount` | 第 3/5/8 次与最后两次报数（#28 接线） | `FlowPrompt::RepMilestone` |
| `Narration` | 开场示范讲解 | `DEMO_NARRATION` |

不变量（与 MVP-6 相同，只是比较范围扩到全部音源）：

- 同一时刻最多一句；正在播报时，同档或更低档的新内容直接丢弃。
- 严格更高档可抢占：先 `stop` 当前句，再开始新句；被抢占内容**丢弃、不补播**，后端也没有队列。
- 静音、急停、跳过仍走立即停止路径；解除静音不会回放旧句。

实现上 `raiden-voice` 不再自己定义优先级，而是 `pub use raiden_cue::SpeechPriority as CuePriority`，这样界面轻提示表与语音仲裁表不会各写一份。`raiden-cue` 的 `LiveIssue::ALL` 仍只负责**同帧多问题**选一条显示；全序负责**跨来源**的语音让路。

站位引导额外受时间约束：连续未入框满 **4 秒**才说一句，之后同一段未入框至少间隔 **20 秒**；一旦重新入框，4 秒计时清零。自动倒数使用同一档位，按 `准备，三 → 二 → 一` 逐秒提交，来不及播出的数字同样丢弃而不排队。

## 里程碑报数、休息收尾与下一组微调（#28）

### 里程碑报数

`raiden-flow` 在每次 `RepCompleted` 时仍发出逐次 `RepCounted`（HUD 需要），只有命中下列条件时才额外发出 `RepMilestone`：

```text
{3, 5, 8} ∪ {target - 1, target}
```

- 目标 10 次：第 3、5、8、9、10 次各一句；第 1、2、4、6、7 次完全安静。
- “最后两次”按**本组实际目标**倒推。目标 12 次即 11、12；目标 8 次时与固定档重合，只报一次。
- 报数文案为 `三次 / 五次 / 八次 / 九次 / 十次`（`rep_count_text`），统一走 `SpeechPriority::RepCount`。
- 被同周期纠偏、失框或站位引导抢占，或碰上静音/跳过/急停时，`CueArbiter` 直接丢弃；flow 与 app 都不保留重播队列，结束当前句后不会补播。`raiden-voice` 的仲裁测试覆盖“报数被抢占/被挡住后只播一句”。

### 休息收尾提醒

休息倒计时首次进入 `≤ 10` 与 `≤ 5` 秒时各发一次 `RestTenSeconds` / `RestFiveSeconds`，由 app 映射为 `SpeechPriority::RestReminder`，与全部音源共用同一个 `CueArbiter`（同刻最多一句）。

- 同一阈值只报一次：持续停在 10 秒或 5 秒不会重复。
- 暂停时 `RestTick` 不推进，因此不会产生提醒；恢复后从原剩余秒数继续，已报过的阈值不重复。
- “+15 秒”把剩余时间推过阈值时，重置该阈值；之后再次倒数到 10 / 5 秒属于新的倒计时穿越，可以再报一次。若一次 tick 同时跨过两个阈值，只报更紧急的 5 秒句，10 秒句标记已报、不在下一帧迟到补播。

### 下一组目标微调

休息页新增“下一组目标有效次数”步进器，`FlowEvent::NextTargetAdjusted` 只改 `FlowMachine` 内的下一组目标：

- 必须处于休息阶段；app 先按动作安全范围（深蹲 8–12）钳制，flow 再以 1–99 兜底。
- 下一组的 `TrainingStarted`、HUD 与分析器都使用新目标；该覆盖只作用于即将开始的一组，这一组结束后恢复配置的目标，已完成组的 `SetSummary.target_reps` 原样保留。
- 不写 `AppSession`、不写 `session.json`，因此重启后默认训练参数不变；会话结束/重置后微调自然消失。若用户想连续几组都用新目标，需要在每个休息页各自再调一次。

## 验收与默认值来源

| 项 | 值 | 依据 |
| --- | ---: | --- |
| 同屏提示数 | 1 | issue #11 明确要求 |
| 每周期提示数 | 1 | issue #11 明确要求 |
| 冷却 | 5.0 s | issue #11「相邻提示冷却间隔 ≥ 5 秒」 |
| 显示时长 | 4.0 s | 短到不遮挡动作、长到能读完一句；独立于冷却 |
| 全身失框确认 | 500 ms | 早于分析器 2 秒暂停，先给一次站位提醒，过滤单帧抖动 |
| 休息默认 | 60 s | MVP-1 配置默认值 |
| 休息范围 | 60–90 s | MVP-1 配置范围 |
| 休息延长 | +15 s/次 | issue #11 |
| 组数 | 3 | 产品范围与首页 `DEFAULT_SETS` |
| 冻结提示延迟目标 | ≤ 500 ms | issue #11 |

## Consequences

- `raiden-cue` 14 个测试（3 个单元 + 11 个集成）覆盖高密度合成输入、优先级、冷却边界、静音与限制不变量；`raiden-domain` 新增 7 个 `RestTimer` 测试；`raiden-squat` 新增 `Attempt` / `interrupt` 测试；`raiden-app` 新增三组闭环、暂停、停止、休息、静音提示的单元测试。
- 实时提示在**周期结束**时给出（下放过快/内扣/深度），不是最低点当下的实时 overlay；这是为了复用已经稳定、可回归的确定性 `Attempt` 事件，并保证每个周期最多一条。全身失框仍按帧检测。
- 静音仍显示文字提示：视觉反馈不被静音开关夺走；如果产品后续要求“静音时连文字也隐藏”，只需在 `WorkoutState::live_cue` 里加一个条件，仲裁器不需要改。
- 本轮把“组后总结”放在休息页，而不是单独总结页；第 3 组后的详细结束页与历史趋势属于 MVP-7。
- 2D 关键点仍是启发式；实时提示只描述可执行的动作方向，不做医疗判断。严重透视、宽松衣物、多人入镜仍会降低准确性。
