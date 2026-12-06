# raiden-health MVP 技术栈选型研究报告（5 候选栈一手证据对比）

- **关联票据**：GitHub Issue #2（`技术栈选型研究：5 候选栈一手证据对比`），隶属决策地图 #1（`raiden-health MVP 规格决策地图`）
- **调研日期**：2026-12-06
- **目标**：在不直接拍板的前提下，为 **raiden-health MVP** 的 5 个候选技术栈提供可追溯至一手文档/源码仓库的客观证据对比，交由决策者在 Issue #3 中拍板并沉淀 ADR-0001。

---

## 0. 约束基线（影响技术栈胜负的硬门槛）

结合已锁定的需求与 7 项验收标准，以下 4 条对技术栈选型具有**一票否决或重大工作量差异**的影响：

1. **运行时热替换外部 PMX 角色（Q5）**：产品不打包《绝区零》仪玄 PMX，必须内置开源占位模型开箱可跑，且**不改代码、不重编译**即可从本地加载外部模型（原型期实测仪玄 PMX + 高脚杯深蹲动作）。这意味着「仅支持编辑器期导入转 FBX/GLB」的方案无法直接满足原型期 PMX 热替换要求。
2. **Windows 先做、架构不堵死 Android（需求 #3）**：Windows 必须开箱可采普通 USB/内置摄像头，后续迁 Android 时摄像头与姿态推理不能推倒重写。
3. **100% 离线 + 核显性能基线（Q4）**：近 3–5 年核显 Windows 笔记本无独显，3D ≥ 30 FPS、姿态 ≥ 15 FPS、端到端提示延迟 ≤ 500ms；断网可用（含离线中文 TTS）。
4. **许可证清白**：代码与关键插件不得引入隐性商用分成陷阱或闭源再分发限制。

---

## 1. 五候选栈总览对比矩阵

| 评估维度 | 1. Babylon.js / Three.js + Tauri 2.0 | 2. Unity (C#) | 3. Godot 4 | 4. Flutter (+ 3D/姿态插件) | 5. Bevy (Rust) |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **1. PMX/VMD 运行时渲染与热替换** | **强（最成熟）**<br>`babylon-mmd`（MIT）与 `@takahirox/three-mmd`（MIT）均原生支持**运行时动态加载本地 PMX/VMD**、IK、Morph 与 Bullet WASM 物理。 | **中等偏弱（运行时缺现代维护）**<br>主流 `MMD4Mecanim` / UMT 偏向**编辑器期转换**；开源运行时加载器 `libmmd-for-unity` 已停更约 8 年，适配 Unity 6 URP 需自维护。 | **较弱**<br>`V-Sekai/godot-pmx`、`MMD-For-Godot`、`godot-mmd-import` 多为实验性/录屏导向或功能不全，实操常需转 VRM/GLB。 | **极弱（无原生 PMX 引擎）**<br>Filament (`thermion`) 仅支持 glTF/GLB；运行时播 PMX 只能**内嵌 WebView 跑 Three/Babylon** 或自写 C++ FFI 渲染器。 | **极弱（需从零造轮子）**<br>官方明确将 MMD 划出核心范围；crates.io 无成熟现代 `bevy_mmd` 插件，PMX 解析/IK/刚体物理/卡通着色需大量自研。 |
| **2. Windows / Android 摄像头 + 离线姿态** | **强（双端统一，需留意 Android 帧拷贝开销）**<br>WebView `getUserMedia` + `@mediapipe/tasks-vision`（本地 `.task` + WASM 100% 离线，WebGL2 GPU 加速 + CPU/XNNPACK 回退）；桌面/移动端也可下沉 Rust 原生推理。 | **强（双端原生）**<br>内置跨端 `WebCamTexture` + `homuler/MediaPipeUnityPlugin`（MIT，支持 Unity 6 + Windows x64 + Android），原生性能稳。 | **Windows 有硬伤**<br>官方 Godot 4.4–4.6 文档明确 `CameraServer` **不支持 Windows**（仅 Linux/Android/macOS/iOS），Windows 摄像头需依赖第三方 GDExtension；姿态可用 `GDMP`（MIT）。 | **姿态强，摄像头跨端可用**<br>Google 官方 `google/flutter-mediapipe`（`mediapipe_vision`）原生支持 **Windows (x64/arm64) + Android**（需 Flutter 3.44+）；注意 `google_mlkit_pose_detection` 不支持 Windows。 | **Android 摄像头有硬伤**<br>桌面可用 `nokhwa`（Media Foundation），但 `nokhwa` **不支持 Android**，需自写 Kotlin/JNI CameraX 桥；姿态可用 `ort`（ONNX Runtime）+ XNNPACK/NNAPI，需手写前后处理与 `.so` 打包。 |
| **3. 跨端成本（Windows → Android）** | **低–中**<br>Tauri 2.0 一套前端（UI + 3D + 姿态）同时跑 Windows WebView2 与 Android System WebView；Android 需配置 `AndroidManifest` 权限并降分辨率控发热。 | **低（游戏/3D 管线最顺）**<br>一套 C# 工程直接导出 Windows 与 Android；但业务表单/中文排版 UI 体验不如 Web/Flutter。 | **中**<br>导出双端轻量，但因 Windows 摄像头需外挂 GDExtension、Android 用原生 `CameraServer`，采集层需分平台维护。 | **UI 极低，3D 桥接高**<br>若用 WebView 嵌 Three/Babylon，实质等于维护「Flutter + Web 3D + 双向桥接」两套栈，复杂度高于直接 Tauri。 | **高**<br>核心 Rust 逻辑复用高，但 Android 需 `cargo-ndk` + `GameActivity` + 手写 JNI 摄像头/权限/中文 TTS 桥接，UI 与中文排版也远不如 Web/Flutter。 |
| **4. 许可证与收费门槛** | **全宽松开源（MIT / Apache-2.0 / zlib）**<br>Tauri（MIT/Apache-2.0）、Babylon.js（Apache-2.0）、Three.js & `babylon-mmd`（MIT）、MediaPipe（Apache-2.0）。零分成/零年费。 | **商业闭源引擎 + 收入门槛**<br>Runtime Fee 已取消；年营收/融资 **< $20 万美元** 可免费用 Unity Personal；超 $20 万须购 Unity Pro（**$2,310/席/年**）。`MediaPipeUnityPlugin` 为 MIT。 | **全宽松开源（MIT）**<br>引擎与 `GDMP`、社区 PMX 插件均为 MIT，无营收门槛与版税。 | **全宽松开源（BSD-3 / Apache-2.0）**<br>Flutter（BSD-3-Clause）、`mediapipe_vision`（Apache-2.0）。无营收门槛。 | **全宽松开源（MIT / Apache-2.0）**<br>Bevy、ort、nokhwa 均为 MIT/Apache-2.0。无营收门槛。 |
| **5. 安装包体积与核显占用** | **安装包小，离线 WebView2 需权衡**<br>Windows 依赖系统 WebView2 时仅 **~5–15 MB**（Win11/新 Win10 已自带）；若打完全离线 Fixed WebView2 包则 **~130–180 MB**。Android APK **~15–25 MB**（另加 `.task` 与离线 TTS 模型）。核显 WebGL2 需控画布与推理帧率。 | **中等偏重**<br>Windows 解压基线 **~50–80 MB**（含 MediaPipe 原生库与模型后更大）；Android APK 基线 **~30–50 MB+**。原生渲染在核显上稳态表现好。 | **轻**<br>Windows 导出基线 **~30–40 MB**；Android 单架构 APK **~15–25 MB**（另加 GDMP 原生库与模型）。核显占用低。 | **中等**<br>Windows 发行目录基线 **~30–50 MB**（压缩 ~15–25 MB）；Android split APK **~10–20 MB**（另加 MediaPipe 与 3D/WebView 资产）。 | **核心极轻**<br>Windows 单二进制 **~10–25 MB**（极限裁剪可 <10 MB）；Android APK **~15–25 MB**（另加 `libonnxruntime.so` 与模型）。原生 wgpu 核显开销低。 |
| **6. AI 辅助开发效率 & 离线中文 TTS** | **极高**<br>TypeScript + Web UI + Babylon/Three 是大模型训练语料最丰富的组合，迭代 UI/状态机极快。TTS 可直接用系统 Web Speech API（零体积）或 Tauri Rust 侧接 `sherpa-onnx`（Kokoro/Piper 离线中文）。 | **高（3D 生态熟，UI 略慢）**<br>C# 语料丰富，但 Unity 场景/Prefab/Inspector 序列化文件对纯代码 AI 协作不如纯代码项目友好。TTS 可接 Windows SAPI 或 `sherpa-onnx` C# 绑定。 | **中高**<br>GDScript/C# 语料充足，但 Godot 4 小版本 API 变动与 GDExtension C++ 编译调试会拉低 AI 一次通过率。TTS 需接 `sherpa-onnx` GDExtension 或系统接口。 | **UI 极高，3D/PMX 低**<br>Dart/Flutter UI 开发快，`sherpa_onnx` 有官方 Dart 包；但缺现成 PMX 方案，AI 很难帮你凭空写出高质量 PMX 物理引擎。 | **低（对本产品形态）**<br>Rust 借用检查 + Bevy 大版本 ECS API 频繁演进 + 手写 PMX/Android JNI 桥接，MVP 交付周期最长。TTS 可直接调 Rust `sherpa-onnx` crate。 |

---

## 2. 各候选栈一手证据详述

### 方案 1：Babylon.js / Three.js + Tauri 2.0

- **PMX / VMD 运行时渲染**：
  - **`noname0310/babylon-mmd`**（MIT 许可，活跃维护）：专门面向 Babylon.js 的现代 TypeScript MMD 运行时，支持直接加载 `.pmx`/`.pmd` 模型与 `.vmd`/`.vpd` 动作，完整实现 MMD IK、Morph、蒙皮及 Bullet WASM 物理（`MmdBulletPhysics` / `MultiPhysicsRuntime`），并支持自定义优化二进制格式加速加载。
    - 来源：[github.com/noname0310/babylon-mmd](https://github.com/noname0310/babylon-mmd) · [Babylon.js 官方文档/论坛集成说明](https://doc.babylonjs.com/)
  - **`@takahirox/three-mmd`（`takahirox/three-mmd-loader`）**（MIT 许可）：Three.js 生态独立维护的现代 ESM 包，支持 PMX/VMD、CCDIK、Toon 材质、描边与 Worker 线程运行 Bullet/Ammo.js 物理（`MMDPhysicsWorker.js`），避免主线程卡顿。
    - 来源：[github.com/takahirox/three-mmd-loader](https://github.com/takahirox/three-mmd-loader)
  - **对 Q5 验收的贴合度**：支持用户通过本地文件选择器直接加载外部 `.pmx` 目录/文件并动态切换模型，**完全满足「不改代码、不重编译热替换」**，同时默认内置 glTF/GLB（或开源 PMX）占位模型开箱即用。
- **摄像头与离线姿态识别**：
  - 通过 Web 标准 `navigator.mediaDevices.getUserMedia()` 采集 Windows 与 Android 摄像头，使用 Google 官方 **`@mediapipe/tasks-vision`**（`PoseLandmarker`，Apache-2.0）输出 33 个 2D/3D 人体关键点。
  - **100% 离线验证**：官方支持将 `pose_landmarker_lite.task` / `full.task` 与 MediaPipe WASM 运行时打包到应用本地资源目录，不请求任何 CDN；支持 `delegate: "GPU"`（WebGL2/WebGPU）并在驱动受限时回退 `delegate: "CPU"`（WASM XNNPACK）。
  - 来源：[Google AI Edge MediaPipe Pose Landmarker (Web)](https://ai.google.dev/edge/mediapipe/solutions/vision/pose_landmarker/web_js)
- **Windows / Android 跨端与性能风险**：
  - Tauri 2.0 官方提供 `tauri android init` 移动工程脚手架，Android 端需在 `AndroidManifest.xml` 声明 `CAMERA` 权限并由 Android System WebView 承接 `getUserMedia`。
  - **已识别风险**：在 Android WebView 内连续把 `<video>` 帧拷贝进 JS/WebGL 再同步渲染 3D 时，中低端手机易出现帧率下滑（10–20 FPS）与发热，必须将送入姿态模型的分辨率降至 `480×360` / `640×480`、限制推理频率（15–20 FPS）并选用 `lite` 模型；若未来 Android 端性能仍吃紧，Tauri 架构允许将推理层下沉到 Rust/原生插件而不重写 UI 与 3D。
  - **离线安装包体积**：Windows 11 及绝大多数已更新 Windows 10 机器已内置 Microsoft Edge WebView2 Runtime（此时安装包仅 ~5–15 MB）；若要求在**从未联网的裸 Win10** 上也能离线安装，Tauri 官方提供 Fixed Version WebView2 打包模式，安装包会增大至 ~130–180 MB。
  - 来源：[Tauri v2 Mobile 文档](https://v2.tauri.app/develop/mobile/) · [Tauri v2 Windows Installer / WebView2 模式](https://v2.tauri.app/distribute/windows-installer/) · [github.com/tauri-apps/tauri](https://github.com/tauri-apps/tauri)
- **离线中文 TTS**：前端可直接调用 Web Speech API（走系统本地中文语音，零体积），或在 Tauri Rust 后端集成本地 `sherpa-onnx`（Kokoro-82M / Piper 离线中文模型）保证跨机器一致的清晰中文配音。

---

### 方案 2：Unity (C#)

- **PMX / VMD 运行时渲染**：
  - **关键区别（编辑器期 vs 运行时）**：Unity 社区最著名的 `MMD4Mecanim`（闭源、有严格使用协议）和多数现代 `MMD Tools for Unity` 工作流属于**编辑器期转换工具**（在 Unity Editor 中把 `.pmx`/`.vmd` 转成 FBX/Prefab/AnimationClip），无法满足「打包后的成品让用户从本地磁盘热替换 `.pmx` 文件」。
  - 开源运行时加载器 **`x3bits/libmmd-for-unity`**（BSD-3-Clause）支持运行时解析 PMX 2.0 + VMD + Bullet 物理，但仓库已**约 8 年未更新**，适配 Unity 6 + URP 存在显著维护成本。若选用 Unity，更稳妥的替代策略是产品内置与外部热替换均优先支持 **VRM**（`UniVRM`，MIT，现代维护），仅在原型期额外桥接或自修 PMX 运行时加载器。
  - 来源：[github.com/x3bits/libmmd-for-unity](https://github.com/x3bits/libmmd-for-unity)
- **摄像头与离线姿态识别**：
  - Unity 内置跨端 `WebCamTexture`，Windows 与 Android 均原生可用。
  - **`homuler/MediaPipeUnityPlugin`**（MIT 许可）活跃维护，支持 **Unity 6**、Windows 64-bit (`x86_64`) 与 Android（含现代 Android 16KB 页大小支持），原生 C++ 推理性能优于 WebView 方案。
  - 来源：[github.com/homuler/MediaPipeUnityPlugin](https://github.com/homuler/MediaPipeUnityPlugin)
- **许可证与费用**：
  - Unity 已正式取消按安装量计费的 Runtime Fee，回归按席位订阅：过去 12 个月营收与融资总额 **< $200,000 USD** 可免费使用 **Unity Personal**（Unity 6 起可关闭启动画面）；超过 $200,000 USD 须升级 **Unity Pro（$2,310/席/年）**；超过 $2,500 万美元须用 Enterprise。
  - 来源：[Unity 官方定价与许可说明](https://unity.com/pricing)
- **体量、UI 与开发体验**：
  - 空工程导出基线偏重（Windows ~50–80 MB、Android APK ~30–50 MB+），加上 MediaPipe 原生库与模型后整体体量较大。
  - 对 3D 动作展示、骨骼重定向（Humanoid Mecanim）天然友好，但非游戏型的中文 UI（训练统计图表、设置页、安全协议弹窗）开发与 AI 文本协同效率低于 Web 前端；离线中文 TTS 可用 `sherpa-onnx` C# 绑定或 Windows `System.Speech`。

---

### 方案 3：Godot 4

- **PMX / VMD 运行时渲染**：
  - 现有开源社区项目包括 `V-Sekai/godot-pmx`（MIT，引擎 C++ 模块）、`sselecirPyM/MMD-For-Godot`（MIT，.NET 插件，偏视频录屏）和 `v-dao/godot-mmd-import`（MIT，GDScript），整体成熟度与 MMD 物理/IK 还原度明显弱于 `babylon-mmd`，且多面向导入/录屏而非稳定跨端运行时热加载。社区实操通常先在 Blender 转为 VRM/GLB。
  - 来源：[github.com/V-Sekai/godot-pmx](https://github.com/V-Sekai/godot-pmx) · [github.com/sselecirPyM/MMD-For-Godot](https://github.com/sselecirPyM/MMD-For-Godot) · [github.com/v-dao/godot-mmd-import](https://github.com/v-dao/godot-mmd-import)
- **摄像头与离线姿态识别（重要硬伤）**：
  - **Windows 摄像头硬伤**：Godot 4.4 / 4.5 / 4.6 官方文档明确声明核心 `CameraServer` **目前仅支持 Linux、Android、macOS、iOS，不支持 Windows**（在 Windows 上 `CameraServer.get_feed_count()` 返回 `0`）。首版瞄准 Windows 时，必须引入第三方 Windows 摄像头 GDExtension（Media Foundation / OpenCV 封装）或自编 C++ 扩展，增加了工程与打包风险。
  - 姿态推理方面，社区项目 **`j20001970/GDMP`**（MIT 许可）将 Google MediaPipe 封装为 Godot 4 GDExtension，支持 Windows 与 Android，但需跟踪匹配 Godot 小版本 ABI 预编译包。
  - 来源：[Godot 官方文档 CameraServer](https://docs.godotengine.org/en/stable/classes/class_cameraserver.html) · [github.com/j20001970/GDMP](https://github.com/j20001970/GDMP)
- **许可证与体积**：
  - 引擎本体与主要插件均为 **MIT 许可**，零营收门槛；导出的 Windows（~30–40 MB）与 Android（~15–25 MB）基线轻巧，核显占用表现良好。
  - 来源：[github.com/godotengine/godot](https://github.com/godotengine/godot)

---

### 方案 4：Flutter（+ 3D / 姿态插件）

- **PMX / VMD 运行时渲染（重要硬伤）**：
  - Flutter 自身不是 3D 引擎；其生态内最现代的原生 3D 方案 **`thermion_flutter`**（基于 Google Filament）及 `flutter_3d_controller` / `model_viewer_plus` **均不支持 PMX/VMD**，只接受 glTF/GLB。
  - 若硬要在 Flutter 中实现运行时热加载外部 PMX，实际只有两条路：(a) 内嵌 WebView（Windows 用 `webview_windows`，Android 用 `webview_flutter`）在里面跑 Three.js/Babylon.js；(b) 自写 C++ MMD 渲染器通过 FFI 贴纹理到 Flutter。前者等价于「自己拼了一套比 Tauri 更绕的 WebView 混合架构」，后者工程量极大。
  - 来源：[Thermion (Filament for Flutter) 官方文档](https://thermion.dev/)
- **摄像头与离线姿态识别**：
  - 姿态识别有好消息：Google 已在 **`google/flutter-mediapipe`** 下发布官方 **`mediapipe_vision`**（Apache-2.0），原生支持 **Windows (x64/arm64) 与 Android** 的 `PoseLandmarker`（需 Flutter 3.44+，Windows 端目前主要走 CPU 推理）。*注：旧热门插件 `google_mlkit_pose_detection` 不支持 Windows。*
  - 来源：[github.com/google/flutter-mediapipe](https://github.com/google/flutter-mediapipe) · [pub.dev/packages/mediapipe_vision](https://pub.dev/packages/mediapipe_vision)
- **许可证、体积与 TTS**：
  - Flutter（BSD-3-Clause）与 `mediapipe_vision`（Apache-2.0）均宽松开源；Windows 打包 ~30–50 MB、Android split APK ~10–20 MB；`sherpa_onnx` 提供官方 Dart/Flutter 离线中文 TTS 绑定。
  - 来源：[github.com/flutter/flutter](https://github.com/flutter/flutter) · [github.com/k2-fsa/sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)

---

### 方案 5：Bevy (Rust)

- **PMX / VMD 运行时渲染（重大短板）**：
  - Bevy 核心团队明确将 MMD 等逆向规格格式划为**引擎核心范围之外（out-of-scope）**；目前 crates.io 上**不存在成熟、维护良好且适配 Bevy 0.15–0.18 的 `bevy_mmd` 插件**。
  - 若要在 Bevy 中完整渲染仪玄 PMX（含 SDEF 蒙皮、骨骼 IK、刚体/关节物理、MMD 卡通着色与描边），几乎需要团队从底层解析库开始自行搭建一套 MMD 渲染与物理子系统，工作量远超 MVP 预算。
  - 来源：[github.com/bevyengine/bevy](https://github.com/bevyengine/bevy)
- **摄像头与离线姿态识别**：
  - **摄像头**：Rust 生态最常用的 **`nokhwa`** 支持 Windows Media Foundation，但**不原生支持 Android**，后续迁 Android 必须自行维护一套 Kotlin/JNI + CameraX 帧桥接层。
  - **姿态识别**：可用 **`pykeio/ort`**（ONNX Runtime Rust 封装，MIT/Apache-2.0）在 Windows 与 Android（XNNPACK / NNAPI）上离线运行 YOLOv8-pose / MoveNet / BlazePose 的 `.onnx` 模型，但缺少 MediaPipe Tasks 级别的开箱管线，需自行实现图像预处理、letterbox 缩放、NMS/关键点解码以及 `libonnxruntime.so` 的 Android NDK 打包。
  - 来源：[github.com/l1npengtul/nokhwa](https://github.com/l1npengtul/nokhwa) · [github.com/pykeio/ort](https://github.com/pykeio/ort)
- **跨端、UI、体积与许可证**：
  - **优势**：`MIT OR Apache-2.0` 全开源无门槛；单二进制体积最小（Windows ~10–25 MB，极致裁剪可 <10 MB）；原生 wgpu 渲染在核显上性能与内存控制极佳；可直接调用 Rust `sherpa-onnx` crate 做离线中文 TTS。
  - **短板**：Bevy UI 生态（中文输入/排版、响应式表单、图表卡片）与 Android `cargo-ndk` + `GameActivity` + 权限/生命周期工程样板成本高，且大版本 API 演进频繁，会显著拖慢 MVP 验证速度。

---

## 3. 决策视角对照（不代拍板，供 Issue #3 讨论）

| 你的核心优先级 | 最匹配候选 | 主要换取与代价 |
| :--- | :--- | :--- |
| **MVP 交付最快 + 原型期原生高还原热加载仪玄 PMX + 零版权/商用门槛 + AI 协作效率最高** | **Babylon.js（`babylon-mmd`）+ Tauri 2.0** | **换取**：唯一同时具备「成熟活跃 MIT 运行时 PMX/VMD+物理」「一键离线 MediaPipe」「极佳中文 UI/AI 效率」「双端一套代码」的方案。<br>**代价**：Windows 裸机完全离线打包需权衡 WebView2 体积；Android 端 WebView 姿态推理需严格限分辨率与帧率（或后期下沉 Rust 原生插件）。 |
| **最看重双端原生 CV/3D 稳态性能 & 长期往重度 3D 游戏化健身演进** | **Unity 6 (C#) + `MediaPipeUnityPlugin`** | **换取**：`WebCamTexture` + 原生 MediaPipe 跨 Windows/Android 最稳，Humanoid 骨骼重定向工具链最成熟。<br>**代价**：运行时 PMX 开源库年久失修（需自修或改用 VRM 管线）；受 Unity $20 万营收商业授权条款约束；包体偏大且 UI/AI 文本协作略慢。 |
| **想要纯 MIT 轻量游戏引擎且能接受 Windows 摄像头外挂插件 + VRM 优先** | **Godot 4 + `GDMP`** | **换取**：MIT 零门槛、导出轻巧、原生 3D 性能稳。<br>**代价**：Windows 缺内置 `CameraServer`（必须维护第三方 GDExtension），且原生 PMX/VMD 运行时生态偏弱。 |
| **团队极度擅长 Flutter 且愿意放弃原生 PMX（改用 GLB/VRM 或嵌 WebView）** | **Flutter + `mediapipe_vision`** | **换取**：原生双端 MediaPipe 官方支持 + 顶级移动端 UI 手感。<br>**代价**：3D/PMX 必须借道 WebView（导致双栈桥接）或放弃运行时 PMX。 |
| **极客向全栈 Rust / 极致小体积与原生性能，且愿意投入大量底层图形/JNI 自研工时** | **Bevy (Rust) + `ort`** | **换取**：纯 Rust 零托管开销、极致二进制体积、MIT/Apache-2.0。<br>**代价**：无现成 PMX/VMD 运行时、无 Android 摄像头库、UI 与 Android 桥接成本最高，**MVP 周期风险最大**。 |

---

## 4. 下一步建议（进入 Issue #3 决策）

请审阅上述证据对比，在 **Issue #3（`拍板 MVP 技术栈并记录 ADR-0001`）** 中回复你的选择（以及是否需要针对某两个候选栈补充局部验证原型，例如在你的 Windows 核显本机上实测「`babylon-mmd` + MediaPipe 离线 FPS」或「Unity + `MediaPipeUnityPlugin`」）。选定后将立即：
1. 写入 `docs/adr/0001-tech-stack.md` 并关闭 Issue #3；
2. 解锁迷雾项（离线中文 TTS 具体引擎、示范动作与占位模型方案、模块边界 Seams 与 `GLOSSARY.md`）；
3. 进入 `/to-spec` 与 `/to-tickets`。
