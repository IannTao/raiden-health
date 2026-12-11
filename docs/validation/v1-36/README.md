# #36 摄像头选择与画面诊断：验收记录

日期：2026-12-11
分支：`IannTao/issue-36`
环境：Windows 11，NVIDIA RTX 4090，debug 构建。

## 验收范围

- 枚举本机摄像头，在内置 / 外接 USB 之间切换，预览当前画面并显示分辨率与采集帧率。
- 镜像、骨架关键点、站位参考框、调试性能指标栏四个开关持久化并真实生效。
- 所选摄像头持久化；设备消失时回退并给出中文提示，可重新选择。
- 无摄像头时给出 Windows 隐私路径与无识别伴练入口。

## 无窗口、无设备验证

```text
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
```

- 新增 8 个 `screens::settings_camera` 测试与 10 个 `pose::devices` 测试，覆盖 0/1/多台设备、选择持久化与重启恢复、设备消失回退、四个开关写入→重建 store→读回、站位/跟练同一配置、分辨率/帧率格式化、无摄像头指引与入口。
- 设备枚举通过可注入的 `CameraEnumerator` 与 `RAIDEN_CAMERA_SOURCE` 注入源完成，测试不打开真实摄像头。

## GUI 短冒烟（15 秒，未碰鼠标键盘）

临时 `APPDATA` 写入已确认安全条款的空会话，使用注入视频源：

```text
APPDATA=<temp>\raiden-smoke-...
RAIDEN_START_SCREEN=settings
RAIDEN_START_SETTINGS_SECTION=camera
RAIDEN_CAMERA_SOURCE=video:<repo>\benchmarks\squat\frames
```

日志关键行：

```text
raiden_app::screens::settings_camera: 摄像头设备枚举完成：1 台
raiden_app::pose::worker: 采集线程已启动：基准视频 · ...\benchmarks\squat\frames
```

- 进程在 15 秒后仍存活，无 panic；未打开真实摄像头。
- `RAIDEN_START_SETTINGS_SECTION` 是新增的开发者入口，只选择设置分组，不绕过安全门禁。

## 已知遗留

- 无识别伴练的完整手动计数 / 记录语义由 #30 提供；本分组入口直接以 `demo_only` 启动当前快速开练参数，并在无摄像头时保留该入口。
- 真机切换内置/外接 USB、以及不同摄像头的实际分辨率仍需在有设备的机器上各点一次确认。
