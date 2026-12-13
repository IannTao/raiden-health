# 哑铃弯举基准（#40）

本目录是 `BicepsCurlAnalyzer` 的确定性验收素材。做法与
[`benchmarks/squat`](../squat/README.md) 相同：先取一段**真实来源**的完整
动作，再只补少量合成边界。

| 文件 | 作用 |
| --- | --- |
| `<name>.frames.json` | `VideoFileCameraSource` 的 JPEG 帧清单与时间戳 |
| `frames/` | 15 FPS、320×240 的 JPEG 帧（199 张） |
| `<name>.keypoints.json` | 每帧 COCO-17 关键点（bundled RTMPose-s 生成） |
| `<name>.annotation.json` | 人工标注的有效次数、暂停次数与三项建议方向 |

## 基准

| 名称 | 来源 | 人工标注 |
| --- | --- | --- |
| `standard` | **真实来源** | 2 次 · 0 暂停 · 幅度完整 · 上臂稳定 · 节奏平稳 |
| `shallow` | 合成边界 | 0 次 · 0 暂停 · 幅度不完整 · 上臂稳定 · 节奏平稳 |
| `drift` | 合成边界 | 2 次 · 0 暂停 · 幅度完整 · 上臂前移倾向 · 节奏平稳 |
| `fast` | 合成边界 | 2 次 · 0 暂停 · 幅度完整 · 上臂稳定 · 节奏偏快 |
| `occlusion` | 合成边界 | 2 次 · 1 暂停 · 幅度完整 · 上臂稳定 · 节奏平稳 |

`standard` 撑起主验收；其余四段都从 `standard.keypoints.json` 派生，只用来
覆盖幅度不足、上臂前移、节奏过快与丢帧超过 2 秒四个边界。

## 真实素材来源

- 来源页面：<https://commons.wikimedia.org/wiki/File:Muscle_Strengthening_at_Home_-_Bicep_Curls.webm>
- 原始文件：<https://upload.wikimedia.org/wikipedia/commons/4/44/Muscle_Strengthening_at_Home_-_Bicep_Curls.webm>
- 作品：美国 CDC《Growing Stronger - Strength Training for Older Adults》系列，
  **Public domain**（美国联邦政府作品）。
- 原始规格：320×240，29.95 FPS，约 1 分 04.7 秒，VP8 + Vorbis。
- 提取时间段：**00:46.400 – 00:59.600**（13.2 秒）。
- 裁切：只保留画面右半栏的示范者（`crop=160:240:160:0`），再居中补齐到
  320×240；这样单帧只出现一个人，关键点不会在两位示范者之间跳。
- 提交：15 FPS，199 帧 JPEG；**原始视频不提交**，只在本地临时目录使用后删除。

SHA-256：

| 文件 | SHA-256 |
| --- | --- |
| 原始视频 `Muscle_Strengthening_at_Home_-_Bicep_Curls.webm` | `33475133ca9947637f053fcfe60077b63bcc0bf667ae5fe4f33a675665506eff` |
| `standard.frames.json` | `03c8f52ed63d8643a7f55733455b5f1fc91adbf2e063ab23cc924b7c1f39e19c` |
| `standard.keypoints.json` | `6939fe53c55f2497b7aac13ebaef0c84a2c849bb2e8f47039ab7f9fff371b202` |
| `shallow.keypoints.json` | `cee72b0a3112e66db575827377d3905d148411bc3da5d444b3831410ada0f15c` |
| `drift.keypoints.json` | `16e8167a2b6a9934bcf53e428e8f0e09500f4d2cf7a466c3ef2a391a7a4a7246` |
| `fast.keypoints.json` | `2d618cec616ebfc0bb75cc5a67511997587869876b7ed55c18f6edc9984e5663` |
| `occlusion.keypoints.json` | `57003c0834dadd2970a903b75ea99aaa46dac909c9788ecbb93918e8a287c355` |
| `standard.annotation.json` | `4362f6c661421a274c2736fbe6241e666c71c39a222f65b0f70b766439c89624` |

## 合成变体

四段都复用 `standard.keypoints.json` 与同一批 JPEG；脚本见
[`make_variants.cjs`](make_variants.cjs)。

- `shallow`：把每只前臂收窄到肘角约 100°（始终没有到达有效顶部），
  所有行程都只算未计数尝试。
- `drift`：在弯举阶段把上臂（肘与腕）向外平移约 0.30 个肩宽，模拟上臂离开
  躯干侧面的前移漂移。
- `fast`：关键点不变，把时间戳压缩为 17 ms/帧（约 4 倍速），单次行程短于
  1.8 秒。
- `occlusion`：开头连续 38 帧（约 2.53 秒）清空关键点，用于验证丢帧超过
  2 秒只发一条站位引导并暂停计数，恢复后不补算半程。

## 人工标注口径

1. **有效次数**：从手臂伸直位出发，前臂绕肘收到达顶部（肘角 ≤ 80°），再回到
   伸直位（肘角 ≥ 150°）算 1 次；未到顶部或时长不足 0.4 秒不算。
2. **幅度完整度**：计数组里顶部肘角 ≤ 50° 的比例；`complete` 表示 ≥ 80%。
3. **上臂前移漂移**：计数组里肘部水平偏移超过底部基线 0.22 个肩宽的比例；
   `stable` 表示 0。
4. **上-下节奏**：计数组里单次行程短于 1.8 秒的比例；`steady` 表示 0。
5. **暂停**：关键点连续缺失超过 2.0 秒记 1 次暂停；恢复可见后记 1 次恢复。

V1 只支持正面 / 前斜 30°–45°；上臂向前（朝向镜头）的深度变化不可直接观测，
因此本基准用肘部水平偏移作为可观察代理，并在动作详情页明确「不评估躯干摆动」。

## 运行验收

```powershell
cargo test -p raiden-app --test biceps_curl_benchmarks -- --nocapture
```

测试会逐帧通过 `VideoFileCameraSource` 回放，再喂给真实
`raiden_exercise::biceps_curl::create_analyzer`，断言：

- 有效次数误差 ≤ ±1；
- `occlusion` 恰好 1 次暂停、1 次恢复；
- 三项方向与人工标注一致率 ≥ 80%；
- 同输入重复运行 summary 完全一致；
- 文案不含「标准 / 错误 / 不达标 / 医疗 / 诊断 / 治疗」。

## 重新生成

```powershell
# 1. 本地下载原始视频（不提交），记下 SHA-256。
curl.exe -L -o "$env:TEMP\bicep_curls.webm" `
  "https://upload.wikimedia.org/wikipedia/commons/4/44/Muscle_Strengthening_at_Home_-_Bicep_Curls.webm"

# 2. 取 00:46.400–00:59.600，裁到单人并抽 15 FPS。
ffmpeg -ss 46.4 -t 13.2 -i "$env:TEMP\bicep_curls.webm" `
  -vf "fps=15,crop=160:240:160:0,pad=320:240:80:0" -q:v 3 frames/biceps_curl_%04d.jpg

# 3. 生成 standard.frames.json（路径相对本目录，时间戳 0/67/133…）。
# 4. 用 bundled RTMPose-s 生成关键点。
cargo run -p raiden-app --example pose_dump -- `
  --source benchmarks/biceps_curl/standard.frames.json `
  --out benchmarks/biceps_curl/standard.keypoints.json

# 5. 生成四段合成边界。
node benchmarks/biceps_curl/make_variants.cjs benchmarks/biceps_curl
```
