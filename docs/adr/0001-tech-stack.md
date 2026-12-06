---
status: accepted
date: 2026-12-06
---

# 使用 Bevy (Rust) 作为 MVP 技术栈

为 **raiden-health**（Windows 优先、架构不堵死 Android、100% 离线、核显可跑的 3D 示范与摄像头跟练应用）选定 **Bevy (Rust)** 作为核心应用与 3D 渲染栈。我们看重纯 Rust 全栈统一带来的 ECS 架构、原生 wgpu 核显性能、极小二进制体积以及 MIT/Apache-2.0 全宽松开源无商业营收门槛，并通过标准化资源格式与 Trait 边界主动收敛原型期与跨端风险。

## Considered Options

完整一手证据对比见 `docs/research/tech-stack-comparison.md`（及 NSH 0.8.0 专项调研）：

- **Babylon.js / Three.js + Tauri 2.0**：运行时 PMX/VMD 生态最成熟、UI 迭代最快，但放弃以换取无 WebView 依赖与纯 Rust 原生性能/体积控制。
- **Unity (C#)**：双端原生摄像头与 MediaPipe 最成熟，但存在商业营收门槛（$20 万美元以上须购 Pro）、运行时开源 PMX 库年久失修及包体偏重。
- **Godot 4**：MIT 开源且轻量，但官方 4.4–4.6 `CameraServer` 不支持 Windows，且 PMX 运行时生态薄弱。
- **Flutter (+ 插件)**：移动端 UI 与官方 `mediapipe_vision` 强，但缺乏原生 3D/PMX 引擎，需内嵌 WebView 形成双栈桥接。
- **Native Shell (NSH 0.8.0)**：原生跨端 UI 极轻，但无原生 3D 与实时视频流 API，且 Windows WebView2 子窗口存在层级遮挡限制。

## Consequences

- **3D 角色格式与热替换策略**：产品运行时统一加载标准 **glTF 2.0 (`.glb`)**——开箱内置 1 个开源可商用人形 `.glb` + 哑铃占位模型，支持本地选择任意合规人形 `.glb` 免重编译热替换（异常自动回退默认模型）。原型阶段个人自测《绝区零》仪玄官方 PMX 模型时，在本机用开源工具（如 Blender + `blender_mmd_tools`）离线转为本地临时 `.glb` 喂入热替换接口（绝不提交仓库、不打包分发），避免在 Rust 中从零开发 PMX/VMD/Bullet 物理子系统。
- **摄像头与离线姿态边界**：推理层采用 Rust 原生 **`ort`（ONNX Runtime）** 运行轻量开源姿态模型（Windows 走 CPU XNNPACK / DirectML，未来 Android 走 NNAPI / XNNPACK）。采集层抽象为 **`CameraSource` Trait**：Windows 首版实现基于 **`nokhwa`**（Media Foundation）；基准视频自动化验收实现 **`VideoFileCameraSource`**；未来 Android 扩展仅需新增 Kotlin/JNI CameraX 适配器，核心姿态判定与训练状态机零改动。
- **离线中文 TTS 边界**：抽象为 **`VoiceCoach` Trait**，首选 **`sherpa-onnx`（Apache-2.0）+ 轻量离线中文模型** 合成 PCM 送入 Bevy 音频管线，保证 Windows/Android 音色一致且不依赖系统语音包；保留系统 TTS（Windows SAPI / Android TTS）作为体积敏感时的可替换实现。MVP-3 的实际模型、体积/授权取舍与 API 核实见 `docs/adr/0004-offline-chinese-voice-coach.md`。
- **已接受的工程代价**：Bevy 自身的中文 UI/表单排版能力弱于 Web/Flutter，且后续扩展 Android 需承担 `cargo-ndk`、`GameActivity` 及摄像头/TTS 的 JNI 桥接工作量。
