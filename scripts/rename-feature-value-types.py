#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Rename CADIR checked value types in workspace Rust sources.

Run after merging changes that still use the old names. --check lists files
that need rewriting and exits nonzero when any remain.
"""

import argparse
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RENAMES = {
    "FeatureDirection3": "FiniteNonzeroSquaredNormVector3",
    "FeatureRigidPlacement": "ProperRigidTransform",
    "FeatureUnitPlaneFrame": "PerpendicularUnitPlaneFrame",
    "FeatureCoordinateFrame": "RightHandedUnitCoordinateFrame",
    "FeatureImageBounds": "NondegenerateImageBounds",
    "FeatureDatumPlaneFrame": "ProductScaledOrthogonalPlaneFrame",
    "FeatureSupportPlaneFrame": "SequentiallyScaledOrthogonalPlaneFrame",
    "FeatureCollectionError": "DistinctMembersError",
}
PATTERN = re.compile(r"\b(?:" + "|".join(RENAMES) + r")(?:Wire)?\b")
TOKEN = re.compile(r'''//[^\n]*|/\*|(?:br|r)(\#*)"|b?"|b?'(?:\\.|[^'\\])'|[A-Za-z_][A-Za-z_0-9]*''')


def rewrite(text: str) -> str:
    pieces = []
    position = 0
    while match := TOKEN.search(text, position):
        pieces.append(text[position:match.start()])
        token = match.group()
        end = match.end()
        if token == "/*":
            depth = 1
            while depth and end < len(text):
                if text.startswith("/*", end):
                    depth += 1
                    end += 2
                elif text.startswith("*/", end):
                    depth -= 1
                    end += 2
                else:
                    end += 1
        elif match.group(1) is not None:
            close = '"' + match.group(1)
            found = text.find(close, end)
            end = len(text) if found < 0 else found + len(close)
        elif token.endswith('"'):
            while end < len(text):
                if text[end] == "\\":
                    end += 2
                elif text[end] == '"':
                    end += 1
                    break
                else:
                    end += 1
            # Serde's conversion attributes name the private wire type.
            literal = text[match.start():end]
            if re.search(r'\b(?:try_from|into)\s*=\s*$', text[max(0, match.start()-30):match.start()]):
                literal = PATTERN.sub(lambda m: RENAMES[m.group().removesuffix("Wire")] + ("Wire" if m.group().endswith("Wire") else ""), literal)
            pieces.append(literal)
            position = end
            continue
        elif token in RENAMES or (token.endswith("Wire") and token[:-4] in RENAMES):
            suffix = "Wire" if token.endswith("Wire") else ""
            pieces.append(RENAMES[token.removesuffix("Wire")] + suffix)
            position = end
            continue
        pieces.append(text[match.start():end])
        position = end
    pieces.append(text[position:])
    return "".join(pieces)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--root", type=Path, default=ROOT)
    args = parser.parse_args()
    changed = []
    for path in sorted((args.root / "crates").rglob("*.rs")):
        if "target" in path.relative_to(args.root).parts:
            continue
        original = path.read_text()
        updated = rewrite(original)
        if original != updated:
            changed.append(path.relative_to(args.root))
            if not args.check:
                path.write_text(updated)
    for path in changed:
        print(path)
    return int(args.check and bool(changed))


if __name__ == "__main__":
    raise SystemExit(main())
