---
status: accepted
date: 2026-12-07
amended: 2026-12-09
---

# MVP-7 训练结束总结、本地记录与趋势口径

MVP-7 在 MVP-6 的三组闭环之后补上“训练结束后看到什么”和“下次打开还能看到什么”：结束总结页展示日期时间、实际完成组数（`2/3 组`）与三项指标的整体趋势；首页提供最近训练趋势入口；`history.json` 滚动保存最近 30 条本地训练记录。全程仍然离线、无账号、无云同步。

> **V1 修订（2026-12-09）**：取消 30 条上限与自动淘汰；记录从「一次训练会话一条」改为「一次动作练习一条」，多条共享 `session_group`；`SetMetrics` 从深蹲专用字段改为按 `exercise_id` 解释的三项指标；新增 `mode`（`assessed` / `demo_only`）、计划快照、体感与备注。趋势仍用「较旧一半 vs 较新一半 ≥ 5 个百分点」，窗口改为同一动作最近 30 次。v1 记录读时兼容，下次保存写 v2。详见 ADR-0009、ADR-0010、ADR-0011。

## 模块边界

```text
raiden-exercise::ExerciseAnalyzer
        │  该动作的三项统计（由 ExerciseSpec 定义）
        ▼
raiden-history::SetMetrics / TrainingRecord / TrainingHistory
        │  无上限存储、按动作趋势裁决、session_group 分组、温和文案
        ▼
raiden-store::SessionStore::load_history / save_history
        │  只负责 history.json 的原子读写、v1→v2 兼容与损坏回退
        ▼
raiden-app::SummaryState / Summary / Home / History
```

- **`raiden-exercise`** 提供每个动作的确定性实现与固定三项指标；`raiden-history` 不再依赖具体分析器，只消费 `ExerciseId` 与指标值。
- **`raiden-history`** 是不依赖 Bevy、文件系统、系统时钟或窗口的纯 crate。`SetMetrics::from_summary` 只读取已经确定的 `SetSummary`，不重新判定动作。
- **`raiden-store`** 只负责 `history.json` 的映射、读写与版本兼容；容量、分组、删除与趋势都不在 store 里。
- **`raiden-app`** 负责取系统时间、格式化本地日期、渲染总结页与历史页，并在每个动作练习结束时调用一次写盘。
- `session.json` 的 schema 由 ADR-0011 定义；本 ADR 只约束 `history.json`。

## 记录契约（V1 修订）

| 规则 | 实现 |
| --- | --- |
| 容量 | **无上限**；`HISTORY_CAPACITY` 在 V1.0 起不再作为淘汰阈值并最终移除 |
| 追加 | `TrainingHistory::push` 追加到队尾 |
| 淘汰 | **不自动淘汰**；只由用户单条删除或按筛选批量删除 |
| 写入门槛 | 每个动作练习 `completed_sets >= 1` 才构造 `TrainingRecord`；0 组退出返回 `None`，不写内存也不写盘 |
| 分组 | 同一次训练日的多条记录共享 `session_group`，由调用方在训练日开始时用 `TrainingHistory::next_session_group()` 分配一次并复用；`push` 不改写已分配值，0 为无效并拒绝。重复 group 合法（同一训练日多动作）。历史页默认折叠，趋势仍按单条记录取点 |
| 重启恢复 | 读取时按 `finished_at_unix_seconds` 升序重建，再走同一个 `push`，顺序与运行时一致 |
| 损坏回退 | 缺失/不可读/非法 JSON/未知版本 → 空历史 + 对应 `LoadStatus`；单条无效记录被丢弃并计入 `dropped`；原文件保留为 `.corrupt.bak`，最多 3 份 |
| 版本迁移 | 读 v1 记录：`exercise_id = goblet_squat`、`mode = assessed`、`session_group` 按 `finished_at` 升序（同时间戳保持文件原序）生成 1..n、一条一个 group，`started_at = finished_at`、`plan / feel / note` 为空；下一次正常保存写 v2 |
| 原子写 | 同目录临时文件 + `sync_all` + 改名，失败只影响持久化，不阻断当前操作 |

`TrainingRecord` v2 保存：

```text
session_group, started_at_unix_seconds, finished_at_unix_seconds,
exercise_id, plan { plan_id, plan_name, day_index } | null,
mode: assessed | demo_only,
completed_sets, total_sets,
sets[] { target_reps, reps, 三项指标 },
feel: easy | good | hard | null,
note: string | null
```

- 逐组保存 `target_reps`：休息页允许微调下一组目标次数，记录必须能反映每组真实目标，而不是一个会话级常数。
- 保存原始分组指标而不是汇总值，使趋势在重启后可由同一套纯函数重算。
- `demo_only` 记录只含组数、时长、体感与备注，不含指标；趋势与质量统计显式跳过。
- `plan` 是快照：计划被删除或改名后，历史仍显示当时所属的计划名与训练日序号。

## 三项趋势口径

每个动作恰好三项**动作指标**，名称、方向与单位由 `ExerciseSpec` 定义（ADR-0009）；高脚杯深蹲沿用 MVP-5：

| 指标 | 单组数值 | 方向 |
| --- | --- | --- |
| 下蹲深度 | `depth.sufficient / reps` | 越高越好 |
| 膝盖内扣 | `valgus.tendency_reps / reps` | 越低越好 |
| 下 / 上节奏 | `fast_descent_reps / reps`，另展示平均下放/起身秒数 | 越低越好 |

趋势使用“较旧一半 vs 较新一半”的均值差：

```text
delta = mean(newer half) - mean(older half)      (深度，越高越好)
delta = mean(older half) - mean(newer half)      (内扣 / 节奏，越低越好)
delta >= +0.05  → 变好
delta <= -0.05  → 略有回落
其余            → 基本稳定
少于 2 个点     → 数据还少
```

- 会话内趋势按“组”取点：3 组时旧半为第 1 组，新半为第 2–3 组均值；1 组时明确显示“组数还少”。
- 历史趋势**按单一动作**取点：先把一次动作练习的各组指标等权平均成一个点，再取该动作最近 **30 次**，做同样的一半对一半比较。不同动作的指标不合并、不比较。
- 首页摘要展示“最近一次练习动作”的三项均值与趋势，并标注动作名；完整趋势在「历史回顾」页查看。
- `mode = demo_only` 的记录不参与任何趋势与质量统计。
- 0.05（5 个百分点）是显示阈值，不是动作合格线；它只避免把普通波动说成趋势。已在 ADR-0006 的阈值体系之外单列，修改它不需要改分析器。
- 文案只用“更充分 / 基本稳定 / 略有回落 / 倾向在减少”等温和措辞，不出现“标准 / 错误 / 不达标”，也不做医疗判断或诊断。

## 结束总结页与写盘时机

```text
本动作最后一组结束（TargetReached / Manual）
        └─► 训练日还有动作 → 动作间过渡 ─► 下一动作示范
        └─► 已是最后一个动作 → SessionEndRequest
中途「结束训练」/ Esc（completed_sets >= 1）
        └─► state.stop() ─► SessionEndRequest
                              │
                              ▼
                 finalize_session（每次只消费一次）
                  ├─ 0 组：清空，回首页或计划页，不写 history.json
                  └─ ≥1 组：逐动作 TrainingRecord → push → save_history → Screen::Summary
```

- 写盘发生在进入总结页之前，因此总结页展示的“已保存到本机”与磁盘状态一致；写盘失败时页面明确显示“本次记录未能写入磁盘，仅当前运行可见”。
- 多动作训练日按动作分别写记录，共享 `session_group`；总结页逐动作展示并汇总训练日整体完成情况。
- 跳过且 0 组的动作不写记录；部分完成的动作按实际完成组数写一条记录。
- 第 1 组未完成即退出（0 组）直接回首页或计划页；`TrainingRecord::new` 与 `TrainingHistory::push` 双重拒绝 0 组记录，不污染趋势。
- 日期时间只在写记录和渲染时读取系统时钟；计数、提示仲裁和休息倒计时仍然只消费帧时间戳，不因本功能改变确定性。

## 默认 4.5–6 分钟口径

默认配置的确定性模型：

```text
开场示范            36.0 s   （9 × 4 s，产品范围 30–45 s）
3 组 × 10 次动作    3 × 10 × 5.693 s = 170.8 s
2 次组间休息        2 × 60 s = 120 s
3 次站位自检        3 × 1.5 s = 4.5 s
合计                331.3 s ≈ 5 分 31 秒
```

- `5.693 s` 来自提交的 `benchmarks/squat/standard.frames.json`：一段 86 帧、15 FPS 的完整标准 rep，10 次循环实测 56.93 s。集成测试 `session_timing` 把该清单逐帧喂给真实 `SquatAnalyzer`，用 `SetEnded` 时间戳复核单组时长，再套用示范/休息/站位常数。
- 该模型不含用户手动「+15 秒」延长休息、暂停、或额外停留首页的时间；这些属于用户选择，不计入“默认节奏”。
- GUI 短流程另有实测记录，误差来源与机器信息写在 `docs/validation/mvp-7/README.md`。

## #23 实施备注（2026-12-10）

- `HISTORY_CAPACITY` 已移除：`TrainingHistory` 无上限追加、永不淘汰；31 / 50 / 100 条写入后全部可读有测试覆盖。趋势窗口仍是每动作最近 30 次 `assessed` 记录——那是展示窗口，不是存储上限。
- 趋势与总量的口径已在 `raiden-history` 查询层分开（UI 留 #32/#33）：`HistorySummary` 的 `sessions / completed_sets / total_reps` 统计全部记录（所有动作、两种模式，`demo_only` 照常计数）；`averages / trends` 只取目标动作最近 30 次 `assessed` 记录，`demo_only` 与其他动作永不进入。
- `sets[]` 落盘为 `{target_reps, reps, values[3], average_phase_seconds[2]}`，指标按该记录 `exercise_id` 的 `ExerciseSpec` 顺序解释；`demo_only` 的 sets 保存 target/reps 与三项零指标，靠 `mode` 排除出趋势。`completed_sets` 由 sets 长度导出，读取时以持久化计数、目标组数、实际 sets 三者中最小者为准。
- `started_at_unix_seconds` 为必填非 optional，由 app 在会话开始时打戳传入；v1 迁移填 `started = finished`。`plan.day_index` 存 0 起始序号，UI 展示时 +1。
- `session_group` 由调用方分配（见上表分组行）：app 在一次训练开始/结束写盘时用 `next_session_group()` 取值，多动作训练日由 #45 的 flow 在训练日开始时取一次、整日复用；push 不得自动改写；读取时 group 为 0 按单条损坏丢弃，重复 group 合法保留。
- 迁移夹具 `crates/raiden-store/tests/fixtures/history-v1.json` 由 #23 之前的 v1 `save_history` 代码（`ff84c14`）实际生成后改名留存，文件内三条记录的时间序与文件序不同，用于证明 group 按时间而非文件顺序生成。
- 损坏处理：逐条解析 `records` 数组，单条类型/语义损坏只丢该条并计数；整体不可解析或未知版本时移为 `history.json.corrupt.bak`（最近 3 份轮转）并返回空历史。原子写为同目录临时文件 + `sync_all` + 改名，残缺临时文件不会成为正式文件（有测试）。

## Consequences

- 历史逻辑可完全无头单测：0 组拒绝、1 组写入、无上限追加、v1→v2 迁移、`session_group` 折叠、重启恢复、损坏回退与单条丢弃、趋势一半对一半、按动作 30 次窗口都有覆盖。
- `history.json` 与 `session.json`、`plans.json` 分离：偏好与计划损坏不会影响训练记录，反之亦然。
- 记录不再自动淘汰，文件会持续增长；单条约数百字节，UI 必须分页/虚拟滚动，加载与保存移到工作线程是后续优化项。
- 首页明细不再内嵌 10 行列表，只保留趋势摘要与「查看完整回顾」入口；完整浏览在历史页。
- 删除支持单条与按筛选批量，两者都需二次确认；删除后趋势即时重算，不需要重建索引。
- 2D 关键点仍是启发式；趋势只描述同一动作在本机记录内的相对变化，不跨动作、不跨用户比较，也不构成训练计划或医疗建议。
- #33 的趋势下钻、体感/备注编辑、删除与 CSV/JSON 导出由 ADR-0014 记录；`history.json` schema 不变。
