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

## 验收

- 单测（进 CI，无真实模型/真实视频）：模拟帧序列 + mock 推理器覆盖区间裁剪、
  帧率重采样、取消立即中止、低置信度/无人体/严重遮挡/缺失模型/损坏模型/
  损坏视频的中文错误路径；`cargo deny --all-features check`、`cargo machete`
  通过。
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
  `onnxruntime.dll`，Windows 之外平台无法抽帧（非 Windows 返回中文不支持提示）；
- 3D 模型需用户本机准备；未放置模型时导入页会看到清晰中文放置指引，离线可用性
  不受影响；
- RTMW3D-X CPU 推理较慢（约 0.3 s/帧量级），因此导入流程采用后台 Worker、
  区间裁剪与可取消设计，避免阻塞主线程；
- 单目 3D 为相对姿态推断，对严重遮挡/远景/多人干扰依赖覆盖率诊断与片段选择。
