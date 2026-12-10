# #31 动作清单与 3D 动作详情（深蹲样板）验收记录（2026-12-10）

环境：

- Windows 11 专业版 26300
- Intel Core i5-13600KF（14 核 / 20 线程）
- NVIDIA GeForce RTX 4090
- Rust stable，Bevy 0.20.1，debug 构建
- 系统本地时间 UTC+8

本票改动 `raiden-exercise`（新增 `ExerciseSpec.not_evaluated_zh`）、`raiden-history`
（新增 `completed_runs`）与 `raiden-app`（计划页二级 Tab、动作清单、3D 详情、`WorkoutLaunch`）。
没有改 `raiden-pose`、CI、`deny.toml` 或 `RUSTSEC-2026-0543` ignore。

## 1. 无窗口验证

```powershell
cargo test --workspace
```

结果：**401 passed / 3 ignored / 0 failed**（共 404 个用例，已合并 main 的 #26/#32）。与 #31 直接相关的用例：

- `raiden-app::exercise_catalog::tests`
  - `the_list_has_all_five_registry_cards_with_complete_metadata`
  - `only_the_goblet_squat_is_trainable_and_the_others_say_so`
  - `the_count_is_per_exercise_and_demo_only_runs_count`
  - `visible_copy_avoids_absolute_and_medical_wording`
- `raiden-history::tests::completed_runs_are_summed_per_exercise_and_include_demo_only`
- `raiden-app::screens::plan::tests`
  - `the_plan_page_has_two_second_level_tabs_and_opens_on_the_actions`
  - `visible_copy_avoids_absolute_and_medical_wording`
- `raiden-app::screens::exercise_detail::tests`
  - `the_detail_declares_what_the_squat_analyzer_does_not_assess`
  - `the_detail_selection_clamps_every_parameter_into_the_safe_range`
  - `the_parameter_summary_moves_with_the_chosen_values`
  - `the_two_exits_have_distinct_labels_and_watch_only_stays_gentle`
  - `visible_copy_avoids_absolute_and_medical_wording`
- `raiden-app::workout::tests::a_detail_launch_replaces_the_home_defaults_exactly_once`
- `raiden-app::avatar::demo::tests::the_detail_loops_the_squat_cycle_and_keeps_the_slow_rate`
- `raiden-app::screens::tests::only_the_two_3d_pages_share_the_demo_stage`
- 相机预设 / 拖拽 / 缩放的边界继续由 #29 的
  `raiden-app::avatar::camera::tests` 覆盖；详情页直接复用该 `OrbitCamera`。

`raiden-app` 单库为 **148 passed / 2 ignored**（150 个用例，忽略的是需要真实声卡的
语音延迟用例）。

## 2. 静态检查与依赖策略

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo deny --all-features check
cargo machete
```

- `fmt`：通过；
- `clippy`：通过，零警告；
- `deny`：`advisories ok, bans ok, licenses ok, sources ok`（保留既有的 SPDX /
  duplicate / yanked 提示，与本票无关）；
- `machete`：`didn't find any unused dependencies`；
- ohmyrust audit 仍为 CI 的可选诊断项；报告里的两个 `PROD_UNWRAP` 位于 #31 之前就存在的
  `avatar/demo.rs` 与 `raiden-exercise` 注册表断言，不是本票新增。

## 3. GUI 短冒烟（≤ 20 秒）

预置一个已确认安全条款的本地会话，避开 owner 的鼠标键盘与摄像头；只启动窗口并限时退出。

```powershell
$dir = Join-Path $env:TEMP 'raiden-smoke-31'
$app = Join-Path $dir 'raiden-health'
New-Item -ItemType Directory -Force -Path $app | Out-Null
Set-Content -Path (Join-Path $app 'session.json') -Encoding utf8 -Value '{"version":2,"safety":{"acknowledged":true,"policy_version":1,"acknowledged_version":1},"training":{"sets":3,"target_reps":10,"rest_seconds":60,"demo_mode":"full"}}'
$env:APPDATA = $dir
$env:RUST_LOG = 'raiden_app=info,info'

# 动作清单页
$env:RAIDEN_START_SCREEN = 'plan'
.\target\debug\raiden-health.exe   # 约 7 秒后由脚本结束

# 3D 详情页
$env:RAIDEN_START_SCREEN = 'detail'
.\target\debug\raiden-health.exe   # 约 9 秒后由脚本结束
```

结果：

- 两次启动均未 panic，进程在限时内持续运行；
- 详情页日志出现「示范角色骨骼已就绪：已绑定 17 个关节」，说明详情页确实复用了
  #29 的示范角色、骨骼绑定与深蹲动画；
- 中文无乱码（控制台重定向的编码问题除外，窗口由系统字体渲染）；
- 冒烟没有点击按钮、没有操作 owner 的鼠标键盘、没有打开摄像头。

## 4. 人工验收清单（owner 可选）

1. `RAIDEN_START_SCREEN=plan` 启动：默认停在「动作清单」；五张卡片都有肌群、器械、
   推荐机位、单次预计时长与累计完成次数；只有深蹲卡可点，其余显示「尚未提供」。
2. 完成一次深蹲练习后重新打开清单：深蹲的累计完成次数加一；无识别伴练记录也算。
3. 点开深蹲：左侧角色循环演练；拖动旋转、滚轮缩放；正面 / 侧面 / 前斜 45° 与复位
   立即生效；暂停冻结、0.75x 变慢、回到 1x 恢复。
4. 右侧读到动作要点、温和注意点、推荐站位，以及「本动作不评估的项目」中的
   「躯干后仰」「侧面膝踝角度」。
5. 点「仅观看示范」仍停留在详情；点「直接开始单次训练」进入示范 / 站位，跟练页显示
   详情页所选的组数、目标次数与组间休息。
6. 返回动作清单后再次进入详情，参数回到当前训练默认值（详情参数只消费一次）。

## 已知边界

- 动作清单的累计次数来自本地历史线性汇总；#32/#33 引入分页后可统一优化。
- 详情页右栏为长文阅读区，滚轮同时会触发 3D 缩放；这是共用 `OrbitCamera` 的已知
  交互取舍，不影响功能验收。
- 四张未开放卡片只有元数据与文案，没有 3D 示范与分析器；由 #40–#43 逐个点亮。
