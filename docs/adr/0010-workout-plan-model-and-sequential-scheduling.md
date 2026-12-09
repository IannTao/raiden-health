---
status: accepted
date: 2026-12-09
---

# V1.0 运动计划：按序打卡的轻周期模型与训练日完成判定

V1.0 要回答「明天练什么」。MVP-7 只有单次**训练会话**，用户第二天打开应用看到的是同一张开始卡片，无法形成周期。本期引入**运动计划**：由多个**训练日**组成的轻周期，每个训练日含一个或多个**动作**及其组数、目标有效次数与组间休息。

关键取舍是调度方式。两条路：绑定自然日历星期几，或按完成顺序推进。本 ADR 选择**按序打卡**，并在模型里预留星期字段但不实现。

## 模块边界

```text
raiden-plan（纯 crate）
  WorkoutPlan / PlanDay / PlanExercise
  调度：next_day_index、completed_days、paused
  判定：day_completed / day_partially_completed
  注入：today（本地日期字符串），不读系统时钟
        │
        ▼
raiden-store::SessionStore
  plans.json（version: 1，原子写）
        │
        ▼
raiden-app（计划页、首页今日卡片、方案切换）
```

- `raiden-plan` 不依赖 Bevy、文件系统或时钟。调用方把「今天」作为参数传入，测试可任意构造日期。
- 进度的唯一来源是 `raiden-plan` 的纯函数；`plans.json` 只负责原样存取。
- 训练日是否完成，由「该日每个动作的已完成组数」与「各自目标组数」比较得出，不从历史反推。

## 数据模型

```text
WorkoutPlan {
    id, name,
    schedule: Sequential | WeekdayMask,   // V1.0 只实现 Sequential
    days: [PlanDay],
}

PlanDay {
    exercises: [PlanExercise],            // 1..=5 个动作
}

PlanExercise {
    exercise_id,
    sets: 1..=5,
    target_reps,        // 按动作安全范围钳制后存储
    rest_seconds,       // 60..=90
}

PlanProgress {
    active_plan: PlanId | null,           // 同一时刻最多 1 个
    next_day_index,
    completed_days: BTreeSet<usize>,
    skipped_exercises: BTreeMap<usize, BTreeSet<ExerciseId>>,
    partial: BTreeMap<(usize, ExerciseId), u8>,  // 已完成组数
    paused: bool,
}
```

- 自定义计划上限 **20**，超限返回明确错误，界面给出中文提示，不静默失败。
- 内置模板 3 套：7 天高脚杯深蹲入门稳态（4 个训练日）、日常下肢巩固周计划（3 个训练日循环）、基础全身哑铃 3 动作循环。模板是只读静态数据；用户「使用模板」时复制为独立计划，后续编辑不影响模板。
- 删除或切换计划**不删除**任何**本地训练记录**；记录里的 `plan` 字段是名称与日序号的快照。

## 按序打卡规则

| 事件 | 结果 |
| --- | --- |
| 完成训练日 | `completed_days` 加入该日，`next_day_index` 前进到下一个未完成日；到末尾后停在末尾并标记计划周期完成 |
| 中途退出（≥ 1 组） | 写历史记录；`partial` 记录每个动作已完成组数；训练日保持未完成 |
| 补练已完成的训练日 | 照常写历史记录；`completed_days` 不重复计数 |
| 今日设为休息日 | **不改变任何计划状态**，仅当天隐藏任务卡片（贪睡到次日零点）；明天仍停在同一训练日 |
| 暂停计划 | 置 `paused`；恢复后 `next_day_index` 不变 |
| 重置进度 | 清空 `completed_days / partial / skipped`，`next_day_index` 归零，`paused` 保留 |
| 切换计划 | 只改变 `active_plan`；旧计划的进度原样保留 |

**为什么不做自然日历**：日历绑定会立刻产生「错过周三怎么办」的规则爆炸（补练、顺延、跳过、连续未完成计数），与「不设断签惩罚」的产品定位冲突。按序打卡只有「下一个未完成日」一个指针，状态空间小、可完全单测，也允许用户隔天练、一天练两次或停一周再回来。

## 训练日完成判定

训练日完成需同时满足：

1. 该日每个动作的已完成组数 ≥ 目标组数；**或**该动作被显式跳过；
2. 至少有一个动作真正完成（整日全部跳过不算完成）。

- 被跳过的动作在计划页标「已跳过」，不计入完成组数，也不写历史（0 组即跳过）。
- 部分完成的动作按实际完成组数写一条 `TrainingRecord`，`mode = assessed` 或 `demo_only` 由当时是否启用姿态评估决定。
- 计划页展示 `已完成 X / Y 个训练日`，与历史页的时间筛选口径完全独立（历史页另算组完成率）。

## 与历史、首页的接口

- 首页「今日训练」= `next_day_index` 指向的训练日；文案固定为「今日训练 · 第 X 训练日」。休息日只隐藏卡片，不改指针。
- 计划页训练日卡片状态：已完成 / 今日待练 / 后续 / 已跳过。
- 历史记录的 `plan` 快照写入 `plan_id`、`plan_name`、`day_index`，计划被删除后历史仍可展示「属于某计划第 X 天」。
- 汇总统计里的「计划日进度」只读当前激活计划的 `completed_days`，不受时间范围筛选影响。

## 持久化

`plans.json`：

```text
{ "version": 1, "plans": [...], "progress": {...} }
```

- 原子写：同目录临时文件 + `sync_all` + 改名。
- 文件缺失 → 空计划列表与空进度；损坏 / 非 UTF-8 / 未知版本 → 回退为空并保留 `.corrupt.bak`。
- 越界值加载时钳制：组数 1–5、次数按动作范围、休息 60–90 秒；`next_day_index` 钳制到合法范围。
- 单条计划损坏只丢该条，不阻塞其余计划。

## #39 实施备注（2026-12-10）

`raiden-plan` 已按本 ADR 落地为纯 crate（只依赖 `raiden-exercise` 的动作元数据，不读文件、系统时钟或随机源；计划 id 与本地日期字符串 `YYYY-MM-DD` 均由调用方注入，日期合法性用纯日历算术校验含闰年）。与上文草图相比，以下细则以本节为准：

- **三套内置模板参数写死在代码中**，稳定常量 id 为 `builtin_squat_7d` / `builtin_lower_weekly` / `builtin_fullbody_circuit`：
  - A「7 天高脚杯深蹲入门计划」：4 个训练日，第 1–4 天依次为高脚杯深蹲 2 组×8 次、2 组×10 次、3 组×8 次、3 组×10 次，组间休息 60 秒；「隔日练习」只是建议文案。
  - B「日常下肢巩固周计划」：3 个训练日依次为高脚杯深蹲 3 组×10 次、反向箭步蹲 3 组×10 次、两者各 3 组×10 次（动作间 90 秒）；10 次取自安全范围 8–12 的保守端，模板文案注明可进阶到 10–12 次。
  - C「基础全身哑铃循环计划」：仅 1 个训练日，依次为高脚杯深蹲、站姿哑铃推举、哑铃弯举各 3 组×10 次，组间 60 秒、动作间 90 秒；`repeats = true`。
- **模板启用即复制**：`enable_template(模板 id, 调用方新 id)` 把模板复制为用户计划并激活，副本计入 20 个上限；模板本身不落盘、不计数，编辑副本不影响模板。进度以副本 id 为键存入 `plans.json`，重启不会因重新生成 id 而丢失（模板 id 本身恒定，所以模板清单重启后不变）。
- **进度按计划分开存**（上文草图的单个 `PlanProgress` 扩展为 `plan_id → PlanProgress` 映射），字段为 `next_day_index`、`completed_days`、`partial_sets`（按 `(day_index, exercise_id)` 记累计完成组数）、`skipped_exercises`、`paused`、`rest_date`、`completed_cycles`。`next_day_index` 是派生值：恒等于第一个未完成训练日；非循环计划全部完成后取 `days.len()` 表示无下一日，较上文「停在末尾」一词更明确。
- **循环计划**：完成一轮的最后一个训练日时，`completed_cycles` 加一、清空当轮完成/部分/跳过状态、`next_day_index` 回到 0，不标记计划完成；进度展示为「已完成 N 个循环」。无识别伴练（`demo_only`）完成的组与正式识别同样计入完成判定，模式只影响历史徽标。
- **完成判定输入语义**（`record_day_attempt`）：`completed_sets` 是跨续练会话累积到该训练日的组数（由训练流层汇总后传入）；显式跳过的动作以跳过为准、不记组数，跳过记录在该日完成后仍保留供计划页展示「已跳过」，直至重置进度、循环翻篇或编辑计划时按新结构清理；未上报的动作保持既有部分组数、零组则阻挡完成；全部跳过或全部零组不完成、不产生历史条目（`recordable` 只含未跳过且组数 ≥ 1 的动作）；补练已完成训练日仍返回其历史条目，但不重复计数；暂停中的计划拒绝记录 attempt。编辑计划只按新结构清理进度，不会追溯完成。
- **`plans.json` v1 字段**：`plans[]`（`id/name/schedule/repeats/description_zh/source_template_id/days[]`，训练日含 `inter_exercise_rest_seconds` 与动作的 `exercise_id/sets/target_reps/rest_seconds/weight_note`）、`active_plan_id`、`progress[]`（逐计划条目，`partial_sets`/`skipped_exercises` 以行列表存相对键）。加载时单条计划损坏只丢该条并计数，重复 id 与超过 20 个的部分同样丢弃计数；越界数值经领域构造函数钳制；孤儿进度条目丢弃、悬空激活 id 置空；整体不可用才走 `.corrupt.bak` 保留 3 份的回退。`schedule` 的 `weekday_mask` 只存取，V1.0 调度仍按顺序执行。
- **休息日**：`rest_date` 只存日期字符串，仅当注入的今天与之相等时生效（次日自动视为非休息日，不改任何进度字段）；另提供显式清理接口供应用在日期变化时调用。

## Consequences

- 计划逻辑可完全无头单测：推进、顺延、休息日不变、暂停恢复、跳过、补练不重复计数、上限 20、重启一致。
- 没有日历绑定，就没有「到点提醒」「本周应练几天」这类能力；这是 V1.0 的刻意边界，V1.1 才落地 `WeekdayMask`。
- 「今天」由调用方注入，测试不需要伪造系统时间；跨零点时由 app 每帧比较本地日期变化并刷新首页卡片。
- 计划模板的内容随动作库变化：V1.0 的第三套模板依赖五个动作全部可用，若砍尾导致动作不足，该模板随砍尾动作一起延后。
