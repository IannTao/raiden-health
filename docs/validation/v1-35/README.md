# V1 #35 示范角色持久化与缓存管理（2026-12-11）

环境：Windows 11 专业版 26300，i5-13600KF / RTX 4090，Rust 1.100.1，Bevy 0.20.1，debug 构建。

本轮只改 `raiden-avatar` 的回退结果读取、`raiden-store` 的 `avatar.cache` 分区、
`raiden-app` 的会话/角色选择逻辑，以及新增的 `screens/settings_avatar.rs` 设置分组；
未触碰 `raiden-pose`、`raiden-flow`、`raiden-cue` / 语音仲裁、CI 与 `deny.toml` 的
`RUSTSEC-2026-0543` ignore。

## 1. 全量无窗口测试

```powershell
cargo test --workspace
```

结果：**493 passed / 3 ignored / 0 failed**（34 个测试套件）。

本轮新增或扩展的覆盖：

- `raiden-store::session_store::tests`
  - `the_avatar_cache_list_round_trips_and_cleans_hand_edited_entries`：路径/名称/大小跨重启保留；
    手改文件的空路径被丢弃、路径去重（大小写不敏感）、超过 12 条截断、空名称回填文件名。
  - `written_file_contains_version_two_partitions` 同时断言空 `avatar.cache` 会写成 `[]`。
- `raiden-app::session::tests`
  - `the_selected_avatar_survives_a_restart`：选择后重建 store 恢复当前角色，同时恢复缓存列表。
  - `the_cache_list_keeps_the_newest_role_first_and_drops_stale_paths`：最近使用在前、去重、删除非当前项不动当前角色。
  - `removing_the_current_cache_entry_returns_to_the_builtin`：删除当前项回退内置，用户原文件不动。
  - `restoring_the_builtin_clears_the_choice_but_keeps_the_cache_list`：一键恢复默认只清选择。
  - `an_existing_selected_role_is_seeded_into_the_cache_list_on_first_load`：#29 旧文件升级后自动进入角色库。
- `raiden-app::avatar::tests`
  - `a_failed_pick_keeps_the_role_that_is_already_active`：选择失败不替换当前角色，中文原因包含「当前角色保持不变」。
  - `a_missing_persisted_role_falls_back_and_the_workout_stays_usable`：缺失文件回退内置角色，训练流仍能进入示范阶段。
  - 原 `a_missing_or_corrupt_local_role_falls_back_to_the_builtin_with_a_reason` 继续覆盖缺失/损坏回退。
- `raiden-app::screens::settings_avatar::tests`（设置分组纯逻辑）
  - 正常合成 `.glb`（Mixamo 骨骼）选择成功，并与示范页共用 `avatar.selected_path`。
  - 校验矩阵：> 64 MB（稀疏长度文件，不实际分配 64 MB）、glTF 1.0、缺必需骨骼；每种失败给出具体中文原因且会话/缓存完全不变。
  - 切换已删除的缓存项自动回退内置；删除当前缓存项回退内置；恢复默认保留列表。
  - 选择 + 缓存跨 store 重建恢复；启动卡片对缺失角色给出中文原因。
  - 新增全部可见文案与动作结果文案的措辞测试（无「标准 / 错误 / 不达标 / 诊断 / 治疗 / 处方」）。
- `raiden-avatar`：`AvatarLoadStatus::fallback_reason()` 让设置页与示范页复用同一校验原因。

夹具全部来自仓库已有的 `raiden_avatar::synthetic` 生成器（`minimal_glb` / `glb_with_nodes` /
`glb_from_json`），没有引入任何第三方模型。

## 2. 静态检查与依赖策略

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo deny --all-features check
cargo machete
```

结果：fmt / clippy 全绿；deny 为 `advisories ok, bans ok, licenses ok, sources ok`；
machete 未发现未使用依赖。`deny.toml` 未改动。

`node tools/ci/ohmyrust-audit.mjs` 仍为 advisory：仓库既有 7 条 error（`PROD_UNWRAP` /
`SILENT_ERROR_DROP`，均在既有文件中），本轮新增文件只产生既有规则的 warn，不新增 error；
按 CI 设计 `continue-on-error`。

## 3. GUI 短冒烟（12 秒，无操作）

为避免污染 owner 的本机记录、占用摄像头或操作鼠标键盘，使用临时 `APPDATA` 播种
`session.json`：

```powershell
$dir = Join-Path $env:TEMP 'raiden-smoke-35'
$data = Join-Path $dir 'raiden-health'
# session.json: safety 已确认；avatar.selected_path 指向一个不存在的本地文件；
# avatar.cache 含同一条记录，用于同时渲染「当前角色」与缓存列表。
$env:APPDATA = $dir
$env:RAIDEN_START_SCREEN = 'settings'
$env:RUST_LOG = 'raiden_app=info,bevy=warn'
.\target\debug\raiden-health.exe
```

运行 12 秒后强制结束，进程保持存活，stderr 无 panic / ERROR；日志确认
`已恢复本地会话：...\raiden-smoke-35\raiden-health\session.json`，设置页新分组正常构建。
本次冒烟没有点击按钮、没有操作 owner 的鼠标键盘、没有打开摄像头。

## 4. 人工复核清单（给 owner，可选）

1. 设置 → 示范角色，选择一个合规 `.glb`：卡片显示文件名，列表出现该角色；重启后仍然生效，示范页顶栏显示同一角色。
2. 分别用 > 64 MB、非 GLB 2.0、缺骨骼的文件尝试选择：显示具体中文原因，当前角色与列表条目不变。
3. 在缓存列表切换另一个角色：设置页与示范页显示同一角色；删除当前角色：回到内置 CC0，训练仍可开始。
4. 选择角色后删除本地文件再重启：进入示范时显示缺失原因并回退内置角色，站位、跟练与记录不受影响。
5. 确认设置页显示合规说明：缓存只记录路径与大小，不随包分发第三方模型；「删除缓存」不会删除本地原文件。

## 5. 已知边界与风险

- 角色文件的重新校验发生在进入示范/动作详情（3D 舞台）时，而不是窗口创建前；这与 #29 的既有行为一致，保证启动不因外接盘暂时不在而清掉用户选择。
- 设置页在会话发生变化时会重新校验当前文件；64 MB 上限文件的一次读取发生在设置页交互上，不进入训练循环。
- 删除缓存条目只移除 `avatar.cache` 中的路径与元数据；运行期 `avatar-cache\` 的副本继续按启动清理与切换时替换的既有规则回收。
