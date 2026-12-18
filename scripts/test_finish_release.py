#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``finish_release.py``."""

from __future__ import annotations

import contextlib
import io
import subprocess
import sys
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parent))
import cut_release  # noqa: E402
import finish_release as fin  # noqa: E402

NOW = datetime(2026, 12, 17, 16, 0, tzinfo=timezone.utc)
POLICY = fin.Policy()


def at(minutes_ago: float) -> str:
    return (NOW - timedelta(minutes=minutes_ago)).strftime("%Y-%m-%dT%H:%M:%SZ")


def release_run(status: str = "completed", conclusion: str | None = "failure", attempt: int = 1,
                ended: float = 60, started: float = 120, created: float = 300) -> dict:
    return {
        "id": 7, "status": status, "conclusion": conclusion, "run_attempt": attempt, "created_at": at(created),
        "updated_at": at(ended), "run_started_at": at(started), "html_url": "https://github.test/runs/7",
    }


def issue(number: int = 5, state: str = "open", tag: str = "v0.7.9", closed: float | None = None) -> dict:
    return {
        "number": number, "state": state, "title": f"Release {tag} needs attention", "body": "old",
        "closed_at": None if closed is None else at(closed), "html_url": f"https://github.test/issues/{number}",
    }


def step(name: str, status: str = "completed", started: float | None = None, ended: float | None = None) -> dict:
    return {
        "name": name, "status": status,
        "started_at": None if started is None else at(started),
        "completed_at": None if ended is None else at(ended),
    }


def job(name: str, status: str = "completed", conclusion: str | None = "success",
        started: float = 120, ended: float | None = 90, steps: list[dict] | None = None, job_id: int = 1) -> dict:
    return {
        "id": job_id, "name": name, "status": status, "conclusion": conclusion, "created_at": at(started),
        "started_at": at(started), "completed_at": None if ended is None else at(ended),
        "steps": steps or [], "html_url": f"https://github.test/jobs/{job_id}",
    }


def decide(run: dict | None, jobs: list[dict] | None = None) -> fin.Decision:
    return fin.decide(run, jobs or [], NOW, POLICY)


class CompletedRuns(unittest.TestCase):
    def test_a_successful_run_is_done(self) -> None:
        self.assertEqual(decide(release_run(conclusion="success")).kind, "done")

    def test_a_failed_attempt_waits_then_is_rerun(self) -> None:
        waiting = decide(release_run(attempt=1, ended=1))
        self.assertEqual(waiting.kind, "wait")
        self.assertEqual(waiting.wait, timedelta(minutes=1))
        self.assertEqual(decide(release_run(attempt=1, ended=3)).kind, "rerun")

    def test_any_unsuccessful_conclusion_is_rerun(self) -> None:
        for conclusion in ("failure", "cancelled", "timed_out", "startup_failure"):
            self.assertEqual(decide(release_run(conclusion=conclusion, ended=5)).kind, "rerun", conclusion)

    def test_retries_wait_longer_as_attempts_fail(self) -> None:
        waits = [POLICY.retry_wait(attempt) for attempt in range(1, 8)]
        self.assertEqual(waits, [timedelta(minutes=minutes) for minutes in (2, 2, 10, 10, 60, 60, 60)])
        self.assertEqual(decide(release_run(attempt=6, ended=59)).kind, "wait")
        self.assertEqual(decide(release_run(attempt=6, ended=61)).kind, "rerun")

    def test_retries_stop_at_the_last_attempt(self) -> None:
        self.assertEqual(decide(release_run(attempt=29, ended=120)).kind, "rerun")
        self.assertEqual(decide(release_run(attempt=30, ended=120)).kind, "exhausted")

    def test_a_tag_without_a_run_is_missing(self) -> None:
        self.assertEqual(decide(None).kind, "missing")


class OpenRuns(unittest.TestCase):
    def test_a_long_macos_build_is_still_running(self) -> None:
        build = job("build-local-artifacts (aarch64-apple-darwin)", "in_progress", None, started=150, ended=None,
                    steps=[step("Build artifacts", "in_progress", started=145)])
        self.assertEqual(decide(release_run("in_progress", None), [build]).kind, "running")

    def test_a_job_whose_runner_vanished_after_a_step_has_stalled(self) -> None:
        # The v0.7.9 crates job: its publish step failed, its post step never
        # started, and the job stayed in progress for an hour.
        publish = job("custom-publish-crates / publish", "in_progress", None, started=70, ended=None, steps=[
            step("Set up job", started=70, ended=70),
            step("Publish workspace to crates.io", started=66, ended=65),
            step("Post Checkout", "pending"),
        ])
        decision = decide(release_run("in_progress", None), [publish])
        self.assertEqual(decision.kind, "stalled")
        self.assertIn("custom-publish-crates / publish", decision.reason)

    def test_a_job_between_steps_is_still_running(self) -> None:
        host = job("host", "in_progress", None, started=5, ended=None, steps=[
            step("Fetch artifacts", started=3, ended=1), step("Create GitHub Release", "queued"),
        ])
        self.assertEqual(decide(release_run("in_progress", None), [host]).kind, "running")

    def test_a_job_past_its_limit_has_stalled(self) -> None:
        host = job("host", "in_progress", None, started=200, ended=None,
                   steps=[step("Create GitHub Release", "in_progress", started=199)])
        self.assertEqual(decide(release_run("in_progress", None), [host]).kind, "stalled")
        build = job("build-local-artifacts (x86_64-apple-darwin)", "in_progress", None, started=200, ended=None,
                    steps=[step("Build artifacts", "in_progress", started=199)])
        self.assertEqual(decide(release_run("in_progress", None), [build]).kind, "running")

    def test_an_open_run_whose_jobs_all_finished_long_ago_has_stalled(self) -> None:
        jobs = [job("plan", ended=100), job("custom-publish-crates / publish", conclusion="cancelled", ended=40)]
        self.assertEqual(decide(release_run("in_progress", None, started=120), jobs).kind, "stalled")

    def test_a_job_that_never_gets_a_runner_has_stalled(self) -> None:
        waiting = job("build-local-artifacts (aarch64-apple-darwin)", "queued", None, started=181, ended=None)
        self.assertEqual(decide(release_run("in_progress", None), [waiting]).kind, "stalled")
        queued = job("build-local-artifacts (aarch64-apple-darwin)", "queued", None, started=60, ended=None)
        self.assertEqual(decide(release_run("in_progress", None), [queued]).kind, "running")

    def test_an_open_run_that_never_starts_a_job_has_stalled(self) -> None:
        self.assertEqual(decide(release_run("queued", None, started=181), []).kind, "stalled")
        self.assertEqual(decide(release_run("queued", None, started=10), []).kind, "running")

    def test_a_rerun_that_just_started_has_not_stalled(self) -> None:
        # The jobs it carried over are listed, completed, before its own start.
        jobs = [job("plan", ended=180), job("host", ended=150)]
        self.assertEqual(decide(release_run("in_progress", None, attempt=2, started=1), jobs).kind, "running")


class Issues(unittest.TestCase):
    def test_a_person_is_needed_from_the_third_failed_attempt(self) -> None:
        wait = fin.Decision("wait", "")
        self.assertFalse(fin.needs_person(wait, 2, POLICY))
        self.assertTrue(fin.needs_person(wait, 3, POLICY))
        self.assertTrue(fin.needs_person(fin.Decision("rerun", ""), 4, POLICY))
        self.assertFalse(fin.needs_person(fin.Decision("running", ""), 9, POLICY))
        for kind in ("missing", "exhausted", "blocked"):
            self.assertTrue(fin.needs_person(fin.Decision(kind, ""), 1, POLICY), kind)

    def test_the_body_names_the_failures_and_both_ways_to_fix_them(self) -> None:
        failures = ["- `host` (https://github.test/jobs/1): No artifacts found for ID: 1"]
        body = fin.issue_body("v0.7.9", release_run(attempt=3), fin.Decision("wait", "next retry at 16:10 UTC"),
                              failures, POLICY)
        self.assertIn(failures[0], body)
        self.assertIn("Cut release with version 0.7.9", body)
        self.assertIn("Cut release with version 0.7.10", body)
        self.assertIn("Closing it by hand stops the retries", body)

    def test_a_missing_run_says_nothing_was_published(self) -> None:
        body = fin.issue_body("v0.7.9", None, fin.Decision("missing", ""), [], POLICY)
        self.assertIn("nothing from v0.7.9 has been published", body)


class FakeGitHub(fin.GitHub):
    """GitHub as `finish` sees it, recording what it changes."""

    def __init__(self, runs: list[dict | None], jobs: list[dict] | None = None, issues: list[dict] | None = None,
                 refuse_rerun: bool = False) -> None:
        super().__init__("cadmpeg/test")
        self.runs = runs  # successive answers to release_run; the last one repeats
        self.job_list = jobs or []
        self.issues = issues or []
        self.refuse_rerun = refuse_rerun
        self.calls: list[str] = []

    def newest_tag(self) -> tuple[str, str]:
        return "v0.7.9", "abc"

    def release_run(self, tag: str, sha: str) -> dict | None:
        return self.runs.pop(0) if len(self.runs) > 1 else self.runs[0]

    def jobs(self, run_id: int) -> list[dict]:
        return self.job_list

    def failures(self, jobs: list[dict]) -> list[str]:
        return [f"- `{job['name']}`" for job in jobs if job.get("conclusion") in fin.FAILED]

    def release_issues(self) -> list[dict]:
        return self.issues

    def comment(self, number: int, body: str) -> None:
        self.calls.append(f"comment {number}")

    def open_issue(self, title: str, body: str, assignee: str) -> dict:
        self.calls.append(f"open {title} -> {assignee}")
        return {"html_url": "https://github.test/issues/1"}

    def rerun(self, run: dict, jobs: list[dict]) -> str:
        self.calls.append(f"rerun {run['id']}")
        if self.refuse_rerun:
            raise fin.ReleaseError("HTTP 403: Rerun limit reached")
        return "re-ran its failed jobs"

    def force_cancel(self, run: dict) -> None:
        self.calls.append(f"force-cancel {run['id']}")

    def post(self, path: str, body: dict | None = None) -> object:
        self.calls.append(f"post {path}")
        return {}

    def patch(self, path: str, body: dict) -> object:
        self.calls.append(f"patch {path} {body.get('state_reason') or body.get('state', 'body')}")
        return {}


def finish(github: FakeGitHub, max_wait: float = 10) -> tuple[list[str], list[float]]:
    slept: list[float] = []
    with contextlib.redirect_stdout(io.StringIO()):
        summary = fin.finish(github, POLICY, dry_run=False, max_wait=timedelta(minutes=max_wait), assignee="owner",
                             now=lambda: NOW, sleep=slept.append)
    return summary, slept


class Pass(unittest.TestCase):
    def test_a_finished_release_closes_its_issue_then_says_so(self) -> None:
        github = FakeGitHub([release_run(conclusion="success")], issues=[issue()])
        finish(github)
        self.assertEqual(github.calls, ["patch issues/5 completed", "comment 5"])

    def test_an_early_failure_is_rerun_without_an_issue(self) -> None:
        github = FakeGitHub([release_run(attempt=1, ended=5)], [job("host", conclusion="failure")])
        finish(github)
        self.assertEqual(github.calls, ["rerun 7"])

    def test_a_retry_that_is_almost_due_is_waited_for(self) -> None:
        github = FakeGitHub([release_run(attempt=1, ended=1), release_run(attempt=1, ended=3)])
        _, slept = finish(github)
        self.assertEqual(slept, [60.0])
        self.assertEqual(github.calls, ["rerun 7"])

    def test_a_distant_retry_is_left_to_a_later_pass(self) -> None:
        github = FakeGitHub([release_run(attempt=6, ended=5)], issues=[issue()])
        _, slept = finish(github)
        self.assertEqual(slept, [])
        self.assertEqual(github.calls, ["patch issues/5 body"])

    def test_the_third_failure_is_rerun_and_files_an_assigned_issue(self) -> None:
        github = FakeGitHub([release_run(attempt=3, ended=15)], [job("host", conclusion="failure")])
        finish(github)
        self.assertEqual(github.calls, ["rerun 7", "open Release v0.7.9 needs attention -> owner"])

    def test_an_open_issue_is_updated_instead_of_filed_again(self) -> None:
        github = FakeGitHub([release_run(attempt=4, ended=15)], issues=[issue()])
        finish(github)
        self.assertEqual(github.calls, ["rerun 7", "patch issues/5 body"])

    def test_a_refused_rerun_files_an_issue(self) -> None:
        github = FakeGitHub([release_run(attempt=1, ended=5)], refuse_rerun=True)
        summary, _ = finish(github)
        self.assertEqual(github.calls, ["rerun 7", "open Release v0.7.9 needs attention -> owner"])
        self.assertIn("GitHub refused the re-run", "\n".join(summary))

    def test_a_stalled_run_is_force_cancelled(self) -> None:
        stuck = job("host", "in_progress", None, started=60, ended=None, steps=[step("Set up job", started=60, ended=59)])
        github = FakeGitHub([release_run("in_progress", None)], [stuck])
        finish(github)
        self.assertEqual(github.calls, ["force-cancel 7"])

    def test_closing_the_issue_by_hand_stops_the_retries(self) -> None:
        github = FakeGitHub([release_run(attempt=4, ended=15)], issues=[issue(state="closed", closed=20)])
        summary, _ = finish(github)
        self.assertEqual(github.calls, [])
        self.assertIn("closed by hand", "\n".join(summary))

    def test_an_issue_closed_before_the_run_began_does_not_stop_it(self) -> None:
        # The tag was deleted and cut again: the old issue belongs to the earlier try.
        github = FakeGitHub([release_run(attempt=3, ended=15, created=200)],
                            issues=[issue(state="closed", closed=400)])
        finish(github)
        self.assertEqual(github.calls, ["rerun 7", "open Release v0.7.9 needs attention -> owner"])

    def test_the_issue_of_an_older_tag_is_closed(self) -> None:
        github = FakeGitHub([release_run(conclusion="success")], issues=[issue(number=4, tag="v0.7.8")])
        finish(github)
        self.assertEqual(github.calls, ["patch issues/4 not_planned", "comment 4"])

    def test_a_tag_whose_run_never_started_files_an_issue_after_waiting(self) -> None:
        github = FakeGitHub([None])
        _, slept = finish(github)
        self.assertEqual(slept, [180.0])
        self.assertEqual(github.calls, ["open Release v0.7.9 needs attention -> owner"])

    def test_a_dry_run_changes_nothing(self) -> None:
        github = FakeGitHub([release_run(attempt=3, ended=15)], [job("host", conclusion="failure")])
        fin.finish(github, POLICY, dry_run=True, max_wait=timedelta(0), assignee="", now=lambda: NOW,
                   sleep=lambda seconds: None)
        self.assertEqual(github.calls, [])


class WireGitHub(fin.GitHub):
    """GitHub with the HTTP calls replaced: `refuse` lists paths that fail."""

    def __init__(self, refuse: tuple[str, ...] = ()) -> None:
        super().__init__("cadmpeg/test")
        self.refuse = refuse
        self.posted: list[str] = []

    def get(self, path: str) -> object:
        if any(part in path for part in self.refuse):
            raise fin.ReleaseError(f"gh api {path} failed: HTTP 403")
        return []

    def post(self, path: str, body: dict | None = None, retry: bool = True) -> object:
        self.posted.append(path)
        if any(part in path for part in self.refuse):
            raise fin.ReleaseError(f"gh api {path} failed: HTTP 403")
        return {}


class Wire(unittest.TestCase):
    def test_a_failure_whose_errors_cannot_be_read_is_still_listed(self) -> None:
        github = WireGitHub(refuse=("annotations",))
        lines = github.failures([job("host", conclusion="failure")])
        self.assertEqual(lines, ["- `host` (https://github.test/jobs/1): failure"])

    def test_a_refused_rerun_of_several_failed_jobs_reruns_the_first(self) -> None:
        github = WireGitHub(refuse=("rerun-failed-jobs",))
        failed = [job("build-local-artifacts (a)", conclusion="cancelled", job_id=11),
                  job("build-local-artifacts (b)", conclusion="cancelled", job_id=12)]
        github.rerun(release_run(conclusion="cancelled"), failed)
        self.assertEqual(github.posted, ["actions/runs/7/rerun-failed-jobs", "actions/jobs/11/rerun"])


class CreationsAreNotRetried(unittest.TestCase):
    """A timeout can hide a created issue; repeating the call would file it twice."""

    def calls_made(self, retry: bool) -> int:
        calls = []

        def fake_run(args, **kwargs):
            calls.append(args)
            return subprocess.CompletedProcess(args, 1, "", "gh: HTTP 502")

        with mock.patch.object(cut_release.subprocess, "run", fake_run), \
                mock.patch.object(cut_release.time, "sleep", lambda seconds: None):
            with self.assertRaises(fin.ReleaseError):
                cut_release.gh_api("repos/x/y/issues", "POST", {"title": "t"}, retry=retry)
        return len(calls)

    def test_a_creation_is_tried_once(self) -> None:
        self.assertEqual(self.calls_made(retry=False), 1)

    def test_other_calls_are_retried_on_server_errors(self) -> None:
        self.assertEqual(self.calls_made(retry=True), 4)


if __name__ == "__main__":
    unittest.main()
