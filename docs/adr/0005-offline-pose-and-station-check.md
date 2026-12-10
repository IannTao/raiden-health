---
status: accepted
date: 2026-12-07
---

# MVP-4 离线姿态管线：RTMPose-s + ORT 动态运行时、可注入 CameraSource 与纯逻辑站位自检

MVP-4 要在完全断网的 Windows 桌面上，从 USB/内置摄像头采集画面，在后台线程完成 COCO-17 人体姿态推理，并用一套不依赖 Bevy/摄像头的纯逻辑完成站位自检。本 ADR 记录模型授权、核实过的 API、线程/背压设计、自检阈值与降级路径。实现分为 `raiden-pose`（纯规则）和 `raiden-app::pose`（Windows 摄像头 + ONNX Runtime 接线）。

## 核实过的当前 API（2026-12-07）

不是凭记忆写接口。以下结论来自 crates.io 当前版本、crate 源码与本机真实构建/运行：

### `nokhwa 0.10.11`（crates.io 最新）

- Windows 后端由 `nokhwa-bindings-windows 0.4.6` 提供（MSMF）；启用 `input-msmf` feature。`nokhwa` 依赖的 `nokhwa-core` 实际版本为 `0.1.9`，不是 0.10.x。
- 枚举：`nokhwa::query(ApiBackend::Auto) -> Result<Vec<CameraInfo>, NokhwaError>`；空列表表示无摄像头。
- 打开：`RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate)`，`Camera::new(index, requested)`，再显式 `camera.open_stream()`。README 示例省略 `open_stream`，但当前 `Camera::frame()` 仍要求流已打开。
- 取帧：`camera.frame() -> Result<Buffer, NokhwaError>`；`buffer.decode_image::<RgbFormat>()` 返回 `ImageBuffer<Rgb<u8>, Vec<u8>>`；`image.dimensions()` 与 `into_raw()` 得到 RGB8。
- 错误只有 `NokhwaError` 变体，没有独立的 `PermissionDenied`。Windows 隐私开关关闭时通常表现为 `OpenDeviceError`/`InitializeError` 且消息含 `access is denied`、`0x80070005` 或 `privacy`；因此应用层按错误文本分类为 `CameraError::PermissionDenied`，其余打开失败归 `OpenFailed`，流中断归 `Disconnected`，`0x800700aa`/busy 归 `DeviceBusy`。
- `Camera` 内部持有 `Box<dyn CaptureBackendTrait>`，不是 `Send`。因此 `CameraSource` trait 不要求 `Send`，生产源在采集线程内部创建、使用和销毁；只有消息/最新帧跨线程。
- macOS 才需要 `nokhwa_initialize` 权限回调；Windows 不调用。

### `ort 2.0.0-rc.15`（crates.io 最新）

- 当前 API 以 `Environment` 为中心：`ort::init_from(dylib_path) -> EnvironmentBuilder`，`EnvironmentBuilder::with_name(..).build() -> Result<Environment>`，`Session::builder(&environment)`。
- `SessionBuilder::with_intra_threads(2)` 的错误类型带 builder 泛型，不能直接和 `commit_from_file` 用 `and_then` 串联；应逐步 `?`。
- `Tensor::from_array(([1usize, 3, 256, 192], Vec<f32>))`，`session.run(ort::inputs!["input" => tensor])`。
- 输出：`outputs["simcc_x"].try_extract_tensor::<f32>() -> Result<(&Shape, &[f32])>`；不启用 `ndarray` feature 也能读取原始切片。
- `ort` 的 `download-binaries` **静态链接** ONNX Runtime。本应用同时链接 sherpa-onnx（其内部也静态链接另一份 ONNX Runtime）；两者在同一进程会符号冲突，真实运行时表现为 `onnxruntime::InferenceSession::Initialize ... TensorTypeBase::GetElementType is not implemented`。因此 MVP-4 改用 `load-dynamic`：`ort` 不链接运行时，启动时用 `ort::init_from` 加载随包分发的 `onnxruntime.dll`，与 sherpa 完全隔离。已验证加载内置 VITS + 摄像头/视频姿态推理同时工作。

## 模型选择与授权

| 候选 | 体积 | 输入/输出 | 授权 | 结论 |
| --- | ---: | --- | --- | --- |
| **RTMPose-s body7 256×192（采用）** | 20.89 MiB | 192×256 RGB，SimCC x/y | OpenMMLab MMPose，Apache-2.0 | 采用：官方 ONNX SDK 导出、单文件在 30 MiB 内、CPU 推理约 9–13 ms |
| RTMPose-m 256×192 | 约 50 MiB 压缩包 | 同上 | Apache-2.0 | 放弃：超过仓库 30 MiB 预算，精度对站姿判断过剩 |
| MoveNet SinglePose Thunder | 约 12 MiB | 192×192 热图 | Apache-2.0 | 备选：需另找可审计 ONNX 导出；RTMPose 官方导出更直接 |
| MediaPipe Pose / BlazePose | 约 6 MiB | 256×256 | Apache-2.0（代码）但资产许可链需逐个核实 | 放弃：ONNX 资产来源不统一 |

采用 **`rtmpose-s_simcc-body7_pt-body7_420e-256x192-acd4a1ef_20230504`**：

- 官方下载：`https://download.openmmlab.com/mmpose/v1/projects/rtmposev1/onnx_sdk/rtmpose-s_simcc-body7_pt-body7_420e-256x192-acd4a1ef_20230504.zip`
- 解压后的 `end2end.onnx` 直接提交为 `assets/pose/rtmpose-s_body7_256x192.onnx`，21,890,172 字节，SHA-256 `9AEB635B83F86AEA45CF45D85798F7EBA1A162DE8E0D721C44E54FE5EEBAF47D`。
- 模型卡、配置与权重由 OpenMMLab 以 Apache-2.0 发布；不使用任何游戏提取资产。来源、版本、逐文件校验见 `assets/LICENSE.md`。
- 输入名 `input`，形状 `[1,3,256,192]`，BGR、mean `[123.675,116.28,103.53]`、std `[58.395,57.12,57.375]`（MMPose RTMPose 预处理）。
- 输出 `simcc_x [1,17,384]`、`simcc_y [1,17,512]`；坐标 = `argmax / 2.0`，置信度 = 两轴最大响应的均值。解码器在 `raiden-pose::simcc`，不依赖 ONNX Runtime，可单测。
- 本模型是 top-down 单人姿态模型。MVP-4 的站位自检要求用户全身入框，因此直接把整帧 letterbox 到 192×256，不引入额外的人体检测器；这避免了第二个模型和额外授权/体积，也符合「画面里只有用户」的使用场景。多人入镜时以画面中最大/居中的人为准（模型本身只回归单组关键点），产品文案要求单人入镜。

### ONNX Runtime 运行时

- `assets/runtime/onnxruntime.dll`：Microsoft ONNX Runtime 1.31.0 `win-x64`，17,253,176 字节，SHA-256 `0C42DC4E278F0968FDF9EBF1B1E54A74C657A9942E70803E453C91993451CF4C`。
- 来源：NuGet `Microsoft.ML.OnnxRuntime 1.31.0` 的 `runtimes/win-x64/native/onnxruntime.dll`，MIT 许可。
- 直接提交以换取「构建后断网可跑」；不使用 Git LFS。`raiden-app::pose::engine::runtime_library_path` 依次查找 `RAIDEN_ORT_DYLIB`、程序同目录、`assets/runtime/`、仓库根目录，安装包需要把 DLL 放在程序目录或 `assets/runtime/`。

## 线程与背压

`raiden-app::pose::worker::PoseRuntime` 每次进入站位自检启动两个线程：

1. **采集线程**：在自身线程内创建 `CameraSource`，持续 `next_frame()`；把降采样 RGBA 预览发布到 `LatestSlot<Arc<PreviewFrame>>`，把原始帧发布到 `LatestSlot<VideoFrame>`。
2. **推理线程**：加载 ONNX 模型，循环 `frame_slot.take()`，推理后把 `Observation { timestamp, pose, station, fps, latency }` 发布到 `LatestSlot<Observation>`。

两个 `LatestSlot` 都是容量 1 的「后写覆盖」槽：推理落后时旧帧被替换而不是排队，主线程每帧 `take()` 最新值。没有任何无界通道；主线程不做图像解码、推理或阻塞等待。摄像头初始化、模型加载和所有错误都在工作线程内发生，失败只更新状态，不 panic、不退出应用。

`StationCheck` 在推理线程内、使用**帧时间戳**更新，因此主渲染线程卡顿不会漏掉 1.5 秒计时；录制视频的 33 ms 时间戳与实时摄像头走同一条逻辑。

## 站位自检（纯逻辑）

`raiden-pose::station::StationCheck` 不依赖 Bevy、摄像头或系统时间：

- 必需关键点：左右肩、左右髋、左右膝、左右踝（8 个）。`visibility_threshold = 0.30`（MMPose 的常用关键点阈值；真实测试中人物关键点 0.78–0.97，空画面约 0.0–0.18）。
- 全框：所有必需点在 `[0.02, 0.98]` 内。
- 站立顺序：肩中点 → 髋 → 膝 → 踝的 y 单调递增（容差 0.05），排除坐姿/弯腰。
- 距离：肩中点到踝中点的归一化高度 ≥ 0.45，避免全身过小。
- 视角：用肩宽 / 肩踝身高估计偏航角。正面成人该比例约 0.30；`yaw = acos(ratio / 0.30)`，接受 0°–45°，超过 45° 判为侧身。该启发式不追求 3D 精度，只用于拒绝完全侧身；文案引导「正面或前斜 30°–45°」。
- 计时：首个合格帧记录起始时间戳；`timestamp - start >= 1500 ms` 解锁。任一帧缺失/低置信/出框/顺序错误/过远/侧身 → 立即清空起始时间并回到等待，必须重新连续满 1.5 秒。恰好 1.5 秒解锁、1.4 秒不解锁、中途丢 1 帧重置、缺膝/踝不计数均有单测（`crates/raiden-pose/tests/station.rs`）。

### V1 #26：镜像、参考框与取消倒数后的重新累计

阈值与判定规则不变；只增加三个界面/管线能力：

- **默认左右镜像**：`PoseRuntime::set_mirror(true)` 在采集线程的降采样同一趟里翻转 x，并在发布观察前把关键点 `x → 1 - x`。站位自检仍在未镜像坐标上运行（阈值、边距、身高、yaw 都是左右对称或只依赖宽度，因此结论一致），界面上的预览与关键点则始终对齐。设置来源是 `session.json` 的 `camera.mirror`，默认 `true`；开关 UI 属 #34。
- **半透明人形参考框**：站位页在预览上叠加头部、躯干、双臂、双腿的轮廓；未入框为暖色、`Holding/Ready` 后变为强调色。它只是可视参考，不参与判定，也不改变 8 点、0.45 身高、1.5 秒等阈值。
- **重新累计**：`PoseRuntime::reset_station()` 通过原子标志让推理线程对 `StationCheck` 调用 `reset()`，并清掉主线程最近一帧快照。取消 3 秒倒数（`Space` / 出框）后调用它，因此即使人没有离开画面，也必须重新连续满 1.5 秒才能再次解锁。对应测试在 `crates/raiden-pose/tests/station.rs`。

## 降级路径

`CameraError` 有 `NoCamera`、`PermissionDenied`、`DeviceBusy`、`Disconnected`、`OpenFailed`、`UnsupportedPlatform`、`VideoFile`、`EndOfStream`。前五类带上中文 `message_zh` 与 `guidance_zh`，其中权限被拒明确指向：

> Windows「设置 → 隐私和安全性 → 摄像头」，开启「摄像头访问」和「让桌面应用访问你的摄像头」

站位自检界面显示原因与指引；「开始跟练」保持 `InteractionDisabled`，观察者再次检查 `is_unlocked()`，无法绕过。3D 开场示范与中文配音不依赖摄像头，仍可从该界面重新观看；返回首页也正常。`RAIDEN_CAMERA_SOURCE=fault:no-camera` / `fault:permission-denied` 可在有摄像头的开发机上复现整条降级路径。

## 基准视频

`VideoFileCameraSource` 支持：

- `.y4m`（YUV4MPEG2，4:2:0/4:2:2/4:4:4；`ffmpeg -i clip.mp4 clip.y4m` 生成）；
- JSON 帧清单 `{ "frames": [{"path":"frame.png","timestamp_ms":0}, ...] }`；
- 目录下的 `frame_*.png/jpg` 序列，按名称排序，`fps.txt` 指定帧率。

时间戳来自文件/清单，不以解码速度为准；`open_realtime` 按时间戳配速，循环时偏移时间戳保持单调。验收夹具 `benchmarks/videos/person-front-360.jpg` + `person-front.frames.json`（90 帧 30 FPS，共 52 KB JPEG）来自 Library of Congress 公共领域肖像，用于 `crates/raiden-app/tests/video_replay.rs`：无需摄像头即可断言 90 个时间戳、8/8 关键点稳定、1.5 秒后解锁。

## Consequences

- 模型与运行时直接提交，仓库增加约 38 MB；无 Git LFS。若后续要压缩安装包，可把运行时 DLL 移到安装器资源，模型仍可直接提交。
- 单文件 20.89 MiB，低于 30 MiB 无 LFS 预算；RTMPose-s CPU 推理在开发机 debug 构建约 9–13 ms（约 75–110 FPS），远超 15 FPS 验收线。
- 没有人体检测器，画面中有多人时不区分身份；产品要求单人入镜。后续 MVP-5 若需要多目标，应新增检测器并重新评估授权与体积。
- 偏航角是肩宽/身高启发式，不能处理严重透视、镜头侧装或宽肩/窄肩个体差异；文案始终给出「正面或前斜 30°–45°」的可执行引导，判定失败时不会解锁。
- 运行时通过 `load-dynamic` 隔离 sherpa-onnx 的另一份 ONNX Runtime；安装包必须携带 `onnxruntime.dll`，缺失时姿态模型显示不可用但示范与语音仍工作。
- 本期只做到「解锁开始跟练」；跟练中的计数、实时轻提示与组后总结属于 MVP-5/6。
