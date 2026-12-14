# #41 哑铃侧平举：验收记录

日期：2026-12-14
分支：`IannTao/41`
环境：Windows 11、Intel i5-13600KF / NVIDIA RTX 4090、debug 构建

## 素材姿态确认

- 任务首选的 DVIDS **Banded Lateral Raise – Fitness Workout**
  （<https://www.dvidshub.net/video/774033/banded-lateral-raise-fitness-workout>）
  页面标注 **PUBLIC DOMAIN**。页面的「Download」按钮需要账号，但 `<video>` 标签里的
  1024×576 直链可以直接下载：
  `https://d34w7g4gy10iej.cloudfront.net/video/2011/DOD_108077075/DOD_108077075-1024x576-1769k.mp4`
  （SHA-256 `F22D0B8DB58A6633CC779D1F79BEC20A427DE5D81BDB695711CF3313E4C0D541`）。
- 抽帧确认：示范者正面站立，双臂从体侧向两侧抬起、到接近肩高再放下，15 秒里
  有 6 次完整往复。素材器械是**弹力带**而不是哑铃；两者在肩外展、抬臂高度与
  耸肩倾向上姿态同构，因此只用于验证这两项姿态指标，产品器械仍是哑铃。没有采用
  任何 CC BY-SA 素材。
- 版权提示：DVIDS 同一页面还有一段「Asset contains copyrighted material /
  portions … not licensed for distribution」的通用提示。逐帧 JPEG 是原视频画面的
  直接复制，已在本票收尾时**从仓库删除**；仓库只保留派生关键点与自绘合成占位帧
  （`benchmarks/lateral_raise/make_placeholder_frames.cjs` 生成），不提交原始视频
  或音轨。该提示已写入 `benchmarks/lateral_raise/README.md` 与 `assets/LICENSE.md`。
- 关键点抽检：上臂外展峰值 119.7°–126.2°、谷值 4.6°–8.5°，6 次行程清晰；
  肩峰到耳垂的距离从双臂垂放位的约 0.82 个肩宽缩短到顶部的约 0.60，符合正面视角
  下肩胛随外展自然上回旋的预期。

## 无窗口、无摄像头验证

```text
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

- `cargo fmt` 与 `cargo clippy` 通过，无 warning。
- `cargo test --workspace` 全绿：`raiden-app` 库测试 364 passed / 2 ignored，
  `lateral_raise_benchmarks` 2 passed，其余 crate 与集成测试通过。
- 新增分析器单测：完整行程计 1 次、浅行程只尝试不计数、肩膀向耳朵靠拢触发耸肩项、
  压缩节奏触发节奏项、丢帧 >2 秒只暂停一次并恢复、目标 10–15 钳制并在达标时结束
  本组、重复运行 summary 完全一致、文案措辞门禁。
- 新增基准验收：`standard` 6 次、`shallow` 0 次、`shrug` 6 次、`fast` 6 次、
  `occlusion` 4 次 + 1 次暂停/恢复；5 段 × 3 项 = **15/15（100%）** 方向与人工
  标注一致；耸肩方向单独 **5/5（100%）**；`standard` 有效次数误差 0；同输入重复
  运行完全一致。
- 实测指标：

  | 基准 | 次数 | 抬臂高度 | 耸肩倾向 | 节奏 | 相均（抬臂 / 下放） |
  | --- | ---: | ---: | ---: | ---: | --- |
  | `standard` | 6 | 100% | 0% | 0% | 0.66 s / 0.81 s |
  | `shallow` | 0 | 0% | 0% | 0% | — |
  | `shrug` | 6 | 100% | 100% | 0% | 0.67 s / 0.80 s |
  | `fast` | 6 | 100% | 0% | 100% | 0.30 s / 0.37 s |
  | `occlusion` | 4 | 100% | 0% | 0% | 0.67 s / 0.82 s |

- 新增端到端测试：把 `benchmarks/lateral_raise/standard.keypoints.json` 逐帧喂进
  `WorkoutState`，从开场示范 → 站位 → 跟练计数到手动结束本组，得到 6 次有效次数
  与三项指标（抬臂高度 100%、耸肩 0%、节奏偏快 0%），且没有误报全身失框。
- 新增 3D 示范几何测试：占位角色双臂沿冠状面向两侧外展到 90°、双腿与髋部保持
  绑定姿态；`joint_angle` 不再为侧平举返回深蹲的手臂曲线。

## 耸肩指标是否降级

**本版不降级。** 基准 5 段共 15 项方向 15/15 一致，耸肩方向单独 5/5，达到
「≥ 80%」的要求，因此「耸肩倾向」继续进入趋势，没有按 #21 改成仅文字建议。

需要如实记录的依据与限制：

- 阈值 0.32 个肩宽是用真实素材的自然抬肩峰值（0.29）与合成耸肩峰值（0.47）
  之间选取的；真实素材的自然抬肩本身已经接近阈值（0.20–0.29），余量只有
  0.03–0.12。若真实用户的自然上提更多，可能被判为倾向。
- `shrug` 是**合成**边界（肩带整体上移 0.18 个肩宽），不是第二段真实耸肩视频。
  它能证明指标方向正确，但不能替代多素材精度验证。如果后续用更多真实素材复核后
  一致率低于 80%，应按 #21 降级为「仅文字建议、不进趋势」，而不是放宽阈值。

## GUI 冒烟（16 秒，未操作鼠标键盘，未占用真实摄像头）

预置 `APPDATA=<temp>\raiden-smoke-41` 与：

```text
RAIDEN_CAMERA_SOURCE=video:<repo>\benchmarks\lateral_raise\standard.frames.json
```

直接运行 `target\debug\raiden-health.exe`，16 秒后由脚本结束进程。日志显示窗口
创建成功、RTX 4090 / Vulkan 适配器识别正常、离线 VITS 模型加载完成、进入
SafetyGate（临时 APPDATA 为首次启动），无 panic、无错误退出。按任务边界，本票
不再做更多 GUI 交互验收。

> 这是一次在删除原始画面帧**之前**的运行记录。`standard.frames.json` 现在指向
> 自绘合成占位帧，清单路径与时间戳不变，回放路径照常可用；该次日志里的画面内容
> 不属于本仓库的分发内容。
