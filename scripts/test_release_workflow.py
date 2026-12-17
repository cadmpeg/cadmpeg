#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Checks the hand edits to the dist-generated release workflow.

`dist init` regenerates .github/workflows/release.yml and drops these edits
(see allow-dirty in dist-workspace.toml). Each test names what breaks without
its edit.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

WORKFLOW = (Path(__file__).resolve().parent.parent / ".github/workflows/release.yml").read_text()


def block(text: str, pattern: str, what: str) -> str:
    """The lines indented under the first line matching `pattern`."""
    match = re.search(pattern, text, re.MULTILINE)
    if not match:
        raise AssertionError(f"release.yml has no {what}")
    indent = len(match.group(1))
    lines = []
    for line in text[match.end():].splitlines():
        if line.strip() and len(line) - len(line.lstrip()) <= indent:
            break
        lines.append(line)
    return "\n".join(lines)


def step(job: str, name: str) -> str:
    steps = block(WORKFLOW, rf"^( *){re.escape(job)}:\n", f"job {job!r}")
    return block(steps, rf'^( *)- name: "?{re.escape(name)}"?\n', f"step {name!r} in job {job!r}")


class ReleaseWorkflow(unittest.TestCase):
    def test_the_release_does_not_name_the_tag_commit(self) -> None:
        # With --target, GitHub refuses GITHUB_TOKEN when the tag commit's
        # workflow files differ from main's.
        commands = [line for line in step("host", "Create GitHub Release").splitlines() if "gh release" in line]
        self.assertTrue(commands)
        self.assertFalse([line for line in commands if "--target" in line])

    def test_a_rerun_of_host_replaces_its_manifest_artifact(self) -> None:
        # Without overwrite, the upload fails on the artifact an earlier attempt left.
        self.assertIn("overwrite: true", step("host", "Upload dist-manifest.json"))

    def test_a_rerun_of_host_completes_an_existing_release(self) -> None:
        # Without this, `gh release create` fails when an earlier attempt created the release.
        create = step("host", "Create GitHub Release")
        self.assertIn('gh release view "$TAG"', create)
        self.assertIn('gh release upload "$TAG" --clobber', create)

    def test_a_rerun_of_homebrew_skips_an_unchanged_formula(self) -> None:
        # Without this, `git commit` fails on a formula an earlier attempt pushed.
        self.assertIn("git diff --cached --quiet || git commit", step("publish-homebrew-formula", "Commit formula files"))

    def test_builds_run_two_cargo_jobs(self) -> None:
        # Six jobs run the 16 GiB Linux runners out of memory (see .github/build-setup.yml).
        self.assertIn('CARGO_BUILD_JOBS=2', step("build-local-artifacts", "Cap cargo's job count"))


if __name__ == "__main__":
    unittest.main()
