#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Split docs/formats/f3d-open-items.md into one file per item.

Each item moves to docs/formats/f3d-open-items/<section>/<ID>.md, matching
docs/formats/sldprt-open-items/, and docs/formats/f3d-open-items.md becomes
an index of the section folders. Inbound links in docs/formats/f3d.md of the
form f3d-open-items.md#<anchor> rewrite to the item's file path, and relative
links inside moved items gain two parent segments (../ -> ../../../).

During a conflicted merge that holds :1: (base), :2: (ours), and :3: (theirs)
stages for docs/formats/f3d-open-items.md, the script reconciles the monolithic
side against the split side without resurrecting deleted items and refuses on
any add/add, modify/modify, modify/delete, or delete/modify collision.

Usage:
    scripts/split-f3d-open-items.py            # apply split or reconcile in place
    scripts/split-f3d-open-items.py --check    # verify without writing
    scripts/split-f3d-open-items.py --root DIR # operate on another repository root
"""

from __future__ import annotations

import argparse
import posixpath
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOC_REL = "docs/formats/f3d-open-items.md"
DIR_REL = "docs/formats/f3d-open-items"
SPEC_REL = "docs/formats/f3d.md"

SECTION_RE = re.compile(r"^##\s+(\d+)\.\s+(.+?)\s*$")
ITEM_RE = re.compile(r"^#{2,4}\s+([A-Z]{1,4})-(\d+)([A-Z]?)\.\s*(.*?)\s*$")
MD_LINK_RE = re.compile(r"(\[[^\]]*\]\()([^)\s]+)(\))")
F3D_OPEN_LINK_RE = re.compile(r"(\[[^\]]*\]\()f3d-open-items\.md#([A-Za-z0-9_-]+)(\))")
ANCHOR_ID_RE = re.compile(r"^([a-z]{1,4}-\d+[a-z]?)(?:-|$)")
CONFLICT_MARKER_RE = re.compile(r"^(?:<<<<<<<|=======|>>>>>>>)(?:\s|$)", re.M)
LAYOUT_PARAGRAPH = (
    "Each item is in its own file, `f3d-open-items/<section>/<ID>.md`, in the "
    "folder of its section below. The file name is the identifier of the item, "
    "and the file holds only that item. To add an item, add a new file. To "
    "resolve an item, delete its file. Two changes that add or edit different "
    "items then change different files."
)
INDEX_MARKER = "f3d-open-items/<section>/<ID>.md"
STE_LINE = "This document uses ASD-STE100"


class SplitError(Exception):
    """Raised when a split or reconciliation cannot proceed safely."""


@dataclass(frozen=True)
class ParsedItem:
    item_id: str
    heading: str
    section_slug: str
    section_heading: str
    raw_body: str


@dataclass(frozen=True)
class ParsedDoc:
    preamble: str
    sections: list[tuple[str, str]]
    items: dict[str, ParsedItem]


def section_slug(number: str, title: str) -> str:
    slug = re.sub(r"[^a-z0-9]+", "-", title.lower()).strip("-")
    return f"{number}-{slug}"


def heading_slug(heading: str) -> str:
    text = heading.strip().lower()
    text = re.sub(r"[`.,:;!?()\[\]\"'/]", "", text)
    text = re.sub(r"\s+", "-", text)
    return text


def normalize_item_body(text: str) -> str:
    lines = text.splitlines()
    while lines and lines[-1] == "":
        lines.pop()
    return "\n".join(lines) + "\n"


def parse_document(text: str, source: str) -> ParsedDoc:
    lines = text.splitlines()
    preamble_lines: list[str] = []
    sections: list[tuple[str, str]] = []
    seen_sections: dict[str, str] = {}
    items: dict[str, ParsedItem] = {}
    errors: list[str] = []

    current_section: tuple[str, str] | None = None
    current_id: str | None = None
    current_heading: str | None = None
    current_lines: list[str] = []

    def flush_item() -> None:
        nonlocal current_id, current_heading, current_lines
        if current_id is None:
            return
        assert current_section is not None and current_heading is not None
        body = normalize_item_body("\n".join(current_lines))
        if current_id in items:
            errors.append(f"{source}: duplicate open-item ID {current_id}")
        else:
            items[current_id] = ParsedItem(
                item_id=current_id,
                heading=current_heading,
                section_slug=current_section[0],
                section_heading=current_section[1],
                raw_body=body,
            )
        current_id = None
        current_heading = None
        current_lines = []

    for lineno, line in enumerate(lines, 1):
        sec_match = SECTION_RE.match(line)
        if sec_match:
            flush_item()
            slug = section_slug(sec_match.group(1), sec_match.group(2))
            heading = line.strip()
            if slug not in seen_sections:
                seen_sections[slug] = heading
                sections.append((slug, heading))
            current_section = (slug, heading)
            continue

        if line.startswith("## "):
            flush_item()
            errors.append(f"{source}:{lineno}: unexpected section heading: {line}")
            continue

        if line.startswith("### "):
            match = ITEM_RE.match(line)
            if not match:
                errors.append(f"{source}:{lineno}: invalid item heading: {line}")
                continue
            if current_section is None:
                errors.append(f"{source}:{lineno}: item appears before any section: {line}")
                continue
            flush_item()
            prefix, digits, suffix, _ = match.groups()
            current_id = f"{prefix}-{digits}{suffix}"
            current_heading = line[4:].strip()
            current_lines = [line]
            continue

        if current_id is not None:
            current_lines.append(line)
        elif current_section is None:
            preamble_lines.append(line)
        elif line.strip():
            if INDEX_MARKER in "\n".join(preamble_lines) and line.startswith("Items: [`f3d-open-items/"):
                continue
            errors.append(
                f"{source}:{lineno}: unexpected prose outside an item in {current_section[0]}: {line}"
            )

    flush_item()
    if errors:
        raise SplitError("\n".join(errors))
    preamble = "\n".join(preamble_lines).rstrip()
    return ParsedDoc(preamble=preamble, sections=sections, items=items)


def rewrite_item_relative_links(text: str, root: Path, section: str) -> str:
    """Deepen relative Markdown links from docs/formats/ to docs/formats/f3d-open-items/<section>/."""
    formats_dir = root / "docs" / "formats"
    item_dir = formats_dir / "f3d-open-items" / section

    def replace(match: re.Match[str]) -> str:
        prefix, target, suffix = match.groups()
        if target.startswith(("#", "/", "http://", "https://", "mailto:")):
            return match.group(0)
        if re.match(r"^[A-Za-z][A-Za-z0-9+.-]*:", target):
            return match.group(0)
        if "#" in target:
            path_part, fragment = target.split("#", 1)
            frag = "#" + fragment
        else:
            path_part, frag = target, ""
        if not path_part:
            return match.group(0)
        from_item = (item_dir / path_part).resolve()
        from_formats = (formats_dir / path_part).resolve()
        # Already valid relative to the item directory.
        if from_item.exists():
            return match.group(0)
        if from_formats.exists() or path_part.startswith("../"):
            new_path = posixpath.normpath(posixpath.join("../..", path_part))
            return f"{prefix}{new_path}{frag}{suffix}"
        return match.group(0)

    return MD_LINK_RE.sub(replace, text)


def split_item_text(item: ParsedItem, root: Path) -> str:
    return rewrite_item_relative_links(item.raw_body, root, item.section_slug)


def render_index(preamble: str, sections: list[tuple[str, str]]) -> str:
    clean_preamble = preamble.strip()
    if INDEX_MARKER not in clean_preamble:
        paragraphs = clean_preamble.split("\n\n") if clean_preamble else []
        inserted = False
        out_paragraphs: list[str] = []
        for para in paragraphs:
            if not inserted and para.startswith(STE_LINE):
                out_paragraphs.append(LAYOUT_PARAGRAPH)
                inserted = True
            out_paragraphs.append(para)
        if not inserted:
            out_paragraphs.append(LAYOUT_PARAGRAPH)
        clean_preamble = "\n\n".join(out_paragraphs)

    parts = [clean_preamble]
    for slug, heading in sections:
        parts.append(f"{heading}\n\nItems: [`f3d-open-items/{slug}/`](f3d-open-items/{slug}/)")
    return "\n\n".join(parts) + "\n"


def ensure_sections_in_index(index_text: str, sections: list[tuple[str, str]]) -> str:
    existing = set()
    for line in index_text.splitlines():
        match = SECTION_RE.match(line)
        if match:
            existing.add(section_slug(match.group(1), match.group(2)))
    additions = [
        f"{heading}\n\nItems: [`f3d-open-items/{slug}/`](f3d-open-items/{slug}/)"
        for slug, heading in sections
        if slug not in existing
    ]
    if not additions:
        return index_text if index_text.endswith("\n") else index_text + "\n"
    base = index_text.rstrip()
    return base + "\n\n" + "\n\n".join(additions) + "\n"


def git(root: Path, *args: str) -> subprocess.CompletedProcess[bytes]:
    return subprocess.run(["git", *args], cwd=root, capture_output=True, check=False)


def merge_stage_blobs(root: Path, path: str) -> dict[int, str] | None:
    proc = git(root, "ls-files", "-u", "-z", "--", path)
    if proc.returncode != 0 or not proc.stdout:
        return None
    stages: dict[int, str] = {}
    for entry in proc.stdout.split(b"\0"):
        if not entry:
            continue
        meta, _ = entry.split(b"\t", 1)
        stage = int(meta.split()[2])
        blob = git(root, "show", f":{stage}:{path}")
        if blob.returncode == 0:
            stages[stage] = blob.stdout.decode("utf-8")
    return stages if stages else None


def read_tree_items(root: Path, ref: str | None) -> dict[str, tuple[str, str]]:
    """Map item ID -> (rel_path, normalized_text) for items under DIR_REL."""
    found: dict[str, tuple[str, str]] = {}
    duplicates: list[str] = []

    if ref is not None:
        listed = git(root, "ls-tree", "-r", "-z", "--name-only", ref, f"{DIR_REL}/")
        if listed.returncode != 0:
            return found
        paths = sorted(p.decode("utf-8") for p in listed.stdout.split(b"\0") if p.endswith(b".md"))
        if not paths:
            return found
        payload = "".join(f"{ref}:{p}\n" for p in paths).encode("utf-8")
        batch = subprocess.run(
            ["git", "cat-file", "--batch"],
            cwd=root,
            input=payload,
            capture_output=True,
            check=False,
        )
        if batch.returncode != 0:
            return found
        offset = 0
        raw = batch.stdout
        for rel in paths:
            nl = raw.find(b"\n", offset)
            if nl < 0:
                break
            header = raw[offset:nl].decode("utf-8", errors="replace").split()
            offset = nl + 1
            if len(header) >= 3 and header[1] == "blob":
                size = int(header[2])
                text = raw[offset:offset + size].decode("utf-8")
                offset += size + 1
                item_id = Path(rel).stem
                if item_id in found:
                    duplicates.append(f"duplicate item ID {item_id}: {found[item_id][0]} and {rel}")
                else:
                    found[item_id] = (rel, normalize_item_body(text))
    else:
        base = root / DIR_REL
        if not base.is_dir():
            return found
        for file in sorted(base.rglob("*.md")):
            rel = file.relative_to(root).as_posix()
            text = normalize_item_body(file.read_text(encoding="utf-8"))
            item_id = file.stem
            if item_id in found:
                duplicates.append(f"duplicate item ID {item_id}: {found[item_id][0]} and {rel}")
            else:
                found[item_id] = (rel, text)

    if duplicates:
        raise SplitError("\n".join(duplicates))
    return found


def build_link_maps(items: dict[str, tuple[str, str]]) -> tuple[dict[str, str], dict[str, str], list[str]]:
    """Return (heading_slug -> rel_from_formats, item_id -> rel_from_formats, errors)."""
    slug_map: dict[str, str] = {}
    id_map: dict[str, str] = {}
    errors: list[str] = []
    for item_id, (rel, text) in sorted(items.items()):
        rel_from_formats = rel.removeprefix("docs/formats/")
        parsed = [line for line in text.splitlines() if line.startswith("### ")]
        if len(parsed) != 1:
            errors.append(f"{rel}: expected exactly one item heading, found {len(parsed)}")
            continue
        match = ITEM_RE.match(parsed[0])
        if not match:
            errors.append(f"{rel}: invalid item heading: {parsed[0]}")
            continue
        heading_id = f"{match.group(1)}-{match.group(2)}{match.group(3)}"
        if heading_id != item_id:
            errors.append(f"{rel}: item heading ID {heading_id} does not match file name {item_id}")
            continue
        slug = heading_slug(parsed[0][4:])
        if slug in slug_map:
            errors.append(f"{rel}: duplicate heading slug {slug} (also in {slug_map[slug]})")
        else:
            slug_map[slug] = rel_from_formats
        id_map[item_id] = rel_from_formats
    return slug_map, id_map, errors


def rewrite_spec_links(
    spec_text: str,
    slug_map: dict[str, str],
    id_map: dict[str, str],
) -> tuple[str, int, list[str]]:
    count = 0
    unresolved: list[str] = []

    def replace(match: re.Match[str]) -> str:
        nonlocal count
        prefix, anchor, suffix = match.groups()
        target = slug_map.get(anchor)
        if target is None:
            id_match = ANCHOR_ID_RE.match(anchor)
            if id_match:
                target = id_map.get(id_match.group(1).upper())
        if target is None:
            unresolved.append(f"{SPEC_REL}: unresolved open-item anchor #{anchor}")
            return match.group(0)
        count += 1
        return f"{prefix}{target}{suffix}"

    updated = F3D_OPEN_LINK_RE.sub(replace, spec_text)
    return updated, count, unresolved


def plan_merge_reconcile(
    root: Path,
    stages: dict[int, str],
) -> tuple[dict[str, str], set[str], dict[str, tuple[str, str]], list[str]]:
    """Reconcile :1:/:2:/:3: stages for DOC_REL.

    Returns (writes, deletes, final_items, warnings).
    """
    if 1 not in stages or 2 not in stages or 3 not in stages:
        raise SplitError(
            f"{DOC_REL}: conflicted merge missing one or more stages (have {sorted(stages)})"
        )
    base_doc = parse_document(stages[1], f":1:{DOC_REL}")
    doc2 = parse_document(stages[2], f":2:{DOC_REL}")
    doc3 = parse_document(stages[3], f":3:{DOC_REL}")

    if doc2.items and not doc3.items:
        mono_doc, index_text, index_ref = doc2, stages[3], "MERGE_HEAD"
    elif doc3.items and not doc2.items:
        mono_doc, index_text, index_ref = doc3, stages[2], "HEAD"
    else:
        raise SplitError(
            f"{DOC_REL}: expected one monolithic side and one split index side "
            f"(stage 2 has {len(doc2.items)} items, stage 3 has {len(doc3.items)} items)"
        )

    # Read the split-side tree from its commit if present, otherwise from disk.
    if git(root, "rev-parse", "--verify", "--quiet", f"{index_ref}^{{commit}}").returncode == 0:
        index_items = read_tree_items(root, index_ref)
    else:
        index_items = read_tree_items(root, None)
    disk_items = read_tree_items(root, None)

    writes: dict[str, str] = {}
    deletes: set[str] = set()
    collisions: list[str] = []
    warnings: list[str] = []

    if mono_doc.preamble.strip() != base_doc.preamble.strip():
        warnings.append(f"{DOC_REL}: monolithic side changed preamble; keeping split index preamble")

    # Start from the split side's items, then apply the monolithic side's delta vs :1:.
    final_items = dict(index_items)

    # Remove any stray files on disk only when explicitly planned.
    all_ids = sorted(set(base_doc.items) | set(mono_doc.items))
    for item_id in all_ids:
        base_item = base_doc.items.get(item_id)
        mono_item = mono_doc.items.get(item_id)
        index_entry = index_items.get(item_id)

        base_rel = f"{DIR_REL}/{base_item.section_slug}/{item_id}.md" if base_item else None
        base_text = split_item_text(base_item, root) if base_item else None
        mono_rel = f"{DIR_REL}/{mono_item.section_slug}/{item_id}.md" if mono_item else None
        mono_text = split_item_text(mono_item, root) if mono_item else None

        if base_item is None and mono_item is not None:
            # Added by monolithic side.
            assert mono_rel is not None and mono_text is not None
            if index_entry is not None:
                if index_entry[0] == mono_rel and index_entry[1] == mono_text:
                    continue
                collisions.append(
                    f"add/add collision on {item_id}: split side has {index_entry[0]}, "
                    f"monolithic side adds {mono_rel}"
                )
                continue
            writes[mono_rel] = mono_text
            final_items[item_id] = (mono_rel, mono_text)
            continue

        if base_item is not None and mono_item is None:
            # Deleted/resolved by monolithic side: never resurrect.
            if index_entry is None:
                continue
            idx_rel, idx_text = index_entry
            if idx_rel == base_rel and idx_text == base_text:
                deletes.add(idx_rel)
                final_items.pop(item_id, None)
            else:
                collisions.append(
                    f"delete/modify collision on {item_id}: monolithic side deleted it, "
                    f"split side modified {idx_rel}"
                )
            continue

        # Present in both :1: and monolithic side.
        assert base_item is not None and mono_item is not None
        assert mono_rel is not None and mono_text is not None
        mono_changed = (mono_rel != base_rel) or (mono_text != base_text)
        if not mono_changed:
            # Untouched by monolithic side: keep split side's state (including deletions).
            continue

        if index_entry is None:
            collisions.append(
                f"modify/delete collision on {item_id}: monolithic side modified {mono_rel}, "
                f"split side deleted it"
            )
            continue
        idx_rel, idx_text = index_entry
        if idx_rel == mono_rel and idx_text == mono_text:
            continue
        if idx_rel == base_rel and idx_text == base_text:
            if idx_rel != mono_rel:
                deletes.add(idx_rel)
            writes[mono_rel] = mono_text
            final_items[item_id] = (mono_rel, mono_text)
        else:
            collisions.append(
                f"modify/modify collision on {item_id}: monolithic side edited {mono_rel}, "
                f"split side edited {idx_rel}"
            )

    # Also protect against unexpected untracked/local item files colliding with writes.
    for item_id, (disk_rel, disk_text) in disk_items.items():
        if item_id in index_items:
            continue
        if item_id in writes_by_id(writes):
            w_rel, w_text = writes_by_id(writes)[item_id]
            if w_rel != disk_rel or w_text != disk_text:
                collisions.append(
                    f"collision on {item_id}: working tree has {disk_rel}, "
                    f"reconciliation writes {w_rel}"
                )
        elif item_id not in final_items:
            final_items[item_id] = (disk_rel, disk_text)

    if collisions:
        raise SplitError("\n".join(collisions))

    new_index = ensure_sections_in_index(index_text, mono_doc.sections)
    writes[DOC_REL] = new_index
    return writes, deletes, final_items, warnings


def writes_by_id(writes: dict[str, str]) -> dict[str, tuple[str, str]]:
    result: dict[str, tuple[str, str]] = {}
    for rel, text in writes.items():
        if rel.startswith(f"{DIR_REL}/") and rel.endswith(".md"):
            result[Path(rel).stem] = (rel, text)
    return result


def plan_worktree(root: Path) -> tuple[dict[str, str], set[str], dict[str, tuple[str, str]], list[str]]:
    doc_path = root / DOC_REL
    if not doc_path.is_file():
        raise SplitError(f"{DOC_REL}: file not found")
    doc_text = doc_path.read_text(encoding="utf-8")
    doc = parse_document(doc_text, DOC_REL)
    existing = read_tree_items(root, None)

    writes: dict[str, str] = {}
    deletes: set[str] = set()
    collisions: list[str] = []
    warnings: list[str] = []
    final_items = dict(existing)

    if doc.items:
        # Fresh split (or stray inline items added after split).
        for item_id, item in doc.items.items():
            rel = f"{DIR_REL}/{item.section_slug}/{item_id}.md"
            text = split_item_text(item, root)
            if item_id in existing:
                ex_rel, ex_text = existing[item_id]
                if ex_rel != rel or ex_text != text:
                    collisions.append(
                        f"collision on {item_id}: {ex_rel} already exists with different content"
                    )
                    continue
            else:
                writes[rel] = text
                final_items[item_id] = (rel, text)
        new_index = ensure_sections_in_index(
            render_index(doc.preamble, doc.sections), doc.sections
        )
        if new_index != doc_text:
            writes[DOC_REL] = new_index

    # Idempotently deepen any relative links left at pre-split depth in item files.
    for item_id, (rel, text) in sorted(final_items.items()):
        section = Path(rel).parent.name
        updated = rewrite_item_relative_links(text, root, section)
        if updated != text:
            writes[rel] = updated
            final_items[item_id] = (rel, updated)

    if collisions:
        raise SplitError("\n".join(collisions))
    return writes, deletes, final_items, warnings


def run(root: Path, *, check: bool = False) -> int:
    try:
        stages = merge_stage_blobs(root, DOC_REL)
        if stages is not None:
            writes, deletes, final_items, warnings = plan_merge_reconcile(root, stages)
        else:
            writes, deletes, final_items, warnings = plan_worktree(root)

        slug_map, id_map, map_errors = build_link_maps(final_items)
        if map_errors:
            raise SplitError("\n".join(map_errors))

        rewritten_links = 0
        spec_path = root / SPEC_REL
        if spec_path.is_file():
            spec_text = spec_path.read_text(encoding="utf-8")
            if CONFLICT_MARKER_RE.search(spec_text):
                warnings.append(f"{SPEC_REL}: contains unresolved merge conflict markers")
            new_spec, rewritten_links, unresolved = rewrite_spec_links(spec_text, slug_map, id_map)
            if unresolved:
                raise SplitError("\n".join(unresolved))
            if new_spec != spec_text:
                writes[SPEC_REL] = new_spec
    except SplitError as error:
        print(str(error), file=sys.stderr)
        return 1

    # Drop no-op writes whose bytes already match disk.
    effective_writes: dict[str, str] = {}
    for rel, content in sorted(writes.items()):
        path = root / rel
        if path.is_file() and path.read_text(encoding="utf-8") == content:
            continue
        effective_writes[rel] = content
    effective_deletes = sorted(rel for rel in deletes if (root / rel).is_file())

    for warning in warnings:
        print(f"warning: {warning}", file=sys.stderr)

    if not effective_writes and not effective_deletes:
        print(f"split-f3d-open-items: ok ({len(final_items)} items)")
        return 0

    if check:
        for rel in sorted(effective_writes):
            print(f"would write {rel}")
        for rel in effective_deletes:
            print(f"would delete {rel}")
        print(
            f"split-f3d-open-items: {len(effective_writes)} write(s), "
            f"{len(effective_deletes)} delete(s), {rewritten_links} link(s) to rewrite",
            file=sys.stderr,
        )
        return 1

    for rel, content in effective_writes.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
    for rel in effective_deletes:
        (root / rel).unlink()

    print(
        f"split-f3d-open-items: wrote {len(effective_writes)}, deleted {len(effective_deletes)}, "
        f"rewrote {rewritten_links} link(s) ({len(final_items)} items)"
    )
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Report required changes without writing")
    parser.add_argument("--root", type=Path, default=ROOT, help="Repository root directory")
    args = parser.parse_args(argv)
    return run(args.root.resolve(), check=args.check)


if __name__ == "__main__":
    raise SystemExit(main())
