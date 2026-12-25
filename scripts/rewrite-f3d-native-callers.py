#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Rewrite staying `cadmpeg-codec-f3d` callers to import `cadmpeg_f3d_native`.

Removes the temporary private bridge from `crates/cadmpeg-codec-f3d/src/lib.rs`
and rewrites every crate-root reference to `{bytes, ids, scoped, records,
history_records, native}` (via `crate::`, `self::` at crate root, or `super::`
chains that resolve to the crate root) across `crates/cadmpeg-codec-f3d/src/`,
including grouped `use` trees and doc-comment intra-doc links, while leaving
unrelated local modules untouched.

    scripts/rewrite-f3d-native-callers.py          # rewrite in place
    scripts/rewrite-f3d-native-callers.py --check  # exit 1 if edits remain

Run `cargo fmt -p cadmpeg-codec-f3d` after rewriting: split `use` statements
are emitted on single lines and left to rustfmt for wrapping.
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent
TARGET_SRC = Path("crates/cadmpeg-codec-f3d/src")
NEW_CRATE = "cadmpeg_f3d_native"
MOVED_MODULES = frozenset({"bytes", "ids", "scoped", "records", "history_records", "native"})

USE_START = re.compile(r"^([ \t]*)((?:pub(?:\([^)]*\))?[ \t]+)?use[ \t]+)", re.M)
MOD_OPEN = re.compile(r"\bmod[ \t]+([A-Za-z_]\w*)[ \t\n]*$")
QUALIFIED_ROOT_PATH = re.compile(
    r"(?<![\w$])(?<!::)((?:crate|self|super)(?:\s*::\s*super)*)\s*::\s*([A-Za-z_]\w*)\b"
)
DOC_LINK_SPAN = re.compile(r"`([^`\n]+)`")
DOC_CRATE_PATH = re.compile(
    r"(?<![\w$])(?<!::)crate::(bytes|ids|scoped|records|history_records|native)\b"
)
BRIDGE_RE = re.compile(
    r"(?m)^(?:[ \t]*// Temporary private bridge for WP-8 PR 1;[^\n]*\n"
    r"(?:[ \t]*//[^\n]*\n)*)?"
    r"[ \t]*use[ \t]+cadmpeg_f3d_native::\{[ \t]*([^};]+)[ \t]*\}[ \t]*;[ \t]*\n"
)


class UseTree:
    """A parsed `use` tree: a path prefix and either a leaf or a group."""

    def __init__(
        self,
        path: list[str],
        children: list[UseTree] | None,
        alias: str | None = None,
    ) -> None:
        self.path = path
        self.children = children
        self.alias = alias


def _tokens(text: str) -> list[str]:
    return re.findall(r"::|[{},;*]|\bas\b|[A-Za-z_$][\w$]*|\S", text)


def parse_use(body: str) -> UseTree:
    """Parse the tree of `use <body>;`, without the keyword and semicolon."""
    tokens = _tokens(body)
    if not tokens:
        raise ValueError(f"empty use tree: {body!r}")
    position = 0

    def tree() -> UseTree:
        nonlocal position
        path: list[str] = []
        if tokens[position] == "::":
            path.append("")
            position += 1
        while True:
            token = tokens[position]
            if token == "{":
                position += 1
                children: list[UseTree] = []
                while tokens[position] != "}":
                    children.append(tree())
                    if tokens[position] == ",":
                        position += 1
                position += 1
                return UseTree(path, children)
            path.append(token)
            position += 1
            if position < len(tokens) and tokens[position] == "::":
                position += 1
                continue
            alias = None
            if position < len(tokens) and tokens[position] == "as":
                alias = tokens[position + 1]
                position += 2
            return UseTree(path, None, alias)

    result = tree()
    if position != len(tokens):
        raise ValueError(f"unparsed use tree: {body!r}")
    return result


def leaves(tree: UseTree, prefix: tuple[str, ...] = ()) -> list[tuple[tuple[str, ...], str | None]]:
    """Return every leaf of `tree` as `(full_path, alias)`."""
    path = prefix + tuple(tree.path)
    if tree.children is None:
        return [(path, tree.alias)]
    found: list[tuple[tuple[str, ...], str | None]] = []
    for child in tree.children:
        found.extend(leaves(child, path))
    return found


def emit(paths: list[tuple[tuple[str, ...], str | None]]) -> str:
    """Format `paths` as one `use` body, sharing the longest prefixes."""

    def node(entries: list[tuple[tuple[str, ...], str | None]]) -> str:
        if len(entries) == 1:
            path, alias = entries[0]
            if path and path[-1] == "self" and len(path) > 1:
                path = path[:-1]
            text = "::".join(path)
            return f"{text} as {alias}" if alias else text
        heads: dict[str, list[tuple[tuple[str, ...], str | None]]] = {}
        ends: list[tuple[tuple[str, ...], str | None]] = []
        for path, alias in entries:
            if len(path) == 1:
                ends.append((path, alias))
            else:
                heads.setdefault(path[0], []).append((path[1:], alias))
        if len(heads) == 1 and not ends:
            (head, rest), = heads.items()
            return f"{head}::{node(rest)}"
        parts = [node([entry]) for entry in ends]
        for head, rest in heads.items():
            parts.append(f"{head}::{node(rest)}")
        parts = sorted(set(parts), key=lambda part: (part != "self", part))
        return "{" + ", ".join(parts) + "}"

    unique = sorted(set(paths))
    return node(unique)


def mask_comments_and_strings(source: str) -> str:
    """Replace comments, string literals, and char literals with spaces, keeping newlines."""
    out = list(source)
    n = len(source)
    i = 0

    def blank(start: int, end: int) -> None:
        for idx in range(start, min(end, n)):
            if out[idx] != "\n":
                out[idx] = " "

    def is_ident(ch: str) -> bool:
        return ch.isalnum() or ch == "_"

    while i < n:
        ch = source[i]
        # Raw strings: r#"..."#, br#"..."#, cr#"..."#
        if (i == 0 or not is_ident(source[i - 1])) and ch in ("r", "b", "c"):
            j = i
            if ch in ("b", "c"):
                j += 1
            if j < n and source[j] == "r":
                k = j + 1
                while k < n and source[k] == "#":
                    k += 1
                if k < n and source[k] == '"':
                    hashes = k - (j + 1)
                    end_marker = '"' + ("#" * hashes)
                    pos = source.find(end_marker, k + 1)
                    end = n if pos == -1 else pos + len(end_marker)
                    blank(i, end)
                    i = end
                    continue
        # Line comment
        if ch == "/" and i + 1 < n and source[i + 1] == "/":
            end = source.find("\n", i + 2)
            end = n if end == -1 else end
            blank(i, end)
            i = end
            continue
        # Nested block comment
        if ch == "/" and i + 1 < n and source[i + 1] == "*":
            depth = 1
            j = i + 2
            while j < n and depth > 0:
                if source[j] == "/" and j + 1 < n and source[j + 1] == "*":
                    depth += 1
                    j += 2
                elif source[j] == "*" and j + 1 < n and source[j + 1] == "/":
                    depth -= 1
                    j += 2
                else:
                    j += 1
            blank(i, j)
            i = j
            continue
        # Byte / C string literal
        if ch in ("b", "c") and i + 1 < n and source[i + 1] == '"' and (i == 0 or not is_ident(source[i - 1])):
            j = i + 2
            while j < n:
                if source[j] == "\\":
                    j += 2
                elif source[j] == '"':
                    j += 1
                    break
                else:
                    j += 1
            blank(i, j)
            i = j
            continue
        # Normal string literal
        if ch == '"':
            j = i + 1
            while j < n:
                if source[j] == "\\":
                    j += 2
                elif source[j] == '"':
                    j += 1
                    break
                else:
                    j += 1
            blank(i, j)
            i = j
            continue
        # Char literal (avoid lifetimes like `'a`)
        if ch == "'" and i + 1 < n:
            if source[i + 1] == "\\":
                j = i + 2
                while j < n and j < i + 10 and source[j] != "\n":
                    if source[j] == "'":
                        blank(i, j + 1)
                        i = j + 1
                        break
                    j += 1
                else:
                    i += 1
                continue
            if i + 2 < n and source[i + 2] == "'" and source[i + 1] != "\n":
                blank(i, i + 3)
                i = i + 3
                continue
        i += 1

    return "".join(out)


def blocks(masked: str) -> list[tuple[int, int, str | None]]:
    """Return every brace block as `(open, close, mod_name_or_none)` from masked source."""
    found: list[tuple[int, int, str | None]] = []
    stack: list[tuple[int, str | None]] = []
    for index, char in enumerate(masked):
        if char == "{":
            module = MOD_OPEN.search(masked[max(0, index - 80) : index])
            stack.append((index, module.group(1) if module else None))
        elif char == "}" and stack:
            start, module = stack.pop()
            found.append((start, index, module))
    return found


def _statement_end(masked: str, start: int) -> int:
    depth = 0
    for index in range(start, len(masked)):
        char = masked[index]
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
        elif char == ";" and depth == 0:
            return index
    raise ValueError("unterminated use statement")


def _preceding_attrs(text: str, start: int) -> list[str]:
    """Return contiguous attribute lines immediately preceding `start`."""
    prefix = text[:start]
    lines = prefix.splitlines()
    attrs: list[str] = []
    for line in reversed(lines):
        stripped = line.strip()
        if stripped.startswith("#[") and stripped.endswith("]"):
            attrs.append(line)
        else:
            break
    attrs.reverse()
    return attrs


def module_of(relative: Path) -> tuple[str, ...]:
    """Return the module path of `relative` (relative to `crates/cadmpeg-codec-f3d/src/`)."""
    parts = list(relative.parts)
    parts[-1] = parts[-1].removesuffix(".rs")
    if parts[-1] in ("lib", "mod"):
        parts.pop()
    return tuple(parts)


def resolve_root_relative(parts: tuple[str, ...], here: tuple[str, ...]) -> tuple[str, ...] | None:
    """Resolve `parts` to a crate-root path, or return None if it stays local."""
    if not parts:
        return None
    head = parts[0]
    if head == "crate":
        return parts[1:]
    if head == "self":
        return parts[1:] if not here else None
    if head == "super":
        supers = 0
        while supers < len(parts) and parts[supers] == "super":
            supers += 1
        if supers == len(here):
            return parts[supers:]
        return None
    return None


def remove_bridge(text: str) -> str:
    """Remove the temporary private `cadmpeg_f3d_native` bridge from `lib.rs`."""
    def repl(match: re.Match[str]) -> str:
        items = {part.strip() for part in match.group(1).split(",") if part.strip()}
        if items != MOVED_MODULES:
            return match.group(0)
        return ""

    updated = BRIDGE_RE.sub(repl, text)
    if updated != text:
        updated = re.sub(r"\n{3,}", "\n\n", updated)
    return updated


def _rewrite_use_statements(text: str, module: tuple[str, ...]) -> str:
    masked = mask_comments_and_strings(text)
    spans = blocks(masked)
    statements = []
    for match in USE_START.finditer(masked):
        body_start = match.end()
        try:
            end = _statement_end(masked, body_start)
        except ValueError:
            continue
        body = text[body_start:end]
        try:
            tree = parse_use(body)
        except (ValueError, IndexError):
            continue
        enclosing = [span for span in spans if span[0] < match.start() < span[1]]
        scope_key = max((span[0] for span in enclosing), default=-1)
        here = module + tuple(span[2] for span in sorted(enclosing) if span[2])
        attrs = _preceding_attrs(text, match.start())
        statements.append((match.start(), end + 1, match.group(1), match.group(2), tree, scope_key, here, attrs))

    seen: dict[tuple[int, str], set[tuple[tuple[str, ...], str | None]]] = {}
    pieces: list[str] = []
    last = 0
    for start, end, indent, keyword, tree, scope_key, here, attrs in statements:
        entries = leaves(tree)
        changed = False
        rewritten: list[tuple[tuple[str, ...], str | None]] = []
        moved_leaves: list[tuple[tuple[str, ...], str | None]] = []
        kept_orig_leaves: list[tuple[tuple[str, ...], str | None]] = []
        for path, alias in entries:
            if not path or path[0] == "":
                rewritten.append((path, alias))
                kept_orig_leaves.append((path, alias))
                continue
            resolved = resolve_root_relative(path, here)
            if resolved and resolved[0] in MOVED_MODULES:
                target = (NEW_CRATE, *resolved)
                changed = True
                rewritten.append((target, alias))
                moved_leaves.append((target, alias))
            else:
                rewritten.append((path, alias))
                kept_orig_leaves.append((path, alias))

        dedup_allowed = not attrs
        scope_seen = seen.setdefault((scope_key, keyword), set())
        if not changed:
            if dedup_allowed:
                scope_seen.update(entries)
            continue

        deduped_moved = []
        for entry in moved_leaves:
            if dedup_allowed and entry in scope_seen and entry not in entries:
                continue
            if dedup_allowed:
                scope_seen.add(entry)
            deduped_moved.append(entry)
        deduped_orig = []
        for entry in kept_orig_leaves:
            if dedup_allowed and entry in scope_seen and entry not in entries:
                continue
            if dedup_allowed:
                scope_seen.add(entry)
            deduped_orig.append(entry)

        groups = [group for group in (deduped_moved, deduped_orig) if group]
        attr_prefix = "".join(f"{line}\n" for line in attrs) if len(groups) > 1 and attrs else ""
        rendered_lines = []
        for idx, group in enumerate(groups):
            prefix = attr_prefix if idx > 0 else ""
            rendered_lines.append(f"{prefix}{indent}{keyword}{emit(group)};")
        pieces.append(text[last:start])
        pieces.append("\n".join(rendered_lines))
        last = end
        if not groups and text.startswith("\n", last):
            last += 1
    pieces.append(text[last:])
    return "".join(pieces)


def _rewrite_qualified_paths(text: str, module: tuple[str, ...]) -> str:
    masked = mask_comments_and_strings(text)
    spans = blocks(masked)
    use_ranges: list[tuple[int, int]] = []
    for match in USE_START.finditer(masked):
        try:
            end = _statement_end(masked, match.end())
        except ValueError:
            continue
        use_ranges.append((match.start(), end + 1))

    def in_use(pos: int) -> bool:
        return any(s <= pos < e for s, e in use_ranges)

    pieces: list[str] = []
    last = 0
    for match in QUALIFIED_ROOT_PATH.finditer(masked):
        if in_use(match.start()):
            continue
        prefix_raw = match.group(1)
        head_mod = match.group(2)
        if head_mod not in MOVED_MODULES:
            continue
        enclosing = [span for span in spans if span[0] < match.start() < span[1]]
        here = module + tuple(span[2] for span in sorted(enclosing) if span[2])
        prefix_parts = tuple(part.strip() for part in prefix_raw.split("::"))
        resolved = resolve_root_relative((*prefix_parts, head_mod), here)
        if resolved and resolved[0] in MOVED_MODULES:
            pieces.append(text[last : match.start()])
            pieces.append(f"{NEW_CRATE}::{head_mod}")
            last = match.end()
    pieces.append(text[last:])
    return "".join(pieces)


def _rewrite_doc_links(text: str) -> str:
    lines = text.splitlines(keepends=True)
    changed = False
    for idx, line in enumerate(lines):
        stripped = line.lstrip()
        is_doc = (
            (stripped.startswith("///") and not stripped.startswith("////"))
            or stripped.startswith("//!")
        )
        if not is_doc or "crate::" not in line:
            continue

        def replace_span(span: re.Match[str]) -> str:
            inner = span.group(1)
            return "`" + DOC_CRATE_PATH.sub(rf"{NEW_CRATE}::\1", inner) + "`"

        updated = DOC_LINK_SPAN.sub(replace_span, line)
        if updated != line:
            lines[idx] = updated
            changed = True
    return "".join(lines) if changed else text


def rewrite(text: str, module: tuple[str, ...], *, is_lib_rs: bool = False) -> str:
    """Rewrite `text` for a file at `module` inside `cadmpeg-codec-f3d`."""
    if is_lib_rs:
        text = remove_bridge(text)
    text = _rewrite_use_statements(text, module)
    text = _rewrite_qualified_paths(text, module)
    text = _rewrite_doc_links(text)
    return text


def sources(src_root: Path) -> list[Path]:
    """Return sorted `.rs` files under `src_root`."""
    found: list[Path] = []
    if not src_root.is_dir():
        return found
    for directory, dirs, files in os.walk(src_root):
        dirs[:] = sorted(d for d in dirs if d != "target" and not d.startswith("."))
        found.extend(Path(directory) / name for name in files if name.endswith(".rs"))
    return sorted(found)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true", help="list files that would change and exit 1")
    parser.add_argument("--root", type=Path, default=ROOT, help="repository root")
    args = parser.parse_args(argv)

    src_root = args.root / TARGET_SRC
    changed: list[Path] = []
    for path in sources(src_root):
        relative = path.relative_to(src_root)
        text = path.read_text(encoding="utf-8")
        updated = rewrite(text, module_of(relative), is_lib_rs=(relative == Path("lib.rs")))
        if updated != text:
            changed.append(path.relative_to(args.root))
            if not args.check:
                path.write_text(updated, encoding="utf-8")

    for rel in changed:
        print(rel.as_posix())
    return 1 if args.check and changed else 0


if __name__ == "__main__":
    raise SystemExit(main())
