---
status: accepted
date: 2026-12-09
---

# V1.0 动作抽象：五动作共用一套分析器接口、指标口径与多动作训练日

V1.0 要从单一「哑铃高脚杯深蹲」扩展到五个动作：哑铃高脚杯深蹲、哑铃反向箭步蹲、站姿哑铃推举、哑铃弯举、哑铃侧平举。这件事的难点不在页面数量，而在两处已经写死的假设：`raiden-history::SetMetrics` 是深蹲专用字段（深度 / 内扣 / 节奏），`raiden-cue::LiveIssue` 的四个问题名也是深蹲语义。若不在 V1.0 一次性抽象，`history.json` 与 `plans.json` 会在 V1.1 再改一次 schema。

本 ADR 只决定**动作抽象与多动作训练日的边界**；计划模型见 ADR-0010，设置与备份见 ADR-0011。

## 模块边界

```text
raiden-pose::Pose（COCO-17 + 帧时间戳）
        │
        ▼
raiden-exercise
  ├─ ExerciseId / ExerciseSpec（元数据注册表）
  ├─ ExerciseAnalyzer（trait）
  └─ 五个实现：goblet_squat / reverse_lunge / standing_press / biceps_curl / lateral_raise
        │  Event: Attempt / Rep / Paused / Resumed / SetEnded
        ▼
raiden-cue::LiveCueArbitrator ──► 实时轻提示（文字 + 语音，单通道）
        │
        ▼
raiden-flow（运动页面序列状态机：示范 / 站位 / 倒数 / 跟练 / 休息 / 过渡 / 总结）
        │
        ▼
raiden-app（渲染、输入、摄像头与音频）
```

- **`raiden-exercise` 是新的纯 crate**：不依赖 Bevy、文件系统、系统时钟或窗口。`raiden-squat` 保留为高脚杯深蹲的实现细节，其组后统计类型上移为通用形态。
- **`raiden-flow` 承接序列规则**：此前在 `raiden-app::workout` 里的阶段推进、组间休息、急停入口与提示转发的判定部分下沉为纯逻辑；`raiden-app` 只负责把事件画出来。
- **`raiden-history` 不再直接依赖具体分析器**：它消费 `ExerciseId` 与通用指标，按动作做趋势。

## 动作元数据契约

`ExerciseSpec` 至少包含以下字段；注册表是编译期静态数据，五条记录即 V1.0 的全部动作：

| 字段 | 说明 |
| --- | --- |
| `id` | 稳定标识，写入 `history.json` 与 `plans.json`，永不复用 |
| 中文名 | 动作清单、历史卡片与讲解脚本的统一名称 |
| 目标肌群 / 器械 | 单只哑铃、一对哑铃；用于清单筛选与计划编排提示 |
| 推荐机位 | 正面或前斜 30°–45°；V1.0 不含侧面 |
| 单次预计时长 | 首页与清单的「约 N 分钟」来源 |
| 次数安全范围 | 目标有效次数的钳制区间 |
| 默认示范策略 | 首次完整，复练可精简或跳过 |
| 分析器 | 是否存在与该动作绑定的确定性实现 |
| 三项指标 | 名称、方向（越高越好 / 越低越好）、单位 |

V1.0 的五条记录：

| id | 名称 | 器械 | 次数范围 | 三项指标 |
| --- | --- | --- | --- | --- |
| `goblet_squat` | 哑铃高脚杯深蹲 | 单只 | 8–12 | 下蹲深度充分比例 ↑ / 膝盖内扣倾向 ↓ / 下-上节奏 ↓ |
| `reverse_lunge` | 哑铃反向箭步蹲 | 一对 | 8–12 | 前腿屈膝深度 ↑ / 前膝内扣倾向 ↓ / 下-上节奏 ↓ |
| `standing_press` | 站姿哑铃推举 | 一对 | 8–12 | 推举幅度 ↑ / 左右高度对称度 ↑ / 上-下节奏 ↓ |
| `biceps_curl` | 哑铃弯举 | 一对 | 8–15 | 幅度完整度 ↑ / 上臂前移漂移 ↓ / 上-下节奏 ↓ |
| `lateral_raise` | 哑铃侧平举 | 一对 | 10–15 | 抬臂高度 ↑ / 耸肩倾向 ↓ / 上-下节奏 ↓ |

## 分析器接口

接口只暴露「喂帧、取事件、收组」，不暴露任何几何中间量；阈值、平滑与状态机全部留在实现内部：

```text
trait ExerciseAnalyzer {
    fn spec(&self) -> &'static ExerciseSpec;
    fn push(&mut self, frame: PoseFrame) -> SmallVec<[ExerciseEvent; 4]>;
    fn finish_set(&mut self) -> SetSummary;
    fn interrupt(&mut self);      // 暂停：丢弃半程，不补算
    fn reset_set(&mut self);      // 重做本组：清空当前组计数
}
```

`SetSummary` 从深蹲专用字段改为「有效次数 + 三个指标值」，指标顺序由 `ExerciseSpec` 决定：

```text
SetSummary {
    reps: u8,
    metrics: [MetricValue; 3],   // 名称、方向与单位来自 ExerciseSpec
    attempts: u16,
}
```

**为什么不用 `Map<String, f32>`**：通用 map 会让越界钳制、单条损坏丢弃与「禁止跨动作比较」三条约束同时失守，测试也只能断言字符串键。用带动作标签的枚举 + 固定三项，能在编译期保证每个动作恰好三项指标，且迁移 v1 记录时只需把深蹲字段装进 `goblet_squat` 分支。

**为什么不让五个动作共用一套指标名**：弯举没有「下蹲深度」，侧平举没有「膝盖内扣」。强行套用会产出没有物理意义的数字，违背「不做体态打分」的红线。

## 实时提示的语义化

`LiveIssue` 从深蹲问题名改为四个语义类别，顺序不变：

```text
全身失框 > 节奏过快 > 对齐偏移 > 幅度不足
```

每个动作把自己的三项指标映射到后三类：

| 动作 | 节奏过快 | 对齐偏移 | 幅度不足 |
| --- | --- | --- | --- |
| 高脚杯深蹲 | 下放过快 | 膝盖内扣 | 深度不足 |
| 反向箭步蹲 | 下放过快 | 前膝内扣 | 屈膝深度不足 |
| 站姿推举 | 上推过快 | 左右高度不对称 | 推举幅度不足 |
| 哑铃弯举 | 下放/弯举过快 | 上臂前移 | 幅度不完整 |
| 哑铃侧平举 | 抬臂过快 | 耸肩 | 抬臂高度不足 |

- 仲裁矩阵、5 秒冷却、同屏单条、每周期单条、静音语义全部不变（ADR-0007）。
- 丢帧 > 2 秒仍只发一条引导；`Attempt` 仍先于 `Rep`。
- 语音全序在原有基础上追加三档：**急停/失框 > 动作纠偏 > 站位引导 > 休息收尾提醒 > 报数**。报数只在第 3、5、8 次与「最后两次」播报，被抢占即丢弃且不补播。

## 多动作训练日

- **顺序制**：A 全部组 → **动作间休息 90 秒**（可延长 / 跳过）→ B 的开场示范与站位自检。不做循环制：循环制会让「组间休息」与「动作间休息」语义混在一起，且用户要来回换器械、反复做站位自检。
- **训练日完成 = 该日所有动作都达到各自目标组数**。
- **跳过动作**：0 组即跳过 → 不写历史、不计组数，标注「已跳过」；剩余动作全部达标时训练日仍可完成。已部分完成的动作按已完成组写一条记录。
- **部分完成可续练**：每个动作保存已完成组数；中途退出 ≥ 1 组写历史，但训练日保持未完成。
- **记录粒度**：每个动作写一条 `TrainingRecord`，同一次训练日的多条共享 `session_group`；历史页默认折叠为「一次训练」。

## 机位约束

V1.0 只支持**正面 / 前斜 30°–45°**。`raiden-pose` 的偏航启发式与站位自检规则保持不变，不新增侧视角判定。

因此某些指标在 V1.0 明确**不评估**，动作详情页必须写明：

- 站姿推举：不评估躯干后仰。
- 哑铃弯举：不评估躯干摆动。
- 反向箭步蹲：不评估躯干前倾与后膝触地高度。

侧视角是 V1.1 的头号能力；解锁后才能把上述指标纳入分析器与基准验收。

## 验收

每个动作独立验收，沿用 `benchmarks/squat/standard.frames.json` 的「逐帧喂真实分析器」形态：

1. 有效次数误差 ≤ ±1；
2. 三项建议方向与人工标注一致率 ≥ 80%；
3. 同一输入重复运行结果完全一致；
4. 缺帧 > 2 秒只暂停一次，恢复后不补算半程；
5. 文案不含绝对判定词与医疗措辞。

每个动作至少需要一段真实来源的关键点清单（自录并同意，或公共领域素材）；原始视频留在被忽略的 `local-assets/`，仓库只提交关键点 JSON 与来源、SHA-256。合成序列只作边界补充，不能单独作为验收依据。

## #22 实施备注（prefactor 落地，2026-12-09）

issue #22 在不改阈值、不改文案、不动存储 schema 的前提下完成抽象迁移；与上方草图的偏差仅以下三点，均已在代码文档注明：

- **没有 `PoseFrame` 包装类型**：代码库不存在该类型，trait 沿用深蹲分析器既有的确定性输入形态 `push_frame(timestamp: Duration, pose: Option<&Pose>)`，输出 `Vec<ExerciseEvent>`；`finish_set / interrupt / reset_set` 语义与草图一致（`interrupt` 丢弃半程不补算，`reset_set` 清空当前组）。另加 HUD 所需的 `counted_reps / attempts / amplitude / visibility_threshold` 只读方法，避免界面再依赖具体分析器字段。
- **`SetSummary` 之外保留深蹲详细总结**：`raiden-squat::SquatSetSummary`（深度 / 内扣 / 节奏明细与逐次记录）保留为实现细节供回放工具与深蹲单测使用；通用形态 `raiden_exercise::SetSummary { exercise_id, reps, target_reps, reason, attempts, metrics: [MetricValue; 3], average_phase_seconds: [f32; 2], advice: [String; 3] }` 由 trait 实现统一产出。`average_phase_seconds` 是五个动作共有的下放/起身相位均值，目的是让既有节奏文案与历史字段在不引入深蹲依赖的前提下原样保留。
- **趋势文案由指标元数据携带**：每个 `MetricSpec` 除名称、方向、单位外带四档趋势短语（不足 / 变好 / 稳定 / 回落），渲染格式为「名称：短语」。高脚杯深蹲三项短语与迁移前逐字一致；其余四个动作仅登记方向化占位短语，不含示范或讲解脚本。`LiveIssue` 语义化与语音全序扩展按边界留待 #28，本次映射仍为深蹲既有四档。

注册表落地为编译期常量 `ALL_SPECS`（五条）+ `find_spec(specs, id)` 切片查找；只有 `goblet_squat` 的 `has_analyzer` 为真，`raiden_squat::create_analyzer` 对其余四项返回 `None` 而非 panic。`history.json` 仍为 v1、30 条滚动环不变（v2 与取消上限见 #23），v1 字段名按位置映射到通用指标值。

## #40 实施备注（哑铃弯举，2026-12-13）

#40 在 ADR-0009 的接口上落地第二个真实动作，没有改动 `raiden-pose` 阈值、
flow 阶段语义或实时提示的优先级顺序。

- **分析器位置**：`raiden-exercise::biceps_curl::BicepsCurlAnalyzer`。它和
  `raiden-squat` 一样是纯状态机，只吃 `(timestamp, Option<&Pose>)`；app 在
  `workout::create_analyzer` 里按 `ExerciseId` 分派（深蹲 → `raiden-squat`，
  弯举 → `raiden-exercise`），其余动作仍返回 `None`。
- **单只哑铃口径**：ADR-0009 上表把弯举记为「一对哑铃」，#40 的验收口径是
  「单只哑铃」；注册表已改为 `Equipment::SingleDumbbell`、目标肌群
  `肱二头肌`，次数安全范围 8–15、默认 3 组、组间休息 60 秒不变。分析器按
  「更弯的那只手臂」计数，所以单臂交替与双臂同时弯举都只按一次完整行程计
  一次，不重复计。
- **有效次数**：手臂伸直位（肘角 ≥ 150°）→ 顶部（肘角 ≤ 80°）→ 回到伸直
  位，且时长 ≥ 0.4 秒才计数；未到顶部或时长不足只记一次未计数尝试。
- **三项指标**（顺序与 `BICEPS_CURL_SPEC` 一致）：
  1. 幅度完整度（↑）= 计数组里顶部肘角 ≤ 50° 的比例；
  2. 上臂前移漂移（↓）= 计数组里肘部水平偏移超过底部基线 0.22 个肩宽的比
     例。正面 / 前斜机位无法直接测深度，这里用肘部离开躯干侧面的水平投影
     作为可观察代理；右侧视角与躯干摆动仍明确不评估；
  3. 上-下节奏（↓）= 计数组里单次行程短于 1.8 秒的比例。
- **实时提示**：仍只使用 ADR-0009 的四个语义类别与既有优先级
  （全身失框 > 节奏过快 > 对齐偏移 > 幅度不足），冷却、同屏单条、每周期单条
  不变。`LiveIssue::text_zh_for(ExerciseId)` 只替换当前动作的文案；弯举分别
  映射为「弯举有点快」「上臂有点向前移」「弯举还可以再收紧一点」。
- **基准来源**：Wikimedia Commons
  `File:Muscle_Strengthening_at_Home_-_Bicep_Curls.webm`（CDC
  *Growing Stronger*，美国联邦政府作品，公共领域；SHA-256
  `33475133CA9947637F053FCFE60077B63BCC0BF667AE5FE4F33A675665506EFF`）。
  仓库只提交 00:46.400–00:59.600 右半栏单人、15 FPS、199 帧 JPEG 与
  `standard.keypoints.json`；原始视频不提交。`shallow` / `drift` / `fast` /
  `occlusion` 从真实关键点派生，只补边界。
- **验收实测**：`cargo test -p raiden-app --test biceps_curl_benchmarks`
  通过；`standard` 与四个边界共 15/15 项方向一致（100%），有效次数误差 0，
  occlusion 恰好 1 次暂停 / 1 次恢复，重复运行 summary 完全一致。
- **示范与讲解**：3D 占位角色只旋转前臂、上臂固定在体侧；7 句独立中文讲解
  位于 `raiden_voice::BICEPS_CURL_FULL_NARRATION`，完整 / 精简两种策略共用
  同一句文本常量。动作详情页显示弯举自己的要点、温和注意点、推荐机位，并
  明确「本动作不评估：躯干摆动、手腕翻转角度」。

## #42 实施备注（站姿哑铃推举，2026-12-13）

#42 在 ADR-0009 的接口上落地第三个真实动作，没有改动 `raiden-pose`、flow
阶段语义、实时提示优先级顺序，也没有改弯举与深蹲的阈值。

- **分析器位置**：`raiden-exercise::standing_press::StandingPressAnalyzer`，
  与弯举一样只吃 `(timestamp, Option<&Pose>)`；app 在
  `workout::create_analyzer` 里按 `ExerciseId` 分派（深蹲 → `raiden-squat`，
  弯举 / 推举 → `raiden-exercise`），其余动作仍返回 `None`。
- **元数据**：目标肌群 `三角肌前束与肱三头肌`、器械 `一对哑铃`、推荐机位
  正面、单次约 6 分钟、次数 8–12（默认 10）、默认 3 组、组间休息 60 秒。
  三项指标顺序与 `STANDING_PRESS_SPEC` 一致：推举幅度 ↑ / 左右高度对称度 ↑ /
  上-下节奏 ↓。
- **有效次数**：双腕从肩线附近的起始位，向上到达肩线上方 1.0 个肩宽的有效
  顶部，并回到起始位（≤ 0.35 个肩宽），且时长 ≥ 0.4 秒才计数；未到顶部或
  时长不足只记一次未计数尝试。左右腕高度差在顶部附近（≥ 顶部阈值的 80%）
  才计入对称度，避免起始/回落段的跟踪抖动被误判。
- **三项指标**：
  1. 推举幅度（↑）= 计数组里最高点达到肩线上方 1.3 个肩宽的比例；
  2. 左右高度对称度（↑）= 计数组里顶部附近左右腕高度差 ≤ 0.20 个肩宽的
     比例；
  3. 上-下节奏（↓）= 计数组里单次完整行程短于 1.6 秒的比例。
- **实时提示**：仍只使用 ADR-0009 的四个语义类别与既有优先级
  （全身失框 > 节奏过快 > 对齐偏移 > 幅度不足），冷却、同屏单条、每周期单条
  不变。`LiveIssue::text_zh_for(ExerciseId)` 为推举提供自己的文案：
  「这次推举有点快」「左右手的高度有点不一样」「这次推举还可以再举高一点」。
- **基准来源**：任务给出的 CDC
  `Muscle Strengthening at Home - Overhead Press.webm` 经抽帧确认是**坐姿**
  推举，未采用。改用 DVIDS 公共领域素材 *Barbell Standing Press*（by Capt.
  Matthew Holfinger，USMC Training and Education Command，VIRIN
  `181113-M-JT909-012`；SHA-256
  `4AFD14841A49EA709A1B60F763CC7C9904B9E4A91531EBBD21FB3FB76D782231`）。
  仓库只提交 00:11.500–00:21.400 的下半部正面机位、15 FPS、149 帧 JPEG 与
  `standard.keypoints.json`，原始视频不提交。真实素材是杠铃站姿推举而非哑铃；
  这是目前能找到的唯一公共领域「站姿、正面、单人、连续多次」推肩素材，分析器
  只观察肩/肘/腕几何，因此同一行程与指标仍成立，限制已写入
  `benchmarks/shoulder_press/README.md` 与 `assets/LICENSE.md`。
  `shallow` / `asym` / `fast` / `occlusion` 从真实关键点派生，只补边界；杠铃
  本身左右同步，`asym` 用来补足左右高度不一致这一真实素材无法提供的边界。
- **验收实测**：`cargo test -p raiden-app --test shoulder_press_benchmarks`
  通过；`standard` 与四个边界共 15/15 项方向一致（100%），有效次数误差 0，
  occlusion 恰好 1 次暂停 / 1 次恢复，重复运行 summary 完全一致。
- **示范与讲解**：3D 占位角色双腿与躯干保持绑定姿态，双臂从肩前屈位置一起
  上推到头顶再放下；7 句独立中文讲解位于
  `raiden_voice::STANDING_PRESS_FULL_NARRATION`，完整 / 精简两种策略共用同一
  句文本常量。动作详情页显示推举自己的要点、温和注意点、推荐机位，并明确
  「本动作不评估：躯干后仰、手腕角度」。

## #43 实施备注（哑铃反向箭步蹲，2026-12-13）

#43 在 ADR-0009 的接口上落地第四个真实动作，没有改动 `raiden-pose`、flow 阶段
语义、实时提示优先级顺序，也没有改弯举、推举与深蹲的阈值。

- **分析器位置**：`raiden-exercise::reverse_lunge::ReverseLungeAnalyzer`，输入仍是
  `(timestamp, Option<&Pose>)`；app 在 `workout::create_analyzer` 里按
  `ExerciseId` 分派（深蹲 → `raiden-squat`；弯举 / 推举 / 箭步蹲 →
  `raiden-exercise`），侧平举仍返回 `None`。
- **元数据**：目标肌群 `股四头肌与臀大肌`、器械 `一对或单只哑铃`（新增
  `Equipment::PairOrSingleDumbbell`，因为反向箭步蹲两种持铃方式都成立且不改变
  动作行程）、推荐机位正面、单次约 6 分钟、次数 8–12（默认 10）、默认 3 组、
  组间休息 60 秒。三项指标顺序与 `REVERSE_LUNGE_SPEC` 一致：
  前腿屈膝深度 ↑ / 前膝内扣倾向 ↓ / 下-上节奏 ↓。
- **有效次数**：从前脚踩稳的站姿出发，髋部下蹲到 ≥ 0.30 个站立大腿高度、下降
  用时 ≥ 0.3 秒，并在此次行程中看到一条腿明显后撤（双膝高度差 ≥ 0.6 个肩宽，
  取最深点以上那一半行程的最大值），再回到站立位才计一次；缺任一条只记一次
  未计数尝试。这样原地深蹲不会被当成箭步蹲。
- **三项指标**：
  1. 前腿屈膝深度（↑）= 计数组里最低点髋部下沉达到 0.55 个站立大腿高度的比例。
     V1 只支持正面 / 前斜 30°–45°，侧面膝角看不见，所以用前腿弯曲必然带来的
     髋部下沉作为可观察代理，阈值与深蹲同构。
  2. 前膝内扣倾向（↓）= 计数组里、下蹲最后 10% 行程内，前膝相对身体中线比
     「60% 深度处」更向内移动超过 0.18 个肩宽的比例。前 60% 不参与判断：下蹲
     前半段前膝本来就向前移动，前斜机位会把前移投影成侧向位移；只在最后一段
     看「继续向内收」的漂移，才不受机位偏航影响。
  3. 下-上节奏（↓）= 计数组里下蹲阶段短于 0.8 秒的比例。
- **暂停与恢复**：必需关键点连续缺失超过 2.0 秒只发一条站位引导并暂停计数；
  恢复后必须重新站回站立位才能开始下一次计数，被打断的半程不补算（与
  `benchmarks/reverse_lunge/README.md` 的 `occlusion` 标注一致）。
- **实时提示**：仍只使用 ADR-0009 的四个语义类别与既有优先级（全身失框 >
  节奏过快 > 对齐偏移 > 幅度不足），冷却、同屏单条、每周期单条不变。
  `LiveIssue::text_zh_for(ExerciseId)` 提供本动作文案（「前腿膝盖有点向内靠」
  「这次前腿还可以再弯深一点」等），无新增类别、无新增并发路径。
- **基准来源**：任务指定的 DVIDS *Stationary Reverse Lunge*（USMC
  Training and Education Command，页面标注 PUBLIC DOMAIN，SHA-256
  `FB564598F5184E4539B893CA0FFD516C0B731148296603DCA79A70FA86F7F830`）本身
  可用：取页面内嵌的 1024×576 直链下载，无需账号。仓库只提交
  00:09.200–00:21.000 的单人裁切、15 FPS、177 帧 JPEG 与
  `standard.keypoints.json`，原始视频不提交。`shallow` / `valgus` / `fast` /
  `occlusion` 从真实关键点派生，只补边界。素材是真实反向箭步蹲（左右腿各一次），
  不是合成序列；合成段只承担边界覆盖。
- **已知局限**：真实素材是前斜视角，第二、三次之间后腿在画面里与前腿交叉，
  腿部关键点左右身份在那几帧最不稳定，`valgus` 合成边界因此 3 段里判出 2 段；
  侧面膝踝角度、躯干前倾、后腿膝盖离地高度与撤步方向都不可观测，动作详情页
  明确「本动作不评估」这四项。这些限制同时写进
  `benchmarks/reverse_lunge/README.md` 与 `assets/LICENSE.md`。
- **验收实测**：`cargo test -p raiden-app --test reverse_lunge_benchmarks` 通过；
  `standard` 与四个边界共 15/15 项方向一致（100%），`standard` 有效次数误差 0，
  occlusion 恰好 1 次暂停 / 1 次恢复、且只保留 2 次完整有效次数，重复运行
  summary 完全一致。
- **示范与讲解**：3D 占位角色左腿在前、右腿后撤，髋部下沉 0.22 m（比深蹲浅，
  让前脚踝停在站立高度）；7 句独立中文讲解位于
  `raiden_voice::REVERSE_LUNGE_FULL_NARRATION`，完整 / 精简两种策略共用同一句
  文本常量。动作列表卡片点亮（股四头肌与臀大肌 · 一对或单只哑铃 · 正面 ·
  约 6 分钟 · 累计完成次数）。

## Consequences

- `raiden-history::SetMetrics` 与 `history.json` 的 v2 结构由本 ADR 决定：记录携带 `exercise_id`，指标值按动作解释。v1 记录迁移到 `goblet_squat` 分支。
- 五个分析器意味着五套基准资产与五套讲解脚本，是本里程碑最大的延期来源；交付按三切片推进，砍尾顺序为侧平举 → 推举 → 弯举（见 PRD §5）。
- 侧平举的「耸肩倾向」依赖肩峰与耳垂的相对距离，正面视角精度有限；若基准验收不达标，降级为仅文字建议、不进趋势，不回退整条抽象。
- 抽象只做到「五个动作共用一套接口」，不预留第六个动作的配置化管线；V1.1 新增动作仍需写代码与补验收，这是刻意的克制。
