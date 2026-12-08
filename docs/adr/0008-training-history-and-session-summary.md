---
status: accepted
date: 2026-12-07
---

# MVP-7 训练结束总结、最近 30 条本地记录与趋势口径

MVP-7 在 MVP-6 的三组闭环之后补上“训练结束后看到什么”和“下次打开还能看到什么”：结束总结页展示日期时间、实际完成组数（`2/3 组`）与三项指标的整体趋势；首页提供最近训练趋势入口；`history.json` 滚动保存最近 30 条本地训练记录。全程仍然离线、无账号、无云同步。

## 模块边界

```text
raiden-squat::SetSummary
        │  三项统计（深度、内扣、节奏）
        ▼
raiden-history::SetMetrics / TrainingRecord / TrainingHistory
        │  30 条环形窗口、淘汰最旧、趋势裁决、温和文案
        ▼
raiden-store::SessionStore::load_history / save_history
        │  只负责 history.json 的原子读写与损坏回退
        ▼
raiden-app::SummaryState / Summary / Home
```

- **`raiden-history`** 是新的纯 crate：不依赖 Bevy、文件系统、系统时钟或窗口。`SetMetrics::from_summary` 只读取已经确定的 `SetSummary`，不重新判定动作。
- **`raiden-store`** 只增加 `load_history` / `save_history`，把 `TrainingHistory` 映射为带版本号的 `history.json`；环形容器、淘汰规则和趋势都不在 store 里。
- **`raiden-app`** 负责取系统时间、格式化本地日期、渲染总结页与首页入口，并在会话结束时调用一次写盘。
- 本 ADR 不改变 `session.json` 的 schema；偏好与安全门禁仍由 `SessionStore` 的原有方法读写。

## 30 条滚动契约

| 规则 | 实现 |
| --- | --- |
| 容量 | `HISTORY_CAPACITY = 30` |
| 追加 | `TrainingHistory::push` 追加到队尾 |
| 淘汰 | 满 30 条再追加时先 `pop_front`，即淘汰最旧 |
| 写入门槛 | 只有 `completed_sets >= 1` 才能构造 `TrainingRecord`；0 组退出返回 `None`，不写内存也不写盘 |
| 重启恢复 | 读取时按 `finished_at_unix_seconds` 升序重建，再走同一个 `push`，因此“最新 30 条”与运行时一致 |
| 损坏回退 | 缺失/不可读/非法 JSON/未知版本 → 空历史 + 对应 `LoadStatus`；单条无效记录被丢弃并计入 `dropped` |
| 原子写 | 同目录临时文件 + `sync_all` + 改名，失败只影响持久化，不阻断当前操作 |

`TrainingRecord` 同时保存 `finished_at_unix_seconds`、`completed_sets`、`total_sets`、`target_reps` 和每组 `SetMetrics`。保存原始分组指标而不是只保存一个汇总值，使首页趋势在重启后可以由同一套纯函数重算；验收要求“趋势在 30 条上重算正确”即指这一点。

## 三项趋势口径

三项指标与 MVP-5 组后总结保持一致：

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
- 首页历史趋势按“每次会话”取点：先把一次会话的组指标等权平均成一个 session 点，再对最近最多 30 个 session 点做同样的一半对一半比较。这样一次练得多的会话不会因为组数多而淹没其他会话。
- 0.05（5 个百分点）是显示阈值，不是动作合格线；它只避免把普通波动说成趋势。已在 ADR-0006 的阈值体系之外单列，修改它不需要改分析器。
- 文案只用“更充分 / 基本稳定 / 略有回落 / 倾向在减少”等温和措辞，不出现“标准 / 错误 / 不达标”，也不做医疗判断或诊断。

## 结束总结页与写盘时机

```text
第 3 组结束（TargetReached / Manual）
        └─► ToComplete ─► SessionEndRequest
中途「结束训练」/ Esc（completed_sets >= 1）
        └─► state.stop() ─► SessionEndRequest
                              │
                              ▼
                 finalize_session（每次只消费一次）
                  ├─ 0 组：清空会话，回首页，不写 history.json
                  └─ ≥1 组：TrainingRecord → push → save_history → Screen::Summary
```

- 写盘发生在进入总结页之前，因此总结页展示的“已保存到本机”与磁盘状态一致；写盘失败时页面明确显示“本次记录未能写入磁盘，仅当前运行可见”。
- 第 3 组完成不再停留在跟练页的旧“3 组训练完成”浮层，直接进入总结页；中途结束且已完成 ≥ 1 组同样进入总结页。
- 第 1 组未完成即退出（0 组）直接回首页；`TrainingRecord::new` 与 `TrainingHistory::push` 双重拒绝 0 组记录，不污染趋势。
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

## Consequences

- 历史逻辑可在临时目录外完全单测：0 组拒绝、1 组写入、31 条淘汰最旧、重启恢复、损坏回退、趋势一半对一半、30 条重算一致都有覆盖。
- `history.json` 与 `session.json` 分离，偏好文件仍小于 1 KB；训练记录增长到 30 条后不再增长（单条约数百字节）。
- 首页明细默认折叠，只展示最近 10 条明细行，但趋势与计数使用全部 30 条；首页内容超过窗口高度时可用鼠标滚轮滚动。
- 2D 关键点仍是启发式；趋势只描述本机记录内的相对变化，不跨用户比较，也不构成训练计划或医疗建议。
