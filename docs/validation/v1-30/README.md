# V1 #30 无识别伴练与摄像头降级：验证记录（2026-12-11）

环境：Windows 11 Pro 26300，i5-13600KF / RTX 4090，Rust 1.100.1，Bevy 0.20.1，debug 构建。以下命令均在仓库根目录执行。

## 无窗口验证

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny --all-features check
cargo machete
```

结果：

- `cargo test --workspace`：**508 passed / 3 ignored / 0 failed**。忽略项为既有真实音频 / ONNX 基准用例（按设计需要设备或模型）。
- `cargo clippy --workspace --all-targets -- -D warnings`：通过，零警告。
- `cargo deny --all-features check`：advisories / bans / licenses / sources 全部通过；`deny.toml` 的 `RUSTSEC-2026-0543` ignore 未改动。
- `cargo machete`：未发现未使用依赖。
- ohmyrust audit 为 CI advisory（`continue-on-error`），仓库既有 PROD_UNWRAP / RAW_BOOL_PARAM 误报未在本票新增或删除；`RUSTSEC` ignore 与既有告警状态未变。

本票新增/覆盖的无窗口、无设备测试：

- `raiden-app::demo_only`（2）：`FaultyCameraSource` 注入无设备、拒权、断连三种故障，标题包含中文原因、指引包含 Windows「设置 → 隐私和安全性 → 摄像头」路径与「让桌面应用访问你的摄像头」，并说明 3D 示范/语音仍可用；重试/切换文案与措辞测试。
- `raiden-flow`（6）：`demo_only` 从演示直接开始手动计数；0 组退出不产生记录；手动组写入完成次数且指标为零；站位页切换；断连中切换保留已完成组、休息结束直接开始下一组手动计数；组中途切换保留已计次数并继续手动计数；中途退出写 `mode = demo_only` 且所有 set 指标为空。
- `raiden-app::workout`（3）：`WorkoutLaunch` 携带 `demo_only`；0 组不写、≥1 组写 demo 记录（组数、完成次数、时长、体感/备注路径）；中途切换后已完成组保留并继续手动计数。
- `raiden-app::history`（1）：`demo_only` 记录写盘→重启往返，`mode`、组数、完成次数、时长保留，指标字段为空；会话数计入、趋势会话为 0。
- `raiden-app::home_data`（1）：`demo_only` 计入本周会话、组数与记录数，但不增加「累计有效次数」。
- `raiden-app::beat`（4）：节拍时钟每个建议周期发一拍、跨帧补齐、新组重置相位、默认关闭、录制桩断言、合成 PCM WAV 头有效。
- 既有 `raiden-history::demo_only_counts_in_totals_but_never_in_trends_or_averages`、`history_view` 有效次数/趋势排除与 `history_export` 空指标导出测试继续通过，作为 #23/#33 口径回归。

## GUI 短冒烟（15 秒，无真实摄像头、无鼠标键盘）

用临时 `APPDATA` 播种已确认安全条款的 `session.json`，只启动到站位自检页，不点击任何按钮：

```powershell
$env:APPDATA = "$env:TEMP\raiden-smoke-30"
$env:RAIDEN_CAMERA_SOURCE = "fault:no-camera"
$env:RAIDEN_START_SCREEN = "station"
$env:RUST_LOG = "raiden_app=info,info"
.\target\debug\raiden-health.exe
```

运行 15 秒后主动结束进程。日志证据：

- `采集线程已启动：故障注入 · no_camera`；
- `摄像头采集中断：未检测到摄像头（... Windows 隐私设置 ...）`；
- 站位页保持运行，`性能采样：站位 · 平滑 122–123 FPS · 采集 0.0 FPS · 姿态推理 0.0 FPS`；
- 15 秒内无 panic、无崩溃，`ALIVE_AFTER_15S=True`。

冒烟只覆盖启动与站位页故障卡；训练页的 demo-only 手动计数、休息页与总结页由上面的无窗口 flow/workout/history 测试覆盖。首轮冒烟曾暴露 `sync_demo_only_ui` 的 Bevy `Query` 冲突（B0001），已改为 `ParamSet` 并复测通过；最终冒烟即上述 15 秒记录。

## 人工复核清单（给 owner，可选）

1. 断网启动：首页点「无识别伴练（不启用姿态评估）」→ 3D 开场示范与语音照常，演示结束后直接进入手动计数，不出现站位自检。
2. 跟练页点「完成一次」若干次，点「完成本组（Enter）」→ 进入组间休息；休息页显示「完成 X 次」，没有三项姿态指标。
3. 打开「节拍提示音」→ 每个建议节奏周期听到一声轻点击；关闭后静音；全局静音同时关闭点击声。
4. 带摄像头训练中拔掉 USB → 跟练页出现中文原因、Windows 隐私路径、「重试摄像头」和「切换到无识别伴练」；切换后已完成组数保留，后续组按 demo_only 记录。
5. 结束训练 → 总结页显示「未启用姿态评估 · 无识别伴练模式」，只有完成组数/次数、时长、体感与备注；历史卡片标注「无识别伴练」，按动作趋势不出现该次记录。
