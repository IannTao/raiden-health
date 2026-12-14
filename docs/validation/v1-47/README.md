# V1 #47 发布验收（横切）

日期：2026-12-14
分支：`IannTao/issue-47`
PR：<https://github.com/IannTao/raiden-health/pull/74>
基线：`main@21d8cf3`（#22–#46 全部合并）
构建：debug（`cargo build -p raiden-app`）

机器配置：

| 项 | 值 |
| --- | --- |
| 系统 | Windows 11 专业版 26300 |
| CPU | Intel Core i5-13600KF（14 核 / 20 线程） |
| 内存 | 63.8 GB |
| GPU | NVIDIA GeForce RTX 4090，驱动 610.88，Bevy 使用 Vulkan |
| 显示器 | 5120×2160 物理像素，125% 缩放（4096×1728 逻辑像素） |
| 音频 | Windows 系统中文语音 Microsoft Huihui 可用 |
| 摄像头 | HIK 1080P USB 摄像头存在；验收默认用注入源，不占用真机 |

结论摘要：

| 验收项 | 结论 | 说明 |
| --- | --- | --- |
| 1 断网演练 | 通过 | 源码与正常依赖无网络栈；启动/示范/语音/推理/计划/历史页面运行期 TCP/UDP 均为空；0 ERROR |
| 2 性能 | 通过 | 3D 最低 52 FPS（跟练 1180×820）、全屏最低 54 FPS；推理 15–31 FPS、单帧 10–16 ms；轻提示 129.7 ms |
| 3 五动作基准 | 通过 | 5 个动作 × 5 段基准方向 15/15；有效次数误差 0；重复运行 summary 完全一致；侧平举耸肩 5/5，不降级 |
| 4 文案扫描 | 通过 | 新增全量扫描：110 个源文件、1567 条生产字符串、0 命中 |
| 5 故障演练 | 通过（1 项环境未验证） | 摄像头三类故障、TTS 模型缺失、GLB 损坏/缓存删除、三类 JSON 损坏均降级不闪退；真实 USB 拔插与“系统无中文语音”本机无法制造，见遗留 |
| 6 应用层手动验收 | 通过（有 owner 补验项） | 布局、远距 HUD、小窗、故障卡均留截图；真实 2–3 米客厅距离与全屏电视观感建议 owner 复核 |

V1 发布范围：**5 个动作全部发布，没有按砍尾顺序移入 V1.1 的动作**。

---

## 1. 断网演练

### 方法

1. **源码扫描**：在仓库根目录执行

   ```powershell
   rg -n "std::net|reqwest|ureq|hyper|TcpStream|UdpSocket" crates --glob "*.rs"
   ```

   结果：0 命中。`raiden-app` 只有 `std::process::Command` 用于“打开本地文件夹”，不发起网络请求。

2. **正常依赖树**：

   ```powershell
   cargo tree -p raiden-app -e normal
   ```

   结果：没有 `reqwest` / `ureq` / `hyper` / `tokio` 等网络运行时。`ureq` 只出现在 `sherpa-onnx-sys` 的构建期依赖里，不进入应用的正常运行路径。

3. **运行期网络检查**：用临时 `APPDATA` 启动应用，窗口稳定后查询该进程的 TCP 连接与 UDP 端点：

   ```powershell
   Get-NetTCPConnection -OwningProcess <pid>
   Get-NetUDPEndpoint -OwningProcess <pid>
   ```

   分别在两个场景采样：

   - 开场示范（3D + 离线 VITS + 首次启动路由）：25 秒，5 次性能采样；
   - 跟练/站位（视频注入 + 姿态推理）：12 秒，5 次性能采样。

   两次的 TCP 列表和 UDP 列表都是空数组（原始结果 `{"tcp":[],"udp":[]}`）。全程日志 0 条 `ERROR`；示范场景 0 条 `WARN`，跟练场景只有一条与业务无关的 `gilrs::gamepad: No mapping found for UUID ...`。

4. **功能覆盖**：启动、3D 示范、离线语音合成、摄像头推理、计划页、历史页、本机历史读写与备份导入导出分别在运行期或自动化测试中覆盖。备份导入/导出没有在 GUI 里打开系统文件对话框，而由 `raiden-store::backup` 的临时目录往返测试覆盖（导出 → 清空 → 导入 → 逐字段相等）。

### 结果

- 应用进程在示范与跟练场景都没有任何 TCP/UDP 端点。
- 没有网络请求，也没有因断网产生的报错。
- 本机没有实际切断网卡/防火墙；结论来自源码、正常依赖树与进程级 socket 采样。

---

## 2. 性能

### 方法

- 每次运行使用隔离的临时 `APPDATA`，预置已确认安全条款的 `session.json`。
- 3D 示范用内置角色和完整 36 秒脚本；跟练用 `benchmarks/videos/person-front.frames.json` 注入，站位锁定后自动倒数进入跟练。
- 应用每 5 秒输出一行 `性能采样：…`，包含平滑 FPS、采集 FPS、姿态推理 FPS、单帧延迟与最近提示延迟。每次运行取 4–5 个采样点，采样窗口 20–25 秒。
- 1180×820 用 `ui.fullscreen_on_workout=false`；全屏用 `ui.fullscreen_on_workout=true`（无边框主显示器全屏）。
- 轻提示端到端延迟用仓库既有的真实神经网络测试：

  ```powershell
  cargo test -p raiden-app --lib live_cue_audio_ready_latency_is_below_500ms -- --ignored --nocapture
  ```

### 结果

3D 渲染：

| 场景 | 窗口 | 平滑 FPS（最小–最大 / 均值） |
| --- | --- | ---: |
| 开场示范 | 1180×820 | 103–109 / 107.6 |
| 开场示范 | 全屏 5120×2160 | 94–108 / 101.6 |
| 跟练页 + 3D 小窗 | 1180×820 | 52–73 / 61.3 |
| 跟练页 + 3D 小窗 | 全屏 5120×2160 | 54–57 / 56.0 |

姿态推理：

| 场景 | 注入源 | 采集/推理 FPS | 单帧延迟 |
| --- | --- | ---: | ---: |
| 站位页 | `squat/standard.frames.json`（15 FPS 清单） | 15.0 / 15.0 | 10–11 ms |
| 跟练页 | `videos/person-front.frames.json`（30 FPS 清单） | 30.5–31.1 / 30.2–31.1 | 10–16 ms |

轻提示：

- `live cue detected -> clip ready: 129.7347ms`，低于 500 ms。
- 同一会话再叠加一帧渲染（约 10–16 ms）仍在预算内。

小窗低帧率自动关闭：

- 纯逻辑注入已覆盖三条路径：连续 3 秒渲染 < 30 FPS、推理 < 15 FPS、两者同时；关闭一次、只提示一次、恢复后不自动重开；手动关闭不提示；新一组保持、新会话重置。
- 测试：`crates/raiden-app/src/companion.rs` 的 `three_continuous_seconds_below_the_render_floor_close_the_window_once`、`low_inference_fps_closes_the_window_even_when_rendering_is_fine`、`a_guard_close_shows_one_notice_and_never_reopens_by_itself`、`reps_sets_and_the_record_are_unaffected_by_a_closed_window`。
- 本轮没有在 GUI 里人为压帧到 30 FPS 以下（避免长时间占屏）。#27 的验收记录里有一个真实触发样本：100 px 大字号版本把 debug 构建压到 23–31 FPS，日志实际出现“已自动关闭伴练小窗”；后来把字号收敛到 72 px 解决。本轮最终配置稳定高于 30 FPS，没有再次触发。

截图：

- `perf-demo-1180x820.png`：1180×820（125% DPI 下 1493×1072 物理像素）的开场示范。
- `perf-demo-fullscreen.png`：全屏（5120×2160）的开场示范。

---

## 3. 五动作基准

### 方法

```powershell
cargo test -p raiden-app --test squat_benchmarks `
  --test biceps_curl_benchmarks `
  --test lateral_raise_benchmarks `
  --test shoulder_press_benchmarks `
  --test reverse_lunge_benchmarks -- --nocapture
```

每个动作 5 段基准（standard / shallow 或 drift / asym 或 valgus / fast / occlusion），逐帧回放关键点，断言：

- 有效次数与人工标注误差 ≤ ±1；
- 三项建议方向与人工标注一致率 ≥ 80%；
- 同一输入第二次运行 summary 完全相等；
- 遮挡基准 pause/resume 次数准确；
- 三条建议不含绝对/医疗措辞。

### 结果

| 动作 | standard | shallow/drift/asym/valgus | fast | occlusion | 方向一致 | 重复一致 |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| 高脚杯深蹲 | 10 次 | 10（浅蹲，方向 shallow） | 10（fast） | 10 + 1 次暂停 | 15/15（100%） | 是 |
| 哑铃弯举 | 2 次 | 0（浅行程） | 2（fast） | 2 + 1 次暂停 | 15/15（100%） | 是 |
| 哑铃侧平举 | 6 次 | 0（浅行程） | 6（fast） | 4 + 1 次暂停 | 15/15（100%） | 是 |
| 站姿哑铃推举 | 3 次 | 0（浅行程） | 3（fast） | 2 + 1 次暂停 | 15/15（100%） | 是 |
| 反向箭步蹲 | 3 次 | 3（浅蹲，方向 incomplete） | 3（fast） | 2 + 1 次暂停 | 15/15（100%） | 是 |

补充：

- 深蹲 valgus 基准 10 次，膝盖内扣方向 `tendency`；弯举 drift 基准 2 次，上臂漂移 `tendency`；推举 asym 基准 3 次，左右对称 `uneven`；箭步蹲 valgus 基准 3 次，前膝内扣 `tendency`。四者的方向均与人工标注意一致。
- 所有 standard 基准的有效次数误差都是 **0**，均满足 ≤ ±1。
- 侧平举耸肩：方向单独 **5/5 = 100%**，达到 #21 的 80% 门槛，因此**不降级**，继续进入趋势。
- 侧平举耸肩的已知限制沿用 #41 记录：阈值 0.32 个肩宽只有 0.03–0.12 的余量，且 `shrug` 是合成边界，不是第二段真实耸肩视频。若后续用更多真实素材复核低于 80%，应按 #21 降级为“仅文字建议、不进趋势”，而不是放宽阈值。

---

## 4. 文案全量扫描

### 方法

新增可重复测试 `crates/raiden-app/tests/copy_audit.rs`：

```powershell
cargo test -p raiden-app --test copy_audit -- --nocapture
```

实现方式：

- 用 `syn` 解析 `crates/*/src/**/*.rs`，因此注释、文档注释和格式化不会漏检或误检；
- 跳过 `#[cfg(test)]` 的测试模块与测试专用函数，也跳过 `tests/`、`examples/`；
- 收集所有生产代码字符串字面量（按钮、提示、语音脚本、总结、设置、错误文案都在内）；
- 禁止词：`诊断`、`治疗`、`处方`、`医疗`、`标准`、`错误`、`不达标`、`及格`、`打分`、`评分`、`得分`、`比其他动作`、`别的动作`；
- 只有两处白名单，且理由写在测试里：
  - 语音语速档位 `慢 / 标准 / 略快` 中的 `标准` 描述播放速度，不是对动作的判定；这是 #37 的规格文案；
  - 安全声明中的“本应用不构成医疗建议、诊断或治疗方案”是必须保留的否定句。

### 结果

```text
copy audit: 110 files, 1567 production string literals, 0 finding(s)
test result: ok. 1 passed; 0 failed; 0 ignored
```

同时修正一处日志文案：首次设备初检在摄像头枚举成功时原本打印“无错误”，改为“枚举正常”。这是日志而不是界面文案，但新扫描会把它当成生产字符串；改动不影响功能，也让扫描无需为它开白名单。

已有的按模块措辞测试继续全部通过（首页、计划、历史、总结、设置、示范、站位、跟练、故障卡、语音脚本、导出与备份）。

---

## 5. 故障演练

### 方法

- 摄像头故障用 `RAIDEN_CAMERA_SOURCE=fault:no-camera`、`fault:permission-denied`、`fault:disconnected`，从站位页启动 12 秒；不占用真实摄像头。
- 每次使用独立的临时 `APPDATA`，运行结束后由脚本关闭窗口；检查进程是否仍存活、日志是否有 panic/ERROR、界面是否给出中文原因。
- TTS 模型异常：临时把 `assets/tts/vits-icefall-zh-aishell3` 移出仓库，用“设置里选择一个空目录”的会话启动示范 15 秒，结束后立即移回。这样同时覆盖“模型目录无效”和“随包模型缺失”两条降级路径。
- GLB 损坏：会话 `avatar.selected_path` 指向一个内容为纯文本的 `.glb`。
- 缓存被删：会话指向 `%APPDATA%\raiden-health\avatar-cache\gone.glb`，该文件不存在。
- JSON 损坏：分别写入非 JSON 的 `session.json`、`plans.json`、`history.json`，再跑一次三者同时损坏。

### 结果

| 故障 | 方法 | 结果 | 证据 |
| --- | --- | --- | --- |
| 无摄像头 | 注入 `fault:no-camera`，站位页 12 秒 | 显示“摄像头不可用：未检测到摄像头”+ Windows 隐私路径 + 3D/语音仍可用；不闪退 | `fault-no-camera.png` |
| 拒权 | 注入 `fault:permission-denied`，站位页 12 秒 | 显示“摄像头不可用：摄像头权限被拒绝”+ 隐私路径；不闪退 | `fault-permission-denied.png` |
| 运行中断连 | 注入 `fault:disconnected`，站位页 12 秒 | 显示“摄像头连接已断开，请重新插拔 USB 后重试”；不闪退 | 日志 |
| 离线 TTS 模型异常 | 移走随包 VITS 目录，示范 15 秒 | 自动改用系统中文语音 Microsoft Huihui，继续播报讲解；不闪退 | `fault-tts-fallback.png` |
| 系统无中文语音 | 无法在不动系统组件的前提下制造 | **未验证**；判定路径由 `engine_decision(false,false) -> Unavailable` 与“离线语音不可用”文案测试覆盖 | 见遗留 |
| 外部 `.glb` 损坏 | 指向纯文本 `.glb`，示范 12 秒 | 中文原因“不是有效的 .glb 文件（缺少 glTF 二进制头）”，自动回退内置角色，训练流可用 | `fault-avatar-corrupt.png` |
| 角色缓存被删 | 指向不存在的 `avatar-cache\gone.glb` | 中文原因“未找到模型文件”，自动回退内置角色 | 日志 |
| `session.json` 损坏 | 写入 `{ this is not json` | 回退安全默认值，移动到 `session.json.corrupt.bak`，进入安全门禁；不闪退 | 文件列表 + 日志 |
| `plans.json` 损坏 | 写入 `{ broken plans` | 回退空计划库，移动到 `plans.json.corrupt.bak`；不闪退 | 文件列表 + 日志 |
| `history.json` 损坏 | 写入 `{ broken history` | 回退空历史，移动到 `history.json.corrupt.bak`；不闪退 | 文件列表 + 日志 |
| 三类同时损坏 | 三个文件都写坏 | 三个 `.corrupt.bak` 都生成；应用进入门禁，0 panic | 文件列表 + 日志 |

所有故障运行在限时结束后进程仍存活（`ALIVE_AFTER_*S=True`），没有 panic。真实 USB 拔插没有在本机执行；运行中断连的“保留已完成组、切换无识别伴练”由 `raiden-flow` 的 `switching_mid_set_keeps_the_counted_reps_and_continues_manually`、`switching_to_demo_only_mid_session_keeps_finished_sets_and_manual_taps`、`switching_to_demo_only_from_the_station_starts_the_first_set` 覆盖。

---

## 6. 应用层手动验收

### 截图与观察

以下截图都只截 `Raiden Health` 应用窗口（DPI 感知后 `PrintWindow`），不包含桌面、其他窗口或真人；摄像头预览类页面没有保留截图。

| 页面 | 截图 | 观察 |
| --- | --- | --- |
| 首页 | `home.png` | 四入口常驻；今日训练、五动作切换、组数/次数/休息、预估时长在同一屏内；状态灯与 `100% 离线` 可见；首页未打开摄像头时状态灯为“待机 / 下次站位自检时检测” |
| 运动计划 | `plan.png` | 我的计划 / 动作清单二级页签；三套内置模板卡片信息完整；空计划态有下一步 |
| 历史回顾 | `history.png` | 近 7/30/90/全部、动作筛选、导出与删除当前筛选都在首屏；空态不伪造趋势或及格线 |
| 应用设置 | `settings-training.png` | 七个分组可枚举；训练偏好数值与范围清楚；没有摄像头预览，适合作为布局记录 |
| 跟练 HUD | `workout-hud.png` | 72 px 有效次数、组进度、单条提示横幅、3D 陪伴小窗同时可见；调试行默认隐藏 |
| 站位/故障参考 | `workout-companion.png` | 视频注入下的站位页，预览、参考框、机位说明与“切换到无识别伴练”入口完整 |

### 发现与处置

1. **姿态推理在 worker 重启后失效（已修，发布阻断级）**
   - 现象：以 `RAIDEN_START_SCREEN=workout` 启动时，日志出现 `ONNX Runtime 初始化失败：only one environment is allowed per process`，推理 FPS 掉到 0。
   - 根因：`ort` 每个进程只允许一个 environment，而且全局槽位在 environment 被 drop 后不会清空；`PoseEngine::load` 每次 worker 启动都新建 environment。任何 worker 重启（重试摄像头、第二次训练、开发入口的页面切换）都会触发。
   - 修复：`crates/raiden-app/src/pose/engine.rs` 改为进程级 `OnceLock` environment，worker 重启复用同一个 environment；新增回归测试 `a_restarted_worker_reuses_the_process_environment`，连续加载两次引擎。
   - 复测：同一条命令第二次启动日志正常出现两条“离线姿态模型已就绪”，跟练页推理 30.2–31.1 FPS、单帧 10–16 ms。

2. **首页摄像头状态灯误报“正在启动”（已修）**
   - 现象：首页从未打开摄像头，却显示“摄像头 · 正在启动 / 需留意”。
   - 根因：`PoseRuntime::new` 沿用了 `PipelineStatus::default()` 的 `Starting`；首页 UI 在 `OnEnter(Home)` 的停止系统之前读到它。
   - 修复：新建 runtime 的状态改为 `Stopped`，首页显示“待机 / 下次站位自检时检测”。新增测试 `a_fresh_runtime_reports_an_idle_camera_in_the_home_header`。

3. **首次初检日志“无错误”（已改为“枚举正常”）**
   - 只是日志措辞，不影响界面；改后全量扫描不需要为它开白名单。

4. **故障卡指引重复（观察项，不阻断）**
   - 预览区与右栏都显示同一段 Windows 隐私路径，信息正确但略重复。不影响操作与降级，建议在 V1.1 视觉整理时收敛为一处。

### 未验证项（建议 owner 补一次）

- **真实摄像头 + 真实 2–3 米站位**：本轮没有真人站在摄像头前，也没有长时间占用真机；站位的 1.5 秒解锁、自动倒数、预览镜像与远距可读性由视频注入、无窗口测试和 #27 的 2 m/3 m 记录覆盖。建议 owner 在客厅目标屏幕前走一次“站位 → 倒数 → 跟练 → 休息 → 总结”。
- **真实 USB 拔插**：建议在跟练中拔掉摄像头，确认中文提示、已完成组保留、切换无识别伴练后记录不带姿态指标。
- **系统完全没有中文 TTS 语音包**：本机有 Microsoft Huihui，无法在不破坏系统组件的情况下复现“纯文字兜底”；建议在一台没有中文语音包的干净 Windows 上启动一次，确认显示“离线语音不可用”且示范继续播放。
- **全屏电视观感**：5120×2160 下 3D 场景铺满、FPS 达标，但 UI 仍按固定逻辑像素排版；在客厅电视上建议确认 72 px 数字与提示横幅的实际可读性。

---

## 7. 本次提交内容

代码修复：

- `crates/raiden-app/src/pose/engine.rs`：进程级 ONNX Runtime environment + 重启回归测试。
- `crates/raiden-app/src/pose/worker.rs`：新 runtime 摄像头状态为 Stopped + 首页状态灯测试。
- `crates/raiden-app/src/screens/onboarding.rs`：初检日志“无错误”改为“枚举正常”。

验证工具：

- `crates/raiden-app/tests/copy_audit.rs`：全量生产字符串扫描，110 文件 / 1567 条 / 0 命中。
- `Cargo.lock` / `crates/raiden-app/Cargo.toml`：仅为测试增加 `syn` dev-dependency（解析 Rust 源码）。

未改分析器阈值、未改 CI、未删除 `deny.toml` 的 `RUSTSEC-2026-0543` ignore。

---

## 8. 静态检查与全量测试

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --no-fail-fast
cargo deny --all-features check
cargo machete
```

结果：

- `cargo fmt --all -- --check`：通过。
- `cargo clippy --workspace --all-targets -- -D warnings`：通过，0 warning。
- `cargo test --workspace --no-fail-fast`：**759 passed / 0 failed / 3 ignored**（40 个测试目标）。3 个 ignored 分别是 2 个语音相关测试（一个真实声卡播放，一个加载神经网络模型测延迟）和 1 个逐帧跑 ONNX 的基准测试；轻提示延迟的 ignored 测试已单独跑过并通过。
- `cargo deny --all-features check`：`advisories ok, bans ok, licenses ok, sources ok`。
- `cargo machete`：无未使用依赖。

---

## 9. 发布门槛结论

- 五个动作全部在 V1.0 范围，没有砍尾动作；侧平举耸肩不降级。
- 六项验收中，代码与自动化部分全部通过；三项环境类人工复核（真实摄像头站位、真实 USB 拔插、无中文语音包的干净系统）本机无法如实完成，已在上文标注为“未验证 + 原因 + 建议 owner 补一次”，没有伪造成通过。
- 本次修复的两个用户可见问题（worker 重启后姿态失效、首页状态灯误报）都是发布阻断级或明显误导级，已修并补测试。
- **结论：达到 V1 发布门槛**；建议协调者合并前再确认三项 owner 补验的排期。
