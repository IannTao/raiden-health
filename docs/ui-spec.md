# raiden-health 桌面端 UI/UX 设计规格说明书（`docs/ui-spec.md`）

- **状态**：V1.0 UI/UX 设计基线（已定稿，待分阶段实现）
- **日期**：2026-12-09
- **适用版本**：`raiden-health` V1.0（基于 MVP-7 代码基线与 [PRD v1-requirements.md](./prd/v1-requirements.md)、[GLOSSARY.md](../GLOSSARY.md)、[ADR-0001](./adr/0001-tech-stack.md) ~ [ADR-0011](./adr/0011-settings-center-and-local-backup.md)）
- **参考方法论**：融合 `ui-ux-pro-max`（density=8 工作台结构与 WCAG/数据可视化基线）、`apple-design`（零延迟交互、临界阻尼弹簧、空间对称与多模态同帧反馈）与 `oil-ui`（视觉北极星、用块不用框与真实数据克制原则）

---

## 1. 技术栈盘点、设计北极星与产品红线

### 1.1 Cargo 依赖与 Bevy UI 实际能力盘点

通过检查工作区根 [Cargo.toml](../Cargo.toml)、[crates/raiden-app/Cargo.toml](../crates/raiden-app/Cargo.toml) 与 [Cargo.lock](../Cargo.lock)，当前应用的实际 UI 技术栈如下：

| 依赖维度 | 实际配置 / 状态 | 对本 UI 规格的约束含义 |
| --- | --- | --- |
| **引擎版本** | `bevy = "0.20.1"`（`default-features = false`） | 仅使用 Bevy `0.20.1` 已启用特性，不假定浏览器 DOM/CSS 全集能力 |
| **已启用 UI Crate** | `ui`（拉入 `bevy_ui`、`bevy_ui_widgets`、`bevy_input_focus`、`bevy_picking`、`bevy_text`、`bevy_a11y`、`bevy_ui_render`） | 布局由 Taffy（Flexbox / CSS Grid）驱动；交互态由 `Hovered`、`Pressed`、`Selected`、`Checked`、`InteractionDisabled` 与 headless `bevy_ui_widgets`（`Button`、`Checkbox`、`TextInput`、`ListBox`、`Menu`、`Dialog`、`ModalDialog`、`Popover`、`RadioGroup`、`ScrollArea`、`Scrollbar`、`Slider`、`Tab`）承接 |
| **文本与中文排版** | `system_font_discovery` + `complex_script_segmentation`（基于 Parley） | 全离线读取系统字体库（`Microsoft YaHei UI` 等）；中文自动换行必须显式配置 `LineBreak::AnyCharacter`；`TextFont` 支持 `FontFeatures`（可开启等宽数字 `tnum`） |
| **3D 融合能力** | `bevy_gltf` + `bevy_pbr` + `bevy_light` + `bevy_camera` + `bevy_animation` | 可通过 `bevy_ui::widget::ViewportNode` 将 `Camera3d` 渲染目标直接嵌入 UI 布局节点（用于动作详情 3D 预览与跟练 3D 伴练小窗），无需替换整个 2D/3D 相机管线 |
| **未引入的第三方 UI** | **未启用** `bevy_egui`、`bevy_flair`、`bevy_feathers` | 本规格**不引入**新 UI 框架依赖，全部组件、令牌与动效均基于原生 `bevy_ui` + `bevy_ui_widgets` 落地（注：`bevy_feathers` 在 Bevy 0.20 中为可选实验性 feature，本规格不依赖它） |

### 1.2 三方 Skill 融合与冲突裁决

| 来源 Skill | 采纳的核心原则 | 冲突点与本规格裁决 |
| --- | --- | --- |
| **ui-ux-pro-max**<br>(`--density 8 --motion 2/3 --variance 3/4`) | 选用 **App Shell（侧栏 + 可筛选主工作区 + 右侧详情检查器）** 与 **Minimalism & Swiss Style**；强制执行 WCAG 2.1 AA/AAA 对比度、焦点环 `>= 2px`、模态焦点陷阱、折线图多重编码（颜色 + 线型/符号 + 表格回退） | 工具生成的通用建议中含 `Web/GSAP` 与游戏化警示项；裁决：**全部转译为 Bevy 原生组件与 `UiTransform` 插值，并严格剔除任何积分/打分/排行榜游戏化元素** |
| **apple-design** | 8 大设计原则（目的、自主可控、责任与安全、熟悉感、灵活性、清晰克制、工艺感、平静愉悦）；`0ms` 按压瞬时反馈；临界阻尼弹簧（`damping = 1.0, response = 0.25–0.35s`）；从当前呈现值可中断重设目标；输入/撤出路径空间对称；**同帧视听一致**（`LiveCue` 文字与 `VoiceCoach` 同步） | `apple-design` 推荐 `backdrop-filter` 毛玻璃层与全屏动态缩放；裁决：**Bevy `0.20.1` 不支持背景模糊采样，改用不透明实色阶层 + `1px` 顶边微亮线（`border.hairline_top`）表达浮层材质边界** |
| **oil-ui** | 先立**视觉北极星**；**用块不用框（Surfaces over Borders）**——优先靠明度阶差与间距分组，只在高密度表格/输入框/结构分割处使用 `1px` 细线；真实域内数值校验（不齐整时间、真实组数/次数）；禁止用 Emoji 充当结构图标 | `oil-ui` 在展示页强调大留白与 3.5×–5× 标题落差；裁决：**严格落实双态密度——桌面工作台保持 `density = 7~8` 的高信息密度，仅在 2–3 米远距「运动页面」切换为大字高对比 HUD** |

### 1.3 视觉北极星（Visual North Star）

> **「静谧力量训练台（Calm Clinical-Athletic Studio）」**
> 深空岩灰底色压低屏幕眩光，克制的翡翠主色只锚定「开练、锁定与正向变化」，高可读等宽数字与温和建议并行，让居家练习者在桌前能快速编排计划、复盘数据，起身站到 2–3 米外又能看清每一次计数与引导。

### 1.4 领域术语与产品红线（严禁触犯）

所有界面文案、控件标签与状态提示严格遵循 [GLOSSARY.md](../GLOSSARY.md) 与 [PRD §1.3](./prd/v1-requirements.md)：
1. **禁用产品形态**：绝无账号登录、云端同步提示、社交排行、会员订阅角标、连续打卡断签惩罚、跨动作统一评分或及格线、负重重量算法推荐。
2. **禁用词汇清单**：界面文案中严禁出现 `课程`、`动作库条目`、`锻炼记录`、`回合/轮次`、`盲练模式`、`虚拟教练`、`AI 裁判`、`打分/评分报告/不达标/错误`、`告警/报错指令`、`用户协议/隐私条款`、`云端档案/成长曲线`。必须使用规范词：**动作**、**训练会话**、**动作练习**、**训练组**、**有效次数**（有姿态评估）/ **完成次数**（无识别伴练模式）、**组间休息**、**动作间休息**、**运动计划**、**训练日**、**无识别伴练模式**、**开场示范**、**示范角色**、**语音教练**、**站位自检**、**实时轻提示**、**组后总结**、**动作指标**、**安全门禁**、**本地训练记录**。

---

## 2. 空间布局与视口预算（Spatial Layout & Viewport Budget）

应用采用**「日常工作台壳层 + 全屏沉浸运动流」双态空间架构**：日常浏览与配置使用高信息密度（`density = 7~8`）的五区工作台；点击开练后立即隐去导航与检查器，切入专为 2–3 米远距观看优化的沉浸态（支持 `session.ui.fullscreen_on_workout`）。

> **相对 MVP-7 的窗口升级建议**：[app.rs](../crates/raiden-app/src/app.rs) 当前初始窗口为 `1180×820` 且未设最小尺寸限制。V1 建议默认启动分辨率支持 `1920×1080`（或根据显示器可用工作区自适应至最大 `1600×960` / `1920×1080`），并配置 `WindowResizeConstraints { min_width: 1024.0, min_height: 680.0 }`，确保任何窗口缩放都不破坏主操作区可读性。

### 2.1 常驻桌面工作台壳层（Desktop Workbench Shell，density = 7~8）

```text
┌──────────────────────────────────────────────────────────────────────────────────────────┐
│ [Top Context Bar · 44px 固定]                                                            │
│  RAIDEN HEALTH │ 面包屑/当前页标题 │ [⌘/Ctrl+K 命令与搜索]   [角色] [摄像头灯] [静音] [100%离线] [主CTA] │
├──────────────┬───────────────────────────────────────────────────┬───────────────────────┤
│ [Left Rail]  │ [Primary Workspace · flex_grow: 1.0]              │ [Right Inspector]     │
│  216px 展开  │  min_width: 560px · 独立纵向 ScrollArea           │  360px (@1920)        │
│  56px  折叠  │                                                   │  320px (@1280~1599)   │
│              │  · 顶部紧凑筛选/KPI 条（40–56px）                 │  <1280px 转为右侧滑入 │
│  > 首页      │  · 主内容网格（CSS Grid 12列 / 紧凑双栏）         │    覆盖抽屉(340px)    │
│    运动计划  │  · 列表/表格行高 36px，组内距 8px，组间距 12px    │                       │
│    历史回顾  │                                                   │  上下文内容：         │
│    应用设置  │  (绝不产生横向溢出滚动条)                         │  · 首页：参数微调+安全 │
│              │                                                   │  · 计划：3D预览/日编排 │
│ ──────────── │                                                   │  · 历史：逐组下钻+备注 │
│  [?] 快捷键  │                                                   │  · 设置：硬件诊断/缓存 │
│  [◄] 折叠轨  │                                                   │                       │
├──────────────┴───────────────────────────────────────────────────┴───────────────────────┤
│ [Bottom Status & Diagnostic Bar · 28px 固定，Ctrl+J 展开 160px 本机运行日志抽屉]          │
│  存储: 已保存到本机 │ 摄像头: 720p 30FPS │ 推理: 18 FPS │ 语音: 离线VITS │ 角色: 内置CC0  │
└──────────────────────────────────────────────────────────────────────────────────────────┘
```

#### 五大功能区精确尺寸与折叠规则

| 区域 | 角色与承载内容 | `1920×1080` 默认预算 | 最小尺寸 `1024×680` 预算 | 折叠与开关规则 | 溢出与滚动策略 |
| --- | --- | --- | --- | --- | --- |
| **1. 顶部上下文工具栏**<br>`Top Context Bar` | 应用标识、当前页面面包屑、`Ctrl+K` 命令检索触发胶囊、当前示范角色快捷标签、摄像头/语音状态灯、全局静音切换、`100% 离线` 徽标、当前页唯一主 CTA | 高 `44px`（占视口高 `4.1%`），全宽 `100%` | 高 `44px`（占视口高 `6.5%`），`100%` | 不可折叠；`< 1160px` 时角色标签与 `100% 离线` 文案收敛为紧凑图标+短标，主 CTA 永不隐藏 | 单行弹性排布，右侧控制区 `flex_shrink: 0`；面包屑超长使用尾部省略 + Hover Tooltip 显示全名 |
| **2. 左侧精简导航轨**<br>`Left Nav Rail` | 固定 4 个一级入口：**首页**、**运动计划**、**历史回顾**、**应用设置**；底部锚定快捷键速查（`?`）与折叠按钮（`Ctrl+B`） | 展开态宽 `216px`（`11.25%`） | **自动折叠**为 `56px` 图标轨（`5.5%`），Hover/Focus 显示完整中文标签 Tooltip | `>= 1280px` 默认展开（支持 `Ctrl+B` 手动收起至 `56px`）；`< 1280px` 默认收起，手动展开时以覆盖态浮于主区左侧并在失焦/选定后自动回弹 | 固定高度无滚动；项高 `36px`，项间距 `4px`；严禁出现 5 个以上一级入口 |
| **3. 主工作区**<br>`Primary Workspace` | 核心业务内容：今日训练台与节奏概览、运动计划/动作清单网格、历史汇总与趋势+时间轴、应用设置主表单区 | `1920 - 216 - 360 = 1344px`（`70.0%`）；内容区 `max_width: 1280px` 居中左对齐 | `1024 - 56 = 968px`（`94.5%`），保证远超 `min_width: 560px` | 永不折叠；右侧检查器收起后主工作区平滑回填全部剩余宽度 | 唯一主垂直滚动容器（`ScrollArea` + `8px` 极细右侧滚动条）；内部子卡片禁止嵌套第二层垂直滚动（除长列表虚拟滚动容器）；绝对禁止横向滚动 |
| **4. 右侧属性/详情面板**<br>`Right Inspector` | 上下文联动详情：**首页**（快速开练参数微调+常驻安全条）；**运动计划**（选中训练日编辑/动作详情 3D `ViewportNode`）；**历史回顾**（单次逐组 3 项指标+体感+备注）；**设置**（实时摄像头预览/角色缓存预览） | 宽 `360px`（`18.75%`，可配置区间 `320–400px`） | **降级为右侧滑入覆盖抽屉**（宽 `340px`，带 `bg.scrim` 或轻量阴影分隔，主区保持底层可用与 `Esc` 关闭） | `>= 1280px` 默认停靠展开（支持 `Ctrl+]` 折叠至 `0px`）；`< 1280px` 默认隐藏，点击列表项/编辑按钮或按 `Ctrl+]` 滑入覆盖，点击空白/`Esc` 收回 | 面板内独立纵向滚动（顶部标题栏 `40px` 与底部操作栏 `48px` 固定，中部表单/明细滚动） |
| **5. 底部状态与诊断栏**<br>`Bottom Status Bar` | 常驻单行遥测条（本地落盘状态、采集设备与分辨率/FPS、姿态推理 FPS、语音引擎状态、当前角色、快捷键微标）；可展开为本机诊断与运行日志面板 | 常驻高 `28px`（`2.6%`）；展开抽屉高 `160px` | 常驻高 `28px`（`4.1%`）；仅保留核心 3 项（存储/设备/FPS+离线标） | 点击状态条右侧 `^` 或按 `Ctrl+J` 切换日志抽屉；默认收起；日志抽屉为本地诊断信息，非工作区正文 | 常驻条单行不换行；日志抽屉内部固定 200 条环形缓冲并支持纵向滚动与一键复制诊断摘要 |

### 2.2 四档桌面视口断点与响应式策略矩阵

| 视口断点 | 代表硬件场景 | 左侧导航轨 | 主工作区（Grid 列数与内边距） | 右侧详情面板 | 顶部/底部栏调整 |
| --- | --- | --- | --- | --- | --- |
| **`>= 1600px`**<br>默认 `1920×1080` | 桌面显示器 / 客厅大屏 | 展开 `216px` | `1344px` 可用，主区内容 `padding: 16px`，12 列 Grid（双栏 `8:4` 或三等分卡片） | 停靠 `360px` | 完整信息展示，无省略 |
| **`1280px – 1599px`**<br>如 `1440×900` / `1280×720` | 主流笔记本全屏 | 展开 `216px`（`<1360px` 可选自动收起，默认保持 `200px`） | `744–1060px` 可用，`padding: 16px`，双栏或单栏切换阈值为 `900px` | 停靠 `320px` | 顶部命令胶囊宽度由 `280px` 缩为 `220px` |
| **`1180px – 1279px`**<br>兼容 MVP-7 `1180×820` | 窗口化桌面基准 | **默认收起 `56px`** | `1124px` 可用（抽屉未开时），双栏舒适排布 | **默认收起，触发后右侧覆盖抽屉 `340px`** | 顶部角色名保留，状态灯合并文案仅显示圆点+Hover 详述 |
| **`1024px – 1179px`**<br>最小安全尺寸 `1024×680` | 紧凑分屏 / 小笔记本 | **强制图标轨 `56px`** | `968px` 可用，`padding: 12px`，卡片自动从多列收敛为 1–2 列；保证主区不低于 `560px` | **右侧覆盖抽屉 `320px`**，主按钮永不被遮挡 | 底部栏隐藏次要字符（保留存储状态 + 设备/FPS + `100% 离线`），高度仍为 `28px` |

#### 溢出、长文本与无限历史记录策略
1. **无上限历史记录性能防护**：历史时间轴与「运动计划」长列表禁止一次性 Spawn 全部实体；采用**分页窗口 / 虚拟列表（视口内仅渲染可见行 + 上下各 8 行缓冲，单页上限 50 组 `session_group`）**，维持帧耗时 `< 16ms`。
2. **中文断行与截断**：
   - 所有中文段落与说明必须设置 `LineBreak::AnyCharacter`（防止 Bevy 默认空格分词导致英文外文字不换行溢出）。
   - 严禁固定高度裁切多行标题；列表项名称超出单行时允许最多 2 行折行或尾部截断并在 Hover/Focus 呈现完整名称。
   - **数字与单位绑定**：如 `3 组`、`60 秒`、`10 次`、`4 kg`、`30 FPS` 使用不换行空格或同一 `TextSpan` 组合，禁止数字在行尾而单位掉到下一行。

### 2.3 沉浸式运动流与前置门禁布局

#### A. 模块 0：安全门禁与首次设备初检（独立居中聚焦态）
- **安全门禁（`SafetyGate`）**：隐藏侧边栏与检查器，视口中央呈现最大宽 `760px` 的单卡（在 `680px` 高度下可内部滚动防截断），3 条安全边界采用等宽编号 `01 / 02 / 03` + 清晰左对齐文案 + 必选勾选框 + 版本标号（如 `条款 v1`）；确认前主 CTA 保持 `InteractionDisabled`。
- **首次设备初检向导（`M0-3`）**：3 步横向步骤条（`1. 摄像头预览与权限` → `2. 离线语音试听` → `3. 2–3 米站位机位图解`），右上角常驻「稍后跳过（直达首页）」，每步左侧为实时预览/试听控制，右侧为直白排障路径（如 Windows 隐私设置路径指引）。

#### B. 模块 4：沉浸式运动页面（2–3 米远距高对比态）
进入运动流后隐藏左侧导航、右侧检查器与底部诊断栏（受 `ui.fullscreen_on_workout` 控制可自动全屏）：

```text
┌──────────────────────────────────────────────────────────────────────────────────────────┐
│ [Immersion Top Bar · 64px 固定]                                                          │
│  哑铃高脚杯深蹲 · 第 2 / 3 组   [阶段胶囊: 跟练中 / 自动倒数 / 无识别伴练]    [Space 暂停] [Esc 结束] │
├───────────────────────────────────────────────┬──────────────────────────────────────────┤
│ [Primary Visual Canvas · 62% 宽]              │ [Far-Field Telemetry HUD · 38% 宽]       │
│                                               │                                          │
│  · 开场示范: 全3D角色 ViewportNode + 视角切换 │  ┌────────────────────────────────────┐  │
│  · 站位自检: 镜像摄像头帧 + 人形参考框(绿/琥珀)│  │   08 / 10      有效次数              │  │
│  · 跟练中:   实时镜像摄像头帧 (+可选骨架点)    │  │  ████████████████░░░░  组进度 80%    │  │
│  · 无识别:   主视口直接切换为居中 3D 节拍角色  │  └────────────────────────────────────┘  │
│                                               │  [次要信息区 · 中高字号]                 │
│                                               │  · 节奏节拍条 (下放 2s ──► 起身 1s)      │
│                                               │  · 当前动作要点 / 站位锁定 1.5s 进度条   │
│                                               │                                          │
│                                               │  ┌────────────────────────────────────┐  │
│                                               │  │ [3D 伴练小窗 ViewportNode 280×210] │  │
│                                               │  │  渲染<30FPS或推理<15FPS自动关闭    │  │
│                                               │  └────────────────────────────────────┘  │
├───────────────────────────────────────────────┴──────────────────────────────────────────┤
│ [Single Cue / Subtitle Strip · 72px 固定]                                                │
│  跟练态: 仅显示 1 条实时轻提示（如“下放再慢一点，控制住节奏”）   示范态: 同步中文字幕      │
└──────────────────────────────────────────────────────────────────────────────────────────┘
```

- **七阶段流转空间一致性**：
  1. **开场示范（`M4-1~4`）**：主画布为可拖拽旋转/缩放 3D `ViewportNode`；底部为同步中文字幕 + `完整 36s / 精简 12s`、`0.75x 慢速`、`正面 / 前斜 45° / 侧面 / 复位`、`切换角色` 与 `Esc 跳过`。
  2. **站位自检与 3 秒倒数（`M4-5~7`）**：摄像头画布叠加半透明人形参考框（未入框 `status.warning` 琥珀色，8 点就位 `accent.primary` 翡翠色），HUD 显示 `1.5s` 连续稳定进度条；锁定后切换全宽度琥珀/翡翠大字倒数 `3 · 2 · 1` + 「按 `Space` 取消倒数」。
  3. **跟练态（`M4-8~11`）**：HUD 仅保留**大字计数（`112px` 等宽）、组进度条、节拍提示、伴练小窗与底部单条实时轻提示**；`camera.show_debug_metrics` 默认关闭，开启后在顶部栏右下嵌入单行极小等宽指标（不挤压 HUD）。
  4. **无识别伴练模式（`M4-12`）**：摄像头画布位置无缝切换为放大 3D 示范角色节拍演出；顶部显式显示 `status.info` 徽标「未启用姿态评估 · 无识别伴练模式」；计数单位标明「完成次数」；HUD 下方放置大尺寸 `56px` 主按钮「完成本组（`Enter` / `Space`）」。
  5. **组间休息（`M4-13~14`）与动作间休息（`M4-15`）**：左侧为超大休息倒计时环/进度条（`96px` 等宽秒数 + `+15 秒` / `提前开始` / `下一组目标微调` 步进器）；右侧呈现刚结束这一组的**三项组后总结**（含温和建议，非打分）或动作间休息的**下一动作 3D 预告 + 机位提示**。
  6. **结束总结（`M4-16~18`）**：恢复舒适双栏阅读排版，首屏顶部直接显示「已保存到本机」状态胶囊与训练日整体完成情况，下方分动作展示三项趋势（`demo_only` 显式标注不计趋势）、一次点击体感标签（`较轻松 / 刚刚好 / 略吃力`）、短备注输入与「返回首页 / 查看历史回顾」双入口。

---

## 3. Design Tokens（全面适配 Bevy `0.20.1` 渲染能力）

### 3.1 Bevy `0.20.1` UI 渲染能力适配矩阵（Can / Adapt / Don't）

| 视觉/交互特性 | Web / Apple 原生常见做法 | Bevy `0.20.1` 实际能力边界 | 本规范强制适配方案 |
| --- | --- | --- | --- |
| **浮层背景模糊** | `backdrop-filter: blur(20px)` | **不支持**对下方 UI/3D 像素做高斯模糊采样 | **严禁依赖模糊玻璃**；改用 `bg.elevated` 不透明实色阶层 + `1px` 顶边微亮线（`border.hairline_top`）+ 单层轻量 `BoxShadow` |
| **内阴影 / 混合模式** | `box-shadow: inset`、`mix-blend-mode` | `ShadowStyle` 仅支持**外投影**；UI 节点无混合模式属性 | **禁用内阴影**；凹陷质感（如输入框/滑槽）改用比所在平面更暗一档的背景色（`bg.base` 嵌入 `bg.surface`）+ `1px` `border.default` |
| **焦点指示器** | CSS `outline` + `box-shadow` | **原生支持** `bevy_ui::Outline { width, offset, color }`（不参与 Taffy 布局占位，无抖动） | 始终为可聚焦节点附着 `Outline`，非聚焦态设 `Color::NONE`（官方推荐：避免频繁增删组件触发 Archetype 迁移） |
| **交互微动效** | CSS transition `width/height` | 改 `Node` 宽高每帧触发布局重算；`UiTransform` 仅改渲染变换 | **仅允许动画 `UiTransform`（缩放/位移）与 `BackgroundColor`/`BorderColor`**；禁用对 `Node.width/height` 或 `TextFont.font_size` 做逐帧插值 |
| **字号动画 / 缩放** | 连续动画 `font-size` | Bevy 按 `(FontSource, scaled_font_size)` 生成独立字形图集（Atlas），连续变化会导致图集爆炸和卡顿 | **严格使用 8 档离散 `FontSize::Px` Token**；若需按压微缩或倒数脉冲，仅对容器使用 `UiTransform::from_scale` |
| **图标系统** | 内联 SVG / Emoji | 无原生 SVG DOM；Emoji 受系统彩色字体影响且无法用 Token 着色 | **严禁使用 Emoji 作结构图标**；使用预栅格化 `2×` 单色 PNG/SDF 图标集（`Carbon` / `Phosphor Regular` 风格，统一 `1.5px` 描边，加载入 `TextureAtlas` 配合 `ImageNode.color` 随主题着色） |
| **数据图表与日历** | SVG / Canvas 图表库 | 无内置图表组件 | **双路径原生实现**：月历热力网格与分段进度条直接用 `Node` + `Display::Grid`；单一动作 30 次三项趋势折线图由 CPU 离屏抗锯齿栅格化到 `Image` 缓冲（仅筛选变化时重绘 1 次）并通过 `ImageNode` 显示，配合原生 `Node` 数据点碰撞热区与键盘切换 |
| **系统降动效检测** | `@media (prefers-reduced-motion)` | 无跨平台自动媒体查询绑定 | 在「应用设置 → 界面与快捷键」提供显式开关「**减弱界面动效**」（同时控制弹簧弹性退化为 `120ms` 平滑切色/切透明度） |

### 3.2 语义色板（暗色默认 + 亮色可选，含 WCAG 2.1 实测对比度）

> **无障碍修正说明**：现有 [theme.rs](../crates/raiden-app/src/theme.rs) 中 `TEXT_FAINT`（`#687483`）在 `SURFACE`（`#14181E`）上实测对比度仅 `3.74:1`，低于 WCAG AA `4.5:1` 标准；`ACCENT_DARK`（`#3B876A`）配 `BUTTON_TEXT_DARK`（`#08120E`）为 `4.41:1`。本规范分别升级为 `text.tertiary = #8795A8`（`5.85:1`）与 `accent.pressed = #449677`（`5.33:1`），在保持原有暗岩灰 + 翡翠青视觉基因的同时确保全文本达标。

| Token 名称 | 语义用途 | Dark Hex / `Color::srgb`（默认） | Light Hex / `Color::srgb`（可选） | 实测对比度（Dark / Light） |
| --- | --- | --- | --- | --- |
| **`bg.base`** | 窗口最底层画布、凹陷输入框底 | `#0B0E12` (`0.043, 0.055, 0.071`) | `#F3F5F8` (`0.953, 0.961, 0.973`) | — |
| **`bg.surface`** | 侧栏、工作区卡片、顶部/底部栏 | `#14181E` (`0.078, 0.094, 0.118`) | `#FFFFFF` (`1.000, 1.000, 1.000`) | — |
| **`bg.surface_alt`** | 次级面板、斑马纹行、未激活分段槽 | `#1A1F26` (`0.102, 0.122, 0.149`) | `#EAEFF5` (`0.918, 0.937, 0.961`) | — |
| **`bg.elevated`** | 右侧覆盖抽屉、Modal、Popover、Tooltip | `#212730` (`0.129, 0.153, 0.188`) | `#FFFFFF` (`1.000, 1.000, 1.000`) | 靠边框+单层外阴影与 Surface 区分 |
| **`bg.hover`** | 列表项、Secondary 按钮、菜单项悬停 | `#242B36` (`0.141, 0.169, 0.212`) | `#E2E8F0` (`0.886, 0.910, 0.941`) | — |
| **`bg.scrim`** | 模态弹窗与暂停遮罩背板（纯色半透明） | `#06080ACC` (`srgba 0.024,0.031,0.039,0.80`) | `#0F172A73` (`srgba 0.059,0.090,0.165,0.45`) | 保证前景文字独立隔离 |
| **`border.subtle`** | 卡片内部极细分割线、表格行分隔 | `#1F252E` (`0.122, 0.145, 0.180`) | `#E2E8F0` (`0.886, 0.910, 0.941`) | 结构辅助线 |
| **`border.default`** | 面板分界线、卡片外轮廓、按钮描边 | `#2B323B` (`0.169, 0.196, 0.231`) | `#CBD5E1` (`0.796, 0.835, 0.882`) | 结构辅助线 |
| **`border.strong`** | 输入框边框、复选/单选未选边界、滑轨 | `#667387` (`0.400, 0.451, 0.529`) | `#64748B` (`0.392, 0.455, 0.545`) | **`3.70:1`** on Surface / **`4.76:1`** (≥3:1 UI) |
| **`border.hairline_top`** | 浮层/工具栏 `1px` 顶部微亮高光线 | `#323A46` (`0.196, 0.227, 0.275`) | `#FFFFFF` (`1.000, 1.000, 1.000`) | 替代毛玻璃顶边受光 |
| **`text.primary`** | 主标题、核心指标、表单标签、正文 | `#EEF2F6` (`0.933, 0.949, 0.965`) | `#0F172A` (`0.059, 0.090, 0.165`) | **`15.83:1`** / **`17.85:1`** (AAA) |
| **`text.secondary`** | 次级说明、组别描述、表头、非激活 Tab | `#98A4B3` (`0.596, 0.643, 0.702`) | `#475569` (`0.278, 0.333, 0.412`) | **`7.04:1`** / **`7.58:1`** (AAA) |
| **`text.tertiary`** | 辅助时间、单位注解、快捷键微标文字 | `#8795A8` (`0.529, 0.584, 0.659`) | `#5B6778` (`0.357, 0.404, 0.471`) | **`5.85:1`** / **`5.74:1`** (AA+) |
| **`text.disabled`** | 禁用控件文字与占位符提示（非正文） | `#5A6577` (`0.353, 0.396, 0.467`) | `#94A3B8` (`0.580, 0.639, 0.722`) | 故意降对比传达不可交互态 |
| **`text.on_accent`** | Primary 按钮与高饱和强调徽标文字 | `#08120E` (`0.031, 0.071, 0.055`) | `#FFFFFF` (`1.000, 1.000, 1.000`) | **`9.28:1`** / **`5.32:1`** (AA+/AAA) |
| **`accent.primary`** | 主 CTA（开练/保存）、选中态、锁定态 | `#5FC89E` (`0.373, 0.784, 0.620`) | `#127A57` (`0.071, 0.478, 0.341`) | **`8.69:1`** / **`5.32:1`** on Surface |
| **`accent.hover`** | Primary 按钮/高亮控制悬停态 | `#76DAB3` (`0.463, 0.855, 0.702`) | `#0F684A` (`0.059, 0.408, 0.290`) | **`11.29:1`** / **`6.78:1`** (与 `text.on_accent`) |
| **`accent.pressed`** | Primary 按钮按下态 | `#449677` (`0.267, 0.588, 0.467`) | `#0B533B` (`0.043, 0.325, 0.231`) | **`5.33:1`** / **`9.07:1`** (与 `text.on_accent`) |
| **`accent.subtle`** | 选中列表行底色、激活导航背景、轻填充 | `#132B23` (`0.075, 0.169, 0.137`) | `#E6F6EF` (`0.902, 0.965, 0.937`) | 选中行内文字保持 ≥12:1 |
| **`accent.border`** | 选中卡片描边、激活 Tab 指示条 | `#3B8C6D` (`0.231, 0.549, 0.427`) | `#389B78` (`0.220, 0.608, 0.471`) | **`4.37:1`** on Surface |
| **`focus.ring`** | `Outline` 键盘焦点环（`width: 2px, offset: 2px`） | `#7BE0B8` (`0.482, 0.878, 0.722`) | `#0F766E` (`0.059, 0.463, 0.431`) | **`11.19:1`** / **`5.47:1`** on Surface |
| **`status.success`** | 已落盘、站位锁定、`assessed` 徽标、正向变化 | fg `#5FC89E` / bg `#122921` / bd `#2E7258` | fg `#0F6B4C` / bg `#E6F6EF` / bd `#6EC4A1` | **`7.50:1`** / **`5.82:1`** (fg on bg) |
| **`status.warning`** | 安全提醒、等待入框、轻度节奏提醒、休息收尾 | fg `#F5B85F` / bg `#211C14` / bd `#8C662B` | fg `#92400E` / bg `#FEF3C7` / bd `#D97706` | **`9.59:1`** / **`6.37:1`** (fg on bg) |
| **`status.error`** | 摄像头断开/拒权、`.glb` 校验失败、不可恢复中断、Danger 按钮 | fg `#F07C74` / bg `#261618` / bd `#9E4742`<br>(`on_danger`: `#1A0808`) | fg `#B91C1C` / bg `#FEE2E2` / bd `#EF4444`<br>(`on_danger`: `#FFFFFF`) | **`7.25:1`** / **`6.47:1`** (on_danger / bg) |
| **`status.info`** | **无识别伴练模式 (`demo_only`)** 专属标识、版本/中性提示 | fg `#6EB3F7` / bg `#142131` / bd `#36689E` | fg `#1D4ED8` / bg `#DBEAFE` / bd `#60A5FA` | **`7.32:1`** / **`5.49:1`** (fg on bg) |

#### 图表与姿态叠加专用色板（色盲安全 + 冗余形状编码）
- **三项动作指标趋势系列**（绝不跨动作比较，每条系列同时绑定颜色、点型与线型）：
  - **指标 1（幅度/深度类）**：`#5FC89E`（Light `#127A57`），实线 `2px` + 实心圆点 `●`（Contrast `8.69:1` / `5.32:1`）。
  - **指标 2（对齐/内扣/耸肩倾向类）**：`#6EB3F7`（Light `#1D4ED8`），长虚线 `2px` + 空心方框 `■`（Contrast `8.02:1` / `6.70:1`）。
  - **指标 3（节奏控制类）**：`#F5B85F`（Light `#B45309`），点划线 `2px` + 菱形点 `◆`（Contrast `10.10:1` / `5.02:1`）。
- **摄像头姿态叠加层**：
  - 站位参考框：`status.warning`（琥珀虚线，未锁定）→ `accent.primary`（翡翠实线，稳定锁定 1.5s）。
  - 关键点点位：置信度 `>= 0.30` 用 `accent.primary` 实心圆点带 `1px` 深色外圈（避免浅衣着背景吞没）；缺失点位用 `status.error` 空心十字标注（仅设置开启 `show_keypoints` 时渲染）。

### 3.3 字体阶梯与等宽字体规范

#### 字体族回退栈（`crates/raiden-app/src/font.rs` 扩展）
1. **UI 正文无衬线栈（`ui_font()`）**：`Microsoft YaHei UI` → `Microsoft YaHei` → `Noto Sans CJK SC` → `Source Han Sans SC` → `PingFang SC` → `SimHei` → `FontSource::sans_serif()`。
2. **技术/数值等宽栈（`mono_font()`）**：`Cascadia Mono` → `Consolas` → `JetBrains Mono` → `Sarasa Mono SC` → `FontSource::monospace()`（配合 `TextFont.font_features` 启用 `tnum` 与 `zero` 若字库支持），用于确保所有数值、倒计时、路径与徽标在刷新时不发生字符宽度抖动。

#### 强约束等宽字体使用场景（6 类）
1. **运动计数与倒计时**：`08 / 10`、`1.5 s`、`00:54` 休息倒计时、`3 · 2 · 1` 开练倒数。
2. **三项动作指标与步进参数**：`82%`、`2.1s / 1.0s`、`3 组 × 10 次 · 60 秒`、`4 kg`。
3. **日期与时间戳**：`2026-12-09 20:15`、月历日期数字 `01`~`31`。
4. **遥测与诊断栏**：`1280×720 · 30.0 FPS`、推理 `18.4 FPS`、轻提示延迟 `142 ms`。
5. **本地资产与备份信息**：`%APPDATA%\raiden-health\`、`schema_version: 1`、`.corrupt.bak` 文件名。
6. **快捷键键帽（Keycap Badge）**：`Ctrl+K`、`Space`、`Esc`、`Alt+1`。

#### 离散字号阶梯（严格限制为 8 档，防止 Bevy 字形图集内存膨胀）

| Token 名称 | 基准尺寸 (`FontSize::Px`) | 远距大字模式 (`ui.large_text`) | 字重 (`FontWeight`) | 行高倍率 | 典型使用场景 |
| --- | --- | --- | --- | --- | --- |
| **`type.hud_hero`** | `112px` | `128px` | Bold (`700`) | `1.00` | 跟练主计次 `08`、休息大倒计时 `54`（强制等宽） |
| **`type.hud_sub`** | `44px` | `52px` | Semibold (`600`) | `1.10` | 跟练目标 `/ 10`、开练倒数 `3 · 2 · 1`、底部单条实时轻提示 |
| **`type.title_lg`** | `24px` | `28px` | Bold (`700`) | `1.25` | 页面主标题、安全门禁标题、总结页主标题 |
| **`type.title_md`** | `18px` | `21px` | Semibold (`600`) | `1.30` | 卡片主标题、右侧检查器标题、运动顶部栏动作名 |
| **`type.title_sm`** | `15px` | `17px` | Semibold (`600`) | `1.35` | 分组标题、Dialog 标题、表单区块头 |
| **`type.body`** | `14px` | `16px` | Regular (`400`) | `1.50` | 桌面工作台默认正文、列表项标题、按钮标签、表单说明 |
| **`type.caption`** | `13px` | `14px` | Regular (`400`) | `1.45` | 表格列正文、次级描述、时间轴副信息（高于 `12px` 底线） |
| **`type.micro`** | `12px` | `13px` | Medium (`500`) | `1.30` | 状态胶囊、底部遥测条文字、快捷键键帽（`11px–12px` 仅限短标签，不用于长句阅读） |

> **实施纪律**：禁止任何组件在代码中硬编码 `15.5`、`17.0` 等表外字号；开启 `ui.large_text` 时仅切换至上表第 3 列的离散字号，不乘以全局非整数缩放因子以免触发非整数像素抗锯齿模糊或多余图集。

### 3.4 紧凑间距、圆角、海拔与动效刻度

#### 紧凑间距刻度（4px / 8px 基准，工作台 `density = 7~8`）
- `space-1 = 4px`：紧密相关元素内距（图标与文字间距、Keycap 间间距、左侧导航项垂直外距）。
- `space-2 = 8px`：控件内水平/垂直微距、表格单元格纵向间距、表单控件行内间距。
- `space-3 = 12px`：工作台卡片默认内边距（`padding: 12px`~`16px`）、相邻卡片/列表行区块间距。
- `space-4 = 16px`：主工作区页面四周边距（`1024px` 断点降为 `12px`）、分栏列间距（`column_gap`）。
- `space-5 = 20px`：主模块大段隔离、安全门禁内部段落分隔。
- `space-6 = 24px`：模态弹窗内边距、沉浸态 HUD 区块外距。
- **典型工作台控件密度**：标准按钮高 `32px`、紧凑工具栏按钮高 `28px`、列表/表格行高 `36px`（舒适容差 `40px`）、输入框高 `32px`、运动态远距按钮高 `52–56px`（保障紧急状态下大热区可点）。

#### 圆角刻度
- `radius-xs = 4px`：快捷键键帽、紧凑微标、进度条内芯。
- `radius-sm = 6px`：标准工作台按钮、输入框、分段切换器内滑块、菜单项高亮块。
- `radius-md = 8px`：卡片、右侧检查器内分组块、列表选中行容器。
- `radius-lg = 12px`：模态弹窗（Dialog）、命令面板、沉浸态 3D 伴练小窗与 HUD 主卡片。
- `radius-pill = 999px`：状态胶囊（`100% 离线`、`assessed` / `demo_only`）、本周完成圆点。

#### Bevy 原生海拔层级（Level 0 ~ Level 3）

| 层级 | ZIndex 参考 | 背景色 | 描边策略 | 阴影 (`BoxShadow(Vec<ShadowStyle>)`) | 适用对象 |
| --- | --- | --- | --- | --- | --- |
| **Level 0 (Canvas)** | `0` | `bg.base` | 无 | 无 | 窗口底、输入槽凹陷底 |
| **Level 1 (Surface)** | `1` | `bg.surface` / `bg.surface_alt` | 优先靠与底色明度差分区块；仅结构栏/可交互框用 `1px border.default` | 无 | 侧栏、顶部/底部栏、标准卡片、列表容器 |
| **Level 2 (Popover)** | `20` | `bg.elevated` | `1px border.default` + 顶边 `border.hairline_top` | 1 层轻量阴影：`x_offset: 0px, y_offset: 6px, blur_radius: 16px, spread_radius: 0px, color: #00000059` | 下拉菜单、`Popover`、Tooltip、右下角 Toast、非阻塞右侧覆盖抽屉 |
| **Level 3 (Modal)** | `100` | `bg.elevated` | `1px border.strong` + 顶边 `border.hairline_top` | 1 层深层阴影：`x_offset: 0px, y_offset: 16px, blur_radius: 32px, spread_radius: 0px, color: #00000080` + 下层 `bg.scrim` (`ZIndex 90`) | 模态确认弹窗、命令面板（`Ctrl+K`）、暂停浮层、快捷键速查面板 |

#### 物理感与可中断动效刻度（仅驱动 `UiTransform` 与颜色插值）
1. **零延迟按压**：`Pressed` 状态在 `PointerDown` 同一帧立即生效——按钮 `UiTransform::from_scale(Vec2::splat(0.98))` + `BackgroundColor` 立即切至 `pressed` 色（`0ms` 延迟），释放时以临界阻尼回弹。
2. **临界阻尼弹簧参数**（对齐 `apple-design`）：
   - 默认界面切换（抽屉滑入/滑出、Tab 指示条位移、命令面板弹出）：`damping_ratio = 1.0`（无过冲回弹），`response = 0.25s`（展开）/ `0.18s`（收起，退出快于进入约 70%）。
   - 物理手势延续（如 3D 相机轨道拖拽惯性、`ScrollArea` 滚动减速）：`damping_ratio = 0.85`，允许自然平缓减速。
   - **可中断性**：所有动画系统每帧从实体当前的 `UiTransform` 实际呈现值向目标值积分，禁止使用固定时序锁死输入。
3. **空间对称与锚点起源**：右侧抽屉从右滑入即向右侧滑出；下拉 `Popover` 从触发按钮边缘展开并收拢回原处；按钮组弹窗居中微缩弹出（`scale 0.96 -> 1.00`）。
4. **减弱动效降级（`ui.reduced_motion = true`）**：取消位移滑入与缩放动画，改为 `120ms` 背景色/透明度切换；模态框与抽屉直接就位，避免前庭不适。
5. **同帧视听一致**：实时轻提示横幅、`3·2·1` 倒数数字与休息最后 10s/5s 提醒必须在触发 `VoiceCoach` 播报的**同一帧**切换视觉状态。

#### `theme.rs` 结构体映射设计草图（仅类型蓝图，暂不改动实现代码）

```rust
/// 语义主题资源（未来落地于 crates/raiden-app/src/theme.rs，通过 Res<ThemeTokens> 注入系统）
#[derive(Resource, Clone, Copy)]
pub struct ThemeTokens {
    pub bg_base: Color,
    pub bg_surface: Color,
    pub bg_surface_alt: Color,
    pub bg_elevated: Color,
    pub bg_hover: Color,
    pub bg_scrim: Color,
    pub border_subtle: Color,
    pub border_default: Color,
    pub border_strong: Color,
    pub border_hairline_top: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_tertiary: Color,
    pub text_disabled: Color,
    pub text_on_accent: Color,
    pub accent_primary: Color,
    pub accent_hover: Color,
    pub accent_pressed: Color,
    pub accent_subtle: Color,
    pub accent_border: Color,
    pub focus_ring: Color,
    pub status_success: StatusTriplet,
    pub status_warning: StatusTriplet,
    pub status_error: StatusTriplet,
    pub status_info: StatusTriplet,
}

#[derive(Clone, Copy)]
pub struct StatusTriplet {
    pub fg: Color,
    pub bg: Color,
    pub border: Color,
}
```

---

## 4. 核心组件状态全覆盖（Component State Matrix）

### 4.1 交互状态原语与 Bevy 组件映射

| 交互态 | Bevy `0.20.1` 机制 | 通用视觉规则 |
| --- | --- | --- |
| **Default** | 基础组件状态 | 清晰可读边界与对比度；Tooltip 隐藏；`Outline.color = Color::NONE` |
| **Hover** | `Hovered(true)`（`bevy_picking`） | 背景提亮一阶（`bg.hover` 或 `accent.hover`），指针进入 `80ms` 平滑过渡；不改变组件外框占位 |
| **Pressed** | `Pressed` 组件（`PointerDown` 即时插入） | **`0ms` 立即反馈**：背景切至 `pressed` 色 + `UiTransform::from_scale(0.98)`（远距大按钮 `0.97`） |
| **Selected / Active** | `Selected` / `Checked` 组件 | 填充 `accent.subtle` + 左侧 `3px`（列表/侧栏）或底部 `2px`（Tabs）`accent.primary` 指示条 + 语义文字加粗 |
| **Focused (Keyboard)** | `InputFocus` 指向实体（仅键盘导航或文本聚焦可见） | 显式激活 `Outline { width: px(2), offset: px(2), color: focus.ring }`；确保任何粘性顶部/底部栏不遮挡焦点节点 |
| **Disabled** | `InteractionDisabled` 组件 | 文字切换 `text.disabled`，背景去饱和降对比（Dark `#171C22` / Light `#E2E8F0`），忽略 Hover/Pressed/Click，光标维持默认 |
| **Loading** | 自定义 `LoadingState` 组件 | 禁用重复提交（保留空间防 CLS 抖动），图标位替换旋转环形进度/等宽省略号 `处理中…`；>1s 长操作（如导入大容量备份）显示阶段文字 |
| **Empty** | 业务状态空分支 | 禁止空白区域；固定展示 **单色线框图标 + 1 句温和原因说明 + 1 个直接恢复主按钮** |

### 4.2 九大核心控件 7 态详细定义

#### ① 按钮（Button：`Primary` / `Secondary` / `Ghost` / `Danger` / `Icon-only` / `Stepper`）
- **Bevy 选型**：`bevy_ui_widgets::Button` + `Activate` 事件观测器；文本节点设 `Pickable::IGNORE` 防拦截点击。
- **尺寸规格**：工作台常规 `height: 32px`（`padding: 0 12px`）、紧凑工具栏 `28px`、图标按钮 `32×32px`（热区向外扩至最小 `36×36px` 边距）、步进按钮 `32×32px`、运动流 HUD 大按钮 `52px–56px`（最小宽 `160px`）。

| 变体 | Default | Hover | Pressed | Selected / Active | Disabled | Loading | Empty / 特殊 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **Primary** | bg `accent.primary`<br>fg `text.on_accent` | bg `accent.hover` | bg `accent.pressed`<br>scale `0.98` | 同 Pressed 锁定或转为状态标签 | bg `#1B232B` (L `#E2E8F0`)<br>fg `text.disabled` | 保持等宽不收缩；文字前加微旋转指示 + `执行中…`，禁二次点击 | 每屏最多 1 个主 CTA |
| **Secondary** | bg `bg.surface_alt`<br>bd `border.default`<br>fg `text.primary` | bg `bg.hover`<br>bd `border.strong` | bg `border.default`<br>scale `0.98` | bg `accent.subtle`<br>bd `accent.border`<br>fg `accent.primary` | bg `bg.surface`<br>bd `border.subtle`<br>fg `text.disabled` | 左侧显示指示器，Label 切换进行态 | — |
| **Ghost** | bg `TRANSPARENT`<br>fg `text.secondary` | bg `bg.hover`<br>fg `text.primary` | bg `bg.surface_alt`<br>scale `0.98` | bg `accent.subtle`<br>fg `accent.primary` | fg `text.disabled` | 图标替换为旋转指示 | — |
| **Danger** | bg `status.error.bg`<br>bd `status.error.bd`<br>fg `status.error.fg` | bg `#381E21` (L `#FECACA`) | 模态强确认用实心 `status.error.fg` 底 + `on_danger` 字；scale `0.98` | 仅在二次确认后触发 | bg `bg.surface`<br>fg `text.disabled` | `清理中…` / 不可撤销期间禁点 | 必须与 Primary 保持 `>= 16px` 间隔 |
| **Icon-only** | `32×32px` Ghost/Sec<br>强制 `AccessibleLabel` | bg `bg.hover`<br>`400ms` 后显示含快捷键 Tooltip | scale `0.96` | 如静音激活：bg `status.warning.bg` + `status.warning.fg` | fg `text.disabled` | 图标替换加载态 | 无障碍名不可缺省 |

#### ② 列表项、树节点与分组折叠行（List Item / Plan Day Tree / `session_group` Row）
- **Bevy 选型**：`ListBoxPlugin` + `Selectable` / `Selected` + `Checkbox`（批量删除多选态）。
- **尺寸规格**：行高 `36px`（单行紧凑）或 `52px`（历史卡片含动作名+日期+组数/次数+模式徽标）；树缩进每级 `16px`；多选框 `16×16px`（热区 `28×28px`）。
- **状态覆盖**：
  - **Default**：偶数/奇数用 `bg.surface` 底 + `1px border.subtle` 底分隔（不套全边框）。
  - **Hover**：`bg.hover`，右侧滑显快捷操作图标（如编辑备注/跳转重练；键盘 Focus 同样显现，不依赖 Hover 独占）。
  - **Pressed**：`bg.surface_alt` + `scale(0.995)`（避免整行剧烈缩放干扰阅读）。
  - **Selected**：`bg.accent.subtle` + 最左侧 `3px` 垂直 `accent.primary` 指示条；同步激活右侧检查器显示详情。
  - **Disabled**：用于「计划中因动作被砍尾暂不可用」或「仅 1 组无法计算组内趋势」条目，文本降为 `text.disabled` 并附明确说明标签。
  - **Loading**：历史大列表加载/导出重算时呈现 5 行定高骨架占位块（`bg.surface_alt` 纯色条，不用高频闪烁动画）。
  - **Empty State**：列表容器居中占位（如「本周暂无训练会话 · 去首页选择任意动作开始」+ Primary 按钮）。

#### ③ 输入框与数值步进器（Text Input & Clamped Numeric Stepper）
- **Bevy 选型**：`TextInputPlugin`（承载计划名称、哑铃重量备注、单次训练备注、搜索筛选、VITS 路径输入）；数值参数（组数 `1–5`、次数按动作安全范围、休息 `60–90s`）使用**不可自由输入越界的步进器（`- [等宽数值] +`）**。
- **IME 与防误触规则**：
  - 聚焦时由 `TextInputPlugin` 自动启用 `window.ime_enabled = true` 并显示 `Ime::Preedit` 组合下划线。
  - **严禁在 `Preedit` 组合态截获 `Enter` / `Esc`**，避免中文输入法选词或取消拼音时误提交或关闭抽屉。
  - 支持 `Ctrl+V` 粘贴；备注输入框旁提供单点快捷词胶囊（如 `4 kg`、`6 kg`、`感觉稳`），减少移动键鼠输入负担。
- **状态覆盖**：
  - **Default**：bg `bg.base`，`1px border.strong`，右侧清除按钮仅在非空时显现；顶部必有可见标签（不靠 Placeholder 充当 Label）；步进器两侧 `-` / `+` 按钮为 `32×32px` `Secondary` 变体。
  - **Hover**：输入槽边框提亮至 `text.secondary`；步进按钮切换 `bg.hover`。
  - **Pressed**：步进器 `-` / `+` 按钮按压立即反馈 `bg.border.default` + `UiTransform::from_scale(0.96)`（触达上下限如 `1` 或 `5` 组时该侧按钮自动切为 `InteractionDisabled`）。
  - **Selected / Focused**：`border.active` (`accent.primary`) + `Outline 2px focus.ring` + `1px` 竖线闪烁光标（`530ms` 周期，减弱动效模式常亮）；选区文本背景采用 `accent.subtle`。
  - **Error（Inline Validation）**：`1px status.error.fg` 描边 + 输入框正下方紧贴 `12px` 错误原因与修复建议（例如「自定义计划已达 20 个上限，请先删除或复制替换旧计划」），在用户修改至合法后立即清除错误态（`error-clears-on-fix`）。
  - **Disabled / Read-only**：只读路径（如内置模板参数、数据目录路径）用 `bg.surface` + 无边框只读文本 + 「复制/打开文件夹」按钮，明确区别于可编辑的 `InteractionDisabled`。
  - **Loading / Empty**：搜索框无输入时显示「搜索动作、计划或备注… (`Ctrl+K`)」(`text.tertiary`)；提交校验中（如验证外部 `.glb` 或备份 JSON）禁用输入并显示进度指示。

#### ④ 下拉菜单 / 分段切换器 / 开关与滑块（Select / Segmented Control / Toggle / Slider）
- **Bevy 选型**：`MenuPlugin` + `PopoverPlugin`（摄像头列表、CSV/JSON 导出菜单）、`RadioGroupPlugin`（时间范围 `近 7 天 / 近 30 天 / 近 90 天 / 全部`、示范模式三选一、体感 `较轻松 / 刚刚好 / 略吃力`）、`CheckboxPlugin`（开关/复选）、`SliderPlugin`（语音音量 `0–100%`）。
- **状态覆盖**：
  - **Default**：开关轨道未选中为 `bg.base` + `1px border.strong`；下拉触发框右侧固定向下三角标；滑块轨道高 `4px` (`bg.surface_alt`) + 圆角滑柄 `14×14px`。
  - **Hover**：触发框与开关边框提亮至 `text.secondary`；下拉菜单项切 `bg.hover`；滑柄放大至 `16×16px`（仅 `UiTransform` 缩放）。
  - **Pressed**：`0ms` 反馈——菜单项 `bg.surface_alt`、滑块拖拽期间滑柄与已填充条 **`0ms` 1:1 实时跟手** 并同步刷新右侧等宽百分比数字。
  - **Selected / Checked**：开关开启为 `accent.primary` 底 + `text.on_accent` 圆钮；分段切换器选中的胶囊底为 `bg.elevated` + `1px border.default`（或 `accent.subtle` + `accent.border`），文字 `text.primary` 加粗；下拉已选项左侧固定对勾图标。
  - **Disabled**：降对比至 `text.disabled` 并置 `InteractionDisabled`（如「未开启跟练时禁用伴练小窗开关」或「无识别模式下禁用姿态骨架叠加开关」）。
  - **Loading**：如「本机摄像头列表」枚举期间下拉触发框与菜单第一行显示旋转指示 +「正在检测摄像头设备…」，避免空白闪烁。
  - **Empty State**：无任何可用摄像头时展开下拉不显示空白框，直接显示不可选引导项「未检测到可用摄像头 · 查看无识别伴练说明」。

#### ⑤ 标签页（Tabs：二级 Tab 与设置分组导航）
- **Bevy 选型**：`TabPlugin`，支持 `←` / `→`（水平 Tab）或 `↑` / `↓`（垂直分组 Tab）切换。
- **状态覆盖**：
  - **Default**：透明底 + `text.secondary`。
  - **Hover**：`text.primary` + `bg.hover` 轻底。
  - **Pressed**：`bg.surface_alt` + `scale(0.99)`。
  - **Selected**：`text.primary` Semibold + 水平 Tab 底部 `2px accent.primary` 横条（或垂直设置分组左侧 `3px` 竖条）。
  - **Disabled**：若对应子功能暂不可用，显式保留条目并置灰 (`text.disabled`) + Hover Tooltip 说明原因，不凭空隐藏导致用户迷失（`empty-nav-state`）。
  - **Loading / Empty（标签页内容区）**：切换 Tab 若需异步枚举设备或重建历史切片，内容区立即呈现定高骨架行，不阻塞 Tab 本身再次切换；标签内容为空时展示标准空状态卡（图标 + 说明 + 主动作）。

#### ⑥ 模态弹窗、二次确认与暂停浮层（Modal Dialog & Overlays）
- **Bevy 选型**：`ModalDialogPlugin` + `bg.scrim`（`GlobalZIndex(90)`）+ 弹窗主体（`GlobalZIndex(100)`）。
- **焦点与行为约束**：
  - 打开时立即把 `InputFocus` 移入弹窗首个焦点（破坏性删除默认聚焦「取消」防误按 `Enter`），`Tab` / `Shift+Tab` 严格限制在弹窗内循环，关闭后把焦点精准归还给原触发按钮。
  - **安全门禁与沉浸暂停区别**：普通确认弹窗与命令面板按 `Esc` 关闭；**安全门禁**未勾选确认前禁止关闭进首页；**跟练暂停浮层**（由 `Space` 触发）内提供大号「继续训练 (`Space`)」「重做本组」「结束本轮 (`Esc`)」，避免普通点击意外退出训练。
- **状态覆盖**：
  - **Default**：居中 `440–520px` 宽（`bg.elevated` + `Level 3` 阴影 + `bg.scrim`）。
  - **Hover / Pressed / Selected**：弹窗内操作按钮、单选列表与关闭 `×` 遵循 §4.2 ①/② 标准态反馈。
  - **Disabled**：安全门禁未勾选前、危险操作未勾选确认或备份校验失败时禁用「确认执行」按钮。
  - **Loading**：导入替换式备份或清空历史写盘期间锁定关闭并显示进度指示，防重入损坏文件。
  - **Empty / Error**：命令面板（`Ctrl+K`）搜索无结果时展示「未找到匹配的动作、计划或设置」空状态；备份校验失败直接在弹窗中部用 `status.error` 框列出具体 JSON/版本报错并保持原数据完整未动。

#### ⑦ 工作台 Toast vs 运动态实时轻提示横幅（严格双轨隔离）

| 维度 | 工作台轻量 Toast（右下角） | 沉浸运动态 **实时轻提示**（底部居中横幅） |
| --- | --- | --- |
| **适用场景** | 偏好已保存到本机、历史导出成功、切换示范角色成功/自动回退、计划上限提示 | 跟练中的姿态与节奏温和引导（如「下放再慢一点」「膝盖尽量朝向脚尖方向」） |
| **仲裁来源** | UI 本地通知队列 | **`raiden-cue::LiveCueArbitrator`**（唯一仲裁，绝不绕过） |
| **同屏与冷却** | 最多堆叠 **2** 条，新消息压入顶部，默认 `3.5s` 自动退出（错误类驻留直至手动关闭） | **同屏严格 ≤ 1 条**、每完成周期 ≤ 1 条、相邻提示冷却 `>= 5s`、单条显示 `4s` |
| **视觉与语义** | 宽 `300–360px`、`bg.elevated` + `1px` 状态边框 + 左侧 `3px` 状态色条 + 关闭 `×`；**不抢夺键盘焦点** | 全宽横幅（`max_width: 960px, height: 72px`）、大字 `32–44px`、高对比状态色底 + 左侧大号方向图标；**同帧联动 `VoiceCoach`**（静音时照常显示文字，不攒提示） |
| **完整交互态** | **Default**：`Level 2` 浮层态；**Hover**：悬停暂停 `3.5s` 自动倒计时；**Pressed/Selected**：点击 `×` 或动作链接（如「打开目录」）立即触发并关闭；**Disabled/Suppressed**：进入沉浸运动流自动隐藏工作台 Toast；**Loading**：长任务如导出中展示旋转指示并持续显示直至结果；**Empty**：无通知时不占位 | **Default/Active**：仅当仲裁输出 `Show` 时显现；**Hover/Pressed**：无指针交互（远距只读）；**Disabled/Muted**：静音时仍显示文字但抑制语音；**Empty**：无问题或冷却期完全隐藏横幅，仅保留安静占位高度防页面跳动 |

#### ⑧ 数据卡片、月历热力点与单一动作趋势图（Data Viz & Per-Exercise Trends）
- **严禁跨动作比较与打分**：每个动作独立呈现 3 项由 `ExerciseSpec` 定义的指标；窗口固定为该动作最近 **30 次** `assessed` 记录；`demo_only` 记录在时间轴和汇总计数中带有独立蓝色徽标「未启用姿态评估」，且明确排除出质量趋势计算。
- **状态覆盖**：
  - **Default**：每个指标卡片展示：指标名 + 方向指示（`↑ 越高越好` / `↓ 越低越好`）+ 等宽当前均值 + 趋势胶囊（`变好` / `基本稳定` / `略有回落` / `数据还少`，采用「较旧一半 vs 较新一半 `>= 5` 个百分点」纯函数口径，绝不显示及格红线）。
  - **Hover / Focus**：鼠标悬停或键盘方向键移动至折线节点时，顶部高亮单点数值、日期、`组数×次数` 与体感标签（Keyboard focusable）。
  - **Selected**：点击月历有训练记录的日期圆点，当日外框切为 `accent.primary` 实框并同步过滤左侧时间轴；再次点击取消日期过滤。
  - **Disabled / Insufficient Data**：`assessed < 2` 次（或组内仅有 1 组）时，图表区不画空坐标系，而是直接渲染「数据还少（至少需要 2 次启用姿态评估的训练记录）」。
  - **Loading / Error**：数据重建时展示骨架占位；若历史文件有单条损坏被丢弃（`dropped > 0`），顶部给出 `status.warning` 可折叠条「已跳过 N 条损坏记录并保留 `.corrupt.bak`」。

#### ⑨ 空状态与系统级离线降级态（Empty & Fault Recovery）
- **无摄像头 / 拒绝权限 / 运行中断连**：在设备初检、站位自检与设置页直接给出明确的中文原因 + 「打开 Windows 摄像头隐私设置」直达按钮 + 「重新检测」按钮 + 「**切换无识别伴练模式**」入口（`status.info` 明确标注不写入姿态质量指标）。
- **离线 TTS 降级**：`sherpa-onnx` VITS 模型缺失时自动回退系统中文语音并在状态栏轻提示；系统也无中文语音包时进入纯文字模式，所有按钮正常可用、绝不阻塞训练。
- **外部 `.glb` 异常回退**：文件 `> 64 MB`、非 GLB 2.0 或缺失必需骨骼（`Hips`/`Spine`/左右大腿小腿；兼容 Mixamo、Blender、Rigify `DEF-` 与 MMD 日文命名）时，在界面显示具体缺失骨骼/原因并自动切回内置 CC0 角色。

---

## 5. 键盘优先交互与快捷键体系（Keyboard-First Interaction）

### 5.1 四层焦点与作用域仲裁模型

为兼顾桌面高效率键盘操控与运动场景下的绝对安全，按键事件按以下从高到低的 4 层栈裁决（高优先级层拦截后不再向下冒泡）：

1. **Layer 4 — 文本编辑与 IME 组合态**：当 `InputFocus` 位于任意 `TextInput`（且或 `Ime::Preedit` 激活）时，**全部单字母、空格、`+`/`-`、`?` 工作台快捷键自动静音**，仅保留 `Ctrl+S`（保存备注/计划）、`Ctrl+Z/Y`（撤销/重做）与非组合态下的 `Esc`（退出编辑聚焦）。
2. **Layer 3 — 沉浸运动态安全急停层**：进入 `Demonstration` / `StationCheck` / `Countdown` / `Workout` / `DemoOnly` / `Rest` / `InterExerciseRest` 时，**禁用所有 `Ctrl+1..4`、`Ctrl+K` 页面切换快捷键**，防止跟练中误操作跳离训练；严格保持 [workout.rs](../crates/raiden-app/src/workout.rs) 的安全不变量：**同帧触发时 `Esc` 优先于 `Space`**。
3. **Layer 2 — 模态弹窗与命令面板栈（LIFO）**：命令面板（`Ctrl+K`）、确认弹窗、快捷键速查面板（`?`）或右侧覆盖抽屉打开时，截获 `Tab` 焦点环、`↑↓` 列表选框与 `Esc` 关闭。
4. **Layer 1 — 常驻工作台全局层**：无模态遮罩且无文本聚焦时响应全局导航、面板折叠与快速动作。

### 5.2 核心快捷键总表

#### A. 全局与桌面工作台（Shell Workbench）

| 快捷键 | 作用域 | 行为定义 | 冲突 / 边界约束 |
| --- | --- | --- | --- |
| **`Ctrl + K`** | 工作台全局 | 打开/关闭**命令面板**（模糊匹配跳转 4 大页面、直达 5 个动作详情、启用计划或一键「快速开练」） | 运动流期间禁用 |
| **`Ctrl + 1` ~ `Ctrl + 4`** | 工作台全局 | 切换一级页面：`1` 首页、`2` 运动计划（+动作清单）、`3` 历史回顾、`4` 应用设置 | 运动流期间禁用 |
| **`Ctrl + B`** | 工作台全局 | 展开 / 折叠左侧精简导航轨（`216px` ↔ `56px`） | `< 1280px` 时以覆盖态展开/收起 |
| **`Ctrl + ]`** | 工作台全局 | 展开 / 折叠右侧属性与详情检查器 | `< 1280px` 时弹出/关闭覆盖抽屉 |
| **`Ctrl + J`** | 工作台全局 | 展开 / 收起底部本机诊断与日志抽屉 | 默认收起 |
| **`Ctrl + S`** | 计划编辑 / 历史备注 / 设置 | 立即触发手动保存校验（应用设置即时原子写，计划编辑器提供显式保存反馈） | 若正处 `Preedit` 先等待上屏 |
| **`Ctrl + Z` / `Ctrl + Shift + Z` (`Ctrl + Y`)** | 计划编排 / 历史备注 / 表单 | 撤销 / 重做（支持计划训练日顺序与动作参数编辑、文本输入；**不支持撤销已确认的「清空历史 / 恢复出厂」**） | 仅针对可逆本地编辑 |
| **`Ctrl + M`** | 全局（含运动中） | 一键切换**全局静音**（立即调用 `VoiceCoach::stop` 停声，不阻塞轻提示文字） | 任何页面随时生效 |
| **`F11` / `Alt + Enter`** | 全局 | 切换窗口 / 全屏模式（同步更新 `session.ui.fullscreen`） | 全屏下顶部保留可退出线索 |
| **`?` / `Ctrl + /`** | 工作台全局 | 打开 / 关闭「键盘快捷键速查」只读弹窗 | `TextInput` 聚焦时让位字符输入 |
| **`Tab` / `Shift + Tab`** | 所有界面 | 按视觉阅读顺序移动 `InputFocus` 并显示 `Outline` | 模态框内自动闭环循环 |
| **`↑ ↓ ← →` / `Home` / `End`** | 列表、日历、Tab、滑块 | 移动选中行 / 日历格子 / 切换标签 / 微调音量滑块 | 不触发外层滚动跳跃 |
| **`Enter`** | 列表行 / 按钮 / 命令面板 | 激活聚焦按钮、在计划/历史列表打开右侧详情、在命令面板执行选中指令 | 非文本编辑时生效 |
| **`Esc`** | 弹窗 / 抽屉 / 搜索 | 按 LIFO 顺序关闭最顶层命令面板 → 模态弹窗 → 右侧覆盖抽屉 → 清除焦点返回主区 | — |

#### B. 沉浸式运动流（Immersive Workout Flow — 安全与远距优先）

| 快捷键 | 阶段 | 行为定义 | 安全不变量与说明 |
| --- | --- | --- | --- |
| **`Space`** | 开场示范 | 播放 / 暂停 3D 示范演练与讲解语音 | 暂停同步冻结当前句讲解 |
| **`1` / `2` / `3` / `R` / `S`** | 开场示范 & 3D 详情 | `1` 正面视角、`2` 前斜 45°、`3` 侧面视角、`R` 视角复位、`S` 切换 `0.75x` 慢速分解 | 仅单动作 3D 视角激活时有效 |
| **`Space`** | 站位 3 秒自动倒数 | **立即取消自动倒数并退回站位自检**（需重新累计 1.5s 锁定） | 远距/误触安全退回口 |
| **`Space`** | 跟练中 / 组间休息 / 暂停浮层 | 映射至 **`Interrupt::Pause`**：冻结计次、停 `RestTimer`、停语音；暂停态再按 `Space` 恢复 | 恢复时调用 `interrupt()` 丢弃半程不补算 |
| **`Enter`** | 无识别伴练模式 (`demo_only`) | 确认「完成本组」并立即进入组间休息 | 仅在 `demo_only` 模式激活 |
| **`+` / `-`**（或 `]` / `[`） | 组间休息 / 动作间休息 | `+15 秒` 延长休息 / 微调下一组目标有效次数（聚焦次数控件时） | 按 `RestTimer` 规则叠加且不改组数 |
| **`Enter`** | 组间休息 / 动作间休息 | 提前结束当前休息，立即进入下一组站位自检 / 下一动作开场示范 | — |
| **`Esc`** | 开场示范 | **立即跳过示范**并中止语音讲解，进入站位自检 | 仅跳过当前示范，不直接退出训练 |
| **`Esc`** | 站位 / 跟练 / 伴练 / 休息 / 过渡 | **统一急停出口（`Interrupt::End`）**：立即停计次、停计时、停语音；已完成 `>=1` 组写入磁盘并入总结页，0 组直接回首页/计划页 | **优先级最高，同帧胜过 `Space`** |

### 5.3 快捷键提示（Tooltip & Keycap Badge）视觉与展示规范

1. **键帽徽标（Keycap Badge）视觉规范**：
   - 字体：`mono_font()`，`11px`~`12px`（`type.micro`），`text.tertiary`（Dark `#8795A8` / Light `#5B6778`）。
   - 容器：`height: 20px`，`padding: 0 6px`，`bg.surface_alt` 底 + `1px border.default` 描边 + `radius-xs (4px)`。
   - 组合键用 `+` 连接置于同一键帽内（如 `Ctrl+K`），或在相邻键间留 `4px` 间距（`Ctrl` `+` `K`）。
2. **4 类放置位置规范**：
   - **① 工具栏与主按钮右侧 / 悬停 Tooltip**：主工作台按钮内不堆砌键帽（保持干净），仅在全局关键入口（顶部命令搜索框右侧常驻 `Ctrl+K` 键帽）直接内嵌；其余动作按钮在鼠标悬停 **`400ms`** 或键盘 `InputFocus` 停留时，于按钮上方/下方弹出 `Level 2` Tooltip（`操作名 + 右侧 Keycap`，如 `全局静音  Ctrl+M`）。
   - **② 下拉菜单与命令面板项右对齐**：`Menu` / `Ctrl+K` 面板的每一行左侧显示图标 + 中文操作名，最右侧统一右对齐展示等宽键帽。
   - **③ 折叠栏微标**：左侧导航收起为 `56px` 图标轨时，悬停展开的 Tooltip 同步标出页面直达键（如 `历史回顾  Ctrl+3`）；检查器与底部日志栏标题旁标注 `Ctrl+]` / `Ctrl+J`。
   - **④ 沉浸运动态远距提示**：顶部安全栏的两个核心控制钮（「暂停」「结束」）旁永久固定高对比大号键帽（`13px` 等宽 + 加粗白底/深底胶囊：`Space`、`Esc`），确保站在 2–3 米开外也能一眼看清如何安全暂停或结束。

---

## 6. 核心页面蓝图与 PRD 映射

| 页面 / 流程 | 对应 PRD 编号 | 布局形态 | 核心区块构成与右键/检查器职责 |
| --- | --- | --- | --- |
| **安全门禁 & 设备初检** | `M0-1`~`M0-3` | 居中单卡 / 3 步向导 | 3 条非医疗声明 + 条款版本复签；设备初检支持一键跳过、实时摄像头画面+权限指引、VoiceCoach 试听与 2–3m 机位图解 |
| **首页（今日训练台）** | `M1-1`~`M1-6` | 工作台壳层（主区双行 + 右侧参数检查器） | **主区上**：双态主卡片（「今日训练 · 第 X 训练日」清单与一键开练，或无计划/休息日「快速开练」选动作）；**主区下**：本周 7 天柔和圆点节奏卡（分离统计有效次数与完成次数）+ 最近一次练习动作三项摘要卡（「查看完整回顾 →」）；**右侧检查器**：组数/次数/休息微调步进器 + 实时预估耗时 + 常驻安全提醒条 |
| **运动计划 & 动作清单** | `M2-1`~`M2-7` | 工作台壳层 + 二级 `TabPlugin` | **Tab 1 我的计划**：顶部当前计划进度条（`已完成 X / Y 个训练日`）+ 暂停/设为今日休息日/重置；下方模板库（3 套内置）与自定义列表（上限 20）；**Tab 2 动作清单**：V1.0 五动作紧凑卡片网格（标注肌群、器械、推荐机位、累计完成次数）；**右侧检查器**：编辑当前训练日动作序列，或打开 **3D 动作详情**（左半区 3D `ViewportNode` 支持旋转/缩放/`0.75x`/三预设视角，右半区文字要点、推荐站位与**显式标注 V1.0 不评估项目**） |
| **历史回顾** | `M3-1`~`M3-6` | 工作台壳层（3 段主区 + 右侧单次下钻检查器） | **顶部条**：时间筛选（`近 7 天/30 天/90 天/全部`）+ 动作筛选 + 批量多选删除 + 导出 `CSV/JSON`；**主区上**：汇总 KPI 看板（独立展示计划日进度，不混入组完成率）+ 月历热力点视图（点击日期联动过滤）；**主区中**：选定单一动作后呈现最近 30 次三项指标折线图 + 温和趋势结论（`demo_only` 不进入图表）；**主区下**：时间轴列表（同 `session_group` 默认折叠为组）；**右侧检查器**：单次逐组 3 项指标明细、体感标签修改与个人备注编辑 |
| **沉浸式运动流** | `M4-1`~`M4-18` | 全屏/无侧栏沉浸态 | 完整承接 **开场示范 → 站位自检(1.5s+3s倒数) → 跟练 / 无识别伴练 → 组间休息(含上组三项总结) → 动作间过渡(90s+下个动作预告) → 结束总结(写盘状态+体感+备注+计划联动)** 全部 7 个状态 |
| **应用设置** | `M5-1`~`M5-7` | 工作台壳层（左侧二级分组导航 + 中部表单 + 右侧实时诊断/缓存预览） | 7 分组：`训练偏好`、`示范角色`（`.glb` 校验/缓存管理/恢复 CC0 默认）、`摄像头与画面`（`nokhwa` 设备下拉/实时预览/调试指标开关）、`语音教练`（引擎状态/分项开关/试听/VITS 目录）、`界面与快捷键`（主题 Dark/Light、全屏、远距大字、减弱动效、只读速查）、`数据与隐私`（打开数据目录、单 JSON 导出、替换式校验导入、清空历史/恢复出厂二次确认）、`安全与关于`（条款只读回看与 `assets/LICENSE.md` 许可） |

---

## 7. 无障碍、核显性能预算与实现前验证清单

### 7.1 核显性能与渲染保护规则（对齐 PRD §4）
1. **帧率门限与自动降级**：3D 示范与伴练渲染目标 `>= 30 FPS`，姿态推理 `>= 15 FPS`（容量 1 的最新帧槽背压）。跟练期间若 3D 伴练小窗连续 **3 秒**导致渲染 `< 30 FPS` 或推理 `< 15 FPS`，系统自动关闭该 `ViewportNode` 伴练小窗并仅发出 **1 次** `status.info` 轻提示，优先保全姿态推理与 `< 500 ms` 实时轻提示端到端延迟。
2. **零每帧堆分配原则**：UI 树状态刷新仅通过 Marker Query 改写 `BackgroundColor`、`BorderColor`、`Outline.color`、`UiTransform` 与 `Text` 内容；避免每帧大量 `despawn/spawn` UI 实体。
3. **Font Atlas 约束**：严禁对 `TextFont.font_size` 做动画插值，严格使用 §3.3 定义的 8 档离散 `FontSize::Px`。

### 7.2 实现前交付检查清单（Pre-Implementation Checklist）
- [ ] **领域词检**：界面所有可见文本通过自动化词汇检查（无 `打分`、`错误`、`不达标`、`课程`、`盲练` 等禁忌词）。
- [ ] **对比度复核**：Dark（及 Light 可选主题）所有正文及 `text.tertiary` 达到 `>= 4.5:1`，UI 边界 `border.strong >= 3.0:1`，图表与状态不单靠颜色编码。
- [ ] **视口压测**：在 `1920×1080`、`1280×720`、`1180×820` 与最小安全尺寸 `1024×680` 下实机核验：无横向滚动条、无中文截断重叠、主 CTA 永不被抽屉或状态栏遮挡。
- [ ] **键盘与安全急停闭环**：全程仅用键盘可走完「首页 → 计划/设置 → 弹窗确认 → 运动流 → `Space` 暂停 / `Esc` 急停 → 总结备注」；中文 IME 组合态下 `Enter` / `Esc` 不误触外层表单提交或弹窗关闭。
- [ ] **能力边界声明**：本文档为纯 UI/UX 设计规格说明书，**尚未进入 Rust/Bevy 业务代码编写，亦未进行真实桌面窗口渲染截图与交互走查验收**；后续实现切片时应配合真实窗口截图逐项验证。
