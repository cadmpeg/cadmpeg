#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``check-build-reuse.py``. These never run cargo."""

from __future__ import annotations

import contextlib
import importlib.util
import io
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location(
    "check_build_reuse", Path(__file__).with_name("check-build-reuse.py"))
assert SPEC and SPEC.loader
check = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = check
SPEC.loader.exec_module(check)

LINUX, MACOS, WINDOWS = check.TARGETS


def third_party(name, *features, kind="lib", platform=LINUX):
    return unit(f"registry+https://example.invalid/index#{name}@1.0.0", features, kind, "build", platform)


def member(name, *features, kind="lib", mode="build"):
    return unit(f"path+file:///work/crates/{name}#0.1.0", features, kind, mode, LINUX)


def unit(pkg_id, features, kind, mode, platform):
    return {"pkg_id": pkg_id, "target": {"kind": [kind]}, "mode": mode, "platform": platform,
            "features": list(features)}


def missing(workspace, own):
    return {build.package: sorted(lacks) for build, lacks in check.missing(workspace, own).items()}


class Missing(unittest.TestCase):
    def test_names_the_features_that_only_the_workspace_turns_on(self) -> None:
        workspace = [third_party("hash", "fast", "std"), third_party("text"), third_party("unused")]
        self.assertEqual(missing(workspace, [third_party("text"), third_party("hash", "std")]), {"hash": ["fast"]})

    def test_a_crates_own_unit_tests_may_lack_a_feature(self) -> None:
        workspace = [member("core", "test-support")]
        self.assertEqual(missing(workspace, [member("core", mode="test")]), {})
        self.assertEqual(missing(workspace, [member("core", mode="test"), member("core")]),
                         {"core": ["test-support"]})

    def test_the_host_and_target_builds_of_a_package_are_apart(self) -> None:
        workspace = [third_party("syn", platform=LINUX), third_party("syn", "full", platform=None)]
        self.assertEqual(missing(workspace, [third_party("syn", platform=LINUX)]), {})
        self.assertEqual(missing(workspace, [third_party("syn", platform=None)]), {"syn": ["full"]})

    def test_a_build_script_is_not_a_host_build_of_its_library(self) -> None:
        workspace = [third_party("libc", "std"), third_party("libc", platform=None),
                     third_party("libc", "std", kind="custom-build", platform=None)]
        self.assertEqual(missing(workspace, workspace), {})
        self.assertEqual(missing(workspace, workspace[:2]), {})


class Program(unittest.TestCase):
    """`main`, with the compile plans of a workspace of crates `a` and `b`."""

    def run_main(self, plan, features_crate=("a", "b")) -> tuple[int, str]:
        def cargo(*arguments):
            if arguments[0] == "metadata":
                return {"packages": [
                    {"name": name, "dependencies": [{"name": check.FEATURES_CRATE}] if name in features_crate else []}
                    for name in ("a", "b")]}
            self.assertLessEqual({"--no-run", "--bins", "--tests", "--unit-graph"}, set(arguments))
            crate = None if "--workspace" in arguments else arguments[arguments.index("-p") + 1]
            return {"units": plan(crate, arguments[arguments.index("--target") + 1])}
        errors = io.StringIO()
        with patch.object(check, "cargo", cargo), contextlib.redirect_stderr(errors), \
                contextlib.redirect_stdout(io.StringIO()):
            return check.main(), errors.getvalue()

    def test_equal_plans_pass(self) -> None:
        self.assertEqual(self.run_main(lambda crate, target: [third_party("hash", "fast")]), (0, ""))

    def test_a_target_is_compared_with_its_own_workspace_plan(self) -> None:
        self.assertEqual(
            self.run_main(lambda crate, target: [third_party("os", *["win"] * (target == WINDOWS))]), (0, ""))

    def test_a_gap_on_every_target_goes_under_dependencies(self) -> None:
        status, text = self.run_main(lambda crate, target: [third_party("hash", *["fast"] * (crate != "b"))])
        self.assertEqual(status, 1)
        self.assertIn("hash 1.0.0 lacks fast under -p b\n", text)
        self.assertIn("add it under [dependencies] in", text)

    def test_a_gap_on_one_target_goes_under_that_target(self) -> None:
        status, text = self.run_main(
            lambda crate, target: [third_party("hash", *["fast"] * (crate is None or target != WINDOWS))])
        self.assertEqual(status, 1)
        self.assertIn("hash 1.0.0 lacks fast under -p a, b\n", text)
        self.assertIn("add it under [target.'cfg(windows)'.dependencies] in", text)

    def test_a_gap_in_what_macros_use_goes_under_build_dependencies(self) -> None:
        status, text = self.run_main(
            lambda crate, target: [third_party("syn", *["full"] * (crate is None), platform=None)])
        self.assertEqual(status, 1)
        self.assertIn("add it under [build-dependencies] in", text)

    def test_a_gap_in_a_workspace_crate_is_fixed_where_it_is_used(self) -> None:
        status, text = self.run_main(lambda crate, target: [member("asm", *["test-support"] * (crate != "a"))])
        self.assertEqual(status, 1)
        self.assertIn("asm 0.1.0 lacks test-support under -p a\n", text)
        self.assertIn("turn on test-support for asm in each crate named above", text)

    def test_a_crate_without_the_features_crate_is_named(self) -> None:
        status, text = self.run_main(lambda crate, target: [], features_crate=("a",))
        self.assertEqual(status, 1)
        self.assertIn(f"no {check.FEATURES_CRATE} in b\n", text)


if __name__ == "__main__":
    unittest.main()
