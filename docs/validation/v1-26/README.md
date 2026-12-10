# V1 #26 站位自检远距化与 3 秒自动倒数（2026-12-10）

环境：Windows 11 专业版 26300，i5-13600KF / RTX 4090，Rust 1.100.1，Bevy 0.20.1，debug 构建。

## 无窗口验证

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

结果：**359 passed / 0 failed / 3 ignored**（34 个测试套件）。新增覆盖：

- `raiden-cue`：`SpeechPriority` 全序表、全部两两组合的严格胜者、`LiveIssue` 到急停/纠偏的映射。
- `raiden-voice`：全序表驱动的 36 组「正在播报 × 新提示」；同档/更低档丢弃、严格更高档抢占一次；被抢占句不补播。
- `raiden-flow`：3 秒倒数的 `3 → 2 → 1 → Training` 提示序列；取消后回到站位并重新开始完整倒数。
- `raiden-app`：自动/手动配置切换；`Space` 取消与 `pending_voice` 不补播；4 秒站位引导的表驱动边界（3.999 s 不触发、4.000 s 一条、10 s 不重复、20 s 冷却后再次触发）；入框后 4 秒计时清零；新增可见文案不含绝对判定/医疗词。
- `raiden-pose`：`reset()` 丢弃已累计的 1.5 秒，即使人未离开画面也必须重新累计满 1.5 秒（`StationCheck::reset()` 由 `PoseRuntime::reset_station()` 调用）。

`cargo deny --all-features check`：advisories / bans / licenses / sources 全部通过。
`cargo machete`：无未使用依赖。

## GUI 短冒烟（12 秒）

```powershell
$env:APPDATA = <临时目录>
$env:RAIDEN_CAMERA_SOURCE = "fault:no-camera"
$env:RAIDEN_START_SCREEN = "station"
.\target\debug\raiden-health.exe
```

- 窗口正常启动并停留在站位页，12 秒内无 panic、无崩溃；无摄像头降级文案正常显示。
- 本次冒烟不占用真实摄像头、不操作 owner 的鼠标键盘。
- 无摄像头时无法真实触发 1.5 秒解锁与 3 秒倒数，倒数的语音/视觉与镜像预览由上述无窗口测试与代码路径覆盖；真实摄像头下的远距可读性留待 owner 手动验收（#34 设置中心与 #27 HUD 票同样需要）。

