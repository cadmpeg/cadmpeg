# SPDX-License-Identifier: Apache-2.0
"""A new open item takes an ID that upstream has not used for another item.

Open-items documents number their items per prefix (`### DR-90.`,
`### GC-41.`). Two branches that each add the next number merge without a
text conflict and leave two items with one ID. The check compares the items
a branch adds with the upstream tip and with the rest of the file, and names
the next free number for each collision.

An open-items document may keep its items as one file each, under the folder
named by the document without `.md` (`sldprt-open-items/<section>/<ID>.md`).
Such a file holds exactly one item, whose ID is the file name. Those items count
as items of the document, and a new item file whose ID upstream already uses in
another file of the folder collides.

A new item takes the number of the pull request that claims the work:
`DR-3340`, then `DR-3340A` and `DR-3340B` for more items of that pull request
in one document. Items that exist keep their IDs. The check reads the number
from `CADMPEG_PR`, or from `gh pr view` for the current branch, and fails a new
item that carries another number. With no pull request number it applies only
the collision rule.

Run as a program, it checks every open-items document of the tree for a repeated
ID and reads no Git history. CI runs this form on each PR merge commit and
on main. Two pull requests that take one ID both pass and merge, and the
main run then reports the duplicate.
"""

from __future__ import annotations

import os
import re
import sys
from collections import Counter
from pathlib import Path, PurePosixPath

NAME = "open-items"
ORDER = 30

ROOT = Path(__file__).resolve().parent.parent
OPEN_ITEMS_GLOB = "docs/formats/*-open-items.md"
OPEN_ITEMS = re.compile(r"^docs/formats/[^/]+-open-items(?:\.md|/.+\.md)$")
ITEM_FILE = re.compile(r"^(docs/formats/[^/]+-open-items)/.+\.md$")
ITEM = re.compile(r"^#{2,4} ([A-Z]{1,4})-(\d+)([A-Z]?)\.\s*(.*?)\s*$")
PR_ENV = "CADMPEG_PR"
CLAIM = ("fix: open the claiming draft pull request first, then give each new item "
         "its number (git grep -n '<old ID>' for the references)")
RENUMBER = ("fix: renumber the new item and every reference to it (spec text, loss "
            "messages, code and test comments: git grep -n '<old ID>')")


def items(text: str | None) -> list[tuple[str, str, int]]:
    """(ID, title, line) for each item heading."""
    found = []
    for number, line in enumerate((text or "").splitlines(), 1):
        match = ITEM.match(line)
        if match:
            prefix, digits, suffix, title = match.groups()
            found.append((f"{prefix}-{digits}{suffix}", title, number))
    return found


def next_free(prefix: str, *documents: list[tuple[str, str, int]]) -> str:
    numbers = [int(re.match(rf"{prefix}-(\d+)", identifier).group(1))
               for document in documents for identifier, _, _ in document
               if identifier.startswith(f"{prefix}-")]
    width = max((len(identifier.split("-")[1].rstrip("ABCDEFGHIJKLMNOPQRSTUVWXYZ"))
                 for document in documents for identifier, _, _ in document
                 if identifier.startswith(f"{prefix}-")), default=2)
    return f"{prefix}-{max(numbers, default=0) + 1:0{width}d}"


def duplicates(path: str, found: list[tuple[str, str, int]],
               *others: list[tuple[str, str, int]]) -> list[str]:
    """One finding for each heading whose ID repeats in the document."""
    counts = Counter(identifier for identifier, _, _ in found)
    return [f"{path}:{line}: {identifier} appears {counts[identifier]} times; "
            f"next free is {next_free(identifier.split('-')[0], found, *others)}"
            for identifier, _, line in found if counts[identifier] > 1]


def item_files(document: Path) -> list[Path]:
    """The one-item files of an open-items document, under the folder of its name."""
    folder = document.with_suffix("")
    return sorted(folder.rglob("*.md")) if folder.is_dir() else []


def file_findings(path: str, found: list[tuple[str, str, int]]) -> list[str]:
    """An item file holds exactly one item, and the file is named by its ID."""
    stem = PurePosixPath(path).stem
    identifiers = [identifier for identifier, _, _ in found]
    if identifiers == [stem]:
        return []
    return [f"{path}: an item file holds one item whose ID is its name ({stem}); "
            f"found {', '.join(identifiers) or 'none'}"]


def tree_findings(root: Path) -> list[str]:
    """Repeated IDs in every open-items document of a tree, its item files included."""
    findings = []
    for file in sorted(root.glob(OPEN_ITEMS_GLOB)):
        located = [(identifier, title, line, file.relative_to(root).as_posix())
                   for identifier, title, line in items(file.read_text(encoding="utf-8"))]
        for part in item_files(file):
            label = part.relative_to(root).as_posix()
            found = items(part.read_text(encoding="utf-8"))
            findings += file_findings(label, found)
            located += [(identifier, title, line, label) for identifier, title, line in found]
        counts = Counter(identifier for identifier, _, _, _ in located)
        every = [(identifier, title, line) for identifier, title, line, _ in located]
        findings += [f"{label}:{line}: {identifier} appears {counts[identifier]} times; "
                     f"next free is {next_free(identifier.split('-')[0], every)}"
                     for identifier, _, line, label in located if counts[identifier] > 1]
    return findings


def item_file_problems(context, path: str) -> list[str]:
    """Name and collision findings for one changed item file."""
    text = context.read(path)
    if text is None:
        return []
    new = items(text)
    problems = file_findings(path, new)
    if problems:
        return problems
    identifier, title, line = new[0]
    folder = ITEM_FILE.match(path).group(1)
    listed = context.git("ls-tree", "-r", "--name-only", context.upstream, f"{folder}/").stdout
    upstream = [entry for entry in listed.split("\n") if entry.endswith(".md")]
    taken = [(PurePosixPath(entry).stem, "", 0) for entry in upstream]
    taken += items(context.read_upstream(f"{folder}.md"))
    others = [entry for entry in upstream
              if entry != path and PurePosixPath(entry).stem == identifier]
    same = items(context.read_upstream(path))
    if not others and context.read_base(path) is None and same and same[0][1] != title:
        others = [path]
    if not others:
        return []
    free = next_free(identifier.split("-")[0], new, taken)
    return [f"{path}:{line}: {identifier} \"{title}\" collides with upstream's {others[0]}; "
            f"next free is {free}"]


def pr_number(context) -> int | None:
    """The number of the pull request for the branch under test."""
    if PR_ENV in os.environ:
        value = os.environ[PR_ENV].strip()
        return int(value) if value.isdigit() else None
    try:
        status, output = context.run(["gh", "pr", "view", "--json", "number", "--jq", ".number"])
    except OSError:
        return None
    return int(output) if status == 0 and output.isdigit() else None


def claim_problems(path: str, new: list[tuple[str, str, int]], number: int) -> list[str]:
    """One finding for each new item whose ID does not carry the pull request number."""
    problems = []
    for identifier, title, line in new:
        prefix = identifier.split("-")[0]
        if not re.fullmatch(rf"{prefix}-0*{number}[A-Z]?", identifier):
            problems.append(f"{path}:{line}: new item {identifier} \"{title}\" takes the pull "
                            f"request number: {prefix}-{number}, then {prefix}-{number}A")
    return problems


def run(context):
    paths = [path for path in context.changed_paths() if OPEN_ITEMS.match(path)]
    if not paths:
        return context.passed("no open-items document changed")
    results = []
    claimed: list[tuple[str, list[tuple[str, str, int]]]] = []
    for path in paths:
        if ITEM_FILE.match(path):
            problems = item_file_problems(context, path)
            if problems:
                results.append(context.failed(f"open-item ID collision in {path}", *problems,
                                              RENUMBER))
            elif context.read_base(path) is None and context.read_upstream(path) is None:
                claimed.append((path, items(context.read(path))))
            continue
        new = items(context.read(path))
        base_ids = {identifier for identifier, _, _ in items(context.read_base(path))}
        upstream = items(context.read_upstream(path))
        upstream_titles = {identifier: title for identifier, title, _ in upstream}
        problems = duplicates(path, new, upstream)
        for identifier, title, line in new:
            if (identifier not in base_ids and identifier in upstream_titles
                    and upstream_titles[identifier] != title):
                free = next_free(identifier.split("-")[0], new, upstream)
                problems.append(f"{path}:{line}: {identifier} \"{title}\" collides with upstream's "
                                f"{identifier} \"{upstream_titles[identifier]}\"; next free is {free}")
        if problems:
            results.append(context.failed(f"open-item ID collision in {path}", *problems, RENUMBER))
        claimed.append((path, [entry for entry in new if entry[0] not in base_ids
                               and entry[0] not in upstream_titles]))
    if any(new for _, new in claimed):
        number = pr_number(context)
        if number is not None:
            for path, new in claimed:
                problems = claim_problems(path, new, number)
                if problems:
                    results.append(context.failed(f"open-item ID not from #{number} in {path}",
                                                  *problems, CLAIM))
    return results or context.passed(f"{len(paths)} open-items document(s): no ID collision")


def main() -> int:
    findings = tree_findings(ROOT)
    if findings:
        for line in (*findings, RENUMBER):
            print(line, file=sys.stderr)
        return 1
    print("open-item IDs: ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
