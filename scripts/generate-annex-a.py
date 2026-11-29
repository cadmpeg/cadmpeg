#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Generate the CADIR v11 annexes from the JSON Schemas.

§2.7 of the specification: "The types this document names and does not state
here or in its parts are listed in Annex A." This script computes that list and
writes each type's JSON Schema into its annex.

A type is *stated* when a Rust sketch of the specification declares it
(``struct``, ``enum``, ``type``, or ``trait``). A type is *named* when a sketch
uses it in a type position: a field's type, a variant's payload, a generic
argument, or an alias's target. The annex holds every named type that is not
stated, except the id types (§2.7 states them as newtypes over a string) and the
types the specification defines in a sentence (``PROSE``), and with them every
type their schemas reference that is not stated either. A named type that is
neither stated, nor in ``PROSE``, nor in the schema is an error: the
specification names a type nothing defines.

The schema is ``crates/cadmpeg-ir/schema/cadir.schema.json``, the committed
output of ``cadmpeg_ir::cadir_json_schema()``. ``--schema FILE`` reads it from
another file.

Annex B states the sidecar's types: ``SourceFidelity`` and every type its
schema reaches in ``crates/cadmpeg-ir/schema/decode-sidecar.schema.json`` that
is neither stated, nor in ``PROSE``, nor an id type, nor in Annex A. A type in
both annexes' reach has one schema in both files, else the script fails.

Usage:
    scripts/generate-annex-a.py [--schema FILE] --write   rewrite the annex
    scripts/generate-annex-a.py [--schema FILE] [--check] compare, print a diff

Exit codes: 0 the annex matches the schema, 1 it does not (``--check``), 2 the
specification or the schema does not have the expected shape.
"""

from __future__ import annotations

import argparse
import difflib
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPEC = ROOT / "docs" / "cadir-v11.md"
ANNEX_A = ROOT / "docs" / "cadir-v11-annex-a.md"
ANNEX_B = ROOT / "docs" / "cadir-v11-annex-b.md"
A_HEAD = "## Annex A. Record types stated by schema\n\nEach type below is given by the JSON Schema of its wire form, generated from the reference implementation when this document was released and frozen with it; a change to it is a change of wire (§3.6). The declared order of a type below (§2.5, Order) is the order in which the reference implementation declares the fields and variants of its wire form. An object's `properties` and its `required` list, and a `oneOf`'s variants, are listed in that order. Each type's description states every condition a reader enforces on its values (§2.8). §5.6 states the evaluation of the analytic, NURBS, polyline, and placed carriers. A procedural definition is stated by its fields: this document states no evaluation for it beyond the solved carrier its record caches (D23)."
B_HEAD = '## Annex B. Sidecar types stated by schema\n\nEach type below is given by the JSON Schema of its wire form in the decode sidecar (§3.1, The sidecar file): `SourceFidelity` and each type it holds that this document does not state elsewhere. The types are generated from the reference implementation when this document was released and frozen with it, under the opening paragraph of Annex A; a change to one is a change of wire (§3.6). Annex B is part of this document.'
SCHEMA = ROOT / "crates" / "cadmpeg-ir" / "schema" / "cadir.schema.json"
SIDECAR_SCHEMA = ROOT / "crates" / "cadmpeg-ir" / "schema" / "decode-sidecar.schema.json"
SIDECAR_ROOTS = ("SourceFidelity",)
REF = "#/$defs/"

# Types the specification defines in a sentence rather than a sketch, with the
# section that defines each.
PROSE = {
    "Axis": "§5.6, a construction kind marker",
    "CellAddress": "§5.12",
    "CodecId": "§2.2",
    "Driver": "§5.10",
    "Frame": "§5.6, a construction kind marker",
    "MemberOrder": "§5.6",
    "Members": "§5.6",
    "NativeRecord": "§2.7, a record of `Native`",
    "OperationFamily": "§6",
    "Ordered": "§5.6",
    "Plane": "§5.6, a construction kind marker",
    "Unordered": "§5.6",
}

# Types the specification names that the reference implementation does not yet
# define as types of their own: the analytic leaf carriers that §5.6's
# `InlineCurve` and `InlineSurface` hold, whose fields `SolvedCurveGeometry` and
# `SolvedSurfaceGeometry` state inline today. The annex states them once the
# schema defines them; a name here that the schema defines is an error, so the
# unit that adds one removes it here and regenerates.
AWAITING = {
    "CircleCurve", "ConeSurface", "CylinderSurface", "EllipseCurve", "HyperbolaCurve", "LineCurve",
    "ParabolaCurve", "PlaneSurface", "PolylineCurve", "SphereSurface", "TorusSurface",
}

# Rust's own types and the traits a sketch bounds a parameter by.
RUST = {
    "Box", "BTreeMap", "BTreeSet", "NonZeroI8", "NonZeroU32", "Option", "String", "Vec",
    "Clone", "Debug", "DeserializeOwned", "Eq", "JsonSchema", "Ord", "PartialEq", "PartialOrd",
    "Serialize", "Self",
}

RUST_BLOCK = re.compile(r"^[ \t]*```rust\n(.*?)^[ \t]*```", re.S | re.M)
TOKEN = re.compile(r"[A-Za-z_]\w*|::|->|[{}()\[\]<>,:;=&+]")
DECLARES = {"struct", "enum", "type", "trait"}
TYPE_CONTEXT = {":", "=", "->", "::", "&", "+", "dyn", "impl", "for"}


class ShapeError(Exception):
    """The specification or the schema is not shaped as this script reads it."""


def sketch_code(spec: str) -> str:
    code = "\n".join(RUST_BLOCK.findall(spec))
    code = re.sub(r"/\*.*?\*/", " ", code, flags=re.S)
    return re.sub(r"//[^\n]*", " ", code)


def stated_and_named(spec: str) -> tuple[set[str], set[str]]:
    """The types the sketches declare, and the types they use in a type position."""
    tokens = TOKEN.findall(sketch_code(spec))
    stated, named, brackets, previous = set(), set(), [], None
    for token in tokens:
        if token in "{([<":
            brackets.append(token)
        elif token in "})]>":
            if brackets:
                brackets.pop()
        elif token[0].isupper() and len(token) > 1:
            if previous in DECLARES:
                stated.add(token)
            elif (brackets and brackets[-1] in "([<") or previous in TYPE_CONTEXT:
                named.add(token)
        previous = token
    return stated, named - RUST


def is_id_type(name: str) -> bool:
    return name.endswith("Id") and name[:-2][:1].isupper()


def references(schema) -> set[str]:
    found = set()
    if isinstance(schema, dict):
        target = schema.get("$ref")
        if isinstance(target, str) and target.startswith(REF):
            found.add(target[len(REF):])
        for value in schema.values():
            found |= references(value)
    elif isinstance(schema, list):
        for value in schema:
            found |= references(value)
    return found


def annex_types(spec: str, defs: dict) -> list[str]:
    """Every named type that is not stated, and the unstated types their schemas reach."""
    stated, named = stated_and_named(spec)
    defined = sorted(name for name in AWAITING if name in defs)
    if defined:
        raise ShapeError("the schema now defines " + ", ".join(defined) + "; remove them from AWAITING")
    outside = lambda name: (name not in stated and name not in PROSE and name not in AWAITING
                            and not is_id_type(name))
    missing = sorted(name for name in named if outside(name) and name not in defs)
    if missing:
        raise ShapeError("the specification names types that it does not state and the schema does not define: "
                         + ", ".join(missing))
    annex, pending = set(), [name for name in named if outside(name)]
    while pending:
        name = pending.pop()
        if name in annex:
            continue
        annex.add(name)
        pending.extend(sorted(target for target in references(defs[name]) if outside(target) and target in defs))
    return sorted(annex)


def render_body(names: list[str], defs: dict) -> str:
    parts = []
    for name in names:
        schema = json.dumps(defs[name], indent=2, ensure_ascii=False)
        parts.append(f"### `{name}`\n\n```json\n{schema}\n```\n")
    return "\n".join(parts)


def sidecar_types(spec: str, annex_a: list[str], defs: dict, sidecar_defs: dict) -> list[str]:
    """The sidecar roots and the types they reach that no sketch, sentence, or Annex A states."""
    stated, _ = stated_and_named(spec)
    outside = lambda name: name not in stated and name not in PROSE and not is_id_type(name)
    annex, pending = set(), list(SIDECAR_ROOTS)
    while pending:
        name = pending.pop()
        if name in annex:
            continue
        if name not in sidecar_defs:
            raise ShapeError(f"the sidecar schema does not define `{name}`")
        if name in annex_a:
            if defs[name] != sidecar_defs[name]:
                raise ShapeError(f"the two schemas define `{name}` differently")
            continue
        annex.add(name)
        pending.extend(sorted(target for target in references(sidecar_defs[name]) if outside(target)))
    return sorted(annex)


def generate(spec: str, schema: dict, sidecar: dict) -> tuple[str, str]:
    defs, sidecar_defs = schema.get("$defs"), sidecar.get("$defs")
    if not isinstance(defs, dict) or not isinstance(sidecar_defs, dict):
        raise ShapeError("a schema has no `$defs` object")
    annex_a = annex_types(spec, defs)
    license = "<!-- SPDX-License-Identifier: CC-BY-4.0 -->\n\n"
    return (f"{license}{A_HEAD}\n\n{render_body(annex_a, defs)}",
            f"{license}{B_HEAD}\n\n{render_body(sidecar_types(spec, annex_a, defs, sidecar_defs), sidecar_defs)}")


def load_schema(path: str | Path | None) -> dict:
    return json.loads((Path(path) if path else SCHEMA).read_text(encoding="utf-8"))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--schema", help=f"read the schema from FILE instead of {SCHEMA.relative_to(ROOT)}")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="compare the annex with the schema (the default)")
    mode.add_argument("--write", action="store_true", help="rewrite the annex from the schema")
    args = parser.parse_args(argv)
    try:
        spec = SPEC.read_text(encoding="utf-8")
        expected = generate(spec, load_schema(args.schema), load_schema(SIDECAR_SCHEMA))
    except (ShapeError, OSError, json.JSONDecodeError) as error:
        print(f"generate-annex-a: {error}", file=sys.stderr)
        return 2
    different = False
    for path, content in zip((ANNEX_A, ANNEX_B), expected):
        try:
            actual = path.read_text(encoding="utf-8")
        except FileNotFoundError:
            actual = ""
        except OSError as error:
            print(f"generate-annex-a: {error}", file=sys.stderr)
            return 2
        if actual == content:
            continue
        different = True
        if args.write:
            try:
                path.write_text(content, encoding="utf-8")
            except OSError as error:
                print(f"generate-annex-a: {error}", file=sys.stderr)
                return 2
        else:
            diff = difflib.unified_diff(actual.splitlines(keepends=True), content.splitlines(keepends=True),
                                        str(path), f"{path} (from the schema)", n=1)
            sys.stdout.writelines(list(diff)[:200])
    if different and not args.write:
        print("generate-annex-a: an annex differs from its schema; run scripts/generate-annex-a.py --write",
              file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
