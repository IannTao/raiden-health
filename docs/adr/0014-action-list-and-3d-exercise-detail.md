---
status: accepted
date: 2026-12-10
---

# 动作清单与 3D 动作详情（深蹲样板）

#31 在运动计划页补上第二个一级 Tab「动作清单」，并交付一个可复用的 3D 详情页。核心边界是：清单不复制动作元数据，详情不复制示范舞台，训练入口不复制 `raiden-flow`。

## 动作清单

- 运动计划页使用二级 Tab：`我的计划` 与 `动作清单`。本票只交付清单；`我的计划` 仍是 #44 的占位，但页面默认停在 `动作清单`，避免用户第一眼看到占位卡。
- 五张卡片由 `raiden-app::exercise_catalog` 从 `raiden-exercise` 注册表生成：中文名、目标肌群、器械、推荐机位、单次预计时长全部读 `ExerciseSpec`，页面没有第二份文案表。
- 「累计完成次数」由 `TrainingHistory::completed_runs(exercise_id)` 汇总：一条历史记录对应一次动作练习，`assessed` 与 `demo_only` 均计入（沿用 #23「完成 ≥ 1 组才写入」与「无识别伴练也计入训练」的口径）。打开详情页不会增加计数。
- 可练习判定沿用注册表的 `has_analyzer`：本版只有 `goblet_squat` 为真。其余四张卡片保留按钮外形但带 `InteractionDisabled`、明确显示「尚未提供」与解释文案，并且没有点击观察者，因此不会进入详情或训练。

## 3D 详情

- 详情是独立的沉浸页 `Screen::ExerciseDetail`，有壳页面列表不变；它与 `Screen::Demonstration` 一起由 `Screen::shows_3d_stage()` 标记，共享同一套 `avatar` 系统。
- 复用而不是复制 #29 的能力：
  - `OrbitCamera` 的拖拽旋转、滚轮缩放、正面 / 侧面 / 前斜 45° 预设与复位；
  - `DemoClock`（`DemoTimeline`）的暂停与 0.75x 慢放；
  - 同一个示范角色、骨骼绑定、程序化深蹲动画与灯光 / 地板舞台。
- 唯一新增的播放行为是循环：`DemoTimeline::tick_looping` 在一轮 4 秒深蹲周期结束后归零并保留倍速，详情页不会像开场示范那样跳到站位页。`animate_rig` 本来按 `elapsed % SQUAT_CYCLE_SECONDS` 取相位，因此无需第二套动画。
- 3D 实体按进入的页面分别打 `DespawnOnExit(Demonstration | ExerciseDetail)`；离开任一 3D 页面时恢复 2D UI 相机，进入另一页时重新创建。角色选择仍由 `session.json` 的「当前角色」恢复，失败回退逻辑不变。
- 右侧文案为动作要点、温和注意点、推荐站位示意，以及「本动作不评估的项目」。后者来自 `ExerciseSpec.not_evaluated_zh`；深蹲明确写出「躯干后仰」「侧面膝踝角度」，避免用户以为应用在评判正面机位看不到的东西。

## 两个出口与参数携带

- 「仅观看示范」只把 `ExerciseDetailState.watching_only` 置真并显示一句温和提示，不切换页面。
- 「直接开始单次训练」把详情页的 `QuickStart`（动作、组数、目标次数、组间休息）写入 `WorkoutLaunch`，再按设置的示范策略进入示范页或站位页。
- 原先只读 `AppSession.quick_start()` 的三个训练入口改为 `WorkoutLaunch::take_or(home_default)`：详情参数只消费一次，之后的普通开练仍使用首页默认值，不会静默继承上一次详情页的调整。
- 详情页参数复用 `QuickStart` 的钳制规则（组数 1–5、次数按动作安全范围、休息 60–90 秒 5 秒步进），不新增第二套参数模型。

## 测试

- `exercise_catalog`：五张卡完整、仅深蹲可练、不可用卡片文案、按动作计数且 `demo_only` 计入、可见文案措辞。
- `raiden-history`：`completed_runs` 按动作汇总并包含 `demo_only`。
- `raiden-app::screens::plan`：二级 Tab 默认与显示切换、文案措辞。
- `raiden-app::screens::exercise_detail`：不评估项目来自 `ExerciseSpec`、参数钳制、参数摘要随值变化、两个出口文案、措辞。
- `raiden-app::workout`：详情页参数进入 `raiden-flow` 且只消费一次。
- `avatar::demo`：循环播放跨周期归零、保留 0.75x、暂停不前进。
- 相机预设、拖拽 / 缩放边界仍由 #29 的 `avatar::camera` 单测覆盖；3D 页面列表由 `screens` 单测覆盖。

## Consequences

- #40–#43 点亮某个动作时，只需把注册表条目的 `has_analyzer` 置真并补该动作的示范与讲解；清单和详情页无需改动。
- #44 落地「我的计划」后，可把默认 Tab 改回 `我的计划`，不影响本票的清单组件与详情入口。
- 列表计数是 O(记录数) 的线性扫描；历史无上限，但首页/历史页同样遍历，等 #32/#33 引入分页时可在查询层统一优化。
- 3D 详情与开场示范共享时钟资源，离开任一页面都会重置播放状态；两页不会同时存在。
