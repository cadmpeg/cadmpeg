#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Name the value types of the earlier design model by their new homes.

CADIR v11 deletes the `features`, `sketches` and `spreadsheets` modules of
`cadmpeg-ir`. The value types that outlive them (ids, finite points and
vectors, selections, spreadsheet cells, ...) move to the module of their
readers. This script rewrites every path that names a moved type, in `use`
trees and in qualified paths, across the Rust sources of the repository. It
is idempotent: run it again on any later tree, for example on each side of a
merge, and it rewrites only what still names an old path.

    scripts/move-design-value-types.py            # rewrite in place
    scripts/move-design-value-types.py --check    # list the files it would change
    scripts/move-design-value-types.py --census   # count old paths still named

Run `cargo fmt --all` after a rewrite: the script re-emits each `use` tree it
changes in one line and leaves the layout to rustfmt.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
IR_CRATE = "cadmpeg_ir"
IR_SOURCES = Path("crates/cadmpeg-ir")
OLD_MODULES = ("features", "sketches", "spreadsheets")

# Each moved item, keyed by every path of the old modules that names it, with
# the path of its new home. Paths are relative to the crate root of
# `cadmpeg-ir`.
_IDS = "design::ids"
_UNITS = "units"
_SHEET = "design::spreadsheet"
MOVES: dict[str, str] = {}


def _move(new_module: str, item: str, *old_modules: str) -> None:
    for old in old_modules:
        MOVES[f"{old}::{item}"] = f"{new_module}::{item}"


for _id in ("FeatureId", "ParameterId", "ConfigurationId"):
    _move(_IDS, _id, "features")
for _id in ("SketchId", "SketchEntityId", "SketchConstraintId", "SpatialSketchId",
            "SpatialSketchEntityId", "SpatialSketchConstraintId"):
    _move(_IDS, _id, "sketches")
_move(_IDS, "SpreadsheetId", "spreadsheets")
for _item in ("FinitePoint3", "FiniteVector3", "FeatureDirection3", "FeatureRigidPlacement",
              "FeatureUnitPlaneFrame", "FeatureCoordinateFrame", "FeatureImageBounds",
              "FeatureDatumPlaneFrame", "FeatureSupportPlaneFrame"):
    _move(_UNITS, _item, "features::geometry", "features")
for _item in ("SpreadsheetCell", "CellAddress", "SpreadsheetDimension", "SpreadsheetRange",
              "SpreadsheetDimensionWire", "check_layout", "column_widths", "row_heights",
              "serialization"):
    _move(_SHEET, _item, "spreadsheets")
_move("design::selection", "NativeSelections", "features::selections", "features")
for _item in ("NonEmptyMembers", "DistinctMembers", "BodySelectionError"):
    _move("members", _item, "features::selections", "features")
_move("members", "FeatureCollectionError", "features")
_move("geometry::analytic", "OrderedMajorRadius", "sketches")

# The crate root re-exported some of the moved items; callers name their
# owning module instead.
for _item in ("FeatureId", "ParameterId", "ConfigurationId", "SketchId", "SketchEntityId",
              "SketchConstraintId", "SpatialSketchId", "SpatialSketchEntityId"):
    MOVES[_item] = f"{_IDS}::{_item}"
for _item in ("CellAddress", "SpreadsheetCell", "SpreadsheetDimension", "SpreadsheetId",
              "SpreadsheetRange"):
    MOVES[_item] = MOVES[f"spreadsheets::{_item}"]

# Value types with one codec left as reader move into that codec. Keyed by
# the codec's crate directory; each new path is relative to that crate.
LOCAL_MOVES: dict[str, dict[str, str]] = {
    "cadmpeg-codec-sldprt": {"features::PrincipalPlane": "classification::PrincipalPlane"},
    "cadmpeg-codec-freecad": {"sketches::SketchLocus": "design::sketch_curve::SketchLocus"},
    "cadmpeg-codec-f3d": {
        "features::evaluation::HistoricalEdgeCarrier": "history_records::HistoricalEdgeCarrier",
        "features::evaluation::HistoricalEdgeCurve": "history_records::HistoricalEdgeCurve",
        "features::evaluation::HistoricalFaceSurface": "history_records::HistoricalFaceSurface",
        "features::form": "design::feature_project::form_cages::construction",
        "features::operation_settings::BooleanKind": "records::feature::combine::BooleanKind",
        "features::selections::FaceSelection": "design::face_resolve::FaceSelection",
        "features::sheet_metal_forms::SheetMetalHemBendPosition":
            "records::feature::sheet_metal::SheetMetalHemBendPosition",
        "features::surface_inputs::SurfaceExtension": "records::feature::surface_ops::SurfaceExtension",
        "sketches::TextPlacement": "records::sketch_geometry::TextPlacement",
    },
}

USE_START = re.compile(r"^([ \t]*)((?:pub(?:\([^)]*\))?[ \t]+)?use[ \t]+)", re.M)
QUALIFIED = re.compile(
    r"(?<![\w:])(\$crate|::cadmpeg_ir|cadmpeg_ir|crate)::((?:[a-z_][a-z0-9_]*::)*)([A-Za-z_]\w*)\b"
)


class UseTree:
    """A parsed `use` tree: a path prefix and either a leaf or a group."""

    def __init__(self, path: list[str], children: list[UseTree] | None,
                 alias: str | None = None) -> None:
        self.path = path
        self.children = children
        self.alias = alias


def _tokens(text: str) -> list[str]:
    return re.findall(r"::|[{},;*]|\bas\b|[A-Za-z_$][\w$]*|\S", text)


def parse_use(body: str) -> UseTree:
    """Parses the tree of `use <body>;`, without the keyword and `;`."""
    tokens = _tokens(body)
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
                children = []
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
    """Every leaf of `tree` as (full path, alias)."""
    path = prefix + tuple(tree.path)
    if tree.children is None:
        return [(path, tree.alias)]
    found = []
    for child in tree.children:
        found.extend(leaves(child, path))
    return found


def emit(paths: list[tuple[tuple[str, ...], str | None]]) -> str:
    """One `use` body that imports `paths`, sharing the longest prefixes."""

    def node(entries: list[tuple[tuple[str, ...], str | None]]) -> str:
        if len(entries) == 1:
            path, alias = entries[0]
            if path and path[-1] == "self" and len(path) > 1:
                path = path[:-1]
            text = "::".join(path)
            return f"{text} as {alias}" if alias else text
        heads: dict[str, list[tuple[tuple[str, ...], str | None]]] = {}
        ends = []
        for path, alias in entries:
            if len(path) == 1:
                ends.append((path, alias))
            else:
                heads.setdefault(path[0], []).append((path[1:], alias))
        if len(heads) == 1 and not ends:
            (head, rest), = heads.items()
            inner = node(rest)
            return f"{head}::{inner}"
        parts = [node([entry]) for entry in ends]
        for head, rest in heads.items():
            inner = node(rest)
            parts.append(f"{head}::{inner}")
        parts = sorted(set(parts), key=lambda part: (part != "self", part))
        return "{" + ", ".join(parts) + "}"

    unique = sorted(set(paths))
    return node(unique)


def moved(path: tuple[str, ...], root: str,
          local: dict[str, str] | None = None) -> tuple[str, ...] | None:
    """The new path of `path`, where it names a moved item from `root`.

    An item that `local` moves into the reading crate gets a path from `crate`.
    """
    if not path or path[0] != root:
        return None
    key = "::".join(path[1:])
    for table, base in ((MOVES, root), (local or {}, "crate")):
        for old, new in table.items():
            if key == old:
                return (base, *new.split("::"))
            if key.startswith(old + "::"):
                return (base, *new.split("::"), *key[len(old) + 2:].split("::"))
    return None


def roots_for(relative: Path) -> tuple[str, ...]:
    """The path roots that name the IR crate in `relative`."""
    if relative.parts[:2] == IR_SOURCES.parts:
        return ("crate", "$crate", IR_CRATE)
    return (IR_CRATE, "::" + IR_CRATE)


def module_of(relative: Path) -> tuple[str, ...] | None:
    """The module path of a crate's library source file, from `crate`."""
    if relative.parts[:1] != ("crates",) or relative.parts[2:3] != ("src",) \
            or "bin" in relative.parts[3:4]:
        return None
    parts = list(relative.parts[3:])
    parts[-1] = parts[-1].removesuffix(".rs")
    if parts[-1] in ("lib", "main", "mod"):
        parts.pop()
    return ("crate", *parts)


def local_for(relative: Path) -> dict[str, str]:
    """The moves into the crate of `relative`."""
    return LOCAL_MOVES.get(relative.parts[1] if len(relative.parts) > 1 else "", {})


MOD_OPEN = re.compile(r"\bmod[ \t]+([A-Za-z_]\w*)[ \t\n]*$")


def blocks(text: str) -> list[tuple[int, int, str | None]]:
    """Every brace block of `text` as (open, close, module name if it opens `mod`).

    Comments, strings and character literals do not open or close a block.
    """
    found = []
    stack: list[tuple[int, str | None]] = []
    index = 0
    length = len(text)
    while index < length:
        char = text[index]
        if text.startswith("//", index):
            end = text.find("\n", index)
            index = length if end < 0 else end
            continue
        if text.startswith("/*", index):
            depth = 0
            while index < length:
                if text.startswith("/*", index):
                    depth += 1
                    index += 2
                elif text.startswith("*/", index):
                    depth -= 1
                    index += 2
                    if depth == 0:
                        break
                else:
                    index += 1
            continue
        raw = re.match(r'b?r(#*)"', text[index:index + 260])
        if raw and (index == 0 or not (text[index - 1].isalnum() or text[index - 1] == "_")):
            close = '"' + raw.group(1)
            end = text.find(close, index + raw.end())
            index = length if end < 0 else end + len(close)
            continue
        if char == '"':
            index += 1
            while index < length and text[index] != '"':
                index += 2 if text[index] == "\\" else 1
            index += 1
            continue
        if char == "'":
            if text.startswith("\\", index + 1):
                end = text.find("'", index + 2)
                index = length if end < 0 else end + 1
                continue
            if index + 2 < length and text[index + 2] == "'":
                index += 3
                continue
            index += 1
            continue
        if char == "{":
            module = MOD_OPEN.search(text[max(0, index - 80):index])
            stack.append((index, module.group(1) if module else None))
        elif char == "}" and stack:
            start, module = stack.pop()
            found.append((start, index, module))
        index += 1
    return found


def _statement_end(text: str, start: int) -> int:
    depth = 0
    for index in range(start, len(text)):
        char = text[index]
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
        elif char == ";" and depth == 0:
            return index
    raise ValueError("unterminated use statement")


def rewrite(text: str, roots: tuple[str, ...], module: tuple[str, ...] | None = None,
            local: dict[str, str] | None = None) -> str:
    """`text` with every old path of a moved item renamed.

    `module` is the module path of the file; it resolves `self` and `super`
    and drops an import of an item that moved into the importing module.
    `local` holds the moves into the file's own crate.
    """
    spans = blocks(text)
    pieces = []
    last = 0
    statements = []
    for match in USE_START.finditer(text):
        body_start = match.end()
        end = _statement_end(text, body_start)
        body = text[body_start:end]
        try:
            tree = parse_use(body)
        except (ValueError, IndexError):
            continue
        enclosing = [span for span in spans if span[0] < match.start() < span[1]]
        scope = max((span[0] for span in enclosing), default=-1)
        here = None
        if module is not None:
            here = module + tuple(span[2] for span in sorted(enclosing) if span[2])
        statements.append((match.start(), end + 1, match.group(1), match.group(2), tree, scope, here))
    seen: dict[tuple[int, str], set[tuple[tuple[str, ...], str | None]]] = {}
    for start, end, indent, keyword, tree, scope_key, here in statements:
        entries = leaves(tree)
        changed = False
        rewritten = []
        for path, alias in entries:
            full = path[1:] if path and path[0] == "" else path
            absolute = full
            if here is not None and full and full[0] in ("self", "super"):
                base = list(here)
                rest = list(full)
                if rest[0] == "self":
                    rest.pop(0)
                while rest and rest[0] == "super" and len(base) > 1:
                    rest.pop(0)
                    base.pop()
                absolute = (*base, *rest)
            elif here is not None and full and full[0] not in roots and "crate" in roots:
                child = (*here, *full)
                if moved(child, "crate"):
                    absolute = child
            target = None
            for candidate in roots:
                target = moved(absolute, candidate.lstrip(":"), local)
                if target:
                    break
            if target:
                changed = True
                if here is not None and target[:-1] == here and alias in (None, target[-1]) \
                        and not keyword.startswith("pub"):
                    continue
                if path and path[0] == "" and target[0] != "crate":
                    target = ("", *target)
                rewritten.append((target, alias))
            else:
                rewritten.append((path, alias))
        scope = seen.setdefault((scope_key, keyword), set())
        kept = []
        for entry in rewritten:
            if entry in scope and entry not in entries:
                changed = True
                continue
            scope.add(entry)
            kept.append(entry)
        if not changed:
            continue
        pieces.append(text[last:start])
        groups: dict[str, list[tuple[tuple[str, ...], str | None]]] = {}
        for entry in kept:
            groups.setdefault(entry[0][0] if entry[0] else "", []).append(entry)
        pieces.append("\n".join(f"{indent}{keyword}{emit(group)};" for group in groups.values()))
        last = end
        if not kept and text.startswith("\n", last):
            last += 1
    pieces.append(text[last:])
    text = "".join(pieces)

    def qualified(match: re.Match[str]) -> str:
        root, modules, item = match.group(1), match.group(2), match.group(3)
        bare = root.lstrip(":")
        if root not in roots and bare not in roots:
            return match.group(0)
        path = (bare, *[part for part in modules.split("::") if part], item)
        target = moved(path, bare, local)
        if not target:
            return match.group(0)
        if target[0] == "crate" and bare != "crate":
            return "::".join(target)
        return "::".join((root, *target[1:]))

    return QUALIFIED.sub(qualified, text)


def census(text: str, roots: tuple[str, ...]) -> Counter[str]:
    """The old-module paths `text` names, by path."""
    found: Counter[str] = Counter()
    statements = []
    for match in USE_START.finditer(text):
        end = _statement_end(text, match.end())
        statements.append((match.start(), end))
        body = text[match.end():end]
        try:
            tree = parse_use(body)
        except (ValueError, IndexError):
            continue
        for path, _alias in leaves(tree):
            full = path[1:] if path and path[0] == "" else path
            if len(full) > 1 and full[0] in {root.lstrip(":") for root in roots} \
                    and full[1] in OLD_MODULES:
                found["::".join(full[1:])] += 1
    for match in QUALIFIED.finditer(text):
        if match.group(1).lstrip(":") not in {root.lstrip(":") for root in roots}:
            continue
        if any(start <= match.start() < end for start, end in statements):
            continue
        modules = [part for part in match.group(2).split("::") if part]
        if modules and modules[0] in OLD_MODULES:
            found["::".join((*modules, match.group(3)))] += 1
    return found


def sources(root: Path) -> list[Path]:
    """Rust sources under root, excluding build and hidden directories."""
    found = []
    for directory, dirs, files in os.walk(root):
        dirs[:] = sorted(d for d in dirs if d != "target" and not d.startswith("."))
        found.extend(Path(directory) / name for name in files if name.endswith(".rs"))
    return sorted(found)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="list the files a rewrite changes")
    mode.add_argument("--census", action="store_true", help="count old paths still named")
    parser.add_argument("--root", type=Path, default=ROOT, help="repository root")
    args = parser.parse_args(argv)
    changed = []
    counts: Counter[str] = Counter()
    for path in sources(args.root):
        relative = path.relative_to(args.root)
        roots = roots_for(relative)
        text = path.read_text()
        if args.census:
            crate = relative.parts[1] if len(relative.parts) > 1 else ""
            for name, count in census(text, roots).items():
                counts[f"{crate}\t{name}"] += count
            continue
        updated = rewrite(text, roots, module_of(relative), local_for(relative))
        if updated != text:
            changed.append(relative)
            if not args.check:
                path.write_text(updated)
    if args.census:
        for key, count in sorted(counts.items(), key=lambda item: (item[0].split("\t")[0], -item[1])):
            print(f"{count}\t{key}")
        return 0
    for relative in changed:
        print(relative)
    return 1 if args.check and changed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
