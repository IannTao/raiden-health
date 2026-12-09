---
status: accepted
date: 2026-12-06
amended: 2026-12-09
---

# Cargo workspace 分层与版本化 SessionStore

为 MVP-1 及后续 3D 示范、语音、姿态管线建立可扩展边界，仓库采用三个 crate 的 Cargo workspace：

- **`raiden-domain`**：纯领域规则，包括安全门禁状态机、`Exercise`、目标次数与组间休息的范围钳制。不依赖 Bevy、渲染、文件系统或存储格式。
- **`raiden-store`**：版本化本地 JSON 持久化。`SessionStore` 通过构造参数接收文件路径，UI 不感知路径；测试用临时目录重建 store 模拟关闭重启。
- **`raiden-app`**：唯一的 Bevy/窗口/渲染层，负责中文字体回退、屏幕状态与点击事件，将领域与存储组合起来。

> **V1 修订（2026-12-09）**：`session.json` 升为 `version: 2`，承载全部偏好分区与安全条款版本；角色选择开始持久化；运动计划与本地训练记录分别落在 `plans.json`（v1）与 `history.json`（v2）。本 ADR 的 crate 分层原则不变，V1 在其上新增三个纯 crate。详见 ADR-0009（动作抽象）、ADR-0010（计划模型）、ADR-0011（设置与备份）。

## crate 分层（V1.0）

| crate | 职责 | 是否依赖 Bevy / I/O |
| --- | --- | --- |
| `raiden-domain` | 安全门禁、组数/次数/休息钳制、`RestTimer` | 否 |
| `raiden-pose` | 采集源接口、关键点、站位自检 | 否 |
| `raiden-exercise` | `ExerciseId`、`ExerciseSpec`、`ExerciseAnalyzer` 与五个实现 | 否 |
| `raiden-cue` | 实时轻提示仲裁 | 否 |
| `raiden-plan` | 运动计划模型、按序调度、完成判定 | 否 |
| `raiden-flow` | 运动页面序列状态机（示范/站位/倒数/跟练/休息/过渡/总结） | 否 |
| `raiden-history` | 训练记录、趋势、按动作分组 | 否 |
| `raiden-avatar` | `.glb` 校验与骨骼契约 | 否 |
| `raiden-voice` | 语音仲裁与引擎接口 | 否 |
| `raiden-store` | `session.json` / `plans.json` / `history.json` 的原子读写、v1→v2 兼容、备份导入导出 | 仅文件 I/O |
| `raiden-app` | 窗口、渲染、摄像头、音频、取系统时间 | 是 |

只有 `raiden-app` 依赖 Bevy；所有确定性规则可在 `cargo test` 中无窗口跑完。

## `session.json` v2

`safety_acknowledged` 与 `preferences` 不再平铺，改为分区：

```text
{
  "version": 2,
  "safety": { "acknowledged", "policy_version", "acknowledged_version" },
  "training": { "sets", "target_reps", "rest_seconds", "inter_exercise_rest_seconds",
                "demo_mode", "auto_countdown", "companion_window" },
  "camera": { "device_id", "mirror", "show_keypoints", "show_reference_frame", "show_debug_metrics" },
  "voice": { "muted", "volume", "rate", "demo_voice", "live_cue_voice", "rep_count_voice",
             "rest_voice", "vits_dir" },
  "avatar": { "selected_path", "cached_file" },
  "ui": { "fullscreen", "fullscreen_on_workout", "large_text" }
}
```

- **v1 读取兼容**：`safety_acknowledged → safety.acknowledged`、`acknowledged_version = 0`（旧用户下次启动复签一次）、`preferences.target_reps / rest_seconds → training`，其余取默认值；读时兼容，下一次正常保存时写成 v2。
- **钳制**：组数 1–5、目标次数按动作安全范围、组间休息 60–90 秒、音量 0–1、枚举字段非法值回退默认。
- **失败回退**：文件缺失、损坏、非 UTF-8、未知版本一律回退默认值并保留 `.corrupt.bak`，不崩溃。
- **写入**：同目录临时文件 + `sync_all` + 原子改名；同步小文件（< 4 KB）在主线程完成，写入失败只影响持久化，不阻断当前操作。

## #23 实施备注（2026-12-10）

- `session.json` v2 已按上方分区落地（`safety` 落盘键为 `acknowledged`，v1 的平铺键 `safety_acknowledged` 只在读取迁移时出现）；`training.demo_mode` 取值 `full | brief | skip`，与 `raiden-exercise::DemoMode` 对齐。ADR-0011 的分区字段表以其实施备注为准。
- 安全版本字段本 issue 只落盘：`policy_version = 1`（本构建发布版本），v1 迁移与新建用户 `acknowledged_version = 0`。按版本拦截复签（`acknowledged_version < policy_version` 时重新门禁）由 #25 实现，#23 不改变当前放行行为。
- 损坏策略统一为：整体不可解析 / 未知版本 → 移为 `<file>.corrupt.bak` 并保留最近 3 份轮转（`.bak`、`.bak.1`、`.bak.2`），回退安全默认值，下次加载为 `Missing`、下次保存写新 v2；`history.json` 单条损坏只丢该条。测试用临时目录注入路径模拟重启，并以残缺临时文件验证原子写不产生半写正式文件。
- 本 issue 不实现 `plans.json`（#39）、备份导入导出（#46）与设置中心 UI（#34）；`raiden-app` 只接线安全确认与训练的 target/rest，并透传其余分区。
- 回滚点为 #23 之前的 `ff84c14`；旧二进制对 v2 文件按未知版本回退默认并留 `.corrupt.bak`，不按字段猜测。

## Consequences

- 后续 `CameraSource`、`PoseEstimator`、`ExerciseAnalyzer`、`LiveCueArbitrator`、`VoiceCoach`、`AvatarLoader` 继续以 Trait 或独立 crate 收口在硬件/OS 边界，核心状态机只消费结构化输入。
- 版本化 schema 与原子写规则对三个 JSON 文件一致；删除或降级任何一个文件都不会让另外两个失效。
- `session.json` 从「安全确认 + 两个偏好」扩展为完整设置中心，仍保持单文件原子性：不会出现半新半旧的偏好组合。
- 角色持久化改变了 MVP-7「角色选择不写入 `session.json`」的约束；缓存丢失时按 ADR-0011 自动回退内置角色。
- 本期仍不实现任何网络客户端、遥测、云同步或远端资源加载，断网运行与联网运行完全等价。
- 训练参数写入仍是同步小文件操作；历史记录无上限增长后，加载与保存移到工作线程是后续优化项，不影响本 ADR 的 schema 决策。
