---
status: accepted
date: 2026-12-06
---

# MVP-3 离线中文语音：sherpa-onnx 神经网络默认、Windows 系统语音兜底

为开场示范提供完全离线的中文动作讲解，并保证静音、跳过示范和防叠音行为可测试，MVP-3 引入 `raiden-voice`（纯规则）与 `raiden-app::voice`（真实音频接线）。默认使用 **sherpa-onnx + VITS 中文模型**；模型缺失或初始化失败时自动使用 **Windows 内置中文系统语音**。

## 核实过的当前 API（2026-12-06）

不是凭记忆写接口。实现前在 Windows 上用 `sherpa-onnx 2.0.3` 做了构建与真实合成验证（模型加载 0.57 s，首句合成 0.10–0.21 s），并核对了 crate 源码：

- `sherpa_onnx::OfflineTts::create(&OfflineTtsConfig) -> Option<OfflineTts>`。部分旧文档写 `Result`，当前 crate 实际返回 `Option`，失败返回 `None`。
- `OfflineTtsConfig { model: OfflineTtsModelConfig, rule_fsts, max_num_sentences, rule_fars, silence_scale }`。
- `OfflineTtsModelConfig { vits: OfflineTtsVitsModelConfig, num_threads, debug, provider, .. }`；VITS 用 `model`、`lexicon`、`tokens`，`data_dir` 自 2.0.0 起已废弃。
- 中文 VITS 的文本正则通过 `rule_fsts` 传入逗号分隔的 `phone.fst,date.fst,number.fst,new_heteronym.fst`。
- `GenerationConfig { sid, speed, silence_scale, .. }`；`OfflineTts::generate_with_config(text, &config, callback)`。
- `GeneratedAudio::{samples() -> &[f32], sample_rate() -> i32}`；模型输出为 **单声道 f32、8 kHz**。
- `generate_with_config` 的 `None` 需要显式标注回调类型：`None::<fn(&[f32], f32) -> bool>`。
- `sherpa-onnx-sys` 的 Windows 静态库由 build script 在**构建期**从 GitHub Release 下载；应用**运行期**不访问网络。

## 模型选择（可商用 + 无 Git LFS）

| 候选 | 体积 | 授权/来源 | 结论 |
| --- | --- | --- | --- |
| `vits-icefall-zh-aishell3`（本仓库采用） | `model.onnx` 30,482,262 B ≈ 29.1 MiB；7 个必需文件合计约 31.2 MiB | icefall（Apache-2.0）+ AISHELL-3 语料（Apache-2.0） | **采用**：单文件在 30 MiB 内，直接提交；174 个说话人，输出 8 kHz |
| `vits-zh-aishell3` 的 `vits-aishell3.int8.onnx` | 39.9 MB | 同上，22.05 kHz | 放弃：单文件超过 30 MB 预算，且需额外转换/校验 |
| Piper `zh_CN-xiao_ya-medium-int8` | 模型 18.6 MB | 模型卡注明数据集 BZNSYP **非商用** | 放弃：不满足商用硬门槛 |
| Piper `zh_CN-chaowen-medium-int8` | 模型 18.6 MB | 数据集 CC0，但模型卡写明由 Xiao Ya 微调，许可链不清 | 放弃：商用授权无法明确核实 |
| Piper `zh_CN-huayan-medium` | 67 MB | 数据集许可证标注 Unknown | 放弃：授权与体积都不合格 |
| `matcha-icefall-zh-baker` / 更大的 HF 声音 | 75–167 MB | Baker/第三方语料授权需逐个核实 | 放弃：远超无 LFS 预算 |

**取舍说明：** `vits-icefall-zh-aishell3` 的 8 kHz 输出是电话音质，但中文吐字清楚、短句可懂；它换取的是可审计的 Apache-2.0 授权、单文件不超预算、无需 LFS，以及 0.1–0.2 s 的短句合成延迟。22.05 kHz 的高音质候选要么超体积，要么授权不合格。未来若调整资产预算，可通过 `RAIDEN_TTS_DIR` 指向更高采样率的兼容 VITS 模型目录，无需改代码；`raiden-voice::model` 会校验必需文件与最小体积。

模型文件、逐文件 SHA-256、来源与许可证记录在 `assets/LICENSE.md`。直接提交，不使用 Git LFS；`rule.far`（180 MB，仅用于可选异读词规则）明确不提交。

## 系统语音兜底

`sherpa-onnx` 模型缺失、文件被截断或 `OfflineTts::create` 失败时，启动流程改用 `tts` crate 的 Windows WinRT 后端（内部使用系统 SAPI/OneCore 语音）。它：

- 只枚举本机已安装语音，选择 `zh-*` 的第一个；没有中文语音包则显示「离线语音不可用」并静默继续，不崩溃；
- 全程离线，不访问网络；
- 用 `Tts::speak(text, interrupt = true)` 保证不排队，`Tts::stop()` 立即停声，`is_speaking()` 报告完成，并带 20 s 硬上限防止状态卡死；
- 合成发生在主线程，可能造成首次几十毫秒的卡顿；它只是兜底，默认路径不会走到这里。

## 防叠音与静音契约（纯逻辑）

`raiden-voice::CueArbiter` 不使用 Bevy、音频设备或 OS TTS，只持有 `VoiceCoach` 后端和状态：

- 空闲时：`submit` 立即 `speak`，返回 `Started(id)`。
- 正在播报时：新提示优先级 ≤ 当前提示 → 直接丢弃，**不排队**；优先级更高 → 先 `stop()` 再 `speak()`，返回 `Preempted`，最多一条在播。
- 静音：立即 `stop()` 当前句并清空状态；静音期间所有 `submit` 返回 `Dropped(Muted)`；取消静音不会重播被打断的句子，只接受之后的新提示。
- 跳过 / 退出 / 引擎回退：`stop(reason)` 立即清空。
- 完成事件带 `CueId`：过期的合成结果或完成事件不能清掉更新的一句。
- 录制型 `RecordingCoach` 在测试中记录 `Speak`/`Stop`，证明连续注入提示时 `speak_count == 1`、`stop_count == 0`、活动句数始终 ≤ 1。

UI 静音按钮直接调用 arbiter；同时立即 despawn 正在播放的 Bevy `AudioPlayer` 实体。神经路径即使后台合成还没结束，迟到的 WAV 也会因 `CueId` 不匹配被丢弃；感知上立即静默。

## 音频管线

- 模型输出单声道 8 kHz f32 → `raiden-voice::pcm` 线性重采样到 48 kHz → 8 ms 首尾淡入淡出 → 复制为立体声 → 16-bit PCM WAV。
- WAV 字节以 `Arc<[u8]>` 缓存在合成线程内（7 条固定讲解各缓存一次）；播放时 `AudioSource { bytes }` 只克隆 `Arc`，不复制、不重新分配大缓冲。
- Bevy `AudioSource` 交给 rodio；若实际设备不是 48 kHz/立体声，rodio 再做最后一道设备格式转换。
- 合成在名为 `raiden-tts` 的后台线程；Bevy 主线程只接收就绪的 WAV、创建 `AudioPlayer` 并按 WAV 时长计时释放「正在播报」状态。后台推理不能中途取消，但静音/跳过会立即停播并忽略迟到结果。

## Consequences

- 默认路径完全离线、可商用、无 LFS；系统语音只在模型不可用时兜底。
- 8 kHz 是 MVP 音质上限。升级路径是替换为更高采样率、可商用的兼容 VITS 模型并通过 `RAIDEN_TTS_DIR` 或重新打包资产接入；仲裁/管线代码不变。
- `sherpa-onnx-sys` 构建期需要访问 GitHub 下载静态库；CI 有网络，运行时无网络。若未来构建环境必须完全离线，需要把静态库 vendor 进构建镜像或改用 shared 动态库方案。
- 中文系统语音依赖 Windows 语言包；没有时 UI 明确显示不可用，示范流程不中断。
- 本期没有「暂停」按钮；跳过、Esc、离开示范页和引擎回退都走同一个立即停止路径。实时轻提示与 cue 仲裁 UI 属于 MVP-4/6，不在本次范围。
- 开发机真实播报记录：8 kHz 模型、单句 2.5–3.9 s、静音时 `AudioSink` 立即消失、跳过时日志 `语音立即中止 …（Skipped）`；详见 PR 描述与 `cargo test -p raiden-app real_neural_voice -- --ignored --nocapture`。

## #29 追加：讲解分级与字幕单一来源

`raiden-voice::narration` 现在持有两份脚本，而不是两套文案：

- `FULL_NARRATION`：7 句，时间点 0.8–30.8 秒，覆盖 36 秒完整示范；
- `BRIEF_NARRATION`：2 句（站姿、膝盖方向），时间点 0.8 与 5.8 秒，覆盖 12 秒精简示范。两句直接引用完整稿的同一 `&'static str` 常量，措辞不可能漂移。

`DemoNarration` 把「脚本游标」与「当前字幕」放在同一个结构里：`advance(elapsed, max_lateness)` 返回 `NarrationStep { subtitle, speech }`。字幕始终跟随最新到期的一句，因此：

- 静音、语音引擎不可用或还在冷启动时，字幕照常推进，用户可以读着跟；
- 超过 2 秒延迟的句子不播报（沿用上面的「迟到丢弃、不补播」），但字幕仍显示它；
- 暂停只冻结时间线，不换句；跳过/Esc 走 `CueArbiter::stop` 并清空字幕；
- 完整重看会 `restart`（同一脚本）或 `set_script`（精简 → 完整），字幕同时清空。

这替代了 MVP-3 的「语音未就绪时把游标停在原地」策略：那时的目标是避免冷启动后补播旧句，代价是静音或语音不可用时完全没有文字。现在由 `DemoNarration` 同时满足两点：游标推进保证不补播，字幕推进保证可读。语音合成、WAV 缓存与防叠音契约不变。

## #37 追加：语音设置、引擎选择与模型目录优先级

应用设置 → `语音教练` 分组把语音教练的全部开关放进同一个持久化分区 `session.json` 的 `voice`（`muted`、`volume`、`rate`、四个分项布尔值、`vits_dir`）。`raiden-store` 只负责读写，`raiden-voice` 持有纯规则，`raiden-app::voice` 把两者接到真实后端与 Bevy 音频；三条路径读同一个 `VoiceSettings`，页面显示与实际播报不会漂移。

**模型目录优先级（覆盖原「环境变量优先」）**

1. 应用设置中选择的目录（`voice.vits_dir`）；
2. 环境变量 `RAIDEN_TTS_DIR`；
3. `<cwd>/assets/tts/vits-icefall-zh-aishell3`；
4. `<exe 目录>/assets/tts/vits-icefall-zh-aishell3`；
5. 编译期记录的源码目录（仅 `cargo run` 开发态）。

选择的目录**优先于**环境变量：设置页明确承诺「记住这个目录」，若被用户看不见的变量覆盖就违背承诺。`RAIDEN_TTS_DIR` 保留为开发覆盖，并在所选目录失效时兜底。选中的目录每次启动都重新校验；失效时设置页给出中文原因（`所选目录不可用：<具体文件>`），回退序列继续往下走，训练不中断。优先级是 `raiden_voice::model::candidate_dirs` 返回的稳定数据，`docs` 与测试共用同一顺序。

**四类分项开关**

`CueCategory` 把 #26 的全序**分区**成「开场讲解 / 跟练轻提示 / 有效次数报数 / 休息倒计时提醒」，每个优先级恰好落入一类；开关在 `CueArbiter::submit` 的最前面按分区丢弃，不改任何比较。因此关掉一类只影响自己：其余类别照常播报，正在播报的其他类别不会被连带停止（测试覆盖 4×5 矩阵）。

**静音、音量与语速**

- 静音：写入 `voice.muted`，并立即走既有的立即停止路径（despawn 当前 `AudioPlayer`）；取消静音不补播被打断的句子。
- 音量：`0.0..=1.0`，吸附到 5%；神经后端用 Bevy `PlaybackSettings::with_volume`，系统语音映射到 WinRT 的 `set_volume`。
- 语速：三档（`慢` 0.85 / `标准` 1.0 / `略快` 1.15，`SpeechRate::speed_factor`）；神经后端写入 `GenerationConfig::speed`（缓存键含档位，三档各自缓存），系统语音映射到 `normal_rate × 档位`。
- 音量和语速在 `SpeechCue` 上以 `SpeechProfile` 随句携带，所以同一次设置改动对「已提交但尚未合成完」的句子也一致，录制桩可断言而无需声卡。改动只作用于下一句，当前句按开始时的参数说完。

**引擎状态与试听**

页面常驻一行当前引擎（`离线语音 · 本地 VITS` / `离线语音 · 系统中文语音兜底` / `离线语音不可用`）+ 一句中文原因。试听按钮：

- 全局静音时只提示「先打开声音」，不发声；
- 后端不可用时显示「离线语音不可用：现在所有提示都以文字显示」，不排队；
- 可用时先停下正在播报的句子，再用当前音量与语速播放一句示例（`PREVIEW_CUE_ID = 0`，真实 cue 从 1 开始编号）。

试听**绕过四类分项开关**（否则把四类全关的用户永远无法验证声音），但占用同一条「同一时刻最多一句」的播报位，不进入仲裁队列、不增计数、不参与重播。

**降级顺序不变，且从不阻断训练**

引擎选择仍是 `本地 VITS → Windows 系统中文语音 → 纯文字`：模型缺失、文件不全、`OfflineTts::create` 失败或合成线程报错都落到 `fallback_to_system()`，系统没有中文语音包时落到 `VoiceEngineKind::Unavailable` 并显示「离线语音不可用」。字幕与训练流不依赖语音就绪。
