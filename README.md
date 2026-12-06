# raiden-health

面向居家零基础用户的 **哑铃高脚杯深蹲** 3D 示范与离线摄像头跟练 Windows 桌面应用。
MVP 采用 Rust + Bevy，全程离线、免登录、不向云端上传任何数据。

当前分支完成的是 **MVP-3**：在 MVP-2 的「首页 → 3D 开场示范 → 准备阶段」闭环上，
加入完全离线的中文语音教练（神经网络 TTS 默认、Windows 系统语音兜底）、全局静音、
跳过/退出即刻静默，以及可单测的防叠音仲裁。摄像头姿态识别与完整训练会话仍留待
后续里程碑。

## 运行

环境要求：Windows 10/11、Rust stable（Bevy 0.20 要求 rustc ≥ 1.97.1）。

```powershell
cargo run -p raiden-app
```

发布构建（建议用于帧率验收）：

```powershell
cargo run --release -p raiden-app
```

首次启动会进入安全门禁；勾选确认后进入首页。数据保存在：

```text
%APPDATA%\raiden-health\session.json
```

## 演示流程与操作

1. 首页点击「开始训练」进入 **开场示范**。
2. 内置示范角色与哑铃循环演示高脚杯深蹲，底部显示进度、FPS、当前角色与
   「离线语音 · 神经网络 8000 Hz」状态。示范持续 36 秒（9 次 4 秒循环），
   播放完毕自动进入「准备阶段」。
3. 开场示范会同步播报 7 句短讲解（站姿、下蹲、膝盖方向、深度、起身、核心、
   准备开始），均为离线合成；详见下文「离线中文语音教练」。
4. 点击「声音：开」可全局静音：当前语音立即停止，后续提示不再发声；再次点击
   恢复，之后到达的新提示会继续播报（不重播被打断的句子）。
5. 点击「跳过示范」或按 `Esc` 会立即停止正在播放的语音并进入准备阶段。
6. **视角**：
   - 「正面视角」「侧面视角」一键切换预设；
   - 按住鼠标左键拖动可自由旋转（俯仰/水平），滚轮缩放；
   - 当前预设按钮以绿色描边显示，拖动后回到「自由」状态。
7. 点击「选择本地 .glb」打开 Windows 原生文件选择窗口，选中后立即校验并替换角色；
   「恢复默认角色」切回内置 CC0 占位角色。无需修改代码或重新编译。
8. 准备阶段可「重新观看开场示范」或返回首页；静音状态跨页面保持。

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
  raiden-app/      Bevy Windows 桌面外壳：窗口、中文字体、3D 示范、语音接线、UI 屏幕
```

设计边界：

- `raiden-domain` 不依赖 UI、渲染、文件系统或 Bevy。
- `raiden-store` 通过构造参数接收路径，测试用临时目录模拟关闭重启。
- `raiden-avatar` 不依赖 Bevy：文件存在性、尺寸、GLB 容器、glTF 2.x、scene/mesh
  与必需骨骼的校验、回退原因与中文提示都可直接 `cargo test`。
- `raiden-voice` 不依赖 Bevy、音频设备或 OS TTS：静音/丢弃/抢占状态机、开场讲解
  文案、采样率/声道转换与 WAV 编码、模型目录校验都可用录制桩单测。
- `raiden-app` 是唯一接触窗口、资产服务器、GPU 与真实音频的层；3D 场景加载、
  骨骼绑定、程序化动画与语音播放只做接线。
- 详见 `docs/adr/0001-tech-stack.md`、`0002-workspace-and-session-store.md`、
  `0003-avatar-placeholder-and-procedural-animation.md`、
  `0004-offline-chinese-voice-coach.md`。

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
- 不使用 Mixamo 资产（不可再分发），不包含任何游戏提取模型，尤其《绝区零》仪玄。
  `local-assets/` 与 `benchmarks/videos/` 保持忽略，用户自备模型不提交。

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

## 手动验收步骤（Windows）

1. 断开网络，执行 `cargo run -p raiden-app`，确认窗口正常打开，中文无乱码。
2. 首次启动停在安全门禁：未勾选无法进入；勾选后进入首页。
3. 首页点击「开始训练」：应进入 3D 开场示范，看到内置方盒角色 + 哑铃循环深蹲，
   底部显示进度、FPS、当前角色与「离线语音 · 神经网络 8000 Hz」。约 1 秒后应听到
   第一句中文讲解「双脚略宽于肩，哑铃竖抱在胸前。」。
4. 在第一句或第二句播报时点击「声音：开」：语音应立即停止，按钮变为「声音：关」，
   状态追加「已静音」；继续停留 10 秒，不应再听到任何提示。再次点击后，等到下一句
   时间点应恢复播报（不会重播被打断的那句）。
5. 在语音播报中点击「跳过示范」（或按 `Esc`）：语音应立即停止并进入准备阶段；
   日志应出现「语音立即中止 …（Skipped）」。等待 36 秒自然结束也应静默离开。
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

## 仓库与素材约定

- `Cargo.lock` 随仓库提交（这是可执行应用，不是库）；Rust 构建产物、运行日志、
  `SessionStore` 临时文件与编辑器目录不入库。
- 用户自备 `.glb`、ONNX 姿态模型和基准视频放在已忽略的 `local-assets/`、
  `benchmarks/videos/`，避免把下载/转换/录制素材误提交进历史。
- 确需随安装包分发的二进制资产必须放在 `assets/` 并在 `assets/LICENSE.md`
  记录作者、来源、版本与许可证；`.gitignore` 只显式放行具体文件。
- 角色缓存写在用户数据目录，不在仓库内。

## 本期不包含

- 摄像头采集、姿态识别、站位自检与有效次数计数（MVP-4）
- 跟练中的实时轻提示、语音 cue 仲裁界面与组后总结（MVP-4/6）
- 训练会话状态机、组间休息倒计时、本地训练记录
- 多动作库、账号、云同步、订阅
