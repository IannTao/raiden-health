# #29 开场示范分级与播放控制：开发机验证记录（2026-12-10）

环境：

- Windows 11 专业版 26300
- Intel Core i5-13600KF（14 核 / 20 线程）
- NVIDIA GeForce RTX 4090（UI 渲染；姿态推理走 CPU）
- Rust 1.100.1、Bevy 0.20.1；以下命令均为 **debug** 构建
- 系统本地时区 UTC+8

本轮只改示范页、字幕、角色选择持久化与示范策略读取；没有触碰 `screens/station_check.rs`、`raiden-cue` 优先级表、`raiden-pose` 与 CI。

## 1. 全量无窗口测试

```powershell
cargo test --workspace
```

结果：**341 passed / 3 ignored / 0 failed**（共 344 个测试）。其中本轮新增/覆盖：

- `raiden-app --lib`：98 passed / 2 ignored（真实音频用例按设计忽略）。
- `raiden-voice --lib`：31 passed。

`raiden-app` 相关新用例：

- `avatar::demo::tests`
  - `the_full_strategy_plays_thirty_six_seconds_and_seven_lines`
  - `the_brief_strategy_plays_twelve_seconds_and_two_lines`
  - `the_skip_strategy_has_no_demonstration`
  - `full_review_always_plays_the_full_script_and_never_changes_the_strategy`
  - `pausing_freezes_the_timeline_and_resuming_does_not_backfill`
  - `slow_motion_runs_the_timeline_at_three_quarters_speed`
  - `the_rate_is_clamped_to_the_supported_range`
  - `switching_programme_restarts_the_clock_at_normal_speed`
  - `squat_cycle_divides_both_programmes_evenly`
- `session::tests`
  - `the_stored_demo_strategy_drives_the_workout_entry_screen`（Skip → 站位页；Full/Brief → 示范页）
  - `the_selected_avatar_survives_a_restart`
  - `restoring_the_builtin_character_clears_the_stored_path`
- `workout::tests`
  - `the_skip_strategy_leaves_the_demonstration_for_the_station_check`
  - `reopening_the_demonstration_requests_one_full_review`
- `avatar::tests`
  - `the_persisted_path_restores_the_external_choice`
  - `a_missing_or_corrupt_local_role_falls_back_to_the_builtin_with_a_reason`
- `avatar::camera::tests`
  - `the_front_oblique_preset_sits_at_forty_five_degrees`
  - `resetting_the_view_returns_to_the_front_preset_and_default_zoom`
- `screens::demonstration::tests`
  - `visible_copy_avoids_absolute_and_medical_wording`
  - `the_strategy_header_states_the_seconds_and_line_count`

`raiden-voice` 新用例：

- `the_brief_script_has_two_core_lines_over_twelve_seconds`
- `brief_lines_reuse_the_full_script_text_verbatim`（字幕/语音同一文案来源）
- `the_subtitle_is_always_the_sentence_that_was_just_spoken`
- `a_stale_line_is_still_shown_as_a_subtitle_but_not_spoken`（静音/冷启动仍可跟读）
- `clear_removes_the_caption_for_skip_and_escape`
- `restart_clears_the_caption_and_replays_from_the_first_line`
- `switching_script_starts_the_new_one_and_clears_the_caption`

## 2. 静态检查

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
```

结果：均通过，零警告。`cargo deny check`、`cargo machete` 与 ohmyrust audit 由 CI 执行，
本机未安装这两个子命令，没有为了跑它们改动 `deny.toml`（`RUSTSEC-2026-0543` ignore 保持不变）。

## 3. GUI 短冒烟（≤ 20 秒）

为避免污染 owner 的本机记录与占用真实摄像头，用临时 `APPDATA` 播种会话文件：

```powershell
$dir = Join-Path $env:TEMP 'raiden-smoke-29'
# 预置 session.json：safety 已确认、training.demo_mode = "brief"
$env:APPDATA = $dir
$env:RAIDEN_START_SCREEN = 'demo'
$env:RUST_LOG = 'raiden_app=info,info'
.\target\debug\raiden-health.exe
```

运行 9 秒后强制结束（**在 12 秒精简示范自动推进到站位自检之前停止**，因此没有打开摄像头）。
日志证据：

- `开场示范：精简示范 · 12 秒 · 2 句讲解` —— 分级读取生效；
- `示范角色骨骼已就绪：已绑定 17 个关节`；
- `语音播报开始：… 双脚略宽于肩，哑铃竖抱在胸前。` 与 `… 膝盖对准脚尖，不要向内扣。`
  —— 精简稿的两句，与完整稿逐字相同；
- `性能采样：示范 · 平滑 106 FPS`（1180×820，debug 构建）；
- 进程保持运行到被结束，无 panic、无崩溃。

本次冒烟没有点击任何按钮、没有操作 owner 的鼠标键盘，也没有进入站位页（未占用摄像头）。

已知边界（不属于本票）：`session.json` 的 `voice.muted` 目前尚未在启动时接进
`VoiceRuntime`（语音设置属于 #36），因此这次冒烟实际听到了两短句中文语音；静音按钮、
字幕在静音/语音不可用时的行为由上面的无窗口用例覆盖。

## 4. 人工复核清单（给 owner，可选）

1. 把 `session.json` 的 `training.demo_mode` 改成 `brief` 后进入示范页：应显示
   「精简示范 · 12 秒 · 2 句讲解」，字幕只出现两句核心讲解。
2. 改成 `skip` 后从首页点「开始训练」：应直接进入站位自检，不出现示范页。
3. 任意策略下点「完整重看」：应重新播放 36 秒版本，且不改变 `session.json` 里的策略。
4. 点「暂停」/「0.75x 慢放」：时间线、3D 动作、字幕与进度条一起停/减速；
   「视角复位」回到默认正面与默认缩放。
5. 选一个本地 `.glb` 后重启：角色自动恢复；删除该文件后重启：回退内置并显示中文原因。
