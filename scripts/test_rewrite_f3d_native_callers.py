#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Tests for `scripts/rewrite-f3d-native-callers.py`."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("rewrite-f3d-native-callers.py")
SPEC = importlib.util.spec_from_file_location("rewrite_f3d_native_callers", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
MOD = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = MOD
SPEC.loader.exec_module(MOD)


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


class RewriteF3dNativeCallersTests(unittest.TestCase):
    def test_rewrites_grouped_imports_aliases_and_preserves_non_moved(self) -> None:
        source = (
            "use crate::{\n"
            "    ids::{native_scope_matches, native_stream},\n"
            "    loss::F3dLossCode,\n"
            "    native::F3dNative,\n"
            "};\n"
            "use crate::{design, history, ids, records};\n"
            "use crate::records::feature::scope::DesignFeatureKind as Kind;\n"
            "use crate::scoped;\n"
            "use crate::ids;\n"
            "#[cfg(test)]\n"
            "use crate::{bytes, loss};\n"
            "fn demo(x: crate::records::Foo, y: crate::loss::F3dLossCode) {}\n"
            'const SAMPLE: &str = "crate::records::Unchanged";\n'
            "// crate::records::CommentUnchanged\n"
            "/// Doc link [`crate::ids::nested_occurrence_id`] stays linked.\n"
        )
        updated = MOD.rewrite(source, ("history", "owners"))
        self.assertIn(
            "use cadmpeg_f3d_native::{ids::{native_scope_matches, native_stream}, native::F3dNative};\n"
            "use crate::loss::F3dLossCode;\n",
            updated,
        )
        self.assertIn(
            "use cadmpeg_f3d_native::{ids, records};\n"
            "use crate::{design, history};\n",
            updated,
        )
        self.assertIn("use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind as Kind;", updated)
        self.assertIn("use cadmpeg_f3d_native::scoped;", updated)
        self.assertNotIn("use cadmpeg_f3d_native::ids;", updated)
        self.assertIn(
            "#[cfg(test)]\n"
            "use cadmpeg_f3d_native::bytes;\n"
            "#[cfg(test)]\n"
            "use crate::loss;\n",
            updated,
        )
        self.assertIn("fn demo(x: cadmpeg_f3d_native::records::Foo, y: crate::loss::F3dLossCode) {}", updated)
        # Struct field init with no space after `:` still rewrites `crate::`.
        compact = "let s = S { placement:crate::records::Foo, other:foo::super::records::Bar };\n"
        self.assertEqual(
            MOD.rewrite(compact, ("design",)),
            "let s = S { placement:cadmpeg_f3d_native::records::Foo, other:foo::super::records::Bar };\n",
        )
        self.assertIn('const SAMPLE: &str = "crate::records::Unchanged";', updated)
        self.assertIn("// crate::records::CommentUnchanged", updated)
        self.assertIn("/// Doc link [`cadmpeg_f3d_native::ids::nested_occurrence_id`] stays linked.", updated)
        # Idempotent rerun
        self.assertEqual(MOD.rewrite(updated, ("history", "owners")), updated)

    def test_super_resolution_rewrites_root_targets_and_leaves_local_modules(self) -> None:
        components = (
            "fn f() {\n"
            "    let _ = super::super::records::feature::assembly::ITEM;\n"
            "    let _ = super::assembly::LOCAL;\n"
            "}\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    fn g() {\n"
            "        let _ = super::super::records::NotRoot;\n"
            "        let _ = super::super::super::records::IsRoot;\n"
            "    }\n"
            "}\n"
        )
        rewritten = MOD.rewrite(components, ("design", "components"))
        self.assertIn("cadmpeg_f3d_native::records::feature::assembly::ITEM", rewritten)
        self.assertIn("super::assembly::LOCAL", rewritten)
        self.assertIn("super::super::records::NotRoot", rewritten)
        self.assertIn("cadmpeg_f3d_native::records::IsRoot", rewritten)

        local_depth_2 = (
            "use super::records::Records;\n"
            "fn h() { let _ = super::ids(&records); }\n"
        )
        local_depth_3 = "use super::super::records::BodySlotIndex;\n"
        self.assertEqual(MOD.rewrite(local_depth_2, ("design_v11", "state_picks")), local_depth_2)
        self.assertEqual(MOD.rewrite(local_depth_3, ("design_v11", "state_picks", "body_identity")), local_depth_3)

        grouped_super = "use super::super::{loss::F3dLossCode, records::Foo};\n"
        self.assertEqual(
            MOD.rewrite(grouped_super, ("design", "components")),
            "use cadmpeg_f3d_native::records::Foo;\nuse super::super::loss::F3dLossCode;\n",
        )

    def test_cli_removes_bridge_and_is_idempotent(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write(
                root,
                "crates/cadmpeg-codec-f3d/src/lib.rs",
                "mod design;\n\n"
                "// Temporary private bridge for WP-8 PR 1; removed in WP-8 PR 2 when staying\n"
                "// callers are rewritten to import `cadmpeg_f3d_native` directly.\n"
                "use cadmpeg_f3d_native::{bytes, history_records, ids, native, records, scoped};\n\n"
                "use cadmpeg_core::CodecError;\n",
            )
            write(
                root,
                "crates/cadmpeg-codec-f3d/src/design/components.rs",
                "use crate::records::Item;\n"
                "fn run() { let _ = super::super::records::Other; }\n",
            )
            write(
                root,
                "crates/cadmpeg-codec-f3d/src/design_v11/gaps.rs",
                "use super::records::Records;\n",
            )

            self.assertEqual(MOD.main(["--root", str(root), "--check"]), 1)
            self.assertEqual(MOD.main(["--root", str(root)]), 0)
            self.assertEqual(MOD.main(["--root", str(root), "--check"]), 0)
            self.assertEqual(MOD.main(["--root", str(root)]), 0)

            lib_rs = (root / "crates/cadmpeg-codec-f3d/src/lib.rs").read_text(encoding="utf-8")
            self.assertNotIn("Temporary private bridge", lib_rs)
            self.assertNotIn("use cadmpeg_f3d_native::", lib_rs)
            self.assertIn("mod design;\n\nuse cadmpeg_core::CodecError;\n", lib_rs)

            comp = (root / "crates/cadmpeg-codec-f3d/src/design/components.rs").read_text(encoding="utf-8")
            self.assertEqual(
                comp,
                "use cadmpeg_f3d_native::records::Item;\n"
                "fn run() { let _ = cadmpeg_f3d_native::records::Other; }\n",
            )

            gaps = (root / "crates/cadmpeg-codec-f3d/src/design_v11/gaps.rs").read_text(encoding="utf-8")
            self.assertEqual(gaps, "use super::records::Records;\n")

    def test_deduplicates_only_when_unattributed_and_skips_non_moved_groups(self) -> None:
        source = (
            "use cadmpeg_f3d_native::ids::RecordId;\n"
            "use crate::ids::RecordId;\n"
            "use crate::{design, loss};\n"
            "#[cfg(feature = \"a\")]\n"
            "use crate::records::Item;\n"
            "#[cfg(feature = \"b\")]\n"
            "use crate::records::Item;\n"
        )
        updated = MOD.rewrite(source, ("foo",))
        self.assertEqual(
            updated,
            "use cadmpeg_f3d_native::ids::RecordId;\n"
            "use crate::{design, loss};\n"
            "#[cfg(feature = \"a\")]\n"
            "use cadmpeg_f3d_native::records::Item;\n"
            "#[cfg(feature = \"b\")]\n"
            "use cadmpeg_f3d_native::records::Item;\n",
        )


if __name__ == "__main__":
    unittest.main()
