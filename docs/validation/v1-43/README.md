# #43 哑铃反向箭步蹲：验收记录

日期：2026-12-13
分支：`IannTao/issue-43`
环境：Windows 11、NVIDIA RTX 4090、debug 构建

## 素材姿态确认

- 任务首选的 DVIDS `Stationary Reverse Lunge`
  （<https://www.dvidshub.net/video/551833/stationary-reverse-lunge>）页面标注
  **PUBLIC DOMAIN**。页面的「Download」按钮需要账号，但 `<video>` 标签里的
  1024×576 直链可以直接下载，本票用的就是这条直链：
  `https://d34w7g4gy10iej.cloudfront.net/video/1709/DOD_104849830/DOD_104849830-1024x576-1769k.mp4`
  （SHA-256 `FB564598F5184E4539B893CA0FFD516C0B731148296603DCA79A70FA86F7F830`）。
- 抽帧确认：示范者从站姿向**后**撤步、前腿弯曲下蹲再站起，**侧面/前斜**视角、
  全身入镜，11.8 秒里有 3 次完整往复（左右腿交替）。符合任务的判断标准，没有
  采用任何 CC BY-SA 素材。
- 关键点抽检：`standard.keypoints.json` 里髋部高度轨迹单调下降再上升，三次最低点
  的髋部下沉为 1.10 / 0.92 / 1.11 个站立大腿高度，与画面一致；第二、三次之间
  后腿在画面里与前腿交叉，那几帧腿部关键点最不稳定，已写入基准 README 的
  「已知局限」。

## 无窗口、无摄像头验证

```text
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

- `cargo clippy` 通过，无 warning。
- `cargo test --workspace` 全绿；`raiden-app` 库测试 357 passed / 2 ignored，
  `reverse_lunge_benchmarks` 2 passed，其余 crate 与集成测试通过。
- 新增分析器单测：完整行程计 1 次、浅行程只尝试不计数、原地深蹲（没有后撤腿）
  不计数、前膝向内漂移触发内扣项、压缩节奏触发节奏项、丢帧 >2 秒只暂停一次并
  恢复、目标 8–12 钳制并在达标时结束本组、重复运行 summary 完全一致、文案措辞
  门禁。
- 新增基准验收：`standard` 3 次、`shallow` 3 次、`valgus` 3 次、`fast` 3 次、
  `occlusion` 2 次 + 1 次暂停/恢复；5 段 × 3 项 = **15/15（100%）** 方向与人工
  标注一致；`standard` 有效次数误差 0；同输入重复运行完全一致。
- 新增端到端测试：把 `benchmarks/reverse_lunge/standard.keypoints.json` 逐帧
  喂进 `WorkoutState`，从开场示范 → 站位 → 跟练计数到手动结束本组，得到 3 次
  有效次数与三项指标（前腿深度 100%、前膝内扣 0%、节奏偏快 0%）。
- 新增 3D 示范几何测试：用占位角色的骨骼长度（大腿 0.42 m、小腿 0.40 m、髋部
  1.0 m）做正向运动学，确认下蹲到最低点时前脚踝与后脚踝都停在站立高度附近
  （±3 cm），髋部下沉 0.22 m 比深蹲浅。

## GUI 冒烟（16 秒，未操作鼠标键盘，未占用真实摄像头）

预置 `APPDATA=<temp>\raiden-smoke-43`，设置：

```text
RAIDEN_CAMERA_SOURCE=video:<repo>\benchmarks\reverse_lunge\standard.frames.json
```

直接运行 `target\debug\raiden-health.exe`，16 秒后由脚本结束进程。日志显示
窗口创建成功、GPU 适配器识别正常、离线 VITS 模型加载完成、进入 SafetyGate
（本次临时 APPDATA 是首次启动），无 panic、无错误退出。按任务边界，本票不再做
更多 GUI 交互验收。
