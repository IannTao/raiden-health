---
status: accepted
date: 2026-12-07
---

# MVP-5 确定性跟练计数、组后三项总结与基准视频验收

MVP-5 要在完全离线的 Windows 桌面上，把 MVP-4 的 COCO-17 关键点变成可复现的有效次数、组结束事件和三项温和的组后建议。核心约束是**确定性**：同一段带时间戳的关键点序列必须产生完全相同的输出，自动化验收才有意义。因此计数规则放在新的纯领域 crate `raiden-squat`，不依赖 Bevy、摄像头、ONNX Runtime 或系统时钟。UI 只消费事件与统计。

## 模块边界

```text
CameraSource ──► PoseEngine ──► Pose + frame timestamp
                                      │
                                      ▼
                            raiden-squat::SquatAnalyzer
                                      │
                     Rep / Paused / Resumed / SetEnded
                                      │
                                      ▼
                         raiden-app::WorkoutState + UI
```

- `raiden-squat` 只依赖 `raiden-pose::keypoint::{Pose, KeypointKind}`，不接触设备或渲染。
- 输入是 `update(timestamp: Duration, pose: Option<&Pose>)`。`timestamp` 必须来自采集帧或回放清单，不能是调用点的系统时间；`None` 表示这一帧没有人体。
- 输出是 `SquatEvent`：`Rep`、`Paused`、`Resumed`、`SetEnded`。统计在 `SetSummary` 中，UI 不改写任何判定。
- 应用层 `WorkoutState` 只做三件事：把 `PoseRuntime` 的最新观测喂给分析器、保存当前组总结、把事件映射成 UI 文案。它不在渲染帧率上做任何时间判断。

## 单次有效次数

一个 rep 是「站立 → 下蹲经过最低点 → 站回直立」的完整周期。实现使用髋部相对站立基线的下沉量 `depth`：

```text
depth = (平滑后的髋中点 y - 站立髋 y) / (站立膝 y - 站立髋 y)
```

`depth = 0` 是站立，`depth = 1` 表示髋部下降到站立时膝部的高度。它只使用纵向比例，不依赖画面分辨率。

状态机：

1. **Standing**：`depth >= descend_depth` 且已经站稳 `min_standing_gap` 时进入 Descending，记录下降起点。
2. **Descending**：持续记录最大 `depth` 和最低点时间；从最低点回升超过 `bottom_rise` 连续 2 帧后进入 Ascending。
3. **Ascending**：`depth <= stand_depth` 时完成一个周期。周期时长不足 `min_rep_duration` 或最大深度低于 `min_rep_depth` 记为一次浅蹲尝试，不增加有效次数。
4. 达到目标次数（8–12，默认 10）立即发出 `SetEnded(TargetReached)`；用户点击「结束本组」发出 `SetEnded(Manual)`。结束后不再计数。
5. 时间戳倒退时清空当前组，避免负时长或跨会话污染。

## 关键点丢失与暂停

- 必需点是左右肩、左右髋、左右膝、左右踝，可见性阈值沿用 MVP-4 的 `confidence >= 0.30`。
- 任一必需点不可见即进入「短丢失」；丢失持续 **超过 2.0 秒**才发出且只发出一次 `Paused`，并附带唯一的站位引导「计数已暂停：请让肩膀、髋部、膝盖和脚踝重新完整进入画面。」。
- 暂停时丢弃未完成的 rep，防止遮挡后补算误计数。
- 关键点恢复后发出一次 `Resumed`，回到 Standing；必须重新站稳 `min_standing_gap` 才能开始下一个 rep。
- 1.9 秒以内的丢失只冻结状态，不暂停、不产生指导，恢复后继续。

## 组后三项总结

### 下蹲深度

每个有效 rep 记录最大 `depth`：

- `>= depth_good (0.55)`：下蹲比较充分；
- `>= depth_shallow (0.40)`：略浅 / 还有空间；
- 低于 0.40 但仍达到 `min_rep_depth`：略浅。

总结给出 `sufficient / reps` 比例，以及「比较充分」「可以再坐低一点」的温和措辞。

### 膝盖内扣

使用正面/前斜视角下膝距与踝距的比值：

```text
ratio = |左膝 x - 右膝 x| / |左踝 x - 右踝 x|
```

站立时记录基线 `standing_ratio`。一个 rep 的判定取**最深点 65% 以上区间内的最窄 ratio**（`valgus_window = 0.65`），因为最低点附近最能反映膝盖方向，而站立/过渡帧的踝距会受透视影响。若 `ratio < standing_ratio * valgus_ratio (0.88)` 记为一次「向内靠拢倾向」。总结只描述倾向次数，不给诊断或绝对判断。

### 下 / 上节奏

- `descent`：从 `depth` 首次超过 `descent_origin_depth (0.04)` 到最低点的时间；
- `ascent`：从最低点到重新站直的时间。

`descent < 1.2 秒` 记为一次「下放偏快」，总结给出次数与平均耗时，建议放慢到约 2 秒。起身耗时始终展示，但不做「错误」判断。

## 阈值集中与默认值来源

所有阈值在 `SquatConfig` 中，默认值在同一处注释，测试和 UI 共享：

| 字段 | 默认值 | 依据 |
| --- | ---: | --- |
| `visibility_threshold` | 0.30 | MVP-4 / MMPose 常用关键点阈值 |
| `loss_timeout` | 2.0 s | issue #10 明确要求「超过 2 秒」 |
| `descend_depth` | 0.18 | 站立到髋部下沉 18% 的髋膝跨度；高于噪声、低于正常下蹲 |
| `descent_origin_depth` | 0.04 | 计入下降最初段，避免慢速浅蹲被误判为过快 |
| `stand_depth` | 0.10 | 回到接近站立；与下降阈值形成回滞 |
| `min_rep_depth` | 0.30 | 低于此深度不构成有效次数（浅蹲不计或少计） |
| `bottom_rise` | 0.045 | 连续 2 帧回升才确认最低点 |
| `min_rep_duration` | 300 ms | 过滤抖动/单帧噪声 |
| `min_standing_gap` | 150 ms | 两次 rep 之间必须短暂站稳 |
| `depth_good` | 0.55 | 公开数据基准中正常 rep 约 0.87–0.97，浅蹲样本约 0.47 |
| `depth_shallow` | 0.40 | 低于此值在总结中明确提示「略浅」 |
| `valgus_window` | 0.65 | 只在最深点 65% 以上区间取最窄膝/踝比；避开站立与过渡帧的透视噪声 |
| `valgus_ratio` | 0.88 | 公开数据基准标准 rep 最窄 0.87（基线 0.84），合成内扣样本 0.65 |
| `fast_descent` | 1.2 s | issue #10 明确要求「下放 < 1.2 秒提示偏快」 |
| `smoothing` | 0.45 | 对髋部 y 做指数平滑，降低关键点抖动 |
| `target_reps` | 10（8–12） | MVP-1 的领域规则 |

## 基准视频与自动化验收

真实、可再分发的「标准 / 浅蹲 / 明显内扣 / 下放过快 / 局部遮挡」五类视频很难同时找到。采用 **CDC《Growing Stronger》Half squat**（美国联邦政府作品，公共领域，320×240）作为唯一真实素材，提取 15 FPS 的一段完整 rep，然后生成五个基准：

| 基准 | 来源与编辑 | 期望 |
| --- | --- | --- |
| standard | 真实素材原速循环 10 次 | 10 次、稳定膝盖、平稳节奏 |
| shallow | 真实帧下降到约 53% 后倒放回站立，时间轴放慢 1.8× | 10 次、深度偏浅、节奏平稳 |
| fast | 真实素材时间戳压缩到 0.4× | 10 次、下放偏快 |
| valgus | 真实帧在膝高处做水平内收形变（站立时无形变），再用内置 RTMPose 提取关键点 | 10 次、10 次内扣倾向 |
| occlusion | 标准循环第 5 次后插入 2.53 秒全黑帧 | 10 次、1 次暂停、1 次恢复 |

- 所有 JPEG 帧、清单、关键点标注和人工标注都在 `benchmarks/squat/`，总计约 4 MB。
- `crates/raiden-app/tests/squat_benchmarks.rs` 使用真实 `VideoFileCameraSource` 逐帧回放清单，校验时间戳严格递增，然后用提交的关键点标注喂给分析器。断言：每组有效次数误差 ≤ ±1；遮挡恰好 1 次暂停；15 个方向项（5 段 × 3 项）一致率 ≥ 80%；三条建议不含绝对/医疗措辞。当前实测 15/15 = 100%。
- `#[ignore]` 的 `live_model_pipeline_matches_the_annotations` 会重新跑「视频帧 → RTMPose → 分析器」，用于本地或独立 CI job 复核模型路径。
- 关键点由 `cargo run -p raiden-app --example pose_dump` 生成；valgus 帧由 `cargo run -p raiden-app --example squat_warp` 生成。`cargo run -p raiden-app --example squat_replay -- <keypoints.json>` 可离线查看某个基准的 rep 与总结。

## 措辞与安全边界

- 三条建议固定输出，不出现「标准」「错误」「不达标」等绝对判定，也不做医疗建议、诊断或治疗推荐。
- 措辞限定为「比较充分 / 稍浅 / 有向内靠拢倾向 / 偏快 / 可以尝试」等可执行提示。
- 组后总结是动作回忆，不是医疗或康复意见；界面保留「如有疼痛或不适请立即停止」的提示。
- 深蹲是 2D 关键点启发式：严重透视、宽松衣物、多人入镜、侧面机位都会降低可靠性。产品文案始终要求单人、正面或前斜 30°–45°。

## Consequences

- 计数与总结完全可单测；`raiden-squat` 目前 12 个集成测试覆盖正常 10 次、浅蹲不计、浅蹲少计、内扣次数、下放过快、2.1 秒暂停、1.9 秒不暂停、手动结组、自动结组、单帧丢失、重复运行确定性。
- 视频回归测试默认在 CI 运行，约 1 分钟（逐帧解码 JPEG）；全模型复核是 `#[ignore]` 的单独入口，避免每次 CI 都重复推理约 4000 帧。
- 2 秒丢帧规则会丢弃遮挡前未完成的 rep；这是有意的保守取舍，避免把不完整动作算成一次。
- 本期只做单组；组间休息、多组状态机和语音提示仲裁属于 MVP-6，不在本 ADR 范围。
