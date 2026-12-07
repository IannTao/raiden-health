# MVP-5 开发机验证记录（2026-12-07）

环境：Windows 11 Pro 26300、Intel i5-13600KF、NVIDIA RTX 4090（仅用于 UI，姿态推理走
CPU）。以下命令均在仓库根目录执行，使用 debug 构建。跟练计数不需要真摄像头：通过
`RAIDEN_CAMERA_SOURCE=video:<清单>` 回放基准，走与实时摄像头相同的
`VideoFileCameraSource → PoseEngine → SquatAnalyzer` 路径。

## 1. 确定性分析器单元测试

```powershell
cargo test -p raiden-squat
```

结果：12 个集成测试全部通过，覆盖：

- 正常 10 次自动结组，达到目标后再喂入不再计数；
- 最深仅 20% 的浅蹲尝试不计；35% 的浅蹲仍计但归入「略浅」；
- 3 次内扣 → 总结内扣倾向 3 次；
- 8 次下放 0.8 秒 → 下放偏快 8 次；
- 丢帧 2.1 秒恰好暂停 1 次 + 1 条引导，暂停前未完成 rep 丢弃；
- 丢帧 1.9 秒不暂停；单帧丢失不破坏 rep；6 秒丢失仍只 1 条引导；
- 手动提前结组保留已有次数；目标 8–12 钳制；同一序列重复运行事件完全一致。

## 2. 5 段基准视频自动化验收

```powershell
cargo test -p raiden-app --test squat_benchmarks -- --nocapture
```

结果（2026-12-07）：

```text
benchmark=standard  reps=10 pauses=0 depth=sufficient valgus=stable   tempo=steady
benchmark=shallow   reps=10 pauses=0 depth=shallow    valgus=stable   tempo=steady
benchmark=fast      reps=10 pauses=0 depth=sufficient valgus=stable   tempo=fast
benchmark=valgus    reps=10 pauses=0 depth=sufficient valgus=tendency tempo=steady
benchmark=occlusion reps=10 pauses=1 depth=sufficient valgus=stable   tempo=steady
direction agreement 15/15 = 100.0%
```

- 有效次数误差：5 段均为 **0 次**（要求 ≤ ±1）；
- 遮挡：恰好 **1 次暂停 + 1 次恢复**，无多计；
- 三项建议方向：**15/15 = 100%** 与人工标注一致（要求 ≥ 80%）；
- 三条建议均通过禁用词检查（不含「标准 / 错误 / 不达标」或医疗措辞）。

测试逐帧打开真实 `VideoFileCameraSource` 清单，断言时间戳严格递增且帧数一致，
总计约 4,000 帧；debug 构建约 60 秒。

## 3. 完整模型路径复核（可选）

```powershell
cargo test -p raiden-app --test squat_benchmarks -- --ignored --nocapture
```

该测试把每段基准的 JPEG 帧重新送入 bundled RTMPose-s，再喂给同一个分析器。
`#[ignore]` 是为了避免每次 CI 都重复约 4,000 帧推理；本地/独立 job 可按需运行。
本次开发机结果：5 段全部 10 次、遮挡 1 次暂停；`live direction agreement
15/15 = 100.0%`；debug 构建约 97 秒。

## 4. 静态检查

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

结果：三条全部通过；`cargo test` 的全部 test result 均为 ok（1 个 `#[ignore]` 的完整
模型复核按需运行），`cargo clippy --all-targets -- -D warnings` 与
`cargo fmt --all -- --check` 无告警。

## 5. GUI 集中核对（一次）

为了不打扰 owner，默认无窗口验证；全部代码完成后只做一次 GUI 核对，约 30 秒内关闭。
用 `fast` 基准快速到达自动结组：

```powershell
$env:RAIDEN_CAMERA_SOURCE = "video:benchmarks/squat/fast.frames.json"
$env:RAIDEN_START_SCREEN = "workout"
cargo run -p raiden-app
```

核对点：

- 跟练页显示「有效次数 / 目标次数」、进度条、推理 FPS 与下蹲幅度；
- 计数从 0 递增，达到 10 次自动结组；
- 结组页显示下蹲深度、膝盖方向、下 / 上节奏三条温和建议；
- 「再练一组」清零并重新开始；「返回首页」正常退出跟练；
- 无「标准 / 错误 / 不达标」或医疗措辞，无面板/中文乱码，应用不崩溃。

本次结果：窗口创建、基准视频采集线程、离线姿态模型和语音模型均正常启动，
运行约 30 秒无 panic 后关闭。开发机桌面当时被其他应用占用，未提交窗口截图；
布局与文案由同一套 Bevy UI 代码和 12 个分析器单测 + 5 段基准门禁覆盖。

## 遗留风险

- 计数与内扣判断是 2D 关键点启发式；严重透视、宽松衣物、多人入镜、完全侧身会
  降低可靠性。产品文案始终要求单人、正面或前斜 30°–45°。
- 遮挡超过 2 秒会丢弃遮挡前未完成的 rep；这是保守取舍，避免把不完整动作算成一次。
- `valgus` 基准是真实公共领域帧的合成内收变体，不是另一段真人内扣录像；人工标注
  与合成方式见 `benchmarks/squat/README.md`。
- 本期只做单组；组间休息、多组状态机、实时语音轻提示属于 MVP-6。
