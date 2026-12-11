# V1 #28 里程碑报数、休息收尾提醒与下一组微调（2026-12-11）

环境：Windows 11 Pro 26300，i5-13600KF / RTX 4090，Bevy 0.20.1，debug 构建。
以下命令都在仓库根目录执行。

## 无窗口验证

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo deny --all-features check
cargo machete
```

结果：**459 passed / 0 failed / 3 ignored**；fmt、clippy（`-D warnings`）、
`cargo deny`（advisories / bans / licenses / sources）与 `cargo machete` 全部通过。

本票新增 18 个无窗口、无设备测试：

- `raiden-flow/tests/flow.rs`（9）：10 次一组只在第 3/5/8/9/10 次产生
  `RepMilestone`；目标 12 次时最后两次为 11/12；非跟练阶段不报数；休息 10/5 秒各
  一次且不重复；单次 tick 同时跨过两个阈值只报 5 秒句；暂停冻结休息提醒且恢复后
  不重复；+15 秒后阈值重置、新的倒计时穿越可以再次提醒；微调只影响即将开始的
  一组，该组结束后恢复配置目标，且不改已完成组记录；微调仅限休息阶段并钳制到
  1–99。
- `raiden-voice/src/arbiter.rs`（3）：报数被纠偏抢占后不补播；纠偏说话期间到达的
  三个报数全部丢弃；休息提醒、报数、急停共享同一句仲裁，同刻最多一句。
- `raiden-app::workout`（5）：里程碑映射为 `SpeechPriority::RepCount` 的
  `三次 / 五次 / 八次 / 九次 / 十次`；暂停与急停清空待播报数；休息 10/5 秒映射为
  `RestReminder` 且各只入队一次；休息页 +2 只改下一组，`session.json` 与已完成组
  目标不变，第二组总结使用新目标；新增语音/提示文案的温和措辞检查。
- `raiden-app::screens::rest`（1）：休息页新增“下一组目标有效次数”文案的温和措辞
  检查。

## 四条验收对应

| 验收 | 证据 |
| --- | --- |
| 只在第 3、5、8 次与最后两次报数 | `a_ten_rep_set_only_speaks_at_three_five_eight_and_the_last_two`、`the_last_two_milestones_are_derived_from_the_configured_target`、`milestone_reps_are_voiced_with_the_rep_count_priority` |
| 被抢占直接丢弃、绝不补播；静音/跳过/急停立即停止 | `a_rep_count_yields_to_a_correction_and_is_never_replayed`、`a_rep_count_arriving_while_a_correction_speaks_is_dropped_outright`、`pausing_or_stopping_clears_a_pending_rep_count` |
| 休息剩 10 秒与 5 秒各一条轻量提醒，经同一仲裁 | `rest_reminders_fire_once_at_ten_and_five_seconds`、`one_tick_that_crosses_both_thresholds_speaks_only_the_five_second_line`、`pausing_freezes_rest_reminders_without_repeating_them`、`extending_rest_resets_the_reminder_thresholds_for_the_new_countdown`、`rest_tail_reminders_are_voiced_once_each_through_the_same_arbiter` |
| 休息页微调下一组，仅本次会话生效 | `adjusting_the_next_target_only_changes_that_one_upcoming_set`、`the_next_target_adjustment_is_clamped_and_rest_only`、`the_rest_target_change_is_session_only_and_survives_a_store_roundtrip` |

## GUI 短冒烟

没有占用真实摄像头，没有操作鼠标键盘；两次运行都只持续 20 秒，结束后由脚本终止。

1. 站位入口（`RAIDEN_START_SCREEN=station`，`fast.frames.json` 回放）：应用启动、
   离线姿态模型与语音模型加载完成，20 秒内无 panic、无崩溃；该窗口内站位未解锁，
   因此只作为启动冒烟。
2. 跟练入口（`auto_countdown=false`、目标 8 次、同一基准视频回放）：日志出现
   `里程碑报数：第 3 / 8 次`、`第 5 / 8 次`、`第 7 / 8 次`、`第 8 / 8 次`，与
   “3/5/8 + 最后两次”一致。该片段的快速下放持续触发纠偏语音，部分报数被更高优先级
   抢占且日志中没有补播；20 秒内无 panic、无崩溃。

休息页的视觉布局没有在 GUI 冒烟中打开（需要真实跑完一组），状态与文案由上述
无窗口测试覆盖；建议 owner 在真实摄像头下走一次“完成一组 → 休息页 → 点 ± 微调 →
下一组”做最终肉眼确认。

## 遗留与说明

- 报数只在第 3/5/8 与最后两次发声，其余次数只更新 HUD；这是纯 flow 决策，不依赖
  渲染帧率。
- 休息提醒的“不重复”以**一次连续倒计时**为单位；暂停不重置，`+15 秒` 把剩余时间
  推过阈值后重置该阈值。两条规则已写入 ADR-0007 的 #28 章节。
- 休息页微调不写 `AppSession`/`session.json`，会话结束即消失；已写入记录的
  `target_reps` 不会被回改。
- `raiden-cue` 的六档优先级顺序未改，只是把既有 `RepCount` / `RestReminder` 档位接线。
- 未触碰 `raiden-pose`、站位页与设置中心（#34）。
