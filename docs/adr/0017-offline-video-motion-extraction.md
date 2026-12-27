---
status: accepted
date: 2026-12-26
---

# 0017 - 离线视频抽帧（Windows Media Foundation）与 RTMPose3D ONNX 3D 姿态提取

## 背景

「视频动作解析」系列 3/6（#98）需要把本地视频中显式 `[start_sec, end_sec]`
区间转成目标帧率（默认 30 FPS）的 RGB 帧，再经 Apache-2.0 **RTMPose3D**
ONNX 模型推理出每帧 3D 关节点，最后接入 #96 的 `raiden-motion`
滤波、单周期切分、骨骼求解与 `.rmotion` 输出。运行期必须完全离线、零 Python
运行时、运行期零外网请求，且不能打包大型 `ffmpeg` 二进制。

## 决策

### 1. 独立 crate `raiden-motion-extract`

新增 `crates/raiden-motion-extract`，包含：

- `wmf.rs`：Windows Media Foundation `IMFSourceReader` 抽帧（系统自带）；
- `video.rs`：`RawVideoReader` 抽象、区间调度与目标帧率最近邻重采样；
- `pose3d_engine.rs`：RTMW3D-X ONNX 推理、SimCC-3D 解码与规范人形坐标映射；
- `tracker.rs`：单人主目标选择（面积 + 画面中心 + 跨帧平滑跟踪）；
- `worker.rs`：`crossbeam_channel` 非阻塞后台解析 Worker；
- `model.rs`：离线模型路径解析/体积校验（复用 `raiden-voice` 约定）；
- `error.rs`：统一中文错误与可执行指引。

共享 ONNX Runtime 进程环境（`ort_runtime.rs`）同时供
`raiden-app::pose::engine` 复用，避免 `ort` 在进程内只允许一个
`Environment` 的限制。

### 2. Windows Media Foundation 抽帧

- `MFCreateSourceReaderFromURL` 打开本地 `.mp4`/`.mov` 等文件，读取
  `MF_PD_DURATION`、`MF_MT_FRAME_SIZE`、`MF_MT_FRAME_RATE`；
- 输出请求为 `MFVideoFormat_RGB32`，兼容系统已安装的解码器；无法解码的封装/
  编码返回中文提示建议转为 H.264 MP4；
- `SetCurrentPosition` 精确 seek 到切片起点，`Resampler` 按目标帧率以最近邻
  重采样，并在目标时刻落入相邻源帧之间时对两帧 RGB 做线性时间混合（如
  25→30 FPS），避免冻结重复帧在 `raiden-motion` 极值/自相关切分中制造伪平台；
  输出相对时间戳 `0, 1/fps, 2/fps, ...`；
- 逐帧检查取消令牌；取消/完成后立即 drop `IMFSourceReader` 并成对
  `MFShutdown` / `CoUninitialize`。

### 3. Apache-2.0 模型与离线路径

- **3D 模型**：OpenMMLab MMPose 的 **RTMW3D-X**（RTMPose3D 系列），Apache-2.0；
  官方 ONNX 转换
  `https://huggingface.co/Soykaf/RTMW3D-x/resolve/main/onnx/rtmw3d-x_8xb64_cocktail14-384x288-b0a0eab7_20240626.onnx`
  （约 352 MiB，369,330,857 字节）输入 `input [1,3,384,288]`（NCHW RGB crop），输出
  `simcc_x/simcc_y/simcc_z`（133 COCO-WholeBody 关键点，取前 17 个 COCO 身体点）。
- **体积策略**：模型过大，不提交仓库、不打包进 release；默认仅支持本地目录 +
  环境变量定位：
  1. 设置中选择的目录；
  2. `RAIDEN_POSE3D_DIR`；
  3. `%APPDATA%\raiden-health\pose3d\`；
  4. `<cwd>/assets/pose3d/`；
  5. `<exe-dir>/assets/pose3d/`；
  6. 源码目录 `assets/pose3d/`。
  目录内需要 `rtmw3d-x_8xb64_cocktail14-384x288-b0a0eab7_20240626.onnx`（或
  兼容别名 `pose3d.onnx`）。启动推理前校验目录、文件存在性与最小体积
  （1,000,000 字节，拦截 LFS 指针/截断/占位文件），ONNX Runtime 加载失败返回
  中文损坏提示。**运行期绝不下载任何模型。**
- **2D 主目标候选**：复用仓库已有 Apache-2.0 RTMPose-s
  （`assets/pose/rtmpose-s_body7_256x192.onnx`）在全帧与左右两个重叠窗口上
  提出人体框；`PersonTracker` 按面积/中心/置信度/上一帧 IoU 与中心邻近度选择
  单人主目标并做指数平滑，避免背景路人干扰。若 2D 候选模型缺失，退化到全帧
  框，由 3D 置信度与 `raiden-motion` 覆盖率诊断兜底。
- **严禁 SMPL `.pkl` 或其它受限许可资产**。

### 4. RTMPose3D 到 `raiden-motion` 坐标

RTMW3D-X 输出的是裁剪图内像素 `x/y` 与相对骨盆的深度 `z`（米）。按官方
MMPose `TopdownPoseEstimator3D` / `SimCC3DLabel` 解码：

- `x_pix = argmax(simcc_x) / 2`（0–288），`y_pix = argmax(simcc_y) / 2`
  （0–384），置信度为 x/y 两个 SimCC 峰值的较小值；
- `z_rel = (z_pix / (288 / 2) - 1) * 2.1744869` 米；
- 通过 1.25× 外扩、宽高比 288:384 的 bbox 裁剪变换映射回源帧像素；
- 用官方默认针孔参数（`f = [1145.05, 1143.78]`、`c = 源帧尺寸/2`、`root_z =
  5.14388 m`）得到相机空间米制坐标；
- 相机坐标（x 向右、y 向下、z 向前）映射为 `raiden-motion` 规范坐标
  （`+X` 角色左侧、`+Y` 向上、`+Z` 角色前方）。

### 5. 非阻塞 Worker 与取消

`ExtractionTask::spawn(ExtractionRequest)` 启动后台线程：

1. `Preparing`：校验/加载离线模型；
2. 启动解码线程，经有界 `crossbeam_channel` 发送重采样帧；
3. `Decoding` / `PoseInference`：逐帧回报阶段、总百分比与“解码 x/y 帧 /
   3D 提取 a/b 帧”；
4. `Solving`：`raiden-motion` 滤波 → 单周期切分 → 求解 → 循环混合，产出
   通过 `MotionClip::validate()` 的 `.rmotion`；
5. 终态事件：`Completed` / `Cancelled` / `Failed(ExtractionError)`。

`ExtractionTask::cancel()` 置原子标志并发送 `crossbeam_channel` 唤醒信号；
解码线程和推理线程在每帧之间检查取消，立即 drop 帧通道、Media Foundation
解码器、ONNX 会话与模型内存，随后发送 `Cancelled`。

### 6. 中文诊断

- 缺失/损坏模型目录与文件：`EXTRACT_MODEL_DIR_NOT_FOUND`、
  `EXTRACT_MODEL_MISSING_FILE`、`EXTRACT_MODEL_TOO_SMALL`、
  `EXTRACT_MODEL_LOAD`，并提示放置路径/环境变量；
- 损坏视频/不支持的封装编码：`EXTRACT_VIDEO_OPEN`、
  `EXTRACT_VIDEO_UNSUPPORTED`（建议转 H.264 MP4）；
- 无人体：`EXTRACT_NO_PERSON`（「未检测到完整人体…」）；
- 低置信度/严重遮挡：透传 `raiden-motion` 的 `LowCoverage` /
  `OcclusionTooLong` 中文诊断与问题区间；
- 取消：独立 `Cancelled` 事件，不作为错误。

### 7. GPU Execution Provider 与自动回退（#108）

- `ort` 仍使用 `load-dynamic`，只启用 `cuda` / `directml` 两个纯 Rust 类型 feature
  （不会链接或下载任何新二进制/依赖），运行时通过 `ort_runtime.rs` 统一发现
  `onnxruntime.dll`。
- 运行时 DLL 查找优先级：`RAIDEN_ORT_DYLIB` → `RAIDEN_ORT_RUNTIME_DIR` →
  `%APPDATA%\raiden-health\onnxruntime\` → `%LOCALAPPDATA%\raiden-health\onnxruntime\`
  → 工作目录/`assets/runtime/` → 可执行文件目录及其 `runtime/`、`assets/runtime/`
  → 源码 `assets/runtime/`。
- **仓库与 release 仍只提交 CPU 版 `assets/runtime/onnxruntime.dll`，不提交 GPU 大
  DLL。** GPU 运行时由用户在本机离线准备：将官方 MIT 许可的
  `Microsoft.ML.OnnxRuntime.DirectML`（或 `onnxruntime-win-x64-gpu`）的
  `onnxruntime.dll` 及同目录伴随 DLL（`onnxruntime_providers_shared.dll`、
  `DirectML.dll` / `onnxruntime_providers_cuda.dll` 等，视包而定）放到上述外置
  runtime 目录。运行时用 `LOAD_WITH_ALTERED_SEARCH_PATH` 预加载同目录伴随 DLL
  并保持进程期常驻，无需污染全局 `PATH`；绝不联网下载。CUDA 模式还需本机已安装
  与运行时匹配的 CUDA/cuDNN 动态库位于 `PATH` 或同目录。
- 环境变量 `RAIDEN_POSE3D_EP=auto|cuda|dml|directml|cpu`（忽略大小写与首尾空白，
  默认 `auto`）：`auto` 按可用性依次尝试 CUDA → DirectML → CPU；显式 `cuda`/`dml`
  只尝试指定 GPU EP 再回退 CPU；`cpu` 强制 CPU；无法识别的值输出中文提示并确定
  回退 CPU。
- 会话创建时对候选 EP 使用 `error_on_failure` 逐个尝试，注册失败、DLL 缺失、
  显存不足或模型提交失败都记录原因并进入下一个候选，最终落到 CPU；只有 CPU
  也失败（如模型损坏）才返回 `EXTRACT_MODEL_LOAD`。推理期间 GPU 会话报错
  （OOM/设备丢失等）时自动重建 CPU 会话并重跑当前帧，状态更新为回退后的中文说明。
- 状态文案：`GPU · CUDA` / `GPU · DirectML` / `CPU` 徽标与「已启用 GPU 加速
  （CUDA/DirectML）」「未检测到可用 GPU 加速，已回退 CPU（原因…）」
  「已按设置使用 CPU 解析（RAIDEN_POSE3D_EP=cpu）」。

### 8. 流水线吞吐优化与可观测性（#108）

- 解码线程与推理线程通过容量为 4 的有界 `crossbeam_channel` 解耦，背压将待处理
  帧限制在常量内存（4×1080p RGB 约 25 MiB）。
- `Pose3dPreprocessor` 按 crop 预计算可分离的 x/y 双线性采样表，复用同一块
  `[1,3,384,288]` `f32` 缓冲，并通过 `TensorRef::from_array_view` 零拷贝送入 ORT；
  旧 `crop_and_normalize_pose3d` 保留为分配式兼容封装。
- 2D 候选模型（RTMPose-s）固定运行在 CPU；`POSE2D_DETECTION_INTERVAL_FRAMES = 6`
  每 6 帧刷新一次全帧 + 左右窗口检测，其余帧复用 `PersonTracker` 当前平滑框，
  消除每帧 3 次 2D 推理开销，同时保持主目标跟踪稳定。
- `ExtractionProgress` 新增 `acceleration: AccelerationStatus` 与
  `throughput: ThroughputEstimate { fps, eta_seconds }`，`ExtractionStats` 记录最终
  `acceleration`；导入页第 2 步在原有滚动容器内新增「加速后端」与「实时吞吐 / 预计
  剩余」两行。`compute_throughput` 由已处理帧数与推理耗时纯函数计算，单测覆盖。
- 取消仍通过原子标志 + 唤醒通道在每个解码/推理帧边界检查；Worker 返回前 drop
  解码器、双 ONNX 会话、tensor 缓冲与位姿缓冲，随后才发送终态事件，确保释放显存/
  内存。

## 验收

- 单测（进 CI，无真实模型/真实视频）：模拟帧序列 + mock 推理器覆盖区间裁剪、
  帧率重采样、取消立即中止、低置信度/无人体/严重遮挡/缺失模型/损坏模型/
  损坏视频的中文错误路径；#108 新增 EP 环境变量解析（大小写/非法值）、候选顺序、
  GPU 初始化失败自动回退 CPU、推理期回退状态、有界队列背压、取消释放、
  FPS/ETA 计算与中文进度文案单测；`cargo deny --all-features check`、
  `cargo machete` 通过。
- **#108 开发机 RTX 4090 实测（2026-12-28，离线，不提交视频/模型/DLL）**：
  本机在 `%APPDATA%\raiden-health\onnxruntime\` 离线放置官方 MIT 许可的
  `Microsoft.ML.OnnxRuntime.DirectML` 1.24.4 win-x64 运行时（`onnxruntime.dll` +
  `onnxruntime_providers_shared.dll`，配合系统 `DirectML.dll`），仓库与 release 的
  提交内容不变；参考视频 12 秒 30 FPS 切片（361 帧）：
  - **GPU（DirectML，`RAIDEN_POSE3D_EP=auto`）**：安静环境端到端 8.46 s / 48.2 fps
    （机器同时有外部编译负载时同一代码 15.0 s / 27.1 fps，仍满足 ≤15 s；无窗口
    进程吞吐与机器负载相关）；
  - **强制 CPU（`RAIDEN_POSE3D_EP=cpu` + 随包 CPU 运行时）**：无外部负载时 84.8 s /
    4.3 fps，外部编译负载下 129.1 s / 2.8 fps；相对 GPU 加速比 **10.0×**（负载下
    8.6×），满足 ≥5× 且 GPU ≤15 s；
  - **显存/内存与释放**：GPU 推理峰值显存较基线 +854 MiB，进程退出后残留 ≈0 MiB，
    取消后保持进程存活时峰值 808 MiB 全部释放回基线；工作集峰值 GPU 803 MiB /
    CPU 813 MiB；GPU 取消后保持进程时工作集从 799 MiB 降至 218 MiB（释放约
    581 MiB），取消响应 199 ms（< 500 ms）；本地 `.rmotion` 均通过
    `MotionClip::validate()`，零 NaN/反折/反向膝，接缝 0.000°；
  - **一致性**：CPU 与 GPU 产出均为 57 关键帧、主驱动关节 `LeftForeArm`、周期
    1.8667 s、最大 `hip_drop` 0.31455 m、平均置信度 0.7611；逐帧 17 骨旋转四元数
    平均误差 0.0038°、最大 0.0548°；`LeftForeArm` 关节角曲线相关系数 1.000000、
    最大曲线误差 0.0000°；
  - **回退**：强制 CPU 完整 12 s 解析通过；在仅含 CPU EP 的随包运行时上设置
    `RAIDEN_POSE3D_EP=dml` 完整 5 s 切片通过且状态为「未检测到可用 GPU 加速，已回退
    CPU（ONNX Runtime 运行时未包含 DirectML 执行后端）」；`RAIDEN_POSE3D_EP=cuda`
    （仅 DirectML 运行时）与非法值 `RAIDEN_POSE3D_EP=bogus` 均回退 CPU 并在进度中给
    出中文说明；
  - **GUI 冒烟**：临时 `APPDATA` + `RAIDEN_CAMERA_SOURCE=fault:no-camera` +
    `RAIDEN_NO_FULLSCREEN=1` 运行 19 s：解析进度页显示 `GPU · DirectML` 并完成解析，
    进入 3D 预览页后 0 ERROR/panic，debug 渲染平滑 35 FPS（≥30）；抽检本机另一段
    视频 10–15 s 切片 GPU 151 帧 3.12 s / 71.2 fps，同样通过校验。
- 开发机真实参考视频只读验收（不入库、文档不写本机绝对路径）：验证 WMF
  元数据读取与 seek 切片，并在本机临时目录放置 Apache-2.0 RTMW3D-X ONNX
  后跑通「WMF 抽帧 → 3D 推理 → `raiden-motion` → `.rmotion`」，校验
  `MotionClip::validate()`、置信度、主关节、周期、接缝角、零 NaN/反肘与
  取消释放行为。实测参考视频为 1920×1080 / 25.000 FPS / 1181.93 秒；
  `10.0–10.5 s` seek 抽帧到 30 FPS 得 16 帧。两段站姿单动作（12 秒站姿
  哑铃高脚杯深蹲、10 秒哑铃摆荡）均通过 `MotionClip::validate()`：
  - 高脚杯深蹲 `1017–1029 s`：361 帧，耗时 90.3 s，平均置信度 0.7703，
    `primary_joint=LeftForeArm`（运动学模板首驱动 `LeftThigh`，幅度 1.50 rad），
    单周期 3.1667 s，96 关键帧，最大 `hip_drop` 0.42827 m，接缝 0.000°，
    `clamped_elbows=76` / `clamped_knees=0`，输出无 NaN/反向肘/反向膝；
  - 哑铃摆荡 `1058–1068 s`：301 帧，耗时 97.9 s，平均置信度 0.7362，
    `primary_joint=RightForeArm`，单周期 1.7000 s，52 关键帧，最大
    `hip_drop` 0.02446 m，接缝 0.000°，`clamped_elbows=22` /
    `clamped_knees=37`，输出无 NaN/反向肘/反向膝。
  - 缺失模型目录时返回 `EXTRACT_MODEL_DIR_NOT_FOUND` 中文指引；取消测试峰值
    工作集约 709 MB，取消事件约 0.28 秒内响应并把工作集降到约 46 MB（释放
    ~663 MB）。
- 不修改 `.github/workflows/ci.yml`；不提交任何参考视频、帧图、模型或截图。

## Consequences

- `raiden-motion-extract` 依赖系统 Media Foundation 与已提交的 MIT
  `onnxruntime.dll`（CPU 版），Windows 之外平台无法抽帧（非 Windows 返回中文不支持提示）；
- 提交的 CPU `onnxruntime.dll` 默认走 CPU；用户在本机离线放置官方 GPU/DirectML
  运行时到 `%APPDATA%\raiden-health\onnxruntime\` 后自动启用 DirectML（或 CUDA，
  若运行时含 CUDA EP 且 CUDA/cuDNN DLL 可加载），无 GPU 或组件缺失时零崩溃回退 CPU；
- 3D 模型需用户本机准备；未放置模型时导入页会看到清晰中文放置指引，离线可用性
  不受影响；
- RTMW3D-X CPU 推理较慢（约 0.3 s/帧量级）；#108 启用 GPU EP 后 RTX 4090 的 DirectML
  吞吐提升到约 50 fps（12 秒 30 FPS 切片端到端约 8 秒），并要求无 GPU 时仍保持稳定
  CPU 回退与中文状态提示；导入流程仍采用后台 Worker、区间裁剪与可取消设计，避免
  阻塞主线程；
- 单目 3D 为相对姿态推断，对严重遮挡/远景/多人干扰依赖覆盖率诊断与片段选择。
