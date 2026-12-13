# #46 本机备份导入导出与数据清理：验收记录

日期：2026-12-13
分支：`IannTao/issue-46`
环境：Windows 11，Intel i5-13600KF / RTX 4090，debug 构建。

## 验收范围

- 「数据与隐私」分组常驻本地数据目录与「打开本地文件夹」。
- 导出单个 JSON 备份（`app` / `schema_version` / `exported_at` + `session` / `plans` / `history`），不含 `.glb` 与角色缓存；系统保存对话框默认文件名为 `raiden-backup-YYYY-MM-DD.json`。
- 替换式导入：整体校验 → 现有三文件写带时间戳 `.bak` → 原子替换；任一部分无效则整体拒绝、现有字节不变。
- 导出 → 清空/改动 → 导入后设置、计划进度与历史逐字段恢复。
- 导入后角色路径失效自动回退内置 CC0 角色并提示。
- 「清空历史记录」只清历史；「恢复出厂设置」重置三部分；两者均二次确认。
- 导入前备份与 `.corrupt.bak` 各保留最近 3 份。

## 无窗口、无设备验证

```text
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
```

- `cargo test --workspace`：627 个测试通过，0 失败。
- 新增 `raiden-store::backup` 10 个测试：备份字段与三部分完整性、不含角色缓存/模型内容；缺字段、错误 `app`、未来 `schema_version`、三个分区各自的版本与内容损坏共 10 种矩阵全部整体拒绝且现有三文件字节不变、无 `.bak` 生成；导出 → 清空 → 导入 → 再导出逐分区相等（含计划进度、暂停、休息日、`demo_only` 记录）；导入前备份与 `.corrupt.bak` 各保留 3 份且互不覆盖；清空历史只动历史；恢复出厂重置三部分并清除角色；中文错误文案。
- 新增 `raiden-app::data_backup` 10 个测试 + `screens::settings_data` 4 个测试：默认文件名与时间戳格式、导入成功/失败的资源替换、取消确认不写盘、两种确认的范围差异、角色路径失效回退、分组与文案措辞。
- 全部文件操作在临时目录完成，不打开窗口、摄像头、音频设备或系统对话框。

## GUI 短冒烟（12 秒，未碰鼠标键盘）

临时 `APPDATA` 写入已确认安全条款的会话，启动即打开「数据与隐私」分组，摄像头注入为无设备：

```text
APPDATA=<temp>\raiden-smoke-46
RAIDEN_START_SCREEN=settings
RAIDEN_START_SETTINGS_SECTION=data
RAIDEN_CAMERA_SOURCE=fault:no-camera
```

日志关键行：

```text
raiden_app::app: 已恢复本地会话：...\raiden-smoke-46\raiden-health\session.json
raiden_app::screens::settings_camera: 摄像头设备枚举完成：0 台
raiden_app::font: 中文字体已经启用 Microsoft YaHei
```

- 进程在 12 秒后仍存活，无 panic，随后由验收脚本结束；未打开真实摄像头，未点击任何控件。

## 已知遗留

- 原生保存/选择对话框与「打开本地文件夹」只在 Windows 桌面验证路径上执行一次，无自动化断言。
- 备份不携带模型文件与角色缓存，换机恢复后需要重新选择本地 `.glb`；这是 ADR-0011 的既定取舍。
