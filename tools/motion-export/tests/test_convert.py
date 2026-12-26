#!/usr/bin/env python3
"""Pure-synthetic end-to-end tests for tools/motion-export/rmotion_convert.py.

Run with:
    python -m unittest discover -s tools/motion-export/tests -v
"""

from __future__ import annotations

import json
import math
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
if hasattr(sys.stderr, "reconfigure"):
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

TOOLS_DIR = Path(__file__).resolve().parents[1]
SCRIPT = TOOLS_DIR / "rmotion_convert.py"
TESTS_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(TESTS_DIR))
sys.path.insert(0, str(TOOLS_DIR))

import rmotion_convert as conv  # noqa: E402
import synthetic  # noqa: E402


def script_command(mode: str, input_path: Path, output_path: Path, extra: list[str] | None = None) -> list[str]:
    command = [sys.executable, str(SCRIPT), mode, "--input", str(input_path), "--output", str(output_path)]
    cli = os.environ.get("RAIDEN_MOTION_CLI")
    if cli and mode == "keypoints":
        command += ["--cli", cli]
    if extra:
        command += extra
    return command


def run_conversion(mode: str, input_path: Path, output_path: Path, extra: list[str] | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(script_command(mode, input_path, output_path, extra), capture_output=True, text=True, encoding="utf-8", errors="replace")


def quat_angle_degrees(a: tuple[float, float, float, float], b: tuple[float, float, float, float]) -> float:
    dot = abs(a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3])
    dot = max(-1.0, min(1.0, dot))
    return math.degrees(2.0 * math.acos(dot))


def loop_seam_degrees(document: dict) -> float:
    first = document["keyframes"][0]["rotations"]
    last = document["keyframes"][-1]["rotations"]
    first_abs = conv.local_to_absolute({role: tuple(first[role]) for role in conv.CORE_BONES})
    last_abs = conv.local_to_absolute({role: tuple(last[role]) for role in conv.CORE_BONES})
    return max(quat_angle_degrees(first_abs[role], last_abs[role]) for role in conv.CORE_BONES)


class ConvertTestCase(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.temp = tempfile.TemporaryDirectory(prefix="rmotion-convert-test-")
        cls.directory = Path(cls.temp.name)
        cls.inputs = cls.directory / "inputs"
        synthetic.write_fixtures(cls.inputs)

    @classmethod
    def tearDownClass(cls) -> None:
        cls.temp.cleanup()

    def assert_valid_document(self, document: dict, *, expected_frames: int) -> None:
        self.assertEqual(document["schema_version"], 1)
        self.assertEqual(len(document["keyframes"]), expected_frames)
        self.assertAlmostEqual(document["cycle_seconds"], (expected_frames - 1) / document["fps"], places=4)
        for frame_index, keyframe in enumerate(document["keyframes"]):
            self.assertEqual(set(keyframe["rotations"].keys()), set(conv.CORE_BONES))
            self.assertTrue(math.isfinite(keyframe["hip_drop"]))
            self.assertTrue(all(math.isfinite(value) for value in keyframe["root_xz"]))
            for role, quat in keyframe["rotations"].items():
                self.assertEqual(len(quat), 4)
                self.assertTrue(all(math.isfinite(component) for component in quat))
                length_sq = sum(component * component for component in quat)
                self.assertAlmostEqual(length_sq, 1.0, places=3, msg=f"frame {frame_index} {role}")
        seam = loop_seam_degrees(document)
        self.assertLess(seam, 3.0, f"loop seam {seam} deg")
        template = document["kinematic_template"]
        self.assertEqual(template["phase_sample_count"], 65)
        self.assertGreater(len(template["drivers"]), 0)
        self.assertTrue(math.isfinite(template["cycle_seconds"]))
        for driver in template["drivers"]:
            self.assertIn(driver["role"], conv.CORE_BONES)
            self.assertEqual(len(driver["reference_curve"]), 65)
            self.assertTrue(all(math.isfinite(value) for value in driver["reference_curve"]))
            self.assertGreaterEqual(driver["amplitude_rad"], 0.0)
            self.assertGreater(driver["peak_threshold_rad"], driver["valley_threshold_rad"])

    def test_coco17_keypoints_convert_through_rust_cli(self) -> None:
        output = self.directory / "coco17.rmotion"
        process = run_conversion("keypoints", self.inputs / "coco17.json", output)
        self.assertEqual(process.returncode, 0, process.stderr)
        document = json.loads(output.read_text(encoding="utf-8"))
        self.assert_valid_document(document, expected_frames=len(document["keyframes"]))
        self.assertGreaterEqual(len(document["keyframes"]), 8)
        self.assertEqual(document["metadata"].get("source_layout"), "coco17")
        self.assertEqual(document["metadata"].get("export_tool"), "tools/motion-export")

    def test_h36m17_keypoints_convert_through_rust_cli(self) -> None:
        output = self.directory / "h36m17.rmotion"
        process = run_conversion("keypoints", self.inputs / "h36m17.json", output)
        self.assertEqual(process.returncode, 0, process.stderr)
        document = json.loads(output.read_text(encoding="utf-8"))
        self.assert_valid_document(document, expected_frames=len(document["keyframes"]))
        self.assertEqual(document["metadata"].get("source_layout"), "h36m17")

    def test_keypoint_cli_options_crop_cycle_and_metadata(self) -> None:
        output = self.directory / "coco17_explicit.rmotion"
        process = run_conversion(
            "keypoints",
            self.inputs / "coco17.json",
            output,
            ["--cycle", "0:90", "--metadata", "name=合成动作"],
        )
        self.assertEqual(process.returncode, 0, process.stderr)
        document = json.loads(output.read_text(encoding="utf-8"))
        self.assert_valid_document(document, expected_frames=91)
        self.assertEqual(document["metadata"].get("name"), "合成动作")

    def test_smpl_local_global_and_gvhmer_formats_convert(self) -> None:
        cases = [
            ("smpl_local.json", []),
            ("smpl_global.json", []),
            ("smpl_gvhmer.json", []),
        ]
        for filename, extra in cases:
            with self.subTest(filename=filename):
                output = self.directory / filename.replace(".json", ".rmotion")
                process = run_conversion("smpl", self.inputs / filename, output, extra)
                self.assertEqual(process.returncode, 0, process.stderr)
                document = json.loads(output.read_text(encoding="utf-8"))
                self.assert_valid_document(document, expected_frames=synthetic.FRAME_COUNT)
                self.assertEqual(document["metadata"].get("export_tool"), "tools/motion-export")

    def test_smpl_accepts_rotation_matrices_and_quaternions(self) -> None:
        # A small two-frame loop encoded as quaternion matrices should parse.
        matrix_document = {
            "fps": 10.0,
            "rotation_space": "local",
            "frames": [],
        }
        for phase in (0.0, 0.5, 1.0):
            rotations = synthetic.smpl_local_rotations(phase)
            matrices = []
            for quat in rotations:
                x, y, z, w = quat
                matrices.append(
                    [
                        [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
                        [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
                        [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
                    ]
                )
            matrix_document["frames"].append({"rotations": matrices, "transl": [0.0, 0.88, 0.0]})
        input_path = self.directory / "smpl_matrices.json"
        input_path.write_text(json.dumps(matrix_document), encoding="utf-8")
        output = self.directory / "smpl_matrices.rmotion"
        process = run_conversion("smpl", input_path, output)
        self.assertEqual(process.returncode, 0, process.stderr)
        document = json.loads(output.read_text(encoding="utf-8"))
        self.assert_valid_document(document, expected_frames=3)

    def test_invalid_inputs_report_chinese_reasons(self) -> None:
        bad_json = self.directory / "bad.json"
        bad_json.write_text("{ not json", encoding="utf-8")
        process = run_conversion("smpl", bad_json, self.directory / "bad.rmotion")
        self.assertNotEqual(process.returncode, 0)
        self.assertIn("转换失败", process.stderr)

        missing_fps = self.directory / "missing_fps.json"
        missing_fps.write_text(json.dumps({"frames": []}), encoding="utf-8")
        process = run_conversion("keypoints", missing_fps, self.directory / "missing_fps.rmotion")
        self.assertNotEqual(process.returncode, 0)
        self.assertIn("fps", process.stderr)

        short_keypoints = self.directory / "short.json"
        short_keypoints.write_text(
            json.dumps({"format": "coco17", "fps": 30, "frames": [{"positions": [[0, 0, 0]]}]}),
            encoding="utf-8",
        )
        process = run_conversion("keypoints", short_keypoints, self.directory / "short.rmotion")
        self.assertNotEqual(process.returncode, 0)
        self.assertIn("17", process.stderr)

        one_frame = self.directory / "one_frame.json"
        one_frame.write_text(
            json.dumps({"fps": 30, "frames": [{"rotations": synthetic.smpl_local_rotations(0.0)}]}),
            encoding="utf-8",
        )
        process = run_conversion("smpl", one_frame, self.directory / "one_frame.rmotion")
        self.assertNotEqual(process.returncode, 0)
        self.assertIn("至少 2 帧", process.stderr)


if __name__ == "__main__":
    unittest.main()
