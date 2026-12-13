# #42 站姿哑铃推举：验收记录

日期：2026-12-13
分支：`IannTao/issue-42`
环境：Windows 11、NVIDIA RTX 4090、debug 构建

## 素材姿态确认

- 任务候选 `Muscle Strengthening at Home - Overhead Press.webm`（CDC
  *Growing Stronger*，公共领域）在 3、8、13、18、23、28、33、37 秒抽帧，示范者
  全程坐在椅子上，是**坐姿**推举，按任务要求未采用。
- Wikimedia Commons 的 CDC 物理活动系列与 DVIDS 继续检索后，采用的真实素材是
  DVIDS `Barbell Standing Press`（Capt. Matthew Holfinger，USMC TECOM，
  2018-08-08，Quantico；VIRIN `181113-M-JT909-012`，PUBLIC DOMAIN）。
  抽帧确认是**站姿**、正面、单人、连续多次的严格推举。
- DVIDS 的 `Dumbbell Shoulder Press` 是坐姿，`Kneeling Overhead Press` 是跪姿，
  `Dumbbell Lunge to Overhead Press` 是弓步接推举，均不适合作为站姿推举主素材。
- 限制：真实素材使用杠铃而非一对哑铃；分析器只观察双肩、双肘、双腕的几何量，
  因此同一动作行程与三项指标仍成立。该限制已写入
  `benchmarks/shoulder_press/README.md` 与 `assets/LICENSE.md`。

## 无窗口、无摄像头验证

```text
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

- `cargo clippy` 通过，无 warning。
- `cargo test --workspace` 全绿；`raiden-app` 库测试 353 passed / 2 ignored，
  `shoulder_press_benchmarks` 2 passed，其余 crate 与集成测试通过。
- 新增分析器单测：完整行程计 1 次、浅推只尝试不计数、左右不等触发对称度、
  压缩节奏触发节奏项、丢帧 >2 秒只暂停一次并恢复、目标 8–12 钳制并在达标时
  结束本组、重复运行 summary 完全一致、文案措辞门禁。
- 新增基准验收：`standard` 3 次、`shallow` 0 次、`asym` 3 次、`fast` 3 次、
  `occlusion` 2 次 + 1 次暂停/恢复；5 段 × 3 项 = **15/15（100%）** 方向与人工
  标注一致；有效次数误差 0；同输入重复运行完全一致。
- 新增端到端测试：把 `standard.keypoints.json` 逐帧喂进 `WorkoutState`，从
  开场示范 → 站位 → 跟练计数到手动结束本组，得到 3 次有效次数与三项指标。

## GUI 冒烟（15 秒，未操作鼠标键盘，未占用真实摄像头）

预置 `APPDATA=<temp>\raiden-smoke-42`，设置：

```text
RAIDEN_CAMERA_SOURCE=video:<repo>\benchmarks\shoulder_press\standard.frames.json
```

直接运行 `target\debug\raiden-health.exe`，15 秒后由脚本结束进程。日志显示
窗口创建成功、离线 VITS 模型加载完成、进入 SafetyGate（本次临时 APPDATA 是
首次启动），无 panic、无错误退出。按任务边界，本票不再做更多 GUI 交互验收。
