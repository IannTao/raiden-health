# raiden-health

面向居家零基础用户的 **哑铃高脚杯深蹲** 3D 示范与离线摄像头跟练 Windows 桌面应用。
MVP 采用 Rust + Bevy，全程离线、免登录、不向云端上传任何数据。

当前分支完成的是 **MVP-5**：在 MVP-4 的离线姿态管线与站位自检上，加入纯确定性的
`SquatAnalyzer`（站立 → 下蹲过最低点 → 站回直立计 1 次有效次数；达到 8–12 的目标
次数自动结组，也支持手动提前结束）、跟练页的实时计数 / 暂停站位引导，以及每组的
下蹲深度、膝盖内扣、下 / 上节奏三项温和总结。4–5 段基准视频的自动化回归门禁覆盖
标准、浅蹲、内扣、下放过快和局部遮挡。计数只依赖帧时间戳，不使用系统时钟或渲染
帧率，因此同一输入必然产生同一输出。

## 运行

环境要求：Windows 10/11、Rust stable（Bevy 0.20 要求 rustc ≥ 1.97.1）。

```powershell
cargo run -p raiden-app
```

发布构建（建议用于帧率验收）：

```powershell
cargo run --release -p raiden-app
```

模型与 ONNX Runtime 均已随仓库提交（`assets/pose/`、`assets/runtime/`），运行期不联网。
首次启动会进入安全门禁；勾选确认后进入首页。数据保存在：

```text
%APPDATA%\raiden-health\session.json
```

## 演示流程与操作

1. 首页点击「开始训练」进入 **开场示范**。
2. 内置示范角色与哑铃循环演示高脚杯深蹲，底部显示进度、FPS、当前角色与
   「离线语音 · 神经网络 8000 Hz」状态。示范持续 36 秒（9 次 4 秒循环），
   播放完毕自动进入 **站位自检**。
3. 开场示范会同步播报 7 句短讲解（站姿、下蹲、膝盖方向、深度、起身、核心、
   准备开始），均为离线合成；详见下文「离线中文语音教练」。
4. 点击「声音：开」可全局静音：当前语音立即停止，后续提示不再发声；再次点击
   恢复，之后到达的新提示会继续播报（不重播被打断的句子）。
5. 点击「跳过示范」或按 `Esc` 会立即停止正在播放的语音并进入 **站位自检**。
6. **视角**：
   - 「正面视角」「侧面视角」一键切换预设；
   - 按住鼠标左键拖动可自由旋转（俯仰/水平），滚轮缩放；
   - 当前预设按钮以绿色描边显示，拖动后回到「自由」状态。
7. 点击「选择本地 .glb」打开 Windows 原生文件选择窗口，选中后立即校验并替换角色；
   「恢复默认角色」切回内置 CC0 占位角色。无需修改代码或重新编译。
8. **站位自检**：摄像头预览实时显示带关键点；站到 2–3 米外，正面或前斜 30°–45°，
   让肩、髋、膝、踝全部入框并保持 1.5 秒。状态从「保持不动」变为「站位已确认」后
   「开始跟练」才解锁；少于 1.5 秒、中途丢帧或只露出上半身都会重新计时。
9. 解锁后进入 **跟练页**：实时显示「有效次数 / 目标次数」、进度条与暂停状态；
   肩、髋、膝、踝任一必需点丢失超过 2 秒时计数暂停，只给一条站位引导，恢复后
   自动继续。点击「结束本组」可提前结束；达到目标次数（8–12，默认 10）也会自动
   结组。结组后显示下蹲深度、膝盖内扣、下 / 上节奏三项温和建议。
10. 跟练页可选择「再练一组」重新开始同一目标，或「返回首页」；静音状态跨页面保持。

## 离线姿态与站位自检（MVP-4）

### 摄像头采集与后台推理

- `raiden-pose::camera::CameraSource` 是与设备解耦的单帧拉取接口；Windows 生产实现使用
  `nokhwa 0.10.11`（Media Foundation/MSMF），支持 USB 与内置摄像头。`VideoFileCameraSource`
  回放 Y4M、JSON 帧清单或 PNG/JPEG 帧目录；`FaultyCameraSource` 注入无摄像头/拒权等故障。
- 采集线程与推理线程分离：采集线程只做取帧、降采样预览和发布；推理线程加载
  `ort 2.0.0-rc.15` + 内置 RTMPose-s ONNX，输出 COCO-17 关键点。两者之间是容量为 1 的
  「最新帧」槽，落后时丢旧帧而不是排队；主渲染线程只读取最新预览/观测，不做推理或阻塞等待。
- 模型随包提交（`assets/pose/rtmpose-s_body7_256x192.onnx`，20.88 MiB，Apache-2.0）；
  ONNX Runtime 1.31.0 DLL 也随包提交，通过 `load-dynamic` 加载，避免与 sherpa-onnx
  内置的 ONNX Runtime 符号冲突。授权、SHA-256、API 核实结论见
  `docs/adr/0005-offline-pose-and-station-check.md` 与 `assets/LICENSE.md`。

### 站位自检规则

- 必需关键点：左右肩、左右髋、左右膝、左右踝；可见性阈值 `confidence ≥ 0.30`。
- 全身入框：所有必需点在画面 `[0.02, 0.98]` 内，肩中点到踝中点的高度 ≥ 画面 0.45。
- 站立顺序：肩 → 髋 → 膝 → 踝的 y 单调递增（容差 0.05）。
- 视角：用肩宽 / 肩踝身高估计偏航角，接受正面到前斜 45°；超过 45° 提示转向正面或
  前斜 30°–45°。这是可解释的启发式，不是 3D 姿态重建。
- 计时：第一帧合格后开始计时，帧时间戳差值满 **1.5 秒**才解锁；任一中途帧缺失、
  置信度不足、出框、坐姿/弯腰、过远或侧身都会立即把计时清零。
- 纯逻辑在 `raiden-pose::station::StationCheck` 中，与 Bevy、摄像头、系统时间无关；
  单测覆盖恰好 1.5 秒解锁、1.4 秒不解锁、中途丢 1 帧重置、缺膝/踝不计数、侧身拒绝等。

### 无摄像头 / 拒权降级

- 无摄像头：界面显示「未检测到摄像头」并提示检查设备管理器与 USB 连接；
- 权限被拒：显示「摄像头权限被拒绝」，并指引打开
  Windows「设置 → 隐私和安全性 → 摄像头」的「摄像头访问」与「让桌面应用访问你的摄像头」；
- 两种情况都禁用「开始跟练」（点击观察者也会再次校验），但「重新观看开场示范」「返回首页」
  可用，3D 示范与中文配音不受影响，应用不闪退。

开发机可用环境变量复现，不必拔摄像头：

```powershell
$env:RAIDEN_CAMERA_SOURCE = "fault:no-camera"
$env:RAIDEN_CAMERA_SOURCE = "fault:permission-denied"
# 用本地基准视频代替真实摄像头（同样走完整推理与自检）：
$env:RAIDEN_CAMERA_SOURCE = "video:benchmarks/videos/person-front.frames.json"
# 直接进入站位自检 / 跟练页，便于手动验收（仍需已通过安全门禁）：
$env:RAIDEN_START_SCREEN = "station"
# 或直接进入跟练页，回放标准 / 遮挡基准：
$env:RAIDEN_CAMERA_SOURCE = "video:benchmarks/squat/standard.frames.json"
$env:RAIDEN_START_SCREEN = "workout"
cargo run -p raiden-app
```

### 基准回放与自动化验收

```powershell
# 90 帧、30 FPS：本地视频 → RTMPose-s → 带时间戳关键点 → 1.5 秒解锁（无需摄像头）
cargo test -p raiden-app --test video_replay -- --nocapture

# 开发机姿态探针（真实摄像头 / 视频 / 故障注入），可输出带骨架的 JPEG 证据
cargo run -p raiden-app --example pose_probe -- --frames 120 --save-dir target/pose-probe
cargo run -p raiden-app --example pose_probe -- --source fault:no-camera
```

`pose_probe` 会打印每帧延迟、可见关键点数、自检状态、解锁时间与平均/ P95 推理延迟；
`--save-dir` 写出带骨架的 JPEG。格式转换与夹具说明见 `benchmarks/videos/README.md`。

## 跟练计数、暂停与组后总结（MVP-5）

### 确定性计数引擎

`raiden-squat::SquatAnalyzer` 只接收「帧时间戳 + 可选 COCO-17 姿态」，不读取系统
时钟、随机数或渲染帧率；视频回放与实时摄像头走完全相同的输入契约。一次有效次数
是「站立 → 下蹲经过最低点 → 站回直立」：

- 用髋相对站立基线的下沉量判断相位；最大下沉低于 `min_rep_depth` 的浅蹲尝试不计数；
- 达到目标次数（8–12，默认 10）自动结组，也可随时点击「结束本组」手动提前结束；
- 肩、髋、膝、踝任一必需点丢失超过 **2.0 秒**时暂停计数，只输出一条站位引导；
  暂停前未完成的 rep 丢弃，恢复后重新站稳再继续；
- 所有阈值集中在 `SquatConfig`（可见性、2 秒丢帧、深度、内扣、1.2 秒下放、冷却等），
  默认值与依据见 `docs/adr/0006-squat-analyzer-and-set-summary.md`。

### 组后三项温和建议

1. **下蹲深度**：每个 rep 的最大髋部下沉 / 站立髋膝跨度；给出比较充分、略浅或
   可以再坐低一点的提示。
2. **膝盖内扣**：正面 / 前斜视角下最深点 65% 以上区间的最窄膝距 / 踝距，与站立
   基线比较；只描述「向内靠拢倾向」次数。
3. **下 / 上节奏**：下放与起身耗时；下放 < 1.2 秒提示偏快，并给出平均耗时。

措辞不使用「标准」「错误」「不达标」等绝对判定，也不做医疗建议或诊断。

### 基准视频自动化回归

`benchmarks/squat/` 提交 5 段 15 FPS 基准：标准、浅蹲、膝盖内扣、下放过快、
局部遮挡。真实素材来自 CDC 的公共领域 Half squat 视频；浅蹲 / 过快 / 内扣 / 遮挡
是对同一批真实帧的合成变体，详细来源、合成方式与人工标注规则见
`benchmarks/squat/README.md` 和 `assets/LICENSE.md`。

```powershell
# 确定性验收：VideoFileCameraSource 逐帧回放 + 标注关键点 → 计数/暂停/三项方向
cargo test -p raiden-app --test squat_benchmarks -- --nocapture

# 可选：完整视频帧 → bundled RTMPose → 分析器（较慢，默认 #[ignore]）
cargo test -p raiden-app --test squat_benchmarks -- --ignored --nocapture

# 打印某段基准的 rep、耗时与总结
cargo run -p raiden-app --example squat_replay -- benchmarks/squat/valgus.keypoints.json
```

当前实测：5 段均为 10 次有效次数（误差 0），遮挡恰好 1 次暂停 + 1 次恢复，
15/15 个方向项与人工标注一致（100%）。

## 离线中文语音教练（VoiceCoach）

默认使用 **sherpa-onnx + `vits-icefall-zh-aishell3` VITS 模型**，模型随仓库直接
提交（`assets/tts/vits-icefall-zh-aishell3/`，29.1 MiB，Apache-2.0，无 Git LFS）。
运行期完全断网；模型加载约 0.57 s，短句合成约 0.1–0.2 s。

- **默认音质**：模型原生输出 8 kHz 单声道；播放前转换为 48 kHz 立体声 16-bit
  WAV（线性重采样 + 8 ms 淡入淡出），再由 Bevy/rodio 适配实际声卡。
- **兜底**：模型缺失、文件不完整或初始化失败时，自动改用 Windows 已安装的中文
  系统语音（Huihui/Yaoyao/Kangkang 等）；没有中文语音包时显示「离线语音不可用」，
  示范与 UI 继续运行，不崩溃。
- **讲解文案**全部集中在 `crates/raiden-voice/src/narration.rs`，共 7 句、约每
  5 秒一句，和 4 秒深蹲循环对齐；改文案不需要动音频或 Bevy 代码。
- **防叠音**：正在播报时，新的低优先级提示直接丢弃，不排队；更高优先级可抢占，
  但同一时刻最多一句。静音立即 `stop` 并清空；跳过、`Esc`、离开示范页同样立即
  停止。以上决策在 `raiden-voice::CueArbiter` 中，可用录制桩单测。
- **模型替换**：设置环境变量 `RAIDEN_TTS_DIR` 指向另一个兼容的 sherpa-onnx VITS
  模型目录即可（仍须包含 `model.onnx`、`lexicon.txt`、`tokens.txt` 与中文 FST）。
  启动时会校验必需文件与最小体积。

实现取舍、候选模型授权/体积对比与真实 API 核实记录见
`docs/adr/0004-offline-chinese-voice-coach.md`；素材来源与 SHA-256 见
`assets/LICENSE.md`。

## Cargo workspace

```text
crates/
  raiden-domain/   纯领域规则：安全门禁状态机、目标次数/组间休息范围钳制
  raiden-store/    可注入路径的版本化本地 JSON 存储（不依赖 Bevy）
  raiden-avatar/   无窗口的 .glb 校验、骨骼映射、加载失败回退决策与测试夹具
  raiden-voice/    无 Bevy/音频设备的语音仲裁、讲解文案、PCM→WAV 与模型校验
  raiden-pose/     无 Bevy/设备的姿态类型、SimCC 解码、CameraSource、站位自检纯逻辑
  raiden-squat/    无 Bevy/设备/时钟的确定性深蹲计数、2 秒暂停与组后三项总结规则
  raiden-app/      Bevy Windows 桌面外壳：窗口、中文字体、3D 示范、语音/摄像头接线、UI 屏幕
```

设计边界：

- `raiden-domain` 不依赖 UI、渲染、文件系统或 Bevy。
- `raiden-store` 通过构造参数接收路径，测试用临时目录模拟关闭重启。
- `raiden-avatar` 不依赖 Bevy：文件存在性、尺寸、GLB 容器、glTF 2.x、scene/mesh
  与必需骨骼的校验、回退原因与中文提示都可直接 `cargo test`。
- `raiden-voice` 不依赖 Bevy、音频设备或 OS TTS：静音/丢弃/抢占状态机、开场讲解
  文案、采样率/声道转换与 WAV 编码、模型目录校验都可用录制桩单测。
- `raiden-pose` 不依赖 Bevy、摄像头、ONNX Runtime 或系统时间：关键点/姿态类型、
  SimCC 解码、30°–45° 偏航启发式、1.5 秒连续计时、CameraSource 契约、故障注入与
  视频回放都可用合成数据单测；`LatestSlot` 证明背压只保留最新值。
- `raiden-squat` 只依赖关键点数据结构：输入是带时间戳的姿态序列，输出是
  Rep / Paused / Resumed / SetEnded 事件与组统计；同一输入必然同一输出，可直接
  用合成关键点覆盖计数、暂停、结组和三项建议。
- `raiden-app` 是唯一接触窗口、资产服务器、GPU、真实音频、Windows 摄像头与 ONNX
  Runtime 的层；3D 场景加载、骨骼绑定、程序化动画、语音播放、采集/推理线程只做接线。
- 详见 `docs/adr/0001-tech-stack.md`、`0002-workspace-and-session-store.md`、
  `0003-avatar-placeholder-and-procedural-animation.md`、
  `0004-offline-chinese-voice-coach.md`、`0005-offline-pose-and-station-check.md`、
  `0006-squat-analyzer-and-set-summary.md`。

## 外部 `.glb` 热替换与回退

- 选择文件后先读取元数据与字节，超过 64 MB 直接拒绝，不把文件读入内存。
- 必须是以 `glTF` 为魔数的 GLB 2.0 容器、JSON 可解析、包含 scene 与 mesh。
- 骨骼按名称映射：兼容 Mixamo（`mixamorig:Hips`、`LeftUpLeg`、`LeftLeg`）、
  Blender（`thigh.L`、`shin.L`、`upper_arm.L`）及常见分隔符/大小写变体。
  最低要求是 **Hips、Spine、左右大腿、左右小腿**。
- 文件缺失、损坏、版本不符、无网格或缺少上述骨骼时，界面展示具体原因
  （例如「模型骨骼不匹配，缺少：髋部、左小腿」），并自动回退到内置角色，应用不崩溃。
- 若 Bevy 在实际解析时仍失败（例如不支持的扩展），同样自动回退并提示。
- 通过校验的字节会复制到 `%APPDATA%\raiden-health\avatar-cache\` 后交给 Bevy；
  不使用任何网络请求，用户文件不进入安装目录或仓库。

## 内置素材来源与许可证

- `assets/models/placeholder-avatar.glb`：由本仓库
  `cargo run -p raiden-avatar --example generate_placeholder` 生成，约 20 KB，
  方盒人形 + 哑铃 + 17 节点骨架；**CC0-1.0**，作者与生成方式见
  `assets/LICENSE.md`。
- 不包含任何第三方动画片段。深蹲循环由 `raiden-app` 程序化驱动关节完成
  （取舍见 ADR-0003）。
- `assets/tts/vits-icefall-zh-aishell3/`：sherpa-onnx 发布的
  `vits-icefall-zh-aishell3` VITS 中文模型（icefall + AISHELL-3，Apache-2.0），
  最大文件 29.1 MiB，直接提交、不使用 Git LFS。来源、逐文件 SHA-256、授权与
  被排除的 180 MB 可选 `rule.far` 见 `assets/LICENSE.md`。
- `assets/pose/rtmpose-s_body7_256x192.onnx`：OpenMMLab RTMPose-s body7
  256×192 ONNX 模型（Apache-2.0），20.88 MiB，直接提交；来源、SHA-256 与
  SimCC 说明见 `assets/LICENSE.md` 与 ADR-0005。
- `assets/runtime/onnxruntime.dll`：Microsoft ONNX Runtime 1.31.0 win-x64
  运行时（MIT），17.25 MB，直接提交以支持构建后断网运行；通过 `load-dynamic`
  与 sherpa-onnx 隔离。
- `benchmarks/videos/person-front-360.jpg` + `person-front.frames.json`：公共领域
  全身体态肖像（Library of Congress）与 90 帧时间戳清单，共约 56 KB，仅用于
  无摄像头自动化验收；来源与 SHA-256 见 `assets/LICENSE.md`。
- 不使用 Mixamo 资产（不可再分发），不包含任何游戏提取模型，尤其《绝区零》仪玄。
  `local-assets/` 与被忽略的录音/转换视频不提交；用户自备模型不进入仓库。

## 本地存储格式

`session.json` 带有显式版本号，写入采用同目录临时文件 + 原子改名：

```json
{
  "version": 1,
  "safety_acknowledged": true,
  "preferences": {
    "target_reps": 10,
    "rest_seconds": 60
  }
}
```

- 文件缺失：使用默认值（未确认、10 次、60 秒）。
- 非法 JSON、非 UTF-8、字段越界：回退到默认值并钳制越界值，不崩溃。
- 未知版本：不猜测字段含义，回退默认值。
- 退出或修改设置时立即写入；写入失败只影响持久化，不阻断当前操作。
- 角色选择不写入 `session.json`（本轮范围）；应用重启后回到内置角色。

## 中文显示

所有文案以 UTF-8 源码直接编写。字体不打包、不联网下载，而是通过 Bevy 的
`system_font_discovery` 读取系统字体，并按以下顺序回退：

`Microsoft YaHei` → `Microsoft YaHei UI` → `SimHei` → `SimSun` → `Noto Sans CJK SC` →
`Noto Sans SC` → `Source Han Sans SC` → `WenQuanYi Micro Hei` → `PingFang SC` → 系统无衬线字体。

若界面出现方框，请安装微软雅黑、黑体或 Noto Sans CJK；启动日志会提示当前选中的中文字体。

## 自动化测试覆盖

不启动窗口即可覆盖的核心逻辑：

- 安全门禁：未勾选不能确认、勾选后确认、已确认重启后可直接开练。
- 参数范围：8–12 次、60–90 秒的构造、调整与边界钳制。
- `SessionStore`：临时目录注入与重建模拟重启、损坏 JSON/非 UTF-8/未知版本/越界回退、
  原子写入与 schema 版本。
- `raiden-avatar`：
  - 内置 GLB 通过结构校验并包含全部必需骨骼；
  - 缺失、空文件、非 GLB、截断 GLB、glTF 1.x、目录、超大文件全部回退内置角色；
  - 骨骼不匹配时中文提示列出缺失角色（髋部、左小腿等）；
  - Mixamo 与 Blender 命名均可识别，有效外部角色不触发回退；
  - 回退结果携带的字节与内置 GLB 完全一致。
- 3D 演示纯逻辑：36 秒时间线只完成一次、进度钳制与重置、4 秒循环整除；
  相机预设/拖动/缩放边界；FPS 平滑；角色缓存清理与唯一文件名。
- `raiden-voice`：
  - `VoiceCoach` 录制桩：播报中连续注入 8 条低优先级提示 → 只 `Speak` 一次、
    零 `Stop`、全部返回 `Dropped(Busy)`，不存在延迟队列；
  - 更高优先级抢占恰好一次 `Stop` + 一次 `Speak`；过期完成事件不能清掉新句；
  - 静音立即 `Stop` 且静音期间零发声；取消静音后只接受新提示；
  - 跳过/急停清空；空文本不进入后端；
  - 讲解时间线按序、单次、帧卡顿只取最新一句且不超 36 秒；
  - 8 kHz→48 kHz 重采样、单声道→立体声、16-bit WAV 头/裁剪/淡入淡出；
  - 提交的模型目录完整、缺失/截断文件被拒绝。
- `raiden-pose`：
  - 站位自检恰好 1.5 秒解锁、1.4 秒不解锁、中途丢 1 帧重置、缺膝/踝不计数、
    侧身 70° 拒绝、前斜 40° 接受、过远/出框/坐姿分别给出具体原因；
  - 非单调时间戳重置计时、已解锁后再丢帧重新上锁；
  - SimCC 峰值解码、异常输出拒绝、letterbox 逆映射；
  - VideoFileCameraSource：目录/JSON/Y4M 的时间戳、循环单调性、结束状态；
  - 无摄像头/拒权故障源的中文原因与 Windows 隐私开关指引；
  - `LatestSlot` 只保留最新值（背压为 1，不排队）。
- `raiden-squat`：
  - 正常 10 次自动结组、达到目标后多喂不再计数；
  - 最大深度不足的浅蹲尝试不计、较浅但有效的 rep 归入「略浅」建议；
  - 内扣次数、下放过快次数与平均节奏；
  - 丢帧 2.1 秒暂停一次 + 单条引导、1.9 秒不暂停、6 秒仍只一条引导、单帧丢失不破 rep；
  - 手动提前结组、重复 `end_set` 幂等、目标 8–12 钳制、同一序列重复运行完全一致。
- `raiden-app` 视频回放验收（无需摄像头）：
  - `cargo test -p raiden-app --test video_replay` 使用内置 RTMPose-s 与 90 帧基准
    清单，断言文件时间戳、8/8 关键点连续稳定、至少 1.5 秒后才解锁；
  - `cargo test -p raiden-app --test squat_benchmarks` 逐帧回放 5 段基准清单，断言
    有效次数误差 ≤ ±1、遮挡 1 次暂停 + 1 次恢复、15 个建议方向 ≥ 80% 一致、
    三条建议不含绝对 / 医疗措辞（当前 15/15 = 100%）。
- `cargo test` 默认不打开声卡。开发机可显式播放真实音频：
  `cargo test -p raiden-app real_neural_voice -- --ignored --nocapture`
  （断言 `AudioSink` 位置前进、静音后 sink 消失、取消静音后可再次播完）。

## 性能与帧率确认

演示场景刻意保持轻量：约 19 个方盒（约 228 个三角形）、2 个无阴影方向光、
无纹理、相机 MSAA 关闭、没有每帧资源分配；角色动画只写约 17 个局部 Transform。
语音模型只在后台线程加载/合成，固定讲解句合成后缓存为 `Arc<[u8]>` WAV，播放时
不重新分配大缓冲；Bevy 主线程每帧只做计时与 UI 文本更新。演示页右下角显示平滑
FPS，可直接在目标机器复测。

本次开发机为 RTX 4090（非核显），debug 构建下演示页实测约 96–108 FPS；
未在集成显卡实机确认。按场景复杂度估算，Intel UHD / AMD Vega 级核显在
1180×820、无阴影、无纹理、约 228 三角形、关闭 MSAA 的条件下应显著高于
30 FPS 验收线。请在目标核显机器上执行 `cargo run --release -p raiden-app`，
进入开场示范，读取右下角 FPS 完成最终确认。

MVP-4 姿态管线同样与渲染线程解耦：开发机 HIK 1080P USB 摄像头 1920×1080
实测单帧推理约 **9–13 ms（约 75–110 FPS）**，远超 15 FPS 验收线；MP4→Y4M
基准回放同模型约 9–11 ms/帧。debug 构建的站位页显示「采集 / 推理」两条平滑
FPS 与单帧延迟，可直接复核。实际摄像头帧率受设备曝光与 USB 带宽影响；推理
落后时采集侧只保留最新帧，不会累积延迟。

## 手动验收步骤（Windows）

1. 断开网络，执行 `cargo run -p raiden-app`，确认窗口正常打开，中文无乱码。
2. 首次启动停在安全门禁：未勾选无法进入；勾选后进入首页。
3. 首页点击「开始训练」：应进入 3D 开场示范，看到内置方盒角色 + 哑铃循环深蹲，
   底部显示进度、FPS、当前角色与「离线语音 · 神经网络 8000 Hz」。约 1 秒后应听到
   第一句中文讲解「双脚略宽于肩，哑铃竖抱在胸前。」。
4. 在第一句或第二句播报时点击「声音：开」：语音应立即停止，按钮变为「声音：关」，
   状态追加「已静音」；继续停留 10 秒，不应再听到任何提示。再次点击后，等到下一句
   时间点应恢复播报（不会重播被打断的那句）。
5. 在语音播报中点击「跳过示范」（或按 `Esc`）：语音应立即停止并进入**站位自检**；
   日志应出现「语音立即中止 …（Skipped）」。等待 36 秒自然结束也应静默进入站位自检。
6. 点击「正面视角」「侧面视角」：视角应立即切换；按住鼠标左键拖动可自由旋转，
   滚轮可缩放；拖动后预设高亮消失。
7. 用任意合规人形 `.glb` 点击「选择本地 .glb」：角色立即替换并继续播放同一套深蹲；
   点击「恢复默认角色」可切回内置角色。
8. 分别选择不存在的路径、随意改坏的 `.glb`、以及一个没有骨骼的模型：
   界面应给出明确提示并自动回到内置角色，应用不崩溃。
9. 打开 `%APPDATA%\raiden-health\avatar-cache\`：应只看到本次运行写入的缓存文件；
   仓库与安装目录中不应出现用户模型。
10. 临时把 `assets/tts/vits-icefall-zh-aishell3/` 改名，重新启动：应自动改用系统
    中文语音（状态显示「系统中文语音」）；若系统没有中文语音包，则显示
    「离线语音不可用」但示范仍可正常播放。
11. **站位自检正常路径**：站到镜头前 2–3 米，正面或前斜 30°–45°，让肩、髋、膝、
    踝全部入框。预览上应出现绿色骨架；状态显示「站位已锁定，请保持不动」并倒数；
    持续满 1.5 秒后显示「站位已确认」，「开始跟练」由灰变绿并可点击。中途走出画面
    或只露上半身，计时应清零。
12. **1.5 秒边界**：在确认后立即离开画面，再站回；不应沿用之前的计时，必须重新
    连续保持满 1.5 秒才再次解锁。
13. **无摄像头降级**：设置 `RAIDEN_CAMERA_SOURCE=fault:no-camera` 并重启，进入站位
    自检：应显示「未检测到摄像头」与设备管理器指引；「开始跟练」保持禁用，但
    「重新观看开场示范」「返回首页」可用，3D 示范与中文配音正常，不闪退。
14. **拒权降级**：设置 `RAIDEN_CAMERA_SOURCE=fault:permission-denied`：应显示
    「摄像头权限被拒绝」，并明确给出 Windows「设置 → 隐私和安全性 → 摄像头」的
    「摄像头访问 / 让桌面应用访问你的摄像头」开启方法；同样禁用跟练入口。
15. **基准视频复现**：`cargo test -p raiden-app --test video_replay -- --nocapture`
    应在无摄像头环境通过；`cargo run -p raiden-app --example pose_probe --
    --source video:benchmarks/videos/person-front.frames.json --frames 60
    --save-dir target/pose-probe` 应打印约 1.5 秒解锁并写出带骨架的 JPEG。
16. **跟练计数与自动结组**：无需真摄像头，直接回放标准基准：

    ```powershell
    $env:RAIDEN_CAMERA_SOURCE = "video:benchmarks/squat/standard.frames.json"
    $env:RAIDEN_START_SCREEN = "workout"
    cargo run -p raiden-app
    ```

    跟练页应从 0 开始递增，约 10 次后自动结组并显示「本组完成」与三条温和建议；
    不应出现「标准 / 错误 / 不达标」或医疗措辞。
17. **遮挡暂停**：把上面的路径改为 `benchmarks/squat/occlusion.frames.json`。
    第 5 次后画面全黑约 2.5 秒，状态应变为「计数已暂停」并只出现一条站位引导；
    恢复后从第 6 次继续，最终仍为 10 次、无多计。
18. **手动提前结束**：在计数中途点击「结束本组」，应立即显示「本组已提前结束」，
    有效次数保留为当前值；「再练一组」应清零并重新开始同一目标。

## 仓库与素材约定

- `Cargo.lock` 随仓库提交（这是可执行应用，不是库）；Rust 构建产物、运行日志、
  `SessionStore` 临时文件与编辑器目录不入库。
- 用户自备 `.glb` 和真实基准录像放在已忽略的 `local-assets/`、
  `benchmarks/videos/`，避免把下载/转换/录制素材误提交进历史；
  `benchmarks/videos/` 只显式放行一个 52 KB 的公共领域回放夹具及其清单。
- 确需随安装包分发的二进制资产必须放在 `assets/` 并在 `assets/LICENSE.md`
  记录作者、来源、版本与许可证；`.gitignore` 只显式放行具体文件。
- 角色缓存写在用户数据目录，不在仓库内。

## 本期不包含

- 跟练中的实时轻提示与语音 cue 仲裁界面（MVP-6）
- 多组训练会话状态机、组间休息倒计时、本地训练记录
- 多动作库、账号、云同步、订阅

MVP-5 已包含单组的有效次数计数、2 秒暂停 / 单条站位引导、手动提前结束与
组后三项总结；组间休息与多组编排留待 MVP-6。
