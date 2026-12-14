# #45 多动作训练日串联与计划完成联动：验收记录

日期：2026-12-14
分支：`IannTao/issue-45`
环境：Windows 11 Pro、NVIDIA RTX 4090、debug 构建、无摄像头、无音频设备依赖

## 无窗口、无摄像头验证

```text
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

- `cargo fmt --check` 通过。
- `cargo clippy --all-targets -- -D warnings` 通过，无 warning。
- `cargo test` 全绿：**756 passed / 0 failed**（39 个测试目标，含 1 个被忽略的
  真实视频回放测试）。`raiden-app` 库测试 376 passed / 2 ignored；
  `raiden-flow` 的 `tests/day.rs` 14 项全部通过；既有的五个动作基准、
  `session_timing`、store/history/plan 回归全部保持通过。

### 六条验收对应的测试

| 验收 | 覆盖 |
| --- | --- |
| 训练日顺序串联 | `raiden-flow/tests/day.rs::an_exercise_chains_into_the_ninety_second_rest_and_then_the_next_demo`、`the_inter_rest_announces_its_ten_and_five_second_tails_once`、`raiden-app` 的 `a_three_exercise_day_writes_each_record_with_the_same_session_group` |
| 跳过 / 部分完成 | `skipping_an_exercise_writes_no_record_and_still_completes_the_day`、`a_partially_finished_exercise_keeps_its_finished_sets`、`ending_the_day_early_goes_straight_to_the_summary`、app 的 `skipping_the_press_and_training_squat_and_curl_still_completes_the_day`、`stopping_after_the_first_exercise_keeps_the_day_incomplete` |
| 完成判定 / 补练不重复 | `raiden-app` 的 `a_three_exercise_day_...`、`a_replayed_completed_day_writes_records_without_counting_it_twice`、`demo_only_sets_count_toward_day_completion`（flow）、`plan_state` 的 `a_multi_exercise_day_needs_every_non_skipped_slot_and_skips_are_recorded` |
| 记录与总结 | `a_three_exercise_day_...`（3 条记录共享 `session_group=1`、总结 3 行、计划已完成）、`the_summary_copy_is_gentle_and_offers_both_ways_out`、`the_day_summary_accepts_one_feel_and_note_for_the_whole_day` |
| 历史折叠 | `history_view` 的 `a_multi_exercise_day_keeps_its_plan_tag_and_orders_actions_by_start`（`folded_label`、`total_groups=1`、`summarize.sessions=1`）；历史页只有多动作组默认折叠，单条记录仍直接展开，折叠状态由 `HistoryPageState.expanded` 空集合决定 |
| 端到端三动作循环 | 见下一节 |

### 乱序事件拒绝

`out_of_order_events_are_rejected` 逐条注入：演示阶段的 `RestTick` / `StationLocked` /
`RecordSaved`，动作间休息页的 `StationLocked`，总结页的 `SkipExercise` / `RestSkipped`。
全部被忽略，阶段与计数不变。0 组动作的 `EndSession` 只产生 `Stage::Ended`，不产生
`PendingRecord`。

## 端到端：基础全身 3 动作循环，只练深蹲与弯举、跳过推举

用内置模板「基础全身哑铃循环计划」形状的训练日（深蹲 2 组、推举 2 组、弯举 2 组，
组间 60 秒、动作间 90 秒），在 app 测试里注入完整事件序列：

1. 深蹲：示范 → 站位 → 2 组 → 保存门 → 写记录（`session_group = 1`）→ 动作间休息 90 秒。
2. 在动作间休息页点「跳过下一个动作」：推举 0 组被跳过，不写历史，指针不前进。
3. 弯举：开场示范 → 站位 → 2 组 → 保存门 → 写第二条记录（同一 `session_group`）→
   训练日总结。

断言结果：

- 历史共 2 条记录，动作顺序 `goblet_squat`、`biceps_curl`，两条共享 `session_group = 1`，
  每条都带计划快照；推举没有记录。
- 总结页逐动作 3 行：深蹲 `2/2 已达标`、推举 `0/2 已跳过`、弯举 `2/2 已达标`；汇总
  `4/4 组`（测试直接结束每组，未注入姿态帧，因此有效次数为 0）。
- 计划判定：`day_completed = true`、`newly_completed = true`、`next_day_index = 1`，
  `已完成 1 / 1 个训练日`；计划页推举动作显示「已跳过」。
- 反例（只练深蹲 1 组后结束）：只写 1 条记录，`day_completed = false`，
  `next_day_index` 仍为 0，深蹲在计划页显示「部分完成 1/2」；再次补练 1 组后训练日完成，
  `completed_days` 只增加一次。
- 再次补练已完成的训练日：仍写历史，`newly_completed = false`，已完成训练日计数不变。

## GUI 冒烟（20 秒，未操作鼠标键盘，未占用真实摄像头）

预置隔离的 `APPDATA=<temp>\raiden-smoke-45`，直接运行 `target\debug\raiden-health.exe`，
20 秒后由脚本结束进程。日志显示：

- 窗口 `Raiden Health` 创建成功，Vulkan 适配器为 RTX 4090，GPU clustering 正常；
- 离线 VITS 模型与内置字体加载完成，音频输出 8000 Hz；
- 首次启动落在 `SafetyGate` 并记录 `安全门禁通过=false`（临时 APPDATA 为首次启动）；
- 无 panic、无错误退出；`cargo build` 只有既有的 `LNK4098` 链接器提示（与本次改动无关）。

按任务边界，本票不再做更多 GUI 交互验收；多动作串联的交互由无窗口事件序列与页面
结构测试覆盖。

## 遗留风险

- 动作间休息页的倒计时与语音提示只做无窗口验证；真实 2–3 米远距可读性仍需人工在
  客厅环境确认（与既有远距 HUD 一样属于手动验收项）。
- 同一天若中途崩溃，已写盘的动作记录与计划部分组数保留；未写盘的动作需要重新练。
- 推举被跳过时，计划页保留「已跳过」标记直到重置进度或编辑该计划（ADR-0010 既有规则）。
- 自动跳过示范策略在每个动作上各生效一次；「完整重看」不会被二次跳过，行为与单动作
  训练一致。
