# 哑铃反向箭步蹲基准（#43）

本目录是 `ReverseLungeAnalyzer` 的确定性验收素材。做法与
[`benchmarks/squat`](../squat/README.md)、[`benchmarks/biceps_curl`](../biceps_curl/README.md)、
[`benchmarks/shoulder_press`](../shoulder_press/README.md) 相同：先取一段**真实来源**
的反向箭步蹲，再只补少量合成边界。

| 文件 | 作用 |
| --- | --- |
| `<name>.frames.json` | `VideoFileCameraSource` 的 JPEG 帧清单与时间戳 |
| `frames/` | 15 FPS、320×240 的 JPEG 帧（177 张） |
| `<name>.keypoints.json` | 每帧 COCO-17 关键点（bundled RTMPose-s 生成） |
| `<name>.annotation.json` | 人工标注的有效次数、暂停次数与三项建议方向 |

## 基准

| 名称 | 来源 | 人工标注 |
| --- | --- | --- |
| `standard` | **真实来源** | 3 次 · 0 暂停 · 前腿弯得充分 · 前膝稳定 · 节奏平稳 |
| `shallow` | 合成边界 | 3 次 · 0 暂停 · 前腿弯得不够深 · 前膝稳定 · 节奏平稳 |
| `valgus` | 合成边界 | 3 次 · 0 暂停 · 前腿弯得充分 · 前膝向内靠 · 节奏平稳 |
| `fast` | 合成边界 | 3 次 · 0 暂停 · 前腿弯得充分 · 前膝稳定 · 节奏偏快 |
| `occlusion` | 合成边界 | 2 次 · 1 暂停 · 前腿弯得充分 · 前膝稳定 · 节奏平稳 |

`standard` 撑起主验收；其余四段都从 `standard.keypoints.json` 派生，只用来覆盖
深度不足、前膝内扣、节奏过快与丢帧超过 2 秒四个边界。

## 真实素材来源

- 来源页面：<https://www.dvidshub.net/video/551833/stationary-reverse-lunge>
- 下载文件（1024×576 版本，DVIDS 页面内嵌的直链，无需账号）：
  <https://d34w7g4gy10iej.cloudfront.net/video/1709/DOD_104849830/DOD_104849830-1024x576-1769k.mp4>
- 作品：**Stationary Reverse Lunge**，U.S. Marine Corps Training and Education
  Command 的体能教学示范；DVIDS 页面标注 **PUBLIC DOMAIN**（美国联邦政府作品）。
  原始视频本身不提交。
- 原始规格：1024×576，29.97 FPS，25.4 秒，H.264 + AAC，6,023,232 字节。
- 提取时间段：**00:09.200 – 00:21.000**（11.8 秒，含 3 次完整反向箭步蹲，
  左右腿各一次）。
- 裁切：只保留示范者所在的画面中部，`crop=768:576:146:0`（不裁掉头部或脚），
  再缩放到 320×240；这样一帧只有一个人，关键点不会在别处跳动。
- 提交：15 FPS，177 帧 JPEG；**原始视频不提交**，只在本地临时目录使用后删除。

SHA-256：

| 文件 | SHA-256 |
| --- | --- |
| 原始视频 `DOD_104849830-1024x576-1769k.mp4` | `fb564598f5184e4539b893ca0ffd516c0b731148296603dca79a70fa86f7f830` |
| `standard.frames.json`（四段合成边界共用同一清单） | `673d108bdcac401a008c9da853e7e8243aed6dca27afa17f7bfb9cb9864dcca1` |
| `standard.keypoints.json` | `f965ffec91ea0e08cfa2df0e0688b647721dd07f63f0ae4f6ec01e9c85790494` |
| `shallow.keypoints.json` | `29671bb19ed07b3963284a741ccd825066f39e7ef22b9b31400b32154b6361ae` |
| `valgus.keypoints.json` | `7ac8f0a34cffed15b408a5f9dfa4cf66f1daf676f6aad84f9c9b6fe35bcc7aa0` |
| `fast.keypoints.json` | `91c07aa0303739935a449c0e9908f7c6c9b18546a6ea5e98b218526c2c2c5bf8` |
| `occlusion.keypoints.json` | `e140be360e666096e522cb2664d5c1ecd91b58aee34fc9814114b07e594e4835` |
| `fast.frames.json` | `e71084a569b8a48ab696e1a1edefdca3b623507970243b62ad208447fcc7d2a7` |

## 合成变体

四段都复用 `standard.keypoints.json` 与同一批 JPEG；脚本见
[`make_variants.cjs`](make_variants.cjs)。

- `shallow`：把**髋部垂直下沉**压缩到真实的 45%，其余关键点不动。每次仍然算一次
  有效次数，但没有弯到「前腿比较充分」的深度。
- `valgus`：在每次下蹲的最后约三分之一把双膝向身体中线移动最多 0.45 个肩宽，
  模拟前膝内扣。真实素材的前膝很稳定，这个边界只能由合成序列补齐；三段里有两段
  被判为内扣（第三段是左右腿在画面中交叉、腿部关键点最不可靠的那次，见下文
  「已知局限」）。
- `fast`：关键点不变，把时间戳压缩为 26 ms/帧（约 2.6 倍速），单次下蹲短于
  0.8 秒但仍长于 0.3 秒。
- `occlusion`：第 45–83 帧（约 2.6 秒）清空关键点，用于验证丢帧超过 2 秒只发
  一条站位引导并暂停计数；恢复后不补算被打断的半程，因此只剩 2 次完整有效次数。

## 人工标注口径

1. **有效次数**：从前脚踩稳的站姿出发，重心垂直向下、前腿弯曲到
   「最低位置」（髋部下蹲深度 ≥ 0.30 个站立大腿高度），再站回起始位算 1 次；
   没有明显一条腿后撤（双膝高度差 < 0.6 个肩宽）或时长不足 0.3 秒不算。
2. **前腿屈膝深度**：计数组里最低点髋部下沉达到 0.55 个站立大腿高度的比例；
   `complete` 表示 ≥ 80%。V1 只支持正面 / 前斜 30°–45°，侧面膝角看不见，所以
   用前腿弯曲带来的髋部下沉作为可观察代理（ADR-0009）。
3. **前膝内扣倾向**：计数组里、下蹲最后 10% 行程内，前膝相对身体中线比
   「60% 深度处」更向内移动超过 0.18 个肩宽的比例；`stable` 表示 0。前 60%
   不参与判断，因为下蹲前半段前膝本来就向前移动，前斜机位会把这个前移投影成
   侧向位移。
4. **下-上节奏**：计数组里下蹲阶段短于 0.8 秒的比例；`steady` 表示 0。
5. **暂停**：关键点连续缺失超过 2.0 秒记 1 次暂停；恢复可见后记 1 次恢复。

## 已知局限（必须如实记录）

- V1 只支持正面 / 前斜 30°–45°。侧面膝踝角度、躯干前倾程度、后腿膝盖离地高度
  和撤步方向（向后还是向前）都看不见，动作详情页明确写出「本动作不评估」这些项。
- 真实素材是**前斜视角**，第二、三次之间示范者的后腿会在画面里与前腿交叉，
  腿部关键点的左右身份在那几帧最不稳定；这也是 `valgus` 合成边界只有 2/3 段被
  判出的原因。验收要求的是「三项方向与人工标注一致率 ≥ 80%」，五段共 15 项
  方向全部一致，但这个局限不应被掩盖。
- 一次完整行程的下蹲深度在真实素材里约为 1.0 个站立大腿高度（髋部几乎降到
  站立膝盖的高度），比产品里其他动作的 0.55 阈值高很多，阈值本身仍按
  「是否有足够深的前腿弯曲」定义。

## 运行验收

```powershell
cargo test -p raiden-app --test reverse_lunge_benchmarks -- --nocapture
```

测试会逐帧通过 `VideoFileCameraSource` 回放，再喂给真实
`raiden_exercise::reverse_lunge::create_analyzer`，断言：

- 有效次数误差 ≤ ±1；
- `occlusion` 恰好 1 次暂停、1 次恢复；
- 三项方向与人工标注一致率 ≥ 80%；
- 同输入重复运行 summary 完全一致；
- 文案不含「标准 / 错误 / 不达标 / 医疗 / 诊断 / 治疗」。

## 重新生成

```powershell
# 1. 本地下载原始视频（不提交），记下 SHA-256。
curl.exe -L -o "$env:TEMP\reverse_lunge_source.mp4" `
  "https://d34w7g4gy10iej.cloudfront.net/video/1709/DOD_104849830/DOD_104849830-1024x576-1769k.mp4"

# 2. 取 00:09.200 起的 11.8 秒，裁到单人并抽 15 FPS。
ffmpeg -ss 9.2 -t 11.8 -i "$env:TEMP\reverse_lunge_source.mp4" `
  -vf "fps=15,crop=768:576:146:0,scale=320:240" -q:v 3 frames/reverse_lunge_%04d.jpg

# 3. 生成 standard.frames.json（路径相对本目录，时间戳 0/67/133…）。
# 4. 用 bundled RTMPose-s 生成关键点。
cargo run -p raiden-app --example pose_dump -- `
  --source benchmarks/reverse_lunge/standard.frames.json `
  --out benchmarks/reverse_lunge/standard.keypoints.json

# 5. 生成四段合成边界。
node benchmarks/reverse_lunge/make_variants.cjs benchmarks/reverse_lunge
```
