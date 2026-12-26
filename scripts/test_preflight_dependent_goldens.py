#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``preflight_dependent_goldens.py``. These never run cargo."""

from __future__ import annotations

import importlib.util
import sys
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "test_preflight", Path(__file__).with_name("test_preflight.py"))
assert SPEC and SPEC.loader
harness = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = harness
SPEC.loader.exec_module(harness)
check = harness.load("preflight_dependent_goldens")

# A stand-in for ci_scope.select: an asm change reaches sat and step.
SCOPE = """
def select(root, paths, base_lock=None):
    reached = set()
    full = any(path.startswith("corpus/") or path.endswith("Cargo.toml") for path in paths)
    for path in paths:
        if path.startswith("crates/cadmpeg-asm/"):
            reached |= {"cadmpeg-asm", "cadmpeg-codec-sat", "cadmpeg-codec-step"}
        elif path.startswith("crates/cadmpeg-codec-sat/"):
            reached.add("cadmpeg-codec-sat")
        elif path.startswith("crates/cadmpeg-derive/"):
            reached |= {"cadmpeg-derive", "cadmpeg-asm", "cadmpeg-codec-sat"}
        elif path in {"crates/cadmpeg-fuzz/seeds/sat", "Cargo.lock"}:
            reached.add("cadmpeg-codec-sat")
    if full:
        reached = {"cadmpeg-asm", "cadmpeg-codec-sat", "cadmpeg-codec-step"}
    return {"rust": bool(reached), "packages": sorted(reached), "full": full}


def readers(root, members):
    return {"crates/cadmpeg-fuzz/seeds": frozenset({"cadmpeg-codec-sat"})}
"""


def manifest(name: str, table: str | None = None, dependency: str = "cadmpeg-asm") -> str:
    """A crate manifest, with `dependency` in the table that `table` names."""
    return (f'[package]\nname = "{name}"\n'
            + (f"[{table}]\n{dependency}.workspace = true\n" if table else ""))


class DependentGoldens(harness.FixtureCase):
    def setUp(self) -> None:
        super().setUp()
        self.repo.commit({
            check.SCOPE: SCOPE,
            "crates/cadmpeg-asm/Cargo.toml": manifest("cadmpeg-asm"),
            "crates/cadmpeg-asm/src/lib.rs": "\n",
            "crates/cadmpeg-codec-sat/Cargo.toml": manifest("cadmpeg-codec-sat", "dependencies"),
            "crates/cadmpeg-codec-sat/src/golden_tests.rs": "\n",
            "crates/cadmpeg-codec-step/Cargo.toml": manifest("cadmpeg-codec-step", "dependencies"),
            "crates/cadmpeg-codec-step/src/lib.rs": "\n",
        })
        self.repo.branch()

    def test_shared_crate_lists_dependent_goldens(self) -> None:
        self.repo.commit({"crates/cadmpeg-asm/src/lib.rs": "// body kind\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["WARN"])
        self.assertIn("cadmpeg-codec-sat", results[0].details)
        self.assertNotIn("cadmpeg-codec-step", results[0].details)
        command = ("cargo test -q --no-fail-fast -p cadmpeg-codec-sat -p cadmpeg-test-support "
                   "--lib --test golden_unknown_key_sweep -- golden")
        self.assertIn(f"run: {command}", results[0].details)
        self.assertIn(f"regenerate intended changes with UPDATE_GOLDEN=1 {command}",
                      results[0].details)

    def test_command_includes_the_goldens_of_a_changed_crate(self) -> None:
        self.repo.commit({"crates/cadmpeg-asm/src/golden_tests.rs": "\n"})
        self.repo.commit({"crates/cadmpeg-asm/src/lib.rs": "// body kind\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertTrue(any("-p cadmpeg-asm -p cadmpeg-codec-sat " in detail
                            for detail in results[0].details), results[0].details)

    def test_dev_dependency_reaches_only_goldens_that_use_it(self) -> None:
        sat = "crates/cadmpeg-codec-sat"
        self.repo.commit({f"{sat}/Cargo.toml": manifest("cadmpeg-codec-sat", "dev-dependencies")})
        for name, files, status in (
            ("no golden test uses it", {f"{sat}/src/golden_tests.rs": "fn decode() {}\n"}, "PASS"),
            ("an unused helper uses it", {
                f"{sat}/src/test_support.rs": "mod outer;\nmod step;\n",
                f"{sat}/src/test_support/outer.rs": "use super::step;\n",
                f"{sat}/src/test_support/step.rs": "use cadmpeg_asm::write;\n"}, "PASS"),
            ("a golden test uses that helper",
             {f"{sat}/src/golden_tests.rs": "use crate::test_support::outer;\n"}, "WARN"),
            ("a golden test uses it through the root helper module",
             {f"{sat}/src/golden_tests.rs": "use crate::test_support::write;\n",
              f"{sat}/src/test_support.rs": None,
              f"{sat}/src/test_support/mod.rs": "pub use cadmpeg_asm::write;\n"}, "WARN"),
            ("a golden test uses it",
             {f"{sat}/src/golden_tests.rs": "use cadmpeg_asm::write;\n",
              f"{sat}/src/test_support/mod.rs": "\n"}, "WARN"),
        ):
            with self.subTest(name):
                self.repo.commit(files)
                self.repo.git("branch", "-f", "upstream")
                self.repo.commit({"crates/cadmpeg-asm/src/lib.rs": f"// {name}\n"})
                results = harness.run_check(check, self.repo.context())
                self.assertEqual(harness.statuses(results), [status])

    def test_change_below_a_dependency_reaches_the_goldens_above_it(self) -> None:
        self.repo.commit({
            "crates/cadmpeg-derive/Cargo.toml": manifest("cadmpeg-derive"),
            "crates/cadmpeg-asm/Cargo.toml": manifest("cadmpeg-asm", "dependencies", "cadmpeg-derive")})
        self.repo.git("branch", "-f", "upstream")
        self.repo.commit({"crates/cadmpeg-derive/src/lib.rs": "\n"})
        self.assertIn("cadmpeg-codec-sat", harness.run_check(check, self.repo.context())[0].details)

    def test_goldens_reached_by_no_dependency_are_kept(self) -> None:
        self.repo.commit({
            "crates/cadmpeg-codec-sat/Cargo.toml": manifest("cadmpeg-codec-sat"),
            "crates/cadmpeg-fuzz/Cargo.toml": manifest("cadmpeg-fuzz")})
        step = "crates/cadmpeg-codec-step/src/lib.rs"
        for path, other in (("crates/cadmpeg-fuzz/seeds/sat", step), ("corpus/sat/box.sat", step),
                            ("corpus/sat/box.sat", None), ("crates/cadmpeg-asm/Cargo.toml", step),
                            ("Cargo.lock", step), ("Cargo.lock", None)):
            with self.subTest(path, other=other):
                self.repo.git("branch", "-f", "upstream")
                self.repo.commit({name: f"# {path} {other}\n[package]\nname = 'cadmpeg-asm'\n"
                                  for name in (path, other) if name})
                results = harness.run_check(check, self.repo.context())
                self.assertEqual(harness.statuses(results), ["WARN"])
                self.assertIn("cadmpeg-codec-sat", results[0].details)

    def test_sweep_target_exists(self) -> None:
        package, target = check.SWEEP
        self.assertTrue((Path(__file__).resolve().parent.parent
                         / f"crates/{package}/tests/{target}.rs").is_file())

    def test_leaf_codec_passes(self) -> None:
        self.repo.commit({"crates/cadmpeg-codec-sat/src/lib.rs": "\n"})
        self.assertEqual(harness.statuses(harness.run_check(check, self.repo.context())), ["PASS"])

    def test_tooling_only_change_passes(self) -> None:
        self.repo.commit({"scripts/tool.py": "\n"})
        self.assertEqual(harness.statuses(harness.run_check(check, self.repo.context())), ["PASS"])

    def test_local_test_paths(self) -> None:
        for path in (
            "crates/cadmpeg-asm/src/pool/tests.rs",
            "crates/cadmpeg-asm/src/pool/tests/case.rs",
            "crates/cadmpeg-asm/src/pool_tests.rs",
            "crates/cadmpeg-asm/src/golden_tests.rs",
            "crates/cadmpeg-asm/src/integration_tests/case.rs",
            "crates/cadmpeg-asm/tests/integration.rs",
            "crates/cadmpeg-asm/benches/bench.rs",
        ):
            with self.subTest(path=path):
                self.assertTrue(check.is_local_test_path(path))
        for path in (
            "crates/cadmpeg-asm/src/lib.rs",
            "crates/cadmpeg-asm/src/test_support.rs",
            "crates/cadmpeg-asm/src/test_support/sab.rs",
            "crates/cadmpeg-test-support/src/lib.rs",
            "crates/cadmpeg-foo_tests/src/lib.rs",
            "crates/cadmpeg-asm/tests/golden/fixtures/input.bin",
            "crates/cadmpeg-asm/Cargo.toml",
            "scripts/test_preflight.py",
        ):
            with self.subTest(path=path):
                self.assertFalse(check.is_local_test_path(path))

    def test_shared_crate_test_only_change_passes(self) -> None:
        self.repo.commit({
            "crates/cadmpeg-asm/src/pool/tests.rs": "// test only\n",
            "crates/cadmpeg-asm/tests/smoke.rs": "// test only\n",
        })
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["PASS"])
        self.assertIn("non-test", results[0].summary)

    def test_shared_crate_test_support_change_still_warns(self) -> None:
        self.repo.commit({"crates/cadmpeg-asm/src/test_support.rs": "// shared helper\n"})
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["WARN"])
        self.assertIn("cadmpeg-codec-sat", results[0].details)

    def test_mixed_test_and_leaf_change_ignores_shared_test_file(self) -> None:
        self.repo.commit({
            "crates/cadmpeg-asm/src/pool/tests.rs": "// test only\n",
            "crates/cadmpeg-codec-sat/src/lib.rs": "// leaf change\n",
        })
        results = harness.run_check(check, self.repo.context())
        self.assertEqual(harness.statuses(results), ["PASS"])

    def test_rev_at_clean_head_warns(self) -> None:
        self.repo.commit({"crates/cadmpeg-asm/src/lib.rs": "// body kind\n"})
        results = harness.run_check(check, self.repo.context(rev="HEAD"))
        self.assertEqual(harness.statuses(results), ["WARN"])
        self.assertIn("cadmpeg-codec-sat", results[0].details)

    def test_rev_reads_commit_tree_not_head_or_dirty_worktree(self) -> None:
        first = self.repo.commit({"crates/cadmpeg-asm/src/lib.rs": "// body kind\n"})
        self.repo.commit({"crates/cadmpeg-codec-step/src/golden_tests.rs": "\n"})
        self.repo.write({"crates/cadmpeg-codec-sat/src/golden_tests.rs": None})
        results = harness.run_check(check, self.repo.context(rev=first))
        self.assertEqual(harness.statuses(results), ["WARN"])
        self.assertIn("cadmpeg-codec-sat", results[0].details)
        self.assertNotIn("cadmpeg-codec-step", results[0].details)

    def test_rev_head_with_dirty_worktree_ignores_uncommitted_change(self) -> None:
        self.repo.commit({"crates/cadmpeg-asm/src/pool/tests.rs": "// test only\n"})
        self.repo.write({"crates/cadmpeg-asm/src/lib.rs": "// dirty production edit\n"})
        results = harness.run_check(check, self.repo.context(rev="HEAD"))
        self.assertEqual(harness.statuses(results), ["PASS"])

    def test_forwards_statuses_and_base_manifest_when_supported(self) -> None:
        modern_scope = """
def select(root, paths, base_lock=None, base_manifest=None, statuses=None):
    assert statuses is not None
    assert statuses["corpus/sat/new.sat"] == "A"
    assert statuses["corpus/sat/untracked.sat"] == "A"
    assert base_manifest == "base-manifest\\n"
    return {"rust": True, "packages": ["cadmpeg-codec-sat"], "full": False}

def readers(root, members):
    return {}
"""
        self.repo.commit({
            check.SCOPE: modern_scope,
            "corpus/manifest.toml": "base-manifest\n",
        })
        self.repo.git("branch", "-f", "upstream")
        self.repo.commit({
            "corpus/sat/new.sat": "new\n",
            "corpus/manifest.toml": "base-manifest\nadded\n",
        })
        self.repo.write({"corpus/sat/untracked.sat": "untracked\n"})
        context = self.repo.context()
        self.assertEqual(context.changed_statuses()["corpus/sat/new.sat"], "A")
        self.assertEqual(context.changed_statuses()["corpus/sat/untracked.sat"], "A")
        self.assertEqual(context.changed_statuses()["corpus/manifest.toml"], "M")
        results = harness.run_check(check, context)
        self.assertEqual(harness.statuses(results), ["PASS"])

    def test_rev_with_older_select_signature_does_not_raise_type_error(self) -> None:
        rev = self.repo.commit({"corpus/sat/box.sat": "new\n"})
        results = harness.run_check(check, self.repo.context(rev=rev))
        self.assertEqual(harness.statuses(results), ["WARN"])
        self.assertIn("cadmpeg-codec-sat", results[0].details)


if __name__ == "__main__":
    unittest.main()
