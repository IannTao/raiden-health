---
status: accepted
date: 2026-12-13
---

# 首次设备初检向导与 `onboarding` 标记

#38 在安全门禁与主应用壳之间加了一个约 30 秒的首次设备初检：确认摄像头画面、试听一句语音、看一张机位示意。它必须只出现一次、任何一步都能跳过、跳过后也不再回来。本 ADR 固定这个向导的**出现条件、持久化字段、步骤状态机与文案复用边界**；站位自检阈值、设置分组行为与摄像头/语音实现都不变。

## 出现条件与标记字段

- 新增 `session.json` 顶层分区 `onboarding`，只有一个字段：

  ```json
  { "version": 2, "onboarding": { "done": false } }
  ```

- `Schema` 版本**不升**：该字段是可缺省的增量字段。旧文件缺 `onboarding` 时按 `done = false` 读入（一次补看初检），新文件被旧构建读取时作为未知字段忽略，两边都不会损坏或反复迁移。
- 判定只有一个：`AppSession::needs_onboarding()` 读取 `onboarding.done == false`。启动路由顺序固定为
  1. 未通过安全门禁（含已确认但版本落后）→ `Screen::SafetyGate`；
  2. 通过门禁且无标记 → `Screen::Onboarding`；
  3. 其余 → `Screen::Home`。

  `initial_screen` 与 `screen_after_gate` 两个纯函数是唯一判定点，门禁页确认成功后也走同一函数，因此「版本落后先复签、再考虑初检」不是靠界面顺序保证，而是路由本身。
- **完成与跳过写同一个标记**：向导最后一步的「完成初检，进入首页」和任意一步的「稍后跳过」都调用 `AppSession::finish_onboarding()` 后立即 `persist`。产品定位是「一次性熟悉设备」，不是「设备就绪门禁」——跳过表示用户已经知道这些信息在哪，之后在「应用设置 → 摄像头与画面 / 语音教练」随时可改。
- 恢复出厂设置写入 `SessionSnapshot::default()`，`onboarding.done` 回到 `false`，下次启动重新出现一次；这是唯一会重置该标记的用户操作。
- 不提供设置页的「重新初检」入口：本票只做首次向导，重看摄像头与语音能力已分别由 #36 / #37 的设置分组承担。

## 三步状态机

- `OnboardingStep = Camera | Voice | Placement`，`OnboardingFlow` 只持有当前步骤：
  - `advance()` 相机 → 语音 → 机位，在机位返回 `false`（此时按钮文案变为「完成初检，进入首页」）；
  - `back()` 在相机步返回 `false`，其余回退一步；
  - 跳过不受步骤限制：`can_skip()` 恒为真，右上角常驻「稍后跳过（直达首页）」。
- 纯状态机不依赖 Bevy、设备或文件系统，顺序、边界与「随时可跳过」由单元测试直接断言。
- 页面本身是独立全屏页，不渲染应用壳（`Screen::Onboarding` 的 `nav_section()` 为 `None`），与门禁页同类；离开时随 `DespawnOnExit` 销毁，并在 `OnExit` 停止仅采集预览、在播的试听句。
- 布局按 `docs/ui-spec.md` 的 M0-3：顶部三段横向步骤条（当前步高亮）+ 右上角跳过；每一步左栏是实时预览或试听控制，右栏是直白的排障路径（隐私设置、重新检测、引擎与降级说明）。只有步骤内容区滚动，标题、步骤条、跳过与「上一步 / 下一步」不随内容滚走。

## 摄像头一步

- 可用性来自两处既有信号，不新增探测路径：
  - `pose::devices::devices_from_environment()`（`RAIDEN_CAMERA_SOURCE` 的 `fault:no-camera` / `fault:*` / `video:` 注入仍然优先）的枚举结果；
  - `PoseRuntime::status().camera` 的实时采集状态。
- `onboarding::camera_step_view(listing, status)` 把两者合成一段文案 + 是否允许预览：
  - 枚举为空或失败 → 直接使用 `pose::devices::panel_notice` 的 #36 文案；其中 `NO_CAMERA_GUIDANCE` 已包含 Windows「设置 → 隐私和安全性 → 摄像头」路径，**本票不另写一份**；
  - 枚举成功但采集失败 → 直接使用 `demo_only::fault_guidance(error)` 的 #30 故障卡（同样含隐私路径与「3D 示范与语音仍可用」）；
  - 可用 → 以 `start_preview_only()` 打开仅采集预览（与设置页同一个运行时方法，不加载姿态模型），画面下方复用 #36 的 `capture_stats_line` 显示设备、分辨率与采集帧率。
- 预览只在相机步可见时运行；进入语音步或离开页面即释放摄像头，避免和之后的站位自检争用设备。

## 语音一步

- 状态直接读 `VoiceRuntime::engine_kind()`，即 #37 的引擎选择结果（本地 VITS / 系统中文语音兜底 / 加载中 / 不可用）。
- 「试听一句」调用同一个 `VoiceRuntime::preview(PREVIEW_SENTENCE)`，三种结果复用 #37 的 `PREVIEW_PLAYING` / `PREVIEW_MUTED` / `PREVIEW_UNAVAILABLE`；不可用时按钮置灰并显示 `PREVIEW_UNAVAILABLE`，与设置页同一句话。
- 静音只影响试听反馈，不隐藏步骤；页面同时显示 #37 的 `TEXT_ONLY_NOTE` 说明降级链。

## 机位一步

- 纯静态示意，不打开摄像头：摄像头盒 →「2–3 米」→ 全身人形，用 UI 节点绘制；下方三条说明为「正面 · 面向镜头」「前斜 30°–45° · 推荐」「全身入框」。
- 文案只描述摆放建议，不引入新的判定：站位自检仍由 `raiden-pose::station` 的 8 点、1.5 秒、30°–45° 规则负责。

## 文案与测试

- 新增可见文案全部是常量并纳入措辞测试；禁止「标准 / 错误 / 不达标 / 诊断 / 治疗 / 处方 / 及格 / 打分」。
- 复用而非复制：#36 的 `NO_CAMERA_GUIDANCE` / `panel_notice` / `capture_stats_line` / 重新检测按钮， #30 的 `fault_guidance`， #37 的引擎标签、`PREVIEW_*` 与 `TEXT_ONLY_NOTE`。
- 无窗口、无设备测试：
  - 标记：无标记 → 初检；完成 → 主壳；跳过 → 主壳；重建 store 后仍不再出现；损坏文件回退默认值后重新视为首次；
  - 门禁优先：已确认但 `acknowledged_version` 落后时先回门禁，复签后才轮到初检；门禁已有标记则复签后直接回主壳；
  - 摄像头：`fault:no-camera` 注入为空列表 → 警告文案包含 Windows 隐私路径且逐字等于 #36 文案；`fault:permission-denied` + 采集失败 → 逐字等于 #30 故障卡；有设备 → 允许预览并显示设备名；
  - 语音：`Unavailable` → 试听不可用、提示等于 #37 的「离线语音不可用」；`Neural` / `System` → 可试听；`Initializing` → 加载提示；
  - 状态机：三步顺序、前进到机位后不再前进、后退边界、每一步都可跳过；
  - 机位文案包含「2–3 米」「30°–45°」「正面」「前斜」「全身」。
- GUI 冒烟（`RAIDEN_CAMERA_SOURCE=fault:no-camera`，`RAIDEN_START_SCREEN=onboarding`，临时 `APPDATA`）不打开真实摄像头、不碰鼠标键盘。

## Consequences

- 初检是纯增量：不升 `session.json` schema，不影响 v1 → v2 迁移，也不改变备份文档的三个分区之外的结构（`session` 分区自动带上 `onboarding`）。
- 回访用户的启动路径与 #25 完全一致；只有「首次通过门禁」和「恢复出厂设置」两种情形才会看到向导。
- 跳过即写标记意味着「稍后」不会在今天之后再次弹出；用户若想重新查看设备状态，走设置页的摄像头/语音分组。
- 若初检写盘失败（`SaveStatus::Failed`），本次运行不再重复出现，但下次启动会重新显示一次；与安全门禁的写盘失败行为一致。
