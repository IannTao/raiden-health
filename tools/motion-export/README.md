# tools/motion-export — 本机高阶离线动作导出桥接

本目录提供把本机离线 3D 动作提取工具的输出转换成 `raiden-health` 标准 `.rmotion` 动作文件（`schema_version: 1`）的轻量转换脚本与说明。App 本体不依赖 Python、不联网、不捆绑任何模型权重；转换脚本只在“准备动作文件”这一步由用户在本机手动运行。

## 合规红线与上游许可边界

- **GVHMR**：上游采用 **PRL v1.0** 许可，适用范围包含个人 / 健康健身用途边界。如需商业或再分发场景，请先自行阅读并遵守上游完整许可条款。本仓库不包含 GVHMR 代码、权重或推理环境。
- **SMPL / SMPL-X**：`.pkl` 模型文件属于 **MPI 注册受限资产**，用户必须自行向官方申请与下载。**严禁随本仓库或任何 PR 分发 SMPL/SMPL-X `.pkl`、GVHMR 权重、第三方视频、第三方模型或 Python 虚拟环境。**
- 本目录只包含纯文本转换脚本、纯数学合成输入生成器与测试；`.gitignore` 已忽略 `/local-assets/` 与原始视频，仍请把本机虚拟环境与下载的权重放在仓库之外（例如 `%LOCALAPPDATA%` 或独立的个人目录）。
- 转换脚本不会读取、修改或生成 SMPL 身体模型，只处理用户自己导出的 24 关节旋转 / 平移序列或 3D 关节点序列。

## 快速开始

环境要求：

- Python 3.9+（模式 B 的 JSON、模式 A 的 JSON 规范化只用标准库；读取 `.npz` 时才需要可选安装 `numpy`）。
- Rust 工具链（仅模式 A 需要，用仓库自带 `raiden-motion-cli` 完成求解，保证与 App 数学完全一致）。

先在仓库根目录构建轻量 CLI：

```powershell
cargo build -p raiden-motion --bin raiden-motion-cli
```

所有命令都用 `python` 执行（如果机器上只有 `python3` / `py`，替换命令名即可）。

### 模式 A：3D 关节点 JSON（COCO-17 / H36M-17）

适用于 RTMPose3D-WholeBody、MotionBERT 等本机推理工具导出的 3D 关节点序列。脚本负责：

1. 读取原始 JSON，兼容顶层 `format/layout` 与 `frames/poses/keypoints` 别名；
2. 每个点支持 `[x, y, z]`、`[x, y, z, score]` 或 `{x, y, z, score}`；COCO-WholeBody 133 点会取前 17 个身体点；
3. 自动规范为 COCO-17 或 H36M-17，连同时间戳、置信度、可选脚趾点写入临时 JSON；
4. 调用 `raiden-motion-cli solve`，执行与 App 相同的置信度门控、短遮挡插值、One-Euro 滤波、单周期切分、规范 17 骨求解、首尾循环混合与 `KinematicTemplate` 提取。

输入示例（COCO-17，坐标单位米，`+X` 为角色左侧、`+Y` 向上、`+Z` 为前方）：

```json
{
  "format": "coco17",
  "fps": 30.0,
  "frames": [
    {
      "timestamp": 0.0,
      "positions": [[0.0, 1.7, 0.0], "... 共 17 个 [x, y, z]"],
      "confidences": [0.99, "... 共 17 个 0..1"],
      "toes": [[0.1, 0.1, 0.16], [-0.1, 0.1, 0.16]]
    }
  ],
  "metadata": {"source_tool": "rtmpose3d-wholebody"},
  "options": {
    "crop": {"start_frame": 0, "end_frame": 300},
    "cycle": {"start_frame": 0, "end_frame": 90}
  }
}
```

`layout` 可写 `coco17` / `h36m17`，也可用 `--layout` 强制指定。`options.crop` / `options.cycle` 可省略（省略时自动切分单周期）；`python ... keypoints --cycle 0:90` 可显式指定单周期，`--metadata KEY=VALUE` 可附加元数据。

转换命令：

```powershell
python tools/motion-export/rmotion_convert.py keypoints `
  --input "D:\my-work\coco17_export.json" `
  --output "D:\my-work\my_move.rmotion" `
  --layout coco17 `
  --cli "target\debug\raiden-motion-cli.exe"
```

`--cli` 省略时会依次尝试环境变量 `RAIDEN_MOTION_CLI`、`target/debug` / `target/release` 中的可执行文件，最后回退到 `cargo run -p raiden-motion --bin raiden-motion-cli`。

### 模式 B：GVHMR / SMPL 24 关节旋转（JSON / NPZ）

适用于 GVHMR 等输出 SMPL 24 关节全局/局部旋转的工具。脚本完成：

1. 读取 24 关节旋转（四元数 `[x, y, z, w]`、轴角 `[x, y, z]`、行主序旋转矩阵 3×3 或对象字段）；
2. 把 SMPL 24 关节映射为 `raiden-health` 17 块核心骨局部四元数；
3. 由 `transl`（或缺失时由腿部正向运动学）计算 `hip_drop` 与 `root_xz`；
4. 对首尾做对称 slerp 循环混合，提取 65 点归一化相位 `KinematicTemplate`，输出合法的 `schema_version: 1` `.rmotion`（零 NaN/Inf，首尾接缝理论上为 0°）。

支持的输入形式：

**1) 通用逐帧 JSON**（`--rotation-space local|global`，默认 `auto` 读取 `rotation_space` 或按 `local`）：

```json
{
  "fps": 30.0,
  "rotation_space": "local",
  "frames": [
    {
      "rotations": [[0.0, 0.0, 0.0, 1.0], "... 共 24 个四元数或矩阵"],
      "transl": [0.0, 0.88, 0.0]
    }
  ],
  "metadata": {"source_tool": "my-local-export"}
}
```

也接受顶层 `"rotations": [[...24 个旋转...], ...]` / `"joint_rotations"` 并配合逐帧 `"transl"`。

**2) GVHMR / SMPL 参数 JSON 或 NPZ**：

```json
{
  "fps": 30.0,
  "global_orient": [[[1, 0, 0], [0, 1, 0], [0, 0, 1]]],
  "body_pose": [[0.0, 0.0, 0.0, "... 23 关节轴角，共 69 个数值或矩阵/四元数嵌套"]],
  "transl": [[0.0, 0.88, 0.0]],
  "metadata": {"source_tool": "gvhmer"}
}
```

NPZ 对应键为 `global_orient`、`body_pose`、`transl`，可选 `fps` / `frame_rate`（缺省按 30 fps，可用 `--fps` 覆盖）。`body_pose` 支持以下形状：

- 平铺轴角：69（关节 1–23）、63（兼容部分 GVHMR 导出的 21 关节：关节 1–21）、72（24 关节）；
- 逐关节轴角 / 四元数 / 3×3 矩阵：23 或 21 个条目，或包含根关节的 24 个条目。

SMPL 24 关节到 17 核心骨的映射：

| 17 核心骨 | SMPL 局部来源关节（按顺序相乘） | SMPL 全局来源关节 |
| --- | --- | --- |
| `Hips` | 0 Pelvis | 0 |
| `Spine` | 3 Spine1 | 3 |
| `Chest` | 6 Spine2 × 9 Spine3 | 9 |
| `Neck` | 12 Neck | 12 |
| `Head` | 15 Head | 15 |
| `LeftUpperArm` | 13 L_Collar × 16 L_Shoulder | 16 |
| `LeftForeArm` / `LeftHand` | 18 L_Elbow / 20 L_Wrist | 18 / 20 |
| `RightUpperArm` | 14 R_Collar × 17 R_Shoulder | 17 |
| `RightForeArm` / `RightHand` | 19 R_Elbow / 21 R_Wrist | 19 / 21 |
| `LeftThigh` / `LeftShin` / `LeftFoot` | 1 L_Hip / 4 L_Knee / 7 L_Ankle | 1 / 4 / 7 |
| `RightThigh` / `RightShin` / `RightFoot` | 2 R_Hip / 5 R_Knee / 8 R_Ankle | 2 / 5 / 8 |

坐标与根位移约定：

- 输入旋转需位于 `raiden-health` 规范轴：`+X` 角色左侧、`+Y` 向上、`+Z` 向前，单位米；若上游导出为 OpenCV 相机轴（X 右 / Y 下 / Z 前），请先在上游对齐到 Y-up 角色轴再转换，脚本不猜测相机参数。
- 提供 `transl` 时：`root_xz = [transl.x, transl.z]` 相对首帧归零；`hip_drop = clamp(0.88 - transl.y, 0, 2)`，即按首帧髋部高度相对规范站高 0.88 m 贴地；`transl.y` 需为用户已转换到规范地面的髋部世界高度。
- 未提供 `transl` 时：`hip_drop` 由映射后的腿部方向与规范腿长（大腿 0.40 m + 小腿 0.40 m、脚长 0.14 m）计算；`root_xz` 为 `[0, 0]`。
- `--blend-fraction` 默认 `0.10`，用于首尾对称循环混合；对输入本身已闭环的情况不会改变姿态。

转换命令：

```powershell
python tools/motion-export/rmotion_convert.py smpl `
  --input "D:\my-work\gvhmer_export.npz" `
  --output "D:\my-work\my_move.rmotion" `
  --fps 30

python tools/motion-export/rmotion_convert.py smpl `
  --input "D:\my-work\gvhmer_export.json" `
  --output "D:\my-work\my_move.rmotion" `
  --rotation-space local
```

### 校验输出

CLI 自带只读校验，检查严格 schema、17 核心骨、单位四元数、NaN/Inf、模板与循环接缝：

```powershell
target\debug\raiden-motion-cli.exe validate --input "D:\my-work\my_move.rmotion" --max-seam-deg 3
```

校验通过后，在 App「运动计划 → 动作清单 → 导入 .rmotion 动作」选择该文件即可预览与保存。

## 本机 RTX 4090 推荐流程

1. 在仓库之外的独立目录准备 Python 虚拟环境，按上游官方说明安装 GVHMR 或 RTMPose3D-WholeBody，并**自行**下载所需权重、向 MPI 官方申请 SMPL/SMPL-X 资产（若上游需要）。不要把虚拟环境、权重或 `.pkl` 放进本仓库。
2. 用 RTX 4090 对本地视频离线推理，导出本 README 描述的 JSON（或 `.npz`）。如上游输出为相机坐标，请先转为规范 Y-up 角色轴。
3. 在本仓库构建 `raiden-motion-cli`，运行 `rmotion_convert.py` 的 `keypoints` 或 `smpl` 模式得到 `.rmotion`。
4. 运行 `raiden-motion-cli validate --input ... --max-seam-deg 3` 确认文件合法。
5. 打开 App，在动作清单页导入 `.rmotion`，在 3D 详情舞台预览、调整名称/默认组数/次数/左右镜像后保存到 `%APPDATA%\raiden-health\custom-exercises\<id>\`，重启后仍可继续使用。

## 转换自测

不需要真实视频、权重或第三方素材：`tests/synthetic.py` 只生成数学合成的 17 点动作与 24 关节旋转。

```powershell
# 先构建 CLI，再运行 Python 自测
cargo build -p raiden-motion --bin raiden-motion-cli
python -m unittest discover -s tools/motion-export/tests -v

# 或直接运行包含严格 .rmotion 解析、循环接缝 < 3° 与零 NaN/Inf 断言的 Rust 集成测试
$env:RAIDEN_PYTHON = "python"   # 可选：指定解释器；Windows 上 python3/python 不可用时也可写 uv 管理的解释器路径
cargo test -p raiden-motion --test export_script
```

Rust 集成测试会验证 5 个合成输入（COCO-17、H36M-17、SMPL 局部、SMPL 全局、GVHMR 风格 `global_orient + body_pose + transl`）产出的 `.rmotion` 能通过 `MotionClip::read_file` 严格解析、所有数值有限、循环接缝小于 3° 且 `KinematicTemplate` 有效。测试失败时不会写入仓库内的任何权重或模型文件。
