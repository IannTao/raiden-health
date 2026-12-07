# MVP-6 开发机验证记录（2026-12-07）

环境：Windows 11 Pro 26300、Intel i5-13600KF、NVIDIA RTX 4090（UI 用；姿态推理走
CPU）、Rust stable / Bevy 0.20.1。以下命令均在仓库根目录执行，debug 构建。
GUI 核对只做短时集中运行，使用 `RAIDEN_CAMERA_SOURCE=video:<文件>` 回放基准，
不占用真摄像头。

## 1. 实时轻提示仲裁（无窗口）

```powershell
cargo test -p raiden-cue -- --nocapture
```

结果：**14 个测试全部通过**（3 个单元 + 11 个集成），覆盖：

- 同帧 2–4 个问题的优先级；四类问题与全部两两组合都严格按
  `全身失框 > 下放过快 > 膝盖内扣 > 深度不足` 裁决；
- 连续 60 帧都有问题：只在第一帧显示 1 条，其余全部 `CueVisible`；
- 同一周期 60 秒后仍拒绝；不同周期 4.999 秒返回 `CoolingDown { 1 ms }`，
  5.000 秒允许；
- 静音时仍显示但 `speak=false`，不重置周期和冷却；解除静音后到冷却点才重新播报；
- 2,000 帧高密度合成序列不变量：相邻 Show ≥ 5 秒、每个 cycle 最多 1 条、
  显示中不 Show、显示的问题确实在本帧集合中；
- 时间戳倒退重置时间线；显示时长恰好在 4 秒边界消失。

## 2. 休息倒计时（无窗口）

```powershell
cargo test -p raiden-domain -- --nocapture
```

`RestTimer` 新增 7 个测试，覆盖默认 60 秒、0/30/200 秒输入钳制到 60–90、
tick 到 0 后不再变负、+15 秒叠加三次、提前开始立即结束、暂停时 tick 完全不改变
剩余值、剩余秒数向 UI 向上取整。`raiden-domain` 总计 **20 个测试全部通过**。

## 3. 分析器 Attempt 与暂停恢复

```powershell
cargo test -p raiden-squat -- --nocapture
```

**16 个集成测试全部通过**。新增：

- 每个完成周期先发 `Attempt` 再发对应的 `Rep`；
- 浅蹲尝试也发 `Attempt(counted=false, depth_insufficient=true)`；
- 下放过快 / 膝盖内扣按周期标记；
- `interrupt()` 保留已计次数与尝试计数，丢弃半程；恢复后能正常完成下一次。

原有 10 次自动结组、2.1 秒暂停、1.9 秒不暂停、遮挡确定性等仍全部通过。

## 4. 三组闭环、暂停/结束与提示映射

```powershell
cargo test -p raiden-app --lib -- --nocapture
```

结果：**36 passed / 2 ignored**。新增覆盖：

- 三组闭环：第 1/2 组结束进入休息、`tick_rest` 归零进入下一组、第 3 组完成；
- `+15` 叠加与提前开始；休息暂停时不走表；
- 暂停冻结计数、恢复丢弃半程；结束阻止后续帧/结组；
- `Attempt` 标记映射为最高优先级提示；全身失框 500 ms 后只产生一条 Critical 提示；
- 静音保留视觉提示但不产生待播语音；暂停清空可见提示；
- `Space` → 暂停、`Esc` → 结束的键盘映射（`Esc` 优先）。

## 5. 5 段基准视频回归

```powershell
cargo test -p raiden-app --test squat_benchmarks -- --nocapture
```

结果与 MVP-5 一致：5 段均 10 次有效次数（误差 0），遮挡恰好 1 次暂停 + 1 次恢复，
15/15 个方向项与人工标注一致。`SquatEvent::Attempt` 的加入没有改变计数/结组语义。

## 6. 语音同步与端到端延迟

测量口径：`WorkoutState` 产生 `PendingLiveCue` 时记录 `Instant`，神经网络语音在
`WorkerEvent::Clip` 到达、创建 Bevy 音频实体前后记录第二个 `Instant`；系统语音在
同步 `speak` 开始时记录。仲裁与计时本身不使用 `Instant`，它只用于观测日志。

```powershell
cargo test -p raiden-app live_cue_audio_ready_latency_is_below_500ms -- --ignored --nocapture
```

实测（2026-12-07，bundled VITS 8 kHz，debug）：

```text
live cue detected -> clip ready: 153.2951ms
```

GUI 回放 `fast` 基准时日志记录到的三次检测 → 播报开始：

```text
实时提示端到端延迟：下放过快 检测到播报开始 176.1 ms
实时提示端到端延迟：下放过快 检测到播报开始 12.7 ms
实时提示端到端延迟：下放过快 检测到播报开始 2.0 ms
```

首条包含模型冷启动后的首次合成，176 ms；后续命中缓存/热路径为 2–13 ms。
均低于 500 ms 预算。GUI 指标行也会显示最近一次延迟。

## 7. 静态检查

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

结果：三条全部通过；`cargo test` 所有 test result 均为 `ok`（2 个 `#[ignore]` 的
真实语音/完整模型入口按需运行）。CI 结果见 PR 检查项。

## 8. GUI 集中核对（短时、一次）

回放 `fast` 基准（`RAIDEN_START_SCREEN=workout`），运行约 40 秒后关闭：

- 窗口创建、中文界面、摄像头/姿态/语音模型均正常启动，无 panic；
- 跟练页从第 1 / 3 组开始，计数递增，约 23 秒完成 10 次；日志显示
  `第 1 组结束：10 次（TargetReached）`、`进入组间休息：… 倒计时 60 秒`；
- 实时轻提示在跟练中最多一条，日志记录了检测 → 播报开始延迟；静音按钮正常；
- 焦点自动化发送 `Space` / `Space` / `Esc`：日志分别出现
  `训练已暂停：计次、倒计时与语音立即停止`、
  `训练继续：… 不补算暂停期间动作`、`训练已结束：… 立即停止`，随后回到首页；
- 未提交窗口截图：owner 要求自测尽量不打扰，且布局/文案由同一套 Bevy UI 代码与
  单元测试覆盖。

未在 GUI 中等待完整 60 秒休息结束，也未用鼠标逐一点击「+15 秒 / 提前开始下一组」：
这两个按钮只调用 `extend_rest` / `skip_rest`，其边界已由 `raiden-domain` 与
`raiden-app` 单测覆盖；休息归零 → 站位准备的状态转换同样由单测覆盖。实际鼠标按钮与
键盘共享同一个 `interrupt_training` 入口。

## 遗留风险

- 实时轻提示（下放过快 / 内扣 / 深度）在周期结束时给出，不是最低点当下的 overlay；
  这是复用确定性 `Attempt` 事件的取舍。全身失框仍按帧检测（500 ms 确认）。
- 静音只关闭语音，文字提示仍显示；如果产品要求静音时连文字也隐藏，需要新增一个
  显示条件，仲裁器本身不用改。
- 2D 关键点仍是启发式；严重透视、宽松衣物、多人入镜、完全侧身会降低提示准确性。
- 第 3 组后的详细结束页、最近 30 条历史与趋势属于 MVP-7，本期只做“3 组训练完成”
  面板与会话内总结。
- 休息倒计时使用 Bevy 帧 delta；应用被系统挂起时不会补齐挂起期间的秒数，这是有意的
  “不走表”行为（与暂停一致）。
