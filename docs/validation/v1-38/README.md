# #38 首次设备初检向导：验收记录

日期：2026-12-13
分支：`IannTao/issue-38`
环境：Windows 11，NVIDIA RTX 4090，debug 构建。

## 验收范围

- 首次通过安全门禁后进入约 30 秒设备初检；完成或「稍后跳过」后不再自动出现。
- 摄像头一步显示枚举结果与仅采集预览；不可用时复用 #36 的故障说明与 Windows
  隐私路径，可重新检测。
- 语音一步显示 #37 的当前引擎，支持「试听一句」；不可用时按钮置灰并显示同一句
  「离线语音不可用」说明。
- 机位一步用静态图示说明 2–3 米距离、正面与前斜 30°–45° 推荐站位。
- 安全条款版本落后时仍先回门禁复签，再按标记决定是否进入初检。
- 布局按 `docs/ui-spec.md` M0-3：顶部三段横向步骤条、右上角常驻「稍后跳过（直达首页）」，
  每步左栏为实时预览/试听控制、右栏为直白排障路径；只有步骤内容区滚动，跳过与
  「上一步 / 下一步」始终可见。

## 无窗口、无设备验证

```text
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

结果：全部通过。`raiden-app` 库测试 343 passed / 2 ignored（忽略项是真实出声的
TTS 测试），`raiden-store` 55 passed，其余 crate 与集成测试（`video_replay`、
`squat_benchmarks`、`session_timing`）保持通过。

新增/更新的断言：

- 标记与路由（`raiden-app::session`）：无标记 → `Onboarding`；完成 → 主壳；跳过 →
  主壳；完成写盘后重建 store 仍直接进主壳；损坏文件回退默认值后重新视为首次；
  已确认但版本落后 → 先 `SafetyGate`，复签后才轮到初检；复签且有标记 → 直接主壳。
- 标记读写（`raiden-store::session_store`）：缺失字段默认未看过；`done = true`
  写入 → 重建 store 读回；`v2` 半截文件按分区默认值；类型不符按损坏回退。
- 步骤状态机（`raiden-app::onboarding`）：相机 → 语音 → 机位、机位不再前进、
  后退边界、每一步 `can_skip()` 为真。
- 摄像头（`raiden-app::onboarding`）：`fault:no-camera` 注入空列表 → 警告文案逐字
  包含 #36 的 `NO_CAMERA_GUIDANCE`（含「设置 → 隐私和安全性 → 摄像头」与「桌面
  应用」）；`fault:permission-denied` + 采集失败 → 逐字等于 #30 的
  `fault_guidance`；有设备 → 允许预览并显示设备名；扫描中 → 既非警告也不开预览。
- 语音（`raiden-app::onboarding` / `screens::onboarding`）：`Unavailable` →
  `voice_preview_enabled == false`、提示逐字等于 #37 的 `PREVIEW_UNAVAILABLE`；
  `Neural` / `System` → 可试听；`Initializing` → 加载提示；静音只改变提示，不改变
  可用性。
- 机位文案：包含「2–3 米」「30°–45°」「正面」「前斜」「全身」。
- 措辞测试：新增常量与复用的 #30/#36/#37 文案均不含
  「标准 / 错误 / 不达标 / 诊断 / 治疗 / 处方 / 及格 / 打分」。

## GUI 短冒烟（15 秒，未碰鼠标键盘，未打开真实摄像头）

临时 `APPDATA` 写入「已确认安全条款、无初检标记」的 `session.json`，`cargo build`
后直接运行 `target\debug\raiden-health.exe`，15 秒后由脚本结束进程：

```text
APPDATA=<temp>\raiden-smoke-38-final
RAIDEN_CAMERA_SOURCE=fault:no-camera
RUST_LOG=info
```

不设置 `RAIDEN_START_SCREEN`，以验证自动路由。日志关键行：

```text
raiden_app::screens::onboarding: 首次设备初检：摄像头枚举 0 台（无错误）
raiden_app::app: 启动界面：Onboarding（已通过安全门禁：true，待完成首次初检：true）
raiden_app::voice: 离线语音：正在后台加载本地 VITS 模型
raiden_app::voice::sherpa: 离线神经网络语音已就绪：采样率 8000 Hz，模型加载耗时 603.5 ms
```

- 进程在 15 秒后仍存活，日志中没有 `panicked`，没有 ERROR。
- 未打开真实摄像头（故障注入源）；未点击任何按钮，`session.json` 未被改写。
- 步骤条与左右双栏排版完成后，使用同一命令再跑一次 15 秒冒烟，结果一致（路由仍为
  `Onboarding`、无 panic、未改写会话文件）。
- 同一构建下的路由单元测试覆盖「带标记 → 主壳」「落后版本 → 门禁」两条路径。

## 已知遗留与风险

- 摄像头正常画面沿用 #36 已验证的仅采集预览路径；本轮冒烟只覆盖无摄像头分支，
  真机画面仍需在有摄像头的机器上点开一次确认（与 #36 的遗留一致）。
- 语音试听沿用 #37 的 `VoiceRuntime::preview`；自动化只断言决策与禁用状态，实际出声
  由 #37 的手动验收覆盖。
- 页面固定页脚、内容区滚动：在 1180×820 下相机步的故障说明可能需要滚动一点才能看全，
  「下一步」「稍后跳过」始终可见。
- 初检写盘失败时本次运行不再弹出，下次启动会再出现一次；与安全门禁写盘失败的行为一致。
