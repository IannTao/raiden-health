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

## Consequences

- 计划逻辑可完全无头单测：推进、顺延、休息日不变、暂停恢复、跳过、补练不重复计数、上限 20、重启一致。
- 没有日历绑定，就没有「到点提醒」「本周应练几天」这类能力；这是 V1.0 的刻意边界，V1.1 才落地 `WeekdayMask`。
- 「今天」由调用方注入，测试不需要伪造系统时间；跨零点时由 app 每帧比较本地日期变化并刷新首页卡片。
- 计划模板的内容随动作库变化：V1.0 的第三套模板依赖五个动作全部可用，若砍尾导致动作不足，该模板随砍尾动作一起延后。
