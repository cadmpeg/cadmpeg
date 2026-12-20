#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``cut_release.py``."""

from __future__ import annotations

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("cut_release.py")
SPEC = importlib.util.spec_from_file_location("cut_release", SCRIPT)
assert SPEC and SPEC.loader
cut = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = cut
SPEC.loader.exec_module(cut)

CI = ".github/workflows/ci.yml"
RELEASE = ".github/workflows/release.yml"


def ci_run(conclusion: str | None, event: str = "push", path: str = CI, status: str = "completed") -> dict:
    return {"path": path, "event": event, "status": status, "conclusion": conclusion}


def release_run(tag: str, conclusion: str | None, created: str, status: str = "completed", run_id: int = 1) -> dict:
    return {
        "id": run_id, "path": RELEASE, "head_branch": tag, "status": status,
        "conclusion": conclusion, "created_at": created,
    }


class Versions(unittest.TestCase):
    def test_orders_numerically_and_puts_a_pre_release_first(self) -> None:
        ordered = sorted(["0.7.10", "0.7.9", "0.8.0", "0.8.0-rc.2", "0.8.0-rc.10", "0.7.8"], key=cut.parse_version)
        self.assertEqual(ordered, ["0.7.8", "0.7.9", "0.7.10", "0.8.0-rc.2", "0.8.0-rc.10", "0.8.0"])

    def test_strips_a_leading_v_and_refuses_other_text(self) -> None:
        self.assertEqual(cut.normalize_version(" v0.7.9 "), "0.7.9")
        for text in ("0.7", "latest", "0.7.9.1", ""):
            with self.subTest(text=text), self.assertRaises(cut.ReleaseError):
                cut.normalize_version(text)

    def test_next_patch_follows_a_release_and_completes_a_pre_release(self) -> None:
        self.assertEqual(cut.next_patch("0.7.9"), "0.7.10")
        self.assertEqual(cut.next_patch("0.8.0-rc.1"), "0.8.0")

    def test_release_tags_skip_names_that_are_not_versions(self) -> None:
        tags = {"v0.7.8": "a", "v0.7.10": "b", "v0.7.9": "c", "vendor-snapshot": "d"}
        self.assertEqual(cut.release_tags(tags), ["v0.7.8", "v0.7.9", "v0.7.10"])

    def test_workspace_version_reads_the_workspace_package(self) -> None:
        text = '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "0.7.8"\n'
        self.assertEqual(cut.workspace_version(text), "0.7.8")
        with self.assertRaises(cut.ReleaseError):
            cut.workspace_version('[package]\nversion = "1.0.0"\n')


class ReleaseCommit(unittest.TestCase):
    def test_takes_the_newest_commit_whose_ci_passed(self) -> None:
        runs = {
            "c3": [ci_run(None, status="in_progress")],
            "c2": [ci_run("cancelled")],
            "c1": [ci_run("success")],
            "c0": [ci_run("success")],
        }
        self.assertEqual(cut.newest_green(["c3", "c2", "c1", "c0"], lambda sha: runs[sha]), "c1")

    def test_a_nightly_or_dispatched_run_counts_and_a_pull_request_run_does_not(self) -> None:
        self.assertTrue(cut.ci_passed([ci_run("success", event="schedule")]))
        self.assertTrue(cut.ci_passed([ci_run("success", event="workflow_dispatch")]))
        self.assertFalse(cut.ci_passed([ci_run("success", event="pull_request")]))

    def test_only_the_ci_workflow_counts(self) -> None:
        self.assertFalse(cut.ci_passed([ci_run("success", path=".github/workflows/dco.yml")]))
        self.assertFalse(cut.ci_passed([ci_run("failure"), ci_run("success", path=RELEASE)]))

    def test_no_green_commit_gives_none(self) -> None:
        self.assertIsNone(cut.newest_green(["c1"], lambda sha: [ci_run("failure")]))


class Plans(unittest.TestCase):
    TAGS = {"v0.7.7": "t7", "v0.7.8": "t8"}

    def test_a_commit_behind_the_version_gets_a_bump(self) -> None:
        self.assertEqual(cut.plan_release("0.7.9", self.TAGS, "c1", "0.7.8"), cut.Plan("bump", "0.7.9", "c1"))

    def test_a_commit_that_carries_the_version_is_tagged_as_it_is(self) -> None:
        self.assertEqual(cut.plan_release("0.7.9", self.TAGS, "c1", "0.7.9"), cut.Plan("tag", "0.7.9", "c1"))

    def test_an_existing_tag_resumes_whatever_the_commit(self) -> None:
        self.assertEqual(cut.plan_release("0.7.8", self.TAGS, None, None), cut.Plan("resume", "0.7.8", "t8"))

    def test_a_version_not_newer_than_the_latest_tag_is_refused(self) -> None:
        for version in ("0.7.6", "0.7.8-rc.1"):
            with self.subTest(version=version), self.assertRaises(cut.ReleaseError):
                cut.plan_release(version, self.TAGS, "c1", "0.7.5")

    def test_a_commit_already_past_the_version_is_refused(self) -> None:
        with self.assertRaises(cut.ReleaseError):
            cut.plan_release("0.7.9", self.TAGS, "c1", "0.8.0")

    def test_main_lagging_behind_the_tags_still_bumps(self) -> None:
        # A bump that never reached main leaves main below the newest tag.
        tags = {"v0.7.8": "t8", "v0.7.9": "t9"}
        self.assertEqual(cut.plan_release("0.7.10", tags, "c1", "0.7.8"), cut.Plan("bump", "0.7.10", "c1"))


class DefaultVersion(unittest.TestCase):
    TAGS = {"v0.7.7": "t7", "v0.7.8": "t8"}

    def test_a_finished_newest_release_gives_the_next_patch(self) -> None:
        runs = {"v0.7.8": release_run("v0.7.8", "success", "2026-12-14")}
        self.assertEqual(cut.default_version(self.TAGS, runs.get), "0.7.9")

    def test_an_unfinished_newest_release_is_resumed(self) -> None:
        for run in (release_run("v0.7.8", "failure", "2026-12-14"), None,
                    release_run("v0.7.8", None, "2026-12-14", status="in_progress")):
            with self.subTest(run=run):
                self.assertEqual(cut.default_version(self.TAGS, lambda tag: run), "0.7.8")

    def test_no_release_tag_needs_an_explicit_version(self) -> None:
        with self.assertRaises(cut.ReleaseError):
            cut.default_version({}, lambda tag: None)


class ReleaseRuns(unittest.TestCase):
    def test_the_newest_run_for_the_tag_decides(self) -> None:
        runs = [
            release_run("v0.7.8", "failure", "2026-12-14T21:00:00Z", run_id=1),
            release_run("v0.7.8", "success", "2026-12-14T23:00:00Z", run_id=2),
            release_run("v0.7.7", "failure", "2026-12-15T00:00:00Z", run_id=3),
            ci_run("failure"),
        ]
        self.assertEqual(cut.latest_release_run(runs, "v0.7.8")["id"], 2)

    def test_actions(self) -> None:
        self.assertEqual(cut.release_run_action(None).kind, "missing")
        self.assertEqual(cut.release_run_action(release_run("v1.0.0", None, "", status="queued")).kind, "running")
        self.assertEqual(cut.release_run_action(release_run("v1.0.0", "success", "")).kind, "done")
        for conclusion in ("failure", "cancelled", "timed_out"):
            with self.subTest(conclusion=conclusion):
                action = cut.release_run_action(release_run("v1.0.0", conclusion, "", run_id=7))
                self.assertEqual(action, cut.ReleaseRunAction("rerun", 7))


class Redaction(unittest.TestCase):
    def test_hides_the_token_in_a_push_url(self) -> None:
        text = "git push https://x-access-token:ghs_secret@github.com/o/r.git HEAD"
        self.assertNotIn("ghs_secret", cut.redact(text))


class RemoteTags(unittest.TestCase):
    def test_reads_lightweight_and_annotated_tags_as_commits(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            origin, work = root / "origin.git", root / "work"

            def git(*args: str, cwd: Path = work) -> str:
                return subprocess.run(
                    ["git", "-c", "user.name=t", "-c", "user.email=t@example.com",
                     "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false", *args],
                    cwd=cwd, check=True, stdout=subprocess.PIPE, text=True,
                ).stdout.strip()

            git("init", "--quiet", "--bare", str(origin), cwd=root)
            git("init", "--quiet", str(work), cwd=root)
            git("commit", "--quiet", "--allow-empty", "-m", "one")
            first = git("rev-parse", "HEAD")
            git("tag", "v0.1.0")
            git("commit", "--quiet", "--allow-empty", "-m", "two")
            second = git("rev-parse", "HEAD")
            git("tag", "-a", "-m", "annotated", "v0.2.0")
            git("tag", "other")
            git("remote", "add", "origin", str(origin))
            git("push", "--quiet", "origin", "HEAD:refs/heads/main", "--tags")

            repo = cut.Repo(work, "o/r", dry_run=True)
            self.assertEqual(repo.remote_tags(), {"v0.1.0": first, "v0.2.0": second})


if __name__ == "__main__":
    unittest.main()
