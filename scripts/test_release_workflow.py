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

REPO_ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = (REPO_ROOT / ".github/workflows/release.yml").read_text()
PUBLISH_CRATES = (REPO_ROOT / ".github/workflows/publish-crates.yml").read_text()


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


def steps_using(action: str) -> list[str]:
    """The text of every step whose `uses:` names `action`."""
    found = []
    for match in re.finditer(r"^( *)- ", WORKFLOW, re.MULTILINE):
        indent = len(match.group(1))
        lines = [WORKFLOW[match.end():].split("\n", 1)[0]]
        for line in WORKFLOW[match.end():].split("\n")[1:]:
            if line.strip() and len(line) - len(line.lstrip()) <= indent:
                break
            lines.append(line)
        text = "\n".join(lines)
        if re.search(rf"uses: {re.escape(action)}@", text):
            found.append(text)
    return found


class ReleaseWorkflow(unittest.TestCase):
    def test_the_release_does_not_name_the_tag_commit(self) -> None:
        # With --target, GitHub refuses GITHUB_TOKEN when the tag commit's
        # workflow files differ from main's.
        commands = [line for line in step("host", "Create GitHub Release").splitlines() if "gh release" in line]
        self.assertTrue(commands)
        self.assertFalse([line for line in commands if "--target" in line])

    def test_a_rerun_replaces_the_artifacts_an_earlier_attempt_uploaded(self) -> None:
        # Artifact names are fixed per run. Without overwrite, a job that uploaded
        # and then lost its runner fails every re-run on "artifact already exists".
        uploads = steps_using("actions/upload-artifact")
        self.assertGreaterEqual(len(uploads), 5)
        for upload in uploads:
            self.assertIn("overwrite: true", upload)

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

    def test_publish_crates_caps_cargo_memory(self) -> None:
        # Without the job cap and debuginfo disabled, `cargo publish --workspace`
        # inherits jobs=6 from .cargo/config.toml and OOMs verifying cadmpeg-registry.
        publish = block(PUBLISH_CRATES, r"^( *)publish:\n", "job 'publish'")
        env = block(publish, r"^( *)env:\n", "env in job 'publish'")
        self.assertRegex(env, r"(?m)^\s*CARGO_BUILD_JOBS:\s*['\"]?2['\"]?\s*$")
        self.assertRegex(env, r"(?m)^\s*CARGO_INCREMENTAL:\s*['\"]?0['\"]?\s*$")
        self.assertRegex(env, r"(?m)^\s*CARGO_PROFILE_DEV_DEBUG:\s*['\"]?0['\"]?\s*$")


if __name__ == "__main__":
    unittest.main()
