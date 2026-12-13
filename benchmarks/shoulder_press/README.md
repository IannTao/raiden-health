# 站姿哑铃推举基准（#42）

本目录是 `StandingPressAnalyzer` 的确定性验收素材。做法与
[`benchmarks/squat`](../squat/README.md)、[`benchmarks/biceps_curl`](../biceps_curl/README.md)
相同：先取一段**真实来源**的完整站姿推举，再只补少量合成边界。

| 文件 | 作用 |
| --- | --- |
| `<name>.frames.json` | `VideoFileCameraSource` 的 JPEG 帧清单与时间戳 |
| `frames/` | 15 FPS、320×240 的 JPEG 帧（149 张） |
| `<name>.keypoints.json` | 每帧 COCO-17 关键点（bundled RTMPose-s 生成） |
| `<name>.annotation.json` | 人工标注的有效次数、暂停次数与三项建议方向 |

## 基准

| 名称 | 来源 | 人工标注 |
| --- | --- | --- |
| `standard` | **真实来源** | 3 次 · 0 暂停 · 幅度充分 · 左右对称 · 节奏平稳 |
| `shallow` | 合成边界 | 0 次 · 0 暂停 · 幅度不完整 · 左右对称 · 节奏平稳 |
| `asym` | 合成边界 | 3 次 · 0 暂停 · 幅度充分 · 左右高度不一致 · 节奏平稳 |
| `fast` | 合成边界 | 3 次 · 0 暂停 · 幅度充分 · 左右对称 · 节奏偏快 |
| `occlusion` | 合成边界 | 2 次 · 1 暂停 · 幅度充分 · 左右对称 · 节奏平稳 |

`standard` 撑起主验收；其余四段都从 `standard.keypoints.json` 派生，只用来
覆盖幅度不足、左右高度不一致、节奏过快与丢帧超过 2 秒四个边界。

## 真实素材来源

开始做这一票时，任务给出的候选素材是 CDC《Growing Stronger》系列的
`Muscle Strengthening at Home - Overhead Press.webm`。抽帧确认后，这段视频是
**坐姿**推举（示范者全程坐在椅子上），不符合「站姿哑铃推举」，因此没有采用。
随后在 Wikimedia Commons 的 CDC 物理活动系列和 DVIDS 中继续找站姿素材；
可用的公共领域站姿推肩视频只有美军体能教学里的 **Barbell Standing Press**，
其余 DVIDS 推举视频分别是坐姿、跪姿或弓步接推举。

- 来源页面：<https://www.dvidshub.net/video/639931/barbell-standing-press>
- 下载文件（1024×576 版本）：
  <https://d34w7g4gy10iej.cloudfront.net/video/1811/DOD_106211170/DOD_106211170-1024x576-1769k.mp4>
- 作品：**Barbell Standing Press**，by Capt. Matthew Holfinger，
  U.S. Marine Corps Training and Education Command，2018-08-08 拍摄于
  Quantico, Virginia；DVIDS 页面标注 **PUBLIC DOMAIN**（美国联邦政府作品），
  VIRIN `181113-M-JT909-012`。
- 原始规格：1024×576，29.97 FPS，约 28.0 秒，H.264（无音轨）。
- 提取时间段：**00:11.500 – 00:21.400**（约 9.9 秒，含 3 次完整推举）。
- 裁切：原始画面是上下分屏；只保留**下半部正面机位**，裁成 4:3 的
  `crop=384:288:320:288`，再缩放到 320×240，保证一帧只有一个人、关键点不会在
  两个机位之间跳。
- 提交：15 FPS，149 帧 JPEG；**原始视频不提交**，只在本地临时目录使用后删除。

### 器械说明（必须如实记录）

真实素材示范的是**站姿杠铃推举**，不是一对哑铃。之所以仍然采用它：任务要求
站姿、公共领域、且不能拿坐姿素材硬凑；在可检索到的公共领域站姿推肩素材中，
这是唯一完整、正面、单人、连续多次的示范。分析器只观察双肩、双肘与双腕的
高度轨迹、左右高度差与上-下节奏，这些量与器械无关，因此这段真实序列仍然
验证了同一动作行程与同一套指标。等找到公共领域的站姿哑铃推举视频后，应优先
替换 `standard`，并保持合成边界不变。

SHA-256：

| 文件 | SHA-256 |
| --- | --- |
| 原始视频 `DOD_106211170-1024x576-1769k.mp4` | `4AFD14841A49EA709A1B60F763CC7C9904B9E4A91531EBBD21FB3FB76D782231` |
| `standard.frames.json`（四段合成边界共用同一清单） | `E202C2D465EC8DB165F97EB82366FE61E815FAC3E3811549D91FBF32F59DA2AE` |
| `standard.keypoints.json` | `237F251BA481EAFD3F520CAC4F2E23E94ABF292401E7BA068C3D6D57033005A7` |
| `shallow.keypoints.json` | `378AE9AB21D35DBD3EAC93460137F1355ADBD6876DF9CE3F326753286D8BD0B5` |
| `asym.keypoints.json` | `5372E3B08D427EF178DC2ED4E90F969EDDB9C31E8071D18E56B6A509B6CA77AE` |
| `fast.keypoints.json` | `57EAB1F1AFC78E3C3B0BF7A02F705776671F57F1BC1F6345594AA2D9A35CDCE4` |
| `occlusion.keypoints.json` | `575ED6A392D6C06B535C9B2CB55D3010EA1001890E1327AC81A2595E37EBA340` |
| `fast.frames.json` | `80F33CFBAD57E51D11B89315895DF414730D3B0A9D972DDE158DD2DCEA121D7C` |

## 合成变体

四段都复用 `standard.keypoints.json` 与同一批 JPEG；脚本见
[`make_variants.cjs`](make_variants.cjs)。

- `shallow`：把每次推举的腕部行程压缩到 35%，始终没有到达有效顶部，所有行程
  都只算未计数尝试。
- `asym`：在推举顶部把左手腕压低 0.30 个肩宽，模拟左右两侧高度明显不一致；
  杠铃真实素材本身左右几乎同步，这个边界必须由合成序列补齐。
- `fast`：关键点不变，把时间戳压缩为 40 ms/帧（约 2.4 倍速），单次推举短于
  1.6 秒但仍长于 0.4 秒。
- `occlusion`：开头连续 38 帧（约 2.53 秒）清空关键点，用于验证丢帧超过
  2 秒只发一条站位引导并暂停计数，恢复后不补算半程。

## 人工标注口径

1. **有效次数**：双腕从肩线附近（推举起始位）向上到达有效顶部（高于肩线
   1.0 个肩宽）并回到起始位算 1 次；未到顶部或时长不足 0.4 秒不算。
2. **推举幅度**：计数组里最高点达到肩线上方 1.3 个肩宽的比例；`complete`
   表示 ≥ 80%。
3. **左右高度对称度**：计数组里，双腕到达顶部附近（≥ 顶部阈值的 80%）时
   左右高度差不超过 0.20 个肩宽的比例；`symmetric` 表示 ≥ 80%。
4. **上-下节奏**：计数组里单次完整行程短于 1.6 秒的比例；`steady` 表示 0。
5. **暂停**：关键点连续缺失超过 2.0 秒记 1 次暂停；恢复可见后记 1 次恢复。

V1 只支持正面 / 前斜 30°–45°；躯干后仰在正面投影里无法可靠区分，因此不评估，
动作详情页明确写出「本动作不评估：躯干后仰、手腕角度」。

## 运行验收

```powershell
cargo test -p raiden-app --test shoulder_press_benchmarks -- --nocapture
```

测试会逐帧通过 `VideoFileCameraSource` 回放，再喂给真实
`raiden_exercise::standing_press::create_analyzer`，断言：

- 有效次数误差 ≤ ±1；
- `occlusion` 恰好 1 次暂停、1 次恢复；
- 三项方向与人工标注一致率 ≥ 80%；
- 同输入重复运行 summary 完全一致；
- 文案不含「标准 / 错误 / 不达标 / 医疗 / 诊断 / 治疗」。

## 重新生成

```powershell
# 1. 本地下载原始视频（不提交），记下 SHA-256。
curl.exe -L -o "$env:TEMP\barbell_standing_press.mp4" `
  "https://d34w7g4gy10iej.cloudfront.net/video/1811/DOD_106211170/DOD_106211170-1024x576-1769k.mp4"

# 2. 取 00:11.500 起的 9.9 秒，裁到下半部正面机位并抽 15 FPS。
ffmpeg -ss 11.5 -t 9.9 -i "$env:TEMP\barbell_standing_press.mp4" `
  -vf "fps=15,crop=384:288:320:288,scale=320:240" -q:v 3 frames/shoulder_press_%04d.jpg

# 3. 生成 standard.frames.json（路径相对本目录，时间戳 0/67/133…）。
# 4. 用 bundled RTMPose-s 生成关键点。
cargo run -p raiden-app --example pose_dump -- `
  --source benchmarks/shoulder_press/standard.frames.json `
  --out benchmarks/shoulder_press/standard.keypoints.json

# 5. 生成四段合成边界。
node benchmarks/shoulder_press/make_variants.cjs benchmarks/shoulder_press
```
