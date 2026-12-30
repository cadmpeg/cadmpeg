#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Split docs/formats/f3d.md section 3.1 into feature-family fragments.

Each slice moves to docs/formats/f3d/<fragment>.md starting with a numbered
`### 3.1 Design metadata: ...` heading so layout-table validation and
scripts/check-doc-anchors.py fold the fragments back into logical section 3.1
in sorted filename order. docs/formats/f3d.md keeps the `### 3.1 Design
metadata` heading and an index linking to every fragment.

Relative links inside moved prose adjust for the extra directory level:
- ../layouts/...       -> ../../layouts/...
- f3d-open-items/...   -> ../f3d-open-items/...
- <sibling>.md         -> ../<sibling>.md
- #<moved-heading>     -> <target-fragment>.md#<moved-heading> (or #anchor if local)
- #<outside-heading>   -> ../f3d.md#<outside-heading>

Link-bearing anchors in docs/layouts/f3d.toml that match section 3.1 prose
update literal `../layouts/f3d.md` substrings to `../../layouts/f3d.md`.

During a conflicted merge with :1: (base), :2: (ours), and :3: (theirs)
stages for docs/formats/f3d.md, the script aligns :1: paragraphs against the
split fragments, applies the monolithic side's paragraph delta onto the owning
fragments, merges sections outside 3.1 via `git merge-file`, refuses on
ambiguous cross-family boundary insertions or conflicting edits, and updates
any newly added section-3.1 `../layouts/f3d.md` anchors in docs/layouts/f3d.toml.

Usage:
    scripts/split-f3d-spec.py            # apply split or reconcile in place
    scripts/split-f3d-spec.py --check    # verify without writing
    scripts/split-f3d-spec.py --root DIR # operate on another repository root
"""

from __future__ import annotations

import argparse
import difflib
import posixpath
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPEC_REL = "docs/formats/f3d.md"
DIR_REL = "docs/formats/f3d"
TOML_REL = "docs/layouts/f3d.toml"

SECTION_START = "### 3.1 Design metadata"
SECTION_END = "### 3.2 Materials"
INDEX_MARKER = "docs/formats/f3d/"
INDEX_INTRO = (
    "The design-metadata specification is split by feature family under "
    "`docs/formats/f3d/`. Each fragment begins with a numbered `### 3.1` heading "
    "and folds into section 3.1 in filename order."
)

HEADING_RE = re.compile(r"^(#{1,6})\s+(.+?)\s*$")
MD_LINK_RE = re.compile(r"(\[[^\]]*\]\()([^)\s]+)(\))")
TOML_ANCHOR_RE = re.compile(r'^(\s*anchor\s*=\s*")((?:\\.|[^"\\])*)(".*)$')
SCHEME_RE = re.compile(r"^[A-Za-z][A-Za-z0-9+.-]*:")
TOML_LAYOUT_LINK = "../layouts/f3d.md"
TOML_LAYOUT_LINK_DEEP = "../../layouts/f3d.md"

FRAGMENTS: tuple[tuple[str, str, str], ...] = (
    (
        "01-metadata-and-references.md",
        "Segments, references, and timelines",
        "When an extrude, revolve, sweep, pipe, loft, coil, primitive or boundary fill stores Join",
    ),
    (
        "02-mesh-units-and-bodies.md",
        "Mesh bodies, units, and body records",
        "The direct join from a mesh geometry container (§1.1.2) to its Design body uses three record classes",
    ),
    (
        "03-scopes-and-profiles.md",
        "Parameter scopes and profile selections",
        "A counted-name standard prefix uses the header's final u32 as its operand count.",
    ),
    (
        "04-presentation-and-occurrences.md",
        "Timeline names, presentation, inserts, and occurrences",
        "**Names of timeline items.** These items have a default name",
    ),
    (
        "05-coils-draft-and-datums.md",
        "Coils, sheet-metal rules, draft, and planes",
        "`SpirePrimitive` selects the Coil feature family.",
    ),
    (
        "06-hole-carriers-and-base-features.md",
        "Hole carriers, primitives, base features, and body edits",
        "`Hole` scopes own one point-and-direction carrier",
    ),
    (
        "07-revolve-extrude-and-thread.md",
        "Revolve, extrude, and thread scopes",
        "The ordered persistent-face clauses of a body-recipe member identify its body",
    ),
    (
        "08-sweep-surface-and-recipes.md",
        "Sweeps, lofts, surfaces, and operand recipes",
        "A `Loft` has at least two sections.",
    ),
    (
        "09-face-edits-and-sheet-metal.md",
        "Face edits, surface trims, and sheet metal",
        "Every `Extrude`, `Extrusion`, `Fillet`, `Chamfer`, `Draft`, `Loft`, `Sweep`, `Pipe`, `OffsetFaces`, `SurfaceOffset`",
    ),
    (
        "10-fillet-chamfer-and-holes.md",
        "Fillets, chamfers, and holes",
        "A one-member `Extrude` termination group can select its target through a construction operand identity",
    ),
    (
        "11-cross-component-and-datums.md",
        "Cross-component operands and datums",
        "**Extrude targets in another component.** A termination group with one recipe selection",
    ),
    (
        "12-sketch-records-and-act.md",
        "Sketch records and ACT segments",
        "A member-run sketch's `EntityGenesis`-form entity header is followed by a paired same-index record",
    ),
    (
        "13-chains-and-component-positions.md",
        "Edge chains and captured positions",
        "#### Constant-radius edge chains",
    ),
    (
        "14-assembly-operands.md",
        "Assembly operands",
        "#### Assembly operands",
    ),
    (
        "15-sketch-and-extrude-design.md",
        "Sketch-and-extrude design records",
        "#### Records of a sketch-and-extrude design",
    ),
    (
        "16-sketch-driven-features.md",
        "Sketch-driven Extrude and Revolve records",
        "#### Records of a sketch-driven Extrude",
    ),
    (
        "17-base-feature-design.md",
        "Base Feature design records",
        "#### Records of a Base Feature design",
    ),
    (
        "18-empty-and-sketch-designs.md",
        "Empty-timeline and Sketch design records",
        "#### Records of a design whose timeline holds no body",
    ),
    (
        "19-construction-plane-and-loops.md",
        "Construction-plane items and profile loops",
        "#### Records of a construction-plane item",
    ),
)

FRAGMENT_TITLES: dict[str, str] = {name: title for name, title, _ in FRAGMENTS}


class SplitError(Exception):
    """Raised when splitting or merge reconciliation cannot proceed safely."""


def heading_slug(text: str) -> str:
    slug = text.strip().lower()
    slug = re.sub(r"[^a-z0-9 _-]", "", slug)
    slug = re.sub(r"\s+", "-", slug)
    return slug


def fragment_heading(title: str) -> str:
    return f"{SECTION_START}: {title}"


def split_spec_sections(text: str, source: str) -> tuple[str, str, str]:
    """Return (pre_including_3_1_heading, section_3_1_body, post_from_3_2_heading)."""
    lines = text.split("\n")
    start_idx: int | None = None
    end_idx: int | None = None
    in_fence = False
    for idx, line in enumerate(lines):
        if line.startswith("```"):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        if line == SECTION_START:
            if start_idx is not None:
                raise SplitError(f"{source}: repeated `{SECTION_START}` heading")
            start_idx = idx
        elif start_idx is not None and end_idx is None and line == SECTION_END:
            end_idx = idx
    if start_idx is None:
        raise SplitError(f"{source}: missing `{SECTION_START}` heading")
    if end_idx is None:
        raise SplitError(f"{source}: missing `{SECTION_END}` heading after `{SECTION_START}`")
    pre = "\n".join(lines[: start_idx + 1])
    body = "\n".join(lines[start_idx + 1 : end_idx]).strip("\n")
    post = "\n".join(lines[end_idx:])
    return pre, body, post


def split_blocks(body: str) -> list[str]:
    """Split markdown text on blank lines outside fenced code blocks."""
    blocks: list[str] = []
    current: list[str] = []
    in_fence = False
    for line in body.split("\n"):
        if line.startswith("```"):
            in_fence = not in_fence
            current.append(line)
            continue
        if not in_fence and line == "":
            if current:
                blocks.append("\n".join(current))
                current = []
            continue
        current.append(line)
    if current:
        blocks.append("\n".join(current))
    return blocks


def is_index_body(body: str) -> bool:
    return INDEX_MARKER in body and bool(re.search(r"\]\(f3d/[^)]+\.md\)", body))


def parse_fragment(text: str, source: str) -> tuple[str, list[str]]:
    """Return (first_numbered_heading, content_blocks) for one fragment file."""
    lines = text.split("\n")
    if lines and lines[-1] == "":
        lines = lines[:-1]
    heading_idx: int | None = None
    for idx, line in enumerate(lines):
        if line.startswith("### 3.1"):
            heading_idx = idx
            break
        if line.strip():
            raise SplitError(f"{source}:{idx + 1}: expected numbered `### 3.1` heading, got {line!r}")
    if heading_idx is None:
        raise SplitError(f"{source}: missing numbered `### 3.1` heading")
    heading = lines[heading_idx]
    body = "\n".join(lines[heading_idx + 1 :]).strip("\n")
    return heading, split_blocks(body)


def heading_targets(
    pre: str,
    post: str,
    fragment_bodies: dict[str, str],
) -> dict[str, list[str]]:
    """Map GitHub heading slug -> target path(s) relative to docs/formats/f3d/."""
    targets: dict[str, list[str]] = {}

    def scan(text: str, dest: str) -> None:
        in_fence = False
        for line in text.split("\n"):
            if line.startswith("```"):
                in_fence = not in_fence
                continue
            if in_fence:
                continue
            match = HEADING_RE.match(line)
            if match:
                slug = heading_slug(match.group(2))
                targets.setdefault(slug, []).append(dest)

    scan(pre, "../f3d.md")
    for name in sorted(fragment_bodies):
        scan(fragment_bodies[name], name)
    scan(post, "../f3d.md")
    return targets


def rewrite_fragment_links(
    text: str,
    root: Path,
    frag_name: str,
    headings: dict[str, list[str]],
) -> str:
    """Adjust relative Markdown links from docs/formats/ to docs/formats/f3d/."""
    formats_dir = root / "docs" / "formats"
    frag_dir = formats_dir / "f3d"

    def replace(match: re.Match[str]) -> str:
        prefix, target, suffix = match.groups()
        if target.startswith(("http://", "https://", "mailto:", "/")):
            return match.group(0)
        if SCHEME_RE.match(target):
            return match.group(0)
        if target.startswith("#"):
            slug = target[1:]
            dests = headings.get(slug, [])
            if len(dests) == 1:
                dest = dests[0]
                if dest == frag_name:
                    return match.group(0)
                return f"{prefix}{dest}#{slug}{suffix}"
            return match.group(0)
        if "#" in target:
            path_part, fragment = target.split("#", 1)
            frag = "#" + fragment
        else:
            path_part, frag = target, ""
        if not path_part:
            return match.group(0)
        from_frag = (frag_dir / path_part).resolve()
        from_formats = (formats_dir / path_part).resolve()
        if from_frag.exists():
            return match.group(0)
        if from_formats.exists() or path_part.startswith("../"):
            new_path = posixpath.normpath(posixpath.join("..", path_part))
            return f"{prefix}{new_path}{frag}{suffix}"
        return match.group(0)

    out_lines: list[str] = []
    in_fence = False
    for line in text.split("\n"):
        if line.startswith("```"):
            in_fence = not in_fence
            out_lines.append(line)
            continue
        if in_fence:
            out_lines.append(line)
            continue
        out_lines.append(MD_LINK_RE.sub(replace, line))
    return "\n".join(out_lines)


def render_fragment(heading: str, blocks: list[str]) -> str:
    if not blocks:
        return heading + "\n"
    return heading + "\n\n" + "\n\n".join(blocks) + "\n"


def render_index(fragment_headings: list[tuple[str, str]]) -> str:
    lines = [INDEX_INTRO, ""]
    for name, heading in fragment_headings:
        title = heading.removeprefix(f"{SECTION_START}: ").strip()
        if title == heading:
            title = FRAGMENT_TITLES.get(name, name.removesuffix(".md"))
        lines.append(f"- [{title}](f3d/{name})")
    return "\n".join(lines)


def render_spec(pre: str, index_body: str, post: str) -> str:
    return pre.rstrip("\n") + "\n\n" + index_body.strip("\n") + "\n\n" + post.lstrip("\n")


def unescape_toml_basic(value: str) -> str:
    out: list[str] = []
    idx = 0
    while idx < len(value):
        ch = value[idx]
        if ch == "\\" and idx + 1 < len(value):
            nxt = value[idx + 1]
            if nxt in ('"', "\\"):
                out.append(nxt)
            elif nxt == "n":
                out.append("\n")
            elif nxt == "t":
                out.append("\t")
            else:
                out.append(ch + nxt)
            idx += 2
            continue
        out.append(ch)
        idx += 1
    return "".join(out)


def collapse_ws(text: str) -> str:
    return " ".join(text.split())


def rewrite_toml_anchors(
    toml_text: str,
    spec_other_text: str,
    fragment_texts: dict[str, str],
) -> tuple[str, int]:
    """Deepen `../layouts/f3d.md` -> `../../layouts/f3d.md` in section-3.1 anchors."""
    other_ws = collapse_ws(spec_other_text)
    frag_ws = [collapse_ws(text) for text in fragment_texts.values()]
    rewritten = 0
    out_lines: list[str] = []
    for line in toml_text.split("\n"):
        if TOML_LAYOUT_LINK not in line:
            out_lines.append(line)
            continue
        match = TOML_ANCHOR_RE.match(line)
        if not match:
            out_lines.append(line)
            continue
        prefix, raw_value, suffix = match.groups()
        value = unescape_toml_basic(raw_value)
        deep_value = value.replace(TOML_LAYOUT_LINK, TOML_LAYOUT_LINK_DEEP)
        in_other = value in spec_other_text or collapse_ws(value) in other_ws
        deep_ws = collapse_ws(deep_value)
        in_frag = any(
            deep_value in text or deep_ws in ws
            for text, ws in zip(fragment_texts.values(), frag_ws)
        )
        if not in_other and in_frag:
            new_raw = raw_value.replace(TOML_LAYOUT_LINK, TOML_LAYOUT_LINK_DEEP)
            out_lines.append(f"{prefix}{new_raw}{suffix}")
            rewritten += 1
        else:
            out_lines.append(line)
    return "\n".join(out_lines), rewritten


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


def read_tree_fragments(root: Path, ref: str | None) -> dict[str, str]:
    """Map fragment filename -> text for direct *.md files under DIR_REL."""
    found: dict[str, str] = {}
    if ref is not None:
        listed = git(root, "ls-tree", "-z", "--name-only", ref, f"{DIR_REL}/")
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
                found[Path(rel).name] = raw[offset : offset + size].decode("utf-8")
                offset += size + 1
        return found

    folder = root / DIR_REL
    if not folder.is_dir():
        return found
    for path in sorted(folder.glob("*.md")):
        if path.is_file():
            found[path.name] = path.read_text(encoding="utf-8")
    return found


def merge_text_3way(base: str, ours: str, theirs: str, label: str) -> str:
    if ours == theirs or theirs == base:
        return ours
    if ours == base:
        return theirs
    with tempfile.TemporaryDirectory() as tmp:
        tmp_path = Path(tmp)
        p_base = tmp_path / "base"
        p_ours = tmp_path / "ours"
        p_theirs = tmp_path / "theirs"
        p_base.write_text(base, encoding="utf-8")
        p_ours.write_text(ours, encoding="utf-8")
        p_theirs.write_text(theirs, encoding="utf-8")
        proc = subprocess.run(
            ["git", "merge-file", "-p", str(p_ours), str(p_base), str(p_theirs)],
            capture_output=True,
            check=False,
        )
        if proc.returncode != 0:
            raise SplitError(f"{SPEC_REL}: conflict outside section 3.1 ({label})")
        return proc.stdout.decode("utf-8")


def slice_fresh_fragments(body: str, source: str) -> list[tuple[str, str, list[str]]]:
    """Slice monolithic section 3.1 body using FRAGMENTS start prefixes."""
    blocks = split_blocks(body)
    starts: list[int] = []
    for name, _, prefix in FRAGMENTS:
        hits = [idx for idx, blk in enumerate(blocks) if blk.startswith(prefix)]
        if len(hits) != 1:
            raise SplitError(
                f"{source}: fragment start for {name} ({prefix!r}) matched {len(hits)} blocks; expected 1"
            )
        starts.append(hits[0])
    if starts[0] != 0:
        raise SplitError(
            f"{source}: first fragment start matched block {starts[0]}, expected 0"
        )
    for idx in range(len(starts) - 1):
        if starts[idx] >= starts[idx + 1]:
            raise SplitError(
                f"{source}: fragment starts out of order at {FRAGMENTS[idx][0]} / {FRAGMENTS[idx + 1][0]}"
            )
    ends = [*starts[1:], len(blocks)]
    result: list[tuple[str, str, list[str]]] = []
    for (name, title, _), start, end in zip(FRAGMENTS, starts, ends):
        result.append((name, fragment_heading(title), blocks[start:end]))
    return result


def plan_worktree(
    root: Path,
) -> tuple[dict[str, str], dict[str, str], str, int]:
    """Return (writes, final_fragments, spec_other_text, toml_rewrites)."""
    spec_path = root / SPEC_REL
    if not spec_path.is_file():
        raise SplitError(f"{SPEC_REL}: file not found")
    spec_text = spec_path.read_text(encoding="utf-8")
    pre, body, post = split_spec_sections(spec_text, SPEC_REL)
    writes: dict[str, str] = {}
    existing = read_tree_fragments(root, None)
    final_fragments: dict[str, str] = {}

    if not is_index_body(body):
        # Fresh split of monolithic section 3.1.
        sliced = slice_fresh_fragments(body, SPEC_REL)
        raw_frags = {name: render_fragment(heading, blocks) for name, heading, blocks in sliced}
        headings = heading_targets(pre, post, raw_frags)
        for name, heading, blocks in sliced:
            rewritten_blocks = [
                rewrite_fragment_links(blk, root, name, headings) for blk in blocks
            ]
            content = render_fragment(heading, rewritten_blocks)
            rel = f"{DIR_REL}/{name}"
            if name in existing and existing[name] != content:
                raise SplitError(f"collision on {rel}: file already exists with different content")
            writes[rel] = content
            final_fragments[name] = content
        index_body = render_index([(name, heading) for name, heading, _ in sliced])
        new_spec = render_spec(pre, index_body, post)
        if new_spec != spec_text:
            writes[SPEC_REL] = new_spec
    else:
        if not existing:
            raise SplitError(f"{SPEC_REL}: index present but no fragments found under {DIR_REL}/")
        headings = heading_targets(pre, post, existing)
        for name, text in sorted(existing.items()):
            heading, blocks = parse_fragment(text, f"{DIR_REL}/{name}")
            rewritten_blocks = [
                rewrite_fragment_links(blk, root, name, headings) for blk in blocks
            ]
            updated = render_fragment(heading, rewritten_blocks)
            if updated != text:
                writes[f"{DIR_REL}/{name}"] = updated
            final_fragments[name] = updated

    spec_other_text = pre + "\n\n" + post
    toml_rewrites = 0
    toml_path = root / TOML_REL
    if toml_path.is_file():
        toml_text = toml_path.read_text(encoding="utf-8")
        new_toml, toml_rewrites = rewrite_toml_anchors(toml_text, spec_other_text, final_fragments)
        if new_toml != toml_text:
            writes[TOML_REL] = new_toml
    return writes, final_fragments, spec_other_text, toml_rewrites


def plan_merge_reconcile(
    root: Path,
    stages: dict[int, str],
) -> tuple[dict[str, str], dict[str, str], str, int]:
    """Reconcile :1:/:2:/:3: stages for SPEC_REL using paragraph-delta matching."""
    if 1 not in stages or 2 not in stages or 3 not in stages:
        raise SplitError(
            f"{SPEC_REL}: conflicted merge missing one or more stages (have {sorted(stages)})"
        )
    base_pre, base_body, base_post = split_spec_sections(stages[1], f":1:{SPEC_REL}")
    pre2, body2, post2 = split_spec_sections(stages[2], f":2:{SPEC_REL}")
    pre3, body3, post3 = split_spec_sections(stages[3], f":3:{SPEC_REL}")

    idx2 = is_index_body(body2)
    idx3 = is_index_body(body3)
    if not idx2 and idx3:
        mono_pre, mono_body, mono_post = pre2, body2, post2
        idx_pre, idx_body, idx_post = pre3, body3, post3
        index_ref = "MERGE_HEAD"
        merged_pre = merge_text_3way(base_pre, mono_pre, idx_pre, "before §3.1")
        merged_post = merge_text_3way(base_post, mono_post, idx_post, "after §3.1")
    elif idx2 and not idx3:
        mono_pre, mono_body, mono_post = pre3, body3, post3
        idx_pre, idx_body, idx_post = pre2, body2, post2
        index_ref = "HEAD"
        merged_pre = merge_text_3way(base_pre, idx_pre, mono_pre, "before §3.1")
        merged_post = merge_text_3way(base_post, idx_post, mono_post, "after §3.1")
    else:
        raise SplitError(
            f"{SPEC_REL}: expected one monolithic side and one split index side"
        )

    if git(root, "rev-parse", "--verify", "--quiet", f"{index_ref}^{{commit}}").returncode == 0:
        split_frags = read_tree_fragments(root, index_ref)
    else:
        split_frags = read_tree_fragments(root, None)
    if not split_frags:
        raise SplitError(f"{SPEC_REL}: split side has no fragments under {DIR_REL}/")

    frag_headings: dict[str, str] = {}
    frag_blocks: dict[str, list[str]] = {}
    flat_blocks: list[str] = []
    flat_owners: list[tuple[str, int]] = []
    for name in sorted(split_frags):
        heading, blocks = parse_fragment(split_frags[name], f"{DIR_REL}/{name}")
        frag_headings[name] = heading
        frag_blocks[name] = list(blocks)
        for pos, blk in enumerate(blocks):
            flat_blocks.append(blk)
            flat_owners.append((name, pos))

    # Build heading index including both base/mono headings and split fragments
    # so moved local anchors resolve accurately when rewriting base/mono blocks.
    raw_base_headings = heading_targets(merged_pre, merged_post, split_frags)
    base_blocks = split_blocks(base_body)
    mono_blocks = split_blocks(mono_body)

    # First align base blocks (rewritten per candidate fragment's link depth) against
    # flat_blocks using a depth-normalized view so links rewritten during the split match.
    def rewrite_for_match(blk: str, frag_name: str) -> str:
        return rewrite_fragment_links(blk, root, frag_name, raw_base_headings)

    norm_base = [rewrite_for_match(blk, "") for blk in base_blocks]
    norm_flat = [
        re.sub(r"\]\([^)#]+\.md#", "](#", blk) if "#" in blk else blk
        for blk in flat_blocks
    ]
    norm_base_for_align = [
        re.sub(r"\]\([^)#]+\.md#", "](#", blk) if "#" in blk else blk
        for blk in norm_base
    ]

    matcher = difflib.SequenceMatcher(a=norm_base_for_align, b=norm_flat, autojunk=False)
    base_owner: list[tuple[str, int] | None] = [None] * len(base_blocks)
    for tag, i1, i2, j1, j2 in matcher.get_opcodes():
        if tag == "equal":
            for offset in range(i2 - i1):
                base_owner[i1 + offset] = flat_owners[j1 + offset]

    delta_matcher = difflib.SequenceMatcher(a=base_blocks, b=mono_blocks, autojunk=False)
    planned_edits: dict[str, list[tuple[int, int, list[str]]]] = {name: [] for name in frag_blocks}
    errors: list[str] = []

    def preview(blk: str) -> str:
        return blk.split("\n", 1)[0][:72]

    for tag, i1, i2, j1, j2 in delta_matcher.get_opcodes():
        if tag == "equal":
            continue
        if tag == "insert":
            prev_own = base_owner[i1 - 1] if i1 > 0 else None
            next_own = base_owner[i1] if i1 < len(base_blocks) else None
            if i1 > 0 and i1 < len(base_blocks):
                if prev_own is None or next_own is None:
                    errors.append(
                        f"{SPEC_REL}: cannot place insertion near modified/missing boundary "
                        f"({preview(mono_blocks[j1])!r})"
                    )
                    continue
                if prev_own[0] != next_own[0]:
                    errors.append(
                        f"{SPEC_REL}: ambiguous cross-family boundary insertion between "
                        f"{DIR_REL}/{prev_own[0]} and {DIR_REL}/{next_own[0]}: "
                        f"{preview(mono_blocks[j1])!r}"
                    )
                    continue
                if next_own[1] != prev_own[1] + 1:
                    errors.append(
                        f"{SPEC_REL}: insertion boundary inside {DIR_REL}/{prev_own[0]} "
                        f"was already modified by the split side: {preview(mono_blocks[j1])!r}"
                    )
                    continue
                target_frag = prev_own[0]
                insert_pos = next_own[1]
            elif i1 == 0:
                if next_own is None or next_own[1] != 0:
                    errors.append(
                        f"{SPEC_REL}: cannot place insertion before first section 3.1 paragraph: "
                        f"{preview(mono_blocks[j1])!r}"
                    )
                    continue
                target_frag = next_own[0]
                insert_pos = 0
            else:
                if prev_own is None or prev_own[1] != len(frag_blocks[prev_own[0]]) - 1:
                    errors.append(
                        f"{SPEC_REL}: cannot place insertion after last section 3.1 paragraph: "
                        f"{preview(mono_blocks[j1])!r}"
                    )
                    continue
                target_frag = prev_own[0]
                insert_pos = len(frag_blocks[target_frag])
            rewritten_new = [
                rewrite_fragment_links(blk, root, target_frag, raw_base_headings)
                for blk in mono_blocks[j1:j2]
            ]
            planned_edits[target_frag].append((insert_pos, insert_pos, rewritten_new))
            continue

        # delete or replace
        owners = [base_owner[k] for k in range(i1, i2)]
        if any(own is None for own in owners):
            errors.append(
                f"{SPEC_REL}: {tag} conflicts with split-side edit or deletion: "
                f"{preview(base_blocks[i1])!r}"
            )
            continue
        assert all(own is not None for own in owners)
        typed_owners = [own for own in owners if own is not None]
        frag_names = {own[0] for own in typed_owners}
        if len(frag_names) != 1:
            errors.append(
                f"{SPEC_REL}: cross-family {tag} spans {sorted(frag_names)}: "
                f"{preview(base_blocks[i1])!r}"
            )
            continue
        target_frag = typed_owners[0][0]
        positions = [own[1] for own in typed_owners]
        expected_positions = list(range(positions[0], positions[0] + len(positions)))
        if positions != expected_positions:
            errors.append(
                f"{SPEC_REL}: non-contiguous {tag} inside {DIR_REL}/{target_frag}: "
                f"{preview(base_blocks[i1])!r}"
            )
            continue
        rewritten_new = [
            rewrite_fragment_links(blk, root, target_frag, raw_base_headings)
            for blk in mono_blocks[j1:j2]
        ]
        planned_edits[target_frag].append((positions[0], positions[-1] + 1, rewritten_new))

    if errors:
        raise SplitError("\n".join(errors))

    final_fragments: dict[str, str] = {}
    writes: dict[str, str] = {}
    for name in sorted(frag_blocks):
        blocks = list(frag_blocks[name])
        edits = sorted(planned_edits[name], key=lambda item: (item[0], item[1]), reverse=True)
        last_start: int | None = None
        for start, end, replacement in edits:
            if last_start is not None and end > last_start:
                raise SplitError(f"{SPEC_REL}: overlapping edits computed for {DIR_REL}/{name}")
            blocks[start:end] = replacement
            last_start = start
        content = render_fragment(frag_headings[name], blocks)
        final_fragments[name] = content
        if content != split_frags[name]:
            writes[f"{DIR_REL}/{name}"] = content

    # Refresh heading targets in case inserted paragraphs added or renamed headings.
    updated_headings = heading_targets(merged_pre, merged_post, final_fragments)
    if updated_headings != raw_base_headings:
        for name in sorted(final_fragments):
            heading, blocks = parse_fragment(final_fragments[name], f"{DIR_REL}/{name}")
            rewritten = render_fragment(
                heading,
                [rewrite_fragment_links(blk, root, name, updated_headings) for blk in blocks],
            )
            if rewritten != final_fragments[name]:
                final_fragments[name] = rewritten
                writes[f"{DIR_REL}/{name}"] = rewritten

    writes[SPEC_REL] = render_spec(merged_pre, idx_body, merged_post)

    spec_other_text = merged_pre + "\n\n" + merged_post
    toml_rewrites = 0
    toml_path = root / TOML_REL
    if toml_path.is_file():
        toml_text = toml_path.read_text(encoding="utf-8")
        new_toml, toml_rewrites = rewrite_toml_anchors(toml_text, spec_other_text, final_fragments)
        if new_toml != toml_text:
            writes[TOML_REL] = new_toml

    return writes, final_fragments, spec_other_text, toml_rewrites


def run(root: Path, *, check: bool = False) -> int:
    try:
        stages = merge_stage_blobs(root, SPEC_REL)
        if stages is not None:
            writes, final_fragments, _, toml_rewrites = plan_merge_reconcile(root, stages)
        else:
            writes, final_fragments, _, toml_rewrites = plan_worktree(root)
    except SplitError as error:
        print(str(error), file=sys.stderr)
        return 1

    effective_writes: dict[str, str] = {}
    for rel, content in sorted(writes.items()):
        path = root / rel
        if path.is_file() and path.read_text(encoding="utf-8") == content:
            continue
        effective_writes[rel] = content

    if not effective_writes:
        print(f"split-f3d-spec: ok ({len(final_fragments)} fragments)")
        return 0

    if check:
        for rel in sorted(effective_writes):
            print(f"would write {rel}")
        print(
            f"split-f3d-spec: {len(effective_writes)} write(s), "
            f"{toml_rewrites} layout anchor rewrite(s)",
            file=sys.stderr,
        )
        return 1

    for rel, content in effective_writes.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")

    print(
        f"split-f3d-spec: wrote {len(effective_writes)} file(s), "
        f"rewrote {toml_rewrites} layout anchor(s) ({len(final_fragments)} fragments)"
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
