# MVP-5 跟练基准集

本目录是 `SquatAnalyzer` 的自动化验收素材。每个基准由四部分组成：

| 文件 | 内容 |
| --- | --- |
| `<name>.frames.json` | `VideoFileCameraSource` 帧清单（路径 + 毫秒时间戳） |
| `frames/`、`frames-valgus/` | 15 FPS、320×240 的 JPEG 帧 |
| `<name>.keypoints.json` | 每帧的 COCO-17 关键点（由内置 RTMPose 生成） |
| `<name>.annotation.json` | 人工标注：有效次数、暂停次数、三项建议方向 |
| `standard-source.keypoints.json` | 106 帧源素材的关键点，仅供 `squat_warp` 复现 valgus 帧 |

## 基准

| 名称 | 动作 | 人工标注 | 说明 |
| --- | --- | --- | --- |
| `standard` | 标准深蹲 | 10 次 · 深度充分 · 膝盖稳定 · 节奏平稳 | 真实素材原速循环 |
| `shallow` | 浅蹲 | 10 次 · 深度偏浅 · 膝盖稳定 · 节奏平稳 | 真实帧到约 53% 深度后倒放，时间轴放慢 1.8× |
| `fast` | 下放过快 | 10 次 · 深度充分 · 膝盖稳定 · 下放偏快 | 真实帧时间戳压缩到 0.4× |
| `valgus` | 膝盖内扣 | 10 次 · 深度充分 · 内扣倾向 · 节奏平稳 | 真实帧在膝高处水平内收的合成变体 |
| `occlusion` | 局部遮挡 | 10 次 · 深度充分 · 膝盖稳定 · 节奏平稳 · 1 次暂停 | 第 5 次后插入 2.53 秒全黑帧 |

## 素材来源与合成说明

真实素材来自 **CDC《Growing Stronger - Strength Training for Older Adults》** 的
`Muscle Strengthening at Home - Half squat` 视频（美国联邦政府作品，公共领域）：

- 来源页：<https://commons.wikimedia.org/wiki/File:Muscle_Strengthening_at_Home_-_Half_squat.webm>
- 原始文件：320×240、29.97 FPS、1 分 18.6 秒；
- 本仓库只提交其中约 24.8–31.8 秒的一段完整 rep，提取为 15 FPS、106 帧 JPEG，约 2 MB；
- 视频里的人不是本仓库作者，也不是 owner；没有提交任何个人录像或人脸特写。

`shallow`、`fast`、`valgus`、`occlusion` 是**合成变体**，不是另一段真人录像：

- `shallow` 和 `fast` 复用同一批真实帧，只改变帧顺序或时间戳；
- `valgus` 用 `squat_warp` 在膝高附近按深度做水平内收，站立时无形变；复现时用
  `standard-source.keypoints.json`（106 帧源关键点）而不是已经重复 10 次的
  `standard.keypoints.json`；
- `occlusion` 插入一张全黑 320×240 JPEG。

`standard.keypoints.json` 与 `valgus.keypoints.json` 都由 bundled RTMPose-s 从对应
帧生成；测试直接使用这些提交的关键点，因此不依赖运行测试的机器是否有摄像头或
ONNX Runtime。要复核完整模型路径，运行 `#[ignore]` 的
`live_model_pipeline_matches_the_annotations`。

授权与 SHA-256 记录见仓库根目录 `assets/LICENSE.md`。

## 运行验收

```powershell
# 确定性回归（CI 默认运行，约 1 分钟）
cargo test -p raiden-app --test squat_benchmarks -- --nocapture

# 完整视频 → RTMPose → 分析器复核（可选，较慢）
cargo test -p raiden-app --test squat_benchmarks -- --ignored --nocapture

# 回放某个基准的关键点，打印每次 rep 与组后总结
cargo run -p raiden-app --example squat_replay -- benchmarks/squat/standard.keypoints.json
```

测试会逐帧打开真实清单，断言时间戳严格递增、帧数一致，然后：

- 有效次数误差 ≤ ±1 次/组；
- 遮挡基准恰好 1 次暂停、1 次恢复；
- 5 段 × 3 项方向与人工标注一致率 ≥ 80%；
- 三条建议不含「标准 / 错误 / 不达标」或医疗措辞。

## 人工标注规则

1. **有效次数**：站立 → 下蹲过最低点 → 站回直立，且最大髋部下沉达到
   `min_rep_depth`（默认 0.30）才计数。更浅的尝试不计数；仍计数的浅蹲在深度项中
   标为「偏浅」。
2. **下蹲深度**：`sufficient` 表示 ≥80% 的 rep 达到 `depth_good`；否则 `shallow`。
3. **膝盖内扣**：`tendency` 表示至少 1 个 rep 在最深点 65% 以上区间的最窄膝/踝比
   低于站立基线的 88%；否则 `stable`。
4. **下 / 上节奏**：`fast` 表示至少 1 个 rep 的下放 < 1.2 秒；否则 `steady`。
5. **暂停次数**：必需关键点连续不可见超过 2.0 秒的次数。暂停前未完成的 rep 不计。

## 新增一段基准

1. 把帧放进 `benchmarks/squat/frames-<name>/`（建议 15 FPS、宽度 ≤ 480、总量
   ≪ 20 MB），写一个 `<name>.frames.json`，时间戳来自帧清单而不是解码速度。
2. 用 bundled 模型生成关键点：

   ```powershell
   cargo run -p raiden-app --example pose_dump -- `
     --source benchmarks/squat/<name>.frames.json `
     --out benchmarks/squat/<name>.keypoints.json
   ```

3. 人工复核关键点与动作；如发现模型误判，直接修正 `<name>.keypoints.json`
   （它同时是模型输出和人工标注），并在 PR 里说明。若需生成合成变体，可把
   未重复的单 rep 关键点另存为 `*-source.keypoints.json` 再运行
   `squat_warp`；`standard-source.keypoints.json` 就是这样的源文件。
4. 写 `<name>.annotation.json`，格式参考现有文件。
5. 把名称加入 `crates/raiden-app/tests/squat_benchmarks.rs` 的 `BENCHMARKS`。
6. 运行上面的两条测试命令，确认次数误差、方向和措辞门禁。

如果新增的是真人录像，必须确认可再分发许可，并把来源、作者、许可证与 SHA-256
写入 `assets/LICENSE.md`；不要提交 owner 或团队成员的个人视频。
