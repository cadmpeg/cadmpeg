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
import subprocess
import sys
from collections import Counter, defaultdict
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


LedgerEntry = tuple[str, str, int, str]


def _read_rev_item_files(context, revision: str, folder: str) -> list[LedgerEntry]:
    """Read all item files under `folder/` at `revision` using one cat-file batch."""
    listed = context.git("ls-tree", "-r", "-z", "--name-only", revision, f"{folder}/").stdout
    paths = sorted(entry for entry in listed.split("\0") if entry.endswith(".md"))
    if not paths:
        return []
    payload = "".join(f"{revision}:{entry}\n" for entry in paths).encode("utf-8")
    batch = subprocess.run(
        ["git", "cat-file", "--batch"],
        cwd=context.root,
        input=payload,
        capture_output=True,
        check=False,
    )
    if batch.returncode != 0:
        return [(PurePosixPath(entry).stem, "", 0, entry) for entry in paths]
    entries: list[LedgerEntry] = []
    offset = 0
    raw = batch.stdout
    for entry in paths:
        newline = raw.find(b"\n", offset)
        if newline < 0:
            entries.append((PurePosixPath(entry).stem, "", 0, entry))
            continue
        header = raw[offset:newline].decode("utf-8", errors="replace").split()
        offset = newline + 1
        if len(header) >= 3 and header[1] == "blob":
            size = int(header[2])
            text = raw[offset:offset + size].decode("utf-8", errors="replace")
            offset += size + 1
            found = items(text)
            if found:
                entries += [(identifier, title, line, entry)
                            for identifier, title, line in found]
            else:
                entries.append((PurePosixPath(entry).stem, "", 0, entry))
        else:
            entries.append((PurePosixPath(entry).stem, "", 0, entry))
    return entries


def read_ledger(context, folder: str, which: str) -> list[LedgerEntry]:
    """Unify `<folder>.md` and `<folder>/**/*.md` into one logical ledger."""
    doc_path = f"{folder}.md"
    if which == "base":
        entries = [(identifier, title, line, doc_path)
                   for identifier, title, line in items(context.read_base(doc_path))]
        entries += _read_rev_item_files(context, context.base, folder)
        return entries
    if which == "upstream":
        entries = [(identifier, title, line, doc_path)
                   for identifier, title, line in items(context.read_upstream(doc_path))]
        entries += _read_rev_item_files(context, context.upstream, folder)
        return entries
    entries = [(identifier, title, line, doc_path)
               for identifier, title, line in items(context.read(doc_path))]
    if context.rev:
        entries += _read_rev_item_files(context, context.rev, folder)
    else:
        for part in item_files(context.root / doc_path):
            label = part.relative_to(context.root).as_posix()
            found = items(part.read_text(encoding="utf-8"))
            if found:
                entries += [(identifier, title, line, label)
                            for identifier, title, line in found]
            else:
                entries.append((part.stem, "", 0, label))
    return entries


def _document_folder(path: str) -> str:
    match = ITEM_FILE.match(path)
    return match.group(1) if match else path.removesuffix(".md")


def _by_id(entries: list[LedgerEntry]) -> dict[str, list[LedgerEntry]]:
    grouped: dict[str, list[LedgerEntry]] = defaultdict(list)
    for entry in entries:
        grouped[entry[0]].append(entry)
    return grouped


def _strip_paths(entries: list[LedgerEntry]) -> list[tuple[str, str, int]]:
    return [(identifier, title, line) for identifier, title, line, _ in entries]


def item_file_problems(
    context,
    path: str,
    *,
    base_ledger: list[LedgerEntry] | None = None,
    upstream_ledger: list[LedgerEntry] | None = None,
    current_ledger: list[LedgerEntry] | None = None,
) -> list[str]:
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
    if base_ledger is None:
        base_ledger = read_ledger(context, folder, "base")
    if upstream_ledger is None:
        upstream_ledger = read_ledger(context, folder, "upstream")
    if current_ledger is None:
        current_ledger = read_ledger(context, folder, "current")

    prefix = identifier.split("-")[0]
    all_taken = (new, _strip_paths(current_ledger), _strip_paths(upstream_ledger))
    findings: list[str] = []

    other_current = [entry for entry in current_ledger
                     if entry[0] == identifier and entry[3] != path]
    if other_current:
        free = next_free(prefix, *all_taken)
        findings.append(
            f"{path}:{line}: {identifier} \"{title}\" duplicates {other_current[0][3]}; "
            f"next free is {free}"
        )

    base_ids = {entry[0] for entry in base_ledger}
    if identifier not in base_ids:
        for _, upstream_title, _, upstream_path in _by_id(upstream_ledger).get(identifier, ()):
            is_item_file = bool(ITEM_FILE.match(upstream_path))
            if (is_item_file and upstream_path != path) or upstream_title != title:
                target = upstream_path if is_item_file else f"{upstream_path} \"{upstream_title}\""
                free = next_free(prefix, *all_taken)
                findings.append(
                    f"{path}:{line}: {identifier} \"{title}\" collides with upstream's {target}; "
                    f"next free is {free}"
                )
                break
    return findings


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
    ledgers: dict[tuple[str, str], list[LedgerEntry]] = {}

    def get_ledger(folder: str, which: str) -> list[LedgerEntry]:
        key = (folder, which)
        if key not in ledgers:
            ledgers[key] = read_ledger(context, folder, which)
        return ledgers[key]

    for path in paths:
        folder = _document_folder(path)
        base_ledger = get_ledger(folder, "base")
        upstream_ledger = get_ledger(folder, "upstream")
        current_ledger = get_ledger(folder, "current")
        base_ids = {entry[0] for entry in base_ledger}
        upstream_by_id = _by_id(upstream_ledger)

        if ITEM_FILE.match(path):
            text = context.read(path)
            if text is None:
                continue
            problems = item_file_problems(
                context,
                path,
                base_ledger=base_ledger,
                upstream_ledger=upstream_ledger,
                current_ledger=current_ledger,
            )
            if problems:
                results.append(context.failed(f"open-item ID collision in {path}", *problems,
                                              RENUMBER))
            else:
                new = items(text)
                claimed.append((path, [entry for entry in new
                                       if entry[0] not in base_ids
                                       and entry[0] not in upstream_by_id]))
            continue

        new = items(context.read(path))
        current_counts = Counter(entry[0] for entry in current_ledger)
        all_taken = (new, _strip_paths(current_ledger), _strip_paths(upstream_ledger))
        problems = [
            f"{path}:{line}: {identifier} appears {current_counts[identifier]} times; "
            f"next free is {next_free(identifier.split('-')[0], *all_taken)}"
            for identifier, _, line in new if current_counts[identifier] > 1
        ]
        for identifier, title, line in new:
            if identifier in base_ids:
                continue
            for _, upstream_title, _, upstream_path in upstream_by_id.get(identifier, ()):
                if upstream_title != title:
                    free = next_free(identifier.split("-")[0], *all_taken)
                    target = (f"{identifier} \"{upstream_title}\"" if upstream_path == path
                              else f"{upstream_path} \"{upstream_title}\"")
                    problems.append(
                        f"{path}:{line}: {identifier} \"{title}\" collides with upstream's "
                        f"{target}; next free is {free}"
                    )
                    break
        if problems:
            results.append(context.failed(f"open-item ID collision in {path}", *problems, RENUMBER))
        claimed.append((path, [entry for entry in new
                               if entry[0] not in base_ids
                               and entry[0] not in upstream_by_id]))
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
