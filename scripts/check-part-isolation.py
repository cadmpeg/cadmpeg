#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Audit multi-part codec crates for `DecodeContext::run_part` adoption.

Reports codec crates (`crates/cadmpeg-codec-*`) whose production Rust source
uses `begin_expand`, `ArchiveSnapshot`, `CompoundSnapshot`, or `give_up_part`
without any `run_part` call. Defaults to advisory mode (exit 0); pass
`--strict` to exit 1 when unisolated multi-part codecs remain.
"""

from __future__ import annotations

import argparse
from dataclasses import asdict, dataclass
import json
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent

TRIGGER_PATTERNS: dict[str, re.Pattern[str]] = {
    "begin_expand": re.compile(r"(?:\.|::)\s*begin_expand\s*\("),
    "ArchiveSnapshot": re.compile(r"\bArchiveSnapshot\b"),
    "CompoundSnapshot": re.compile(r"\bCompoundSnapshot\b"),
    "give_up_part": re.compile(r"(?:\.|::)\s*give_up_part\s*\("),
}
RUN_PART_PATTERN = re.compile(r"(?:\.|::)\s*run_part\s*\(")
CFG_TEST_ATTR = re.compile(r"#\[\s*cfg\s*\(\s*test\s*\)\s*\]")


@dataclass(frozen=True)
class CodecAudit:
    crate: str
    triggers: dict[str, int]
    run_part_calls: int
    trigger_files: list[str]
    run_part_files: list[str]

    @property
    def is_multi_part(self) -> bool:
        return bool(self.triggers)

    @property
    def lacks_run_part(self) -> bool:
        return self.is_multi_part and self.run_part_calls == 0


def is_production_codec_file(crate_dir: Path, path: Path) -> bool:
    """Return True when `path` is a production Rust file under `crate_dir/src`."""
    rel = path.relative_to(crate_dir / "src").as_posix()
    parts = rel.split("/")
    if any(part in {"tests", "integration_tests", "test_support"} for part in parts[:-1]):
        return False
    name = parts[-1]
    if name in {"tests.rs", "test_support.rs", "integration_tests.rs"} or name.endswith("_tests.rs"):
        return False
    return True


def _skip_string(text: str, i: int, n: int) -> int:
    """Advance past a normal, byte, or raw string literal starting at `i`."""
    # Raw string: r#"..."# or br#"..."#
    if text[i] == "r" or (text[i] == "b" and i + 1 < n and text[i + 1] == "r"):
        j = i + (2 if text[i] == "b" else 1)
        hashes = 0
        while j < n and text[j] == "#":
            hashes += 1
            j += 1
        if j < n and text[j] == '"':
            j += 1
            terminator = '"' + "#" * hashes
            end = text.find(terminator, j)
            return n if end == -1 else end + len(terminator)
    if text[i] == "b" and i + 1 < n and text[i + 1] == '"':
        j = i + 2
    elif text[i] == '"':
        j = i + 1
    else:
        return i + 1
    while j < n:
        ch = text[j]
        if ch == "\\":
            j += 2
            continue
        if ch == '"':
            return j + 1
        j += 1
    return n


def mask_comments_and_literals(text: str) -> str:
    """Replace Rust comments and string/char literals with spaces, preserving newlines."""
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if ch == "/" and nxt == "/":
            end = text.find("\n", i + 2)
            if end == -1:
                out.append(" " * (n - i))
                break
            out.append(" " * (end - i))
            i = end
            continue
        if ch == "/" and nxt == "*":
            depth = 1
            j = i + 2
            while j < n and depth > 0:
                if text[j] == "/" and j + 1 < n and text[j + 1] == "*":
                    depth += 1
                    j += 2
                elif text[j] == "*" and j + 1 < n and text[j + 1] == "/":
                    depth -= 1
                    j += 2
                else:
                    out.append("\n" if text[j] == "\n" else " ")
                    j += 1
            out.append("  ")
            i = j
            continue
        prev_ident = i > 0 and (text[i - 1].isalnum() or text[i - 1] == "_")
        if ch == '"' or (not prev_ident and ch == "r" and nxt in {'"', "#"}) or (
            not prev_ident and ch == "b" and (nxt == '"' or (nxt == "r" and i + 2 < n and text[i + 2] in {'"', "#"}))
        ):
            end = _skip_string(text, i, n)
            out.append("".join("\n" if c == "\n" else " " for c in text[i:end]))
            i = end
            continue
        if ch == "'" or (not prev_ident and ch == "b" and nxt == "'"):
            start = i + (2 if ch == "b" else 1)
            # Only treat as char literal if closed within a short span (not a lifetime).
            if start < n and text[start] == "\\" and start + 2 < n:
                end = text.find("'", start + 2, min(n, start + 10))
                if end != -1:
                    out.append(" " * (end + 1 - i))
                    i = end + 1
                    continue
            elif start + 1 < n and text[start + 1] == "'":
                out.append(" " * (start + 2 - i))
                i = start + 2
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def strip_cfg_test_items(code: str) -> str:
    """Blank out items annotated with `#[cfg(test)]` in masked Rust source."""
    chars = list(code)
    n = len(code)
    for match in CFG_TEST_ATTR.finditer(code):
        pos = match.end()
        # Skip subsequent attributes and whitespace before the annotated item.
        while pos < n:
            while pos < n and code[pos].isspace():
                pos += 1
            if pos < n and code.startswith("#[", pos):
                depth = 1
                pos += 2
                while pos < n and depth > 0:
                    if code[pos] == "[":
                        depth += 1
                    elif code[pos] == "]":
                        depth -= 1
                    pos += 1
                continue
            break
        # Find the opening brace or terminating semicolon of the item.
        brace = -1
        semi = -1
        scan = pos
        while scan < n:
            if code[scan] == "{":
                brace = scan
                break
            if code[scan] == ";":
                semi = scan
                break
            scan += 1
        if semi != -1:
            end = semi + 1
        elif brace != -1:
            depth = 1
            end = brace + 1
            while end < n and depth > 0:
                if code[end] == "{":
                    depth += 1
                elif code[end] == "}":
                    depth -= 1
                end += 1
        else:
            continue
        for idx in range(match.start(), end):
            if chars[idx] != "\n":
                chars[idx] = " "
    return "".join(chars)


def production_code(raw: str) -> str:
    """Return masked Rust code with comments, literals, and `#[cfg(test)]` items blanked."""
    return strip_cfg_test_items(mask_comments_and_literals(raw))


def audit_codec(crate_dir: Path) -> CodecAudit:
    """Audit one codec crate directory."""
    src_dir = crate_dir / "src"
    triggers: dict[str, int] = {}
    run_part_calls = 0
    trigger_files: set[str] = set()
    run_part_files: set[str] = set()
    if src_dir.is_dir():
        for path in sorted(src_dir.rglob("*.rs")):
            if not is_production_codec_file(crate_dir, path):
                continue
            raw = path.read_text(encoding="utf-8", errors="replace")
            if not any(token in raw for token in ("begin_expand", "ArchiveSnapshot", "CompoundSnapshot", "give_up_part", "run_part")):
                continue
            code = production_code(raw)
            rel = path.relative_to(crate_dir).as_posix()
            for name, pattern in TRIGGER_PATTERNS.items():
                hits = len(pattern.findall(code))
                if hits:
                    triggers[name] = triggers.get(name, 0) + hits
                    trigger_files.add(rel)
            rp_hits = len(RUN_PART_PATTERN.findall(code))
            if rp_hits:
                run_part_calls += rp_hits
                run_part_files.add(rel)
    return CodecAudit(
        crate=crate_dir.name,
        triggers=dict(sorted(triggers.items())),
        run_part_calls=run_part_calls,
        trigger_files=sorted(trigger_files),
        run_part_files=sorted(run_part_files),
    )


def audit_workspace(root: Path, crate_filter: set[str] | None = None) -> list[CodecAudit]:
    """Audit all `crates/cadmpeg-codec-*` directories under `root`."""
    crates_dir = root / "crates"
    if not crates_dir.is_dir():
        return []
    audits: list[CodecAudit] = []
    for entry in sorted(crates_dir.iterdir()):
        if not entry.is_dir() or not entry.name.startswith("cadmpeg-codec-"):
            continue
        if crate_filter and entry.name not in crate_filter:
            continue
        audits.append(audit_codec(entry))
    return audits


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT, help="workspace root directory")
    parser.add_argument("--strict", action="store_true",
                        help="exit 1 if any multi-part codec lacks `run_part`")
    parser.add_argument("--json", action="store_true", help="emit structured JSON report")
    parser.add_argument("--crate", action="append", default=[], metavar="NAME",
                        help="audit only this codec crate (repeatable)")
    args = parser.parse_args(argv)

    crate_filter = set(args.crate) if args.crate else None
    audits = audit_workspace(args.root, crate_filter)
    without = [item for item in audits if item.lacks_run_part]
    with_rp = [item for item in audits if item.is_multi_part and not item.lacks_run_part]
    failed = args.strict and bool(without)

    if args.json:
        payload = {
            "status": "fail" if failed else ("advisory" if without else "ok"),
            "mode": "strict" if args.strict else "advisory",
            "total_codecs": len(audits),
            "multi_part_with_run_part": [asdict(item) for item in with_rp],
            "multi_part_without_run_part": [asdict(item) for item in without],
        }
        print(json.dumps(payload, indent=2))
    else:
        for item in without:
            summary = ", ".join(f"{name}={count}" for name, count in item.triggers.items())
            print(f"{item.crate}: multi-part APIs without run_part ({summary})")
        mode = "strict" if args.strict else "advisory"
        print(
            f"part-isolation ({mode}): {len(audits)} codec(s) scanned; "
            f"{len(with_rp)} multi-part with run_part; "
            f"{len(without)} multi-part without run_part"
        )
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
