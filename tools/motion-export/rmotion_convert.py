#!/usr/bin/env python3
"""Convert external motion-capture exports into raiden-health .rmotion clips.

Two conversion modes are supported with the Python standard library only:

* ``keypoints``: COCO-17 / Human3.6M-17 3D keypoint JSON (for example
  RTMPose3D-WholeBody or MotionBERT exports). The script normalises the raw
  JSON into the tiny input schema understood by ``raiden-motion-cli`` and
  invokes that CLI, so filtering, cycle segmentation, canonical pose solving,
  loop blending and the kinematic template are bit-for-bit the Rust pipeline.
* ``smpl``: GVHMR / SMPL 24-joint rotation exports (JSON or optional NPZ) are
  mapped to the 17 canonical core-bone quaternions, grounded with ``hip_drop``
  and ``root_xz``, loop-blended, and serialised with a ``schema_version: 1``
  ``kinematic_template``.

No third-party weights, SMPL body models (``.pkl``), videos or numpy are
bundled. ``numpy`` is imported lazily and only when reading ``.npz`` input.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
if hasattr(sys.stderr, "reconfigure"):
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

SCHEMA_VERSION = 1
PHASE_SAMPLE_COUNT = 65

CORE_BONES = [
    "Hips",
    "Spine",
    "Chest",
    "Neck",
    "Head",
    "LeftUpperArm",
    "LeftForeArm",
    "LeftHand",
    "RightUpperArm",
    "RightForeArm",
    "RightHand",
    "LeftThigh",
    "LeftShin",
    "LeftFoot",
    "RightThigh",
    "RightShin",
    "RightFoot",
]

CORE_PARENT = {
    "Hips": None,
    "Spine": "Hips",
    "Chest": "Spine",
    "Neck": "Chest",
    "Head": "Neck",
    "LeftUpperArm": "Chest",
    "LeftForeArm": "LeftUpperArm",
    "LeftHand": "LeftForeArm",
    "RightUpperArm": "Chest",
    "RightForeArm": "RightUpperArm",
    "RightHand": "RightForeArm",
    "LeftThigh": "Hips",
    "LeftShin": "LeftThigh",
    "LeftFoot": "LeftShin",
    "RightThigh": "Hips",
    "RightShin": "RightThigh",
    "RightFoot": "RightShin",
}

CORE_INDEX = {role: index for index, role in enumerate(CORE_BONES)}

REST_DIRECTIONS = {
    "Hips": (0.0, 1.0, 0.0),
    "Spine": (0.0, 1.0, 0.0),
    "Chest": (0.0, 1.0, 0.0),
    "Neck": (0.0, 1.0, 0.0),
    "Head": (0.0, 1.0, 0.0),
    "LeftUpperArm": (0.0, -1.0, 0.0),
    "LeftForeArm": (0.0, -1.0, 0.0),
    "LeftHand": (0.0, -1.0, 0.0),
    "RightUpperArm": (0.0, -1.0, 0.0),
    "RightForeArm": (0.0, -1.0, 0.0),
    "RightHand": (0.0, -1.0, 0.0),
    "LeftThigh": (0.0, -1.0, 0.0),
    "LeftShin": (0.0, -1.0, 0.0),
    "LeftFoot": (0.0, 0.0, 1.0),
    "RightThigh": (0.0, -1.0, 0.0),
    "RightShin": (0.0, -1.0, 0.0),
    "RightFoot": (0.0, 0.0, 1.0),
}

CANDIDATE_ROLES = [
    "Hips",
    "Spine",
    "Chest",
    "Neck",
    "Head",
    "LeftUpperArm",
    "RightUpperArm",
    "LeftForeArm",
    "RightForeArm",
    "LeftThigh",
    "RightThigh",
    "LeftShin",
    "RightShin",
]

# Canonical geometry constants mirrored from crates/raiden-motion/src/geometry.rs.
REST_HIP_HEIGHT = 0.88
THIGH_LENGTH = 0.40
SHIN_LENGTH = 0.40
LEG_LENGTH = THIGH_LENGTH + SHIN_LENGTH
HIP_HALF_WIDTH = 0.10
FOOT_LENGTH = 0.14

# SMPL 24-joint indices:
# 0 pelvis, 1 L_Hip, 2 R_Hip, 3 Spine1, 4 L_Knee, 5 R_Knee, 6 Spine2,
# 7 L_Ankle, 8 R_Ankle, 9 Spine3, 10 L_Foot, 11 R_Foot, 12 Neck, 13 L_Collar,
# 14 R_Collar, 15 Head, 16 L_Shoulder, 17 R_Shoulder, 18 L_Elbow, 19 R_Elbow,
# 20 L_Wrist, 21 R_Wrist, 22 L_Hand, 23 R_Hand.
SMPL_LOCAL_SOURCES = {
    "Hips": [0],
    "Spine": [3],
    "Chest": [6, 9],
    "Neck": [12],
    "Head": [15],
    "LeftUpperArm": [13, 16],
    "LeftForeArm": [18],
    "LeftHand": [20],
    "RightUpperArm": [14, 17],
    "RightForeArm": [19],
    "RightHand": [21],
    "LeftThigh": [1],
    "LeftShin": [4],
    "LeftFoot": [7],
    "RightThigh": [2],
    "RightShin": [5],
    "RightFoot": [8],
}
SMPL_ABSOLUTE_SOURCES = {
    "Hips": 0,
    "Spine": 3,
    "Chest": 9,
    "Neck": 12,
    "Head": 15,
    "LeftUpperArm": 16,
    "LeftForeArm": 18,
    "LeftHand": 20,
    "RightUpperArm": 17,
    "RightForeArm": 19,
    "RightHand": 21,
    "LeftThigh": 1,
    "LeftShin": 4,
    "LeftFoot": 7,
    "RightThigh": 2,
    "RightShin": 5,
    "RightFoot": 8,
}


class ConversionError(Exception):
    """User-facing conversion problem."""


def finite(value: Any, context: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise ConversionError(f"{context} 必须是数值。")
    number = float(value)
    if not math.isfinite(number):
        raise ConversionError(f"{context} 必须是有限数值（不允许 NaN/Inf）。")
    return number


def quat_identity() -> tuple[float, float, float, float]:
    return (0.0, 0.0, 0.0, 1.0)


def quat_normalize(q: tuple[float, float, float, float], context: str) -> tuple[float, float, float, float]:
    x, y, z, w = (finite(component, context) for component in q)
    length_sq = x * x + y * y + z * z + w * w
    if not math.isfinite(length_sq) or length_sq <= 1e-12:
        raise ConversionError(f"{context} 四元数长度退化或非有限。")
    inv = 1.0 / math.sqrt(length_sq)
    return (x * inv, y * inv, z * inv, w * inv)


def quat_mul(a: tuple[float, float, float, float], b: tuple[float, float, float, float]) -> tuple[float, float, float, float]:
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return (
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    )


def quat_conjugate(q: tuple[float, float, float, float]) -> tuple[float, float, float, float]:
    x, y, z, w = q
    return (-x, -y, -z, w)


def quat_rotate(q: tuple[float, float, float, float], vector: tuple[float, float, float]) -> tuple[float, float, float]:
    x, y, z, w = q
    vx, vy, vz = vector
    # q * (v, 0) * conj(q)
    tx = 2.0 * (y * vz - z * vy)
    ty = 2.0 * (z * vx - x * vz)
    tz = 2.0 * (x * vy - y * vx)
    return (
        vx + w * tx + (y * tz - z * ty),
        vy + w * ty + (z * tx - x * tz),
        vz + w * tz + (x * ty - y * tx),
    )


def quat_slerp(a: tuple[float, float, float, float], b: tuple[float, float, float, float], t: float) -> tuple[float, float, float, float]:
    t = 0.0 if not math.isfinite(t) else max(0.0, min(1.0, t))
    dot = sum(x * y for x, y in zip(a, b))
    bx, by, bz, bw = b
    if dot < 0.0:
        bx, by, bz, bw = -bx, -by, -bz, -bw
        dot = -dot
    if dot > 0.9995:
        return quat_normalize((a[0] + (bx - a[0]) * t, a[1] + (by - a[1]) * t, a[2] + (bz - a[2]) * t, a[3] + (bw - a[3]) * t), "slerp")
    dot = max(-1.0, min(1.0, dot))
    theta = math.acos(dot)
    sin_theta = math.sin(theta)
    if abs(sin_theta) < 1e-8:
        return a
    wa = math.sin((1.0 - t) * theta) / sin_theta
    wb = math.sin(t * theta) / sin_theta
    return quat_normalize((a[0] * wa + bx * wb, a[1] * wa + by * wb, a[2] * wa + bz * wb, a[3] * wa + bw * wb), "slerp")


def matrix_to_quat(values: list[float], context: str) -> tuple[float, float, float, float]:
    if len(values) != 9:
        raise ConversionError(f"{context} 旋转矩阵需要 9 个数值。")
    m = [finite(value, context) for value in values]
    m00, m01, m02, m10, m11, m12, m20, m21, m22 = m
    trace = m00 + m11 + m22
    if trace > 0.0:
        s = math.sqrt(trace + 1.0) * 2.0
        if not math.isfinite(s) or s < 1e-12:
            raise ConversionError(f"{context} 旋转矩阵无法解析。")
        w = 0.25 * s
        x = (m21 - m12) / s
        y = (m02 - m20) / s
        z = (m10 - m01) / s
    elif m00 > m11 and m00 > m22:
        s = math.sqrt(1.0 + m00 - m11 - m22) * 2.0
        w = (m21 - m12) / s
        x = 0.25 * s
        y = (m01 + m10) / s
        z = (m02 + m20) / s
    elif m11 > m22:
        s = math.sqrt(1.0 + m11 - m00 - m22) * 2.0
        w = (m02 - m20) / s
        x = (m01 + m10) / s
        y = 0.25 * s
        z = (m12 + m21) / s
    else:
        s = math.sqrt(1.0 + m22 - m00 - m11) * 2.0
        w = (m10 - m01) / s
        x = (m02 + m20) / s
        y = (m12 + m21) / s
        z = 0.25 * s
    return quat_normalize((x, y, z, w), context)


def axis_angle_to_quat(values: list[float], context: str) -> tuple[float, float, float, float]:
    if len(values) != 3:
        raise ConversionError(f"{context} 轴角需要 3 个数值。")
    ax, ay, az = (finite(value, context) for value in values)
    angle = math.sqrt(ax * ax + ay * ay + az * az)
    if angle < 1e-10:
        return quat_identity()
    half = angle * 0.5
    scale = math.sin(half) / angle
    return quat_normalize((ax * scale, ay * scale, az * scale, math.cos(half)), context)


def flatten_numbers(value: Any, context: str) -> list[float]:
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return [finite(value, context)]
    if isinstance(value, list):
        result: list[float] = []
        for item in value:
            result.extend(flatten_numbers(item, context))
        return result
    raise ConversionError(f"{context} 必须是数值或嵌套数值数组。")


def parse_rotation(value: Any, context: str) -> tuple[float, float, float, float]:
    if isinstance(value, dict):
        for key in ("quaternion", "quat", "rot"):
            if key in value:
                return parse_rotation(value[key], f"{context}.{key}")
        for key in ("matrix", "matrix3x3", "rotation_matrix"):
            if key in value:
                return parse_rotation(value[key], f"{context}.{key}")
        raise ConversionError(f"{context} 对象缺少旋转字段。")
    flat = flatten_numbers(value, context)
    if len(flat) == 4:
        return quat_normalize((flat[0], flat[1], flat[2], flat[3]), context)
    if len(flat) == 9:
        return matrix_to_quat(flat, context)
    if len(flat) == 3:
        return axis_angle_to_quat(flat, context)
    raise ConversionError(f"{context} 旋转长度不受支持（需要四元数 4 / 轴角 3 / 矩阵 9 个数值）。")


def local_to_absolute(local: dict[str, tuple[float, float, float, float]]) -> dict[str, tuple[float, float, float, float]]:
    absolute: dict[str, tuple[float, float, float, float]] = {}
    for role in CORE_BONES:
        parent = CORE_PARENT[role]
        rotation = quat_normalize(local[role], role)
        if parent is None:
            absolute[role] = rotation
        else:
            absolute[role] = quat_normalize(quat_mul(absolute[parent], rotation), role)
    return absolute


def absolute_to_local(absolute: dict[str, tuple[float, float, float, float]]) -> dict[str, tuple[float, float, float, float]]:
    local: dict[str, tuple[float, float, float, float]] = {}
    for role in CORE_BONES:
        target = quat_normalize(absolute[role], role)
        parent = CORE_PARENT[role]
        if parent is None:
            local[role] = target
        else:
            local[role] = quat_normalize(quat_mul(quat_conjugate(absolute[parent]), target), role)
    return local


def compute_hip_drop(local: dict[str, tuple[float, float, float, float]]) -> float:
    absolute = local_to_absolute(local)
    minimum = math.inf
    for side, thigh, shin, foot in [
        (-1.0, "LeftThigh", "LeftShin", "LeftFoot"),
        (1.0, "RightThigh", "RightShin", "RightFoot"),
    ]:
        hip_joint = quat_rotate(absolute["Hips"], (side * HIP_HALF_WIDTH, 0.0, 0.0))
        thigh_vec = quat_rotate(absolute[thigh], (0.0, -THIGH_LENGTH, 0.0))
        shin_vec = quat_rotate(absolute[shin], (0.0, -SHIN_LENGTH, 0.0))
        foot_vec = quat_rotate(absolute[foot], (0.0, 0.0, FOOT_LENGTH))
        knee = (hip_joint[0] + thigh_vec[0], hip_joint[1] + thigh_vec[1], hip_joint[2] + thigh_vec[2])
        ankle = (knee[0] + shin_vec[0], knee[1] + shin_vec[1], knee[2] + shin_vec[2])
        toe = (ankle[0] + foot_vec[0], ankle[1] + foot_vec[1], ankle[2] + foot_vec[2])
        minimum = min(minimum, ankle[1], toe[1])
    if not math.isfinite(minimum):
        return 0.0
    return max(0.0, min(2.0, LEG_LENGTH + minimum))


def loop_blend_keyframes(keyframes: list[dict[str, Any]], fraction: float) -> None:
    count = len(keyframes)
    if count < 3:
        return
    fraction = max(0.0, min(0.4, fraction)) if math.isfinite(fraction) else 0.0
    if fraction <= 1e-6:
        return
    blend = max(1, min(int(math.floor((count - 1) * fraction + 0.5)), (count - 1) // 2))
    if blend == 0:
        return
    first = keyframes[0]
    last = keyframes[count - 1]
    abs_start = local_to_absolute(first["rotations"])
    abs_end = local_to_absolute(last["rotations"])
    mid = {role: quat_slerp(abs_end[role], abs_start[role], 0.5) for role in CORE_BONES}
    mid_drop = 0.5 * (first["hip_drop"] + last["hip_drop"])
    mid_root = [0.5 * (first["root_xz"][0] + last["root_xz"][0]), 0.5 * (first["root_xz"][1] + last["root_xz"][1])]

    for index in range(blend):
        weight = index / blend
        absolute = {role: quat_slerp(mid[role], abs_start[role], weight) for role in CORE_BONES}
        keyframe = keyframes[index]
        keyframe["rotations"] = absolute_to_local(absolute)
        keyframe["hip_drop"] = mid_drop + (first["hip_drop"] - mid_drop) * weight
        keyframe["root_xz"] = [
            mid_root[0] + (first["root_xz"][0] - mid_root[0]) * weight,
            mid_root[1] + (first["root_xz"][1] - mid_root[1]) * weight,
        ]
    for offset in range(blend):
        weight = (offset + 1) / blend
        absolute = {role: quat_slerp(abs_end[role], mid[role], weight) for role in CORE_BONES}
        keyframe = keyframes[count - blend + offset]
        keyframe["rotations"] = absolute_to_local(absolute)
        keyframe["hip_drop"] = last["hip_drop"] + (mid_drop - last["hip_drop"]) * weight
        keyframe["root_xz"] = [
            last["root_xz"][0] + (mid_root[0] - last["root_xz"][0]) * weight,
            last["root_xz"][1] + (mid_root[1] - last["root_xz"][1]) * weight,
        ]
    for keyframe in keyframes:
        if not math.isfinite(keyframe["hip_drop"]):
            keyframe["hip_drop"] = mid_drop
        for slot in range(2):
            if not math.isfinite(keyframe["root_xz"][slot]):
                keyframe["root_xz"][slot] = mid_root[slot]
        keyframe["rotations"] = {
            role: quat_normalize(keyframe["rotations"][role], role) for role in CORE_BONES
        }


def sample_keyframes(keyframes: list[dict[str, Any]], elapsed: float, cycle_seconds: float) -> dict[str, Any]:
    if not keyframes:
        return {"rotations": {role: quat_identity() for role in CORE_BONES}, "hip_drop": 0.0, "root_xz": [0.0, 0.0]}
    if len(keyframes) == 1:
        return keyframes[0]
    cycle = cycle_seconds if math.isfinite(cycle_seconds) and cycle_seconds > 0.0 else (len(keyframes) - 1)
    time = (elapsed % cycle) if math.isfinite(elapsed) else 0.0
    last_index = len(keyframes) - 1
    position = (time / cycle) * last_index
    lower = min(int(math.floor(position)), last_index)
    upper = min(lower + 1, last_index)
    alpha = max(0.0, min(1.0, position - lower))
    a = keyframes[lower]
    b = keyframes[upper]
    return {
        "rotations": {
            role: quat_slerp(a["rotations"][role], b["rotations"][role], alpha) for role in CORE_BONES
        },
        "hip_drop": a["hip_drop"] + (b["hip_drop"] - a["hip_drop"]) * alpha,
        "root_xz": [
            a["root_xz"][0] + (b["root_xz"][0] - a["root_xz"][0]) * alpha,
            a["root_xz"][1] + (b["root_xz"][1] - a["root_xz"][1]) * alpha,
        ],
    }


def extract_template(keyframes: list[dict[str, Any]], cycle_seconds: float) -> dict[str, Any]:
    if not keyframes or not math.isfinite(cycle_seconds) or cycle_seconds <= 0.0:
        return {
            "cycle_seconds": cycle_seconds if math.isfinite(cycle_seconds) and cycle_seconds > 0.0 else 0.0,
            "phase_sample_count": PHASE_SAMPLE_COUNT,
            "drivers": [],
        }
    curves: dict[str, list[float]] = {role: [0.0] * PHASE_SAMPLE_COUNT for role in CANDIDATE_ROLES}
    for sample_index in range(PHASE_SAMPLE_COUNT):
        phase = sample_index / (PHASE_SAMPLE_COUNT - 1)
        pose = sample_keyframes(keyframes, phase * cycle_seconds, cycle_seconds)
        absolute = local_to_absolute(pose["rotations"])
        for role in CANDIDATE_ROLES:
            rest = REST_DIRECTIONS[role]
            direction = quat_rotate(absolute[role], rest)
            dot = max(-1.0, min(1.0, direction[0] * rest[0] + direction[1] * rest[1] + direction[2] * rest[2]))
            angle = math.acos(dot)
            curves[role][sample_index] = angle if math.isfinite(angle) else 0.0
    candidates = []
    for role in CANDIDATE_ROLES:
        curve = curves[role]
        amplitude = max(0.0, max(curve) - min(curve))
        candidates.append((amplitude, role, curve))
    max_amplitude = max(item[0] for item in candidates)
    if max_amplitude < 1e-4:
        return {"cycle_seconds": cycle_seconds, "phase_sample_count": PHASE_SAMPLE_COUNT, "drivers": []}
    minimum_amplitude = max(0.15, max_amplitude * 0.25)
    kept = [item for item in candidates if item[0] >= minimum_amplitude]
    kept.sort(key=lambda item: -item[0])
    drivers = []
    for amplitude, role, curve in kept[:6]:
        valley = min(curve)
        peak = max(curve)
        drivers.append(
            {
                "role": role,
                "amplitude_rad": amplitude,
                "peak_angle_rad": peak,
                "valley_angle_rad": valley,
                "peak_threshold_rad": valley + 0.75 * amplitude,
                "valley_threshold_rad": valley + 0.25 * amplitude,
                "reference_curve": curve,
            }
        )
    return {
        "cycle_seconds": cycle_seconds,
        "phase_sample_count": PHASE_SAMPLE_COUNT,
        "drivers": drivers,
    }


def normalize_metadata(raw: Any, defaults: dict[str, str]) -> dict[str, str]:
    metadata = dict(defaults)
    if raw is None:
        return metadata
    if not isinstance(raw, dict):
        raise ConversionError("metadata 必须是字符串键值对象。")
    for key, value in raw.items():
        if not isinstance(key, str) or not isinstance(value, str):
            raise ConversionError(f"metadata.{key} 必须是字符串。")
        metadata[key] = value
    return metadata


def build_clip_document(
    fps: float,
    keyframes: list[dict[str, Any]],
    metadata: dict[str, str],
) -> dict[str, Any]:
    if not math.isfinite(fps) or fps <= 0.0 or fps > 1000.0:
        raise ConversionError(f"fps={fps} 无效（需为有限正数且不超过 1000）。")
    if len(keyframes) < 2:
        raise ConversionError("关键帧过少：至少需要 2 帧才能表示循环动作。")
    for frame_index, keyframe in enumerate(keyframes):
        for role in CORE_BONES:
            quat_normalize(keyframe["rotations"][role], f"第 {frame_index} 帧 {role}")
        finite(keyframe["hip_drop"], f"第 {frame_index} 帧 hip_drop")
        if len(keyframe["root_xz"]) != 2:
            raise ConversionError(f"第 {frame_index} 帧 root_xz 必须为两个数值。")
        for value in keyframe["root_xz"]:
            finite(value, f"第 {frame_index} 帧 root_xz")
    cycle_seconds = (len(keyframes) - 1) / fps
    template = extract_template(keyframes, cycle_seconds)
    metadata = dict(metadata)
    metadata.setdefault("generator", "tools/motion-export")
    if template["drivers"] and "primary_joint" not in metadata:
        metadata["primary_joint"] = template["drivers"][0]["role"]
    output_keyframes = []
    for keyframe in keyframes:
        output_keyframes.append(
            {
                "rotations": {
                    role: [float(component) for component in keyframe["rotations"][role]] for role in CORE_BONES
                },
                "hip_drop": float(keyframe["hip_drop"]),
                "root_xz": [float(keyframe["root_xz"][0]), float(keyframe["root_xz"][1])],
            }
        )
    document = {
        "schema_version": SCHEMA_VERSION,
        "fps": float(fps),
        "cycle_seconds": float(cycle_seconds),
        "metadata": metadata,
        "keyframes": output_keyframes,
        "kinematic_template": template,
    }
    # Ensure no NaN/Inf can reach the file even through a future code path.
    json.dumps(document, allow_nan=False)
    return document


def write_clip(document: dict[str, Any], output: Path) -> None:
    output.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(document, ensure_ascii=False, indent=2, allow_nan=False)
    output.write_text(text + "\n", encoding="utf-8")


# ---------------------------------------------------------------------------
# Mode A: 3D keypoints → normalized input → raiden-motion-cli solve
# ---------------------------------------------------------------------------


def find_cli(explicit: str | None) -> list[str]:
    if explicit:
        return [explicit]
    env_cli = os.environ.get("RAIDEN_MOTION_CLI")
    if env_cli:
        return [env_cli]
    repo_root = Path(__file__).resolve().parents[2]
    for relative in (
        "target/debug/raiden-motion-cli.exe",
        "target/debug/raiden-motion-cli",
        "target/release/raiden-motion-cli.exe",
        "target/release/raiden-motion-cli",
    ):
        candidate = repo_root / relative
        if candidate.is_file():
            return [str(candidate)]
    cargo = shutil.which("cargo")
    if cargo:
        return [
            cargo,
            "run",
            "--quiet",
            "--manifest-path",
            str(repo_root / "Cargo.toml"),
            "-p",
            "raiden-motion",
            "--bin",
            "raiden-motion-cli",
            "--",
        ]
    raise ConversionError("未找到 raiden-motion-cli；请先 cargo build -p raiden-motion --bin raiden-motion-cli 并用 --cli 指定路径。")


def infer_layout(raw: dict[str, Any], override: str | None) -> str:
    if override and override != "auto":
        value = override.strip().lower().replace("_", "").replace("-", "")
    else:
        value = ""
        for key in ("format", "layout", "keypoint_layout", "skeleton", "model"):
            candidate = raw.get(key)
            if isinstance(candidate, str):
                value = candidate.strip().lower().replace("_", "").replace("-", "")
                break
    if "h36m" in value or "human36" in value:
        return "h36m17"
    if "coco" in value or "wholebody" in value or "rtmpose" in value or "motionbert" in value:
        return "coco17"
    if override and override != "auto":
        raise ConversionError(f"不支持的关节点布局 {override}（仅支持 coco17 与 h36m17）。")
    return "coco17"


def frame_points(frame: dict[str, Any], frame_index: int) -> tuple[list[list[float]], list[float], list[list[float]] | None]:
    points_value = None
    for key in ("positions", "keypoints", "keypoints_3d", "keypoints3d", "joints", "points"):
        if key in frame:
            points_value = frame[key]
            break
    if not isinstance(points_value, list) or len(points_value) < 17:
        raise ConversionError(f"第 {frame_index} 帧缺少至少 17 个 3D 关节点。")
    scores_value = None
    for key in ("confidences", "scores", "confidence", "keypoint_scores"):
        if key in frame and isinstance(frame[key], list):
            scores_value = frame[key]
            break
    positions: list[list[float]] = []
    confidences: list[float] = []
    for joint in range(17):
        point = points_value[joint]
        if isinstance(point, dict):
            try:
                xyz = [finite(point["x"], f"第 {frame_index} 帧第 {joint} 点 x"), finite(point["y"], f"第 {frame_index} 帧第 {joint} 点 y"), finite(point["z"], f"第 {frame_index} 帧第 {joint} 点 z")]
                score = point.get("score", point.get("confidence", 1.0))
            except KeyError as missing:
                raise ConversionError(f"第 {frame_index} 帧第 {joint} 点缺少坐标 {missing}。") from None
            score_value = finite(score, f"第 {frame_index} 帧第 {joint} 点置信度")
        elif isinstance(point, list) and len(point) >= 3:
            xyz = [finite(point[0], f"第 {frame_index} 帧第 {joint} 点 x"), finite(point[1], f"第 {frame_index} 帧第 {joint} 点 y"), finite(point[2], f"第 {frame_index} 帧第 {joint} 点 z")]
            score_value = finite(point[3], f"第 {frame_index} 帧第 {joint} 点置信度") if len(point) >= 4 and point[3] is not None else None
        else:
            raise ConversionError(f"第 {frame_index} 帧第 {joint} 点必须为 [x, y, z] 或 {x,y,z,score} 对象。")
        positions.append(xyz)
        if scores_value is not None:
            try:
                score = scores_value[joint]
            except IndexError:
                raise ConversionError(f"第 {frame_index} 帧置信度数量少于 17。") from None
            confidences.append(finite(score, f"第 {frame_index} 帧第 {joint} 点置信度") if score is not None else 1.0)
        elif score_value is not None:
            confidences.append(score_value)
        else:
            confidences.append(1.0)
    toes = None
    if isinstance(frame.get("toes"), list) and len(frame["toes"]) >= 2:
        toes = []
        for side, toe in enumerate(frame["toes"][:2]):
            if not isinstance(toe, list) or len(toe) < 3:
                raise ConversionError(f"第 {frame_index} 帧第 {side} 个脚趾点必须为 [x, y, z]。")
            toes.append([finite(toe[0], f"第 {frame_index} 帧脚趾 x"), finite(toe[1], f"第 {frame_index} 帧脚趾 y"), finite(toe[2], f"第 {frame_index} 帧脚趾 z")])
    return positions, confidences, toes


def normalize_keypoints_input(raw: Any, args: argparse.Namespace) -> tuple[dict[str, Any], str]:
    if isinstance(raw, list):
        raw = {"frames": raw}
    if not isinstance(raw, dict):
        raise ConversionError("关节点输入顶层必须是 JSON 对象或帧数组。")
    layout = infer_layout(raw, args.layout)
    if args.fps is not None:
        fps_value: Any = args.fps
    else:
        fps_value = raw.get("fps", raw.get("frame_rate", raw.get("frameRate")))
    if fps_value is None:
        raise ConversionError("关节点输入缺少 fps（可通过 --fps 指定）。")
    fps = finite(fps_value, "fps")
    frames_value = None
    for key in ("frames", "poses", "keypoints", "predictions", "results"):
        if isinstance(raw.get(key), list):
            frames_value = raw[key]
            break
    if frames_value is None:
        raise ConversionError("关节点输入缺少 frames 数组。")
    if not frames_value:
        raise ConversionError("关节点输入没有任何帧。")
    normalized_frames = []
    for frame_index, frame_value in enumerate(frames_value):
        if isinstance(frame_value, list) and len(frame_value) >= 17:
            frame = {"positions": frame_value}
        elif isinstance(frame_value, dict):
            frame = frame_value
        else:
            raise ConversionError(f"第 {frame_index} 帧必须是对象或 17 点数组。")
        if isinstance(frame.get("keypoints"), dict) and "positions" not in frame and "keypoints_3d" not in frame:
            frame = {"positions": list(frame["keypoints"].values()), "scores": [1.0] * len(frame["keypoints"])}
        positions, confidences, toes = frame_points(frame, frame_index)
        timestamp_value = None
        for key in ("timestamp", "time", "t"):
            if key in frame and frame[key] is not None:
                timestamp_value = finite(frame[key], f"第 {frame_index} 帧 timestamp")
                break
        if timestamp_value is None:
            timestamp_value = frame_index / fps
        entry: dict[str, Any] = {
            "timestamp": timestamp_value,
            "positions": positions,
            "confidences": confidences,
        }
        if toes is not None:
            entry["toes"] = toes
        normalized_frames.append(entry)
    options: dict[str, Any] = {}
    if isinstance(raw.get("options"), dict):
        options.update(raw["options"])
    if args.cycle:
        start, end = parse_range(args.cycle, "--cycle")
        options["cycle"] = {"start_frame": start, "end_frame": end}
    if args.crop:
        start, end = parse_range(args.crop, "--crop")
        options["crop"] = {"start_frame": start, "end_frame": end}
    metadata = normalize_metadata(raw.get("metadata"), {})
    if isinstance(raw.get("tool"), str):
        metadata.setdefault("source_tool", raw["tool"])
    metadata.setdefault("export_tool", "tools/motion-export")
    metadata.setdefault("source_layout", layout)
    for item in args.metadata or []:
        if "=" not in item:
            raise ConversionError(f"--metadata {item} 需要 KEY=VALUE 形式。")
        key, value = item.split("=", 1)
        if not key:
            raise ConversionError("--metadata 的键不能为空。")
        metadata[key] = value
    if metadata:
        options["metadata"] = metadata
    normalized = {
        "format": layout,
        "fps": fps,
        "frames": normalized_frames,
        "options": options,
    }
    return normalized, layout


def parse_range(text: str, name: str) -> tuple[int, int]:
    parts = text.split(":")
    if len(parts) != 2:
        raise ConversionError(f"{name}={text} 需要 START:END 形式。")
    try:
        start = int(parts[0])
        end = int(parts[1])
    except ValueError:
        raise ConversionError(f"{name}={text} 需要整数范围。") from None
    if start < 0 or end < start:
        raise ConversionError(f"{name}={text} 区间无效。")
    return start, end


def convert_keypoints(args: argparse.Namespace) -> None:
    input_path = Path(args.input)
    try:
        raw = json.loads(input_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise ConversionError(f"无法读取关节点输入文件：{error}") from None
    normalized, layout = normalize_keypoints_input(raw, args)
    output_path = Path(args.output)
    output_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.unlink(missing_ok=True)
    cli = find_cli(args.cli)
    with tempfile.TemporaryDirectory(prefix="raiden-motion-export-") as temp_dir:
        normalized_path = Path(temp_dir) / "normalized.json"
        normalized_path.write_text(json.dumps(normalized, ensure_ascii=False, allow_nan=False), encoding="utf-8")
        command = cli + ["solve", "--input", str(normalized_path), "--output", str(output_path)]
        process = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", errors="replace")
        if process.returncode != 0:
            detail = process.stderr.strip() or process.stdout.strip() or f"退出码 {process.returncode}"
            raise ConversionError(f"raiden-motion-cli 未能生成动作文件：{detail}")
    summary = process.stdout.strip() or "ok"
    print(f"已生成 {output_path}（布局 {layout}）：{summary}")


# ---------------------------------------------------------------------------
# Mode B: GVHMR / SMPL 24-joint rotations → 17 canonical core bones
# ---------------------------------------------------------------------------


def looks_like_rotation(value: Any) -> bool:
    if not isinstance(value, list):
        return False
    flat = True
    numbers: list[Any] = []
    for item in value:
        if isinstance(item, list):
            if len(item) != 3 or not all(isinstance(component, (int, float)) and not isinstance(component, bool) for component in item):
                return False
            flat = False
        elif isinstance(item, (int, float)) and not isinstance(item, bool):
            numbers.append(item)
        else:
            return False
    if flat:
        return len(numbers) in (3, 4, 9)
    return len(value) == 3


def parse_body_pose(value: Any, context: str) -> list[tuple[float, float, float, float]]:
    """Parses SMPL body_pose (23 joints) as 69/63/72 axis-angle or rotation entries."""
    if not isinstance(value, list):
        raise ConversionError(f"{context} 必须是 23 个关节旋转的数组。")
    rotations = [quat_identity() for _ in range(24)]
    if value and all(isinstance(item, (int, float)) and not isinstance(item, bool) for item in value):
        flat = [finite(item, context) for item in value]
        if len(flat) == 69:
            joints = 23
            offset = 1
        elif len(flat) == 63:
            joints = 21
            offset = 1
        elif len(flat) == 72:
            joints = 23
            offset = 1
        else:
            raise ConversionError(f"{context} 轴角长度 {len(flat)} 不受支持（需要 63/69/72）。")
        for joint in range(joints):
            index = joint * 3
            rotations[offset + joint] = axis_angle_to_quat(flat[index : index + 3], f"{context}[{joint}]")
        return rotations
    joint_count = len(value)
    if joint_count not in (21, 23, 24):
        raise ConversionError(f"{context} 关节数量为 {joint_count}，不受支持（需要 21/23/24）。")
    if joint_count == 24:
        for joint in range(24):
            rotations[joint] = parse_rotation(value[joint], f"{context}[{joint}]")
    else:
        for joint in range(joint_count):
            rotations[1 + joint] = parse_rotation(value[joint], f"{context}[{joint}]")
    return rotations


def parse_single_smpl_frame(global_value: Any, body_value: Any, context: str) -> list[tuple[float, float, float, float]]:
    root_rotation = parse_rotation(global_value, f"{context} global_orient") if global_value is not None else quat_identity()
    if body_value is None:
        body_rotations = [quat_identity() for _ in range(24)]
    else:
        body_rotations = parse_body_pose(body_value, f"{context} body_pose")
    rotations = list(body_rotations)
    rotations[0] = root_rotation
    return rotations


def parse_smpl_arrays(data: dict[str, Any], args: argparse.Namespace) -> tuple[float, list[list[tuple[float, float, float, float]]], list[list[float]] | None]:
    if "smpl_params" in data and isinstance(data["smpl_params"], dict):
        merged = dict(data["smpl_params"])
        for key in ("fps", "transl", "metadata"):
            if key in data and key not in merged:
                merged[key] = data[key]
        data = merged
    if args.fps is not None:
        fps_value: Any = args.fps
    else:
        fps_value = data.get("fps", data.get("frame_rate", 30.0))
    fps = finite(fps_value, "fps")

    global_raw = data.get("global_orient")
    body_raw = data.get("body_pose")
    if body_raw is None and "poses" in data:
        body_raw = data["poses"]
    transl_raw = data.get("transl", data.get("translation", data.get("translations")))

    transl_frames: list[list[float]] | None = None
    if transl_raw is not None:
        if not isinstance(transl_raw, list):
            raise ConversionError("transl 必须是 [x, y, z] 或逐帧数组。")
        if transl_raw and all(isinstance(item, (int, float)) and not isinstance(item, bool) for item in transl_raw):
            if len(transl_raw) != 3:
                raise ConversionError("transl 需要 3 个数值。")
            transl_frames = [[finite(transl_raw[0], "transl.x"), finite(transl_raw[1], "transl.y"), finite(transl_raw[2], "transl.z")]]
        else:
            transl_frames = []
            for frame_index, entry in enumerate(transl_raw):
                if not isinstance(entry, list) or len(entry) < 3:
                    raise ConversionError(f"第 {frame_index} 帧 transl 需要 [x, y, z]。")
                transl_frames.append([finite(entry[0], "transl.x"), finite(entry[1], "transl.y"), finite(entry[2], "transl.z")])

    def split_sequence(value: Any, parser, context: str, single_test) -> tuple[list[Any], bool]:
        if single_test(value):
            return [parser(value, context)], True
        if not isinstance(value, list) or not value:
            raise ConversionError(f"{context} 为空或格式无效。")
        return [parser(entry, f"{context}[{index}]") for index, entry in enumerate(value)], False

    def body_single_test(value: Any) -> bool:
        if not isinstance(value, list):
            return False
        if value and all(isinstance(item, (int, float)) and not isinstance(item, bool) for item in value):
            return len(value) in (63, 69, 72)
        if len(value) in (21, 23, 24) and all(looks_like_rotation(item) for item in value):
            return True
        return False

    def global_single_test(value: Any) -> bool:
        return looks_like_rotation(value)

    global_frames = None
    if global_raw is not None:
        global_frames, global_single = split_sequence(global_raw, parse_rotation, "global_orient", global_single_test)
    else:
        global_single = False

    body_frames = None
    if body_raw is not None:
        body_frames, body_single = split_sequence(body_raw, parse_body_pose, "body_pose", body_single_test)
    else:
        body_single = False

    if global_frames is None and body_frames is None:
        raise ConversionError("输入缺少 global_orient / body_pose 或 rotations。")

    frame_count = max(
        len(transl_frames) if transl_frames is not None else 0,
        len(global_frames) if global_frames is not None else 0,
        len(body_frames) if body_frames is not None else 0,
    )
    if frame_count < 2:
        raise ConversionError("SMPL 输入关键帧过少：至少需要 2 帧。")
    if transl_frames is None:
        transl_out = None
    elif len(transl_frames) == 1:
        transl_out = transl_frames * frame_count
    elif len(transl_frames) == frame_count:
        transl_out = transl_frames
    else:
        raise ConversionError(f"transl 帧数 {len(transl_frames)} 与旋转帧数 {frame_count} 不一致。")

    frames: list[list[tuple[float, float, float, float]]] = []
    for frame_index in range(frame_count):
        if global_frames is None:
            root_rotation = quat_identity()
        elif global_single or len(global_frames) == 1:
            root_rotation = global_frames[0]
        elif len(global_frames) == frame_count:
            root_rotation = global_frames[frame_index]
        else:
            raise ConversionError(f"global_orient 帧数 {len(global_frames)} 与总帧数 {frame_count} 不一致。")
        if body_frames is None:
            body_rotations = [quat_identity() for _ in range(24)]
        elif body_single or len(body_frames) == 1:
            body_rotations = body_frames[0]
        elif len(body_frames) == frame_count:
            body_rotations = body_frames[frame_index]
        else:
            raise ConversionError(f"body_pose 帧数 {len(body_frames)} 与总帧数 {frame_count} 不一致。")
        rotations = list(body_rotations)
        rotations[0] = root_rotation
        frames.append(rotations)
    return fps, frames, transl_out


def parse_generic_rotation_frames(data: dict[str, Any], args: argparse.Namespace, key: str) -> tuple[float, list[list[tuple[float, float, float, float]]], list[list[float]] | None, str]:
    if args.fps is not None:
        fps_value: Any = args.fps
    else:
        fps_value = data.get("fps", data.get("frame_rate"))
    if fps_value is None:
        raise ConversionError("旋转输入缺少 fps（可通过 --fps 指定）。")
    fps = finite(fps_value, "fps")
    space = args.rotation_space
    if space == "auto":
        space = str(data.get("rotation_space", data.get("space", "local"))).lower()
    if space not in ("local", "global"):
        raise ConversionError(f"rotation_space={space} 不受支持（仅支持 local / global）。")

    frames_value = data.get(key)
    if frames_value is None and key == "frames":
        for alternative in ("joint_rotations", "rotations", "joints"):
            if isinstance(data.get(alternative), list):
                frames_value = data[alternative]
                break
    if not isinstance(frames_value, list) or len(frames_value) < 2:
        raise ConversionError("旋转输入缺少至少 2 帧的逐帧旋转数组。")
    transl_value = data.get("transl", data.get("translation", data.get("translations")))
    transl_frames = None
    if transl_value is not None:
        if isinstance(transl_value, list) and transl_value and all(isinstance(item, list) for item in transl_value):
            transl_frames = []
            for index, entry in enumerate(transl_value):
                if len(entry) < 3:
                    raise ConversionError(f"第 {index} 帧 transl 需要 [x, y, z]。")
                transl_frames.append([finite(entry[0], "transl.x"), finite(entry[1], "transl.y"), finite(entry[2], "transl.z")])
        else:
            raise ConversionError("transl 必须是逐帧 [x, y, z] 数组。")
    if transl_frames is not None and len(transl_frames) != len(frames_value):
        raise ConversionError("transl 帧数与旋转帧数不一致。")

    parsed_frames: list[list[tuple[float, float, float, float]]] = []
    for frame_index, frame_value in enumerate(frames_value):
        if isinstance(frame_value, dict):
            frame_space = str(frame_value.get("rotation_space", frame_value.get("space", space))).lower()
            rotations_value = frame_value.get("joints", frame_value.get("rotations", frame_value.get("joint_rotations")))
            if rotations_value is None and ("global_orient" in frame_value or "body_pose" in frame_value):
                parsed_frames.append(
                    parse_single_smpl_frame(
                        frame_value.get("global_orient"),
                        frame_value.get("body_pose"),
                        f"第 {frame_index} 帧",
                    )
                )
                continue
        else:
            frame_space = space
            rotations_value = frame_value
        del frame_space
        if not isinstance(rotations_value, list) or len(rotations_value) < 24:
            raise ConversionError(f"第 {frame_index} 帧需要 24 个关节旋转。")
        rotations = [parse_rotation(rotations_value[joint], f"第 {frame_index} 帧第 {joint} 个关节") for joint in range(24)]
        parsed_frames.append(rotations)
    # Per-frame mixed spaces are normalised after parsing against the top-level space.
    if space == "local" and any(isinstance(frame, dict) and str(frame.get("rotation_space", frame.get("space", "local"))).lower() == "global" for frame in frames_value):
        raise ConversionError("暂不支持逐帧混合 local/global；请统一 rotation_space。")
    return fps, parsed_frames, transl_frames, space


def npz_to_data(path: Path, args: argparse.Namespace) -> dict[str, Any]:
    try:
        import numpy as np  # type: ignore
    except ImportError:
        raise ConversionError("读取 .npz 需要可选依赖 numpy；JSON 输入仅用标准库即可。") from None
    with np.load(path, allow_pickle=False) as archive:
        keys = set(archive.files)
        if "global_orient" not in keys and "body_pose" not in keys and "rotations" not in keys and "joint_rotations" not in keys:
            raise ConversionError("NPZ 文件缺少 global_orient / body_pose / rotations 数组。")
        data: dict[str, Any] = {}
        transl = None
        for key in ("transl", "translation", "translations"):
            if key in keys:
                transl = np.asarray(archive[key])
                break
        if "fps" in keys:
            fps_array = np.asarray(archive["fps"])
            if fps_array.size >= 1:
                data["fps"] = float(fps_array.reshape(-1)[0])
        elif "frame_rate" in keys:
            data["frame_rate"] = float(np.asarray(archive["frame_rate"]).reshape(-1)[0])

        frame_count = int(transl.shape[0]) if transl is not None and transl.ndim >= 2 else 0

        def as_list(value: Any) -> Any:
            return np.asarray(value).tolist()

        if "global_orient" in keys:
            go = np.asarray(archive["global_orient"])
            if go.ndim == 4 and go.shape[1] == 1:
                go = go[:, 0]
            if go.ndim == 2 and go.shape == (3, 3) and frame_count > 1:
                data["global_orient"] = [go.tolist() for _ in range(frame_count)]
            elif go.ndim == 3 and go.shape[1:] == (3, 3) and go.shape[0] == 1 and frame_count > 1:
                data["global_orient"] = [go[0].tolist() for _ in range(frame_count)]
            else:
                data["global_orient"] = as_list(go)
        if "body_pose" in keys:
            bp = np.asarray(archive["body_pose"])
            if bp.ndim >= 2 and bp.shape[1] == 1 and (bp.ndim == 4 or (bp.ndim == 3 and bp.shape[2] in (63, 69, 72))):
                bp = bp[:, 0]
            if bp.ndim == 2 and bp.shape == (3, 3) and frame_count <= 1:
                # Unlikely body pose, let the generic parser report it.
                data["body_pose"] = bp.tolist()
            elif bp.ndim == 3 and bp.shape[0] == 1 and bp.shape[1] in (21, 23, 24) and frame_count > 1:
                data["body_pose"] = [bp[0].tolist() for _ in range(frame_count)]
            else:
                data["body_pose"] = as_list(bp)
        for key in ("rotations", "joint_rotations", "joints"):
            if key in keys:
                data[key] = as_list(archive[key])
        if transl is not None:
            tr = np.asarray(transl)
            if tr.ndim == 3 and tr.shape[1] == 1:
                tr = tr[:, 0]
            if tr.ndim == 2 and tr.shape == (3, 3) and frame_count == 3:
                # Ambiguous (3 frames of [x,y,z]) - keep as per-frame list.
                data["transl"] = as_list(tr)
            else:
                data["transl"] = as_list(tr)
        for key in ("fps", "frame_rate"):
            if key in data:
                break
        return data


def smpl_input_to_keyframes(
    fps: float,
    smpl_frames: list[list[tuple[float, float, float, float]]],
    transl: list[list[float]] | None,
    space: str,
    args: argparse.Namespace,
) -> list[dict[str, Any]]:
    keyframes: list[dict[str, Any]] = []
    origin_xz = None
    if transl is not None:
        origin_xz = [transl[0][0], transl[0][2]]
    for frame_index, rotations in enumerate(smpl_frames):
        if space == "global":
            absolute = {role: rotations[SMPL_ABSOLUTE_SOURCES[role]] for role in CORE_BONES}
            local = absolute_to_local(absolute)
        else:
            local = {}
            for role in CORE_BONES:
                sources = SMPL_LOCAL_SOURCES[role]
                combined = quat_identity()
                for source in sources:
                    combined = quat_mul(combined, rotations[source])
                local[role] = quat_normalize(combined, f"第 {frame_index} 帧 {role}")
        if transl is not None:
            tx, ty, tz = transl[frame_index]
            root_xz = [tx - origin_xz[0], tz - origin_xz[1]]
            hip_drop = max(0.0, min(2.0, REST_HIP_HEIGHT - ty))
        else:
            root_xz = [0.0, 0.0]
            hip_drop = compute_hip_drop(local)
        keyframes.append(
            {
                "rotations": local,
                "hip_drop": hip_drop,
                "root_xz": root_xz,
            }
        )
    loop_blend_keyframes(keyframes, args.blend_fraction)
    return keyframes


def convert_smpl(args: argparse.Namespace) -> None:
    input_path = Path(args.input)
    suffix = input_path.suffix.lower()
    if suffix == ".npz":
        data = npz_to_data(input_path, args)
    else:
        try:
            data = json.loads(input_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as error:
            raise ConversionError(f"无法读取 SMPL 输入文件：{error}") from None
        if not isinstance(data, dict):
            raise ConversionError("SMPL 输入顶层必须是 JSON 对象。")
    metadata = normalize_metadata(data.get("metadata"), {"export_tool": "tools/motion-export", "source_format": "smpl24"})
    if "global_orient" in data or "body_pose" in data or "smpl_params" in data:
        fps, smpl_frames, transl = parse_smpl_arrays(data, args)
        space = "local"
    elif "frames" in data:
        fps, smpl_frames, transl, space = parse_generic_rotation_frames(data, args, "frames")
    elif "rotations" in data or "joint_rotations" in data or "joints" in data:
        key = "rotations" if "rotations" in data else ("joint_rotations" if "joint_rotations" in data else "joints")
        fps, smpl_frames, transl, space = parse_generic_rotation_frames(data, args, key)
    else:
        raise ConversionError("SMPL 输入需要 global_orient/body_pose、frames 或 rotations/joint_rotations 字段。")
    if args.fps is not None:
        fps = finite(args.fps, "fps")
    keyframes = smpl_input_to_keyframes(fps, smpl_frames, transl, space, args)
    document = build_clip_document(fps, keyframes, metadata)
    output_path = Path(args.output)
    write_clip(document, output_path)
    drivers = len(document["kinematic_template"]["drivers"])
    print(f"已生成 {output_path}：{len(keyframes)} 帧，{fps:.2f} fps，{drivers} 个驱动关节")


def add_common_fps(parser: argparse.ArgumentParser) -> None:
    parser.add_argument("--fps", type=float, default=None, help="覆盖输入文件中的帧率")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="将外部 3D 动作导出转换为 raiden-health .rmotion 动作文件（schema_version: 1）。")
    subparsers = parser.add_subparsers(dest="command", required=True)

    keypoints = subparsers.add_parser("keypoints", help="模式 A：3D 关节点 JSON（COCO-17 / H36M-17）")
    keypoints.add_argument("--input", required=True, help="原始 3D 关节点 JSON 路径")
    keypoints.add_argument("--output", required=True, help="输出 .rmotion 路径")
    keypoints.add_argument("--layout", default="auto", help="coco17 / h36m17 / auto")
    keypoints.add_argument("--crop", default=None, help="裁剪帧区间 START:END（含首尾）")
    keypoints.add_argument("--cycle", default=None, help="显式单周期帧区间 START:END（含首尾）")
    keypoints.add_argument("--metadata", action="append", help="附加元数据 KEY=VALUE，可重复")
    keypoints.add_argument("--cli", default=None, help="raiden-motion-cli 可执行文件路径")
    add_common_fps(keypoints)
    keypoints.set_defaults(handler=convert_keypoints)

    smpl = subparsers.add_parser("smpl", help="模式 B：GVHMR / SMPL 24 关节旋转（JSON / NPZ）")
    smpl.add_argument("--input", required=True, help="输入 JSON 或 NPZ 路径")
    smpl.add_argument("--output", required=True, help="输出 .rmotion 路径")
    smpl.add_argument("--rotation-space", choices=["auto", "local", "global"], default="auto", help="24 关节旋转是局部（默认）或全局")
    smpl.add_argument("--blend-fraction", type=float, default=0.10, help="首尾循环混合比例（默认 0.10）")
    add_common_fps(smpl)
    smpl.set_defaults(handler=convert_smpl)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        args.handler(args)
    except ConversionError as error:
        print(f"转换失败：{error}", file=sys.stderr)
        return 1
    except OSError as error:
        print(f"转换失败：文件读写未完成（{error}）。", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
