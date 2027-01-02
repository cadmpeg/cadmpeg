#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Tests for scripts/check-part-isolation.py."""

from __future__ import annotations

import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest
from contextlib import redirect_stdout

SCRIPT_PATH = Path(__file__).resolve().with_name("check-part-isolation.py")
_SPEC = importlib.util.spec_from_file_location("check_part_isolation", SCRIPT_PATH)
assert _SPEC is not None and _SPEC.loader is not None
MODULE = importlib.util.module_from_spec(_SPEC)
import sys
sys.modules["check_part_isolation"] = MODULE
_SPEC.loader.exec_module(MODULE)


class PartIsolationAuditTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def write(self, rel: str, content: str) -> None:
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")

    def run_cli(self, *extra: str) -> tuple[int, str]:
        buf = io.StringIO()
        with redirect_stdout(buf):
            code = MODULE.main(["--root", str(self.root), *extra])
        return code, buf.getvalue()

    def test_detects_missing_run_part_and_ignores_comments_strings_and_tests(self) -> None:
        self.write(
            "crates/cadmpeg-codec-unisolated/src/container.rs",
            "use cadmpeg_container::ArchiveSnapshot;\n"
            "pub fn open() { let _ = ctx.begin_expand(spec); }\n",
        )
        self.write(
            "crates/cadmpeg-codec-isolated/src/container.rs",
            "use cadmpeg_container::CompoundSnapshot;\n"
            "pub fn open() { let _ = ctx.run_part(|| ctx.give_up_part(p, c, e)); }\n",
        )
        self.write(
            "crates/cadmpeg-codec-clean/src/lib.rs",
            "// ctx.begin_expand(spec) ArchiveSnapshot\n"
            'const MSG: &str = "CompoundSnapshot give_up_part()";\n'
            "/* ctx.begin_expand(x) */\n"
            'const RAW: &str = r#"ArchiveSnapshot"#;\n'
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    use cadmpeg_container::ArchiveSnapshot;\n"
            "    fn helper() { let _ = ctx.begin_expand(spec); }\n"
            "}\n",
        )
        self.write(
            "crates/cadmpeg-codec-clean/src/foo_tests.rs",
            "use cadmpeg_container::ArchiveSnapshot;\n",
        )
        self.write(
            "crates/cadmpeg-codec-clean/src/tests/mod.rs",
            "use cadmpeg_container::CompoundSnapshot;\n",
        )

        # Advisory mode exits 0 and reports only the unisolated codec.
        code, out = self.run_cli("--json")
        self.assertEqual(code, 0)
        data = json.loads(out)
        self.assertEqual(data["status"], "advisory")
        self.assertEqual(data["total_codecs"], 3)
        self.assertEqual([item["crate"] for item in data["multi_part_without_run_part"]], ["cadmpeg-codec-unisolated"])
        self.assertEqual(
            data["multi_part_without_run_part"][0]["triggers"],
            {"ArchiveSnapshot": 1, "begin_expand": 1},
        )
        self.assertEqual([item["crate"] for item in data["multi_part_with_run_part"]], ["cadmpeg-codec-isolated"])

        # Strict mode exits 1 while any unisolated multi-part codec remains.
        strict_code, strict_out = self.run_cli("--strict")
        self.assertEqual(strict_code, 1)
        self.assertIn("cadmpeg-codec-unisolated", strict_out)

        # Filtering to the isolated codec succeeds even under --strict.
        filtered_code, filtered_out = self.run_cli("--strict", "--crate", "cadmpeg-codec-isolated")
        self.assertEqual(filtered_code, 0)
        self.assertIn("0 multi-part without run_part", filtered_out)

    def test_distinguishes_run_part_definition_from_call(self) -> None:
        self.write(
            "crates/cadmpeg-codec-fake/src/lib.rs",
            "fn run_part() {}\n"
            "pub fn decode() { let _ = ctx.give_up_part(p, c, e); }\n",
        )
        code, out = self.run_cli("--strict", "--json")
        self.assertEqual(code, 1)
        data = json.loads(out)
        self.assertEqual([item["crate"] for item in data["multi_part_without_run_part"]], ["cadmpeg-codec-fake"])


if __name__ == "__main__":
    unittest.main()
