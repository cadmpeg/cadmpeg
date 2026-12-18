#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""See the newest cadmpeg release through to the end without anyone watching.

Cut release (scripts/cut_release.py) pushes a release tag, and the tag push
starts the Release workflow (release.yml). The Finish release workflow
(.github/workflows/finish-release.yml) runs this script whenever a Release run
completes, and once an hour. Each pass looks at the newest release tag and its
Release run, and does the one thing that moves the release forward:

- A run that failed or was cancelled has its failed jobs re-run, whatever the
  error. Lost runners, artifact-storage errors and GitHub or crates.io outages
  all pass with time, and every job in release.yml is safe to run again.
  Retries wait 2 minutes, then 10, then an hour, and stop after attempt 30.
- A run that stalled is force-cancelled, and the next pass re-runs it. A run
  has stalled when a job has had no step running for 30 minutes (its runner is
  gone), when a job has run far longer than it ever takes, or when every job
  has finished but the run stays open.
- A release whose third attempt failed, or that GitHub will not re-run, gets
  an issue labelled release-failure that says what failed, assigned to the
  login in $ASSIGNEE. Retries continue while it is open, and it closes itself
  when the release finishes. Closing it by hand stops the retries. Deleting the
  tag also stops them, because only the newest release tag is followed; the
  issue of a tag that is no longer the newest is closed.

``--dry-run`` reads GitHub and prints the decision without acting on it.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
import time
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from typing import Callable

from cut_release import ReleaseError, gh_api, latest_release_run, next_patch, release_tags, write_summary

LABEL = "release-failure"
ISSUE_TITLE = "Release {tag} needs attention"
ISSUE_TITLE_RE = re.compile(r"^Release (\S+) needs attention$")
# Job conclusions that a re-run of failed jobs runs again.
FAILED = {"failure", "cancelled", "timed_out", "startup_failure"}
# Job statuses before a runner picks the job up.
WAITING = {"queued", "waiting", "pending", "requested"}


@dataclass(frozen=True)
class Policy:
    # Wait before re-running after attempt n fails: retry_waits[n - 1], then later_wait.
    retry_waits: tuple[timedelta, ...] = (
        timedelta(minutes=2), timedelta(minutes=2), timedelta(minutes=10), timedelta(minutes=10),
    )
    later_wait: timedelta = timedelta(hours=1)
    # GitHub refuses a 51st re-run of a run; this leaves room for re-runs started by hand.
    last_attempt: int = 30
    # The issue opens once this attempt has failed.
    issue_after: int = 3
    # A job with no step running for this long has lost its runner.
    idle_limit: timedelta = timedelta(minutes=30)
    # Longer than any job takes: a macOS build takes about two hours.
    build_limit: timedelta = timedelta(hours=5)
    job_limit: timedelta = timedelta(hours=3)
    # A job still waiting for a runner after this long will not get one.
    # GitHub itself cancels a hosted job it cannot place within about 15 minutes.
    queue_limit: timedelta = timedelta(hours=3)
    # A pushed tag starts its Release run within seconds; allow this long.
    start_wait: timedelta = timedelta(minutes=3)

    def retry_wait(self, attempt: int) -> timedelta:
        if 1 <= attempt <= len(self.retry_waits):
            return self.retry_waits[attempt - 1]
        return self.later_wait


@dataclass(frozen=True)
class Decision:
    # "done", "running", "wait", "rerun", "stalled", "exhausted", "blocked", "missing"
    kind: str
    reason: str
    wait: timedelta = timedelta(0)


def parse_time(text: str | None) -> datetime | None:
    return datetime.fromisoformat(text.replace("Z", "+00:00")) if text else None


def latest(times: list[datetime | None]) -> datetime | None:
    return max((moment for moment in times if moment), default=None)


def span(delta: timedelta) -> str:
    minutes = max(0, int(delta.total_seconds() // 60))
    return f"{minutes // 60}h{minutes % 60:02d}m" if minutes >= 60 else f"{minutes}m"


# Decisions -----------------------------------------------------------------


def stall_reason(run: dict, jobs: list[dict], now: datetime, policy: Policy) -> str | None:
    """Why an open run will not finish by itself, or None while it is still moving."""
    for job in jobs:
        name = job.get("name", "?")
        if job.get("status") in WAITING:
            queued = parse_time(job.get("created_at") or job.get("started_at"))
            if queued and now - queued > policy.queue_limit:
                return f"`{name}` has waited {span(now - queued)} for a runner"
            continue
        if job.get("status") != "in_progress":
            continue
        started = parse_time(job.get("started_at"))
        limit = policy.build_limit if name.startswith("build-") else policy.job_limit
        if started and now - started > limit:
            return f"`{name}` has been running for {span(now - started)}"
        steps = job.get("steps") or []
        if any(step.get("status") == "in_progress" for step in steps):
            continue
        last = latest([started, *(parse_time(step.get(key)) for step in steps for key in ("started_at", "completed_at"))])
        if last and now - last > policy.idle_limit:
            return f"`{name}` has had no step running since {last:%H:%M} UTC, so its runner is gone"
    if not jobs:
        opened = parse_time(run.get("run_started_at") or run.get("created_at"))
        if opened and now - opened > policy.queue_limit:
            return f"the run has started no job in {span(now - opened)}"
    elif all(job.get("status") == "completed" for job in jobs):
        # A re-run lists the jobs it carried over as completed before its own
        # jobs start, so the attempt's start counts as activity too.
        last = latest([parse_time(run.get("run_started_at")), *(parse_time(job.get("completed_at")) for job in jobs)])
        if last and now - last > policy.idle_limit:
            return f"every job finished by {last:%H:%M} UTC, but the run is still open"
    return None


def decide(run: dict | None, jobs: list[dict], now: datetime, policy: Policy) -> Decision:
    """What moves the release forward, given its Release run and that run's latest jobs."""
    if run is None:
        return Decision("missing", "pushing the tag started no Release run")
    attempt = int(run.get("run_attempt") or 1)
    if run.get("status") != "completed":
        reason = stall_reason(run, jobs, now, policy)
        return Decision("stalled", reason) if reason else Decision("running", f"attempt {attempt} is running")
    if run.get("conclusion") == "success":
        return Decision("done", f"attempt {attempt} succeeded")
    ended = f"attempt {attempt} ended in {run.get('conclusion')}"
    if attempt >= policy.last_attempt:
        return Decision("exhausted", f"{ended}; retries stop at attempt {policy.last_attempt}")
    ready = (parse_time(run.get("updated_at")) or now) + policy.retry_wait(attempt)
    if ready > now:
        return Decision("wait", f"{ended}; the next retry starts after {ready:%H:%M} UTC", ready - now)
    return Decision("rerun", ended)


def needs_person(decision: Decision, attempt: int, policy: Policy) -> bool:
    if decision.kind in ("missing", "exhausted", "blocked"):
        return True
    return decision.kind in ("wait", "rerun") and attempt >= policy.issue_after


def issue_body(tag: str, run: dict | None, decision: Decision, failures: list[str], policy: Policy) -> str:
    version = tag.removeprefix("v")
    if run is None:
        return "\n".join([
            f"Pushing {tag} started no Release run, so nothing from {tag} has been published.",
            "",
            f"Delete the {tag} tag, then run Cut release with version {version}.",
        ]) + "\n"
    lines = [f"The {tag} release has not finished. Release run: {run.get('html_url')}", ""]
    if failures:
        lines += [f"Failed in attempt {run.get('run_attempt')}:", "", *failures, ""]
    if decision.kind == "exhausted":
        lines.append(f"Finish release has stopped re-running it: {decision.reason}.")
    elif decision.kind == "blocked":
        lines.append(f"Finish release cannot re-run it. {decision.reason}")
    else:
        lines.append(f"Finish release keeps re-running the failed jobs: {decision.reason}.")
        lines.append(f"It stops after attempt {policy.last_attempt}.")
    lines += [
        "",
        "A retry runs the tagged code and workflows again. If the same error repeats:",
        "",
        "- When the cause is outside the repository (a secret, a token, a service), fix it there."
        f" The next retry picks it up; run Cut release with version {version} to retry at once.",
        "- When the cause is in the code or the workflows, fix it on main and release a new version:"
        f" run Cut release with version {next_patch(version)}.",
        "",
        "This issue closes itself when the release finishes. Closing it by hand stops the retries.",
    ]
    return "\n".join(lines) + "\n"


# GitHub ----------------------------------------------------------------------


class GitHub:
    def __init__(self, repo: str) -> None:
        self.repo = repo

    def get(self, path: str) -> object:
        return gh_api(f"repos/{self.repo}/{path}")

    def post(self, path: str, body: dict | None = None, retry: bool = True) -> object:
        return gh_api(f"repos/{self.repo}/{path}", "POST", body, retry)

    def patch(self, path: str, body: dict) -> object:
        return gh_api(f"repos/{self.repo}/{path}", "PATCH", body)

    def newest_tag(self) -> tuple[str, str]:
        """The newest release tag and the commit it names."""
        refs = {ref["ref"].removeprefix("refs/tags/"): ref["object"] for ref in self.get("git/matching-refs/tags/v")}
        ordered = release_tags(refs)
        if not ordered:
            raise ReleaseError("no release tag exists")
        target = refs[ordered[-1]]
        sha = target["sha"]
        if target["type"] == "tag":
            sha = self.get(f"git/tags/{sha}")["object"]["sha"]
        return ordered[-1], sha

    def release_run(self, tag: str, sha: str) -> dict | None:
        data = self.get(f"actions/runs?head_sha={sha}&per_page=100")
        return latest_release_run(data.get("workflow_runs", []), tag)

    def jobs(self, run_id: int) -> list[dict]:
        return list(self.get(f"actions/runs/{run_id}/jobs?per_page=100").get("jobs", []))

    def failures(self, jobs: list[dict]) -> list[str]:
        """One line per failed job, with the errors GitHub recorded for it."""
        lines = []
        for job in jobs:
            if job.get("conclusion") not in FAILED:
                continue
            try:
                notes = self.get(f"check-runs/{job['id']}/annotations")
            except ReleaseError:
                notes = []  # the issue still names the job and links its log
            errors = [
                re.sub(r"\s+", " ", note.get("message", "")).strip()[:300]
                for note in notes if note.get("annotation_level") == "failure"
            ]
            detail = "; ".join(errors[:2]) or job.get("conclusion", "")
            lines.append(f"- `{job.get('name')}` ({job.get('html_url')}): {detail}")
        return lines

    def release_issues(self) -> list[dict]:
        """Issues this script filed, newest first."""
        issues = self.get(f"issues?labels={LABEL}&state=all&sort=created&direction=desc&per_page=100")
        return [issue for issue in issues if "pull_request" not in issue and ISSUE_TITLE_RE.match(issue.get("title", ""))]

    def comment(self, number: int, body: str) -> None:
        """Best effort: a lost comment is better than a repeated one."""
        try:
            self.post(f"issues/{number}/comments", {"body": body}, retry=False)
        except ReleaseError as error:
            print(f"::warning::could not comment on issue {number}: {error}")

    def open_issue(self, title: str, body: str, assignee: str) -> dict:
        try:
            self.post("labels", {"name": LABEL, "color": "B60205", "description": "A release that did not finish"})
        except ReleaseError as error:
            if "HTTP 422" not in str(error):  # 422: the label exists
                raise
        issue = {"title": title, "body": body, "labels": [LABEL]}
        # Not retried: a timeout can hide a created issue, and the next pass
        # finds an issue that exists or files one that does not.
        if assignee:
            try:
                return self.post("issues", {**issue, "assignees": [assignee]}, retry=False)
            except ReleaseError as error:
                if "HTTP 422" not in str(error):  # 422: not an assignable login
                    raise
                print(f"::warning::could not assign the issue to {assignee}: {error}")
        return self.post("issues", issue, retry=False)

    def rerun(self, run: dict, jobs: list[dict]) -> str:
        try:
            self.post(f"actions/runs/{run['id']}/rerun-failed-jobs")
            return "re-ran its failed jobs"
        except ReleaseError:
            # GitHub has refused to re-run the failed jobs of a cancelled run.
            # One job can still be re-run on its own; later passes re-run the rest.
            failed = [job for job in jobs if job.get("conclusion") in FAILED]
            if not failed:
                raise
            self.post(f"actions/jobs/{failed[0]['id']}/rerun")
            return f"re-ran `{failed[0]['name']}`"

    def force_cancel(self, run: dict) -> None:
        try:
            self.post(f"actions/runs/{run['id']}/force-cancel")
        except ReleaseError as error:
            if "HTTP 409" not in str(error):  # 409: the run finished meanwhile
                raise


# The pass ------------------------------------------------------------------


def utcnow() -> datetime:
    return datetime.now(timezone.utc)


def finish(
    github: GitHub, policy: Policy, *, dry_run: bool, max_wait: timedelta, assignee: str,
    now: Callable[[], datetime] = utcnow, sleep: Callable[[float], None] = time.sleep,
) -> list[str]:
    tag, sha = github.newest_tag()
    summary = [f"## Finish release {tag}{' (dry run)' if dry_run else ''}", ""]

    def look() -> tuple[dict | None, list[dict], Decision]:
        run = github.release_run(tag, sha)
        jobs = github.jobs(run["id"]) if run else []
        return run, jobs, decide(run, jobs, now(), policy)

    run, jobs, decision = look()
    if decision.kind == "missing" and not dry_run:
        sleep(policy.start_wait.total_seconds())
        run, jobs, decision = look()
    if decision.kind == "wait" and decision.wait <= max_wait:
        print(f"{tag}: {decision.reason}; waiting", flush=True)
        sleep(decision.wait.total_seconds())
        run, jobs, decision = look()
    if run:
        summary.append(f"- Release run: {run.get('html_url')} (attempt {run.get('run_attempt')})")

    title = ISSUE_TITLE.format(tag=tag)
    issues = github.release_issues()
    for stale in issues:
        if stale.get("state") == "open" and stale.get("title") != title:
            # Its tag was deleted or a newer release was cut; nothing follows it now.
            if dry_run:
                summary.append(f"- dry run: would close {stale.get('html_url')}")
                continue
            github.patch(f"issues/{stale['number']}", {"state": "closed", "state_reason": "not_planned"})
            github.comment(stale["number"], f"No longer followed: {tag} is now the newest release tag.")
            summary.append(f"- Closed {stale.get('html_url')}, which is about an older tag")
    issue = next((candidate for candidate in issues if candidate.get("title") == title), None)
    if issue and issue.get("state") == "closed":
        closed = parse_time(issue.get("closed_at"))
        started = parse_time(run.get("created_at")) if run else None
        if decision.kind != "done" and (started is None or (closed and closed > started)):
            summary.append(f"- {issue.get('html_url')} was closed by hand, so {tag} is left alone: {decision.reason}")
            return summary
        issue = None  # closed before this run began: it belongs to an earlier try at this tag

    if decision.kind == "rerun":
        if dry_run:
            summary.append(f"- dry run: would re-run its failed jobs ({decision.reason})")
        else:
            try:
                summary.append(f"- {decision.reason}; {github.rerun(run, jobs)}")
            except ReleaseError as error:
                fresh = github.release_run(tag, sha)
                if fresh and (fresh.get("status") != "completed" or fresh.get("run_attempt") != run.get("run_attempt")):
                    summary.append("- Someone else re-ran it first")
                    return summary
                decision = Decision("blocked", f"GitHub refused the re-run: {error}")
    elif decision.kind == "stalled":
        if dry_run:
            summary.append(f"- dry run: would force-cancel it, then re-run it: {decision.reason}")
        else:
            github.force_cancel(run)
            summary.append(f"- Force-cancelled it ({decision.reason}); the next pass re-runs it")
    if decision.kind not in ("rerun", "stalled"):
        summary.append(f"- {decision.reason}")

    attempt = int(run.get("run_attempt") or 1) if run else 0
    if decision.kind == "done":
        if issue and issue.get("state") == "open" and not dry_run:
            # Close first: a repeated close is harmless, a repeated comment is noise.
            github.patch(f"issues/{issue['number']}", {"state": "closed", "state_reason": "completed"})
            github.comment(issue["number"], f"{tag} has been released: https://github.com/{github.repo}/releases/tag/{tag}")
            summary.append(f"- Closed {issue.get('html_url')}")
    elif needs_person(decision, attempt, policy):
        # While a retry runs, the issue keeps the failures that led to it.
        body = issue_body(tag, run, decision, github.failures(jobs) if run else [], policy)
        if dry_run:
            summary += ["- dry run: would open or update the issue:", "", body]
        elif issue:
            if issue.get("body") != body:
                github.patch(f"issues/{issue['number']}", {"body": body})
            summary.append(f"- Updated {issue.get('html_url')}")
        else:
            created = github.open_issue(title, body, assignee)
            summary.append(f"- Opened {created.get('html_url')}")
    return summary


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repo", required=True, help="GitHub repository as OWNER/NAME")
    parser.add_argument("--dry-run", action="store_true", help="decide, but re-run, cancel and file nothing")
    args = parser.parse_args(argv)
    try:
        summary = finish(
            GitHub(args.repo), Policy(), dry_run=args.dry_run,
            # A retry due within 10 minutes is waited for; a later one is left to the hourly pass.
            max_wait=timedelta(minutes=0 if args.dry_run else 10),
            assignee=os.environ.get("ASSIGNEE", "").strip(),
        )
    except ReleaseError as error:
        print(f"::error::{error}", file=sys.stderr)
        write_summary(["## Finish release failed", "", str(error)])
        return 1
    write_summary(summary)
    return 0


if __name__ == "__main__":
    sys.exit(main())
