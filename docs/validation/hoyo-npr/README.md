# bevy_hoyo_npr v0.1.0 接入验收记录（2026-12-24）

环境：Windows 11 Pro 26300，Intel i5-13600KF，NVIDIA GeForce RTX 4090（Vulkan /
driver 610.88），Rust stable，`raiden-app` debug 构建，125% DPI，窗口 1180×820
（物理 1475×1025）。

## 1. 依赖与策略

- 依赖写法：`bevy_hoyo_npr = { git = "https://github.com/Hoyo-Dev/bevy-hoyo-npr", tag = "v0.1.0" }`。
- `Cargo.lock` 钉在 `7a166134b2b8dd4f26ae0afc94847a8c46956dba`（annotated tag
  `v0.1.0`，commit `7a16613`，MIT OR Apache-2.0）。
- 构建期从 GitHub 拉取该 git 依赖；应用运行期不联网、无下载脚本。
- `deny.toml` 仅在 `[sources]` 增加
  `allow-git = ["https://github.com/Hoyo-Dev/bevy-hoyo-npr"]`；`allow-registry`、
  许可白名单、advisory 白名单与 `RUSTSEC-2026-0543` ignore 未改动。
  - `cargo deny --all-features check`：`advisories ok, bans ok, licenses ok, sources ok`。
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
  - 有 `base_color_texture` 则复用，否则用 `base_color` 生成 1×1 sRGB 贴图；
  - 1×1 Linear 中性 ILM（R=0, G=1, B=1, A=0.5）、256×10 Linear RGBA8 昼夜
    Ramp 兜底（ClampToEdge、无 Mipmap）；Genshin 5 色描边色板经 sRGB → Linear
    解码并乘 0.72；
  - `alphaMode` 映射 Opaque / Mask(cutoff) / Blend，`doubleSided` 透传；
  - 材质名含 `face` / `顔` / `脸` 归为 Face（`packed_map_b = None`），否则
    Body / Unused。

## 3. 库缺失贴图行为实测

- **缺失 `_SMOOTH_NORMAL`**：内置占位模型无 UV/TANGENT，库在运行期生成回退并打印
  `ANIME_SMOOTH_NORMAL_NO_BASIS`（每个场景约 12 条 WARN，来自 12 个占位网格），
  描边与主体正常渲染，无 ERROR、无 panic。
  - **库层接入缺口（已绕过，未改库）**：如果在网格已经渲染过一帧后才由库自动补写
    `_SMOOTH_NORMAL` 并同时挂 `AnimeOutline`，网格交错顶点 stride 会从 24 变为
    40，已缓存的 outline pipeline 会按旧 stride 读取，实测出现覆盖全屏的巨大棕色
    尖刺。适配层现在在添加 `AnimeOutline` 前先调用库公开 API
    `apply_smooth_normals` 补齐属性，问题消失。建议库层在运行时补写属性后强制使
    outline pipeline 失效或明确文档要求首帧前预生成。
- **缺失 `FaceSDF`**：合成外部夹具的 `Face_Skin` 材质走 Face / `FaceSdf` 但
  `packed_map_b = None`；库绑定白色 fallback 贴图，`s > 1.0` 不成立所以不进入面
  阴影。外部夹具渲染正常，无黑屏、无崩溃、无 ERROR。
- **缺失 BaseColor / ILM / Ramp**：占位角色使用 6 个源材质色生成 1×1 贴图，配合
  程序化 ILM/Ramp 正常着色；外部夹具（蓝上衣 / 棕色裤 / 肤色，无嵌入贴图）通过同一
  回退路径正常渲染。
- **`GltfLoader` 重复注册 WARN**：启动日志仍有 1 条 Bevy 0.20.1 重复 loader
  WARN，加载与 `_SMOOTH_NORMAL` 均正常。实测在应用侧预配置 `GltfPlugin` 也不能
  消除（`AnimeAssetPlugin::finish` 仍会再注册一次 loader），所以未在应用中保留该
  预配置；属于库方文档/实现的已知限制。
- **外部模型失败回退**：#35/#77 入口未改动；单测继续覆盖缺失/损坏/骨骼不匹配的
  中文原因与内置角色回退。

## 4. 无窗口验证

- `cargo test -p raiden-app --lib npr`：**9 passed**（光照常量、ILM/Ramp 尺寸与通
  道、BaseColor 回退、alpha/double-sided、Face 无 FaceSDF 回退、预置合成外部夹具
  校验）。
- `cargo test --workspace`：**773 passed / 0 failed / 3 ignored**（含 `raiden-app`
  单测 390 passed / 2 ignored；被忽略的是需真实声卡的语音用例和默认忽略的回放用例）。
- `cargo fmt --all -- --check`：通过。
- `cargo clippy --workspace --all-targets -- -D warnings`：零警告通过。
- `cargo deny --all-features check`：`advisories ok, bans ok, licenses ok, sources ok`。
- `cargo machete`：无未使用依赖。
- `copy_audit`（workspace 测试内）：通过，无新增绝对/医疗措辞。
- CI：PR <https://github.com/IannTao/raiden-health/pull/78>。首轮
  `pull_request` 运行 `51592212172` 初次在 `cargo test` 链接
  `sherpa-onnx-sys` 时失败，原因是 Swatinem/rust-cache 清空了缓存中的
  `target/sherpa-onnx-prebuilt/.../lib`，导致 `build.rs` 跳过预编译库下载
  （与本票改动无关；`release.yml` #76 已有清理步骤但 `ci.yml` 未包含）。
  按边界未改 `ci.yml`，清理失效 Windows CI 缓存后重跑同一 run，`cargo deny` /
  `cargo machete` / `fmt` / `clippy` / `test` 全部通过。
- 第二轮 CI：在验证记录更新后再次推送触发（记录见 PR checks）；两轮均为
  Windows CI 全绿。

## 5. GUI 短冒烟（每次约 7 秒后截图并结束进程，≤20 秒）

统一条件：临时 `APPDATA`，`RAIDEN_CAMERA_SOURCE=fault:no-camera`（不打开真实摄像
头、不动鼠标键盘），`RAIDEN_START_SCREEN` 直达目标页；截图仅取 `Raiden Health` 窗
口客户区（DPI 感知 `PrintWindow`），无桌面/其他窗口/真人画面/第三方模型。

| 场景 | 截图 | 结果 |
| --- | --- | --- |
| 内置 CC0 占位角色 · 开场示范（`demo`） | `builtin-demo.png` | 薄荷绿上衣 / 肤色 / 深灰裤盒式角色 + 哑铃正常渲染，细描边可见；日志无 ERROR/panic；5 秒性能采样 **54 FPS** |
| 仓库合成外部夹具 · 开场示范（`demo` + `avatar.selected_path`） | `external-fixture-demo.png` | 标题显示「本地角色 · synthetic-external.glb」，蓝上衣 / 棕裤盒式角色通过颜色/ILM/Ramp 回退正常渲染；`Face_Skin`（Face / 无 FaceSDF）无异常；日志无 ERROR/panic；性能采样 **52 FPS** |
| 内置角色 · 3D 动作详情（`detail`） | `detail-builtin.png` | 左侧 3D 角色与右侧动作详情正常，骨骼 17 关节绑定；无 ERROR/panic |
| 内置角色 · 跟练页 3D 节奏伴练小窗（`workout`，`auto_countdown=false`，`companion_window=true`） | `companion-builtin.png` | 左侧 3D 小窗正常渲染角色，无摄像头故障卡指引可见；日志无 ERROR/panic；性能采样 **51 FPS** |

说明：`workout` 直入且 `auto_countdown=true` 会先停在站位自检页；本次冒烟用同一
`session.json` 的 `training.auto_countdown=false` 直达跟练页查看伴练小窗。

## 6. 遗留风险与库层反馈

1. **库层缺口：运行时补写 `_SMOOTH_NORMAL` 后 outline pipeline 交错 stride 失配**
   （见第 3 节）。应用已通过首帧前预调用 `apply_smooth_normals` 规避；其他接入方若
   动态挂 `AnimeOutline` 同样可能踩到，建议库方修复或写入接入文档。
2. **库层文档缺口：`GltfLoader` 重复注册 WARN 的规避说明不生效**。按 README 预
   配置 `GltfPlugin::default().add_custom_vertex_attribute(...)` 后，只要使用
   `AnimeCharacterPlugin` / `AnimeAssetPlugin`，`finish()` 仍会再次注册 loader 并
   打印同样的 WARN（实测确认），仅影响日志噪音。
3. **Hoyo manifest/extras 贴图管线未接入**：当前应用不解析 `.glb` 内
   `extras.hoyo_npr` 或外置 manifest，也不加载 `.glb` 旁边的独立 Hoyo 贴图文件；
   普通 glTF 嵌入的 BaseColor 贴图会复用，其他槽位一律走中性程序化回退。未来若
   要绑定真实 Genshin/ZZZ 贴图（16-bit `FaceSDF`、256×25 Ramp、MatCap 数组等），
   需新增清单/资源复制适配。
4. **性能**：debug 构建在 RTX 4090 上 51–54 FPS（仍高于 30 FPS 验收线，但低于旧
   `StandardMaterial` 的 60–100 FPS）；Release 构建预计更高，弱机可切
   `AnimeQualityPreset::MobileMedium` / `WebLow`。
