#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Tests for the unified build and test manifest modes of verify-freecad-parametric.py."""

from __future__ import annotations

import importlib.util
import io
import json
import os
import subprocess
import sys
import tempfile
import textwrap
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

from scripts import ci_cargo


SCRIPT = Path(__file__).with_name("verify-freecad-parametric.py")
SPEC = importlib.util.spec_from_file_location("verify_freecad_parametric", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
MODULE = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = MODULE
SPEC.loader.exec_module(MODULE)


def artifact(package: str, kind: str, name: str, executable: str | None, *, test: bool) -> str:
    return json.dumps({
        "reason": "compiler-artifact",
        "package_id": f"path+file:///w/crates/{package}#{package}@0.7.11",
        "manifest_path": f"/w/crates/{package}/Cargo.toml",
        "target": {"kind": [kind], "name": name},
        "profile": {"test": test},
        "executable": executable,
    })


class BuildManifestTests(unittest.TestCase):
    def test_parse_build_manifest_selects_expected_artifacts(self) -> None:
        lines = "\n".join([
            "not json",
            artifact("cadmpeg", "bin", "cadmpeg", "/t/cadmpeg-test", test=True),
            artifact("cadmpeg", "bin", "cadmpeg", "/t/cadmpeg", test=False),
            artifact("cadmpeg", "test", "integration", "/t/integration-1", test=True),
            artifact("cadmpeg-codec-freecad", "lib", "cadmpeg_codec_freecad", "/t/freecad-1", test=True),
            artifact("cadmpeg-codec-freecad", "example", "interop_outputs", "/t/interop_outputs", test=False),
            artifact("cadmpeg-codec-freecad", "example", "source_less", "/t/source_less", test=False),
            artifact("cadmpeg-codec-freecad", "example", "fcstd-profile", "/t/fcstd-profile", test=False),
            artifact("cadmpeg-ir", "lib", "cadmpeg_ir", None, test=False),
        ])
        self.assertEqual(
            MODULE.parse_build_manifest(lines, ci_cargo.package_name),
            {
                "cadmpeg": "/t/cadmpeg",
                "interop_outputs": "/t/interop_outputs",
                "source_less": "/t/source_less",
                "freecad_lib": "/t/freecad-1",
                "integration": "/t/integration-1",
            },
        )

    def test_parse_build_manifest_rejects_missing_artifact(self) -> None:
        lines = artifact("cadmpeg", "bin", "cadmpeg", "/t/cadmpeg", test=False)
        with self.assertRaisesRegex(ValueError, "missing expected build artifacts"):
            MODULE.parse_build_manifest(lines, ci_cargo.package_name)

    def test_build_manifest_wires_rustc_lock_when_ram_known(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            executables = {}
            for key in MODULE.MANIFEST_ARTIFACTS:
                path = root / key
                path.write_text("", encoding="utf-8")
                executables[key] = str(path)
            manifest_path = root / "out" / "manifest.json"
            test_stdout = "\n".join([
                artifact("cadmpeg", "bin", "cadmpeg", executables["cadmpeg"], test=False),
                artifact("cadmpeg", "test", "integration", executables["integration"], test=True),
                artifact("cadmpeg-codec-freecad", "lib", "cadmpeg_codec_freecad", executables["freecad_lib"], test=True),
            ])
            example_stdout = "\n".join([
                artifact("cadmpeg-codec-freecad", "example", "interop_outputs", executables["interop_outputs"], test=False),
                artifact("cadmpeg-codec-freecad", "example", "source_less", executables["source_less"], test=False),
            ])
            captured: list[tuple[list[str], dict[str, str] | None, Path]] = []

            def fake_run(cmd, **kwargs):
                captured.append((cmd, kwargs["env"], kwargs["cwd"]))
                if sys.platform != "win32" and len(captured) == 1:
                    log = Path(kwargs["env"]["CI_RUSTC_LOG"])
                    log.write_text(
                        "start\tcadmpeg_ir\tlib\t7.50\t30\t\t\tfalse\t0.5\t\t15\tfreecad\n"
                        "finish\tcadmpeg_ir\tlib\t7.50\t30\t6.00\t0\tfalse\t0.5\t10.0\t15\tfreecad\n",
                        encoding="utf-8",
                    )
                stdout = test_stdout if len(captured) == 1 else example_stdout
                return subprocess.CompletedProcess(cmd, 0, stdout=stdout)

            buf = io.StringIO()
            runner_temp = root / "runner-temp"
            with patch.dict(
                os.environ,
                {"CI_RUNNER_RAM_GIB": "15", "RUNNER_TEMP": str(runner_temp)},
                clear=False,
            ):
                os.environ.pop("CI_RUSTC_LOG", None)
                with patch.object(MODULE.subprocess, "run", side_effect=fake_run):
                    with redirect_stdout(buf):
                        MODULE.build_manifest(manifest_path)

            self.assertEqual(json.loads(manifest_path.read_text(encoding="utf-8")), executables)
            self.assertEqual(
                [item[0] for item in captured],
                [[*command, "--message-format=json-render-diagnostics"]
                 for command in MODULE.UNIFIED_BUILD_COMMANDS],
            )
            for _, env, cwd in captured:
                self.assertEqual(cwd, MODULE.ROOT)
                if sys.platform != "win32":
                    self.assertEqual(env["RUSTC_WRAPPER"], str(ci_cargo.low_ram_rustc_wrapper()))
                    self.assertEqual(env["CI_RUSTC_MEMORY_GIB"], str(15 - ci_cargo.RESERVED_RAM_GIB))
                    lock_dir = Path(env["CI_RUSTC_LOCK_FILE"]).parent
                    log_path = Path(env["CI_RUSTC_LOG"])
                    self.assertFalse(lock_dir.exists())
                    self.assertFalse(log_path.resolve().is_relative_to(lock_dir.resolve()))
                    self.assertTrue(log_path.is_file())
            if sys.platform != "win32":
                self.assertIn("rustc memory budget: 1 units", buf.getvalue())
                self.assertIn("[telemetry] start\tcadmpeg_ir\tlib", buf.getvalue())


class RunTestManifestTests(unittest.TestCase):
    def _fake_runner(self, path: Path, passed: int = 1) -> str:
        path.write_text(
            f"#!{sys.executable}\n" + textwrap.dedent(f"""\
                import json, os, sys
                print(json.dumps({{
                    "arg": sys.argv[1],
                    "cwd": os.getcwd(),
                    "freecad_cli": os.environ.get("FREECAD_CLI"),
                    "bin_exe": os.environ.get("CARGO_BIN_EXE_cadmpeg"),
                }}))
                print("test result: ok. {passed} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out")
            """),
            encoding="utf-8",
        )
        path.chmod(0o755)
        return str(path)

    def test_run_test_manifest_invokes_prebuilt_binaries(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cli = root / "freecadcmd"
            cli.write_text("", encoding="utf-8")
            cadmpeg = root / "cadmpeg"
            cadmpeg.write_text("", encoding="utf-8")
            manifest = {
                "cadmpeg": str(cadmpeg),
                "freecad_lib": self._fake_runner(root / "freecad_lib"),
                "integration": self._fake_runner(root / "integration"),
            }
            manifest_path = root / "manifest.json"
            manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
            buf = io.StringIO()
            with redirect_stdout(buf):
                MODULE.run_test_manifest(cli, manifest_path)
            records = [
                json.loads(line)
                for line in buf.getvalue().splitlines()
                if line.startswith("{")
            ]
            self.assertEqual(len(records), len(MODULE.TEST_SELECTIONS))
            for record, (key, rel_cwd, selection) in zip(records, MODULE.TEST_SELECTIONS):
                self.assertEqual(record["arg"], selection)
                self.assertEqual(Path(record["cwd"]).resolve(), (MODULE.ROOT / rel_cwd).resolve())
                self.assertEqual(record["freecad_cli"], str(cli))
                self.assertEqual(record["bin_exe"], str(cadmpeg) if key == "integration" else None)

    def test_run_test_manifest_rejects_zero_passed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cli = root / "freecadcmd"
            cli.write_text("", encoding="utf-8")
            cadmpeg = root / "cadmpeg"
            cadmpeg.write_text("", encoding="utf-8")
            manifest = {
                "cadmpeg": str(cadmpeg),
                "freecad_lib": self._fake_runner(root / "freecad_lib", passed=0),
                "integration": self._fake_runner(root / "integration", passed=1),
            }
            manifest_path = root / "manifest.json"
            manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
            with redirect_stdout(io.StringIO()):
                with self.assertRaisesRegex(ValueError, "test selection failed"):
                    MODULE.run_test_manifest(cli, manifest_path)


if __name__ == "__main__":
    unittest.main()
