#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``preflight_test_quality.py``. These never run cargo."""

from __future__ import annotations

import importlib.util
import sys
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "test_preflight", Path(__file__).with_name("test_preflight.py")
)
assert SPEC and SPEC.loader
harness = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = harness
SPEC.loader.exec_module(harness)
check = harness.load("preflight_test_quality")


class TestQuality(harness.FixtureCase):
    def setUp(self) -> None:
        super().setUp()
        self.repo.commit(
            {
                "crates/demo/src/lib.rs": (
                    "pub struct Item;\n"
                    "static OLD_CLONE_COUNT: usize = 0;\n"
                    "pub fn elapsed_now() { let _ = std::time::Instant::now().elapsed(); }\n"
                )
            }
        )
        self.repo.branch()

    def test_untouched_base_lines_pass(self) -> None:
        self.repo.commit({"crates/demo/src/lib.rs": (
            "pub struct Item;\n"
            "static OLD_CLONE_COUNT: usize = 0;\n"
            "pub fn elapsed_now() { let _ = std::time::Instant::now().elapsed(); }\n"
            "pub fn ok() -> usize { 1 }\n"
        )})
        self.assertEqual(harness.statuses(harness.run_check(check, self.repo.context())), ["PASS"])

    def test_fails_on_clone_and_wire_hooks_and_probes(self) -> None:
        for snippet in (
            "static FOO_CLONE_COUNT: AtomicUsize = AtomicUsize::new(0);\n",
            "static FOO_INTO_WIRE_COUNT: AtomicUsize = AtomicUsize::new(0);\n",
            "static FOO_INTO_VEC_COUNT: AtomicUsize = AtomicUsize::new(0);\n",
            "struct ItemCloneProbe(usize);\n",
            "#[cfg_attr(not(test), derive(Debug, Clone))]\npub struct Prod;\n",
            "#[cfg(test)]\nimpl Clone for Prod {\n    fn clone(&self) -> Self { Prod }\n}\n",
        ):
            with self.subTest(snippet=snippet):
                self.repo.write({"crates/demo/src/hook.rs": snippet})
                results = harness.run_check(check, self.repo.context())
                self.assertEqual(harness.statuses(results), ["FAIL"])

    def test_allows_impl_clone_inside_cfg_test_mod(self) -> None:
        source = (
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    struct PanicOnClone;\n"
            "    impl Clone for PanicOnClone {\n"
            "        fn clone(&self) -> Self { panic!(\"cloned\") }\n"
            "    }\n"
            "}\n"
        )
        self.repo.commit({"crates/demo/src/native.rs": source})
        self.assertEqual(harness.statuses(harness.run_check(check, self.repo.context())), ["PASS"])

    def test_fails_on_nonfinite_json_macro_single_and_multiline(self) -> None:
        self.repo.write({"crates/demo/src/tests.rs": "let v = json!({\"x\": f64::NAN});\n"})
        self.assertEqual(harness.statuses(harness.run_check(check, self.repo.context())), ["FAIL"])
        self.repo.write(
            {
                "crates/demo/src/tests.rs": (
                    "let v = json!({\n"
                    "    \"x\": f32::NEG_INFINITY,\n"
                    "});\n"
                )
            }
        )
        self.assertEqual(harness.statuses(harness.run_check(check, self.repo.context())), ["FAIL"])

    def test_warns_on_test_quality_patterns(self) -> None:
        for snippet in (
            "assert!(note.message == \"exact prose\");\n",
            "assert_no_finding_containing(&ir, \"missing ref\");\n",
            "assert!(note.message.contains(\"some prose words\"));\n",
            "assert!(decode(bytes).is_err());\n",
            "let t = Instant::now();\n",
            "let d = started.elapsed();\n",
            "borrowed_wire_matches_owned(&x);\n",
            "policy.limits.max_recursion_depth = 0;\n",
        ):
            with self.subTest(snippet=snippet):
                self.repo.write({"crates/demo/src/foo/tests.rs": snippet})
                results = harness.run_check(check, self.repo.context())
                self.assertEqual(harness.statuses(results), ["WARN"])

    def test_skips_non_false_positives(self) -> None:
        self.repo.commit(
            {
                "crates/demo/src/prod.rs": (
                    "pub fn timing() { let t = std::time::Instant::now(); let _ = t.elapsed(); }\n"
                    "pub fn msg(s: &str) -> bool { s.contains(\"elapsed()\") }\n"
                ),
                "crates/demo/src/foo/tests.rs": (
                    "assert!(note.message.contains(\"eModel\"));\n"
                    "assert!(json::from_value::<Item>(wire).is_err());\n"
                    "// Instant::now() and assert!(decode().is_err()) in comment\n"
                ),
            }
        )
        self.assertEqual(harness.statuses(harness.run_check(check, self.repo.context())), ["PASS"])


if __name__ == "__main__":
    unittest.main()
