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

If the rendered notes exceed 125,000 characters, ``Changes`` collapses to a
compare link. If the notes remain too long, per-pull-request breaking notes are
shortened or omitted. If fixed sections still exceed the limit, the script
truncates them, closes open code fences and ``<details>`` blocks, and keeps the
compare link.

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
FRAGMENT_HEADING = re.compile(r"^ {0,3}(#{1,6})(?:[ \t]+(.*?))?[ \t]*$")
FRAGMENT_BREAKING = re.compile(r"^breaking(?: changes?)?$", re.IGNORECASE)
FRAGMENT_HIGHLIGHTS = re.compile(r"^highlights?$", re.IGNORECASE)
SETEXT_UNDERLINE = re.compile(r"^ {0,3}(=+|-+)[ \t]*$")
THEMATIC_BREAK = re.compile(r"^ {0,3}(?:(?:\*[ \t]*){3,}|(?:-[ \t]*){3,}|(?:_[ \t]*){3,})$")
QUOTE_PREFIX = re.compile(r"^ {0,3}> ?")
LIST_MARKER = re.compile(r"^([ \t]*)([-+*]|\d{1,9}[.)])([ \t]+|$)")
FENCE_MARKER = re.compile(r"^([ \t]*)(`{3,}|~{3,})(.*)$")
HTML_TAG_TOKEN = re.compile(r"</?(?:details|summary)(?:\s[^>]*)?>", re.IGNORECASE)
PARTIAL_DETAILS_TAG = re.compile(
    r"</?(?:details\s[^>]*|summary\s[^>]*|d(?:e(?:t(?:a(?:i(?:ls?)?)?)?)?)?|s(?:u(?:m(?:m(?:a(?:ry?)?)?)?)?)?)?$",
    re.IGNORECASE,
)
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
    "vwx": "Vectorworks",
    "vectorworks": "Vectorworks",
    "3dxml": "3DXML",
    "skp": "SketchUp",
    "sketchup": "SketchUp",
    "prc": "PRC",
    "3dpdf": "PRC",
    "rvt": "Revit",
    "revit": "Revit",
    "rfa": "Revit",
    "dwg": "AutoCAD DWG",
    "zw3d": "ZW3D",
    "plasticity": "Plasticity",
    "dgn": "MicroStation DGN",
    "nx": "NX",
    "jt": "JT",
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


@dataclass(frozen=True)
class Fence:
    char: str
    length: int
    container_indent: int = 0
    quote_depth: int = 0

    def close_line(self) -> str:
        return "> " * self.quote_depth + " " * self.container_indent + self.char * self.length


@dataclass(frozen=True)
class ScannedLine:
    text: str
    in_fence: bool
    top_level: bool = True
    comment_only: bool = False
    closed_fence: Fence | None = None


def heading_of(line: str) -> tuple[int, str] | None:
    match = FRAGMENT_HEADING.match(line)
    if not match:
        return None
    title = re.sub(r"(?:^|[ \t]+)#+$", "", (match.group(2) or "").strip()).strip()
    return len(match.group(1)), title


def indent_width(text: str, start_col: int = 0) -> int:
    col = start_col
    for char in text:
        if char == " ":
            col += 1
        elif char == "\t":
            col += 4 - (col % 4)
        else:
            break
    return col - start_col


def strip_quotes(line: str, max_quotes: int | None = None) -> tuple[int, str]:
    depth = 0
    rest = line
    while max_quotes is None or depth < max_quotes:
        match = QUOTE_PREFIX.match(rest)
        if not match:
            break
        depth += 1
        rest = rest[match.end() :]
    return depth, rest


def match_list_item(rest: str, base_indent: int, start_col: int = 0) -> tuple[int, str] | None:
    match = LIST_MARKER.match(rest)
    if not match:
        return None
    lead, marker, spaces = match.groups()
    marker_col = start_col + indent_width(lead, start_col)
    if not (base_indent <= marker_col <= base_indent + 3):
        return None
    marker_end = marker_col + len(marker)
    after_marker = rest[match.end() :]
    if not after_marker.strip():
        return marker_end + 1, ""
    space_width = indent_width(spaces, marker_end)
    if space_width >= 5:
        return marker_end + 1, " " * (space_width - 1) + after_marker
    return marker_end + space_width, after_marker


def match_fence_open(
    rest: str, base_indent: int, quote_depth: int, start_col: int = 0
) -> Fence | None:
    match = FENCE_MARKER.match(rest)
    if not match:
        return None
    lead, marker, info = match.groups()
    fence_col = start_col + indent_width(lead, start_col)
    if not (base_indent <= fence_col <= base_indent + 3):
        return None
    if marker[0] == "`" and "`" in info:
        return None
    return Fence(marker[0], len(marker), base_indent, quote_depth)


def is_fence_close(rest: str, fence: Fence) -> bool:
    match = FENCE_MARKER.match(rest)
    if not match:
        return False
    lead, marker, info = match.groups()
    fence_col = indent_width(lead)
    if not (fence.container_indent <= fence_col <= fence.container_indent + 3):
        return False
    return marker[0] == fence.char and len(marker) >= fence.length and not info.strip()


def _try_open_fence(
    line: str, list_indents: list[int], prev_quote_depth: int
) -> tuple[Fence, list[int], int] | None:
    qdepth, rest = strip_quotes(line)
    if not rest.strip():
        return None
    indents = list(list_indents) if qdepth == prev_quote_depth else []
    indent = indent_width(rest)
    while indents and indent < indents[-1]:
        indents.pop()
    base = indents[-1] if indents else 0
    fence = match_fence_open(rest, base, qdepth)
    if fence is not None:
        return fence, indents, qdepth
    start_col = 0
    while True:
        item = match_list_item(rest, base, start_col)
        if item is None:
            return None
        content_col, rem = item
        indents.append(content_col)
        fence = match_fence_open(rem, content_col, qdepth, content_col)
        if fence is not None:
            return fence, indents, qdepth
        rest = rem
        base = content_col
        start_col = content_col


def _advance_list_indents(rest: str, list_indents: list[int], same_quote: bool) -> list[int]:
    if not rest.strip():
        return list(list_indents) if same_quote else []
    indents = list(list_indents) if same_quote else []
    indent = indent_width(rest)
    while indents and indent < indents[-1]:
        indents.pop()
    base = indents[-1] if indents else 0
    start_col = 0
    while True:
        item = match_list_item(rest, base, start_col)
        if item is None:
            return indents
        content_col, rem = item
        indents.append(content_col)
        rest = rem
        base = content_col
        start_col = content_col


def _find_closing_backticks(line: str, start: int, count: int) -> int:
    index = start
    while index < len(line):
        if line[index] == "`":
            end = index
            while end < len(line) and line[end] == "`":
                end += 1
            if end - index == count:
                return end
            index = end
        else:
            index += 1
    return -1


def strip_inline_code(line: str) -> str:
    out: list[str] = []
    index = 0
    while index < len(line):
        if line[index] == "`":
            end = index
            while end < len(line) and line[end] == "`":
                end += 1
            close = _find_closing_backticks(line, end, end - index)
            if close != -1:
                index = close
            else:
                out.append(line[index:end])
                index = end
            continue
        out.append(line[index])
        index += 1
    return "".join(out)


def strip_comments_line(line: str, in_comment: bool) -> tuple[str, bool, bool]:
    out: list[str] = []
    saw_comment = False
    index = 0
    while index < len(line):
        if in_comment:
            saw_comment = True
            end = line.find("-->", index)
            if end == -1:
                return "".join(out), True, saw_comment
            index = end + 3
            in_comment = False
            continue
        if line[index] == "`":
            end = index
            while end < len(line) and line[end] == "`":
                end += 1
            close = _find_closing_backticks(line, end, end - index)
            if close != -1:
                out.append(line[index:close])
                index = close
            else:
                out.append(line[index:end])
                index = end
            continue
        if line.startswith("<!--", index):
            saw_comment = True
            end = line.find("-->", index + 4)
            if end == -1:
                return "".join(out), True, saw_comment
            index = end + 3
            continue
        out.append(line[index])
        index += 1
    return "".join(out), False, saw_comment


def scan_markdown(text: str) -> tuple[list[ScannedLine], Fence | None, bool]:
    scanned: list[ScannedLine] = []
    fence: Fence | None = None
    in_comment = False
    list_indents: list[int] = []
    prev_quote_depth = 0
    for line in text.splitlines():
        closed_fence: Fence | None = None
        if fence is not None:
            qdepth, rest = strip_quotes(line, fence.quote_depth)
            if qdepth < fence.quote_depth or (
                rest.strip() and indent_width(rest) < fence.container_indent
            ):
                closed_fence = fence
                fence = None
                if qdepth < closed_fence.quote_depth:
                    list_indents = []
                else:
                    indent = indent_width(rest)
                    while list_indents and indent < list_indents[-1]:
                        list_indents.pop()
                prev_quote_depth = qdepth
            else:
                scanned.append(ScannedLine(line, True))
                if is_fence_close(rest, fence):
                    fence = None
                continue
        if not in_comment:
            opened = _try_open_fence(line, list_indents, prev_quote_depth)
            if opened is not None:
                fence, list_indents, prev_quote_depth = opened
                scanned.append(ScannedLine(line, True, closed_fence=closed_fence))
                continue
        cleaned, in_comment, saw_comment = strip_comments_line(line, in_comment)
        if saw_comment and not cleaned.strip():
            scanned.append(
                ScannedLine("", False, top_level=False, comment_only=True, closed_fence=closed_fence)
            )
            continue
        if saw_comment and not in_comment:
            opened = _try_open_fence(cleaned, list_indents, prev_quote_depth)
            if opened is not None:
                fence, list_indents, prev_quote_depth = opened
                scanned.append(ScannedLine(cleaned, True, closed_fence=closed_fence))
                continue
        qdepth, rest = strip_quotes(cleaned)
        if rest.strip():
            list_indents = _advance_list_indents(rest, list_indents, qdepth == prev_quote_depth)
            prev_quote_depth = qdepth
        elif qdepth != prev_quote_depth:
            list_indents = []
            prev_quote_depth = qdepth
        top_level = qdepth == 0 and not list_indents
        scanned.append(ScannedLine(cleaned, False, top_level=top_level, closed_fence=closed_fence))
    return scanned, fence, in_comment


def open_fence(text: str) -> Fence | None:
    return scan_markdown(text)[1]


def details_state(lines: list[ScannedLine]) -> tuple[int, bool]:
    depth = 0
    in_summary = False
    for entry in lines:
        if entry.in_fence or entry.comment_only:
            continue
        for match in HTML_TAG_TOKEN.finditer(strip_inline_code(entry.text)):
            token = match.group(0).lower()
            if token.startswith("<details"):
                depth += 1
            elif token.startswith("</details"):
                depth = max(0, depth - 1)
                in_summary = False
            elif token.startswith("<summary"):
                in_summary = True
            elif token.startswith("</summary"):
                in_summary = False
    return depth, in_summary


def detect_setext_headings(lines: list[ScannedLine]) -> dict[int, tuple[int, str, int]]:
    headings: dict[int, tuple[int, str, int]] = {}
    para_start: int | None = None
    for index, entry in enumerate(lines):
        if entry.in_fence or entry.comment_only:
            para_start = None
            continue
        text = entry.text
        if not text.strip() or not entry.top_level:
            para_start = None
            continue
        if para_start is not None:
            match = SETEXT_UNDERLINE.match(text)
            if match:
                level = 1 if match.group(1)[0] == "=" else 2
                title = " ".join(part.text.strip() for part in lines[para_start:index]).strip()
                headings[para_start] = (level, title, index)
                para_start = None
                continue
        if (
            heading_of(text) is not None
            or QUOTE_PREFIX.match(text)
            or LIST_MARKER.match(text)
            or (para_start is None and (THEMATIC_BREAK.match(text) or indent_width(text) >= 4))
        ):
            para_start = None
            continue
        if para_start is None:
            para_start = index
    return headings


def close_pending_fence(lines: list[str], fence: Fence) -> None:
    blanks = 0
    while lines and not lines[-1]:
        lines.pop()
        blanks += 1
    lines.append(fence.close_line())
    if blanks:
        lines.append("")


def fragment_breaking_notes(texts: list[str]) -> list[str]:
    """Bullet lines under ``### Breaking`` headings in changelog fragments, in order.

    An indented line after a bullet continues it. Bullets outside a
    ``### Breaking`` (or ``### Breaking change(s)``) section, headings inside
    fenced code blocks, and subheadings inside ``### Highlights`` are ignored.
    """
    notes: list[str] = []
    for text in texts:
        scanned, _, _ = scan_markdown(text)
        setext = detect_setext_headings(scanned)
        inside = False
        continuing = False
        highlights_level: int | None = None
        index = 0
        while index < len(scanned):
            entry = scanned[index]
            if entry.in_fence or entry.comment_only:
                continuing = False
                index += 1
                continue
            setext_heading = setext.get(index)
            if setext_heading is not None:
                level, title, end_index = setext_heading
                index = end_index + 1
            else:
                heading = heading_of(entry.text)
                if heading is not None:
                    level, title = heading
                    index += 1
                else:
                    stripped = entry.text.strip()
                    if inside and stripped.startswith(("- ", "* ")):
                        bullet_text = stripped[2:].strip()
                        if bullet_text:
                            notes.append(bullet_text)
                            continuing = True
                        else:
                            continuing = False
                    elif inside and stripped and continuing and entry.text[:1].isspace():
                        notes[-1] = f"{notes[-1]} {stripped}"
                    else:
                        continuing = False
                    index += 1
                    continue
            if highlights_level is not None and level > highlights_level:
                continuing = False
                continue
            highlights_level = level if FRAGMENT_HIGHLIGHTS.match(title) else None
            inside = highlights_level is None and bool(FRAGMENT_BREAKING.match(title))
            continuing = False
    return notes


def fragment_highlights(texts: list[str]) -> list[str]:
    """Markdown sections under ``### Highlights`` headings in changelog fragments, in order.

    Each section runs up to the next heading of the same or higher level
    outside fenced code blocks. Subheadings, paragraphs, nested bullets, hard
    line breaks, and fenced code blocks are preserved. An unclosed fence is
    closed when its container ends or at the end of its fragment.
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
        scanned, trailing_fence, _ = scan_markdown(text)
        setext = detect_setext_headings(scanned)
        section_level: int | None = None
        lines: list[str] = []
        index = 0
        while index < len(scanned):
            entry = scanned[index]
            if section_level is not None and entry.closed_fence is not None:
                close_pending_fence(lines, entry.closed_fence)
            if entry.comment_only:
                index += 1
                continue
            if not entry.in_fence:
                setext_heading = setext.get(index)
                if setext_heading is not None:
                    level, title, end_index = setext_heading
                    if section_level is not None and level <= section_level:
                        flush(lines)
                        section_level = None
                    if section_level is None:
                        if FRAGMENT_HIGHLIGHTS.match(title):
                            section_level = level
                        index = end_index + 1
                        continue
                    for part in scanned[index : end_index + 1]:
                        lines.append(part.text)
                    index = end_index + 1
                    continue
                heading = heading_of(entry.text)
                if heading is not None:
                    level, title = heading
                    if section_level is not None and level <= section_level:
                        flush(lines)
                        section_level = None
                    if section_level is None:
                        if FRAGMENT_HIGHLIGHTS.match(title):
                            section_level = level
                        index += 1
                        continue
            if section_level is not None:
                if entry.in_fence:
                    lines.append(entry.text)
                elif not entry.text.strip():
                    if lines and lines[-1] != "":
                        lines.append("")
                else:
                    lines.append(entry.text)
            index += 1
        if section_level is not None:
            if trailing_fence is not None:
                close_pending_fence(lines, trailing_fence)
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


def closing_for(prefix: str) -> str:
    scanned, fence, in_comment = scan_markdown(prefix)
    depth, in_summary = details_state(scanned)
    parts: list[str] = []
    if in_comment:
        parts.append("-->")
    if fence is not None:
        parts.append(("" if prefix.endswith("\n") else "\n") + fence.close_line())
    if in_summary:
        parts.append("</summary>")
    if depth > 0:
        parts.append("\n\n</details>" * depth)
    return "".join(parts)


def truncate_body(body: str, suffix: str) -> str:
    limit = max(0, RELEASE_BODY_LIMIT - len(suffix))
    cut = min(len(body), limit)
    while cut > 0:
        prefix = body[:cut]
        _, fence, in_comment = scan_markdown(prefix)
        if fence is None and not in_comment:
            partial = PARTIAL_DETAILS_TAG.search(prefix)
            if partial and partial.start() < cut:
                cut = partial.start()
                continue
        closing = closing_for(prefix)
        if len(prefix) + len(closing) <= limit:
            return prefix + closing + suffix
        cut = min(cut - 1, limit - len(closing))
    return suffix.lstrip("\n")[:RELEASE_BODY_LIMIT]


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
