---
status: accepted
date: 2026-12-09
---

# V1.0 设置中心：单文件偏好分区、角色持久化与本机备份

MVP-7 的配置只有 `target_reps` 与 `rest_seconds` 两项，角色选择刻意不落盘，摄像头与模型路径靠环境变量。V1.0 要把训练偏好、示范策略、自动倒数、伴练小窗、摄像头设备、语音音量与开关、角色路径、界面模式、安全条款版本全部收进「应用设置」，并新增本机备份与清理。

本 ADR 决定**配置文件布局、角色持久化与备份导入语义**；计划文件见 ADR-0010，历史结构见 ADR-0008 的 V1 修订。

## 文件布局

```text
%APPDATA%\raiden-health\
  session.json     version: 2   偏好与安全状态
  plans.json       version: 1   运动计划与进度
  history.json     version: 2   本地训练记录
  avatar-cache\                 已缓存的用户 .glb
```

三个 JSON 各自独立原子写，互不阻塞；任一文件损坏只影响自身。

**为什么仍是单个 `session.json` 而不是拆成多个偏好文件**：配置必须是一个原子写单元。拆开会出现「摄像头切换写成功、语音写失败」的半新半旧状态，也会让每个设置项都要考虑跨文件一致性。V1 的全部偏好预计仍小于 4 KB，单文件足够。

## `session.json` v2

```text
{
  "version": 2,
  "safety": {
    "acknowledged": true,
    "policy_version": 1,
    "acknowledged_version": 1
  },
  "training": {
    "sets": 3,
    "target_reps": 10,
    "rest_seconds": 60,
    "inter_exercise_rest_seconds": 90,
    "demo_mode": "full" | "brief" | "skip",
    "auto_countdown": true,
    "companion_window": true
  },
  "camera": {
    "device_id": null,
    "mirror": true,
    "show_keypoints": false,
    "show_reference_frame": true,
    "show_debug_metrics": false
  },
  "voice": {
    "muted": false,
    "volume": 0.8,
    "rate": "slow" | "normal" | "fast",
    "demo_voice": true,
    "live_cue_voice": true,
    "rep_count_voice": true,
    "rest_voice": true,
    "vits_dir": null
  },
  "avatar": {
    "selected_path": null,
    "cached_file": null
  },
  "ui": {
    "fullscreen": false,
    "fullscreen_on_workout": true,
    "large_text": false
  }
}
```

- v1 → v2 迁移：读时把 `safety_acknowledged` 映射到 `safety.acknowledged`、`acknowledged_version = 0`（旧用户下次启动需复签一次），`preferences.target_reps / rest_seconds` 映射到 `training`；其余字段取默认值。**不在启动时回写**，下一次正常保存时写成 v2。
- 越界钳制：组数 1–5、次数按动作范围、休息 60–90 秒、动作间休息固定 90 秒起可延长、音量 0–1、语速枚举。
- 未知版本回退默认值并保留 `.corrupt.bak`。

## 安全条款版本与复签

- `safety.policy_version` 是随安装包发布的条款版本；`acknowledged_version` 是用户已确认的版本。
- 启动时若 `acknowledged_version < policy_version`，重新展示完整安全门禁并要求再次勾选；确认后更新 `acknowledged_version`。
- 设置页的「安全与关于」可只读回看完整条款，不改变确认状态。
- 新增动作若涉及额外风险提醒，随版本自增触发复签；不改文案的普通迭代不升版本。

## 角色持久化与缓存

- 用户选择 `.glb` 时的校验规则不变（存在、≤ 64 MB、GLB 2.0 头、scene/mesh、必需骨骼），失败给出具体中文原因（ADR-0003）。
- 校验通过后由 `raiden-avatar` 返回字节，运行期复制到 `avatar-cache\` 交给 Bevy；`avatar.selected_path` 记录用户自己的源文件路径（空 = 内置角色），**重启后自动恢复**。这取代 README 中「角色选择不写入 `session.json`」的 MVP-7 约束。
- 角色缓存列表（`avatar.cache`）只保存已使用本地角色的路径、显示名与最近一次观察到的大小，不复制模型内容、不随安装包分发；按最近使用排序，上限 12 条，读取手改文件时去空、去重并截断。
- 启动或切换时若文件缺失、损坏或骨骼不符：显示中文原因；用户主动选择新文件失败时**当前角色保持不变**，恢复或切换缓存失败时清空 `selected_path` 并回退内置 CC0 角色，训练流保持可用。
- 设置页「示范角色」分组支持选择、切换、删除缓存记录与「恢复内置 CC0 默认角色」；删除当前选中项时同步回退默认。删除只移除列表记录，不删除用户本地原文件。

## 本机备份

导出为单个 JSON，**不含** `.glb`、角色缓存、验证记录与基准资产：

```text
{
  "app": "raiden-health",
  "schema_version": 1,
  "exported_at": "2026-12-09T10:00:00+08:00",
  "session": { ... },
  "plans": { ... },
  "history": { ... }
}
```

**导入是替换式，不合并**：

1. 先校验整体结构与每个分区的 `version`；任一部分无效则整体拒绝，现有数据不动；
2. 通过后，把现有三个文件按 `session.json.2026-12-09T100000.bak` 形式各备份一份；
3. 同目录临时文件 + 原子改名替换三个文件；
4. 导入后若角色路径失效，按上一节规则回退默认角色。

**为什么不做合并**：现有记录没有稳定 ID，合并必须先引入记录 ID 并定义去重规则（同一次训练、同一条记录、时间戳相同但指标不同怎么办）。替换式语义单一、可验证，也符合「本机单人使用」的场景：用户导入的通常就是自己上一台机器的完整数据。

- `.corrupt.bak` 与导入前备份各保留最近 **3** 份，超出按时间删除最旧，避免无上限历史带来备份堆积。
- 「清空历史记录」只删 `history.json` 内容；「恢复出厂设置」把三个文件重置为默认值并清除角色选择；两者均二次确认。
- 数据目录路径与「打开本地文件夹」按钮常驻在设置页，不隐藏真实路径。

## #23 实施备注（2026-12-10）

issue #23 只落地 `session.json` v2 的存储层，不做设置中心 UI（#34）、安全复签拦截（#25）或备份导入导出（#46）：

- 六个分区已按上表落为强类型结构并原子写（同目录临时文件 + `sync_all` + 改名）。`demo_mode` 取值统一为 `full | brief | skip`，与 `raiden-exercise::DemoMode` 对齐（本文草图中的 `short` 已更正为 `brief`）。
- `safety` 分区落盘字段为 `acknowledged` / `policy_version` / `acknowledged_version`；本构建发布 `policy_version = 1`，新建与 v1 迁移的用户 `acknowledged_version = 0`。本 issue 只持久化字段：`acknowledged_version < policy_version` 时重新门禁的拦截由 #25 实现，#23 不改 `SafetyGate` 的放行条件。
- v1 迁移在内存完成（不回写）：旧 `safety_acknowledged` → `safety.acknowledged`，旧 `preferences` → `training`，其余分区取默认值；下一次正常保存写 v2。越界值加载钳制：组数 1–5、目标次数走领域范围 8–12、组间休息 60–90 秒、动作间休息 60–600 秒（默认 90）、音量 0–1，枚举非法值回退默认。
- `raiden-app` 当前只编辑安全确认与 `training.target_reps / rest_seconds`，其余分区原样透传保存，不会被默认值覆盖。
- 整体损坏（不可解析 / 未知版本）时原文件移为 `session.json.corrupt.bak`，保留最近 3 份（`.bak`、`.bak.1`、`.bak.2`），随后回退默认值；单文件损坏不影响 `history.json`。
- 回滚点：#23 之前的 `ff84c14`。旧二进制不认识 v2 的 session/history（未知版本 → 默认值 + `.corrupt.bak` 留档），因此回滚不会静默吞掉文件，但会暂时看不到 v2 记录，直到重新升级。

## #34 实施备注（2026-12-11）

#34 交付设置中心骨架：训练偏好、界面与快捷键、安全与关于三组，以及首页状态灯指向的摄像头/语音占位分组（完整控制分别由 #36、#37 补齐）。它只编辑本 issue 范围内的偏好，不碰角色缓存（#35）、多摄像头（#36）、语音全控（#37）、备份导入导出（#46）或设备初检（#38）。

- **训练偏好的消费链路**：`session.json training` → `SessionStore::load`（钳制）→ `AppSession::from_snapshot` → 下一次开练：
  - 默认组数 / 每组目标有效次数 / 组间休息 → `QuickStart` → `WorkoutState::begin_quick_start_with` → `raiden-flow::FlowConfig`（组数、目标、休息直接进入状态机）；
  - 开场示范策略 → `AppSession::workout_entry_screen`（`自动跳过` 直接进站位自检）与 `init Avatar DemoProgram`（完整/精简）；
  - 站位自动倒数 → `AppSession::auto_countdown` → `WorkoutState::begin_quick_start_with` 选择 `with_auto_countdown()`；
  - 3D 伴练小窗默认 → `AppSession::companion_window` → `CompanionRuntime::begin_session`；
  - 动作间休息落盘并由后续多动作训练日流程消费（本 issue 不做多动作串联）。
- **界面开关的消费**：`ui.fullscreen` 驱动 `WindowMode`；`ui.fullscreen_on_workout` 只在 `Screen::is_workout_flow()`（示范/站位/跟练/休息/总结）期间强制全屏，离开后回到持久化窗口模式；`ui.large_text` 通过 Bevy `UiScale` 放大字号与固定尺寸控件，关闭后恢复 `1.0`。
- **保存状态**：所有编辑走同一个 `persist`，`SaveStatus::{Idle, Saved, Failed}` 在设置页与首页显示同一句结果；写失败只影响持久化，不阻断当前运行。
- **损坏回退**：沿用存储层行为（不可解析/未知版本 → `.corrupt.bak` + 默认值）；`ConfigNotice` 把 `Unreadable/Corrupt/UnsupportedVersion` 映射为设置页顶部的可见说明，首次启动 `Missing` 不提示。
- **安全与关于**：三条门禁条款抽到 `safety_copy::SAFETY_CLAUSES`，门禁与只读回看共用一份文本；回看只调用 `AppSession::safety_review()`，不写回 `acknowledged_version`。版本号取 `CARGO_PKG_VERSION`；随包模型/素材许可由 `include_str!("assets/LICENSE.md")` 在构建时读入并解析，设置页不重复手写清单。
- **首页顶栏**：日期、按时段的问候、当前示范角色名、摄像头/语音教练绿/黄/灰状态灯；摄像头灯在流水线释放后保留最近一次真实状态（`PoseRuntime::header_camera_status`），点击两盏灯分别把 `SettingsSection` 设为 `Camera` / `Voice` 后进入设置页。
- **测试**：每个训练/界面偏好的写入→重建 store→读回；动作间休息与组数/次数/休息的越界钳制；损坏文件回退默认并生成可见说明；`AppSession` 改值后直接构造 `WorkoutState` 断言下一会话的组数、目标、休息、示范入口、自动倒数与伴练开关；安全回看不改确认版本；分组枚举与状态灯路由；`UiScale`/全屏期望值为纯函数测试。

## #36 实施备注（2026-12-11）

#36 只补齐 `camera` 分区与「摄像头与画面」分组，不碰推理、站位阈值、跟练 HUD（#27）或语音分组（#37）。

- **设备枚举与选择**：`raiden-app/src/pose/devices.rs` 把「设备列表 → 当前选择」抽成纯数据规则。设备 id 落盘为 `index:<n>` / `name:<...>` 而不是运行期序号，重启后仍能解析同一台设备。0 台、1 台、多台、枚举失败都有单独状态；所选设备消失时回退第一台并显示中文提示，保留原 id 以便设备插回后再次选择。
- **注入源优先**：`RAIDEN_CAMERA_SOURCE=video:...` / `fault:*` 仍覆盖真实设备列表，并生成一台注入设备（`fault:no-camera` 生成空列表）。注入模式下忽略已保存的真实设备 id，避免误报「所选设备未连接」；测试与 GUI 冒烟都不需要打开真摄像头。
- **实时预览**：设置页进入摄像头分组时启动 **capture-only** 预览线程，不加载 ONNX 模型，也不做姿态推理；离开分组或页面即释放。分辨率来自最新一帧，采集帧率沿用 #24 的 `RateMeter`，二者都在 `PipelineStatus` 中暴露。
- **四个画面开关**：镜像、骨架关键点、站位参考框、调试性能指标栏都写入 `camera` 分区并通过 `AppSession::camera_view_settings` 一次性读取；站位页与跟练页消费同一快照。镜像通过原子标志实时翻转正在运行的采集画面；参考框与关键点按帧读取，调试行在站位与跟练两页都由同一开关控制。默认值为镜像开、关键点关、参考框开、调试行关。
- **无摄像头降级**：设置页常驻中文指引（设备管理器 + Windows「设置 → 隐私和安全性 → 摄像头」路径），并给出「进入无识别伴练」入口；入口直接以 #30 的 `demo_only` 模式启动当前快速开练参数，跳过站位与倒数，不重复实现手动计数与记录语义。
- **测试**：设备列表 0/1/多台、选择持久化与重启恢复、选中设备消失的回退与文案、四个开关写入→重建 store→读回、站位/跟练读取同一配置、分辨率/帧率格式化、无摄像头页指引与入口均为无窗口、无设备测试。

## #46 实施备注（2026-12-13）

#46 只落地「数据与隐私」分组、备份导入导出与两项清理动作；不改语音、摄像头、角色选择行为，也不把模型文件打进备份。存储层新增 `crates/raiden-store/src/backup.rs`，应用层新增 `crates/raiden-app/src/data_backup.rs` 与 `screens/settings_data.rs`。

- **备份 schema（`schema_version: 1`）**：单个 JSON 对象 `{ app: "raiden-health", schema_version: 1, exported_at: <RFC 3339 本地时间>, session, plans, history }`。三个分区是**当前运行值**的规范化序列化（不是原始文件字节）：`session.version = 2`、`plans.version = 1`、`history.version = 2`，与磁盘 schema 一致，因此导入端只认精确版本，不做猜测或迁移。
- **角色与模型**：导出时把 `avatar.cached_file` 置空、`avatar.cache` 置空，`.glb` 内容从不进入 JSON；`avatar.selected_path` 保留，导入后由应用层用 `GlbAvatarLoader` 校验，文件缺失或不可用时调用 `remember_avatar(None)` 回退内置 CC0 角色并在设置页给出中文提示。
- **替换顺序**：解析整份文档 → 校验 `app`、`schema_version`、三个分区存在且是对象、各自 `version` 精确匹配 → 严格解码（计划不许丢弃任何计划/进度，历史不许丢弃任何记录；超出范围的数值仍按既有规则钳制）→ 全部通过后才捕获现有三文件字节并写 `<file>.<YYYY-MM-DDTHHMMSS>.bak` → 按 `session.json` → `plans.json` → `history.json` 顺序用共享 `write_atomic`（同目录临时文件 + `sync_all` + 改名）替换。
- **回滚点**：校验失败时一个字节都不写、也不生成 `.bak`；替换阶段任一次写失败时用第一步捕获的字节恢复三份文件（导入前不存在的文件直接删除），并保留已写出的 `.bak` 供人工恢复。导入前备份按 17 位时间戳文件名精确识别，与 `.corrupt.bak` / `.corrupt.bak.N` 的轮转互不干扰，二者各自只保留最近 3 份。
- **清理范围**：「清空历史记录」只把 `history.json` 写成空 v2 文件；「恢复出厂设置」把三个文件写成默认值（含清除角色选择），因此会回到未确认安全条款的状态。两者都先进入确认卡片，取消路径不写盘；清空/恢复出厂都不可撤销。
- **应用接缝**：导出内容由 `AppSession::snapshot()` + `PlanLibraryResource` + `TrainingHistoryResource` 生成，`exported_at` 与 `.bak` 时间戳取本机时钟；导入成功后一次性替换 `AppSession`、历史与计划资源，若导入的备份未确认安全条款则回到安全门禁。原生保存/选择对话框沿用 `rfd`，在独立线程运行，与历史导出、角色选择一致。
- **测试**：备份字段与三部分完整性、不含角色缓存/模型内容；缺字段、错误 `app`、未来 `schema_version`、三个分区各自的版本与内容损坏共 10 种矩阵全部整体拒绝且现有三文件字节不变、无 `.bak` 生成；导出→清空→导入后逐分区（含计划进度、暂停、休息日、`demo_only` 记录）与再导出内容相等；导入前备份与 `.corrupt.bak` 各保留 3 份；清空历史只动历史、恢复出厂重置三部分、取消确认不写盘；角色路径失效回退；文案措辞与中文错误原因。

## Consequences

- 三个配置文件都有显式 `version`、原子写与损坏回退；备份是跨文件一致性的唯一入口，其他路径不会同时写多个文件。
- 旧用户升级后会被要求复签一次安全条款：这是有意的合规成本，`acknowledged_version = 0` 让复签必然发生。
- 角色持久化使「换角色」成为一次写入 + 一次缓存复制；缓存被外部清理时自动回退默认，不阻断训练。
- 备份不含模型文件，所以「换机器还原」后需要用户重新选择 `.glb`；这是为了避免把可能受版权限制的第三方模型打进备份包。
- 设置项全部可枚举、可钳制；新增设置必须同时更新 schema、默认值、钳制规则与损坏回退测试，否则视为未完成。
