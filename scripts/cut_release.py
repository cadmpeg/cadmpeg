#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Cut a cadmpeg release from a commit on main whose CI already passed.

The Cut release workflow (.github/workflows/cut-release.yml) runs this script.
A release never waits for CI and never races main:

1. Choose the release commit: the newest first-parent commit of main with a
   successful CI run, or the commit passed with ``--commit``. CI on main is
   cumulative (each push run tests every commit since the last passing run),
   so that commit carries main's usual gate.
2. Tag it. If its workspace version is lower than the release version, tag a
   bump commit made on top of it instead. The bump changes only version
   strings, so it is checked with ``cargo metadata --locked`` rather than
   with another CI run. The tag commit need not be on main.
3. Land the same bump on main's tip, so later commits carry the released
   version. A race with a merge restarts this step; it never blocks the
   release, which the tag push has already started.

Finish release (scripts/finish_release.py) then sees the Release run through.
The script is idempotent. Run it again with the same version and it resumes:
an existing tag is kept, a failed Release run is re-run, and a missing bump
on main is landed. A version number is never spent on a failure of the
release machinery.

Without ``--version`` the script resumes the newest tag whose Release run has
not succeeded, or else releases the next patch version.

``--dry-run`` does everything except push and re-run: it reads GitHub, builds
and checks the bump commit, and prints what it would do. Pull requests that
touch the release machinery run it this way.

Requires ``git``, ``cargo`` and an authenticated ``gh``. Pushes authenticate
with the token in the ``RELEASE_TOKEN`` environment variable.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib
from dataclasses import dataclass
from pathlib import Path
from typing import Callable, Iterable

CI_WORKFLOW = ".github/workflows/ci.yml"
RELEASE_WORKFLOW = ".github/workflows/release.yml"
# Events whose CI run tests a main commit as it stands on main. A
# pull_request run tests a merge preview, not the commit main received.
GATING_EVENTS = {"push", "schedule", "workflow_dispatch"}
# How far back on main to look for a commit whose CI passed.
MAX_CANDIDATES = 60
MAIN_PUSH_ATTEMPTS = 10
VERSION_RE = re.compile(r"^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$")
BUMP_SUBJECT = "Bump workspace version to {version}"


class ReleaseError(Exception):
    """A condition that stops the release with a message for the person running it."""


# Versions ------------------------------------------------------------------


def parse_version(text: str) -> tuple:
    """A sort key for a SemVer version; a pre-release sorts before its release."""
    match = VERSION_RE.match(text.removeprefix("v"))
    if not match:
        raise ReleaseError(f"'{text}' is not a major.minor.patch version (e.g. 0.7.9)")
    major, minor, patch, pre = match.groups()
    pre_key: tuple = (1,) if pre is None else (0, *(
        (0, int(part), "") if part.isdigit() else (1, 0, part) for part in pre.split(".")
    ))
    return (int(major), int(minor), int(patch), pre_key)


def normalize_version(text: str) -> str:
    version = text.strip().removeprefix("v")
    parse_version(version)
    return version


def next_patch(version: str) -> str:
    major, minor, patch, pre = parse_version(version)
    if pre != (1,):
        # 0.8.0-rc.1 is followed by 0.8.0.
        return f"{major}.{minor}.{patch}"
    return f"{major}.{minor}.{patch + 1}"


def release_tags(tags: dict[str, str]) -> list[str]:
    """The tags that name a release version, oldest version first."""
    versions = []
    for tag in tags:
        try:
            versions.append((parse_version(tag), tag))
        except ReleaseError:
            continue
    return [tag for _, tag in sorted(versions)]


def workspace_version(cargo_toml: str) -> str:
    data = tomllib.loads(cargo_toml)
    try:
        return data["workspace"]["package"]["version"]
    except KeyError as error:
        raise ReleaseError("Cargo.toml has no [workspace.package] version") from error


# Decisions -----------------------------------------------------------------


def ci_passed(runs: Iterable[dict]) -> bool:
    return any(
        run.get("path") == CI_WORKFLOW
        and run.get("event") in GATING_EVENTS
        and run.get("conclusion") == "success"
        for run in runs
    )


def newest_green(commits: list[str], runs_of: Callable[[str], list[dict]]) -> str | None:
    """The first commit, newest first, with a successful CI run on main."""
    for sha in commits:
        if ci_passed(runs_of(sha)):
            return sha
    return None


def latest_release_run(runs: Iterable[dict], tag: str) -> dict | None:
    matching = [
        run for run in runs
        if run.get("path") == RELEASE_WORKFLOW and run.get("head_branch") == tag
    ]
    return max(matching, key=lambda run: run.get("created_at", ""), default=None)


def release_finished(run: dict | None) -> bool:
    return bool(run) and run.get("status") == "completed" and run.get("conclusion") == "success"


@dataclass(frozen=True)
class ReleaseRunAction:
    kind: str  # "done", "running", "rerun", "missing"
    run_id: int | None = None


def release_run_action(run: dict | None) -> ReleaseRunAction:
    if run is None:
        return ReleaseRunAction("missing")
    if run.get("status") != "completed":
        return ReleaseRunAction("running", run.get("id"))
    if run.get("conclusion") == "success":
        return ReleaseRunAction("done", run.get("id"))
    return ReleaseRunAction("rerun", run.get("id"))


def default_version(tags: dict[str, str], release_run_of: Callable[[str], dict | None]) -> str:
    """Resume the newest release tag that has not finished, or else the next patch."""
    ordered = release_tags(tags)
    if not ordered:
        raise ReleaseError("no release tag exists; pass --version")
    newest = ordered[-1]
    if not release_finished(release_run_of(newest)):
        return newest.removeprefix("v")
    return next_patch(newest.removeprefix("v"))


@dataclass(frozen=True)
class Plan:
    kind: str  # "resume", "tag", "bump"
    version: str
    commit: str | None = None


def plan_release(version: str, tags: dict[str, str], commit: str | None, current: str | None) -> Plan:
    """What to do for `version`, given the release tags and the release commit's version."""
    tag = f"v{version}"
    if tag in tags:
        return Plan("resume", version, tags[tag])
    ordered = release_tags(tags)
    if ordered and parse_version(version) <= parse_version(ordered[-1]):
        raise ReleaseError(f"{tag} is not newer than the latest release tag {ordered[-1]}")
    if commit is None or current is None:
        raise ReleaseError("no release commit")
    if parse_version(current) == parse_version(version):
        return Plan("tag", version, commit)
    if parse_version(current) < parse_version(version):
        return Plan("bump", version, commit)
    raise ReleaseError(f"{commit[:12]} already carries version {current}, which is newer than {version}")


# GitHub and git --------------------------------------------------------------


def run(args: list[str], cwd: Path | None = None, check: bool = True, quiet: bool = False) -> str:
    if not quiet:
        print("+", " ".join(redact(arg) for arg in args), flush=True)
    result = subprocess.run(args, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    if check and result.returncode != 0:
        raise ReleaseError(f"{' '.join(redact(a) for a in args[:3])} failed:\n{redact(result.stderr)}")
    return result.stdout


def redact(text: str) -> str:
    return re.sub(r"x-access-token:[^@]+@", "x-access-token:***@", text)


def gh_api(path: str, method: str = "GET", body: dict | None = None, retry: bool = True) -> object:
    """A GitHub API call through gh. `body` is sent as JSON.

    Transient failures are retried unless `retry` is false: a call that creates
    something must not be repeated after a timeout that may hide its success.
    """
    args = ["gh", "api", "-X", method, path]
    if body is not None:
        args += ["--input", "-"]
    for attempt in range(1, 5 if retry else 2):
        result = subprocess.run(
            args, input=None if body is None else json.dumps(body),
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        if result.returncode == 0:
            return json.loads(result.stdout) if result.stdout.strip() else None
        transient = re.search(r"HTTP (5\d\d|429)|timeout|connection", result.stderr, re.IGNORECASE)
        if not transient or not retry or attempt == 4:
            raise ReleaseError(f"gh api {path} failed: {result.stderr.strip()}")
        time.sleep(5 * attempt)
    raise AssertionError("unreachable")


class Repo:
    def __init__(self, root: Path, repo: str, dry_run: bool) -> None:
        self.root = root
        self.repo = repo
        self.dry_run = dry_run

    def git(self, *args: str, cwd: Path | None = None, check: bool = True, quiet: bool = False) -> str:
        return run(["git", *args], cwd=cwd or self.root, check=check, quiet=quiet)

    def fetch_main(self) -> str:
        shallow = self.git("rev-parse", "--is-shallow-repository", quiet=True).strip() == "true"
        depth = [f"--depth={MAX_CANDIDATES + 1}"] if shallow else []
        self.git("fetch", "--no-tags", *depth, "origin", "+refs/heads/main:refs/remotes/origin/main")
        return self.git("rev-parse", "origin/main", quiet=True).strip()

    def remote_tags(self) -> dict[str, str]:
        """Tag name -> commit, for every v* tag on origin."""
        tags: dict[str, str] = {}
        for line in self.git("ls-remote", "--tags", "origin", "refs/tags/v*", quiet=True).splitlines():
            sha, ref = line.split("\t")
            name = ref.removeprefix("refs/tags/")
            if name.endswith("^{}"):
                tags[name.removesuffix("^{}")] = sha
            else:
                tags.setdefault(name, sha)
        return tags

    def fetch_tag(self, tag: str, sha: str) -> None:
        if not self.has(sha):
            self.git("fetch", "--no-tags", "--depth=1", "origin", f"refs/tags/{tag}")

    def has(self, sha: str) -> bool:
        return subprocess.run(
            ["git", "cat-file", "-e", f"{sha}^{{commit}}"], cwd=self.root,
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        ).returncode == 0

    def first_parents(self, ref: str, count: int) -> list[str]:
        return self.git("rev-list", "--first-parent", f"--max-count={count}", ref, quiet=True).split()

    def version_at(self, sha: str) -> str:
        return workspace_version(self.git("show", f"{sha}:Cargo.toml", quiet=True))

    def runs_of(self, sha: str) -> list[dict]:
        # Only head_sha filters the query. GitHub's status-filtered run listing
        # has omitted a completed run, which left the old wait loop polling a
        # green commit for six hours; conclusions are read from the runs.
        data = gh_api(f"repos/{self.repo}/actions/runs?head_sha={sha}&per_page=100")
        return list(data.get("workflow_runs", [])) if isinstance(data, dict) else []


# Steps ---------------------------------------------------------------------


def write_summary(lines: list[str]) -> None:
    path = os.environ.get("GITHUB_STEP_SUMMARY")
    text = "\n".join(lines) + "\n"
    print(text)
    if path:
        with open(path, "a", encoding="utf-8") as summary:
            summary.write(text)


def identity(repo: Repo) -> tuple[str, str]:
    slug = os.environ.get("APP_SLUG")
    if not slug:
        return ("cadmpeg-release dry run", "noreply@github.com")
    bot_id = gh_api(f"users/{slug}[bot]")["id"]  # type: ignore[index]
    return (f"{slug}[bot]", f"{bot_id}+{slug}[bot]@users.noreply.github.com")


def push_url(repo: Repo) -> str:
    token = os.environ.get("RELEASE_TOKEN")
    if not token:
        raise ReleaseError("RELEASE_TOKEN is not set; a release push needs the release App token")
    return f"https://x-access-token:{token}@github.com/{repo.repo}.git"


def bump_commit(repo: Repo, base: str, version: str, author: tuple[str, str]) -> str:
    """A commit on top of `base` that sets the workspace version, checked by cargo."""
    scratch = Path(tempfile.mkdtemp(prefix="cadmpeg-bump-"))
    worktree = scratch / "tree"
    try:
        repo.git("worktree", "add", "--detach", str(worktree), base)
        run([sys.executable, "scripts/set-workspace-version.py", version], cwd=worktree)
        run(["cargo", "update", "--workspace", "--quiet"], cwd=worktree)
        metadata = json.loads(run(
            ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=worktree, quiet=True,
        ))
        members = set(metadata["workspace_members"])
        stale = sorted(
            f"{package['name']} {package['version']}"
            for package in metadata["packages"]
            if package["id"] in members and package.get("publish") != [] and package["version"] != version
        )
        if stale:
            raise ReleaseError(f"workspace members not at {version} after the bump: {', '.join(stale)}")
        changed = repo.git("status", "--porcelain", cwd=worktree, quiet=True).split("\n")
        unexpected = [line for line in changed if line and line[3:] not in {"Cargo.toml", "Cargo.lock"}]
        if unexpected:
            raise ReleaseError(f"the bump changed more than Cargo.toml and Cargo.lock: {unexpected}")
        name, email = author
        repo.git("add", "Cargo.toml", "Cargo.lock", cwd=worktree)
        # Local hooks are a developer's setup (this repository's run a workspace
        # clippy); the bump is checked above, so it never depends on them.
        repo.git(
            "-c", f"user.name={name}", "-c", f"user.email={email}", "-c", "core.hooksPath=/dev/null",
            "commit", "--quiet", "-s", "-m", BUMP_SUBJECT.format(version=version), cwd=worktree,
        )
        return repo.git("rev-parse", "HEAD", cwd=worktree, quiet=True).strip()
    finally:
        repo.git("worktree", "remove", "--force", str(worktree), check=False, quiet=True)
        shutil.rmtree(scratch, ignore_errors=True)


def push_tag(repo: Repo, version: str, sha: str) -> None:
    ref = f"refs/tags/v{version}"
    if repo.dry_run:
        print(f"dry run: would push {ref} -> {sha}")
        return
    repo.git("-c", "http.https://github.com/.extraheader=", "push", push_url(repo), f"{sha}:{ref}")


def resume_release_run(repo: Repo, version: str, tag_sha: str) -> list[str]:
    tag = f"v{version}"
    action = release_run_action(latest_release_run(repo.runs_of(tag_sha), tag))
    url = f"https://github.com/{repo.repo}/actions/runs/{action.run_id}"
    if action.kind == "done":
        return [f"- Release run for {tag} already succeeded: {url}"]
    if action.kind == "running":
        return [f"- Release run for {tag} is still running: {url}"]
    if action.kind == "missing":
        # Release runs on a tag push made with the App token. A tag pushed any
        # other way starts no run, and only deleting and re-pushing it would.
        raise ReleaseError(
            f"{tag} exists but has no Release run. If the tag was pushed a moment ago, wait a minute "
            f"and run Cut release with version {version} again. Otherwise the tag was not pushed with "
            f"the release App token: delete it, then run Cut release with version {version}."
        )
    if repo.dry_run:
        return [f"- dry run: would re-run the failed jobs of the Release run for {tag}: {url}"]
    run(["gh", "run", "rerun", str(action.run_id), "--failed", "--repo", repo.repo])
    return [f"- Re-ran the failed jobs of the Release run for {tag}: {url}"]


def land_on_main(repo: Repo, version: str, author: tuple[str, str]) -> list[str]:
    """Bring main's workspace version up to `version`; retried when main moves."""
    for attempt in range(1, MAIN_PUSH_ATTEMPTS + 1):
        tip = repo.fetch_main()
        current = repo.version_at(tip)
        if parse_version(current) >= parse_version(version):
            return [f"- main already carries version {current} at {tip[:12]}"]
        sha = bump_commit(repo, tip, version, author)
        if repo.dry_run:
            return [f"- dry run: would push {sha[:12]} (bump to {version} on {tip[:12]}) to main"]
        result = subprocess.run(
            ["git", "-c", "http.https://github.com/.extraheader=", "push", push_url(repo), f"{sha}:refs/heads/main"],
            cwd=repo.root, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
        print(redact(result.stdout))
        if result.returncode == 0:
            return [f"- Landed the bump to {version} on main: {sha[:12]}"]
        if not re.search(r"\[rejected\]|non-fast-forward|fetch first", result.stdout):
            raise ReleaseError("pushing the version bump to main failed")
        print(f"main moved during the bump (attempt {attempt}); retrying")
    raise ReleaseError(f"main kept moving; run Cut release with version {version} again to land the bump")


def cut(repo: Repo, version_arg: str | None, commit_arg: str | None) -> list[str]:
    main_tip = repo.fetch_main()
    tags = repo.remote_tags()
    release_run_of = lambda tag: latest_release_run(repo.runs_of(tags[tag]), tag)  # noqa: E731
    version = normalize_version(version_arg) if version_arg else default_version(tags, release_run_of)
    tag = f"v{version}"
    summary = [f"## Cut release {tag}{' (dry run)' if repo.dry_run else ''}", ""]
    author = identity(repo)

    if tag in tags:
        tag_sha = tags[tag]
        repo.fetch_tag(tag, tag_sha)
        tagged = repo.version_at(tag_sha)
        if tagged != version:
            raise ReleaseError(f"{tag} points at {tag_sha[:12]}, whose workspace version is {tagged}")
        summary.append(f"- {tag} already exists at {tag_sha[:12]}; resuming")
        summary += resume_release_run(repo, version, tag_sha)
        summary += land_on_main(repo, version, author)
        return summary

    if commit_arg:
        commit = repo.git("rev-parse", "--verify", f"{commit_arg}^{{commit}}", quiet=True).strip()
        ancestor = subprocess.run(
            ["git", "merge-base", "--is-ancestor", commit, main_tip], cwd=repo.root,
        ).returncode == 0
        if not ancestor:
            raise ReleaseError(f"{commit[:12]} is not on main")
        if not ci_passed(repo.runs_of(commit)):
            raise ReleaseError(f"CI has not passed on {commit[:12]}")
        behind = None
    else:
        candidates = repo.first_parents(main_tip, MAX_CANDIDATES)
        found = newest_green(candidates, repo.runs_of)
        if found is None:
            raise ReleaseError(f"none of the last {MAX_CANDIDATES} commits on main has a successful CI run")
        commit = found
        behind = candidates.index(commit)

    plan = plan_release(version, tags, commit, repo.version_at(commit))
    subject = repo.git("log", "-1", "--format=%s", commit, quiet=True).strip()
    summary.append(f"- Release commit: {commit[:12]} {subject}")
    if behind:
        summary.append(f"  ({behind} newer commit(s) on main have no passing CI run yet; they go in a later release)")

    if plan.kind == "tag":
        tag_sha = commit
        summary.append(f"- {commit[:12]} already carries version {version}; tagging it")
    else:
        tag_sha = bump_commit(repo, commit, version, author)
        summary.append(f"- Bump commit: {tag_sha[:12]} ({repo.version_at(commit)} -> {version})")
    push_tag(repo, version, tag_sha)
    summary.append(f"- {'dry run: would push' if repo.dry_run else 'Pushed'} {tag}, which starts the Release workflow")
    summary.append("- Finish release sees the Release run through, and opens an issue if it needs you")
    summary += land_on_main(repo, version, author)
    return summary


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repo", required=True, help="GitHub repository as OWNER/NAME")
    parser.add_argument("--version", help="release version, e.g. 0.7.9 (default: resume or next patch)")
    parser.add_argument("--commit", help="commit on main to release (default: newest with passing CI)")
    parser.add_argument("--dry-run", action="store_true", help="push nothing and re-run nothing")
    args = parser.parse_args(argv)

    root = Path(run(["git", "rev-parse", "--show-toplevel"], quiet=True).strip())
    repo = Repo(root, args.repo, args.dry_run)
    try:
        summary = cut(repo, args.version or None, args.commit or None)
    except ReleaseError as error:
        print(f"::error::{error}", file=sys.stderr)
        write_summary(["## Cut release failed", "", str(error)])
        return 1
    write_summary(summary)
    return 0


if __name__ == "__main__":
    sys.exit(main())
