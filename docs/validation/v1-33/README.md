# V1 #33 历史下钻、按动作趋势与记录管理 —— 验证记录

范围：历史回顾页新增的按动作趋势、记录下钻、体感/备注编辑、单条与按筛选批量删除、当前筛选结果 CSV/JSON 导出；`history.json` schema 不变。跟练页 HUD/小窗、站位页、示范页、计划页均未改动。

## 1. 无窗口验证

全部新增逻辑位于 `crates/raiden-history`（趋势序列、记录 key、删除）、`crates/raiden-app/src/history_view.rs`（下钻与逐组建议）、`crates/raiden-app/src/history_export.rs`（导出渲染/写文件）。测试不打开窗口、不访问摄像头或音频。

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

本机结果（2026-12-10）：fmt 无差异；clippy 0 warning；`cargo test --workspace` 407 passed / 0 failed / 3 ignored（忽略项均为原有的真实语音/模型测试）。`raiden-app` 单测 149 passed（新增 15 条），`raiden-history` 28 passed（新增 6 条）。

覆盖的行为：

| 验收点 | 测试 |
| --- | --- |
| 趋势只取同动作最近 30 次姿态评估 | `the_trend_series_excludes_demo_only_and_other_exercises`、`trends_use_only_the_newest_thirty_assessed_of_the_same_exercise` |
| 趋势一条记录一个等权点、按时间升序 | `the_trend_series_has_one_oldest_first_point_per_assessed_practice` |
| `demo_only` 不参与趋势、只作为上下文计数 | `the_trend_series_excludes_demo_only_and_other_exercises`、`an_exercise_without_assessed_practices_has_an_empty_trend_series` |
| 5 个百分点边界（含基本稳定） | `five_percentage_points_is_the_improving_and_slipping_boundary`、`a_nearly_unchanged_set_is_described_as_the_same_rhythm` |
| 无数据 / 只有 demo_only 的空态 | `the_trend_empty_state_distinguishes_no_data_from_demo_only` |
| 记录下钻逐组指标、逐组建议、本次趋势 | `the_record_detail_lists_each_set_and_matches_the_session_trend`、`a_single_set_drill_down_says_there_is_not_enough_to_compare` |
| `demo_only` 下钻不编造指标 | `a_demo_only_drill_down_has_no_invented_metrics` |
| 体感/备注写回后重建 store 仍在 | `a_feel_and_note_edit_survives_a_restart`、`deleting_one_record_survives_a_restart_and_keeps_the_rest` |
| 单条删除后其余记录与统计重算 | `a_record_key_finds_and_removes_exactly_that_practice`、`deleting_one_record_survives_a_restart_and_keeps_the_rest` |
| 按筛选批量删除只删匹配项 | `remove_where_deletes_only_matching_records_and_keeps_order`、`deleting_the_current_filter_only_removes_matching_records` |
| 二次确认取消路径 | 确认状态不持久化；`PendingDelete` 只在确认后消费，取消只清状态（UI 代码路径） |
| CSV/JSON 与筛选口径一致 | `csv_contains_exactly_the_filtered_records`、`json_contains_exactly_the_filtered_records_with_per_set_metrics` |
| `demo_only` 导出不留伪造指标 | `demo_only_exports_leave_pose_metrics_empty_in_both_formats` |
| 临时目录写读一致、写失败中文提示 | `an_export_written_to_a_temporary_directory_reads_back_unchanged`、`a_write_failure_returns_a_clear_chinese_message` |
| 默认文件名含日期与筛选范围 | `the_default_file_name_carries_the_date_range_and_exercise` |
| 新增文案温和、无绝对/医疗词 | `page_copy_avoids_absolute_medical_and_streak_wording`、`export_copy_avoids_absolute_medical_and_streak_wording` |

口径说明：

- 趋势窗口是显示窗口，不是存储上限；更早记录仍保留在 `history.json`，只是不进入图表。
- 一次动作练习的各组指标等权平均成一个点；不同动作、`demo_only` 永不合并。
- 逐组建议取与上一组变化最大的一项指标：`≥ +0.05` 为"更顺一些"、`≤ -0.05` 为"略有波动"、其余为"和上一组差不多"；没有及格线。
- 批量删除在确认时按**当前**筛选重新计算，筛选/月份/日期一变化就清空待确认状态。
- 导出行为 `filtered_records` 的输出，和页面同一函数、同一 `today/offset`。

## 2. GUI 短冒烟（15 秒，未触碰 owner 输入）

使用临时 `APPDATA` 预置 6 条记录（包含一次多动作训练日、一个计划快照、一条 `demo_only`、体感与备注），不启用摄像头、不点击鼠标键盘。

```powershell
$root = Join-Path $env:TEMP 'raiden-smoke-33'
$env:APPDATA = $root
$env:RAIDEN_START_SCREEN = 'history'
$env:RUST_LOG = 'raiden_app=info,info'
.\target\debug\raiden-health.exe
```

实际运行 15 秒后由外部 `Stop-Process` 结束，未提前退出。关键日志：

```text
raiden_app::history: 已恢复本地训练记录：...\raiden-history\history.json（6 条）
raiden_app::screens::history: 历史回顾已就绪：6 条本机记录，当前筛选 近 30 天 · 全部动作。
raiden_app::font: 中文字体已经就绪：Microsoft YaHei
```

没有 panic、没有摄像头初始化、没有写盘错误。冒烟只证明页面能进入并渲染第 32+33 页结构，具体交互仍需 owner 手动确认。

## 3. 人工验收清单（owner）

1. 打开历史回顾，选一个动作（例如哑铃高脚杯深蹲）：主区出现「按动作趋势」，三条指标各有最近 30 次的柱状序列、均值与温和结论；未选动作时显示选择提示。
2. 切到只有 `demo_only` 的动作：趋势卡显示"只有无识别伴练记录"；时间轴卡片带「无识别伴练」标记，累计有效次数不增加。
3. 点任意记录的「查看详情」：右侧出现逐组目标/完成次数、三项指标、每组一句温和建议、本次练习趋势与结束建议。
4. 在详情里点体感、输入备注：约 0.6 秒后出现"已保存到本机"；关闭并重启应用后仍在。
5. 点「删除这条」：出现"请再确认一次"；点取消不删除；再点确认后记录消失，汇总统计与按动作趋势立即更新。
6. 切到某个时间范围/动作，点「删除当前筛选」：确认卡显示当前条数；确认后只剩范围外记录；取消路径不删任何记录。
7. 点「导出 CSV」「导出 JSON」：系统保存对话框默认文件名形如 `raiden-history-2026-12-10-last30-goblet_squat.csv`；保存后用表格/编辑器打开，行数与当前筛选一致，`demo_only` 行的姿态指标为空（JSON 为 `null`），模式列为「无识别伴练」。
8. 故意选一个不可写目录导出：页面顶部出现明确中文错误提示，原有筛选结果不受影响。
