# bevy_hoyo_npr main 分支（ffb80e7）接入验收记录（2026-12-25）

环境：Windows 11 Pro 26300，Intel i5-13600KF，NVIDIA GeForce RTX 4090（Vulkan /
driver 610.88），Rust stable（本地 cargo 1.100.1），`raiden-app` debug 构建，
125% DPI，窗口客户区 1475×1025（逻辑 1180×820）。

## 1. 依赖与策略

- 依赖写法：`bevy_hoyo_npr = { git = "https://github.com/Hoyo-Dev/bevy-hoyo-npr", branch = "main" }`（上游暂未打新 tag）。
- `Cargo.lock` 钉在 `ffb80e77095c8fc34564ac565a5a60b976097d82`（commit `ffb80e7`，
  包版本仍为 `0.1.0`，MIT OR Apache-2.0）。`Cargo.lock` 只改 `bevy_hoyo_npr` 的
  source 行，未重解析其它依赖。
- 构建期从 GitHub 拉取该 git 依赖；应用运行期不联网、无下载脚本。
- `deny.toml` 仅把 `[sources]` 注释从 `tag v0.1.0` 更新为 `branch main`（commit
  `ffb80e7`）；`allow-git = ["https://github.com/Hoyo-Dev/bevy-hoyo-npr"]`、
  `allow-registry`、许可白名单、advisory 白名单与 `RUSTSEC-2026-0543` ignore 未改动。
  - `cargo deny --locked --all-features check`：`advisories ok, bans ok, licenses ok, sources ok`。
  - `cargo machete`：`didn't find any unused dependencies`。

## 2. 接入范围与参数

- 画面：开场示范、3D 动作详情、跟练页 3D 节奏伴练小窗统一通过
  `AvatarPlugin` 的材质适配与 `AnimeCharacterPlugin` 渲染。
- 相机（`crates/raiden-app/src/avatar/camera.rs`、
  `crates/raiden-app/src/screens/workout_companion.rs`）：
  `AnimeCameraPreset { enable_contact_shadows: false, .. }`、`AnimeQualityPreset::PcHigh`、
  `Msaa::Off`、`Tonemapping::Linear`、`DepthPrepass`、`NormalPrepass`。
- 光照（`avatar/mod.rs`、`workout_companion.rs`、`app.rs`）：主光
  `3000 lx`、冷色补光 `800 lx`，移除相机上的旧 `AmbientLight`，改用全局
  `GlobalAmbientLight`（颜色 `(0.72, 0.80, 0.92)`，亮度 `180`）。Linear
  tonemapping 下 PBR 地面/道具不再爆白，NPR 角色保持正常亮度。
- 适配层（`crates/raiden-app/src/avatar/npr.rs`）：
  - 非舞台 glTF 网格的 `StandardMaterial` 自动替换成 Genshin Classic
    `AnimeCharacterMaterial`，并挂 `AnimeOutline` +
    `AnimeOutlineSettings { width: 1.25 }`；
  - 已移除挂 `AnimeOutline` 前调用 `apply_smooth_normals` 的临时规避，由库在运行期
    自行插入 `_SMOOTH_NORMAL` 并跟踪 outline pipeline 状态；适配系统不再修改
    `Assets<Mesh>`；
  - 有 `base_color_texture` 则复用，否则用 `base_color` 生成 1×1 sRGB 贴图；
  - 1×1 Linear 中性 ILM（R=0, G=1, B=1, A=0.5）、256×10 Linear RGBA8 昼夜
    Ramp 兜底（ClampToEdge、无 Mipmap）；Genshin 5 色描边色板经 sRGB → Linear
    解码并乘 0.72；
  - `alphaMode` 映射 Opaque / Mask(cutoff) / Blend，`doubleSided` 透传；
  - 材质名含 `face` / `顔` / `脸` 归为 Face（`packed_map_b = None`），否则
    Body / Unused。
- 插件与 glTF loader（`crates/raiden-app/src/app.rs`）：按上游实际导出 API
  在 `DefaultPlugins` 上预配置
  `GltfPlugin::default().add_custom_vertex_attribute(SMOOTH_NORMAL_ATTRIBUTE_NAME, smooth_normal_attribute()).add_custom_vertex_attribute("SMOOTH_NORMAL", smooth_normal_attribute())`
  （同时注册 `_SMOOTH_NORMAL` 与 gltf-json 去掉前导下划线的查找键），并使用
  `AnimeCharacterPlugin::without_gltf_loader_override()` 挂载渲染插件。上游实际导出名是
  `SMOOTH_NORMAL_ATTRIBUTE_NAME` / `smooth_normal_attribute()`（没有
  `ATTRIBUTE_SMOOTH_NORMAL`）。

## 3. 库行为实测（main@ffb80e7）

- **缺失 `_SMOOTH_NORMAL`（运行期补齐）**：内置占位模型无 UV/TANGENT，库在运行期
  自动补写 `_SMOOTH_NORMAL` 并打印 `ANIME_SMOOTH_NORMAL_NO_BASIS`（每个 3D 场景
  13 条 WARN，来自 `runtime-outline-mesh:*` 网格）。移除 `apply_smooth_normals`
  规避后，四个 GUI 场景均无棕色尖刺、无异常描边、无 ERROR/panic；上游提交
  `ffb80e7` 的 outline 布局追踪已生效（运行期 stride 24→40 后自动重排并重特化）。
- **`GltfLoader` 重复注册 WARN**：按第 2 节配置后，四个 GUI 场景日志中
  `GltfLoader` 重复注册 WARN 均为 **0 条**，`_SMOOTH_NORMAL` 加载正常。
- **缺失 `FaceSDF`**：合成外部夹具的 `Face_Skin` 材质走 Face / `FaceSdf` 但
  `packed_map_b = None`；库绑定白色 fallback 贴图，`s > 1.0` 不成立所以不进入面
  阴影。外部夹具渲染正常，无黑屏、无崩溃、无 ERROR。
- **缺失 BaseColor / ILM / Ramp**：占位角色使用 6 个源材质色生成 1×1 贴图，配合
  程序化 ILM/Ramp 正常着色；外部夹具（蓝上衣 / 棕色裤 / 肤色，无嵌入贴图）通过同一
  回退路径正常渲染。
- **外部模型失败回退**：#35/#77 入口未改动；单测继续覆盖缺失/损坏/骨骼不匹配的
  中文原因与内置角色回退。

## 4. 无窗口验证

- `cargo test --locked --workspace`：**773 passed / 0 failed / 3 ignored**（含
  `raiden-app` 单测 390 passed / 2 ignored；被忽略的是需真实声卡的语音用例和默认
  忽略的回放用例）。
- `cargo fmt --all -- --check`：通过。
- `cargo clippy --locked --workspace --all-targets -- -D warnings`：零警告通过。
- `cargo deny --locked --all-features check`：`advisories ok, bans ok, licenses ok, sources ok`。
- `cargo machete`：无未使用依赖。
- `copy_audit`（workspace 测试内）：通过，无新增绝对/医疗措辞。
- CI：PR <https://github.com/IannTao/raiden-health/pull/79>。`push` 运行
  `51621932652` 与 `pull_request` 运行 `51621972355` 均为 Windows CI 全绿
  （fmt / clippy / test / deny / machete）；本记录更新后的最终提交再次触发同一对
  `push` / `pull_request` 运行，结果见 PR checks。

## 5. GUI 短冒烟（每次约 9–17 秒后截图并结束进程，≤20 秒）

统一条件：临时 `APPDATA`/`LOCALAPPDATA`，`RAIDEN_CAMERA_SOURCE=fault:no-camera`
（不打开真实摄像头、不动鼠标键盘），`RAIDEN_START_SCREEN` 直达目标页；会话预置
`safety` 已确认、`onboarding.done=true`，并关闭 `ui.fullscreen_on_workout` 以保持
1180×820 窗口（否则示范/跟练页按应用逻辑自动全屏）；截图仅取 `Raiden Health` 窗
口客户区（DPI 感知 `PrintWindow`），无桌面/其他窗口/真人画面/第三方模型。

| 场景 | 截图 | 结果 |
| --- | --- | --- |
| 内置 CC0 占位角色 · 开场示范（`demo`） | `builtin-demo.png`（重拍） | 薄荷绿上衣 / 肤色 / 深灰裤盒式角色 + 哑铃正常渲染，细描边可见，无棕色尖刺/异常描边；日志 13 条 `ANIME_SMOOTH_NORMAL_NO_BASIS`、0 条 `GltfLoader`、0 ERROR/panic；性能采样 **47 / 42 FPS**（≥30） |
| 仓库合成外部夹具 · 开场示范（`demo` + `avatar.selected_path`） | `external-fixture-demo.png`（重拍） | 标题「本地角色 · synthetic-external.glb」，蓝上衣 / 棕裤盒式角色通过颜色/ILM/Ramp 回退正常渲染，无尖刺/异常描边；`Face_Skin` 无异常；日志 13 条 smooth-normal WARN、0 条 `GltfLoader`、0 ERROR/panic；性能采样 **43 / 40 FPS** |
| 内置角色 · 3D 动作详情（`detail`） | `detail-builtin.png`（重拍） | 左侧 3D 角色与右侧动作详情正常，骨骼 17 关节绑定，无尖刺/异常描边；0 ERROR/panic |
| 内置角色 · 跟练页 3D 节奏伴练小窗（`workout`，`auto_countdown=false`，`companion_window=true`） | `companion-builtin.png`（重拍） | 左侧 3D 小窗正常渲染角色，无摄像头故障卡可见，无尖刺/异常描边；日志 13 条 smooth-normal WARN、0 条 `GltfLoader`、0 ERROR/panic；性能采样 **39 / 40 / 40 FPS**（≥30，小窗未被性能守卫关闭） |

说明：`workout` 直入且 `auto_countdown=true` 会先停在站位自检页；本次冒烟用同一
`session.json` 的 `training.auto_countdown=false` 直达跟练页查看伴练小窗。

## 6. 遗留风险与库层反馈

1. **上游使用未打 tag 的 `main` 分支**：`Cargo.lock` 已钉在 commit `ffb80e7`，
   但 `cargo update` 会跟踪更新的 `main`；如上游后续再改 API 需同步适配并更新
   本文档与 README。建议上游为包含本次两项修复的 commit 打 tag。
2. **`ANIME_SMOOTH_NORMAL_NO_BASIS` WARN**：内置占位模型无 UV/TANGENT，每个 3D
   场景仍有约 13 条 WARN（非 ERROR，描边与主体渲染正常）；只有更换带切线基的模型
   或由库补充回退方案后才会消失。
3. **Hoyo manifest/extras 贴图管线未接入**：当前应用不解析 `.glb` 内
   `extras.hoyo_npr` 或外置 manifest，也不加载 `.glb` 旁边的独立 Hoyo 贴图文件；
   普通 glTF 嵌入的 BaseColor 贴图会复用，其他槽位一律走中性程序化回退。未来若
   要绑定真实 Genshin/ZZZ 贴图（16-bit `FaceSDF`、256×25 Ramp、MatCap 数组等），
   需新增清单/资源复制适配。
4. **性能**：本次 debug 构建在 RTX 4090 上实测 39–47 FPS（高于 30 FPS 验收线和
   伴练小窗性能守卫的 30 FPS 下限，但低于 PR #78 记录的 51–54 FPS）；Release 构建
   预计更高，弱机可切 `AnimeQualityPreset::MobileMedium` / `WebLow`。
