# MVP-7 开发机验证记录（2026-12-08）

环境：

- Windows 11 专业版 26300
- Intel Core i5-13600KF（14 核 / 20 线程）
- NVIDIA GeForce RTX 4090（UI 渲染；姿态推理走 CPU）
- Rust 1.100.1、Bevy 0.20.1；以下命令均为 **debug** 构建
- 系统本地时区 UTC+8

owner 2026-12-06 已明确：不再要求专门的核显机器，开发机核对通过即可；硬件差异
作为风险保留。

GUI 核对只做集中短时运行，使用 `RAIDEN_CAMERA_SOURCE=video:...` 回放基准，并把
`APPDATA` 指向临时目录，避免污染 owner 的真实训练记录。

## 1. 30 条环形记录与趋势（无窗口）

```powershell
cargo test -p raiden-history -- --nocapture
```

结果：**14 个测试全部通过**，覆盖：

- 0 组记录无法构造；1 组写入并显示 `1/3 组`；
- 连续 31 条只保留最新 30 条，队首为被淘汰后最旧的记录；
- 乱序输入按完成时间重排，>`30` 条时保留最新 30 条；
- 会话内与历史两项趋势：深度/内扣/节奏的变好、稳定、回落、单组数据不足；
- 每一步都在 30 条窗口上重算，`from_records` 两次结果与趋势完全一致；
- 指标越界、NaN、Infinity 被钳制；公开文案不含「标准 / 错误 / 不达标 / 诊断 / 治疗」。

## 2. 持久化契约（临时目录注入）

```powershell
cargo test -p raiden-store -- --nocapture
```

结果：**21 个测试全部通过**（其中 11 个是 `history.json`）。关键项：

- 连续 31 次「push + save」后重新加载：只剩最新 30 条，第一条时间戳从 1 开始；
- 重建 `SessionStore` 模拟重启：30 条记录与三项趋势和写入前完全一致；
- 0 组 / 不完整记录在加载时被丢弃并计数；损坏 JSON、非 UTF-8、未知版本回退为空历史；
- 越界字段钳制、原子写入无临时文件残留、`session.json` 与 `history.json` 同目录。

## 3. 0 组 / 1 组 / 3 组（app 单测）

```powershell
cargo test -p raiden-app --lib -- --nocapture
```

结果：**46 passed / 2 ignored**。新增：

- `a_first_set_abort_produces_no_training_record`：0 组 → `None`；
- `ending_after_one_set_produces_a_one_of_three_record`：`1/3 组`；
- `a_full_three_set_session_records_three_of_three`：`3/3 组`；
- `history::tests`：记录行、日期形状、写盘后重启恢复、0 组拒绝。

## 4. 默认节奏 4.5–6 分钟

```powershell
cargo test -p raiden-app --test session_timing -- --nocapture
```

`standard.keypoints.json` 的 10 次有效动作由真实 `SquatAnalyzer` 逐帧回放，
`SetEnded` 时间戳给出单组实际时长：

```text
standard set: 56.93s for 10 reps (5.693s/rep)
default-session model: 示范 36.0s + 动作 170.8s + 休息 120.0s + 站位 4.5s = 331.3s（5:31）
```

- 示范：内置 36 秒时间线（9 × 4 秒），落在产品 30–45 秒范围。
- 动作：`5.693 s/rep × 10 次 × 3 组 = 170.8 s`，与 standard 基准 15 FPS 的
  86 帧/循环一致（提交清单为 56.93 s / 10 次）。
- 休息：默认 2 × 60 秒。
- 站位：3 × 1.5 秒。
- 合计 **331.3 秒 ≈ 5 分 31 秒**，落在 270–360 秒验收窗口内。

误差来源：模型不含用户点击「+15 秒」、暂停或额外停留；真实 GUI 的 3D 渲染、
模型加载与页面切换还会引入约 1–3 秒的一次性开销。实测 1 组（`fast` 基准）从进入
跟练到 `SetEnded` 约 23 秒，与 `fast` 的 0.4× 时间轴一致，说明回放按时钟推进而
不是按帧数硬跑。

## 5. 3D / 姿态 FPS 与提示延迟（GUI 短时）

### 5.1 开场示范（3D）

`RAIDEN_START_SCREEN=demo`，运行 18 秒后关闭。日志中的平滑采样：

```text
性能采样：示范 · 平滑 62 FPS
性能采样：示范 · 平滑 94 FPS
性能采样：示范 · 平滑 82 FPS
```

- 窗口 1180×820，debug 构建，RTX 4090；
- 3D ≥ 30 FPS：**通过**（最低采样 62 FPS）。

### 5.2 跟练与姿态

`RAIDEN_CAMERA_SOURCE=video:benchmarks/squat/fast.frames.json`，
`RAIDEN_START_SCREEN=workout`：

```text
性能采样：跟练 · 平滑 70 FPS · 采集 37.5 FPS · 姿态推理 37.5 FPS · 单帧 10 ms · 最近提示延迟 169 ms
性能采样：跟练 · 平滑 71 FPS · 采集 37.5 FPS · 姿态推理 37.5 FPS · 单帧 11 ms · 最近提示延迟 37 ms
性能采样：跟练 · 平滑 72 FPS · 采集 37.5 FPS · 姿态推理 37.4 FPS · 单帧 10 ms
性能采样：休息 · 平滑 83 FPS
```

- 姿态推理 37.4–37.7 FPS，单帧 10–13 ms，**高于 15 FPS 验收线**；
- 跟练/休息 UI 平滑 68–83 FPS，高于 30 FPS；
- 采集与推理 FPS 相同，是因为视频源按 15 FPS 清单推进，推理线程跟上后显示的是
  实际处理速率；真实摄像头在 MVP-4 记录中为 75–110 FPS。
- 提示延迟日志：

```text
实时提示端到端延迟：下放过快 检测到播报开始 186.4 ms
实时提示端到端延迟：下放过快 检测到播报开始 38.9 ms
实时提示端到端延迟：下放过快 检测到播报开始 174 ms
实时提示端到端延迟：下放过快 检测到播报开始 16 ms
```

首条包含模型冷启动与首次合成，186.4 ms；后续 16–39 ms。均 **< 500 ms**。
继续复用 MVP-6 的 `live_cue_audio_ready_latency_is_below_500ms` 测试入口。

## 6. 0 组退出不写记录（GUI）

在临时 `APPDATA` 下启动跟练，9 秒后发送 `Esc`（`PostMessage` 到窗体的
`WM_KEYDOWN/WM_KEYUP`，不抢占鼠标），日志：

```text
训练已结束：计次、倒计时与语音立即停止
本次训练未完成任何组，不写入本地训练记录
```

`history.json` 不存在。证明第 1 组未完成即退出不会污染趋势。

## 7. 中途结束（1 组）→ 总结页 + 写盘（GUI）

同一个临时目录，回放 `fast` 基准；第 1 组自动结束后发送 `Esc`：

```text
第 1 组结束：10 次（Some(TargetReached)）
进入组间休息：第 1 组已完成，倒计时 60 秒
训练已结束：计次、倒计时与语音立即停止
本次训练结束：完成 1/3 组，共 10 次有效次数，写入本地训练记录
```

随后 `history.json` 内容（节选）：

```json
{
  "version": 1,
  "records": [
    {
      "finished_at_unix_seconds": 1796659917,
      "completed_sets": 1,
      "total_sets": 3,
      "target_reps": 10,
      "sets": [
        {
          "reps": 10,
          "depth_sufficient": 1.0,
          "knee_inward_tendency": 0.0,
          "fast_descent": 1.0,
          "average_descent_seconds": 0.9947,
          "average_ascent_seconds": 0.696
        }
      ]
    }
  ]
}
```

总结页截图核对（1180×820）：

- 标题「本次训练结束」，`1/3 组`，共 10 次有效次数；
- 日期时间 `2026-12-08 00:17`（UTC+8，与日志 UTC 16:17 一致）；
- 三项指标卡：深度 100% 充分、内扣倾向 0%、下放平均 1.0 秒 / 起身 0.7 秒 / 偏快 100%；
- 趋势措辞「组数还少，暂时看不出变化 –」；
- 温和建议「这次完成了 1 / 3 组，已经是有效的练习…」；
- 绿色状态「已保存到本机 · 最近 30 次滚动保留」；
- 返回首页按钮可见；无乱码、无 panic。

重启应用后日志出现：

```text
已恢复本地训练记录：…\raiden-health\history.json（1 条）
```

首页截图核对：显示「最近训练趋势」、`1 / 30 次`、三项平均值与趋势摘要；
`1/30` 卡片与「展开最近记录」按钮可见。首页内容超过 820 高度时可用滚轮滚动，
滚动后页脚「无账号 · 无云端 · 无外网请求 · 所有数据仅保存在本机」可见。

## 8. 零网络

- 源码扫描：`crates/**/*.rs` 中没有 `TcpStream`、`UdpSocket`、`ToSocketAddrs`、
  `std::net`、`reqwest`、`ureq`、`hyper`、`http://` 或 `https://` 调用。
- GUI 日志扫描：所有运行日志中没有 `DNS`、`connect`、`socket`、`network`、
  `http`、`ERROR` 或 `failed` 行。
- 依赖树中的 `ureq`/`rustls` 来自 `sherpa-onnx-sys` 的 **构建期**工具；运行期
  只加载提交到 `assets/` 的模型与 ONNX Runtime DLL。issue 已明确构建期下载不算
  运行期网络。

## 9. 静态检查

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

结果：三条全部通过。`cargo test` 所有 test result 均为 `ok`；2 个 `#[ignore]`
（真实神经网络 TTS 延迟、真实音频播放）和 1 个 `#[ignore]`（完整模型基准）
按需运行。

## 遗留风险

1. **未在集成显卡实机复测**：owner 已改为开发机核对通过即可；3D 场景约 19 个
   方盒、无阴影、无纹理、关闭 MSAA，按复杂度估算核显仍应高于 30 FPS，但没有
   实机数字。若后续恢复核显要求，应在 Intel UHD / AMD Vega 级机器重跑第 5 节。
2. **GUI 只实测了 1 组中途结束的总结页**；完整 3 组 3/3 的写盘与趋势由
   `raiden-app` 单测和 `raiden-store` 30 条重启测试覆盖。没有在 GUI 中等待 3 组
   + 2 次 60 秒休息（约 5.5 分钟），以免打扰 owner。
3. **耗时口径不含用户行为**：手动「+15 秒」、暂停、重复观看示范都会让实际时间
   超出 4.5–6 分钟；验收按默认节奏计算。
4. **0 次有效次数的“结束本组”** 仍算一个已结束的组（沿用 MVP-6 语义），会生成
   该组 0 次、深度 0% 的记录。正常用户不会这样操作；若产品要求“0 次不算组”，
   需要在 `apply_set_end` 增加一次 `reps > 0` 判断。
5. **趋势是启发式**：一半对一半的均值差 + 5 个百分点阈值，只描述本机历史内的
   相对变化，不构成训练计划或医疗建议。2D 关键点的透视/遮挡误差仍会传递到趋势。
6. **本地时间依赖系统时区**：记录保存 UTC 秒，显示时用 `chrono::Local`；
   系统时区错误会显示错误日期，但记录本身仍按时间戳正确排序。
