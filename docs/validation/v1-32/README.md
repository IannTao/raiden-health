# V1 #32 历史回顾核心页 · 验证记录

范围：历史回顾页的时间/动作筛选、五项汇总、独立计划训练日进度、月历色阶点与点选过滤、会话卡片倒序与分页。记录下钻、单条编辑/删除、按动作趋势曲线与导出留给 #33；计划页与设置页不在本票。

## 1. 无窗口验证

全部逻辑先落在 `crates/raiden-app/src/history_view.rs`（纯函数）与 `raiden-history` 的时长查询中，不读系统时钟、不打开窗口、不访问设备。

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

结果：格式与 clippy 零警告；工作区测试全部通过（`raiden-app` 124 个，其中新增 26 个历史视图用例；`raiden-history` 22 个）。

覆盖的行为：

| 验收 | 用例 |
| --- | --- |
| 近 7 / 30 / 90 天 / 全部，默认近 30 天 | `every_time_window_includes_its_first_day_and_excludes_the_day_before`、`the_window_uses_the_injected_today_and_local_boundary`，`today` 全部由测试注入 |
| 动作筛选与时间筛选组合 | `exercise_and_time_filters_combine`、`a_selected_calendar_day_replaces_the_time_window_but_keeps_the_exercise` |
| 五项汇总 | `summary_counts_sessions_sets_reps_duration_and_the_group_rate`、`one_training_day_with_two_exercises_counts_as_one_session` |
| `demo_only` 只计会话/组数/时长 | `demo_only_is_excluded_from_effective_reps_but_not_from_totals` |
| 组完成率分母 = Σ目标组数 | 同上两条用例显式断言 `completed_sets / target_sets`（含 `2/3` 与 `100%` 两种口径） |
| 计划训练日进度独立于时间筛选 | `plan_progress_uses_all_records_and_ignores_the_time_filter`、`a_deleted_plan_keeps_its_recorded_days_without_a_denominator`、`plan_day_indexes_above_the_plan_definition_do_not_inflate_progress` |
| 月历跨月、同一天多会话色阶 | `the_calendar_stops_at_the_month_boundary`、`the_calendar_counts_sessions_per_day_with_a_gentle_intensity_scale`、`the_calendar_honours_the_exercise_filter_only` |
| 点选某天联动过滤 | `clicking_a_calendar_day_toggles_it_and_filters_that_day` |
| 1000 条记录只渲染一页 | `a_thousand_records_build_a_single_page_of_fifty_training_days`、`paging_is_by_training_day_not_by_record_and_keeps_multi_exercise_days_together`、`the_last_partial_page_and_an_empty_page_are_both_safe` |
| 温和文案 | `page_copy_avoids_absolute_medical_and_streak_wording` |

口径说明：

- 训练会话数按 `session_group` 去重，同一次训练日练多个动作只算一次。
- 训练时长取每条记录的 `finished_at - started_at`，负数按 0 处理（`raiden-history` 的 `practice_duration_is_clamped_at_zero`）。
- `demo_only` 的有效次数不计；无识别伴练卡片显示「完成 N 次」而不是「有效 N 次」。
- 计划训练日进度只从记录里的计划快照汇总，训练日总数由 `plans.json` 的计划定义补上；计划已被删除时显示「已记录 X 个训练日」，不编造分母。

## 2. GUI 短冒烟（10 秒）

使用临时 `APPDATA` 播种会话、计划和 6 条历史记录（含一次多动作训练日与一条 `demo_only`），不污染 owner 的本机数据，也不进入站位页或占用摄像头：

```powershell
$root = Join-Path $env:TEMP 'raiden-smoke-32'
$env:APPDATA = $root
$env:RAIDEN_START_SCREEN = 'history'
$env:RUST_LOG = 'raiden_app=info,info'
.\target\debug\raiden-health.exe
```

运行 10 秒后强制结束，全程没有点击、没有操作 owner 的鼠标键盘。日志证据：

- `已恢复本地训练记录：…\raiden-smoke-32\raiden-health\history.json（6 条）`
- `历史回顾已就绪：6 条本机记录，当前筛选 近 30 天 · 全部动作。`
- 窗口创建后保持运行到被结束，无 panic、无崩溃。

本次冒烟只确认页面能构建并进入；筛选、月份切换、日期点选与分页的交互由上面的纯逻辑用例覆盖。

## 3. 人工复核清单（给 owner，可选）

1. 打开历史回顾页：默认「近 30 天 · 全部动作」，五项汇总与月历同时出现；计划进度卡单独呈现且带「独立于时间筛选」标记。
2. 切到「全部」：更早的记录进入统计；计划训练日进度不变。
3. 点某个月份的上/下月，再点一天：时间轴只剩当天会话，顶部出现「只看 YYYY-MM-DD 当天的训练」与取消按钮。
4. 选一个动作：汇总、月历、列表同时收窄；点「全部动作」恢复。
5. 记录超过 50 个训练日时：时间轴只显示一页，用上一页/下一页浏览，页面仍流畅。
6. 含 `demo_only` 记录时：会话数、组数、时长计入，累计有效次数不增加，卡片徽标为「无识别伴练」。
