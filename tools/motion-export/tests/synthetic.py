#!/usr/bin/env python3
"""Pure-synthetic inputs for the motion-export self-tests.

Only mathematical virtual geometry is generated here: no third-party footage,
poses, meshes, weights, SMPL ``.pkl`` files or personal data are involved.
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
if hasattr(sys.stderr, "reconfigure"):
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

FPS = 30.0
CYCLE_SECONDS = 3.0
FRAMES_PER_CYCLE = int(round(FPS * CYCLE_SECONDS))
FRAME_COUNT = FRAMES_PER_CYCLE + 1

REST_HIP_HEIGHT = 0.88
HIPS_TO_SPINE = 0.12
SPINE_TO_CHEST = 0.16
CHEST_TO_SHOULDER_CENTER = 0.10
CHEST_TO_NECK = 0.14
NECK_TO_HEAD = 0.08
HEAD_TO_NOSE = 0.22
SHOULDER_HALF_WIDTH = 0.18
UPPER_ARM_LENGTH = 0.28
FOREARM_LENGTH = 0.24
HIP_HALF_WIDTH = 0.10
THIGH_LENGTH = 0.40
SHIN_LENGTH = 0.40
FOOT_LENGTH = 0.14

COCO_NAMES = [
    "nose",
    "left_eye",
    "right_eye",
    "left_ear",
    "right_ear",
    "left_shoulder",
    "right_shoulder",
    "left_elbow",
    "right_elbow",
    "left_wrist",
    "right_wrist",
    "left_hip",
    "right_hip",
    "left_knee",
    "right_knee",
    "left_ankle",
    "right_ankle",
]

SMPL_JOINT_COUNT = 24


def smooth_progress(phase: float) -> float:
    raw = 0.5 - 0.5 * math.cos(2.0 * math.pi * phase)
    return raw * raw * (3.0 - 2.0 * raw)


def coco17_pose(phase: float) -> tuple[list[list[float]], list[list[float]]]:
    progress = smooth_progress(phase)
    lift = 0.5 * math.pi * progress
    hips = (0.0, REST_HIP_HEIGHT, 0.0)
    spine = (0.0, hips[1] + HIPS_TO_SPINE, 0.0)
    chest = (0.0, spine[1] + SPINE_TO_CHEST, 0.0)
    neck = (0.0, chest[1] + CHEST_TO_NECK, 0.0)
    head_origin = (0.0, neck[1] + NECK_TO_HEAD, 0.0)
    nose = (0.0, head_origin[1] + HEAD_TO_NOSE, 0.0)
    shoulder_y = chest[1] + CHEST_TO_SHOULDER_CENTER
    left_shoulder = (SHOULDER_HALF_WIDTH, shoulder_y, 0.0)
    right_shoulder = (-SHOULDER_HALF_WIDTH, shoulder_y, 0.0)
    left_arm = (math.sin(lift), -math.cos(lift), 0.0)
    right_arm = (-math.sin(lift), -math.cos(lift), 0.0)
    left_elbow = tuple(left_shoulder[i] + left_arm[i] * UPPER_ARM_LENGTH for i in range(3))
    left_wrist = tuple(left_elbow[i] + left_arm[i] * FOREARM_LENGTH for i in range(3))
    right_elbow = tuple(right_shoulder[i] + right_arm[i] * UPPER_ARM_LENGTH for i in range(3))
    right_wrist = tuple(right_elbow[i] + right_arm[i] * FOREARM_LENGTH for i in range(3))
    left_hip = (HIP_HALF_WIDTH, REST_HIP_HEIGHT, 0.0)
    right_hip = (-HIP_HALF_WIDTH, REST_HIP_HEIGHT, 0.0)
    left_knee = (left_hip[0], left_hip[1] - THIGH_LENGTH, 0.0)
    right_knee = (right_hip[0], right_hip[1] - THIGH_LENGTH, 0.0)
    left_ankle = (left_knee[0], left_knee[1] - SHIN_LENGTH, 0.0)
    right_ankle = (right_knee[0], right_knee[1] - SHIN_LENGTH, 0.0)
    left_toe = (left_ankle[0], left_ankle[1], FOOT_LENGTH)
    right_toe = (right_ankle[0], right_ankle[1], FOOT_LENGTH)

    positions = [
        list(nose),
        list(nose),
        list(nose),
        list(nose),
        list(nose),
        list(left_shoulder),
        list(right_shoulder),
        list(left_elbow),
        list(right_elbow),
        list(left_wrist),
        list(right_wrist),
        list(left_hip),
        list(right_hip),
        list(left_knee),
        list(right_knee),
        list(left_ankle),
        list(right_ankle),
    ]
    toes = [list(left_toe), list(right_toe)]
    return positions, toes


def coco17_frames() -> list[dict]:
    frames = []
    for index in range(FRAME_COUNT):
        phase = index / FRAMES_PER_CYCLE
        positions, toes = coco17_pose(phase)
        frames.append(
            {
                "timestamp": index / FPS,
                "positions": positions,
                "confidences": [1.0] * 17,
                "toes": toes,
            }
        )
    return frames


def h36m17_frame(coco_positions: list[list[float]], timestamp: float) -> dict:
    left_shoulder = coco_positions[5]
    right_shoulder = coco_positions[6]
    left_hip = coco_positions[11]
    right_hip = coco_positions[12]
    pelvis = [(left_hip[i] + right_hip[i]) * 0.5 for i in range(3)]
    spine = [(pelvis[i] + left_shoulder[i] + right_shoulder[i]) / 3.0 for i in range(3)]
    thorax = [(left_shoulder[i] + right_shoulder[i]) * 0.5 for i in range(3)]
    nose = coco_positions[0]
    positions = [
        pelvis,
        right_hip,
        coco_positions[14],
        coco_positions[16],
        left_hip,
        coco_positions[13],
        coco_positions[15],
        spine,
        thorax,
        nose,
        nose,
        left_shoulder,
        coco_positions[7],
        coco_positions[9],
        right_shoulder,
        coco_positions[8],
        coco_positions[10],
    ]
    return {"timestamp": timestamp, "positions": positions, "confidences": [1.0] * 17}


def h36m17_frames() -> list[dict]:
    frames = []
    for index in range(FRAME_COUNT):
        phase = index / FRAMES_PER_CYCLE
        positions, _ = coco17_pose(phase)
        frames.append(h36m17_frame(positions, index / FPS))
    return frames


def z_rotation(angle: float) -> list[float]:
    half = 0.5 * angle
    return [0.0, 0.0, math.sin(half), math.cos(half)]


def smpl_local_rotations(phase: float) -> list[list[float]]:
    progress = smooth_progress(phase)
    lift = 0.5 * math.pi * progress
    rotations = [[0.0, 0.0, 0.0, 1.0] for _ in range(SMPL_JOINT_COUNT)]
    rotations[16] = z_rotation(lift)
    rotations[17] = z_rotation(-lift)
    rotations[18] = z_rotation(0.08 * lift)
    rotations[19] = z_rotation(-0.08 * lift)
    return rotations


def smpl_local_frames() -> list[dict]:
    frames = []
    for index in range(FRAME_COUNT):
        phase = index / FRAMES_PER_CYCLE
        frames.append(
            {
                "rotations": smpl_local_rotations(phase),
                "transl": [0.0, REST_HIP_HEIGHT, 0.0],
            }
        )
    return frames


def smpl_global_rotations(phase: float) -> list[list[float]]:
    progress = smooth_progress(phase)
    lift = 0.5 * math.pi * progress
    rotations = [[0.0, 0.0, 0.0, 1.0] for _ in range(SMPL_JOINT_COUNT)]
    rotations[16] = z_rotation(lift)
    rotations[18] = z_rotation(lift + 0.08 * lift)
    rotations[17] = z_rotation(-lift)
    rotations[19] = z_rotation(-lift - 0.08 * lift)
    return rotations


def smpl_global_frames() -> list[dict]:
    frames = []
    for index in range(FRAME_COUNT):
        phase = index / FRAMES_PER_CYCLE
        frames.append(
            {
                "rotations": smpl_global_rotations(phase),
                "transl": [0.0, REST_HIP_HEIGHT, 0.0],
            }
        )
    return frames


def smpl_gvhmer_document() -> dict:
    """GVHMR-like global_orient + 63-parameter SMPL body_pose axis-angle."""
    global_orient = []
    body_pose = []
    transl = []
    for index in range(FRAME_COUNT):
        phase = index / FRAMES_PER_CYCLE
        progress = smooth_progress(phase)
        lift = 0.5 * math.pi * progress
        global_orient.append(
            [
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
            ]
        )
        # Joints 1..21 -> 63 axis-angle values. SMPL joint 16/17 are body_pose
        # offsets 15/16 (roots of the arm chains).
        values = [0.0] * 63
        values[15 * 3 + 2] = lift
        values[16 * 3 + 2] = -lift
        body_pose.append(values)
        transl.append([0.0, REST_HIP_HEIGHT, 0.0])
    return {
        "fps": FPS,
        "global_orient": global_orient,
        "body_pose": body_pose,
        "transl": transl,
        "metadata": {"source_tool": "synthetic-gvhmer-like"},
    }


def write_fixtures(directory: Path) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    coco = {
        "format": "coco17",
        "fps": FPS,
        "frames": coco17_frames(),
        "metadata": {"synthetic": "true", "source_tool": "synthetic-coco17"},
    }
    h36m = {
        "format": "h36m17",
        "fps": FPS,
        "frames": h36m17_frames(),
        "metadata": {"synthetic": "true", "source_tool": "synthetic-h36m17"},
    }
    smpl_local = {
        "format": "smpl24",
        "fps": FPS,
        "rotation_space": "local",
        "frames": smpl_local_frames(),
        "metadata": {"synthetic": "true", "source_tool": "synthetic-smpl-local"},
    }
    smpl_global = {
        "format": "smpl24",
        "fps": FPS,
        "rotation_space": "global",
        "frames": smpl_global_frames(),
        "metadata": {"synthetic": "true", "source_tool": "synthetic-smpl-global"},
    }
    gvhmer = smpl_gvhmer_document()
    gvhmer["metadata"]["synthetic"] = "true"
    for name, document in [
        ("coco17.json", coco),
        ("h36m17.json", h36m),
        ("smpl_local.json", smpl_local),
        ("smpl_global.json", smpl_global),
        ("smpl_gvhmer.json", gvhmer),
    ]:
        (directory / name).write_text(json.dumps(document, ensure_ascii=False, allow_nan=False), encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser(description="写出纯合成的 motion-export 测试输入。")
    parser.add_argument("--out-dir", required=True)
    args = parser.parse_args()
    directory = Path(args.out_dir)
    write_fixtures(directory)
    print(f"已写出合成输入：{directory}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
