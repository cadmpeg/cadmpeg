#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Write the GitHub release notes for a release tag as Markdown on stdout.

The notes have these sections, each only when it has content:

* Highlights: curated ``### Highlights`` sections from changelog fragments
  added by the release.
* Compatibility: an IR_VERSION change, curated ``### Breaking`` lines from
  changelog fragments added by the release, and every line of the
  ``## Breaking change`` section of a pull-request description (collapsed
  into a ``<details>`` list when fragments supply ``### Breaking`` notes or
  when more than 10 pull-request entries are present).
* Support levels: changed headline levels in ``dialect-support.toml``.
* Changes: one collapsed list per area, from the commit subject scope.
* Contributors: the GitHub logins of the change authors, without bots.

The changes are the first-parent commits after the previous release tag (the
release tag with the next lower version) that are not in that release.
The fragments are the ``changelog.d/*.md`` files that the release adds
(``changelog.d/README.md`` states their form).
Pull-request data comes from the GitHub GraphQL API through ``gh``, so ``gh``
must be authenticated. A commit whose merged pull request GitHub does not
associate with it (a rewritten history) takes the pull request its subject
names.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tomllib
from dataclasses import dataclass
from pathlib import PurePosixPath

IR_FILE = "crates/cadmpeg-ir/src/document.rs"
IR_VERSION = re.compile(r'pub const IR_VERSION: &str = "(\d+)";')
SUPPORT_FILE = "crates/cadmpeg-registry/docs/dialect-support.toml"
DEPENDENCY_BOT = "dependabot[bot]"
SCOPE = re.compile(r"^([A-Za-z0-9][\w+-]*(?:, ?[A-Za-z0-9][\w+-]*)*): +(.+)$")
TAG_VERSION = re.compile(r"^v(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$")
PR_SUFFIX = re.compile(r"\s*\(#(\d+)\)$")
BREAKING_HEADING = re.compile(r"^#{2,3}\s*Breaking changes?\s*$", re.IGNORECASE)
HEADING = re.compile(r"^#{1,6}\s")
COMMENT = re.compile(r"<!--.*?-->", re.DOTALL)
BREAKING = re.compile(r"^Breaking:\s*", re.IGNORECASE)
NO_NOTE = {"", "-", "none", "n/a", "na"}
FIRST_SENTENCE = re.compile(r"[.:;](?:\s|$)")
FRAGMENT_DIR = "changelog.d"
FRAGMENT_README = "README.md"
FRAGMENT_HEADING = re.compile(r"^ {0,3}(#{1,6})\s+(.+?)\s*$")
FRAGMENT_BREAKING = re.compile(r"^breaking(?: changes?)?$", re.IGNORECASE)
FRAGMENT_HIGHLIGHTS = re.compile(r"^highlights?$", re.IGNORECASE)
FENCE = re.compile(r"^\s*(`{3,}|~{3,})(.*)$")
GRAPHQL_BATCH = 40
SHORT_SHA = 10
RELEASE_BODY_LIMIT = 125_000
INLINE_BREAKING_LIMIT = 10

CORE = "Core and CLI"
GENERAL = "General"
PROJECT = "Project"
TRAILING_AREAS = (CORE, GENERAL, PROJECT)
AREAS = {
    "f3d": "Fusion",
    "f3z": "Fusion",
    "fusion": "Fusion",
    "inventor": "Inventor",
    "sldprt": "SolidWorks",
    "freecad": "FreeCAD",
    "fcstd": "FreeCAD",
    "step": "STEP",
    "iges": "IGES",
    "creo": "Creo",
    "pvz": "Creo View",
    "edrawings": "eDrawings",
    "alibre": "Alibre",
    "solidcraft": "SolidCraft",
    "shapr3d": "Shapr3D",
    "shapr": "Shapr3D",
    "nx": "NX",
    "rhino": "Rhino",
    "catia": "CATIA",
    "solidedge": "Solid Edge",
    "ironcad": "IronCAD",
    "sat": "ACIS",
    "asm": "Shape Manager",
    "parasolid": "Parasolid",
    "xt": "Parasolid",
    "ir": CORE,
    "core": CORE,
    "cli": CORE,
    "measure": CORE,
    "registry": CORE,
    "cfb": CORE,
    "container": CORE,
    "ci": PROJECT,
    "docs": PROJECT,
    "scripts": PROJECT,
    "preflight": PROJECT,
    "deps": PROJECT,
}

CHANGE_FRAGMENT = """
fragment change on Commit {
  author { user { __typename login } }
  associatedPullRequests(first: 5) {
    nodes { number body mergeCommit { oid } author { __typename login } }
  }
}
"""
NUMBERED_FRAGMENT = """
fragment numbered on IssueOrPullRequest {
  __typename
  ... on PullRequest { number body mergedAt author { __typename login } }
}
"""


@dataclass
class Change:
    sha: str
    subject: str
    number: int | None = None
    login: str | None = None
    body: str = ""

    def reference(self) -> str:
        return f"(#{self.number})" if self.number is not None else f"({self.sha[:SHORT_SHA]})"


def git(*args: str) -> str:
    return subprocess.run(["git", *args], check=True, stdout=subprocess.PIPE, text=True).stdout


def git_file(rev: str, path: str) -> str | None:
    result = subprocess.run(
        ["git", "show", f"{rev}:{path}"],
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
    )
    return result.stdout if result.returncode == 0 else None


def version_key(tag: str) -> tuple | None:
    """A sort key for a `vMAJOR.MINOR.PATCH[-PRE]` tag; a pre-release sorts first."""
    match = TAG_VERSION.match(tag)
    if not match:
        return None
    major, minor, patch, pre = match.groups()
    pre_key: tuple = (1,) if pre is None else (0, *(
        (0, int(part), "") if part.isdigit() else (1, 0, part) for part in pre.split(".")
    ))
    return (int(major), int(minor), int(patch), pre_key)


def previous_release(tag: str, tags: list[str]) -> str:
    """The release tag with the highest version below `tag`'s.

    Chosen by version, not by ancestry: Cut release tags a bump commit that
    is not on main, so a release tag is not an ancestor of the next one.
    """
    key = version_key(tag)
    if key is None:
        raise SystemExit(f"error: {tag} is not a release tag")
    earlier = [(version_key(name), name) for name in tags if name != tag]
    earlier = [(k, name) for k, name in earlier if k is not None and k < key]
    if not earlier:
        raise SystemExit(f"error: no release tag precedes {tag}")
    return max(earlier)[1]


def previous_tag(tag: str) -> str:
    return previous_release(tag, git("tag", "--list", "v[0-9]*").split())


def parse_commits(log: str) -> tuple[list[Change], int]:
    """Changes and the dependency-update count from `%H%x1f%an%x1f%s%x1e` records."""
    changes = []
    dependency_updates = 0
    for record in log.split("\x1e"):
        record = record.strip("\n")
        if not record:
            continue
        sha, author, subject = record.split("\x1f")
        if author == DEPENDENCY_BOT:
            dependency_updates += 1
        elif not author.endswith("[bot]"):
            suffix = PR_SUFFIX.search(subject)
            changes.append(Change(sha, subject, number=int(suffix.group(1)) if suffix else None))
    return changes, dependency_updates


def login_of(actor: dict | None) -> str | None:
    if not actor or actor.get("__typename") == "Bot":
        return None
    login = actor.get("login")
    return None if not login or login.endswith("[bot]") else login


def apply_github(change: Change, commit: dict | None, numbered: dict | None = None) -> None:
    """Take the pull request merged as `change`, else the merged pull request
    its subject names, else the commit author."""
    pulls = [
        pull
        for pull in ((commit or {}).get("associatedPullRequests") or {}).get("nodes", [])
        if (pull.get("mergeCommit") or {}).get("oid") == change.sha
    ]
    if not pulls and numbered and numbered.get("__typename") == "PullRequest" and numbered.get("mergedAt"):
        pulls = [numbered]
    if pulls:
        change.number = pulls[0]["number"]
        change.body = pulls[0].get("body") or ""
        change.login = login_of(pulls[0].get("author"))
    elif commit is not None:
        change.login = login_of((commit.get("author") or {}).get("user"))


def graphql_data(output: str, stderr: str, optional: str) -> dict:
    """The response data, refusing every error but a missing `optional` alias."""
    try:
        response = json.loads(output)
    except json.JSONDecodeError as error:
        raise RuntimeError(f"GitHub GraphQL failed: {stderr.strip() or error}") from error
    errors = [
        error
        for error in response.get("errors") or []
        if not (
            error.get("type") == "NOT_FOUND"
            and len(error.get("path") or []) == 2
            and str(error["path"][1]).startswith(optional)
        )
    ]
    if errors or not response.get("data"):
        raise RuntimeError(f"GitHub GraphQL errors: {errors or response}")
    return response["data"]


def fetch_github(repo: str, changes: list[Change]) -> None:
    owner, name = repo.split("/", 1)
    for start in range(0, len(changes), GRAPHQL_BATCH):
        batch = changes[start : start + GRAPHQL_BATCH]
        fields = "\n".join(
            f'c{index}: object(oid: "{change.sha}") {{ ...change }}'
            + (
                f"\np{index}: issueOrPullRequest(number: {change.number}) {{ ...numbered }}"
                if change.number is not None
                else ""
            )
            for index, change in enumerate(batch)
        )
        query = (
            "query($owner: String!, $name: String!) {\n"
            f"  repository(owner: $owner, name: $name) {{\n{fields}\n  }}\n}}\n{CHANGE_FRAGMENT}"
            + (NUMBERED_FRAGMENT if any(change.number is not None for change in batch) else "")
        )
        # gh exits non-zero on any GraphQL error, also on a subject number
        # that names no issue or pull request; graphql_data decides.
        result = subprocess.run(
            ["gh", "api", "graphql", "-f", f"query={query}", "-f", f"owner={owner}", "-f", f"name={name}"],
            check=False,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        repository = graphql_data(result.stdout, result.stderr, "p")["repository"]
        for index, change in enumerate(batch):
            apply_github(change, repository.get(f"c{index}"), repository.get(f"p{index}"))


def breaking_notes(body: str) -> list[str]:
    """Lines of the first `## Breaking change` section, without comments and
    placeholders. A line whose first sentence is a placeholder ("None. ...")
    states no break."""
    notes = []
    inside = False
    for line in COMMENT.sub("", body).splitlines():
        if not inside:
            inside = bool(BREAKING_HEADING.match(line.strip()))
            continue
        if HEADING.match(line):
            break
        text = line.strip()
        for bullet in ("- ", "* "):
            text = text.removeprefix(bullet)
        text = text.strip()
        if FIRST_SENTENCE.split(text, maxsplit=1)[0].strip().lower() not in NO_NOTE:
            notes.append(text)
    return notes


def heading_of(line: str) -> tuple[int, str] | None:
    match = FRAGMENT_HEADING.match(line)
    if not match:
        return None
    title = re.sub(r"\s+#+$", "", match.group(2)).strip()
    return len(match.group(1)), title


def update_fence(fence: tuple[str, int] | None, line: str) -> tuple[str, int] | None:
    match = FENCE.match(line)
    if not match:
        return fence
    marker, rest = match.groups()
    if fence is None:
        if marker[0] == "`" and "`" in rest:
            return None
        return (marker[0], len(marker))
    char, length = fence
    if marker[0] == char and len(marker) >= length and not rest.strip():
        return None
    return fence


def open_fence(text: str) -> tuple[str, int] | None:
    fence: tuple[str, int] | None = None
    for line in text.splitlines():
        fence = update_fence(fence, line)
    return fence


def fragment_breaking_notes(texts: list[str]) -> list[str]:
    """Bullet lines under ``### Breaking`` headings in changelog fragments, in order.

    An indented line after a bullet continues it. Bullets outside a
    ``### Breaking`` (or ``### Breaking change(s)``) section, headings inside
    fenced code blocks, and subheadings inside ``### Highlights`` are ignored.
    """
    notes: list[str] = []
    for text in texts:
        inside = False
        continuing = False
        highlights_level: int | None = None
        fence: tuple[str, int] | None = None
        for line in COMMENT.sub("", text).splitlines():
            next_fence = update_fence(fence, line)
            in_fence = fence is not None or next_fence is not None
            fence = next_fence
            if in_fence:
                continuing = False
                continue
            heading = heading_of(line)
            if heading:
                level, title = heading
                if highlights_level is not None and level > highlights_level:
                    continuing = False
                    continue
                highlights_level = level if FRAGMENT_HIGHLIGHTS.match(title) else None
                inside = highlights_level is None and bool(FRAGMENT_BREAKING.match(title))
                continuing = False
                continue
            stripped = line.strip()
            if inside and stripped.startswith(("- ", "* ")):
                bullet_text = stripped[2:].strip()
                if bullet_text:
                    notes.append(bullet_text)
                    continuing = True
                else:
                    continuing = False
            elif inside and stripped and continuing and line[:1].isspace():
                notes[-1] = f"{notes[-1]} {stripped}"
            else:
                continuing = False
    return notes


def fragment_highlights(texts: list[str]) -> list[str]:
    """Markdown sections under ``### Highlights`` headings in changelog fragments, in order.

    Each section runs up to the next heading of the same or higher level
    outside fenced code blocks. Subheadings, paragraphs, nested bullets, and
    fenced code blocks are preserved. An unclosed fence is closed at the end
    of its fragment.
    """
    blocks: list[str] = []

    def flush(lines: list[str]) -> None:
        while lines and not lines[0]:
            lines.pop(0)
        while lines and not lines[-1]:
            lines.pop()
        if lines:
            blocks.append("\n".join(lines))
            lines.clear()

    for text in texts:
        section_level: int | None = None
        fence: tuple[str, int] | None = None
        lines: list[str] = []
        for line in COMMENT.sub("", text).splitlines():
            next_fence = update_fence(fence, line)
            in_fence = fence is not None or next_fence is not None
            if not in_fence:
                heading = heading_of(line)
                if heading:
                    level, title = heading
                    if section_level is not None and level <= section_level:
                        flush(lines)
                        section_level = None
                    if section_level is None:
                        if FRAGMENT_HIGHLIGHTS.match(title):
                            section_level = level
                        continue
            fence = next_fence
            if section_level is not None:
                cleaned = line.rstrip()
                if not in_fence and not cleaned:
                    if lines and lines[-1] != "":
                        lines.append("")
                else:
                    lines.append(cleaned)
        if section_level is not None:
            if fence is not None:
                lines.append(fence[0] * fence[1])
            flush(lines)
    return blocks


def added_fragments(previous: str, tag: str) -> list[str]:
    """The fragments present at `tag` and absent at `previous`, by file name."""
    names = git(
        "diff",
        "--name-only",
        "--no-renames",
        "--diff-filter=A",
        previous,
        tag,
        "--",
        f"{FRAGMENT_DIR}/*.md",
    ).split()
    return [
        git_file(tag, name) or ""
        for name in sorted(names)
        if PurePosixPath(name).name != FRAGMENT_README
    ]


def areas_of(subject: str) -> tuple[list[str], str]:
    """The areas a subject names by scope, and the subject without its scope."""
    match = SCOPE.match(subject)
    if match:
        labels = [AREAS.get(scope.strip().lower()) for scope in match.group(1).split(",")]
        if all(labels):
            return list(dict.fromkeys(labels)), match.group(2)
    return [GENERAL], subject


def change_line(change: Change, text: str) -> str:
    text = PR_SUFFIX.sub("", text)
    return f"{text[:1].upper()}{text[1:]} {change.reference()}"


def ir_change(old: str | None, new: str | None) -> str | None:
    before = IR_VERSION.search(old or "")
    after = IR_VERSION.search(new or "")
    if not before or not after or before.group(1) == after.group(1):
        return None
    return (
        f"CADIR documents, decode sidecars, and CLI reports use IR {after.group(1)}. "
        f"This release does not read IR {before.group(1)} files: decode the source files again."
    )


def support_levels(text: str | None) -> dict[str, int] | None:
    if text is None:
        return None
    formats = tomllib.loads(text).get("format", {})
    return {
        format_id: spec["level"]
        for format_id, spec in formats.items()
        if isinstance(spec, dict) and "level" in spec
    }


def support_changes(old: str | None, new: str | None) -> list[str]:
    before = support_levels(old)
    after = support_levels(new)
    if before is None or after is None:
        return []
    lines = []
    for format_id in sorted(before.keys() | after.keys()):
        was = before.get(format_id)
        now = after.get(format_id)
        if was == now:
            continue
        if was is None:
            lines.append(f"`{format_id}`: L{now} (new)")
        elif now is None:
            lines.append(f"`{format_id}`: no longer scored (was L{was})")
        else:
            lines.append(f"`{format_id}`: L{was} → L{now}")
    return lines


def group_changes(changes: list[Change], dependency_updates: int) -> list[tuple[str, list[str]]]:
    groups: dict[str, list[str]] = {}
    for change in changes:
        labels, text = areas_of(change.subject)
        for label in labels:
            groups.setdefault(label, []).append(change_line(change, text))
    if dependency_updates:
        noun = "update" if dependency_updates == 1 else "updates"
        groups.setdefault(PROJECT, []).append(f"{dependency_updates} dependency {noun}")
    formats = sorted(
        (label for label in groups if label not in TRAILING_AREAS),
        key=lambda label: (-len(groups[label]), label),
    )
    return [(label, groups[label]) for label in (*formats, *TRAILING_AREAS) if label in groups]


def bullets(lines: list[str]) -> str:
    return "\n".join(f"- {line}" for line in lines)


def truncate_body(body: str, suffix: str) -> str:
    limit = max(0, RELEASE_BODY_LIMIT - len(suffix))
    prefix = body[:limit]
    fence = open_fence(prefix)
    if fence is not None:
        close = "\n" + fence[0] * fence[1]
        trimmed = body[: max(0, limit - len(close))]
        trimmed_fence = open_fence(trimmed)
        if trimmed_fence is not None:
            close = "\n" + trimmed_fence[0] * trimmed_fence[1]
            prefix = body[: max(0, limit - len(close))] + close
        else:
            prefix = trimmed
    return prefix + suffix


def render(
    tag: str,
    previous: str,
    repo: str,
    changes: list[Change],
    dependency_updates: int,
    ir_line: str | None,
    support: list[str],
    curated_breaking: list[str] | None = None,
    highlights: list[str] | None = None,
) -> str:
    highlight_blocks = [block.strip("\n") for block in (highlights or ()) if block and block.strip()]
    curated = list(curated_breaking or ())
    compatibility = ([ir_line] if ir_line else []) + curated
    by_pull_request = [
        f"{BREAKING.sub('', note)} {change.reference()}"
        for change in changes
        for note in breaking_notes(change.body)
    ]
    collapse_pr_notes = bool(curated or len(by_pull_request) > INLINE_BREAKING_LIMIT)

    groups = group_changes(changes, dependency_updates)
    contributors = sorted({change.login for change in changes if change.login}, key=str.lower)
    compare = f"https://github.com/{repo}/compare/{previous}...{tag}"
    footer = (
        f"[Install instructions](https://github.com/{repo}#install) · "
        f"[All changes since {previous}]({compare})"
    )

    def assemble(include_groups: bool, pr_count: int | None) -> str:
        parts = []
        if highlight_blocks:
            parts.append("## Highlights\n\n" + "\n\n".join(highlight_blocks))
        pr_notes = [] if pr_count is None else by_pull_request[:pr_count]
        if pr_count is not None and pr_count < len(by_pull_request):
            pr_notes.append(f"[More breaking changes]({compare})")
        if collapse_pr_notes and pr_notes:
            details = (
                f"<details><summary><b>Breaking changes by pull request</b> ({len(by_pull_request)})</summary>"
                f"\n\n{bullets(pr_notes)}\n\n</details>"
            )
            blocks = ([bullets(compatibility)] if compatibility else []) + [details]
            parts.append("## Compatibility\n\n" + "\n\n".join(blocks))
        elif compatibility or pr_notes:
            parts.append(f"## Compatibility\n\n{bullets(compatibility + pr_notes)}")
        if support:
            parts.append(f"## Support levels\n\n{bullets(support)}")
        if groups and include_groups:
            parts.append(
                "## Changes\n\n"
                + "\n\n".join(
                    f"<details><summary><b>{label}</b> ({len(lines)})</summary>\n\n{bullets(lines)}\n\n</details>"
                    for label, lines in groups
                )
            )
        elif groups:
            parts.append(f"## Changes\n\nThe list is too long for this page: [all changes since {previous}]({compare}).")
        if contributors:
            parts.append("## Contributors\n\n" + " ".join(f"@{login}" for login in contributors))
        parts.append(footer)
        return "\n\n".join(parts) + "\n"

    body = assemble(True, len(by_pull_request))
    if len(body) <= RELEASE_BODY_LIMIT:
        return body
    body = assemble(False, len(by_pull_request))
    if len(body) <= RELEASE_BODY_LIMIT:
        return body

    low, high = 0, len(by_pull_request)
    while low < high:
        middle = (low + high + 1) // 2
        if len(assemble(False, middle)) <= RELEASE_BODY_LIMIT:
            low = middle
        else:
            high = middle - 1
    body = assemble(False, low)
    if len(body) <= RELEASE_BODY_LIMIT:
        return body
    body = assemble(False, None)
    if len(body) <= RELEASE_BODY_LIMIT:
        return body
    # The fixed sections alone exceed the limit; retain the compare link.
    return truncate_body(body, f"\n\n[All changes since {previous}]({compare})\n")



def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("tag", help="release tag, e.g. v0.6.7")
    parser.add_argument("--previous", help="previous release tag (default: the release tag with the next lower version)")
    parser.add_argument("--repo", required=True, help="GitHub repository as OWNER/NAME")
    args = parser.parse_args(argv)

    previous = args.previous or previous_tag(args.tag)
    log = git("log", "--first-parent", "--format=%H%x1f%an%x1f%s%x1e", f"{previous}..{args.tag}")
    changes, dependency_updates = parse_commits(log)
    fetch_github(args.repo, changes)
    fragments = added_fragments(previous, args.tag)
    sys.stdout.write(
        render(
            args.tag,
            previous,
            args.repo,
            changes,
            dependency_updates,
            ir_change(git_file(previous, IR_FILE), git_file(args.tag, IR_FILE)),
            support_changes(git_file(previous, SUPPORT_FILE), git_file(args.tag, SUPPORT_FILE)),
            fragment_breaking_notes(fragments),
            fragment_highlights(fragments),
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
