# MVP-4 开发机验证记录（2026-12-07）

环境：Windows 11 Pro 26300、Intel i5-13600KF、NVIDIA RTX 4090（仅用于 UI，姿态推理走 CPU）、
HIK 1080P USB 摄像头（`USB\VID_2BDF&PID_0280`）。以下都是 debug 构建，命令在仓库根目录执行。

## 1. 真实 USB 摄像头采集 + 离线姿态推理

```powershell
cargo run -p raiden-app --example pose_probe -- --frames 120 --save-dir target/pose-probe-real
```

观察：

- 摄像头成功打开：`HIK 1080P Camera`，1920×1080 采集；
- 120 帧全部完成采集与 ONNX 推理，无 panic；
- **平均推理 110.4 FPS，mean 9.1 ms，P95 10.0 ms**（远高于 15 FPS 验收线）；
- 开发机摄像头固定在隔板前，画面里没有人，因此自检保持
  `Waiting(MissingKeypoints(...))`、未解锁——这是正确的拒绝行为；
- 主线程同时运行 Bevy UI（站位页截图见下），采集/推理均在 `raiden-camera` /
  `raiden-pose` 后台线程，主线程只读取最新预览/观测。

原始探针输出：`real-camera-probe.log`（相机名在管道重定向时出现一处编码乱码，数值与
其他日志行不受影响）。

## 2. 相同管线的自检解锁（基准视频回放）

真实摄像头面前无人，因此用同一套 `CameraSource → PoseEngine → StationCheck`
管线回放公共领域全身肖像夹具，验证 1.5 秒解锁：

```powershell
cargo test -p raiden-app --test video_replay -- --nocapture
cargo run -p raiden-app --example pose_probe -- --source video:benchmarks/videos/person-front.frames.json --frames 60 --save-dir target/pose-probe
```

结果：

- `video_replay` 通过：90 个文件时间戳精确为 0/33/66… ms，8/8 关键点连续稳定，
  第 46 帧（1518 ms）解锁；
- 探针 `UNLOCKED at t=1.518s`，`final_state=ready yaw=0.0`，
  mean 10.5 ms / P95 12.1 ms；
- 应用站位页截图：`station-unlocked.png`（预览、8 个绿色关键点、进度条、
  `采集 30.8 FPS · 推理 30.7 FPS · 可见关键点 8/8`、「开始跟练」已解锁）。

## 3. 无摄像头降级

```powershell
$env:RAIDEN_CAMERA_SOURCE = "fault:no-camera"
$env:RAIDEN_START_SCREEN = "station"
cargo run -p raiden-app
```

截图 `station-no-camera.png`：显示「摄像头不可用：未检测到摄像头」与设备管理器指引；
「开始跟练」保持禁用；「重试摄像头」「重新观看开场示范」「返回首页」可用。

同一故障下进入 3D 开场示范（`RAIDEN_START_SCREEN=demo`）：`degraded-demo.png` 显示
示范正常播放、FPS 109、状态「离线语音 · 神经网络 8000 Hz」，说明无摄像头不影响
示范与中文配音，应用不闪退。

## 4. 拒权降级

```powershell
$env:RAIDEN_CAMERA_SOURCE = "fault:permission-denied"
$env:RAIDEN_START_SCREEN = "station"
cargo run -p raiden-app
```

截图 `station-permission-denied.png`：显示「摄像头不可用：摄像头权限被拒绝」，并给出
Windows「设置 → 隐私和安全性 → 摄像头」中开启「摄像头访问」与「让桌面应用访问你的
摄像头」的完整指引；跟练入口禁用。

## 5. 自动化与静态检查

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

全部通过；`cargo test` 包含无需摄像头的 `video_replay` 端到端验收。

## 遗留说明

本机摄像头视野内没有真人，因此没有在**真实摄像头**前完成一次真人解锁；解锁由完全相同的
采集/推理/自检管线的确定性视频回放验证（`video_replay` 与截图）。如果验收要求真人站到
该固定摄像头前，需要在现场补一次，代码路径无需改动。
