# 哑铃侧平举基准（#41）

本目录是 `LateralRaiseAnalyzer` 的确定性验收素材。做法与
[`benchmarks/squat`](../squat/README.md)、[`benchmarks/biceps_curl`](../biceps_curl/README.md)、
[`benchmarks/shoulder_press`](../shoulder_press/README.md)、
[`benchmarks/reverse_lunge`](../reverse_lunge/README.md) 相同：先取一段**真实来源**的
侧平举（画面本身不排队进仓库，只保留派生关键点），再只补少量合成边界。

| 文件 | 作用 |
| --- | --- |
| `<name>.frames.json` | `VideoFileCameraSource` 的帧清单与时间戳（与关键点逐帧对齐） |
| `frames/` | 226 张 **自绘合成占位 PNG**（320×240 纯色背景 + 进度条，每张 <1 KB）；**不含任何原始画面** |
| `<name>.keypoints.json` | 每帧 COCO-17 关键点（bundled RTMPose-s 生成，基准断言只依赖它） |
| `<name>.annotation.json` | 人工标注的有效次数、暂停次数与三项建议方向 |

原始视频的画面帧是原片的直接复制，已在素材合规收尾中**从仓库移除**；`frames/`
现在只承担「让清单回放路径有文件可解码」的角色，由
[`make_placeholder_frames.cjs`](make_placeholder_frames.cjs) 生成。

## 基准

| 名称 | 来源 | 人工标注 |
| --- | --- | --- |
| `standard` | **真实来源** | 6 次 · 0 暂停 · 抬臂到接近肩高 · 肩膀没有明显耸起 · 节奏平稳 |
| `shallow` | 合成边界 | 0 次 · 0 暂停 · 抬臂高度不足 · 肩膀稳定 · 节奏平稳 |
| `shrug` | 合成边界 | 6 次 · 0 暂停 · 抬臂到接近肩高 · 明显耸肩倾向 · 节奏平稳 |
| `fast` | 合成边界 | 6 次 · 0 暂停 · 抬臂到接近肩高 · 肩膀稳定 · 节奏偏快 |
| `occlusion` | 合成边界 | 4 次 · 1 暂停 · 抬臂到接近肩高 · 肩膀稳定 · 节奏平稳 |

`standard` 撑起主验收；其余四段都从 `standard.keypoints.json` 派生，只用来覆盖
抬臂高度不足、耸肩、节奏过快与丢帧超过 2 秒四个边界。

## 真实素材来源

- 来源页面：<https://www.dvidshub.net/video/774033/banded-lateral-raise-fitness-workout>
- 下载文件（1024×576 版本，DVIDS 页面内嵌的直链，无需账号）：
  <https://d34w7g4gy10iej.cloudfront.net/video/2011/DOD_108077075/DOD_108077075-1024x576-1769k.mp4>
- 作品：**Banded Lateral Raise – Fitness Workout**，AFN Sasebo 的体能教学示范
  （U.S. Navy video by Mass Communication Specialist 2nd Class Robert S. Price；
  VIRIN `201115-N-FQ994-002`）。DVIDS 页面标注 **PUBLIC DOMAIN**。原始视频本身不提交。
- 原始规格：1024×576，29.97 FPS，60.0 秒，H.264 + AAC，14,569,197 字节。
- 提取时间段：**00:33.000 – 00:48.000**（15.0 秒，含 6 次完整侧平举）。
- 关键点生成：在上述时间段按 15 FPS 抽帧（320×240）后用 bundled RTMPose-s 推理，
  得到 `standard.keypoints.json`；抽帧只在本地临时目录进行。
- **本仓库提交的内容**：只提交派生关键点（`*.keypoints.json`）、人工标注、
  帧清单与自绘合成占位帧。**不分发任何原始画面帧**，原始视频与音轨始终只在本地
  临时目录使用后删除。
- **素材器械说明**：素材是**弹力带**侧平举，不是哑铃。产品动作仍是「哑铃侧平举」，
  但两者姿态同构（肩外展、抬臂高度、耸肩倾向），因此**仅用于验证抬臂高度与耸肩倾向
  指标**；产品器械仍为哑铃。分析器只读取肩、肘、腕与耳的关键点几何，器械材质不影响
  计数与指标口径。

### 版权提示（如实记录）

DVIDS 页面同时显示 `PUBLIC DOMAIN` 标记和一段通用提示：
「Asset contains copyrighted material — Portions of the asset are subject to
restrictions under U.S. copyright law and are not licensed for distribution.」。

**本仓库只保留派生关键点数据，不分发任何原始画面帧。** 逐帧 JPEG 是原视频画面的
直接复制，已从仓库删除；`frames/` 下现在的 226 张 PNG 由
[`make_placeholder_frames.cjs`](make_placeholder_frames.cjs) 用纯色背景、边框与
进度条自绘，只用于让 `VideoFileCameraSource` 的清单回放路径有文件可解码，与原始
画面没有任何像素对应关系。仓库仍不提交原始视频与音轨。若后续复核认为关键点数据
本身也受该提示约束，应替换整段素材而不是放宽本仓库的 `assets/LICENSE.md` 政策。

SHA-256（关键点文件保留，作为基准断言的输入指纹；视频保留，仅作溯源，视频本身
不分发）：

| 文件 | SHA-256 |
| --- | --- |
| 原始视频 `DOD_108077075-1024x576-1769k.mp4`（不提交，仅溯源） | `f22d0b8db58a6633cc779d1f79bec20a427de5d81bdb695711cf3313e4c0d541` |
| `standard.frames.json`（四段合成边界共用同一清单） | `665e5b8e8cba21dcb2ead6870cce916ad76da80ec1f4cc61078c05551e34f32f` |
| `standard.keypoints.json` | `41d0fcd44058cce9363ca40924381d2b64b4e84eb575740182193ed4f6093a15` |
| `shallow.keypoints.json` | `6cf56b17b525f494c879224915c3b5049dbe3f5e26d3d46e7508ad5adb6a09fd` |
| `shrug.keypoints.json` | `ed9a017d2b3d12a6d1163e5fa7d799cc40a895ee4d60f81a15e2e64d34a28d8f` |
| `fast.keypoints.json` | `83c0bb0a75e5e5f6e49f83e4870f0fed6dfa5436a0af161131f15bbfaf1fad8c` |
| `occlusion.keypoints.json` | `6962554fa971ecb7cb4a10cb6a2637322d3ec807d0cdc75e5ce63f07ac680391` |
| `fast.frames.json` | `6cf7e706820c44d209e478c222210cb428f7ed889250b65923c2acc9ae9ec2cf` |

## 合成变体

四段都复用 `standard.keypoints.json` 与同一批合成占位帧；脚本见
[`make_variants.cjs`](make_variants.cjs)。

- `shallow`：把双侧上臂相对肩关节的抬臂角度压缩到真实的 50%（峰值约 60°），
  每次仍会起一次未计数尝试，但达不到 70° 的有效顶部，因此有效次数为 0。
- `shrug`：在每次抬臂的顶部把整个肩带（双肩与双臂）向上平移最多 0.18 个肩宽，
  头与躯干不动，模拟明显的耸肩；抬臂高度与节奏不变。
- `fast`：关键点不变，把时间戳压缩为 30 ms/帧（约 2.2 倍速），单次完整行程短于
  1.3 秒但仍长于 0.4 秒。
- `occlusion`：第 88–128 帧（约 2.7 秒）清空关键点，用于验证丢帧超过 2 秒只发
  一条站位引导并暂停计数；恢复后必须回到双臂垂放位，被打断的半程不补算，因此只剩
  4 次完整有效次数。

## 人工标注口径

1. **有效次数**：从双臂垂在身体两侧出发，上臂外展到「接近肩高」（上臂与竖直向下
   的夹角 ≥ 70°），再回到双臂垂放位（≤ 25°）算 1 次；峰值不到 70° 或时长不足
   0.4 秒不算。
2. **抬臂高度**：计数组里峰值达到 85°（上臂接近水平）的比例；`complete` 表示
   ≥ 80%。V1 只支持正面 / 前斜 30°–45°，侧面肩胛与手臂深度不可见，因此用正面
   可见的上臂外展角作为抬臂高度（ADR-0009）。
3. **耸肩倾向**：计数组里、抬臂超过 56° 之后，肩峰到同侧耳垂的垂直距离相对
   「双臂垂放位」基线缩短超过 0.32 个肩宽的比例；`stable` 表示 0。真实素材自然
   抬肩约 0.20–0.29 个肩宽（肩胛随外展上回旋），阈值留出约 0.03–0.12 的余量；
   合成耸肩再叠加 0.18 个肩宽后为 0.38–0.47。这是正面视角可观察的代理，不是
   肩胛骨运动的直接测量。
4. **上-下节奏**：计数组里「抬臂 + 下放」短于 1.3 秒的比例；`steady` 表示 0。
5. **暂停**：关键点连续缺失超过 2.0 秒记 1 次暂停；恢复可见后记 1 次恢复。

## 已知局限（必须如实记录）

- V1 只支持正面 / 前斜 30°–45°。躯干代偿（摆动 / 借力）、手臂旋转角度与手腕角度
  都看不见，动作详情页明确写出「本动作不评估」这些项。
- 真实素材是**弹力带**侧平举，不是哑铃；它验证的是肩外展、抬臂高度与耸肩倾向的
  同构姿态，不验证哑铃握持或负重。产品的 3D 示范与文案仍按一对哑铃。
- 「耸肩倾向」用肩峰到耳垂的距离作为代理。真实素材的自然抬肩已经接近阈值，
  本次 0.32 的阈值是按该素材的自然峰值（0.29）与合成耸肩峰值（0.47）之间选取的；
  真实用户若抬臂时肩膀自然上提较多，可能被判为倾向。基准验收 5/5 段方向一致，
  因此本版**没有**按 #21 降级为「仅文字建议、不进趋势」；若后续用更多真实素材
  复核后一致率低于 80%，应按 #21 降级，而不是放宽阈值。
- 该素材的演示节奏偏快（单次约 1.4–1.5 秒），但仍在 1.3 秒「过快」阈值之上，
  因此 `standard` 标注为节奏平稳；`fast` 合成段才触发节奏提示。

## 运行验收

```powershell
cargo test -p raiden-app --test lateral_raise_benchmarks -- --nocapture
```

测试会逐帧通过 `VideoFileCameraSource` 回放（`frames/` 是合成占位帧，只校验清单
路径可读、顺序与时间戳），再喂给真实 `raiden_exercise::lateral_raise::create_analyzer`，
断言只依赖 `*.keypoints.json`：

- 有效次数误差 ≤ ±1；
- `occlusion` 恰好 1 次暂停、1 次恢复；
- 三项方向与人工标注一致率 ≥ 80%（含耸肩方向单独 ≥ 80%）；
- 同输入重复运行 summary 完全一致；
- 文案不含「标准 / 错误 / 不达标 / 医疗 / 诊断 / 治疗」。

## 重新生成

**原始画面帧永远不进仓库。** 关键点是历史产物，只有在复核时才需要重跑；重跑时
把抽帧结果放在本地临时目录，用完即删。

```powershell
# 1. 本地下载原始视频（不提交），记下 SHA-256。
curl.exe -L -o "$env:TEMP\lateral_raise_source.mp4" `
  "https://d34w7g4gy10iej.cloudfront.net/video/2011/DOD_108077075/DOD_108077075-1024x576-1769k.mp4"

# 2. 抽帧到临时目录（只用于关键点推理，不提交）；fps.txt 让时间戳仍是 15 FPS。
ffmpeg -ss 33.0 -t 15.0 -i "$env:TEMP\lateral_raise_source.mp4" `
  -vf "fps=15,scale=320:240" -q:v 3 "$env:TEMP\lateral_raise_frames\lateral_raise_%04d.jpg"
Set-Content "$env:TEMP\lateral_raise_frames\fps.txt" 15

# 3. 用 bundled RTMPose-s 生成关键点，输入是临时目录，输出才进仓库。
cargo run -p raiden-app --example pose_dump -- `
  --source "$env:TEMP\lateral_raise_frames" `
  --out benchmarks/lateral_raise/standard.keypoints.json

Remove-Item -Recurse -Force "$env:TEMP\lateral_raise_frames", "$env:TEMP\lateral_raise_source.mp4"
```

仓库内的回放帧由本仓库自绘，可随时重放（纯色背景 + 进度条，与原始画面无像素对应）：

```powershell
# 4. 生成 226 张 320×240 合成占位帧与 standard.frames.json（15 FPS 时间戳）。
node benchmarks/lateral_raise/make_placeholder_frames.cjs benchmarks/lateral_raise

# 5. 生成四段合成边界：关键点由 standard.keypoints.json 派生，清单复用上一步。
node benchmarks/lateral_raise/make_variants.cjs benchmarks/lateral_raise
```
