# raiden-health

面向居家零基础用户的 **哑铃高脚杯深蹲** 3D 示范与离线摄像头跟练 Windows 桌面应用。
MVP 采用 Rust + Bevy，全程离线、免登录、不向云端上传任何数据。

当前分支完成的是 **MVP-1**：应用骨架、安全门禁、单动作首页、训练参数调节与本地偏好持久化。
3D 示范、摄像头姿态识别、语音教练与训练会话在后续里程碑接入，本版本仅提供开练前的配置与占位预览页。

## 运行

环境要求：Windows 10/11、Rust stable（Bevy 0.20 要求 rustc ≥ 1.97.1）。

```powershell
cargo run -p raiden-app
```

发布构建：

```powershell
cargo run --release -p raiden-app
```

首次启动会进入安全门禁；勾选确认后进入首页。数据保存在：

```text
%APPDATA%\raiden-health\session.json
```

## Cargo workspace

```text
crates/
  raiden-domain/   纯领域规则：安全门禁状态机、目标次数/组间休息范围钳制
  raiden-store/    可注入路径的版本化本地 JSON 存储（不依赖 Bevy）
  raiden-app/      Bevy Windows 桌面外壳：窗口、中文字体回退、UI 屏幕
```

设计边界：

- `raiden-domain` 不依赖 UI、渲染、文件系统或 Bevy，后续姿态分析、计数引擎可复用。
- `SessionStore` 通过构造参数接收路径，测试用临时目录模拟关闭重启。
- 后续 `CameraSource`、`PoseEstimator`、`VoiceCoach`、`AvatarLoader` 建议各自独立为 crate 或模块，
  只在最外层硬件边界提供实现，核心状态机保持纯逻辑。
- 详见 `docs/adr/0001-tech-stack.md` 与 `docs/adr/0002-workspace-and-session-store.md`。

## 本地存储格式

`session.json` 带有显式版本号，写入采用同目录临时文件 + 原子改名：

```json
{
  "version": 1,
  "safety_acknowledged": true,
  "preferences": {
    "target_reps": 10,
    "rest_seconds": 60
  }
}
```

- 文件缺失：使用默认值（未确认、10 次、60 秒）。
- 非法 JSON、非 UTF-8、字段越界：回退到默认值并钳制越界值，不崩溃。
- 未知版本：不猜测字段含义，回退默认值。
- 退出或修改设置时立即写入；写入失败只影响持久化，不阻断当前操作。

## 中文显示

所有文案以 UTF-8 源码直接编写。字体不打包、不联网下载，而是通过 Bevy 的
`system_font_discovery` 读取系统字体，并按以下顺序回退：

`Microsoft YaHei` → `Microsoft YaHei UI` → `SimHei` → `SimSun` → `Noto Sans CJK SC` →
`Noto Sans SC` → `Source Han Sans SC` → `WenQuanYi Micro Hei` → `PingFang SC` → 系统无衬线字体。

若界面出现方框，请安装微软雅黑、黑体或 Noto Sans CJK；启动日志会提示当前选中的中文字体。

## 自动化测试覆盖

不启动窗口即可覆盖的核心逻辑：

- 安全门禁：未勾选不能确认、勾选后确认、已确认重启后可直接开练。
- 参数范围：8–12 次、60–90 秒的构造、调整与边界钳制。
- `SessionStore`：
  - 临时目录注入与重建 store 模拟关闭重启；
  - 安全确认标记 + 调整后的目标次数/休息时长完整恢复；
  - 损坏 JSON、非 UTF-8、未知版本、越界字段优雅回退；
  - 原子写入、schema 版本字段、重复保存无临时文件残留。
- 应用启动路由：未确认进入安全门禁，已确认直接进入首页。

## 手动验收步骤（Windows）

1. 断开网络，执行 `cargo run -p raiden-app`，确认窗口正常打开，中文无乱码、无外网请求、无报错。
2. 首次启动应停留在安全门禁：
   - 不勾选直接点「确认并进入」，应提示先勾选，无法进入；
   - 勾选后点「确认并进入」，进入哑铃高脚杯深蹲首页。
3. 首页应展示动作入口与完整安全提醒。调整：
   - 每组目标次数：默认 10，范围 8–12；
   - 组间休息：默认 60 秒，范围 60–90 秒，每次 5 秒。
   到达边界后继续点击不应越界。
4. 关闭应用后重新 `cargo run -p raiden-app`：应直接进入首页，安全确认与调整后的参数保留。
5. 打开 `%APPDATA%\raiden-health\session.json`，确认 `version`、`safety_acknowledged` 与 `preferences` 正确。
6. 将该文件改成非法内容后重启：应回到安全门禁并使用默认值，不崩溃。
7. 点击「开始训练」：进入 MVP-1 占位预览页，展示当前配置与安全提醒；点击「返回首页」可返回。
8. 可选：在 125%/150% 缩放、普通核显 Windows 笔记本上重复第 1–4 步。

## 仓库与素材约定

- `Cargo.lock` 随仓库提交（这是可执行应用，不是库）；Rust 构建产物、运行日志、
  `SessionStore` 临时文件与 `.idea/`/`.vs/`/`.vscode/` 等编辑器目录不入库。
- MVP-2+ 的 `.glb` 角色、ONNX 姿态模型和基准视频先放在已忽略的
  `local-assets/`、`benchmarks/videos/` 中，避免把下载/转换/录制素材误提交进历史。
- 确需随安装包分发的二进制资产必须放在 `assets/` 并在本 README 记录来源、版本与许可证；
  `.gitignore` 中只显式放行具体文件，不放行整个目录。

## 本期不包含

- 3D 示范角色、哑铃模型与开场动画
- 摄像头采集、姿态识别、站位自检与有效次数计数
- 实时轻提示、中文语音与组后总结
- 训练会话状态机、组间休息倒计时、本地训练记录
- 多动作库、账号、云同步、订阅
