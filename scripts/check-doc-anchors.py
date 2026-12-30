#!/usr/bin/env python3
"""Validate specification references and field schema in the open-items documents.

An open-items document cites the specification by section number and paragraph
start, for example ``f3d.md`` §7.3 ``off_spl_sur``. This checker resolves every
such reference and fails when one does not name exactly one paragraph. It also
fails on a bare ``file.md:123`` line reference, which cannot be validated and
goes stale whenever the specification gains or loses a line.

Each ``### ID.`` item may use only the declared fields Question, Known, Need,
Conflict, and Note. Question, Known, and Need are required. A resolved item is
deleted; a Resolved field is a schema error.

Every open-item ID a format document cites, such as ``DR-904``, names an item
heading of the open-items document it cites. A citation resolves against the
open-items document named right after the ID (``DR-904 in f3d-open-items.md``),
else the last one the line names before the ID, else the document's own
open-items document (``f3d.md`` and ``f3d-coverage.md`` cite
``f3d-open-items.md``), else the only open-items document the file names. Known
non-item prefixes (such as ``UTF`` and ``FTC``) and ``former SE-08`` are not
citations.

An open-items document may keep its items as one file each under the folder of
its name (``sldprt-open-items/<section>/<ID>.md``). Those files get every check
an open-items document gets, their items are headings of that document, and a
citation inside one resolves against that document first.

A specification document may split sections into direct ``*.md`` fragments under
the folder of its name (``f3d/<family>.md``). Fragments fold into their parent
specification in sorted filename order, appending repeated section numbers. Each
fragment starts its sections with a numbered heading before any unnumbered
``##``-``######`` heading. Open-item citations inside a fragment resolve against
the parent specification's ``<stem>-open-items.md`` document. Subpath references
such as ``f3d/<family>.md`` §3.1 resolve against that fragment alone.

Usage: scripts/check-doc-anchors.py [doc.md ...]
With no arguments it checks every docs/formats/*-open-items.md file for
references and schema, checks fragment heading order under docs/formats/<stem>/*.md,
and checks open-item citations across docs/formats/*.md, docs/formats/<stem>/*.md,
and docs/formats/*-open-items/**/*.md.
Arguments name the documents to check; the open-items ones get every check.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

from preflight_open_items import item_files, items

DOCS = Path(__file__).resolve().parent.parent / "docs" / "formats"

REFERENCE = re.compile(r"`([\w.-]+(?:/[\w.-]+)*\.md)` §([\d.]+) (?:`([^`]+)`|\"([^\"]+)\")")
LINE_REFERENCE = re.compile(r"`?([\w.-]+(?:/[\w.-]+)*\.md):(\d+)`?")
HEADING = re.compile(r"^#{2,6}\s+([\d.]+)\s+\S")
ANY_HEADING = re.compile(r"^#{2,6}\s+\S")
ITEM_HEADING = re.compile(r"^### ([A-Z]{1,3}-\d+[A-Z]?)\.")
FIELD = re.compile(r"^\*\*([A-Za-z][A-Za-z0-9 ./-]*)\.\*\*")
CONFIDENCE_TAG = re.compile(r"\bConfidence:")
OPEN_ITEMS_NAME = re.compile(r"[\w.-]+-open-items\.md")
CITATION = re.compile(r"(?<!former )(?<![A-Za-z0-9-])[A-Z]{2,4}-\d+[A-Z]?(?![A-Za-z0-9-])(?!\.\d)")
NAMED_AFTER = re.compile(r"\s+in\s+\[?`?([\w.-]+-open-items\.md)")
FORMAT_BEFORE = re.compile(r"\b([A-Za-z0-9_]+)\s+$")
NON_ITEM_PREFIXES = frozenset({
    "CRC",
    "CTC",
    "ECMA",
    "FTC",
    "ID",
    "IEEE",
    "ISO",
    "SHA",
    "STC",
    "STD",
    "UTF",
    "XOR",
})

ALLOWED_FIELDS = frozenset({"Question", "Known", "Need", "Conflict", "Note"})
REQUIRED_FIELDS = ("Question", "Known", "Need")


def within_docs(path: Path) -> tuple[str, ...] | None:
    """The path's parts below the format documents, or None outside them."""
    for candidate in (path, path.resolve()):
        for docs in (DOCS, DOCS.resolve()):
            try:
                return candidate.relative_to(docs).parts
            except ValueError:
                continue
    return None


def label(path: Path) -> str:
    """The path as findings name it: relative to the format documents when inside them."""
    parts = within_docs(path)
    return "/".join(parts) if parts else path.name


def item_document(path: Path) -> str | None:
    """The open-items document an item file belongs to, by its folder."""
    parts = within_docs(path)
    if parts and len(parts) > 1 and parts[0].endswith("-open-items"):
        return parts[0] + ".md"
    return None


def spec_document(path: Path) -> str | None:
    """The specification document a fragment file belongs to, by its folder."""
    parts = within_docs(path)
    if parts and len(parts) == 2 and not parts[0].endswith("-open-items"):
        return parts[0] + ".md"
    return None


def spec_files(target: Path) -> list[Path]:
    """The specification document followed by direct `*.md` fragments in its folder."""
    parts = within_docs(target)
    if not parts or len(parts) != 1 or target.name.endswith("-open-items.md"):
        return [target]
    folder = target.with_suffix("")
    if not folder.is_dir():
        return [target]
    return [target, *sorted(path for path in folder.glob("*.md") if path.is_file())]


def normalize(line: str) -> str:
    """Strip indentation and a leading list marker so anchors match code blocks."""
    line = line.strip()
    return line[2:].strip() if line.startswith("- ") else line


def collapse_ws(text: str) -> str:
    """Collapse table-column padding so a citation need not copy the cell width."""
    return " ".join(text.split())


def phrase_key(text: str) -> str:
    """Keep code-block spacing; collapse only markdown table rows."""
    stripped = text.strip()
    if stripped.startswith("|"):
        return collapse_ws(stripped)
    return stripped


def section_bodies(lines: list[str]) -> dict[str, list[str]]:
    """Map each numbered section to the normalized lines it owns."""
    starts: list[tuple[int, str]] = []
    for index, line in enumerate(lines):
        match = HEADING.match(line)
        if match:
            starts.append((index, match.group(1).rstrip(".")))
    bodies: dict[str, list[str]] = {}
    for position, (index, number) in enumerate(starts):
        end = starts[position + 1][0] if position + 1 < len(starts) else len(lines)
        bodies.setdefault(number, []).extend(normalize(line) for line in lines[index:end])
    return bodies


def load_spec_sections(target: Path) -> dict[str, list[str]]:
    """Load numbered sections from a spec document and any direct sibling fragments."""
    bodies: dict[str, list[str]] = {}
    for part in spec_files(target):
        sections = section_bodies(part.read_text(encoding="utf-8").split("\n"))
        for number, lines in sections.items():
            bodies.setdefault(number, []).extend(lines)
    return bodies


def check_fragment_headings(path: Path) -> list[str]:
    """Require a numbered section heading before any unnumbered section heading."""
    for number, line in enumerate(path.read_text(encoding="utf-8").split("\n"), 1):
        if HEADING.match(line):
            return []
        if ANY_HEADING.match(line):
            return [
                f"{label(path)}:{number}: unnumbered heading before first numbered section "
                "heading in spec fragment"
            ]
    return []


def count_matches(body: list[str], name: str | None, phrase: str | None) -> int:
    """Count paragraphs a reference selects: a named record or a phrase start."""
    if phrase is not None:
        needle = phrase_key(phrase)
        return sum(1 for line in body if phrase_key(line).startswith(needle))
    return sum(
        1
        for line in body
        if line.startswith(f"**`{name}`") or line.startswith(f"{name} :=")
    )


def check_schema(path: Path, lines: list[str]) -> list[str]:
    """Reject undeclared fields, missing required fields, and Confidence tags."""
    failures: list[str] = []
    item_id: str | None = None
    item_line = 0
    seen: set[str] = set()

    def close_item() -> None:
        if item_id is None:
            return
        missing = [name for name in REQUIRED_FIELDS if name not in seen]
        if missing:
            failures.append(
                f"{label(path)}:{item_line}: {item_id} missing "
                + ", ".join(f"**{name}.**" for name in missing)
            )

    for number, text in enumerate(lines, 1):
        heading = ITEM_HEADING.match(text)
        if heading:
            close_item()
            item_id = heading.group(1)
            item_line = number
            seen = set()
            continue
        if text.startswith("## "):
            close_item()
            item_id = None
            continue
        field = FIELD.match(text)
        if field and item_id is not None:
            name = field.group(1)
            if name not in ALLOWED_FIELDS:
                failures.append(
                    f"{label(path)}:{number}: {item_id} undeclared field **{name}.**; "
                    f"allowed: {', '.join(sorted(ALLOWED_FIELDS))}"
                )
            elif name in seen:
                failures.append(
                    f"{label(path)}:{number}: {item_id} repeats **{name}.**"
                )
            seen.add(name)
        if CONFIDENCE_TAG.search(text):
            failures.append(
                f"{label(path)}:{number}: undocumented Confidence tag; "
                "fold the substance into **Note.**"
            )
    close_item()
    return failures


def check(path: Path, specs=None) -> list[str]:
    failures: list[str] = []
    if specs is None:
        specs = {}
    lines = path.read_text(encoding="utf-8").split("\n")

    for number, text in enumerate(lines, 1):
        if ".md" in text:
            for spec, line_number in LINE_REFERENCE.findall(text):
                failures.append(
                    f"{label(path)}:{number}: line reference `{spec}:{line_number}`; "
                    f"cite the section number and the paragraph start instead"
                )

            if "§" in text:
                for spec, section, name, phrase in REFERENCE.findall(text):
                    target = DOCS / spec
                    if not target.is_file():
                        failures.append(f"{label(path)}:{number}: no file {spec}")
                        continue
                    if spec not in specs:
                        specs[spec] = load_spec_sections(target)
                    body = specs[spec].get(section)
                    if body is None:
                        failures.append(f"{label(path)}:{number}: {spec} has no section §{section}")
                        continue
                    anchor = name or phrase
                    found = count_matches(body, name or None, phrase or None)
                    if found != 1:
                        failures.append(
                            f"{label(path)}:{number}: {spec} §{section} {anchor!r} "
                            f"selects {found} paragraphs; expected 1"
                        )

    failures.extend(check_schema(path, lines))
    return failures


def own_open_items(name: str, headings: dict[str, set[str]]) -> str | None:
    """The open-items document whose stem starts this file's name."""
    owners = [
        target
        for target in headings
        if name == target.removesuffix("-open-items.md") + ".md"
        or name.startswith(target.removesuffix("open-items.md"))
    ]
    return max(owners, key=len, default=None)


def check_citations(documents: list[Path]) -> list[str]:
    """Fail on an open-item ID that names no item heading of its document."""
    headings = {
        path.name: {
            identifier
            for part in (path, *item_files(path))
            for identifier, _, _ in items(part.read_text(encoding="utf-8"))
        }
        for path in DOCS.glob("*-open-items.md")
    }
    failures: list[str] = []
    for path in documents:
        text = path.read_text(encoding="utf-8")
        default = item_document(path) or own_open_items(spec_document(path) or path.name, headings)
        if default is None:
            named = set(OPEN_ITEMS_NAME.findall(text)) & headings.keys()
            default = named.pop() if len(named) == 1 else None
        for number, line in enumerate(text.split("\n"), 1):
            if "-" not in line:
                continue
            mentions = (
                [(match.start(), match.group()) for match in OPEN_ITEMS_NAME.finditer(line)]
                if "-open-items.md" in line else []
            )
            for citation in CITATION.finditer(line):
                after = NAMED_AFTER.match(line, citation.end())
                before = [name for start, name in mentions if start < citation.start()]
                format_match = FORMAT_BEFORE.search(line[: citation.start()])
                format_target = (
                    f"{format_match.group(1).lower()}-open-items.md"
                    if format_match
                    else None
                )
                if after:
                    target = after.group(1)
                elif format_target in headings:
                    target = format_target
                else:
                    target = (before[-1:] or [default])[0]
                identifier = citation.group()
                if target not in headings or identifier.split("-")[0] in NON_ITEM_PREFIXES:
                    continue
                if identifier not in headings[target]:
                    failures.append(
                        f"{label(path)}:{number}: {identifier} names no item heading "
                        f"in {target}"
                    )
    return failures


def main(argv: list[str]) -> int:
    documents = [Path(a) for a in argv[1:]] or [
        *sorted(DOCS.glob("*.md")),
        *sorted(
            path
            for path in DOCS.glob("*/*.md")
            if not path.parent.name.endswith("-open-items")
        ),
        *sorted(DOCS.glob("*-open-items/**/*.md")),
    ]
    if not documents:
        print("check-doc-anchors: no format documents found")
        return 0
    paths = [
        path
        for path in documents
        if path.name.endswith("-open-items.md") or item_document(path)
    ]
    fragments = [path for path in documents if spec_document(path)]

    failures: list[str] = []
    specs: dict[str, dict[str, list[str]]] = {}
    for path in paths:
        failures.extend(check(path, specs))
    for path in fragments:
        failures.extend(check_fragment_headings(path))
    failures.extend(check_citations(documents))

    for failure in failures:
        print(failure)
    if failures:
        print(f"check-doc-anchors: {len(failures)} error(s)")
        return 1
    print(
        f"check-doc-anchors: {len(paths)} document(s) checked; "
        "references resolve and field schema holds; "
        f"open-item citations in {len(documents)} document(s) name headings"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
