# SPDX-License-Identifier: Apache-2.0
"""Tests for scripts/move-f3d-native-tests.py."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parent / "move-f3d-native-tests.py"
SPEC = importlib.util.spec_from_file_location("move_f3d_native_tests", SCRIPT)
assert SPEC and SPEC.loader
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


class MoveF3dNativeTests(unittest.TestCase):
    def _seed(self, root: Path) -> None:
        src = root / "crates/cadmpeg-codec-f3d/src"
        files = {
            "integration_tests.rs": "// root\n",
            "records/feature/path_features/pipe.rs": "pub(crate) struct PipeIndex;\n\n#[cfg(test)]\nmod tests;\n",
            "records/feature/path_features/pipe/tests.rs": "use super::PipeIndex;\n#[test]\nfn p() {}\n",
            "records/topology/sketch_profile.rs": "pub(crate) struct X;\n\n#[cfg(test)]\nmod tests;\n",
            "records/topology/sketch_profile/tests.rs": "fn s(operand: super::DesignSketchProfileOperand) { let _ = operand.member_kind_assumption_loss(); }\n",
            "design/decode/operands/sketch_profiles.rs": "pub(crate) fn f() {}\n",
            "ids.rs": "mod tests {\n    #[test]\n    fn native_ids_escape_archive_names_without_losing_the_raw_stream() {\n        assert_eq!(1, 1);\n    }\n}\n",
            "records/feature/scope/tests.rs": (
                "#[test]\nfn each_assumption_on_the_state_bytes_of_a_tail_is_a_loss_that_names_its_feature() {\n"
                "    use super::DesignScopeTailFlags;\n    let _ = flags.assumption_notes(\"a\", false);\n}\n\n"
                "#[test]\nfn a_stored_scope_renames_its_nested_identities_and_keeps_its_tokens() {\n"
                "    let _ = super::DesignParameterScope::default();\n}\n\n"
                "#[test]\nfn kept() {}\n"
            ),
            "design/features/tests.rs": "#[test]\nfn existing() {}\n",
            "native/tests.rs": (
                "// hdr\nuse crate::F3dCodec;\n\n"
                "#[test]\nfn null_locus_native_retained_limit_refuses_before_owned_wire_conversion() {}\n\n"
                "#[test]\nfn integrated() { let _ = decode_full_with_options(); }\n"
            ),
        }
        for rel, content in files.items():
            path = src / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content)

    def test_idempotent_moves(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._seed(root)
            self.assertTrue(MOD.run(root, check=True))
            MOD.run(root, check=False)
            self.assertEqual(MOD.run(root, check=True), [])
            src = root / "crates/cadmpeg-codec-f3d/src"
            self.assertTrue((src / "integration_tests/pipe_native.rs").exists())
            self.assertTrue((src / "design/decode/operands/sketch_profiles/tests.rs").exists())
            self.assertTrue((src / "integration_tests/native_ids.rs").exists())
            self.assertTrue((src / "integration_tests/scope_rescope.rs").exists())
            self.assertTrue((src / "integration_tests/native_codec.rs").exists())
            self.assertIn("kept()", (src / "records/feature/scope/tests.rs").read_text())
            self.assertNotIn("integrated()", (src / "native/tests.rs").read_text())
            self.assertIn("integrated()", (src / "integration_tests/native_codec.rs").read_text())


if __name__ == "__main__":
    unittest.main()
