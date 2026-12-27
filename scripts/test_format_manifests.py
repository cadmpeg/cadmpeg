#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``format_manifests.py``."""

import tempfile
import unittest
from pathlib import Path

import format_manifests

READER = """id = "zz"
name = "Zed"
scopes = ["zz", "zed"]
codec = "ZzCodec"
extensions = ["zz"]
"""
WRITER = """id = "3a"
name = "Three A"
scopes = ["3a"]
codec = "ThreeACodec"
extensions = ["3a", "3b"]
requires = ["zz"]

[write]
extensions = ["3a"]
binary = true
"""


def held(**manifests):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        for crate, text in manifests.items():
            path = root / "crates" / f"cadmpeg-codec-{crate}"
            path.mkdir(parents=True)
            (path / "Cargo.toml").touch()
            if text is not None:
                (path / "format.toml").write_text(text, encoding="utf-8")
        return format_manifests.formats(root)


class FormatManifests(unittest.TestCase):
    def test_a_format_becomes_one_row_of_each_table(self) -> None:
        both = held(zz=READER, a=WRITER)
        self.assertEqual([form.id for form in both], ["3a", "zz"])
        rows = format_manifests.descriptors(both)
        self.assertIn('writable!(THREE_A, THREE_A_OUTPUT, cadmpeg_ir::format_id!("3a")', rows)
        self.assertIn('reader!(ZZ, cadmpeg_ir::format_id!("zz"), &["zz"], '
                      "|| Box::new(cadmpeg_codec_zz::ZzCodec));", rows)
        text = "\n".join((
            "default = [", "  # generated: default formats", "  # /generated: default formats", "]",
            "# generated: format features", 'old = ["gone"]', "# /generated: format features",
            "# generated: format crates", "# /generated: format crates", "",
        ))
        manifest = format_manifests.registry(text, both)
        self.assertIn('3a = ["_binary", "dep:cadmpeg-codec-a", "zz"]\n', manifest)
        self.assertIn('zz = ["_reader", "dep:cadmpeg-codec-zz"]\n', manifest)
        self.assertNotIn("gone", manifest)
        self.assertEqual(manifest, format_manifests.registry(manifest, both))

    def test_a_codec_built_by_hand_keeps_its_place_in_the_list(self) -> None:
        rows = format_manifests.descriptors(held(zz=READER + "built_by_hand = true\n"))
        self.assertNotIn("reader!", rows)
        self.assertIn("    &super::ZZ,", rows)

    def test_a_codec_without_a_manifest_or_with_an_unknown_key_is_refused(self) -> None:
        with self.assertRaisesRegex(ValueError, "no format.toml in cadmpeg-codec-b"):
            held(zz=READER, b=None)
        with self.assertRaisesRegex(ValueError, "unknown keys"):
            held(zz=READER + 'extension = "zz"\n')

    def test_the_committed_tables_are_current(self) -> None:
        for path, text in format_manifests.tables().items():
            now = (format_manifests.ROOT / path).read_text(encoding="utf-8")
            self.assertEqual(format_manifests.tokens(now), format_manifests.tokens(text), path)


if __name__ == "__main__":
    unittest.main()
