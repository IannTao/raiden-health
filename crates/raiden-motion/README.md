# raiden-motion

纯 Rust 视频解析动作算法地基：3D 关节点滤波、单周期切分、规范人形骨骼求解与 `.rmotion` 动作文件。

无 Bevy、无 UI、无摄像头/系统设备依赖，仅使用 `glam`、`serde`、`serde_json` 与 `raiden-avatar`。

## 坐标系与输入

- 坐标轴与 `crates/raiden-app/src/avatar/pose.rs` 的 CanonicalPose 完全一致：`+X` 为角色左侧、`+Y` 向上、`+Z` 为角色前方。
- `Pose3dFrame` 内部统一为 COCO-17 布局，每个点带置信度；`Pose3dSequence` 带 `fps` 与每帧时间戳。
- `Pose3dFrame::from_coco17` 接入标准 COCO-3D；`Pose3dFrame::from_h36m17` 自动把 Human3.6M-17 映射为规范布局。
- 可选 `with_toes(left, right)` 提供脚趾点用于恢复精确脚背俯仰；未提供时脚部默认贴地水平朝向。
- 所有入口支持 `Pose3dSequence::crop_frames(start, end)` / `crop_seconds(start_sec, end_sec)`（闭区间），以及 `MotionOptions::crop` 在滤波与自动切分前先裁剪合集片段。

## 管线

`build_motion_clip(&sequence, &MotionOptions)` 依次执行：

1. `filter.rs`：置信度门控、短遮挡平滑插值、逐关节 One-Euro 去抖（离线零相位前向/后向）、低覆盖/长遮挡结构化中文诊断。
2. `segment.rs`：按最大角振幅识别主运动关节，角速度过零点 + 自相关选择最稳定单周期；支持 `CycleSelection::Explicit` 覆盖；首尾约 10% 帧四元数 `slerp` 循环混合；按最低脚部关节点估算每帧 `hip_drop` 贴地偏移。
3. `solver.rs`：由 3D 关节点向量与躯干平面求解 17 块核心骨局部四元数、根骨 `hip_drop` 与水平位移；肘/膝防反折限位，严格单位四元数与非 NaN/Inf 校验。
4. `clip.rs`：版本化 `.rmotion` JSON 读写与严格加载校验、连续时间采样、左右镜像，以及 `KinematicTemplate`（主驱动关节、峰/谷角度阈值、65 点归一化相位参考角曲线）。

## `.rmotion` 格式（schema_version = 1）

- 顶层：`schema_version`、`fps`、`cycle_seconds`、`metadata`（字符串键值对象）、`keyframes`、可选 `kinematic_template`。
- `keyframes`：非空且至少 2 帧；每帧含 `rotations`（17 块核心骨名称到 `[x, y, z, w]` 单位四元数的映射）、`hip_drop`、`root_xz`。
- 首尾关键帧在循环混合后一致，`cycle_seconds = (keyframe_count - 1) / fps`。
- 加载时版本不匹配、空关键帧、非法 fps、缺核心骨、未知骨、非单位/非有限四元数、时序不匹配或模板损坏均返回明确中文错误。

## 轻量命令行工具

`raiden-motion-cli` 复用本 crate 的完整管线，供外部离线导出脚本调用：

- `cargo run -p raiden-motion --bin raiden-motion-cli -- solve --input <关节点输入.json> --output <动作.rmotion>`：输入符合本 crate `Pose3dSequence` 的 COCO-17 / H36M-17 帧 JSON（可选 `options.crop` / `options.cycle` / `options.metadata`），输出含 `KinematicTemplate` 的 `.rmotion`。
- `cargo run -p raiden-motion --bin raiden-motion-cli -- validate --input <动作.rmotion> --max-seam-deg 3`：严格解析并输出关键帧数、模板驱动数、有限性与循环接缝角度。

外部 GVHMR / RTMPose3D 导出到 `.rmotion` 的完整用法、坐标与许可边界见 [`tools/motion-export/README.md`](../../tools/motion-export/README.md)。
