# 基准视频夹具

`VideoFileCameraSource` 逐帧回放本地视频，时间戳来自文件而不是解码/推理速度，供站位自检与下游验收复现。支持的格式：

1. **Y4M**（未压缩 YUV4MPEG2，推荐用于真实录像）：

   ```powershell
   ffmpeg -i .\local-assets\squat.mp4 -vf "scale=640:-2" -pix_fmt yuv420p .\benchmarks\videos\squat.y4m
   cargo run -p raiden-app --example pose_probe -- --source video:benchmarks/videos/squat.y4m --frames 150 --save-dir target/pose-probe
   ```

2. **JSON 帧清单**（小体积、可精确控制时间戳）：

   ```json
   {
     "frames": [
       { "path": "person-front-360.jpg", "timestamp_ms": 0 },
       { "path": "person-front-360.jpg", "timestamp_ms": 33 }
     ]
   }
   ```

3. **帧目录**：目录内按文件名排序的 `*.png`/`*.jpg`，可选 `fps.txt`（默认 30）。

## 已提交的小夹具

- `person-front-360.jpg`：51,838 B，公共领域全身体态肖像（Library of Congress，裁剪/缩放到 360 px）。
- `person-front.frames.json`：同一张图重复 90 帧、30 FPS、时间戳 0/33/66…ms。

它被 `crates/raiden-app/tests/video_replay.rs` 使用：无需摄像头即可跑通「本地视频 → 内置 RTMPose-s → 带时间戳 COCO-17 关键点 → 1.5 秒解锁」。来源与 SHA-256 见 `assets/LICENSE.md`。

MVP-5 的跟练计数基准在 `benchmarks/squat/`：5 段 15 FPS 基准（标准、浅蹲、内扣、下放过快、遮挡），来源、合成方式、人工标注规则与运行命令见该目录的 `README.md`。

真实训练视频（可能包含人脸/个人空间）只放在这里并由 `.gitignore` 忽略，不要提交；`.gitignore` 只显式放行上述两个小夹具和本文件。
