# raiden-health

面向居家零基础用户的 **哑铃高脚杯深蹲** 3D 示范与离线摄像头跟练 Windows 桌面应用。
MVP 采用 Rust + Bevy，全程离线、免登录、不向云端上传任何数据。

在 **MVP-7** 的三组闭环与训练结束总结页之上，本地存储已升级为 v2（#23）：
训练记录不再有 30 条上限、也不自动淘汰，趋势按单个动作最近 30 次
`assessed` 记录计算（`demo_only` 不进趋势、仍计入总量）。完成训练或中途结束
（已完成 ≥ 1 组）后展示日期时间、`2/3 组` 形式的完成组数、下蹲深度 / 膝盖方向 /
上下节奏三项整体趋势和温和建议，并自动写入
`%APPDATA%\raiden-health\history.json`；首页提供最近训练趋势入口，可展开查看最近
记录。旧版 `history.json`（version 1）读时自动迁移为 v2，下一次保存写出 v2；
第 1 组未完成即退出（0 组）不写入记录、不污染趋势，重启后完整恢复。计数、提示
仲裁与休息倒计时仍只依赖输入时间戳或帧 delta，不使用系统时钟作为规则输入。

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
首次启动会进入安全门禁；勾选确认后先走一次约 30 秒的**首次设备初检**
（见下文，任何一步都可「稍后跳过」），之后进入首页。数据保存在：

```text
%APPDATA%\raiden-health\session.json
```

## 演示流程与操作

1. 首页点击「开始训练」进入 **开场示范**（示范策略为「自动跳过」时直接进入站位自检）。
2. 示范策略读取 `session.json` 的 `training.demo_mode`（在「应用设置 → 训练偏好」修改）：
   - **完整示范**（首次练习默认）：36 秒、9 次 4 秒循环、7 句讲解；
   - **精简示范**：12 秒、3 次循环、2 句核心讲解（站姿与膝盖方向）；
   - **自动跳过**：不进入示范页，直接站位自检；
   - 任何策略下点「完整重看」都会重新播放 36 秒完整版，且**不会**改动已保存的策略。
3. 画面底部显示**与语音同一句子**的中文字幕：语音未就绪、静音或环境嘈杂时仍可跟读；
   字幕随讲了哪一句就显示哪一句，跳过后立即清空。
4. 播放控制：「暂停 / 播放」冻结或继续时间线（3D 动作、字幕、进度条一起停）；
   「0.75x 慢放」把时间线降到四分之三速度，再点「回到 1x」恢复。
5. 开场示范会同步播报讲解，均为离线合成；详见下文「离线中文语音教练」。
6. 点击「声音：开」可全局静音：当前语音立即停止，后续提示不再发声；再次点击
   恢复，之后到达的新提示会继续播报（不重播被打断的句子）；字幕不受静音影响。
7. 点击「跳过示范」或按 `Esc` 会立即停止正在播放的语音、清空字幕并进入 **站位自检**。
8. **视角**：
   - 「正面视角」「侧面视角」「前斜 45°」一键切换预设；
   - 「视角复位」回到默认正面与默认缩放；
   - 按住鼠标左键拖动可自由旋转（俯仰/水平），滚轮缩放；
   - 当前预设按钮以绿色描边显示，拖动后回到「自由」状态。
9. 点击「选择本地 .glb」打开 Windows 原生文件选择窗口，选中后立即校验并替换角色；
   「恢复默认角色」切回内置 CC0 占位角色。选择会写入 `session.json` 的
   `avatar.selected_path`，重启后自动恢复并重新校验；文件被删除或损坏时回退内置角色
   并给出具体中文原因。该字段就是后续设置页角色库共用的「当前角色」。
10. **站位自检**：摄像头预览实时显示带关键点；站到 2–3 米外，正面或前斜 30°–45°，
    让肩、髋、膝、踝全部入框并保持 1.5 秒。状态从「保持不动」变为「站位已确认」后
    「开始跟练」才解锁；少于 1.5 秒、中途丢帧或只露出上半身都会重新计时。
11. 解锁后进入 **跟练页**：实时显示「有效次数 / 目标次数」、进度条、当前一条实时轻提示
    与暂停状态；肩、髋、膝、踝任一必需点丢失超过 2 秒时计数暂停，只给一条站位引导，
    恢复后自动继续。点击「结束本组」可提前结束；达到目标次数（8–12，默认 10）也会自动
    结组。结组后自动进入 **组间休息**。
12. **组间休息**页显示 60–90 秒倒计时（默认取自首页配置）与刚结束这组的下蹲深度、
    膝盖方向、下 / 上节奏三项温和建议；点「+15 秒」延长、「提前开始下一组」立即进入
    下一组站位准备；倒计时归零也会自动进入站位准备。
13. 第 1–2 组结束后进入休息，第 3 组结束后进入 **结束总结页**：显示日期时间、
    `实际完成组数/目标组数`（如 `2/3 组`）、三项整体趋势与温和建议，并自动写入
    本地训练记录；跟练与休息全程可点「暂停」或按 `Space` 冻结计次、倒计时与语音，
    点「结束训练」或按 `Esc` 立即停止；已完成 ≥ 1 组时同样进入总结页，0 组则直接
    回首页且不写记录。恢复后从当前站姿重新开始，暂停期间的动作不会补算；静音状态
    跨页面保持。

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

## 实时轻提示、急停与三组组间休息（MVP-6）

### 实时轻提示仲裁（`raiden-cue`）

跟练中同屏最多 **1 条**实时轻提示。仲裁是纯逻辑：输入是「帧时间戳 + 当前周期 +
本帧问题集合 + 当前是否已有提示在显示 + 静音状态」，输出是「显示 / 冷却中 / 丢弃」，
不读系统时钟；同一输入序列必然产生同一结果。

- 每个深蹲周期最多 1 条；相邻提示冷却 **≥ 5 秒**（恰好 5.000 秒允许）。
- 同帧多项问题严格按 **全身失框 > 下放过快 > 膝盖内扣 > 深度不足** 裁决。
- 全身失框按帧检测，必需关键点连续缺失 500 ms 后提醒一次；其余三项在周期结束的
  `Attempt` 事件上判定，使用同一套 `SquatAnalyzer` 阈值。
- 提示默认显示 4 秒；显示期间不替换、不叠加。冷却与「每周期 1 条」独立于显示时长。
- 静音只抑制语音，不隐藏文字，也不重置冷却或周期预算；解除静音不会补播过期提示。
- 文案与优先级集中在 `crates/raiden-cue/src/{catalog,issue}.rs`，全部为温和建议，
  不使用「标准 / 错误 / 不达标」或医疗判断。

### 语音同步与延迟

显示与播报来自同一个 `CueDecision::Show`，播报仍复用 MVP-3 的
`raiden_voice::CueArbiter` / `VoiceCoach`，没有第二条播报路径：正在播报时新提示
直接丢弃、绝不排队；更高优先级可抢占；静音立即停止。延迟以「检测时间戳 → 播报开始
时间戳」测量，检测点在产生轻提示事件时记录，神经网络语音在 WAV 就绪并创建 Bevy
音频实体时记录（系统语音在 `speak` 同步开始时记录）；日志与跟练页指标行都会显示
最近一次数值。开发机实测检测 → WAV 就绪 **153.3 ms**，低于 500 ms 预算。

### 急停与暂停

跟练页与休息页都提供醒目的「暂停 / 结束训练」按钮，并支持 `Space` 暂停/继续、
`Esc` 结束训练。按钮与快捷键共用同一个 `interrupt_training` 入口：

- 暂停：计次、休息倒计时与语音立即停止，界面进入明确暂停态；
- 恢复：`SquatAnalyzer::interrupt()` 丢弃未完成的半程、重新建立站立基线，**不补算
  暂停期间的动作**，也不会把暂停时长算进下蹲/起身节奏；
- 结束：分析器与倒计时清空，提示与语音停止，返回首页。

### 三组闭环与组间休息

- 第 1、2 组结束（达到目标或手动「结束本组」）自动进入休息页；第 3 组结束进入
  「3 组训练完成」。
- `raiden-domain::RestTimer` 默认 60 秒，按配置钳制到 60–90 秒；`+15 秒`可叠加多次，
  「提前开始下一组」立即结束，倒计时归零自动进入下一组**站位准备**。
- 休息页同屏显示刚完成这组的有效次数与三项总结；暂停时倒计时停走，恢复后从剩余
  秒数继续。

### 无窗口验证

```powershell
# 仲裁矩阵 + 高密度合成序列（同帧多问题、连续帧、5 秒边界、静音、周期限制）
cargo test -p raiden-cue -- --nocapture
# 休息倒计时边界（默认/钳制/+15 叠加/提前结束/暂停不走表/0 秒）
cargo test -p raiden-domain -- --nocapture
# 三组闭环、暂停/停止、Attempt 映射与全帧失框
cargo test -p raiden-app --lib -- --nocapture
# 真实神经网络 TTS 的检测 → WAV 就绪延迟（不打开声卡）
cargo test -p raiden-app live_cue_audio_ready_latency_is_below_500ms -- --ignored --nocapture
```

完整裁决矩阵与取舍见 `docs/adr/0007-live-cue-arbitration-and-rest-flow.md`，开发机
验证记录见 `docs/validation/mvp-6/README.md`。

## 结束总结与本地训练记录（MVP-7 + #23 v2）

### 结束总结页

- 第 3 组结束，或中途「结束训练」/ `Esc` 且**已完成 ≥ 1 组**时进入总结页。
- 页面展示：本地日期时间、`2/3 组` 形式的实际完成组数、总有效次数，以及三项
  整体趋势（下蹲深度、膝盖方向、下 / 上节奏）和一句温和建议。
- 三项趋势按“较旧一半 vs 较新一半”的均值比较：变化 ≥ 5 个百分点才算趋势，
  否则显示「基本稳定」；只有 1 组时明确显示「组数还少，暂时看不出变化」。
- 写盘发生在进入总结页之前；页面会显示「已保存到本机」或写入失败提示。
- 第 1 组未完成即退出（0 组）不进入总结页、不写记录、不影响趋势。

### 本地训练记录（无上限）

- `history.json` 与 `session.json` 同目录，schema v2；写入使用同目录
  临时文件 + 原子改名。每条含 `session_group`（同一次训练共享，调用方分配）、
  `exercise_id`、可空 plan 快照、`mode`（`assessed` / `demo_only`）、逐组
  `target_reps` 与指标、`feel`、`note`。
- 只有 ≥ 1 组的动作练习才构造记录；**取消 30 条上限、不自动淘汰**，读取时按
  完成时间升序重建，重启后记录与三项趋势完整恢复。趋势只用该动作最近 30 次
  `assessed` 记录，`demo_only` 排除在趋势/平均之外、总量计数保留。
- MVP-7 的 v1 文件读时逐条迁移（`goblet_squat`、`assessed`、按时间生成
  `session_group`），下一次正常保存写 v2。
- 文件缺失回退为空历史；单条损坏只丢该条并计数；整体损坏 / 未知版本回退为空
  历史并把原文件留为 `history.json.corrupt.bak`（保留最近 3 份），不崩溃。
- 首页「最近训练趋势」卡片显示记录数、该动作最近窗口的三项平均值与趋势摘要；
  点「展开最近记录」可查看最近 10 条明细。首页内容超过窗口高度时可用鼠标滚轮滚动。
- 纯逻辑在 `raiden-history`：`TrainingHistory`（无上限追加、`session_group`
  分配）、`TrainingRecord`、`SetMetrics`、`TrendReport`。`SessionStore` 只负责
  `load_history` / `save_history` 的读写与版本兼容。

```powershell
# 无上限、0 组拒绝、分组分配、按动作趋势与 demo_only 口径（无需窗口/临时目录）
cargo test -p raiden-history -- --nocapture
# 写满 31/50/100 条可读、v1 迁移、单条/整体损坏、原子写（临时目录）
cargo test -p raiden-store -- --nocapture
# 默认节奏确定性核算：真实 standard 基准时间戳 + 示范/休息/站位常数
cargo test -p raiden-app --test session_timing -- --nocapture
```

完整口径、写盘时机与模块边界见
`docs/adr/0008-training-history-and-session-summary.md`，开发机验证记录见
`docs/validation/mvp-7/README.md`。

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
- **模型替换**：在「应用设置 → 语音教练 → 本地 VITS 模型目录」中选择文件夹即可，
  选择会写入 `session.json` 并在重启后生效；目录须包含 `model.onnx`、
  `lexicon.txt`、`tokens.txt` 与中文 FST，选择时立即校验并在无效时给出中文原因。
  优先级为「设置中选择的目录 → 环境变量 `RAIDEN_TTS_DIR` → 随包模型」：环境变量
  保留给开发调试，并在所选目录失效时兜底。
- **语音设置**：全局静音、音量（0–100%，5% 步进）与三档语速（慢 / 标准 / 略快）
  都在「语音教练」分组中修改并即时生效；开场讲解、跟练轻提示、有效次数报数、
  休息倒计时提醒四个开关互相独立，关掉一类不影响其他类别。页面常驻显示当前
  生效引擎，并提供「试听语音」按钮（静音或离线语音不可用时会直接说明原因）。

实现取舍、候选模型授权/体积对比与真实 API 核实记录见
`docs/adr/0004-offline-chinese-voice-coach.md`；素材来源与 SHA-256 见
`assets/LICENSE.md`。

## 首次设备初检（#38）

首次通过安全门禁后会出现一个约 30 秒的设备初检，用来在第一次开练前把三件事过一遍：

1. **摄像头**：枚举本机摄像头并显示仅采集预览（不加载姿态模型），同时显示设备、
   分辨率与采集帧率。没有摄像头或打不开时直接给出 #36 的中文故障说明与 Windows
   「设置 → 隐私和安全性 → 摄像头」路径，可点「重新检测摄像头」。
2. **语音**：显示当前生效引擎（本地 VITS / 系统中文语音兜底 / 加载中 / 不可用）；
   点「试听一句」用当前音量与语速播一句话。离线语音不可用时按钮置灰，并显示 #37
   的「离线语音不可用」说明。
3. **机位**：静态图示 2–3 米距离、正面与前斜 30°–45° 推荐站位，以及「全身入框」的
   取景要求；不打开摄像头。

- 每一步都能「稍后跳过」直达主应用壳；最后一步按钮变为「完成初检，进入首页」。
  完成与跳过都写入 `session.json` 的 `onboarding.done`，之后启动不再自动出现；
  只有恢复出厂设置会清除它。
- 已确认安全条款但版本落后时仍先回门禁复签，再按标记决定是否进入初检。
- 开发机复现（不打开真实摄像头、无需鼠标）：

  ```powershell
  $env:RAIDEN_CAMERA_SOURCE = "fault:no-camera"
  $env:RAIDEN_START_SCREEN = "onboarding"   # 仍需已通过安全门禁
  cargo run -p raiden-app
  ```

无窗口验证：

```powershell
cargo test -p raiden-app --lib onboarding
cargo test -p raiden-store session_store::tests
```

流程、标记字段与取舍见 `docs/adr/0016-first-run-device-check.md`，验收记录见
`docs/validation/v1-38/README.md`。

## Cargo workspace

```text
crates/
  raiden-domain/   纯领域规则：安全门禁、次数/休息范围、60–90 秒休息倒计时
  raiden-store/    可注入路径的版本化本地 JSON 存储（不依赖 Bevy）
  raiden-avatar/   无窗口的 .glb 校验、骨骼映射、加载失败回退决策与测试夹具
  raiden-voice/    无 Bevy/音频设备的语音仲裁、讲解文案、PCM→WAV 与模型校验
  raiden-pose/     无 Bevy/设备的姿态类型、SimCC 解码、CameraSource、站位自检纯逻辑
  raiden-squat/    无 Bevy/设备/时钟的确定性深蹲计数、2 秒暂停与组后三项总结规则
  raiden-cue/      无 Bevy/时钟的实时轻提示仲裁：同屏 1 条、每周期 1 条、5 秒冷却与优先级
  raiden-history/  无 Bevy/UI/时钟的无上限训练记录、分组与按动作三项趋势聚合
  raiden-app/      Bevy Windows 桌面外壳：窗口、中文字体、3D 示范、语音/摄像头接线、UI 屏幕
```

设计边界：

- `raiden-domain` 不依赖 UI、渲染、文件系统或 Bevy；休息倒计时只接收帧 delta。
- `raiden-store` 通过构造参数接收路径，测试用临时目录模拟关闭重启。
- `raiden-avatar` 不依赖 Bevy：文件存在性、尺寸、GLB 容器、glTF 2.x、scene/mesh
  与必需骨骼的校验、回退原因与中文提示都可直接 `cargo test`。
- `raiden-voice` 不依赖 Bevy、音频设备或 OS TTS：静音/丢弃/抢占状态机、开场讲解
  文案、采样率/声道转换与 WAV 编码、模型目录校验都可用录制桩单测。
- `raiden-pose` 不依赖 Bevy、摄像头、ONNX Runtime 或系统时间：关键点/姿态类型、
  SimCC 解码、30°–45° 偏航启发式、1.5 秒连续计时、CameraSource 契约、故障注入与
  视频回放都可用合成数据单测；`LatestSlot` 证明背压只保留最新值。
- `raiden-squat` 只依赖关键点数据结构：输入是带时间戳的姿态序列，输出是
  Rep / Attempt / Paused / Resumed / SetEnded 事件与组统计；同一输入必然同一输出，可直接
  用合成关键点覆盖计数、暂停、结组和三项建议。
- `raiden-cue` 只依赖 `Duration`：输入帧时间戳、周期与问题集合，输出显示/冷却/丢弃；
  同屏单条、每周期单条、5 秒冷却与优先级矩阵都在合成序列上可复现。
- `raiden-history` 只依赖 `raiden-exercise::SetSummary` 的统计值：无上限追加、
  分组分配、0 组拒绝、按动作三项趋势与温和文案都不读时钟、不写文件，可直接单测。
- `raiden-app` 是唯一接触窗口、资产服务器、GPU、真实音频、Windows 摄像头与 ONNX
  Runtime 的层；3D 场景加载、骨骼绑定、程序化动画、语音播放、采集/推理线程、三组
  状态推进、结束总结写盘与按钮/快捷键只做接线。
- 详见 `docs/adr/0001-tech-stack.md`、`0002-workspace-and-session-store.md`、
  `0003-avatar-placeholder-and-procedural-animation.md`、
  `0004-offline-chinese-voice-coach.md`、`0005-offline-pose-and-station-check.md`、
  `0006-squat-analyzer-and-set-summary.md`、
  `0007-live-cue-arbitration-and-rest-flow.md`、
  `0008-training-history-and-session-summary.md`。

## 离线视频动作解析引擎（#98）

`crates/raiden-motion-extract` 提供完全离线、零 Python 运行时、运行期零联网的
本地视频解析后台引擎，串联「区间抽帧 → 3D 姿态提取 → `raiden-motion` 滤波/单周期
切分/骨骼求解 → `.rmotion`」。详见 `docs/adr/0017-offline-video-motion-extraction.md`。

- **抽帧**：Windows 原生 Media Foundation（`IMFSourceReader`，系统自带，不打包
  ffmpeg），读取时长、分辨率与源帧率；支持对合集视频显式 `[start_sec, end_sec]`
  区间 seek 并按目标帧率（默认 30 FPS）重采样输出 RGB 帧；无法解码时返回中文提示
  （建议转 H.264 MP4）。非 Windows 平台返回明确不支持提示。
- **3D 推理**：仅使用 **Apache-2.0** 的 OpenMMLab **RTMW3D-X（RTMPose3D）ONNX**
  与仓库已有 Apache-2.0 RTMPose-s 2D 模型做单人候选；基于现有 `ort` +
  `assets/runtime/onnxruntime.dll` 离线推理，**严禁 SMPL `.pkl` 等受限资产**。
  模型路径优先级：设置目录 → `RAIDEN_POSE3D_DIR` → `%APPDATA%\raiden-health\pose3d\`
  → `<cwd>/assets/pose3d/` → 安装目录 → 源码目录；启动前校验文件存在与最小体积，
  缺失或损坏返回中文放置指引，运行期绝不联网。
- **GPU 加速与自动回退（#108）**：通过 `RAIDEN_POSE3D_EP=auto|cuda|dml|cpu`
  选择执行后端（默认 `auto`，按 CUDA → DirectML → CPU 尝试；无法识别的值回退 CPU）。
  `ort` 保持 `load-dynamic`，仓库与 release 只提交 CPU 版运行时、不提交任何 GPU
  大 DLL。需要 GPU 加速时，由用户在本机离线放置官方 MIT 许可的
  `Microsoft.ML.OnnxRuntime.DirectML`（或 `onnxruntime-win-x64-gpu`）运行时的
  `onnxruntime.dll` 及同目录伴随 DLL（例如 `onnxruntime_providers_shared.dll`、
  `DirectML.dll`）到 `%APPDATA%\raiden-health\onnxruntime\`（或
  `%LOCALAPPDATA%\raiden-health\onnxruntime\`），也可用
  `RAIDEN_ORT_RUNTIME_DIR` / `RAIDEN_ORT_DYLIB` 指向外置目录/单个 DLL。GPU 注册、
  初始化失败或推理期间 OOM/设备丢失会自动平滑回退 CPU，界面与日志显示中文状态；
  运行期绝不联网下载 DLL 或模型。
- **流水线吞吐（#108）**：WMF 解码线程与 3D 推理线程通过容量 4 的有界
  `crossbeam_channel` 重叠 I/O 与计算并施加背压；裁剪/缩放/NCHW 归一化预计算映射
  并复用 tensor 缓冲（`TensorRef` 零拷贝送入 ORT）；2D 候选框检测每 6 帧刷新一次，
  非关键帧复用平滑跟踪框，避免每帧 3 次全帧人体检测。Worker 进度事件与第 2 步
  「后台解析」进度页展示当前实际加速后端（`GPU · CUDA` / `GPU · DirectML` /
  `CPU`）、中文状态说明、实时处理 `fps` 与预计剩余时间 `ETA`；取消后立即 drop
  ONNX 会话与缓冲，释放显存/内存。
- **模型体积策略**：RTMW3D-X ONNX 约 352 MiB，过大而不提交仓库/不打包进 release；
  需在本机离线放置
  `rtmw3d-x_8xb64_cocktail14-384x288-b0a0eab7_20240626.onnx`（或别名
  `pose3d.onnx`）到上述任一目录，例如 `%APPDATA%\raiden-health\pose3d\`，或设置
  `RAIDEN_POSE3D_DIR` 指向该目录。模型卡来源为 OpenMMLab MMPose RTMPose3D
  （Apache-2.0），与 #96 `raiden-motion` 配合使用。
- **单人主目标与诊断**：全帧 + 左右重叠窗口提出候选框，`PersonTracker` 按面积/
  画面中心/置信度/跨帧 IoU 与中心连续性选择并平滑主目标；对无人体、低置信度、
  严重遮挡、缺失/损坏模型与损坏视频均输出清晰中文诊断。
- **后台 Worker**：`ExtractionTask::spawn(ExtractionRequest)` 用后台线程 +
  `crossbeam_channel` 回报 `Preparing / Decoding / PoseInference / Solving` 阶段、
  百分比进度、实际加速后端、实时 `fps` 与 `ETA`；`cancel()` 立即中止并释放 Media
  Foundation 解码器、ONNX 会话与内存，终态发送 `Completed` / `Cancelled` /
  `Failed` 事件，不阻塞 UI 主线程。
- **开发者实测工具**（不参与打包）：

  ```powershell
  # 只读探测元数据与切片抽帧（不加载模型）
  cargo run -p raiden-motion-extract --example extract_video -- `
    --video <本地视频.mp4> --probe --start 10 --end 10.5

  # 端到端离线解析并输出 .rmotion（模型放在本地目录或 RAIDEN_POSE3D_DIR）
  cargo run --release -p raiden-motion-extract --example extract_video -- `
    --video <本地视频.mp4> --start 10 --end 22 --output "$env:TEMP\clip.rmotion" `
    --model-dir <含 RTMW3D-X ONNX 的本地目录>

  # 强制 CPU / 指定 DirectML 做 GPU 对比（默认 auto）
  $env:RAIDEN_POSE3D_EP = 'cpu'   # 或 'dml' / 'cuda' / 'auto'
  ```

  视频、抽帧图片、模型与 `.rmotion` 都只保存在本机临时/用户目录，绝不提交仓库。

## 外部 `.glb` 热替换与回退

- 选择文件后先读取元数据与字节，超过 64 MB 直接拒绝，不把文件读入内存。
- 必须是以 `glTF` 为魔数的 GLB 2.0 容器、JSON 可解析、包含 scene 与 mesh。
- 骨骼按名称映射：兼容 Mixamo（`mixamorig:Hips`、`LeftUpLeg`、`LeftLeg`）、
  Blender（`thigh.L`、`shin.L`、`upper_arm.L`）、Rigify 变形骨（`DEF-thigh.L`、
  `DEF-spine.003`，不匹配 `ORG-`/`MCH-` 控制骨）、MMD 日文骨骼名（`腰`、`上半身`、
  `上半身2`、`足D.L`、`ひざ.L`、`足首.L`）及常见分隔符/大小写/全角字符变体。
  最低要求是 **Hips、Spine、左右大腿、左右小腿**；同名候选优先 `skins[].joints`
  中实际承载蒙皮权重的变形骨（如 MMD `D` 骨、Rigify `DEF-` 骨）。
- 文件缺失、损坏、版本不符、无网格或缺少上述骨骼时，界面展示具体原因
  （例如「模型骨骼不匹配，缺少：髋部、左小腿」），并自动回退到内置角色，应用不崩溃。
- 若 Bevy 在实际解析时仍失败（例如不支持的扩展），同样自动回退并提示。
- glTF 2.0 允许 accessor 同时省略 `bufferView` 与 `sparse`（表示全零初始化，Blender 导出的零值形变目标常见）；这类合法文件写入缓存副本前会把该类 accessor 物化为显式全零 `bufferView`，交给 Bevy 的 glTF loader 正常加载，用户原文件不被修改。
- 通过校验的字节会复制到 `%APPDATA%\raiden-health\avatar-cache\` 后交给 Bevy；
  不使用任何网络请求，用户文件不进入安装目录或仓库。
- 开场示范、3D 动作详情与跟练页的 3D 节奏伴练小窗统一通过同一解析入口读取当前角色：
  `avatar.selected_path` 有效时优先使用本地文件，缺失或损坏时给出中文原因并回退内置角色；
  运行中当前角色变化时，已打开的 3D 舞台或伴练小窗会立即重载。
- 选择（或「恢复默认角色」）会立即写入 `session.json` 的 `avatar.selected_path`，
  重启后自动恢复并在进入示范页时重新校验；缓存文件是本机运行期产物，缓存管理由角色库
  专票交付。该字段是示范页与后续设置页角色库共用的唯一「当前角色」。

## 人物 NPR 渲染（bevy_hoyo_npr main 分支）

- **依赖与离线**：`bevy_hoyo_npr = { git = "https://github.com/Hoyo-Dev/bevy-hoyo-npr",
  branch = "main" }`（MIT OR Apache-2.0，上游暂未打新 tag），`Cargo.lock` 钉在 commit
  `ffb80e77095c8fc34564ac565a5a60b976097d82`。只有 `cargo build` / `cargo fetch`
  在构建期从 GitHub 拉取该仓库；应用运行期仍然完全离线，没有新增运行期下载或脚本。
  `deny.toml` 的 `[sources]` 仅额外 `allow-git` 这一个仓库；`allow-registry`、
  licenses / advisories 白名单与 `RUSTSEC-2026-0543` ignore 均未放宽。
- **画面接入**：开场示范、3D 动作详情、跟练页 3D 节奏伴练小窗统一接入
  `AnimeCharacterPlugin`。三处相机都挂 `AnimeCameraPreset`
  （`enable_contact_shadows: false`，特写不启用接触阴影）、
  `AnimeQualityPreset::PcHigh`、`Msaa::Off`、`Tonemapping::Linear`、
  `DepthPrepass`、`NormalPrepass`。主光 / 补光从 8500 / 2400 lx 调到
  **3000 / 800 lx**，用全局 `GlobalAmbientLight`（约 180）补柔和环境光，避免
  Linear tonemapping 下 PBR 地面／道具爆白而 NPR 角色无损耗。默认档
  `PcHigh`；若低端机需要进一步降级，可切到 `MobileMedium` / `WebLow`。
- **材质适配层**（`crates/raiden-app/src/avatar/npr.rs`）：场景中非舞台的 glTF
  `StandardMaterial` 网格在渲染前换成 `AnimeCharacterMaterial`
  （Genshin Classic 预设）并加 `AnimeOutline` + `AnimeOutlineSettings{width: 1.25}`：
  - 源材质有 `base_color_texture` 时直接复用；没有时由 `base_color` 生成 1×1
    sRGB 贴图，保留内置占位角色六种颜色和外部模型的材质色；
  - 缺失的 NPR 贴图槽位走程序化中性回退：1×1 Linear `ILM`（R=0 关高光、G=1
    阴影权重、B=1、A=0.5 表示 Ramp zone 2）与 256×10 Linear RGBA8 昼夜 `Ramp`
    （ClampToEdge、无 Mipmap）；不写用户文件；
  - 材质名含 `face` / `顔` / `脸` 的走 Face 类型，`packed_map_b`（`FaceSDF`）
    留空由库的白色 fallback 贴图求值（不会进入面阴影，不崩、不黑屏）；其余统一
    Body / Unused。`alphaMode` 映射 Opaque / Mask(cutoff) / Blend，`doubleSided`
    透传给 `with_double_sided`；
  - 描边调色板用 `with_outline_palette_srgb_scaled` 的 5 色 Genshin 色板（sRGB
    解码后整体 0.72 压暗）。
- **`_SMOOTH_NORMAL` 运行期补齐**：适配器不再预先调用 `apply_smooth_normals`，直接把
  网格交给库，由库在运行期插入 `_SMOOTH_NORMAL`；上游 `ffb80e7` 已跟踪 outline
  pipeline 的顶点布局 / pipeline / slab / binding / batching 状态，运行期 stride
  从 24 变为 40 后会自动重排并重特化，实测无棕色尖刺或异常描边。内置占位模型无
  UV/TANGENT，库按对象空间平滑法线回退并打印 `ANIME_SMOOTH_NORMAL_NO_BASIS`
  （约 13 条 WARN / 3D 场景，无 ERROR 或 panic）。
- **`GltfLoader` 零重复注册 WARN**：`app.rs` 在 `DefaultPlugins` 上预先
  `GltfPlugin::default().add_custom_vertex_attribute(SMOOTH_NORMAL_ATTRIBUTE_NAME,
  smooth_normal_attribute()).add_custom_vertex_attribute("SMOOTH_NORMAL",
  smooth_normal_attribute())`（同时覆盖 `_SMOOTH_NORMAL` 与 gltf-json 去掉前导下划线的
  查找键），并以 `AnimeCharacterPlugin::without_gltf_loader_override()` 挂载渲染插件；
  启动日志实测不再出现 `GltfLoader` 重复注册 WARN，`_SMOOTH_NORMAL` 正常加载。
- **兼容与回退**：外部模型缺失/损坏/骨骼不匹配仍沿 #35/#77 入口给出中文原因并
  回退内置角色；有效但无 Hoyo 贴图的外部 `.glb`（含仓库合成夹具
  `crates/raiden-avatar/tests/fixtures/synthetic-external.glb`）正常渲染。
- **测试与验证**：`cargo test -p raiden-app --lib npr`（材质计划、缺失贴图回退、
  alpha/double-sided、合成外部夹具、场景灯光上限）；无窗口完整验证、GUI 截图与
  实测数据见 `docs/validation/hoyo-npr/README.md`。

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

`session.json` 为 schema v2，按 `safety / onboarding / training / camera / voice / avatar / ui`
分区，写入采用同目录临时文件 + 原子改名：

```json
{
  "version": 2,
  "safety": {
    "acknowledged": true,
    "policy_version": 1,
    "acknowledged_version": 1
  },
  "onboarding": { "done": false },
  "training": {
    "sets": 3,
    "target_reps": 10,
    "rest_seconds": 60,
    "inter_exercise_rest_seconds": 90,
    "demo_mode": "full",
    "auto_countdown": true,
    "companion_window": true
  },
  "camera": { "device_id": null, "mirror": true, "show_keypoints": false, "show_reference_frame": true, "show_debug_metrics": false },
  "voice": { "muted": false, "volume": 0.8, "rate": "normal", "demo_voice": true, "live_cue_voice": true, "rep_count_voice": true, "rest_voice": true, "vits_dir": null },
  "avatar": { "selected_path": null, "cached_file": null },
  "ui": { "fullscreen": false, "fullscreen_on_workout": true, "large_text": false }
}
```

- 文件缺失：使用分区默认值（未确认、10 次、60 秒、未看过首次设备初检）。
- `onboarding.done` 是「是否已经看过首次设备初检」的唯一真值：完成与「稍后跳过」
  都写同一个值，回访用户直接进入主壳；只有恢复出厂设置会清除它（ADR-0016）。
- v1 文件读时迁移：`safety_acknowledged` → `safety.acknowledged` 且
  `acknowledged_version = 0`，`preferences` → `training`；下一次保存写 v2。
  安全复签拦截（已确认版本落后时重新门禁）由 #25 实现，本期只落字段。
- 非法 JSON、非 UTF-8、未知版本：回退默认值，并把原文件留为
  `session.json.corrupt.bak`（保留最近 3 份）；越界字段钳制，不崩溃。
- 退出或修改设置时立即写入；写入失败只影响持久化，不阻断当前操作。

训练记录单独保存在同目录的 `history.json`（schema v2，原子写入）：

```json
{
  "version": 2,
  "records": [
    {
      "session_group": 1,
      "started_at_unix_seconds": 1796632700,
      "finished_at_unix_seconds": 1796632800,
      "exercise_id": "goblet_squat",
      "plan": null,
      "mode": "assessed",
      "completed_sets": 2,
      "total_sets": 3,
      "sets": [
        {
          "target_reps": 10,
          "reps": 10,
          "values": [0.8, 0.1, 0.0],
          "average_phase_seconds": [1.9, 1.1]
        }
      ],
      "feel": null,
      "note": null
    }
  ]
}
```

- 只有完成 ≥ 1 组的动作练习才写入；0 组退出不产生记录。
- 无上限、不自动淘汰；`plan.day_index` 存 0 起始序号，UI 展示时 +1。
- v1 文件读时迁移为上表结构（`started_at = finished_at`），下一次保存写 v2。
- 单条损坏只丢该条；整体损坏回退为空历史并留 `history.json.corrupt.bak`。
- 三项趋势不落盘，读取后由原始分组指标按同一套纯函数重算。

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
  - Mixamo、Blender、Rigify `DEF-` 与 MMD 日文命名均可识别，有效外部角色不触发回退，同名候选优先承载权重的变形骨；
  - 回退结果携带的字节与内置 GLB 完全一致。
- 3D 演示纯逻辑：
  - 示范分级：完整策略 → 36 秒 / 7 句、精简策略 → 12 秒 / 2 句、自动跳过无节目；
    「完整重看」始终为 36 秒 / 7 句且不改变已存策略；
  - 播放控制：暂停冻结时间线、恢复不补算、0.75x 把 12 秒实际时间推进 9 秒、
    速率钳制、切换节目单后时钟归零；
  - 字幕来源：字幕与语音读同一条 `NarrationLine`（完整/精简共用文本常量），
    过迟的句子只显示不播报，跳过/Esc 后字幕清空；
  - 相机预设（正面 / 侧面 / 前斜 45°）与「视角复位」、拖动/缩放边界；FPS 平滑；
    角色缓存清理与唯一文件名；持久化角色路径映射与缺失/损坏回退中文原因。
- `raiden-voice`：
  - `VoiceCoach` 录制桩：播报中连续注入 8 条低优先级提示 → 只 `Speak` 一次、
    零 `Stop`、全部返回 `Dropped(Busy)`，不存在延迟队列；
  - 更高优先级抢占恰好一次 `Stop` + 一次 `Speak`；过期完成事件不能清掉新句；
  - 静音立即 `Stop` 且静音期间零发声；取消静音后只接受新提示；
  - 跳过/急停清空；空文本不进入后端；
  - 讲解时间线按序、单次、帧卡顿只取最新一句且不超 36 秒；
  - 精简讲解 2 句 / 12 秒，且两句文本与完整稿逐字一致；
  - 字幕与播报共用同一句；过迟只显示不播报；清空后台词消失；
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
  - 手动提前结组、重复 `end_set` 幂等、目标 8–12 钳制、同一序列重复运行完全一致；
  - 每个完成周期先发 `Attempt`（含深度不足/过快/内扣标记）再发 `Rep`；`interrupt()`
    保留已计次数并丢弃半程。
- `raiden-cue`：
  - 同帧 2–4 个问题与全部两两组合的优先级裁决；
  - 连续 60 帧只显示 1 条，显示中不替换；
  - 同一周期多次触发仍只 1 条；不同周期 4.999 秒拒绝、5.000 秒允许；
  - 静音时仍显示但 `speak=false`，不重置冷却或周期预算；解除静音不补播；
  - 2,000 帧高密度序列的不变量检查；时间戳倒退重置时间线。
- `raiden-history`：
  - 0 组 / 0 分组记录无法构造、`push` 拒绝；1 组写入并显示 `1/3 组`；
  - 无上限：连续 100 条全部保留；乱序输入按完成时间重排；
  - 会话内与该动作最近 30 次 `assessed` 历史的三项趋势（变好 / 稳定 / 回落 /
    数据不足）；`demo_only` 只计总量、不进趋势与平均；
  - 指标越界与 NaN/Infinity 钳制；公开文案不含绝对或医疗措辞。
- `raiden-store` 训练记录文件：
  - 缺失回退为空历史；单条损坏只丢该条，整体损坏留 `.corrupt.bak`（最近 3 份）；
  - 写满 31/50/100 条全部可读；重启后记录与三项趋势一致；
  - v1 fixture 迁移（按时间生成 `session_group`，下一次保存写 v2）；
  - 越界字段钳制、原子写入无临时文件残留，残缺临时文件不成为正式文件。
- `raiden-domain`：休息倒计时默认 60 秒、60–90 钳制、tick 到 0、+15 叠加多次、
  提前结束、暂停不走表、剩余秒数向上取整。
- `raiden-app`：
  - 三组闭环：第 1/2 组结束进入休息、倒计时归零/提前开始进入下一组、第 3 组完成；
  - 暂停冻结计数与休息倒计时、恢复丢弃半程；结束阻止后续帧与结组；
  - `Attempt` 标记按优先级映射为轻提示；全身失框 500 ms 后只发一条 Critical 提示；
  - 静音保留视觉提示但不产生待播语音；暂停清空可见提示；
  - 0 组退出不产生记录、1 组产生 `1/3 组`、3 组产生 `3/3 组`；
  - 示范策略：完整/精简进入示范页、自动跳过进入站位自检、重看请求只消费一次；
  - 「当前角色」写入 `session.json` 并在重启后恢复，恢复内置时清空路径；
  - 结束总结写盘与首页趋势读取共用同一份纯 `TrainingHistory`；
  - 时间戳格式化与记录行文案；默认节奏模型 332.5 秒落在 270–360 秒内。
- `raiden-app` 视频回放验收（无需摄像头）：
  - `cargo test -p raiden-app --test video_replay` 使用内置 RTMPose-s 与 90 帧基准
    清单，断言文件时间戳、8/8 关键点连续稳定、至少 1.5 秒后才解锁；
  - `cargo test -p raiden-app --test squat_benchmarks` 逐帧回放 5 段基准清单，断言
    有效次数误差 ≤ ±1、遮挡 1 次暂停 + 1 次恢复、15 个建议方向 ≥ 80% 一致、
    三条建议不含绝对 / 医疗措辞（当前 15/15 = 100%）；
  - `cargo test -p raiden-app --test session_timing` 回放 standard 基准的 10 次动作
    时间戳，与 36 秒示范、2×60 秒休息、3×1.5 秒站位合成默认总时长，断言落在
    4.5–6 分钟。
- `cargo test` 默认不打开声卡。开发机可显式播放真实音频：
  `cargo test -p raiden-app real_neural_voice -- --ignored --nocapture`
  （断言 `AudioSink` 位置前进、静音后 sink 消失、取消静音后可再次播完）。

## 性能与帧率确认

演示场景刻意保持轻量：约 19 个方盒（约 228 个三角形）、2 个无阴影方向光、
无纹理、相机 MSAA 关闭、没有每帧资源分配；角色动画只写约 17 个局部 Transform。
语音模型只在后台线程加载/合成，固定讲解句合成后缓存为 `Arc<[u8]>` WAV，播放时
不重新分配大缓冲；Bevy 主线程每帧只做计时与 UI 文本更新。演示页右下角显示平滑
FPS，可直接在目标机器复测。

本次开发机为 RTX 4090（非核显），debug 构建下 MVP-7 集中核对采样：

- 开场示范 3D：平滑 **62 / 94 / 82 FPS**（每 5 秒一条日志，1180×820）；
- 跟练与休息 UI：平滑 **68–83 FPS**；
- 姿态推理：**37.4–37.7 FPS**，单帧 **10–13 ms**（`fast` 基准 15 FPS 回放）；
- 实时提示检测 → 播报开始：**16–186 ms**（首条含模型冷启动）。

均高于 30 FPS / 15 FPS / 500 ms 验收线。owner 2026-12-06 已决定不再要求专门的
核显机器，因此本轮以开发机核对通过为准；按场景复杂度估算，Intel UHD / AMD Vega
级核显在 1180×820、无阴影、无纹理、约 228 三角形、关闭 MSAA 的条件下仍应高于
30 FPS，但未在集成显卡实机复测，作为风险保留。

MVP-4 姿态管线同样与渲染线程解耦：开发机 HIK 1080P USB 摄像头 1920×1080
实测单帧推理约 **9–13 ms（约 75–110 FPS）**，远超 15 FPS 验收线；MP4→Y4M
基准回放同模型约 9–11 ms/帧。debug 构建的站位页显示「采集 / 推理」两条平滑
FPS 与单帧延迟，可直接复核。实际摄像头帧率受设备曝光与 USB 带宽影响；推理
落后时采集侧只保留最新帧，不会累积延迟。

MVP-7 新增每 5 秒一行的 `性能采样：…` 日志，包含当前屏幕、平滑 FPS、采集/推理
FPS、单帧延迟与最近提示延迟，便于在无截图的情况下留下验收证据；完整数字与测量
方法见 `docs/validation/mvp-7/README.md`。

#29（示范分级、播放控制、字幕与角色持久化）的无窗口用例清单与 GUI 短冒烟记录见
`docs/validation/v1-29/README.md`。

#31（动作清单与 3D 动作详情）的验收记录见 `docs/validation/v1-31/README.md`；
开发机可用 `RAIDEN_START_SCREEN=plan` 或 `RAIDEN_START_SCREEN=detail` 直接打开对应页面
（同样先过安全门禁）。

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
16. **跟练计数、实时提示与自动休息**：无需真摄像头，直接回放标准基准：

    ```powershell
    $env:RAIDEN_CAMERA_SOURCE = "video:benchmarks/squat/standard.frames.json"
    $env:RAIDEN_START_SCREEN = "workout"
    cargo run -p raiden-app
    ```

    跟练页应从 0 开始递增，约 10 次后自动进入**组间休息**：显示「第 1 / 3 组已完成」、
    约 01:00 的倒计时与三条温和建议；不应出现「标准 / 错误 / 不达标」或医疗措辞。
17. **休息操作**：点「+15 秒」倒计时应增加 15 秒且可连续叠加；点「提前开始下一组」
    应立即进入**第 2 / 3 组站位准备**；若不操作，倒计时归零也会自动进入站位准备。
18. **遮挡与实时提示**：把路径改为 `benchmarks/squat/occlusion.frames.json`。第 5 次后
    画面全黑，约 0.5 秒后应出现一条「看不到完整身体了…」轻提示（同屏仅一条）；
    超过 2 秒计数暂停并只出现一条站位引导；恢复后从第 6 次继续，最终仍为 10 次。
19. **下放过快 / 内扣 / 浅蹲提示**：分别用 `fast`、`valgus`、`shallow` 基准进入跟练。
    每个下蹲周期最多出现一条对应提示，相邻两条间隔不小于 5 秒；同时存在多项问题时
    应按「全身失框 > 下放过快 > 膝盖内扣 > 深度不足」只显示最高优先级的一条。
20. **暂停**：跟练中点「暂停」或按 `Space`，计次、休息倒计时（若在休息页）与语音
    应立即停止，界面显示「训练已暂停」。再按 `Space` 或点「继续训练」恢复；恢复后
    不会补算暂停期间的动作。
21. **结束训练**：点「结束训练」或按 `Esc`，应立刻停止计次、倒计时和语音并回到首页；
    返回后不应再听到跟练提示。
22. **三组闭环**：完成第 1 组 → 休息 → 第 2 组 → 休息 → 第 3 组；第 3 组结束后应显示
    「3 组训练完成」与「返回首页」，不会在第 3 组后继续倒计时。
23. **静音与提示同步**：在跟练页点「声音：关」后，实时提示文字仍会出现，但不应发声；
    解除静音后，新提示在冷却结束后正常播报（不重播静音期间的旧提示）。
24. **延迟证据**：运行
    `cargo test -p raiden-app live_cue_audio_ready_latency_is_below_500ms -- --ignored --nocapture`，
    应打印 `live cue detected -> clip ready` 且毫秒数 < 500；GUI 日志中也会出现
    `实时提示端到端延迟：… ms`。
25. **结束总结页**：完成第 3 组后应直接进入总结页，显示本地日期时间、`3/3 组`、
    三项整体趋势与温和建议，并显示「已保存到本机」；跟练页不应再停留在旧浮层。
26. **中途结束**：在第 1 组完成后点「结束训练」或按 `Esc`，总结页应显示 `1/3 组`；
    若在第 1 组尚未完成时退出，应直接回首页，且 `%APPDATA%\raiden-health\history.json`
    不新增记录。
27. **首页趋势入口**：回到首页应看到「最近训练趋势」卡片、记录数、三项平均值与
    趋势摘要；点「展开最近记录」显示最近 10 条明细，再点收起。重启应用后记录数、
    明细和趋势保持不变；累计超过 30 条后仍全部保留（趋势只取该动作最近 30 次）。
28. **动作清单**：进入「运动计划」应看到二级 Tab 与五张动作卡片，每张都有目标肌群、
    器械、推荐机位、单次预计时长与累计完成次数；只有「哑铃高脚杯深蹲」可点击，其余
    四张显示「尚未提供」且点击不进入详情。完成一次深蹲练习后重新打开，该卡累计次数
    应加一；`demo_only` 记录同样计入。
29. **3D 详情**：点开深蹲进入详情，左侧示范角色应循环演练；拖动可旋转、滚轮可缩放，
    「正面视角」「侧面视角」「前斜 45°」与「视角复位」应立即生效；「暂停」冻结动画，
    「0.75x 慢放」让同一段动作变慢，「回到 1x」恢复正常。
30. **详情文案**：右侧应显示动作要点、温和注意点、推荐站位示意与「本动作不评估的
    项目」，其中包含「躯干后仰」；不出现「标准 / 错误 / 不达标」或医疗措辞。
31. **两个出口**：点「仅观看示范」应停留在详情页并给出温和提示；点「直接开始单次训练」
    应进入示范或站位页，跟练页的组数 / 目标次数 / 组间休息与详情页所选参数一致。

## 发布 / Release

V1 发布包由 `.github/workflows/release.yml` 与 `tools/release/package.ps1` 统一产出，不再手工拼目录。

### 触发方式

- **手动触发**：在 GitHub 仓库页面进入 **Actions → Release → Run workflow**，填写版本标签（默认 `v1.0.0`），`publish` 保持 `true` 会同时创建 GitHub Release；改成 `false` 则只构建并上传 artifact。注意 `workflow_dispatch` 只在默认分支可见，PR 分支无法端到端触发。
- **推送 tag**：推送 `v*` 标签会自动触发，例如：

  ```powershell
  git tag v1.0.0
  git push origin v1.0.0
  ```

workflow 在 `windows-latest` 上执行：checkout → stable Rust 工具链 → `Swatinem/rust-cache@v2` → `cargo build --release --locked -p raiden-app` → `tools/release/package.ps1` → 上传 artifact → `gh release create`（或对已有 Release 用 `gh release upload --clobber` 更新）附加 zip 与 `.sha256`。`sherpa-onnx-sys` 在构建期下载预编译静态库与 `ci.yml` 相同，属于构建期网络访问；打出的应用运行期完全离线。

### 产出物

- **Artifact**：`raiden-health-<version>-win64`，包含 `raiden-health-<version>-win64.zip` 与 `raiden-health-<version>-win64.zip.sha256`。
- **GitHub Release 附件**（`publish=true` 或推送 tag 时）：同样两个文件；Release 说明包含构建 commit 与 zip 校验值。
- **zip 根目录**（ASCII 文件名，直接解压即用）：
  - `raiden-health.exe`
  - `assets/`：`models/`、`pose/`、`runtime/onnxruntime.dll`、`tts/` 全套与 `LICENSE.md`
  - `docs/adr/`、`docs/validation/`（只带 `mvp-*` 与 `v1-*`；markdown 始终保留，图片受 10 MiB 上限约束，被跳过的文件记录在 `BUILD_INFO.txt`）
  - `README.md`、`BUILD_INFO.txt`（commit SHA、rustc 版本、UTC 构建时间、逐文件 SHA-256 清单）
  - `ACCEPTANCE.md`（由仓库 `docs/release/ACCEPTANCE.md` 复制，即 V1 验收清单）
- **明确排除**：`target/`、`benchmarks/`、`.git/`、`examples/`、任何 `session.json` / `plans.json` / `history.json`、任何用户 `.glb` 与角色缓存。

### 本地仅打包

先构建，再调用同一个打包脚本（零外部依赖，PowerShell 5.1+ / 7+ 均可）：

```powershell
cargo build --release --locked -p raiden-app
pwsh ./tools/release/package.ps1 -Version v1.0.0 -OutputDir dist/release
```

产出：

```text
dist/release/staging/raiden-health-v1.0.0-win64/   # staging 目录
dist/release/raiden-health-v1.0.0-win64.zip
dist/release/raiden-health-v1.0.0-win64.zip.sha256
```

可选参数：`-IncludeDocs:$false` 不带 docs；`-ExePath target/debug/raiden-health.exe` 用 debug 构建快速验证打包流程；`-MaxValidationDocsBytes 10485760` 调整 docs/validation 体积上限；`-CommitSha <sha>` 覆盖 `BUILD_INFO.txt` 中的 commit（默认取 `GITHUB_SHA` 或 `git rev-parse HEAD`）。

校验 zip：

```powershell
Get-FileHash .\dist\release\raiden-health-v1.0.0-win64.zip -Algorithm SHA256
Get-Content .\dist\release\raiden-health-v1.0.0-win64.zip.sha256
```

本地验证建议：解压 zip 到全新临时目录，确认根目录文件树与 `BUILD_INFO.txt` 哈希清单一致、不含 `benchmarks/` 与用户数据，再按包内 `ACCEPTANCE.md` 从解压根目录启动 `raiden-health.exe`。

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

- 多动作库、账号、云同步、订阅
- 跨设备/云端趋势对比、训练计划生成、医疗或康复建议

MVP-7 已包含实时轻提示、语音同步、暂停/结束、三组组间休息、结束总结页与本地
训练记录；#23 起记录为无上限 v2。更长周期的计划编排与多动作库不在本期范围。
