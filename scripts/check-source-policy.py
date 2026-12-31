#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check current source against repository policy; no Git history or ledger is needed.

Reports rule, file, line, and explanation. Exit 1 means violations were found.
Use --json for structured findings. See docs/source-policy.md for scope and limits.
"""

from __future__ import annotations

import argparse
import importlib.util
from bisect import bisect_right
from concurrent.futures import ProcessPoolExecutor
from dataclasses import asdict, dataclass
from contextvars import ContextVar
from functools import lru_cache, wraps
import gc
import json
import multiprocessing
import os
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TEST_LINE_LIMIT = 2000
PRODUCTION_LINE_LIMIT = 10000
GENERATED_LAYOUT_LINE_LIMIT = 20000

_DIALECT_SPEC = importlib.util.spec_from_file_location(
    "source_policy_dialects", Path(__file__).with_name("check-dialects.py")
)
if _DIALECT_SPEC is None or _DIALECT_SPEC.loader is None:
    raise SystemExit("cannot load the dialect registry owners")
_DIALECTS = importlib.util.module_from_spec(_DIALECT_SPEC)
sys.modules[_DIALECT_SPEC.name] = _DIALECTS
_DIALECT_SPEC.loader.exec_module(_DIALECTS)
GENERATED_DIALECT_PATHS = frozenset(
    owner.path.as_posix() for owner in _DIALECTS.GENERATED_ID_OWNERS.values()
)
_FAMILIES_SPEC = importlib.util.spec_from_file_location(
    "source_policy_codec_families", Path(__file__).with_name("ci_codec_families.py")
)
if _FAMILIES_SPEC is None or _FAMILIES_SPEC.loader is None:
    raise SystemExit("cannot load the codec family ownership map")
_CODEC_FAMILIES = importlib.util.module_from_spec(_FAMILIES_SPEC)
sys.modules[_FAMILIES_SPEC.name] = _CODEC_FAMILIES
_FAMILIES_SPEC.loader.exec_module(_CODEC_FAMILIES)
_LAYERS_SPEC = importlib.util.spec_from_file_location(
    "source_policy_module_layers", Path(__file__).with_name("module_layers.py")
)
if _LAYERS_SPEC is None or _LAYERS_SPEC.loader is None:
    raise SystemExit("cannot load the module layer rules")
_MODULE_LAYERS = importlib.util.module_from_spec(_LAYERS_SPEC)
sys.modules[_LAYERS_SPEC.name] = _MODULE_LAYERS
_LAYERS_SPEC.loader.exec_module(_MODULE_LAYERS)
_LITERALS_SPEC = importlib.util.spec_from_file_location(
    "source_policy_record_literals", Path(__file__).with_name("record_literals.py")
)
if _LITERALS_SPEC is None or _LITERALS_SPEC.loader is None:
    raise SystemExit("cannot load the record literal rules")
_RECORD_LITERALS = importlib.util.module_from_spec(_LITERALS_SPEC)
sys.modules[_LITERALS_SPEC.name] = _RECORD_LITERALS
_LITERALS_SPEC.loader.exec_module(_RECORD_LITERALS)
CODEC_CRATE_PREFIX = _CODEC_FAMILIES.CODEC_CRATE_PREFIX
CODEC_FORMATS = {
    owner.path.parts[1]: fmt for fmt, owner in _DIALECTS.GENERATED_ID_OWNERS.items()
    if owner.path.parts[1].startswith(CODEC_CRATE_PREFIX)
}
for _codec, _crates in _CODEC_FAMILIES.CODEC_FAMILIES.items():
    _facade_fmt = CODEC_FORMATS.get(f"{CODEC_CRATE_PREFIX}{_codec}", _codec)
    for _crate in _crates:
        CODEC_FORMATS.setdefault(_crate, _facade_fmt)


def _is_codec_crate(crate: str) -> bool:
    return crate.startswith(CODEC_CRATE_PREFIX) or crate in _CODEC_FAMILIES.helper_crates()


def _codec_format(crate: str) -> str | None:
    if crate in CODEC_FORMATS:
        return CODEC_FORMATS[crate]
    family = _CODEC_FAMILIES.crate_family(crate)
    if family is None:
        return None
    return CODEC_FORMATS.get(f"{CODEC_CRATE_PREFIX}{family}")


def _codec_crate_dirs() -> list[Path]:
    crates = ROOT / "crates"
    if not crates.is_dir():
        return []
    return sorted(
        path for path in crates.iterdir()
        if path.is_dir() and _is_codec_crate(path.name)
    )


def _codec_crate_targets() -> tuple[str, ...]:
    return tuple(path.relative_to(ROOT).as_posix() for path in _codec_crate_dirs())
EXPRESSION_FORMAT_ALIASES = {
    "Fusion": "f3d", "FusionCam": "f3d", "SolidWorks": "sldprt", "FreeCad": "fcstd",
}


# Parsing results belong to one checker invocation. A new invocation reads the
# current source even when tests rewrite a file at the same path.
_ANALYSIS = ContextVar("rust_analysis", default=None)


def cached_analysis(function):
    """Reuse a pure source analysis inside an active checker invocation."""
    @wraps(function)
    def cached(*arguments, **keywords):
        cache = _ANALYSIS.get()
        if cache is None:
            return function(*arguments, **keywords)
        key = (function, arguments, tuple(sorted(keywords.items())) if keywords else ())
        try:
            return cache[key]
        except KeyError:
            value = cache[key] = function(*arguments, **keywords)
            return value
    return cached


def analysis_session(function):
    """Release all cached source and analysis when the outer check completes."""
    @wraps(function)
    def checked(*arguments, **keywords):
        if _ANALYSIS.get() is not None:
            return function(*arguments, **keywords)
        token = _ANALYSIS.set({})
        try:
            return function(*arguments, **keywords)
        finally:
            _ANALYSIS.reset(token)
    return checked


@dataclass(frozen=True)
class Finding:
    rule: str
    path: str
    line: int
    message: str


FROM_ENDIAN = re.compile(r"\bfrom_(?:le|be)_bytes\b")
BARE_TOLERANCE = re.compile(
    r"(?<![0-9A-Za-z_.])1(?:\.0+)?[eE]-(?:6|7|8|9|10|11|12)\b"
)
# A whole-file pattern anchored at a line start takes its indentation with [^\S\n]*, never
# \s*: production_source blanks test code to whitespace, and \s* would run through every
# following blank line and backtrack, making the scan quadratic in the blanked length.
NAMED_TOLERANCE_DECL = re.compile(
    r"^[^\S\n]*(?:(?:pub(?:\([^)]*\))?|unsafe)\s+)*"
    r"(?:const|static)(?:\s+mut)?\s+[A-Za-z_][A-Za-z0-9_]*"
    r"\s*(?::[^=;]+)?=\s*",
    re.MULTILINE,
)
# The scanner below identifies `vec![value; count]` repeats structurally. A
# regular expression cannot distinguish the repeat separator from semicolons
# inside nested arrays or blocks. Comments and literals are already masked.
VEC_MACRO = re.compile(r"\bvec!\s*\[")
VEC_REPEAT_LITERAL = re.compile(r"^(?:0x[0-9a-fA-F]+|\d+)$")
EXISTING_LEN_REPEAT = re.compile(
    r"^(?:[A-Za-z_][A-Za-z0-9_]*\.)*[A-Za-z_][A-Za-z0-9_]*\.len\(\)"
    r"(?:\s*[+-]\s*\d+)?$"
)
CFG_ATTR = re.compile(r"#\s*\[\s*cfg\s*\((.*)\)\s*\]\s*$", re.DOTALL)
PATH_ATTR = re.compile(r'#\s*\[\s*path\s*=\s*"([^"]+)"\s*\]\s*$', re.DOTALL)
MOD_DECL = re.compile(
    r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*(;|\{)"
)


def is_production_rs(path: Path) -> bool:
    """True when ``path`` is a production ``.rs`` file under the filter.

    An absolute path is tested relative to ``ROOT``: the directories that
    hold the checkout are not part of the crate layout.
    """
    if path.suffix != ".rs":
        return False
    if path.is_absolute():
        path = Path(relative_path(path))
    parts = path.parts
    if any(part in {"tests", "test_support", "benches"} or part.endswith("_tests") for part in parts):
        return False
    name = path.name
    if name == "tests.rs" or re.search(r"test", name, re.IGNORECASE):
        return False
    return "src" in parts


OUTER_ATTRIBUTE = re.compile(r"#\s*\[")
ANY_ATTRIBUTE = re.compile(r"#\s*!?\s*\[")
CLAMP_CALL_HINT = re.compile(
    r"\b(?:unwrap_or|unwrap_or_else|map_or|map_or_else)\s*(?:::\s*<[^;{}]*>)?\s*\("
)
# The accessors of any native namespace, for code that is not a codec.
NATIVE_ESCAPE = re.compile(r"\b(?:namespace_any|namespace_any_mut|iter_any)\b")
# A codec's registry declares FORMAT as &str. Every other FORMAT constant names a backend's format.
BACKEND_FORMAT = re.compile(r"\bconst\s+(?:r#)?FORMAT\s*:(?!\s*&)[^=;]*=([^;]*);")
OWN_FORMAT_PATH = r"(?:crate::)?(?:dialect::(?:registry_ids::)?)?FORMAT"
# Matched without whitespace.
OWN_BACKEND_FORMAT = re.compile(
    r"(?:::)?cadmpeg_ir::format_id!"
    rf"(?:\({OWN_FORMAT_PATH}\)|\[{OWN_FORMAT_PATH}\]|\{{{OWN_FORMAT_PATH}\}})"
    r"|<(Self|SolidcraftCodec)as(?:(?:::)?cadmpeg_ir::codec::)?CodecBackend>::FORMAT"
)
FORMAT_MODULE = re.compile(
    r"((?:#\s*\[[^\]]*\]\s*)+)(?:pub(?:\([^)]*\))?\s+)?mod\s+(?:r#)?(dialect|registry_ids)\s*[;{]"
)
PATH_VALUE = re.compile(r'\s*(?:r#*)?"([^"]*)"')
HUB_WIRE_READ_HINT = re.compile(
    r"\b(?:CadIr|Annotations|AsmBrep|Topology|Model|Design)\s*::\s*deserialize\b"
)


ITEM_DELIM = re.compile(r"[()[\]{};]")
TEST_ATTR_START = re.compile(r"#\s*\[\s*(?:test\s*\]|cfg\s*\([^]]*\btest\b[^]]*\)\s*\])")


def attribute_end(code: str, start: int) -> int | None:
    """End of one outer or inner attribute in masked Rust, retaining exact offsets."""
    opening = ANY_ATTRIBUTE.match(code, start)
    if opening is None:
        return None
    depth = 1
    pos = opening.end()
    while True:
        open_idx = code.find("[", pos)
        close_idx = code.find("]", pos)
        if close_idx == -1:
            return None
        if open_idx != -1 and open_idx < close_idx:
            depth += 1
            pos = open_idx + 1
        else:
            depth -= 1
            pos = close_idx + 1
            if depth == 0:
                return pos


def item_end(code: str, start: int) -> int | None:
    """End one attributed item without consuming a following same-line item.

    Nested delimiters in signatures and initializers do not end the item.
    An incomplete item is retained conservatively by the caller.
    """
    stack: list[str] = []
    closing = {")": "(", "]": "[", "}": "{"}
    for match in ITEM_DELIM.finditer(code, start):
        char = match.group(0)
        if char in "([{":
            stack.append(char)
        elif char in closing:
            if not stack or stack.pop() != closing[char]:
                return None
            if char == "}" and not stack:
                end = match.end()
                after = end
                while after < len(code) and code[after].isspace():
                    after += 1
                return after + 1 if code[after:after + 1] == ";" else end
        elif char == ";" and not stack:
            return match.end()
    return None


NON_NEWLINE = re.compile(r"[^\r\n]")
LINT_SUPPRESSION_HINT = re.compile(r"\b(?:allow|expect)\s*\(")
BYTE_TYPE_HINT = re.compile(r"\bVec\s*<\s*u8\s*>|\[\s*u8\s*(?:\]|;)")
DISCARD_HINT = re.compile(r"\blet\s+_")
MOD_WORD_HINT = re.compile(r"\bmod\s+")
PATH_ONLY_HINT = re.compile(r"^pub\s*\(", re.MULTILINE)
MOD_DECL_ML = re.compile(
    r"^[^\S\n]*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*(;|\{)",
    re.MULTILINE,
)


def _preceding_attributes(lines: list[str], mod_line: int) -> tuple[list[str], int]:
    """Collect consecutive `#[...]` attributes immediately above `mod_line`."""
    attrs_rev: list[str] = []
    attr_start = mod_line
    i = mod_line - 1
    while i >= 0:
        stripped = lines[i].lstrip()
        if is_trivia_line(stripped):
            i -= 1
            continue
        if stripped.startswith("#["):
            attr, _ = collect_attribute(lines, i)
            attrs_rev.append(attr)
            attr_start = i
            i -= 1
            continue
        if stripped.rstrip().endswith("]"):
            # Walk back to the opening `#[` of a multi-line attribute.
            depth = 0
            start = i
            while start >= 0:
                depth += lines[start].count("]") - lines[start].count("[")
                if depth <= 0:
                    break
                start -= 1
            if start >= 0 and lines[start].lstrip().startswith("#["):
                attr, _ = collect_attribute(lines, start)
                attrs_rev.append(attr)
                attr_start = start
                i = start - 1
                continue
        break
    attrs_rev.reverse()
    return attrs_rev, attr_start


def _blank_preserving_newlines(text: str) -> str:
    """Replace every character except CR and LF with a space."""
    if "\n" not in text and "\r" not in text:
        return " " * len(text)
    return NON_NEWLINE.sub(" ", text)


def _preceding_attr_run_start(code: str, attr_start: int) -> int:
    """Walk backward over contiguous outer attributes directly before ``attr_start``."""
    start = attr_start
    while True:
        cursor = start
        while cursor > 0 and code[cursor - 1].isspace():
            cursor -= 1
        if cursor == 0 or code[cursor - 1] != "]":
            return start
        depth = 1
        pos = cursor - 1
        while pos > 0 and depth > 0:
            pos -= 1
            if code[pos] == "]":
                depth += 1
            elif code[pos] == "[":
                depth -= 1
        if depth != 0:
            return start
        pound = pos - 1
        while pound >= 0 and code[pound].isspace():
            pound -= 1
        if pound >= 0 and code[pound] == "#" and (pound == 0 or code[pound - 1] != "#"):
            start = pound
        else:
            return start


@cached_analysis
def test_only_spans(code: str) -> list[tuple[int, int]]:
    """Locate test-only items in masked Rust source."""
    if "test" not in code or "#" not in code:
        return []
    spans: list[tuple[int, int]] = []
    cursor = 0
    while match := TEST_ATTR_START.search(code, cursor):
        attr_start = match.start()
        attr_end = match.end()
        if not attr_is_test_cfg(code[attr_start:attr_end], masked=True):
            cursor = attr_end
            continue
        start = _preceding_attr_run_start(code, attr_start)
        cursor = attr_end
        while cursor < len(code) and code[cursor].isspace():
            cursor += 1
        while OUTER_ATTRIBUTE.match(code, cursor):
            end = attribute_end(code, cursor)
            if end is None:
                cursor = len(code)
                break
            cursor = end
            while cursor < len(code) and code[cursor].isspace():
                cursor += 1
        end = item_end(code, cursor)
        if end is not None:
            spans.append((start, end))
            cursor = end
    return spans


@cached_analysis
def production_source(source: str) -> tuple[str, int]:
    """Mask non-code and test-only items; return code and production line count."""
    code = mask_rust_non_code(source)
    spans = test_only_spans(code)
    if not spans:
        return code, code.count("\n") + (1 if code and not code.endswith("\n") else 0)
    pieces = []
    cursor = 0
    removed_lines = 0
    code_len = len(code)
    # Track boundary line starts so adjacent test spans on one line are counted once.
    last_counted_line_start = -1
    for start, end in spans:
        pieces.append(code[cursor:start])
        blanked = _blank_preserving_newlines(code[start:end])
        pieces.append(blanked)
        line_start = code.rfind("\n", 0, start) + 1
        line_end = code.find("\n", end)
        if line_end == -1:
            line_end = code_len
        if "\n" in blanked:
            first_nl = blanked.find("\n")
            last_nl = blanked.rfind("\n")
            if last_nl > first_nl:
                removed_lines += blanked.count("\n", first_nl, last_nl)
            if line_start != last_counted_line_start and not code[line_start:start].strip():
                removed_lines += 1
                last_counted_line_start = line_start
            end_line_start = code.rfind("\n", 0, end) + 1
            if end < code_len and code[end - 1] != "\n" and end_line_start != last_counted_line_start and not code[end:line_end].strip():
                removed_lines += 1
                last_counted_line_start = end_line_start
        elif line_start != last_counted_line_start and not code[line_start:start].strip() and not code[end:line_end].strip():
            removed_lines += 1
            last_counted_line_start = line_start
        cursor = end
    pieces.append(code[cursor:])
    production = "".join(pieces)
    total_lines = code.count("\n") + (1 if code and not code.endswith("\n") else 0)
    return production, max(0, total_lines - removed_lines)


NON_CODE_START = re.compile(r'//|/\*|(?:br|cr|r)(?P<hashes>#{0,255})"|"|\'')
CHAR_LITERAL = re.compile(r"'(?:[^'\\\r\n]|\\(?:[nrt0\\'\"]|x[\da-fA-F]{2}|u\{[\da-fA-F_]+\}))'")
COMMENT_BOUNDARY = re.compile(r"/\*|\*/")
LINE_END = re.compile(r"[\r\n]")


@cached_analysis
def rust_non_code_spans(text: str) -> tuple[tuple[int, int], ...]:
    """Return comment and literal spans, leaving lifetimes and labels intact."""
    spans = []
    index = 0
    while match := NON_CODE_START.search(text, index):
        start = match.start()
        index = match.end()
        token = match.group(0)
        if token == "//":
            end = LINE_END.search(text, index)
            index = len(text) if end is None else end.start()
        elif token == "/*":
            depth = 1
            while depth and index < len(text):
                boundary = COMMENT_BOUNDARY.search(text, index)
                if boundary is None:
                    index = len(text)
                    break
                depth += 1 if boundary.group(0) == "/*" else -1
                index = boundary.end()
        elif match.group("hashes") is not None:
            delimiter = '"' + match.group("hashes")
            end = text.find(delimiter, index)
            index = len(text) if end == -1 else end + len(delimiter)
        elif token == '"':
            while index < len(text):
                character = text[index]
                index += 1
                if character == "\\":
                    index = min(index + 1, len(text))
                elif character == '"':
                    break
        else:
            literal = CHAR_LITERAL.match(text, start)
            if literal is None:
                continue
            index = literal.end()
        spans.append((start, index))
    return tuple(spans)


def scan_module_layers(sources: dict[Path, str], crate_dirs: tuple[Path, ...] | None = None) -> list[Finding]:
    """Reject a cycle between the top-level production modules of a crate."""
    findings = list(_MODULE_LAYERS.unknown_crates(ROOT)) if crate_dirs is None else []
    crates: dict[str, dict[Path, str]] = {}
    wanted = None if crate_dirs is None else {path.name for path in crate_dirs}
    for path in sources:
        relative = Path(relative_path(path))
        parts = relative.parts
        if len(parts) >= 4 and parts[0] == "crates" and parts[2] == "src" and (wanted is None or parts[1] in wanted):
            if is_production_rs(relative):
                crates.setdefault(parts[1], {})[ROOT / relative] = production_source(sources[path])[0]
    for crate in sorted(crates):
        findings += _MODULE_LAYERS.scan_crate(ROOT, crate, crates[crate])
    return [Finding("module_layers", *finding) for finding in findings]


def scan_record_literals(sources: dict[Path, str], crate_dirs: tuple[Path, ...] | None = None) -> list[Finding]:
    """Reject a literal that names every field of a record with optional ones."""
    wanted = None if crate_dirs is None else {path.name for path in crate_dirs}
    findings = []
    for path, source in sources.items():
        relative = relative_path(path)
        parts = Path(relative).parts
        if len(parts) < 3 or parts[0] != "crates" or (wanted is not None and parts[1] not in wanted):
            continue
        findings += [Finding("record_literals", relative, *finding)
                     for finding in _RECORD_LITERALS.scan(source)]
    return findings


@cached_analysis
def mask_rust_non_code(text: str) -> str:
    """Blank comments and literals while preserving positions and newlines."""

    pieces = []
    end = 0
    for start, stop in rust_non_code_spans(text):
        pieces.append(text[end:start])
        pieces.append(_blank_preserving_newlines(text[start:stop]))
        end = stop
    pieces.append(text[end:])
    return "".join(pieces)


ENDIAN_EXCEPTIONS = {"reconstructed-scalar", "packed-color-order"}
ENDIAN_MARKER = re.compile(r"^\s*// endian-exception: ([a-z-]+)\s*$")
# A `let _ = ...` in production source drops a value the code has already
# computed. The value is a refusal to thread, a binding to delete, or a
# side effect whose answer has no reader; only the third is a discard, and it
# states its own reason on the line above.
DISCARD = re.compile(r"(?<![\w:])let\s+_\s*(?::[^=;]+)?=")
DISCARD_MARKER = re.compile(r"^\s*// discarded-value: (\S.*?)\s*$")
# Fuzz entry points, with the reason each is outside the rule. A wrapper's whole
# contract is to run a parser over arbitrary bytes and drop the answer: the
# fuzzer reads the crash, never the value, and a refusal threaded out of one
# would narrow the input the parser sees.
DISCARD_EXEMPT_FILES = {
    "crates/cadmpeg-codec-nx/src/fuzz.rs":
        "fuzz entry points drop every parser answer by contract",
    "crates/cadmpeg-fuzz/src/xt.rs":
        "fuzz entry points drop every parser answer by contract",
}


def standalone_markers(source: str, pattern: re.Pattern[str]) -> dict[int, str]:
    """Read standalone line comments, excluding lookalikes inside Rust literals."""
    markers = {}
    for start, end in rust_non_code_spans(source):
        marker = pattern.fullmatch(source[start:end])
        if marker is None:
            continue
        line_start = source.rfind("\n", 0, start) + 1
        if not source[line_start:start].strip():
            markers[source.count("\n", 0, start)] = marker[1]
    return markers


def endian_markers(source: str) -> dict[int, str]:
    """Read the standalone endian-exception comments of a source file."""
    return standalone_markers(source, ENDIAN_MARKER)


def discard_markers(source: str) -> dict[int, str]:
    """Read the standalone discarded-value comments of a source file."""
    return standalone_markers(source, DISCARD_MARKER)


def _vec_repeat_count(text: str, macro: re.Match[str]) -> str | None:
    close = text.find("]", macro.end())
    if close != -1:
        inner = text[macro.end():close]
        if "[" not in inner and "{" not in inner and "(" not in inner:
            if ";" not in inner:
                return None
            return inner.split(";", 1)[1].strip()
    stack = ["["]
    separator = None
    index = macro.end()
    while index < len(text) and stack:
        character = text[index]
        if character in "([{":
            stack.append(character)
        elif character in ")]}":
            expected = {")": "(", "]": "[", "}": "{"}[character]
            if stack[-1] == expected:
                stack.pop()
                if not stack:
                    return None if separator is None else text[separator + 1 : index].strip()
        elif character == ";" and len(stack) == 1 and separator is None:
            separator = index
        index += 1
    return None


def iter_vec_repeats(code: str):
    """Yield repeat offsets and counts from already-masked Rust code."""
    for macro in VEC_MACRO.finditer(code):
        count = _vec_repeat_count(code, macro)
        if count is not None:
            yield macro.start(), count


def relative_path(path: Path) -> str:
    cache = _ANALYSIS.get()
    if cache is not None:
        key = (relative_path, ROOT, path)
        cached = cache.get(key)
        if cached is not None:
            return cached
        value = path.resolve().relative_to(ROOT.resolve()).as_posix()
        cache[key] = value
        return value
    return path.resolve().relative_to(ROOT.resolve()).as_posix()


def line_count(data: str) -> int:
    if not data:
        return 0
    return data.count("\n") + (0 if data.endswith("\n") else 1)


def is_crate_root_tests_rs(path: Path) -> bool:
    parts = Path(relative_path(path)).parts
    return (
        len(parts) == 4
        and parts[0] == "crates"
        and parts[2] == "src"
        and parts[3] == "tests.rs"
    )


def structural_test_kind(path: Path) -> str | None:
    parts = Path(relative_path(path)).parts
    if len(parts) == 4 and parts[0] == "crates" and parts[2] == "src" and parts[3] == "tests.rs":
        return "test"
    if path.name == "golden_tests.rs" or "golden_tests" in parts[:-1]:
        return "golden"
    if path.name == "integration_tests.rs" or "integration_tests" in parts[:-1]:
        return "test"
    if path.name == "test_support.rs" or "test_support" in parts[:-1]:
        return "test"
    if "tests" in parts[:-1]:
        return "test"
    return None


def child_module_dir(path: Path) -> Path:
    if path.name in {"lib.rs", "main.rs", "mod.rs"}:
        return path.parent
    return path.parent / path.stem


def is_trivia_line(stripped: str) -> bool:
    return (
        not stripped
        or stripped.startswith("//")
        or stripped.startswith("/*")
        or stripped.startswith("*")
    )


def collect_attribute(lines: list[str], start: int) -> tuple[str, int]:
    depth = 0
    pieces: list[str] = []
    i = start
    while i < len(lines):
        line = lines[i]
        pieces.append(line)
        for ch in line:
            if ch == "[":
                depth += 1
            elif ch == "]":
                depth -= 1
        i += 1
        if depth <= 0:
            break
    return "".join(pieces), i


def attr_is_test_cfg(attr: str, *, masked: bool = False) -> bool:
    if "test" not in attr:
        return False
    clean = attr if masked else mask_rust_non_code(attr)
    # The built-in test attribute removes its function from ordinary builds.
    if re.fullmatch(r"#\s*\[\s*test\s*\]", clean.strip()):
        return True
    match = CFG_ATTR.match(attr.strip())
    if match is None:
        return False
    body = (match.group(1) if masked else mask_rust_non_code(match.group(1))).strip()
    # ponytail: recognize test and flat all(..., test, ...) gates only.
    # Retain other expressions as production; extend if new test-only forms occur.
    if body == "test":
        return True
    if not body.startswith("all(") or not body.endswith(")"):
        return False
    terms = body[4:-1]
    return "(" not in terms and ")" not in terms and any(
        term.strip() == "test" for term in terms.split(",")
    )


def path_attr_target(attr: str) -> str | None:
    match = PATH_ATTR.match(attr.strip())
    return match.group(1) if match is not None else None


def skip_item(lines: list[str], start: int) -> int:
    saw_brace = False
    depth = 0
    grouping = 0
    i = start
    while i < len(lines):
        for ch in lines[i]:
            if ch == "{":
                depth += 1
                saw_brace = True
            elif ch == "}":
                if saw_brace:
                    depth -= 1
            elif ch in "([":
                grouping += 1
            elif ch in ")]":
                grouping -= 1
            elif ch == ";" and not saw_brace and grouping <= 0:
                # A `;` inside a parameter list or an array type, such as
                # `Option<[f64; 3]>`, is not the end of the item.
                return i + 1
        i += 1
        if saw_brace and depth <= 0:
            return i
    return i


BRACE_TOKEN = re.compile(r"[{}]")


def find_matching_brace_end(lines: list[str], start: int) -> int:
    if start >= len(lines):
        return len(lines) - 1
    depth = 0
    saw_brace = False
    for line in range(start, len(lines)):
        for match in BRACE_TOKEN.finditer(lines[line]):
            if match.group(0) == "{":
                depth += 1
                saw_brace = True
            elif saw_brace:
                depth -= 1
                if depth == 0:
                    return line
    return len(lines) - 1


def resolve_module_target(
    current_file: Path, child_dir: Path, module_name: str, explicit_path: str | None
) -> Path | None:
    if explicit_path is not None:
        candidate = (current_file.parent / explicit_path).resolve()
        return candidate if candidate.is_file() else None
    for candidate in (
        child_dir / f"{module_name}.rs",
        child_dir / module_name / "mod.rs",
    ):
        if candidate.is_file():
            return candidate
    return None


_OPENERS = {"(": ")", "[": "]", "{": "}"}


def matching_close(code: str, open_index: int) -> int | None:
    """Index of the delimiter closing the one at ``open_index`` in masked Rust."""
    stack: list[str] = []
    for index in range(open_index, len(code)):
        char = code[index]
        if char in _OPENERS:
            stack.append(_OPENERS[char])
        elif char in ")]}":
            if not stack or stack.pop() != char:
                return None
            if not stack:
                return index
    return None


MESSAGE_FIELD = re.compile(r"\.\s*message\b(?!\s*\()")
MESSAGE_WRITE = re.compile(
    r"\.\s*message\s*(?:\+?=(?!=)|\.\s*(?:truncate|push|push_str|insert|insert_str|replace_range|clear)\s*\()"
)
# The forms of a text that still hold its words.
MESSAGE_VIEW = re.compile(
    r"(?:\s*\.\s*(?:as_str|as_ref|as_bytes|clone|to_owned|to_string|trim|trim_start|trim_end|to_lowercase"
    r"|to_uppercase|to_ascii_lowercase|to_ascii_uppercase|lines|chars)\s*\(\s*\)|\s*\[[^\[\]]*\])*"
)
MESSAGE_SIZE = re.compile(r"\s*\.\s*(?:len|count|is_empty|is_some|is_none)\s*\(")
MESSAGE_TEST = re.compile(
    r"\s*(?:\.\s*(?:contains|starts_with|ends_with|strip_prefix|strip_suffix|r?split\w*|r?find"
    r"|r?matches|r?match_indices|parse|eq|ne|eq_ignore_ascii_case)\b|[=!]=)"
)
MESSAGE_TESTED = re.compile(r"(?:[=!]=|\bmatch\b|\bmatches!\s*\()[&*\s]*$")
MESSAGE_PREDICATE = re.compile(
    r"\.\s*(?:retain|retain_mut|extract_if|dedup_by|dedup_by_key|any|all|filter|find|position|rposition"
    r"|partition|take_while|skip_while|is_some_and|is_none_or)\s*\("
)
MESSAGE_BRANCH = re.compile(r"\b(?:if|while)\b")
MESSAGE_BRANCH_STOP = re.compile(r"[(\[{;]|=>|&&")
MESSAGE_REASON = re.compile(r"^\s*// message-text: (\S.*?)\s*$")


def _receiver_start(code: str, end: int) -> int:
    """Start of the expression whose field stands at ``end`` in masked Rust."""
    index = end
    while True:
        while code[index - 1:index].isspace() or code[index - 1:index] == "?":
            index -= 1
        if code[index - 1:index] in {")", "]"}:
            depth = 0
            while index > 0:
                index -= 1
                depth += (code[index] in ")]}") - (code[index] in "([{")
                if depth == 0:
                    break
        elif not re.match(r"\w", code[index - 1:index]):
            return index
        while re.match(r"\w", code[index - 1:index]):
            index -= 1
        before = index
        while code[before - 1:before].isspace():
            before -= 1
        if code[before - 1:before] == ".":
            index = before - 1
        elif code[before - 2:before] == "::":
            index = before - 2
        elif code[index - 1:index] not in {")", "]"}:
            return index


def _statement(code: str, start: int) -> tuple[int, str]:
    """Offset and text of the statement of masked Rust that holds ``start``."""
    depth = 0
    first = start
    while first > 0:
        char = code[first - 1]
        if char in ")]":
            depth += 1
        elif char in "([":
            depth = max(0, depth - 1)
        elif depth == 0 and char in ";{}":
            break
        first -= 1
    while first < start and code[first].isspace():
        first += 1
    index = start
    while index < len(code):
        char = code[index]
        if char in _OPENERS:
            close = matching_close(code, index)
            if close is None:
                break
            index = close + 1
            if char == "{" and not re.match(r"\s*(?:else\b|[.?;,)])", code[index:index + 32]):
                break
            continue
        if char in ";}":
            break
        index += 1
    return first, code[first:index]


def _condition_spans(code: str) -> list[tuple[int, int]]:
    """The conditions of branches, without their ``let`` operands, and the predicates."""
    spans = []
    for opener in MESSAGE_PREDICATE.finditer(code):
        close = matching_close(code, opener.end() - 1)
        if close is not None:
            spans.append((opener.end(), close))
    for branch in MESSAGE_BRANCH.finditer(code):
        operand = index = branch.end()
        while stop := MESSAGE_BRANCH_STOP.search(code, index):
            if stop[0] in {"(", "["}:
                close = matching_close(code, stop.start())
                if close is None:
                    break
                index = close + 1
                continue
            if re.match(r"\s*let\b", code[operand:stop.start()]) is None:
                spans.append((operand, stop.start()))
            if stop[0] != "&&":
                break
            operand = index = stop.end()
    return spans


def _only_rewrites(statement: str, owner: str) -> bool:
    """True when each effect of ``statement`` is a write of the message of ``owner``."""
    effects = []
    while re.match(r"\s*(?:else\b|if\b)", statement):
        index = 0
        while index < len(statement) and statement[index] != "{":
            close = matching_close(statement, index) if statement[index] in "([" else index
            if close is None:
                return False
            index = close + 1
        close = matching_close(statement, index) if index < len(statement) else None
        if close is None:
            return False
        effects += statement[index + 1:close].split(";")
        statement = statement[close + 1:]
    effects += statement.split(";")
    writes = [(effect, MESSAGE_WRITE.search(effect)) for effect in effects if effect.strip()]
    return all(write is not None and "".join(effect[:write.start()].split()) == owner for effect, write in writes)


def scan_message_decisions(path: Path, source: str, code: str) -> list[Finding]:
    """Reject a decision that reads the words of a loss, a finding or a note."""
    rel = relative_path(path)
    conditions = _condition_spans(code)
    sites: dict[int, int] = {}
    for field in MESSAGE_FIELD.finditer(code):
        start = _receiver_start(code, field.start())
        owner = "".join(code[start:field.start()].split())
        view = MESSAGE_VIEW.match(code, field.end()).end()
        if owner == "self" or MESSAGE_WRITE.match(code, field.start()) or MESSAGE_SIZE.match(code, view):
            continue
        tested = MESSAGE_TEST.match(code, view) or (
            re.match(r"\s*\.", code[view:view + 64]) is None and MESSAGE_TESTED.search(code[max(0, start - 64):start])
        )
        if not tested and not any(first <= start < last for first, last in conditions):
            continue
        first, statement = _statement(code, start)
        if not _only_rewrites(statement, owner):
            sites.setdefault(first, field.end())
    reasons = standalone_markers(source, MESSAGE_REASON)
    findings = []
    used = set()
    for first, site in sites.items():
        line = code.count("\n", 0, site)
        reason = {line - 1, code.count("\n", 0, first) - 1} & reasons.keys()
        used |= reason
        if not reason:
            findings.append(Finding(
                "message_decision", rel, line + 1,
                "The words of a loss or a finding are for its reader. Decide from its code, its entity, "
                "its subjects (LossNote::about) or its fields, or before the note is written. If the read decides "
                "only how the text is shown, or the text is source data, say so in a `// message-text:` comment "
                "on the line above."))
    findings.extend(
        Finding("message_decision", rel, index + 1,
                "Stale message-text reason; put it on the line above a read that this rule reports.")
        for index in reasons.keys() - used)
    return findings


def scan_saturating_arithmetic(path: Path, code: str) -> list[Finding]:
    """Require checked arithmetic with an explicit overflow branch."""
    if "saturating_" not in code:
        return []
    return [Finding(
        "saturating_arithmetic", relative_path(path), code.count("\n", 0, match.start()) + 1,
        "Use checked arithmetic; on overflow return a structured malformed error or parse error in decode code, or a typed error elsewhere.",
    ) for match in re.finditer(
        r"\bsaturating_\w+\b(?=\s*(?:::\s*<[^;{}]*>)?\s*\()|(?<=::)saturating_\w+\b", code
    )]


def integer_limit_default(words: list[str]) -> bool:
    """Recognize a bound expression or a closure returning that bound."""
    words = list(words)
    if words[:1] == ["move"]:
        words = words[1:]
    if words[:1] == ["|"]:
        tokens, _, parents = evaluation_tokens(" ".join(words))
        closing = next((at for at in range(1, len(tokens))
                        if tokens[at][0] == "|" and at not in parents), None)
        if closing is None:
            return False
        words = words[closing + 1:]
        if words[:1] == ["->"]:
            if "{" not in words:
                return False
            words = words[words.index("{"):]
    while len(words) >= 2 and words[0] in {"(", "{"}:
        # Remove only delimiters enclosing the complete expression.
        tokens, local_pairs, _ = evaluation_tokens(" ".join(words))
        if local_pairs.get(0) != len(tokens) - 1:
            break
        words = words[1:-1]
    if words[:1] == ["return"]:
        words = words[1:]
        if words[-1:] == [";"]:
            words = words[:-1]
    bound = "".join(words)
    primitive = r"(?:::)?(?:(?:std|core)::(?:primitive::)?)?[ui](?:8|16|32|64|128|size)"
    return re.fullmatch(r"(?:" + primitive + r"|<" + primitive + r">)::(?:MAX|MIN)", bound) is not None


def scan_integer_clamps(path: Path, code: str) -> list[Finding]:
    """Reject integer-bound defaults in Option and Result combinators."""
    if ("unwrap_or" not in code and "map_or" not in code) or ("MAX" not in code and "MIN" not in code):
        return []
    findings = []
    rel = relative_path(path)
    for match in CLAMP_CALL_HINT.finditer(code):
        opening = match.end() - 1
        close = matching_close(code, opening)
        if close is None:
            continue
        snippet = code[opening + 1:close]
        if "MAX" not in snippet and "MIN" not in snippet:
            continue
        tokens, pairs, parents = evaluation_tokens(code[match.start():close + 1])
        words = [token[0] for token in tokens]
        call_open = evaluation_call_open(words, 0)
        if call_open is None or call_open not in pairs:
            continue
        end = pairs[call_open]
        argument_start = call_open + 1
        if words[argument_start:argument_start + 1] == ["move"]:
            argument_start += 1
        if words[argument_start:argument_start + 1] == ["|"]:
            closing = next((at for at in range(argument_start + 1, end)
                            if words[at] == "|" and parents.get(at) == call_open), None)
            if closing is None:
                continue
            argument_start = closing + 1
        for argument_end in range(argument_start, end):
            if words[argument_end] == "," and parents.get(argument_end) == call_open:
                end = argument_end
                break
        if integer_limit_default(words[call_open + 1:end]):
            findings.append(Finding(
                "integer_clamp", rel, code.count("\n", 0, match.start()) + 1,
                "Use an exact conversion or an explicit refusal branch; represent a missing bound as Option instead of an integer limit.",
            ))
    return findings


CONVERSION_EXPECTATION = {
    "clippy::as_conversions", "clippy::cast_possible_truncation",
    "clippy::cast_precision_loss", "clippy::cast_sign_loss",
}


def scan_lint_suppressions(path: Path, source: str, code: str) -> list[Finding]:
    """Keep lint suppressions in tests and designated modules."""
    if "#" not in code or LINT_SUPPRESSION_HINT.search(code) is None:
        return []
    findings = []
    rel = relative_path(path)
    admitted_conversion = False
    admitted_serde_erase = False
    admitted_test_support = False
    admitted_registry = False
    cursor = 0
    depth = 0
    scan_pos = 0
    while match := ANY_ATTRIBUTE.search(code, cursor):
        start = match.start()
        end = attribute_end(code, start)
        if end is None:
            break
        cursor = end
        # Check for inner `#![` form directly before `[`.
        attr_body = code[start:end]
        if LINT_SUPPRESSION_HINT.search(attr_body) is None:
            continue
        # Only track enclosing brace/paren/bracket depth when we actually hit a suppression candidate.
        for ch in code[scan_pos:start]:
            if ch in "([{":
                depth += 1
            elif ch in ")]}" and depth > 0:
                depth -= 1
        scan_pos = start
        inner = code[start + 1:start + 2] == "!" or (
            code[start + 1:start + 2].isspace() and attr_body.lstrip()[1:].lstrip().startswith("!")
        )
        # Re-read the slice with `!` included when it is `#![...]`.
        tokens, pairs, parents = evaluation_tokens(attr_body)
        words = [token[0] for token in tokens]
        opening = 2 if inner else 1
        if words[opening:opening + 1] != ["["] or opening not in pairs:
            continue
        attr_end = pairs[opening]
        suppressions = [at for at in range(opening + 1, attr_end)
                        if words[at] in {"allow", "expect"} and words[at + 1:at + 2] == ["("]]
        production_suppressions = []
        for suppression in suppressions:
            ancestor = parents.get(suppression)
            test_only = False
            while ancestor is not None and ancestor != opening:
                if ancestor > 0 and words[ancestor - 1] == "cfg_attr":
                    condition_end = next((at for at in range(ancestor + 1, pairs[ancestor])
                                          if words[at] == "," and parents.get(at) == ancestor), None)
                    if condition_end is not None:
                        condition = "".join(words[ancestor + 1:condition_end])
                        if attr_is_test_cfg("#[cfg(" + condition + ")]", masked=True):
                            test_only = True
                            break
                ancestor = parents.get(ancestor)
            if not test_only:
                production_suppressions.append(suppression)
        if not production_suppressions:
            continue
        allowed = False
        if (rel == "crates/cadmpeg-test-support/src/lib.rs"
                and not admitted_test_support and inner and depth == 0
                and words[opening + 1:attr_end] == [
                    "allow", "(", "clippy", "::", "expect_used", ",",
                    "clippy", "::", "unwrap_used", ",", "clippy", "::", "panic", ")",
                ]):
            allowed = True
            admitted_test_support = True
        if (rel in GENERATED_DIALECT_PATHS
                and not admitted_registry and inner and depth == 0
                and words[opening + 1:attr_end] == ["expect", "(", "dead_code", ")"]):
            allowed = True
            admitted_registry = True
        if (rel == "crates/cadmpeg-core/src/convert.rs"
                and not admitted_conversion and inner and depth == 0
                and words[opening + 1:opening + 3] == ["expect", "("]):
            attribute = attr_body[tokens[opening].end():tokens[attr_end].start()]
            lints = set(re.findall(r"clippy\s*::\s*([A-Za-z_]\w*)", attribute))
            lints = {"clippy::" + lint for lint in lints}
            remaining = re.sub(r"clippy\s*::\s*[A-Za-z_]\w*", "", attribute)
            remaining = re.sub(r"reason\s*=", "", remaining)
            remaining = re.sub(r"[\s,()]|expect", "", remaining)
            raw = source[start + tokens[opening].end():start + tokens[attr_end].start()]
            reason = re.search(r'reason\s*=\s*"([^"\n]*)"', raw)
            allowed = (lints == CONVERSION_EXPECTATION and not remaining
                       and reason is not None and bool(reason[1].strip())
                       and len(production_suppressions) == 1)
            admitted_conversion = allowed
        if (rel == "crates/cadmpeg-core/src/serde_erase.rs"
                and not admitted_serde_erase and not inner and depth == 0
                and words[opening + 1:opening + 3] == ["expect", "("]):
            attribute = attr_body[tokens[opening].end():tokens[attr_end].start()]
            lints = {"clippy::" + lint for lint in re.findall(r"clippy\s*::\s*([A-Za-z_]\w*)", attribute)}
            remaining = re.sub(r"clippy\s*::\s*[A-Za-z_]\w*", "", attribute)
            remaining = re.sub(r"reason\s*=", "", remaining)
            remaining = re.sub(r"[\s,()]|expect", "", remaining)
            raw = source[start + tokens[opening].end():start + tokens[attr_end].start()]
            reason = re.search(r'reason\s*=\s*"([^"\n]*)"', raw)
            allowed = (lints == {"clippy::disallowed_macros"} and not remaining
                       and reason is not None and bool(reason[1].strip())
                       and len(production_suppressions) == 1)
            admitted_serde_erase = allowed
        if not allowed:
            findings.append(Finding(
                "lint_suppression", rel, code.count("\n", 0, start) + 1,
                "Fix the lint instead of suppressing it; tests and designated module exceptions are exempt.",
            ))
    return findings


WRAPPING_CALL = re.compile(r"\bwrapping_\w+\s*(?:::\s*<[^;{}]*>)?\s*\(")
WRAPPING_MARKER = re.compile(r"^\s*// wrapping-exception: (\S.*?)\s*$")


def scan_wrapping_arithmetic(path: Path, source: str, code: str) -> list[Finding]:
    """Admit one format-defined modular operation per local reason."""
    if "wrapping" not in source:
        return []
    findings = []
    markers = standalone_markers(source, WRAPPING_MARKER) if "wrapping-exception:" in source else {}
    if not markers and "wrapping_" not in code:
        return []
    # Mark comment positions with identifiers before masking test items. This
    # keeps test-only markers out of stale-marker checks without parsing Rust twice per marker.
    if markers:
        probe = source.splitlines(keepends=True)
        for index in markers:
            probe[index] = _blank_preserving_newlines(probe[index]).replace(" ", "x")
        active, _ = production_source("".join(probe))
        active_lines = active.splitlines()
        markers = {index: reason for index, reason in markers.items() if active_lines[index].strip()}
    calls_by_line: dict[int, int] = {}
    for match in WRAPPING_CALL.finditer(code):
        index = code.count("\n", 0, match.start())
        calls_by_line[index] = calls_by_line.get(index, 0) + 1
    for index in markers:
        if calls_by_line.get(index + 1, 0) != 1:
            findings.append(Finding(
                "wrapping_exception", relative_path(path), index + 1,
                "Stale wrapping exception; annotate exactly one modular call on the next line.",
            ))
    for index, count in calls_by_line.items():
        if index - 1 in markers and count == 1:
            continue
        for _ in range(count):
            findings.append(Finding(
                "wrapping_arithmetic", relative_path(path), index + 1,
                "Use checked arithmetic; format-defined modular arithmetic requires a standalone wrapping-exception reason on the preceding line.",
            ))
    return findings


PORTABLE_MATH_ROOTS = (
    "crates/cadmpeg-check/src/",
    "crates/cadmpeg-codec-usd/src/",
    "crates/cadmpeg-ir/src/",
    "crates/cadmpeg-tessellate/src/",
)
PLATFORM_LIBM_NAMES = (
    r"(?:sin|cos|sin_cos|tan|asin|acos|atan|atan2|sinh|cosh|tanh|asinh|acosh|atanh"
    r"|exp|exp2|exp_m1|ln|ln_1p|log|log2|log10|powf|hypot|cbrt)"
)
PLATFORM_LIBM_CALL = re.compile(
    r"\.\s*" + PLATFORM_LIBM_NAMES + r"\s*\(|\bf64\s*::\s*" + PLATFORM_LIBM_NAMES + r"\b"
)


def scan_patterns(path: Path, source: str) -> list[Finding]:
    """Inspect each source pattern once and report its location."""
    rel = relative_path(path)
    crate_match = re.match(r"crates/([^/]+)/src/(.*)", rel)
    codec = crate_match if crate_match is not None and _is_codec_crate(crate_match[1]) else None
    need_saturating = "saturating_" in source
    need_wrapping = "wrapping" in source and (
        "wrapping-exception:" in source or "wrapping_" in source
    )
    need_lint = "#" in source and LINT_SUPPRESSION_HINT.search(source) is not None
    need_libm = rel.startswith(PORTABLE_MATH_ROOTS) and PLATFORM_LIBM_CALL.search(source) is not None
    need_writer = codec is not None and (codec[2] == "writer.rs" or codec[2].startswith("writer/")) and ("ExpressionDialect" in source or '"' in source)
    need_namespace = codec is not None and ("_any" in source or "FORMAT" in source or "path" in source)
    need_measure = codec is not None and not rel.startswith(MEASUREMENT_WRITER_ROOT) and "cadmpeg_measure" in source
    need_size = source.count("\n") + source.count("\r") + 1 > PRODUCTION_LINE_LIMIT
    need_endian = "endian-exception:" in source or (
        ("from_le_bytes" in source or "from_be_bytes" in source) and FROM_ENDIAN.search(source) is not None
    )
    need_discard = rel not in DISCARD_EXEMPT_FILES and (
        "discarded-value:" in source or ("let" in source and "_" in source and DISCARD.search(source) is not None)
    )
    need_clamp = False
    if ("unwrap_or" in source or "map_or" in source) and ("MAX" in source or "MIN" in source):
        if "/*" in source:
            need_clamp = True
        else:
            for cm in CLAMP_CALL_HINT.finditer(source):
                cc = matching_close(source, cm.end() - 1)
                if cc is not None:
                    snip = source[cm.end():cc]
                    if "MAX" in snip or "MIN" in snip:
                        need_clamp = True
                        break
    need_tolerance = (
        ("1e-" in source or "1E-" in source or "0e-" in source or "0E-" in source)
        and BARE_TOLERANCE.search(source) is not None
    )
    need_message = (
        ".message" in source or "message-text:" in source
    ) and not rel.startswith("crates/cadmpeg-test-support/")
    need_vec = False
    if "vec!" in source:
        if "/*" in source or '"' in source or "'" in source or "//" in source:
            # Fast check: only run production_source if a raw vec![...; count] looks non-literal/non-len.
            # Note: strings/comments inside vec![...] could contain ';', so check raw repeats conservatively.
            for _, count in iter_vec_repeats(source):
                if not VEC_REPEAT_LITERAL.fullmatch(count) and not EXISTING_LEN_REPEAT.fullmatch(count):
                    need_vec = True
                    break
        else:
            for _, count in iter_vec_repeats(source):
                if not VEC_REPEAT_LITERAL.fullmatch(count) and not EXISTING_LEN_REPEAT.fullmatch(count):
                    need_vec = True
                    break
    if not (
        need_saturating or need_wrapping or need_lint or need_libm or need_writer
        or need_namespace or need_measure or need_size or need_endian or need_discard
        or need_clamp or need_tolerance or need_vec or need_message
    ):
        return []
    code, size = production_source(source)
    findings = scan_saturating_arithmetic(path, code) if need_saturating else []
    if need_wrapping:
        findings.extend(scan_wrapping_arithmetic(path, source, code))
    if need_lint:
        findings.extend(scan_lint_suppressions(path, source, code))

    def report(rule: str, line: int, message: str) -> None:
        findings.append(Finding(rule, rel, line, message))

    if need_libm:
        for match in PLATFORM_LIBM_CALL.finditer(code):
            report("platform_libm", code.count("\n", 0, match.start()) + 1,
                   "Call the cadmpeg_ir::math::portable::Portable method; the platform's libm gives another result on another target.")

    if codec is not None:
        if need_writer and ("ExpressionDialect" in code or '"' in source):
            findings.extend(scan_writer_semantics(path, source, code, _codec_format(codec[1])))
        if need_namespace:
            findings.extend(scan_native_ownership(rel, source, code, codec[1]))

    if need_measure and "cadmpeg_measure" in code:
        for use in re.finditer(r"\bcadmpeg_measure\b", code):
            report("measurement_use", code.count("\n", 0, use.start()) + 1,
                   f"Codec production code uses cadmpeg_measure only under {MEASUREMENT_WRITER_ROOT}; "
                   "a decoder selects its layout, carrier and interpretation from format semantics.")

    if need_size:
        layout_source = re.match(
            r"// SPDX-License-Identifier: Apache-2\.0\n"
            r"//! Byte-offset and value constants generated from `(docs/layouts/[A-Za-z0-9_-]+\.toml)`\.\n",
            source,
        )
        generated_layout = (
            path.name == "layout.rs"
            and layout_source is not None
            and (ROOT / layout_source[1]).is_file()
            and re.search(r"\b(?:fn|impl|struct|enum|trait|static|use|include|macro_rules)\b", code) is None
        )
        line_limit = GENERATED_LAYOUT_LINE_LIMIT if generated_layout else PRODUCTION_LINE_LIMIT
        if size > line_limit:
            report("production_size", 1,
                   f"Production file has {size} lines excluding cfg(test) items; limit is {line_limit}.")

    lines = None
    if need_endian:
        markers = endian_markers(source) if "endian-exception:" in source else {}
        if markers or "from_le_bytes" in code or "from_be_bytes" in code:
            lines = code.splitlines()
            for index, reason in markers.items():
                following = lines[index + 1] if index + 1 < len(lines) else ""
                if reason not in ENDIAN_EXCEPTIONS or len(FROM_ENDIAN.findall(following)) != 1:
                    report("endian_exception", index + 1, "Unknown or stale endian exception; annotate exactly one call on the next line.")
            for index, line in enumerate(lines):
                calls = list(FROM_ENDIAN.finditer(line))
                if markers.get(index - 1) in ENDIAN_EXCEPTIONS:
                    calls = calls[1:]
                for _ in calls:
                    report("unapproved_endian_read", index + 1, "Use a bounded View read; reconstructed scalars and packed color ordering require a local endian exception.")

    if need_discard:
        discards = discard_markers(source) if "discarded-value:" in source else {}
        if discards or DISCARD.search(code) is not None:
            if lines is None:
                lines = code.splitlines()
            for index in discards:
                following = lines[index + 1] if index + 1 < len(lines) else ""
                if len(DISCARD.findall(following)) != 1:
                    report("discarded_value", index + 1,
                           "Stale discarded-value reason; state exactly one `let _ =` on the next line.")
            for index, line in enumerate(lines):
                sites = list(DISCARD.finditer(line))
                if index - 1 in discards:
                    sites = sites[1:]
                for _ in sites:
                    report("discarded_value", index + 1,
                           "This `let _ =` drops a computed value. Thread its refusal, delete the binding, or state why the answer has no reader in a `// discarded-value:` comment on the line above.")

    if need_clamp:
        findings.extend(scan_integer_clamps(path, code))
    if need_message:
        findings.extend(scan_message_decisions(path, source, code))
    if need_tolerance and ("1e-" in code or "1E-" in code or "0e-" in code or "0E-" in code):
        matches = list(BARE_TOLERANCE.finditer(code))
        if matches:
            declarations = {match.end() for match in NAMED_TOLERANCE_DECL.finditer(code)}
            for match in matches:
                if match.start() not in declarations:
                    report("bare_tolerance", code.count("\n", 0, match.start()) + 1,
                           "Give the tolerance a module-local constant name that states its intent.")
    if need_vec and "vec!" in code:
        for offset, count in iter_vec_repeats(code):
            if not VEC_REPEAT_LITERAL.fullmatch(count) and not EXISTING_LEN_REPEAT.fullmatch(count):
                report("unchecked_vec_repeat", code.count("\n", 0, offset) + 1,
                       "Allocate a repeat whose count is not a literal or an existing collection length with DecodeContext::alloc_filled, after View::counted or bounded_len validates the count.")
    return findings


def scan_native_ownership(rel: str, source: str, code: str, crate: str) -> list[Finding]:
    """Find what `NativeToken` cannot refuse: the any-namespace accessors, and a foreign FORMAT."""
    findings: list[Finding] = []

    def report(offset: int, message: str) -> None:
        findings.append(Finding(
            "foreign_native_namespace", rel, code.count("\n", 0, offset) + 1, message))

    for match in NATIVE_ESCAPE.finditer(code):
        report(match.start(), f"`{match[0]}` reaches any codec's records; a codec reads its own "
               "with `Native::own` and the `NativeToken` its backend method receives.")
    for match in BACKEND_FORMAT.finditer(code):
        own = OWN_BACKEND_FORMAT.fullmatch("".join(match[1].split()))
        if own is None or (own[1] == "SolidcraftCodec" and crate != "cadmpeg-codec-solidcraft"):
            report(match.start(), "FORMAT selects the native namespace of a backend's token; take it "
                   "from the FORMAT constant of the codec's own dialect registry.")
    for match in FORMAT_MODULE.finditer(code):
        for attribute in re.finditer(r"\bpath\s*=", match[1]):
            offset = match.start(1) + attribute.end()
            value = PATH_VALUE.match(source, offset)
            if match[2] == "dialect" or value is None or value[1] != "dialect/registry_ids.rs":
                report(offset, f"`#[path]` moves `mod {match[2]}`, which declares the codec's FORMAT, "
                       "to another file.")
    return findings


def source_format_before(words: list[str], end: int) -> bool:
    if words[end - 4:end] in ([".", "as_str", "(", ")"], [".", "as_ref", "(", ")"]):
        end -= 4
    if words[end - 2:end] == ["(", ")"]:
        end -= 2
    return words[end - 3:end] == ["source", ".", "format"]


def source_format_after(words: list[str], start: int) -> bool:
    while words[start + 1:start + 2] == ["."]:
        if words[start:start + 3] == ["source", ".", "format"]:
            return True
        start += 2
    return False


def writer_literal_test(
    words: list[str], pairs: dict[int, int], parents: dict[int, int], index: int, qualified: bool,
) -> bool:
    """The masked literal falls in the gap immediately before token `index`."""
    start = end = index
    if (start >= 3 and words[start - 3] in {"codec_id", "codec_name"}
            and words[start - 2:start] == ["!", "("] and end - 1 in pairs):
        start = evaluation_expression_start(words, pairs, start - 3)
        end = pairs[end - 1] + 1
    if words[start - 1:start] == ["&"]:
        start -= 1

    if words[start - 2:start] in (["=", "="], ["!", "="]):
        return qualified or source_format_before(words, start - 2)
    if words[end:end + 2] in (["=", "="], ["!", "="]):
        return qualified or source_format_after(words, end + 2)
    if (start >= 3 and words[start - 3] == "." and words[start - 1] == "("
            and words[start - 2] in {"eq", "ne", "eq_ignore_ascii_case", "starts_with", "strip_prefix"}):
        return qualified or source_format_before(words, start - 3)

    # A tuple or variant can enclose a literal in a pattern.
    opening = parents.get(end)
    while opening in pairs and words[opening] == "(":
        previous = words[opening - 1] if opening else ""
        if previous == "!" or (previous.isidentifier() and previous.islower() and previous != "let"):
            break
        start = opening
        if previous[:1].isupper():
            start = evaluation_expression_start(words, pairs, opening - 1)
        end = pairs[opening] + 1
        opening = parents.get(end)
    if words[start - 1:start] == ["let"] and words[end:end + 1] == ["="]:
        return qualified or source_format_after(words, end + 1)
    if opening is None:
        return False
    if words[opening - 2:opening] == ["matches", "!"]:
        comma = next((i for i in range(opening + 1, start)
                      if words[i] == "," and parents.get(i) == opening), None)
        return (comma is not None and "if" not in words[comma:start]
                and (qualified or source_format_before(words, comma)))
    if words[opening] == "{" and words[end:end + 1] in (["=>"], ["if"], ["|"]):
        return qualified or source_format_before(words, opening)
    return False


def scan_writer_semantics(path: Path, source: str, code: str, target: str | None) -> list[Finding]:
    findings = []

    def report(offset: int, owner: str) -> None:
        findings.append(Finding(
            "foreign_codec_semantics", relative_path(path), code.count("\n", 0, offset) + 1,
            f"Move {owner} interpretation to its decoder. Lower portable CADIR in the writer "
            "or use the specified fallback (CADIR §§3.4, 5.13).",
        ))

    for match in re.finditer(r"\bExpressionDialect\s*::\s*(\w+|\{[^{}]*\})", code):
        for variant in re.finditer(r"(?:^|[,{])\s*(\w+)", match[1]):
            owner = EXPRESSION_FORMAT_ALIASES.get(variant[1], variant[1].lower())
            if owner != target and owner in CODEC_FORMATS.values():
                report(match.start(1) + variant.start(1), owner)

    tokens, pairs, parents = evaluation_tokens(code)
    words = [token[0] for token in tokens]
    excluded = test_only_spans(mask_rust_non_code(source))
    for start, end in rust_non_code_spans(source):
        literal = re.match(r'(?:r#*)?"([a-z0-9]+)(:|"#*\Z)', source[start:end])
        if not literal or literal[1] == target or literal[1] not in CODEC_FORMATS.values():
            continue
        if any(left <= start < right for left, right in excluded):
            continue
        index = bisect_right(tokens, start, key=lambda token: token.start())
        if writer_literal_test(words, pairs, parents, index, literal[2] == ":"):
            report(start, literal[1])
    return findings


def scan_placement(sources: dict[Path, str], target_paths: tuple[Path, ...] | None = None) -> list[Finding]:
    """Walk test ownership once, including standard and explicit module paths."""
    findings = []
    scanned_tests: set[Path] = set()

    def report(rule: str, path: Path, line: int, message: str) -> None:
        findings.append(Finding(rule, relative_path(path), line, message))

    def scan_test(path: Path) -> None:
        path = path.resolve()
        if path in scanned_tests:
            return
        scanned_tests.add(path)
        if path not in sources:
            sources[path] = path.read_text(encoding="utf-8", errors="replace")
        text = sources[path]
        size = line_count(text)
        if structural_test_kind(path) != "golden" and size > TEST_LINE_LIMIT:
            report("test_size", path, 1, f"Test file has {size} lines; limit is {TEST_LINE_LIMIT}.")
        scan_block(text, path, child_module_dir(path), True, False, False, 0)

    def scan_block(
        text: str, path: Path, child_dir: Path, file_test: bool,
        parent_test: bool, counted_inline: bool, line_offset: int,
    ) -> None:
        if "mod" not in text or MOD_DECL_ML.search(text) is None:
            return
        lines = text.splitlines(keepends=True)
        # Skip inline mod bodies already descended into by tracking line cursor.
        next_line = 0
        prev_pos = 0
        cur_line = 0
        for match in MOD_DECL_ML.finditer(text):
            cur_line += text.count("\n", prev_pos, match.start())
            prev_pos = match.start()
            mod_line = cur_line
            if mod_line < next_line:
                continue
            module_name, marker = match.groups()
            attrs, attr_start = _preceding_attributes(lines, mod_line)
            explicit_path = None
            for attr in attrs:
                explicit_path = path_attr_target(attr) or explicit_path
            module_test = file_test or parent_test or any(attr_is_test_cfg(attr) for attr in attrs)
            if explicit_path is not None and module_test:
                report("test_path_include", path, line_offset + attr_start + 1,
                       f"Test module uses #[path = {explicit_path!r}]; use its owning module's standard path.")
            if marker == ";":
                target = resolve_module_target(path, child_dir, module_name, explicit_path)
                if target is not None and (module_test or structural_test_kind(target) is not None):
                    scan_test(target)
                next_line = mod_line + 1
                continue
            end = find_matching_brace_end(lines, mod_line)
            block = "".join(lines[mod_line:end + 1])
            opening, closing = block.find("{"), block.rfind("}")
            body = block[opening + 1:closing] if opening >= 0 and closing > opening else ""
            nested_counted = counted_inline
            if module_test and not file_test and not counted_inline:
                size = line_count("".join(lines[attr_start:end + 1]))
                if size > TEST_LINE_LIMIT:
                    report("test_size", path, line_offset + attr_start + 1,
                           f"Inline test module {module_name} has {size} lines; limit is {TEST_LINE_LIMIT}.")
                nested_counted = True
            scan_block(body, path, child_dir / module_name, file_test, module_test,
                       nested_counted, line_offset + mod_line + block[:opening + 1].count("\n"))
            next_line = end + 1

    paths = sorted(target_paths) if target_paths is not None else sorted(sources)
    for path in paths:
        if is_crate_root_tests_rs(path):
            report("crate_root_tests", path, 1, "Declare unit tests under their production owners, not src/tests.rs.")
        if structural_test_kind(path) is not None:
            scan_test(path)
    for path in paths:
        if is_production_rs(path) and path not in scanned_tests:
            scan_block(sources[path], path, child_module_dir(path), False, False, False, 0)
    return findings


# A module-level item at column zero. An associated item, a struct field and an
# enum variant are indented, so the anchor alone keeps them out of the rule.
PATH_ONLY_ITEM = re.compile(
    r"^pub\s*\(\s*(?P<scope>[^)]*?)\s*\)\s+"
    r"(?:(?:unsafe|async|extern\s+\"[^\"]*\")\s+)*"
    r"(?:fn|const|static)\b"
)
REEXPORT_USE = re.compile(r"^[^\S\n]*pub(?:\s*\([^)]*\))?\s+use\s+(?P<path>[^;]*);", re.MULTILINE)
IDENTIFIER = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


def narrower_scope(left: tuple[str, ...], right: tuple[str, ...]) -> tuple[str, ...]:
    """Whichever of two module paths lies inside the other."""
    return left if len(left) >= len(right) else right


def spelled_scope(parent: tuple[str, ...], text: str) -> tuple[str, ...] | None:
    """The module a restriction written inside ``parent`` names, or None for bare `pub`."""
    text = text.strip()
    if text == "crate":
        return ()
    if text == "self":
        return parent
    if text == "super":
        return parent[:-1]
    if text.startswith("in "):
        segments = tuple(part.strip() for part in text[3:].split("::") if part.strip())
        if segments[:1] == ("crate",):
            return segments[1:]
        if segments[:1] == ("self",):
            return parent + segments[1:]
        if segments[:1] == ("super",):
            return parent[:-1] + segments[1:]
        return segments
    return None


MOD_DECL_VIS_ML = re.compile(
    r"^[^\S\n]*(?:(?P<vis>pub)(?:\s*\((?P<scope>[^)]*)\))?\s+)?mod\s+"
    r"(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*(?P<marker>;|\{)",
    re.MULTILINE,
)


def module_scopes(crate_root: Path) -> list[tuple[Path, tuple[str, ...], tuple[str, ...]]]:
    """Every file module of one crate, with the module subtree that can name it.

    ``scope`` is the widest module from which a path naming the module can be
    written. The crate root has the whole crate. A child declared ``pub``
    inherits its parent's scope, ``pub(crate)`` widens to the whole crate, and a
    declaration with no marker caps the child at the parent, because no outside
    module can spell the parent's private child.
    """
    modules: list[tuple[Path, tuple[str, ...], tuple[str, ...]]] = []
    seen: set[Path] = set()

    def walk(path: Path, module: tuple[str, ...], scope: tuple[str, ...]) -> None:
        path = path.resolve()
        if path in seen:
            return
        seen.add(path)
        modules.append((path, module, scope))
        text = source_text(path)
        if "mod" not in text or MOD_DECL_VIS_ML.search(text) is None:
            return
        lines = text.splitlines(keepends=True)
        body(path, text, lines, 0, len(lines), child_module_dir(path), module, scope)

    def body(
        path: Path, text: str, lines: list[str], index: int, end: int,
        child_dir: Path, module: tuple[str, ...], scope: tuple[str, ...],
    ) -> None:
        if "mod" not in text or MOD_DECL_VIS_ML.search(text) is None:
            return
        next_line = index
        prev_pos = 0
        cur_line = index
        for match in MOD_DECL_VIS_ML.finditer(text):
            cur_line += text.count("\n", prev_pos, match.start())
            prev_pos = match.start()
            mod_line = cur_line
            if mod_line < next_line or mod_line >= end:
                continue
            pending, _ = _preceding_attributes(lines, mod_line)
            test_gated = any(attr_is_test_cfg(attr) for attr in pending)
            child = module + (match.group("name"),)
            if match.group("vis") is None:
                child_scope = module
            else:
                spelled = spelled_scope(module, match.group("scope") or "")
                child_scope = scope if spelled is None else narrower_scope(scope, spelled)
            if match.group("marker") == "{":
                stop = find_matching_brace_end(lines, mod_line) + 1
                if not test_gated:
                    inner = "".join(lines[mod_line + 1:stop])
                    body(path, inner, lines, mod_line + 1, stop,
                         child_dir / match.group("name"), child, child_scope)
                next_line = stop
                continue
            next_line = mod_line + 1
            if test_gated:
                continue
            explicit = None
            for attr in pending:
                explicit = path_attr_target(attr) or explicit
            target = resolve_module_target(path, child_dir, match.group("name"), explicit)
            if target is not None:
                walk(target, child, child_scope)

    walk(crate_root, (), ())
    return modules


def scan_module_visibility(sources: dict[Path, str], crate_dirs: tuple[Path, ...] | None = None, reexport_rg: set[Path] | None = None) -> list[Finding]:
    """Report a module-level item claiming more reach than its module can grant.

    A module whose declaration chain caps it below the crate root cannot be named
    from outside that cap, so no code outside the cap can write a path to the
    items it declares. A `pub(crate)` marker on such an item therefore spells
    reach the module already denies, and the honest marker is the narrower one
    its readers need.

    The rule covers a module-level `fn`, `const` or `static` only. Those are
    reachable by path alone, so the module's cap is the whole story. An
    associated item, a struct field and an enum variant are reachable on a value
    obtained outside the module, with no path written, and a type is subject to
    the private-interface rule when a wider signature names it; for all of those
    the compiler can require the wider marker, and the check would report a
    marker the build needs. Those forms stay outside the rule rather than in an
    exemption list.

    An item re-exported upward keeps the reach the re-export grants, so a module
    named by any non-private `use` in its crate is outside the rule as well.
    """
    findings: list[Finding] = []
    if reexport_rg is None and len(sources) >= 128:
        reexport_rg = _rg_matching_files(
            ("crates",), r"(?m)^[^\S\n]*pub(?:\s*\([^)]*\))?\s+use\s+[^;]*;", multiline=True
        )
    crates = crate_dirs if crate_dirs is not None else tuple(sorted(ROOT.glob("crates/*")))
    for crate_dir in crates:
        roots = [crate_dir / "src" / name for name in ("lib.rs", "main.rs")]
        roots = [root for root in roots if root.is_file()]
        if not roots:
            continue
        reexported: set[str] = set()
        if reexport_rg is not None:
            crate_src = (crate_dir / "src").resolve()
            cand_paths = sorted(
                path for path in reexport_rg
                if path.suffix == ".rs" and crate_src in path.parents
            )
        else:
            cand_paths = sorted(crate_dir.glob("src/**/*.rs"))
        for path in cand_paths:
            if path not in sources:
                sources[path] = path.read_text(encoding="utf-8", errors="replace")
            if reexport_rg is None and not REEXPORT_USE.search(sources[path]):
                continue  # masking is the expensive step; skip a file with no candidate.
            for match in REEXPORT_USE.finditer(mask_rust_non_code(sources[path])):
                reexported.update(IDENTIFIER.findall(match.group("path")))
        for root in roots:
            for path, module, scope in module_scopes(root):
                if not scope or not is_production_rs(path) or module[-1] in reexported:
                    continue
                if path not in sources:
                    sources[path] = path.read_text(encoding="utf-8", errors="replace")
                raw = sources[path]
                if PATH_ONLY_HINT.search(raw) is None:
                    continue
                code, _ = production_source(raw)
                if PATH_ONLY_HINT.search(code) is None:
                    continue
                for number, line in enumerate(code.splitlines(), start=1):
                    match = PATH_ONLY_ITEM.match(line)
                    if match is None:
                        continue
                    granted = spelled_scope(module, match.group("scope"))
                    if granted is None:
                        continue
                    if len(granted) >= len(scope) or scope[:len(granted)] != granted:
                        continue
                    findings.append(Finding(
                        "overwide_module_visibility", relative_path(path), number,
                        f"Module `{'::'.join(module)}` can be named only inside "
                        f"`crate::{'::'.join(scope)}`; this marker spells wider reach "
                        "than the module grants.",
                    ))
    return findings


# An absolute filesystem path of an authoring machine is corpus provenance and
# must not be checked in. A URL path segment is not one: it follows a host name,
# so the character before the segment is alphanumeric.
AUTHORING_PATH_PREFIXES = ("/home/", "/Users/", "/root/", "/work/", "/side")
AUTHORING_PATH = re.compile(
    r"(?<![0-9A-Za-z])(?:"
    + "|".join(re.escape(prefix) for prefix in AUTHORING_PATH_PREFIXES)
    + r")[0-9A-Za-z._/-]+/"
)
# Sources, documents and the recorded-evidence triple a check leaves behind: the
# command line, its saved output and its exit status. A recorded command line and
# a saved log carry an authoring path as readily as a source file does.
AUTHORING_PATH_TEXT_SUFFIXES = frozenset(
    {".rs", ".json", ".md", ".toml", ".txt", ".py", ".sh", ".command", ".log", ".exit"}
)
AUTHORING_PATH_ROOTS = ("crates", "docs")


def _rg_matching_files(
    targets: tuple[str, ...],
    pattern: str,
    *,
    fixed: bool = False,
    multiline: bool = False,
    globs: tuple[str, ...] = ("*.rs",),
) -> set[Path] | None:
    """Return resolved paths matching ``pattern`` via ripgrep, or ``None`` if unavailable."""
    rg = shutil.which("rg")
    if rg is None:
        return None
    existing = [str(ROOT / target) for target in targets if (ROOT / target).exists()]
    if not existing:
        return set()
    command = [rg, "--no-config", "-l", "-0"]
    for glob in globs:
        command.extend(("-g", glob))
    if multiline:
        command.append("-U")
    command.extend(("-F" if fixed else "-e", pattern))
    command.extend(existing)
    result = subprocess.run(command, capture_output=True, text=True, errors="replace")
    if result.returncode not in (0, 1):
        return None
    return {Path(entry).resolve() for entry in result.stdout.split("\0") if entry}


def _rg_matching_lines(
    target: Path,
    pattern: str,
    *,
    fixed: bool = False,
    globs: tuple[str, ...] = ("*.rs",),
) -> list[tuple[Path, int, str]] | None:
    """Return ``(resolved_path, 1-based line, text)`` matches via ripgrep, or ``None``."""
    rg = shutil.which("rg")
    if rg is None or not target.exists():
        return None
    command = [rg, "--no-config", "--no-heading", "--with-filename", "--line-number", "--color", "never"]
    for glob in globs:
        command.extend(("-g", glob))
    command.extend(("-F" if fixed else "-e", pattern, str(target)))
    result = subprocess.run(command, capture_output=True, text=True, errors="replace")
    if result.returncode not in (0, 1):
        return None
    rows: list[tuple[Path, int, str]] = []
    for line in result.stdout.splitlines():
        parts = line.split(":", 2)
        if len(parts) == 3 and parts[1].isdigit():
            rows.append((Path(parts[0]).resolve(), int(parts[1]), parts[2]))
    return rows


AUTHORING_PATH_RG = r"(?:/home/|/Users/|/root/|/work/|/side)[0-9A-Za-z._/-]+/"


def scan_authoring_paths(sources: dict[Path, str] | None = None) -> list[Finding]:
    """Report every checked-in absolute path of an authoring machine."""
    findings: list[Finding] = []
    rg_hits = _rg_matching_files(
        AUTHORING_PATH_ROOTS,
        AUTHORING_PATH_RG,
        globs=tuple(f"*{suffix}" for suffix in sorted(AUTHORING_PATH_TEXT_SUFFIXES)),
    )
    if rg_hits is not None:
        # Restrict strictly to files directly under AUTHORING_PATH_ROOTS matching allowed suffixes.
        entries = sorted(
            path for path in rg_hits
            if path.is_file() and path.suffix in AUTHORING_PATH_TEXT_SUFFIXES
        )
    else:
        entries = []
        for root in AUTHORING_PATH_ROOTS:
            base = ROOT / root
            if not base.is_dir():
                continue
            for directory, dirs, files in os.walk(base):
                dirs.sort()
                for name in sorted(files):
                    if os.path.splitext(name)[1] in AUTHORING_PATH_TEXT_SUFFIXES:
                        entries.append(Path(directory) / name)
        entries.sort()
    for path in entries:
        text = sources.get(path.resolve()) if sources is not None and path.suffix == ".rs" else None
        if text is None:
            text = source_text(path)
        if not any(prefix in text for prefix in AUTHORING_PATH_PREFIXES):
            continue
        if not AUTHORING_PATH.search(text):
            continue
        for number, line in enumerate(text.splitlines(), start=1):
            for match in AUTHORING_PATH.finditer(line):
                findings.append(Finding(
                    "authoring_path",
                    path.resolve().relative_to(ROOT.resolve()).as_posix(),
                    number,
                    f"Checked-in absolute path {match.group(0)!r} names an authoring "
                    "machine; elide or digest the value instead.",
                ))
    return findings


MEASUREMENT_CRATE = "cadmpeg-measure"
MEASUREMENT_WRITER_CRATE = "cadmpeg-codec-f3d"
MEASUREMENT_CONSUMERS = {
    "cadmpeg", "cadmpeg-mechanism", "cadmpeg-registry", MEASUREMENT_WRITER_CRATE,
}
MEASUREMENT_WRITER_ROOT = f"crates/{MEASUREMENT_WRITER_CRATE}/src/writer/"
PRODUCTION_DEPENDENCY_HEADER = re.compile(
    r"^\s*\[\s*(?:target\.[^\]]+?\.)?(?:build-)?dependencies\s*(?:\.|\])"
)
TABLE_HEADER = re.compile(r"^\s*\[")
DEPENDENCY_KEY = re.compile(r"^\s*([A-Za-z0-9_-]+)\s*[.=]")

# Each entry is a reviewed codec-to-codec edge.
CODEC_DEPENDENCY_ALLOWLIST: set[tuple[str, str]] = set()


def dependency_package(key: str, value: object, workspace: dict[str, str]) -> str:
    """The package one dependency entry names: its `package`, else the package of the
    `[workspace.dependencies]` entry it inherits, else its key."""
    if isinstance(value, dict):
        package = value.get("package")
        if isinstance(package, str):
            return package
        if value.get("workspace") is True:
            return workspace.get(key, key)
    return key


def workspace_packages() -> dict[str, str]:
    """The package each key of the root manifest's `[workspace.dependencies]` names."""
    try:
        data = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8", errors="replace"))
    except (OSError, tomllib.TOMLDecodeError):
        return {}
    workspace = data.get("workspace")
    table = workspace.get("dependencies") if isinstance(workspace, dict) else None
    if not isinstance(table, dict):
        return {}
    return {key: dependency_package(key, value, {}) for key, value in table.items()}


# A typed JSON read compiles the type's whole read tree once per deserializer
# type. Every typed read goes through serde_json's `StrRead` deserializer
# (`serde_json::from_str`, or `cadmpeg_core::serde_erase::json`, which writes a
# `Value` or checks bytes as text first), so each type compiles its read once.
SECOND_DESERIALIZER = re.compile(
    r"\bserde_json\s*::\s*(?:value\s*::\s*)?(?:from_(?:value|slice)\b|\{[^}]*\bfrom_(?:value|slice)\b[^}]*\})"
    r"|\bDeserializer\s*::\s*from_slice\b"
)
# `serde_json::to_value` writes a typed value through `serde_json`'s `Value`
# serializer, which compiles the type's whole write tree once more.
# `cadmpeg_core::serde_erase::json::to_value` writes it through `SerAdapter`.
# `serde_json::json!` is enforced by Clippy `disallowed_macros`.
SECOND_SERIALIZER = re.compile(
    r"\bserde_json\s*::\s*(?:value\s*::\s*)?(?:to_value\b|\{[^}]*\bto_value\b[^}]*\})"
)
# The wire types whose read tree is the IR's own: reading one through a
# `serde_json::Value` (or any deserializer but the one its reader is given)
# compiles that tree again.
HUB_WIRE_READ = re.compile(
    r"\b(?:CadIr|Annotations|AsmBrep|Topology|Model|Design)\s*::\s*deserialize\s*\(\s*"
    r"(?!deserializer\b)"
)


# Tests whose subject is a reader's agreement across deserializer types, with
# the reason each is outside the rule.
JSON_READ_EXEMPT_FILES = {
    "crates/cadmpeg-core/src/tagged/tests.rs":
        "checks that the tagged reader agrees with serde's reader on a Value",
    "crates/cadmpeg-derive/tests/deserialize_name.rs":
        "checks that the derived name reader reads a Value",
}


def scan_json_reads(sources: dict[Path, str]) -> list[Finding]:
    """Report a typed JSON read through a deserializer other than `StrRead`."""
    findings: list[Finding] = []
    candidates = None
    if len(sources) >= 128:
        candidates = _rg_matching_files(
            ("crates",),
            r"serde_json\s*::\s*(?:value\s*::\s*)?(?:from_(?:value|slice)\b|\{[^}]*\bfrom_(?:value|slice)\b[^}]*\})"
            r"|Deserializer\s*::\s*from_slice\b"
            r"|(?:CadIr|Annotations|AsmBrep|Topology|Model|Design)\s*::\s*deserialize\b"
            r"|/\*",
            multiline=True,
        )
    items = (
        ((path, sources[path]) for path in candidates if path in sources)
        if candidates is not None else sources.items()
    )
    for path, source in items:
        has_second = ("serde_json" in source or "Deserializer" in source) and (
            "from_value" in source or "from_slice" in source
        )
        has_hub = "deserialize" in source and HUB_WIRE_READ_HINT.search(source) is not None
        if not has_second and not has_hub:
            continue
        if "/*" not in source and SECOND_DESERIALIZER.search(source) is None and HUB_WIRE_READ.search(source) is None:
            continue
        if relative_path(path) in JSON_READ_EXEMPT_FILES:
            continue
        code = mask_rust_non_code(source)
        for pattern in (SECOND_DESERIALIZER, HUB_WIRE_READ):
            for match in pattern.finditer(code):
                findings.append(Finding(
                    "json_second_deserializer",
                    relative_path(path),
                    code.count("\n", 0, match.start()) + 1,
                    "Read typed JSON with serde_json::from_str or cadmpeg_core::serde_erase::json "
                    "(from_value, from_slice); another deserializer type compiles the type's read tree again.",
                ))
    return findings


def scan_json_writes(sources: dict[Path, str]) -> list[Finding]:
    """Report a typed JSON value write through `serde_json`'s `Value` serializer."""
    findings: list[Finding] = []
    candidates = None
    if len(sources) >= 128:
        candidates = _rg_matching_files(
            ("crates",),
            r"serde_json\s*::\s*(?:value\s*::\s*)?(?:to_value\b|\{[^}]*\bto_value\b[^}]*\})|/\*",
            multiline=True,
        )
    items = (
        ((path, sources[path]) for path in candidates if path in sources)
        if candidates is not None else sources.items()
    )
    for path, source in items:
        if "serde_json" not in source or "to_value" not in source:
            continue
        if "/*" not in source and SECOND_SERIALIZER.search(source) is None:
            continue
        if relative_path(path).startswith("crates/cadmpeg-derive/"):
            continue
        code = mask_rust_non_code(source)
        for match in SECOND_SERIALIZER.finditer(code):
            findings.append(Finding(
                "json_second_serializer",
                relative_path(path),
                code.count("\n", 0, match.start()) + 1,
                "Build JSON with cadmpeg_core::serde_erase::json::to_value; "
                "serde_json's Value serializer compiles the type's write tree again.",
            ))
    return findings


def production_dependency_tables(data: dict[str, object]) -> list[dict[str, object]]:
    """The production dependency tables of one manifest: plain, build and target-specific."""
    tables = [data.get(name) for name in ("dependencies", "build-dependencies")]
    targets = data.get("target")
    if isinstance(targets, dict):
        for target in targets.values():
            if isinstance(target, dict):
                tables += [target.get(name) for name in ("dependencies", "build-dependencies")]
    return [table for table in tables if isinstance(table, dict)]


def scan_measurement_dependency() -> list[Finding]:
    """Report a production dependency on the measurement crate outside MEASUREMENT_CONSUMERS,
    and one the writer crate renames, which `measurement_use` would not see."""
    findings: list[Finding] = []
    workspace = workspace_packages()
    for manifest in sorted((ROOT / "crates").glob("*/Cargo.toml")):
        crate = manifest.parent.name
        text = manifest.read_text(encoding="utf-8", errors="replace")
        try:
            data = tomllib.loads(text)
        except tomllib.TOMLDecodeError:
            continue
        keys = {key for table in production_dependency_tables(data) for key, value in table.items()
                if dependency_package(key, value, workspace) == MEASUREMENT_CRATE}
        if not keys:
            continue
        renamed = crate == MEASUREMENT_WRITER_CRATE and keys != {MEASUREMENT_CRATE}
        if crate in MEASUREMENT_CONSUMERS and not renamed:
            continue
        line = 1
        production = False
        for number, content in enumerate(text.splitlines(), start=1):
            if TABLE_HEADER.match(content):
                production = bool(PRODUCTION_DEPENDENCY_HEADER.match(content))
            entry = DEPENDENCY_KEY.match(content)
            if production and (MEASUREMENT_CRATE in content or entry and entry.group(1) in keys):
                line = number
                break
        findings.append(Finding(
            "measurement_dependency",
            manifest.relative_to(ROOT).as_posix(),
            line,
            f"{MEASUREMENT_WRITER_CRATE} lists {MEASUREMENT_CRATE} under no other name: "
            "measurement_use reads the name cadmpeg_measure." if renamed else
            f"The cadmpeg CLI, cadmpeg-mechanism, cadmpeg-registry and "
            f"{MEASUREMENT_WRITER_CRATE} can list "
            f"{MEASUREMENT_CRATE} outside [dev-dependencies]; a codec selects its layout, carrier "
            "and interpretation from format semantics.",
        ))
    return findings


def dependency_declaration_line(text: str, keys: set[str]) -> int:
    """The line declaring one of `keys` inside a production dependency table."""
    production = False
    for number, content in enumerate(text.splitlines(), start=1):
        if TABLE_HEADER.match(content):
            production = bool(PRODUCTION_DEPENDENCY_HEADER.match(content))
        if production and any(re.match(rf"\s*{re.escape(key)}\s*[.=]", content) for key in keys):
            return number
    return 1


def scan_codec_dependency() -> list[Finding]:
    """Report disallowed production edges between codec-family crates."""
    findings: list[Finding] = []
    observed: set[tuple[str, str]] = set()
    workspace = workspace_packages()
    for crate_dir in _codec_crate_dirs():
        manifest = crate_dir / "Cargo.toml"
        if not manifest.is_file():
            continue
        dependent = crate_dir.name
        dependent_family = _CODEC_FAMILIES.crate_family(dependent)
        text = manifest.read_text(encoding="utf-8", errors="replace")
        try:
            data = tomllib.loads(text)
        except tomllib.TOMLDecodeError:
            continue
        offending_cross: set[str] = set()
        offending_family: set[str] = set()
        for table in production_dependency_tables(data):
            for key, value in table.items():
                dependency = dependency_package(key, value, workspace)
                if not _is_codec_crate(dependency) or dependency == dependent:
                    continue
                dependency_family = _CODEC_FAMILIES.crate_family(dependency)
                if (
                    dependent_family is not None
                    and dependency_family == dependent_family
                    and dependent == f"{CODEC_CRATE_PREFIX}{dependent_family}"
                ):
                    continue
                observed.add((dependent, dependency))
                if (dependent, dependency) not in CODEC_DEPENDENCY_ALLOWLIST:
                    if dependent_family is not None and dependency_family == dependent_family:
                        offending_family.add(key)
                    else:
                        offending_cross.add(key)
        if offending_family:
            findings.append(Finding(
                "codec_dependency",
                manifest.relative_to(ROOT).as_posix(),
                dependency_declaration_line(text, offending_family),
                "A codec helper crate depends on another crate in its family; dependencies flow only from the facade crate to its helper crates.",
            ))
        if offending_cross:
            findings.append(Finding(
                "codec_dependency",
                manifest.relative_to(ROOT).as_posix(),
                dependency_declaration_line(text, offending_cross),
                "A format codec reads another format's code; shared behavior belongs in a shared crate.",
            ))
    for dependent, dependency in sorted(CODEC_DEPENDENCY_ALLOWLIST):
        manifest = ROOT / "crates" / dependent / "Cargo.toml"
        if manifest.is_file() and (dependent, dependency) not in observed:
            findings.append(Finding(
                "codec_dependency",
                manifest.relative_to(ROOT).as_posix(),
                1,
                f"Stale allowance: {dependent} no longer depends on {dependency}; remove it.",
            ))
    return findings


# Results carrying EvaluationFailure retain the ResourceLimit arm until a
# propagating conversion. Discover names from signatures, rather than keeping
# a second catalog of the evaluator API.
RUST_TOKEN = re.compile(r"[A-Za-z_][A-Za-z0-9_]*|::|->|=>|\.\.|[^\s]")
EVALUATION_DROPS = {
    "ok", "is_ok", "is_ok_and", "is_err", "is_err_and", "err",
    "unwrap_or", "unwrap_or_else", "unwrap_or_default", "map_or", "map_or_else",
}


@lru_cache(maxsize=2)
def evaluation_tokens(code: str):
    tokens = list(RUST_TOKEN.finditer(code))
    pairs: dict[int, int] = {}
    parents: dict[int, int] = {}
    stack: list[int] = []
    closing = {")": "(", "]": "[", "}": "{"}
    for index, token in enumerate(tokens):
        if stack:
            parents[index] = stack[-1]
        if token[0] in "([{":
            stack.append(index)
        elif token[0] in closing and stack and tokens[stack[-1]][0] == closing[token[0]]:
            opening = stack.pop()
            pairs[opening] = index
            pairs[index] = opening
    return tokens, pairs, parents


def evaluation_call_open(words: list[str], index: int) -> int | None:
    opening = index + 1
    if words[opening:opening + 2] == ["::", "<"]:
        opening += 2
        depth = 1
        while opening < len(words) and depth:
            depth += (words[opening] == "<") - (words[opening] == ">")
            opening += 1
    return opening if words[opening:opening + 1] == ["("] else None


def evaluation_expression_start(words, pairs, index):
    start = index
    while start >= 2 and words[start - 1] in {"::", "."}:
        start -= 2
        if words[start] in {")", "]"} and start in pairs:
            closing = words[start]
            start = pairs[start]
            if closing == ")" and start and re.fullmatch(r"[A-Za-z_]\w*", words[start - 1]):
                start -= 1
            elif closing == "]" and start:
                start -= 1
    return start


def evaluation_signatures(tokens, pairs, parents):
    """Yield declarations with return types and their enclosing impl type."""
    for index, token in enumerate(tokens):
        if token[0] != "fn" or index + 2 >= len(tokens):
            continue
        name = tokens[index + 1][0]
        opening = index + 2
        if tokens[opening][0] == "<":
            depth = 1
            opening += 1
            while opening < len(tokens) and depth:
                depth += (tokens[opening][0] == "<") - (tokens[opening][0] == ">")
                opening += 1
        if opening not in pairs or tokens[opening][0] != "(":
            continue
        stop = pairs[opening] + 1
        end = stop
        while end < len(tokens) and tokens[end][0] not in {"{", ";"}:
            # Array types such as `[u8; 4]` carry a semicolon inside the signature.
            end = pairs[end] + 1 if tokens[end][0] in "([" and end in pairs else end + 1
        output = [t[0] for t in tokens[stop:end]]
        owner = None
        parent = parents.get(index)
        while parent is not None:
            head = parent - 1
            while head >= 0 and tokens[head][0] not in {";", "{", "}"}:
                head -= 1
            header = [t[0] for t in tokens[head + 1:parent]]
            if "impl" in header:
                # The self type follows `for` for trait impls, or `impl` and
                # its generic parameters for inherent impls.
                start = header.index("for") + 1 if "for" in header else header.index("impl") + 1
                if start < len(header) and header[start] == "<":
                    depth = 1
                    start += 1
                    while start < len(header) and depth:
                        depth += (header[start] == "<") - (header[start] == ">")
                        start += 1
                if start < len(header):
                    owner = header[start]
                break
            parent = parents.get(parent)
        yield index, name, output, owner


def evaluation_inline_module(tokens, parents, index) -> tuple[str, ...]:
    modules = []
    parent = parents.get(index)
    while parent is not None:
        if tokens[parent][0] == "{" and parent >= 2 and tokens[parent - 2][0] == "mod":
            modules.append(tokens[parent - 1][0])
        parent = parents.get(parent)
    return tuple(reversed(modules))


def evaluation_module(path: Path) -> tuple[str, ...]:
    parts = Path(relative_path(path)).parts
    source = parts[parts.index("src") + 1:]
    crate = parts[1].replace("-", "_")
    stem = Path(source[-1]).stem
    return (crate, *source[:-1], *((stem,) if stem not in {"lib", "main", "mod"} else ()))


def evaluation_imports(tokens, pairs):
    """Expand grouped imports, including renamed functions and modules."""
    imports = {}

    def visit(start, stop, prefix):
        path = list(prefix)
        index = start
        while index < stop:
            word = tokens[index][0]
            if word == "{":
                end = pairs.get(index, stop)
                visit(index + 1, end, tuple(path))
                index = end + 1
            elif word == ",":
                path = list(prefix)
                index += 1
            elif word == "as" and path and index + 1 < stop:
                imports[tokens[index + 1][0]] = tuple(path)
                index += 2
            elif word == "::":
                index += 1
            else:
                path.append(word)
                if index + 1 == stop or tokens[index + 1][0] in {",", "}"}:
                    imports[word] = tuple(path[:-1] if word == "self" else path)
                index += 1

    for index, token in enumerate(tokens):
        if token[0] == "use":
            stop = index + 1
            while stop < len(tokens) and tokens[stop][0] != ";":
                stop += 1
            visit(index + 1, stop, ())
    return imports


AMBIGUOUS_EVAL_METHODS = frozenset(
    {"map", "first", "second", "point", "normal", "evaluate", "tangent", "partials"}
)


def _split_evaluation_refusals(sources: dict[Path, str]):
    parsed = {}
    functions = {}
    methods = {}
    production_paths = [path for path in sources if is_production_rs(path)]
    use_rg = len(production_paths) >= 128
    ef_candidates = _rg_matching_files(("crates",), "EvaluationFailure", fixed=True) if use_rg else None
    step1_paths = [path for path in production_paths if ef_candidates is None or path in ef_candidates]
    for path in step1_paths:
        source = sources[path]
        if "EvaluationFailure" not in source:
            continue
        code, _ = production_source(source)
        if "EvaluationFailure" not in code:
            continue
        tokens, pairs, parents = evaluation_tokens(code)
        signatures = list(evaluation_signatures(tokens, pairs, parents))
        parsed[path] = code, tokens, pairs, parents, signatures
        for index, name, output, owner in signatures:
            holds = "EvaluationFailure" in output
            # Count the Result wrappers around the failure, including the
            # outer admitted Result whose first `?` leaves an inner Result.
            levels = output.count("Result") if holds else 0
            if owner:
                methods.setdefault((owner, name), set()).add(levels)
            else:
                functions[evaluation_module(path) + evaluation_inline_module(tokens, parents, index) + (name,)] = levels
    names = {key[-1] for key, levels in functions.items() if levels}
    method_names = {name for (_, name), levels in methods.items() if any(levels)}
    if not names and not method_names:
        return None, []
    method_owners: dict[str, set[str]] = {}
    method_levels: dict[str, set[int]] = {}
    for (owner, method), levels in methods.items():
        method_levels.setdefault(method, set()).update(levels)
        if any(levels):
            method_owners.setdefault(method, set()).add(owner)
    all_owners = {
        owner for owners in method_owners.values() for owner in owners
        if re.fullmatch(r"[A-Za-z_]\w*", owner)
    }
    owner_hint = (
        re.compile(r"\b(?:" + "|".join(sorted(re.escape(owner) for owner in all_owners)) + r")\b")
        if all_owners else None
    )
    returns: dict[str, set[str]] = {}
    if owner_hint is not None:
        owner_candidates = (
            _rg_matching_files(("crates",), owner_hint.pattern) if use_rg else None
        )
        owner_paths = [path for path in production_paths if owner_candidates is None or path in owner_candidates]
        owner_constructors_raw: set[str] = set()
        for path in owner_paths:
            source = sources[path]
            if "->" not in source or not owner_hint.search(source):
                continue
            if path in parsed:
                code, tokens, pairs, parents, signatures = parsed[path]
            else:
                code, _ = production_source(source)
                if "->" not in code or not owner_hint.search(code):
                    continue
                tokens, pairs, parents = evaluation_tokens(code)
                signatures = list(evaluation_signatures(tokens, pairs, parents))
                parsed[path] = code, tokens, pairs, parents, signatures
            for _, name, output, _ in signatures:
                result_type = next((word for word in output if re.fullmatch(r"[A-Za-z_]\w*", word)
                                    and word not in {"Result", "Option", "Self"}), None)
                if result_type in all_owners:
                    returns.setdefault(name, set()).add(result_type)
                    owner_constructors_raw.add(name)
        if owner_constructors_raw:
            ctor_hint = re.compile(r"\bfn\s+(?:" + "|".join(sorted(re.escape(name) for name in owner_constructors_raw)) + r")\b")
            ctor_candidates = (
                _rg_matching_files(("crates",), ctor_hint.pattern, multiline=True) if use_rg else None
            )
            ctor_paths = [path for path in production_paths if ctor_candidates is None or path in ctor_candidates]
            for path in ctor_paths:
                source = sources[path]
                if "->" not in source or not ctor_hint.search(source):
                    continue
                if path in parsed:
                    code, tokens, pairs, parents, signatures = parsed[path]
                else:
                    code, _ = production_source(source)
                    if "->" not in code or not ctor_hint.search(code):
                        continue
                    tokens, pairs, parents = evaluation_tokens(code)
                    signatures = list(evaluation_signatures(tokens, pairs, parents))
                    parsed[path] = code, tokens, pairs, parents, signatures
                for _, name, output, _ in signatures:
                    if name not in owner_constructors_raw:
                        continue
                    result_type = next((word for word in output if re.fullmatch(r"[A-Za-z_]\w*", word)
                                        and word not in {"Result", "Option", "Self"}), None)
                    if result_type:
                        returns.setdefault(name, set()).add(result_type)
    owner_constructors: dict[str, list[str]] = {}
    for constructor, result_types in returns.items():
        if len(result_types) == 1:
            owner_constructors.setdefault(next(iter(result_types)), []).append(constructor)
    findings = []
    unambiguous_names = (names | method_names) - AMBIGUOUS_EVAL_METHODS
    ambiguous_free = names & AMBIGUOUS_EVAL_METHODS
    unambig_call_hint = (
        re.compile(r"\b(?:" + "|".join(sorted(unambiguous_names)) + r")\s*(?:\(|::\s*<|\bas\b)")
        if unambiguous_names else None
    )
    unambig_cb_hint = (
        re.compile(r"\b(?:" + "|".join(sorted(unambiguous_names)) + r")\b")
        if unambiguous_names else None
    )
    ambig_free_hint = (
        re.compile(r"(?<!\.)\b(?:" + "|".join(sorted(ambiguous_free)) + r")\b")
        if ambiguous_free else None
    )
    callback_adapter_hint = re.compile(r"\b(?:filter_map|find_map|flat_map|map)\s*\(")
    all_ctor_names = {
        ctor for ctors in owner_constructors.values() for ctor in ctors
    }
    ctor_call_hint = (
        re.compile(r"\b(?:" + "|".join(sorted(re.escape(c) for c in all_ctor_names)) + r")\s*\(")
        if all_ctor_names else None
    )
    call_names = re.compile(r"\b(?:" + "|".join(sorted(names | method_names)) + r")\b")

    def maybe_calls_evaluator(text: str) -> bool:
        if unambig_call_hint is not None and unambig_call_hint.search(text) is not None:
            return True
        if unambig_cb_hint is not None and callback_adapter_hint.search(text) is not None and unambig_cb_hint.search(text) is not None:
            return True
        if ambig_free_hint is not None and ambig_free_hint.search(text) is not None:
            return True
        if owner_hint is not None and owner_hint.search(text) is not None:
            return True
        if ctor_call_hint is not None and ctor_call_hint.search(text) is not None:
            return True
        return False

    pass2_candidates = None
    if use_rg:
        parts = []
        if unambiguous_names:
            joined = "|".join(sorted(unambiguous_names))
            parts.append(rf"\b(?:{joined})\s*(?:\(|::\s*<|\bas\b)")
            parts.append(rf"\b(?:filter_map|find_map|flat_map|map)\s*\([^;)]*\b(?:{joined})\b")
        if ambiguous_free:
            joined_af = "|".join(sorted(ambiguous_free))
            parts.append(rf"\b(?:{joined_af})\b")
        if all_owners:
            parts.append(owner_hint.pattern)
        if all_ctor_names:
            parts.append(ctor_call_hint.pattern)
        if parts:
            pass2_candidates = _rg_matching_files(("crates",), "|".join(parts), multiline=True)
        else:
            pass2_candidates = set()
    pass2_paths = [path for path in production_paths if pass2_candidates is None or path in pass2_candidates]
    state = (
        parsed, functions, methods, names, method_names, method_owners,
        method_levels, owner_hint, owner_constructors, unambiguous_names,
        ambiguous_free, all_ctor_names, call_names,
    )
    return state, pass2_paths


def scan_evaluation_refusals(sources: dict[Path, str]) -> list[Finding]:
    state, pass2_paths = _split_evaluation_refusals(sources)
    if state is None or not pass2_paths:
        return []
    return _eval_refusals_chunk(state, sources, tuple(pass2_paths))


def _eval_refusals_chunk(state, sources: dict[Path, str], pass2_paths: tuple[Path, ...]) -> list[Finding]:
    (
        parsed, functions, methods, names, method_names, method_owners,
        method_levels, owner_hint, owner_constructors, unambiguous_names,
        ambiguous_free, all_ctor_names, call_names,
    ) = state
    unambig_call_hint = (
        re.compile(r"\b(?:" + "|".join(sorted(unambiguous_names)) + r")\s*(?:\(|::\s*<|\bas\b)")
        if unambiguous_names else None
    )
    unambig_cb_hint = (
        re.compile(r"\b(?:" + "|".join(sorted(unambiguous_names)) + r")\b")
        if unambiguous_names else None
    )
    ambig_free_hint = (
        re.compile(r"(?<!\.)\b(?:" + "|".join(sorted(ambiguous_free)) + r")\b")
        if ambiguous_free else None
    )
    callback_adapter_hint = re.compile(r"\b(?:filter_map|find_map|flat_map|map)\s*\(")
    ctor_call_hint = (
        re.compile(r"\b(?:" + "|".join(sorted(re.escape(c) for c in all_ctor_names)) + r")\s*\(")
        if all_ctor_names else None
    )

    def maybe_calls_evaluator(text: str) -> bool:
        if unambig_call_hint is not None and unambig_call_hint.search(text) is not None:
            return True
        if unambig_cb_hint is not None and callback_adapter_hint.search(text) is not None and unambig_cb_hint.search(text) is not None:
            return True
        if ambig_free_hint is not None and ambig_free_hint.search(text) is not None:
            return True
        if owner_hint is not None and owner_hint.search(text) is not None:
            return True
        if ctor_call_hint is not None and ctor_call_hint.search(text) is not None:
            return True
        return False

    retained = {}
    findings = []
    for path in pass2_paths:
        source = sources[path]
        if not maybe_calls_evaluator(source):
            continue
        if path in parsed:
            code, tokens, pairs, parents, signatures = parsed[path]
        else:
            code, _ = production_source(source)
            if not call_names.search(code) or not maybe_calls_evaluator(code):
                continue
            tokens, pairs, parents = evaluation_tokens(code)
            signatures = list(evaluation_signatures(tokens, pairs, parents))
        words = [t[0] for t in tokens]
        if "ResourceLimit" in code or "EvaluationRefusal" in code:
            for index, name, output, owner in signatures:
                opening = evaluation_call_open(words, index + 1)
                if opening in pairs:
                    parameters = words[opening + 1:pairs[opening]]
                    body = pairs[opening] + 1 + len(output)
                    if body in pairs and words[body] == "{":
                        contents = words[body + 1:pairs[body]]
                        for parameter in range(len(parameters) - 2):
                            # A carrier stores the limit, or the evaluation refusal
                            # that holds it, in its refusal field.
                            if (parameters[parameter + 1:parameter + 3] == [":", "ResourceLimit"]
                                    or parameters[parameter + 1:parameter + 6]
                                    == [":", "impl", "Into", "<", "EvaluationRefusal"]):
                                limit = parameters[parameter]
                                if any(contents[offset:offset + 6] in (
                                        ["resource", ":", "Some", "(", limit, ")"],
                                        ["refusal", ":", "Some", "(", limit, ")"])
                                       for offset in range(len(contents) - 5)):
                                    retained.setdefault(path, set()).add((owner, name))
        module = evaluation_module(path)
        imports = evaluation_imports(tokens, pairs)
        local = {name: output.count("Result") if "EvaluationFailure" in output else 0
                 for _, name, output, owner in signatures if owner is None}
        declarations = {index + 1 for index, _, _, _ in signatures}
        sig_indices = [item[0] for item in signatures]
        refused: dict[int, int] = {}
        bindings: dict[str, list[tuple[int, int, int]]] = {}
        candidate_names = names | method_names | imports.keys()
        receiver_types = None
        receiver_calls = set()

        def receiver_has_type(receiver, owner):
            nonlocal receiver_types
            if receiver_types is None:
                receiver_types = set()
                # Look ahead so adjacent annotations sharing a token still match.
                for match in re.finditer(
                    r"\b(?=(\w+)\s*:\s*(?:&\s*(?:'\w+\s*)?(?:mut\s*)?)?(\w+(?:::\w+)*))", code
                ):
                    name, path = match.groups()
                    receiver_types.update((name, part) for part in path.split("::"))
                for match in re.finditer(
                    r"\blet\s+(?:mut\s+)?(\w+)\s*=\s*((?:\w+::)+)", code
                ):
                    name, path = match.groups()
                    receiver_types.update((name, part) for part in path[:-2].split("::"))
                receiver_calls.update(re.findall(
                    r"\blet\s+(?:mut\s+)?(\w+)\s*=\s*(?:\w+::)*(\w+)\s*\(", code
                ))
            return (receiver, owner) in receiver_types or any(
                (receiver, constructor) in receiver_calls
                for constructor in owner_constructors.get(owner, ())
            )

        def qualify(parts):
            parts = list(parts)
            if parts and parts[0] in imports:
                parts = list(imports[parts[0]]) + parts[1:]
            if parts and parts[0] == "crate":
                return (module[0], *parts[1:])
            if parts and parts[0] == "self":
                return (*module, *parts[1:])
            if parts and parts[0] == "super":
                base = module
                while parts and parts[0] == "super":
                    base = base[:-1]
                    parts.pop(0)
                return (*base, *parts)
            absolute = tuple(parts)
            return absolute if absolute in functions else (*module, *parts)

        def function_level(index):
            name = words[index]
            if index in declarations:
                return 0
            if index > 0 and words[index - 1] == ".":
                if name not in method_names:
                    return 0
                # Ambiguous standard method names need a stated receiver type.
                receiver = words[index - 2] if index > 1 else ""
                for owner in method_owners.get(name, ()):
                    if receiver == "self":
                        pos = bisect_right(sig_indices, index - 1) - 1
                        if pos >= 0 and signatures[pos][3] == owner:
                            return max(methods[(owner, name)])
                    if receiver == ")" and index - 2 in pairs:
                        constructor = pairs[index - 2]
                        if words[constructor - 3:constructor - 1] == [owner, "::"]:
                            return max(methods[(owner, name)])
                    if receiver_has_type(receiver, owner):
                        return max(methods[(owner, name)])
                if name not in {"map", "first", "second", "point", "normal", "evaluate", "tangent", "partials"}:
                    return max(method_levels[name])
                return 0
            if name not in names and name not in method_names and name not in imports:
                return 0
            start = index
            while start >= 2 and words[start - 1] == "::":
                start -= 2
            parts = words[start:index + 1:2]
            if start == index and name in local:
                return local[name]
            if len(parts) >= 2 and (parts[-2], name) in methods:
                return max(methods[(parts[-2], name)])
            return functions.get(qualify(parts), 0)

        def report(index, form):
            findings.append(Finding(
                "evaluation_refusal", relative_path(path),
                code.count("\n", 0, tokens[index].start()) + 1,
                f"{form} drops an evaluator resource refusal; use finite_or_refusal, non_finite, or an explicit propagating ResourceLimit arm.",
            ))

        def carries_refusal(body, limit_bindings):
            for call, name in enumerate(body):
                if body[call + 1:call + 2] != ["("]:
                    continue
                closing = call + 2
                depth = 1
                while closing < len(body) and depth:
                    depth += (body[closing] == "(") - (body[closing] == ")")
                    closing += 1
                argument = body[call + 2:closing - 1]
                if name == "Err":
                    for limit in limit_bindings:
                        if argument in ([limit], [limit, ".", "into", "(", ")"]):
                            return True
                        if len(argument) >= 4 and argument[-4:] == ["ResourceLimit", "(", limit, ")"]:
                            return True
                for owner, constructor in retained.get(path, set()):
                    if name == constructor and (owner is None or body[call - 2:call] == [owner, "::"]):
                        if any(argument in ([limit], ["*", limit]) for limit in limit_bindings):
                            return True
            return False

        def consume(start, end, level):
            # Parentheses and value-preserving adapters retain the same error.
            while level and end < len(words):
                if words[end] == "?":
                    level -= 1
                    end += 1
                elif words[end] == ")" and pairs.get(end) == start - 1:
                    start -= 1
                    end += 1
                elif words[end] == "." and end + 1 < len(words) and evaluation_call_open(words, end + 1) is not None:
                    name = words[end + 1]
                    opening = evaluation_call_open(words, end + 1)
                    close = pairs.get(opening)
                    if close is None:
                        break
                    if name in EVALUATION_DROPS:
                        report(end + 1, "." + name)
                        return close + 1, 0
                    if name == "map_err":
                        body = words[opening + 1:close]
                        while body and body[0] in {"move", "async"}:
                            body = body[1:]
                        if body and body[0] == "|" and "|" in body[1:]:
                            delimiter = body.index("|", 1)
                            pattern = body[1:delimiter]
                            if ":" in pattern:
                                pattern = pattern[:pattern.index(":")]
                            arguments = {word for word in pattern
                                         if re.fullmatch(r"[A-Za-z_]\w*", word) and word not in {"mut", "ref", "_"}}
                            if not arguments.intersection(body[delimiter + 1:]):
                                report(end + 1, ".map_err with an ignored failure")
                                return close + 1, 0
                    if name not in {"map", "map_err", "and_then", "as_ref", "as_mut", "copied", "cloned"}:
                        break
                    end = close + 1
                else:
                    break
            return end, level

        for index, word in enumerate(words):
            # A new lexical binding shadows the old result even when its
            # initializer has no evaluator type.
            if index and (words[index - 1] == "let" or index > 1 and words[index - 2:index] == ["let", "mut"]):
                parent = parents.get(index)
                while parent is not None and words[parent] != "{":
                    parent = parents.get(parent)
                bindings.setdefault(word, []).append((index, 0, pairs.get(parent, len(words))))
            level = function_level(index) if word in candidate_names else 0
            opening = evaluation_call_open(words, index) if level else None
            if level and opening in pairs:
                refused[index] = level
            elif level:
                # A named evaluator callback is an implicit call for every
                # iterator item. Result's IntoIterator discards its Err arm.
                parent = parents.get(index)
                if parent is not None and words[parent] == "(" and parent:
                    adapter = words[parent - 1]
                    close = pairs.get(parent, parent)
                    if adapter in {"filter_map", "find_map", "flat_map"}:
                        report(index, adapter + " evaluator callback")
                    elif adapter == "map" and words[close + 1:close + 4] == [".", "flatten", "("]:
                        report(index, "map(evaluator).flatten() iterator")
            # Bound results retain the evaluator type; do not confuse a
            # later lexical scope's binding.
            if word in bindings:
                active = [binding for binding in bindings[word] if index < binding[2]]
                bindings[word] = active
                if active:
                    origin, bound_level, _ = active[-1]
                    if bound_level and index > origin and (index == 0 or words[index - 1] not in {".", "::"}):
                        refused[index] = bound_level
            if index not in refused:
                continue
            if opening is None:
                opening = evaluation_call_open(words, index)
            start = evaluation_expression_start(words, pairs, index)
            end = pairs[opening] + 1 if opening in pairs else index + 1
            end, level = consume(start, end, refused[index])
            if not level:
                continue
            # Only an unconverted RHS can bind an evaluation result. A nested
            # finite_or_refusal call has a different return type.
            head = start - 1
            while head >= 0 and words[head] not in {";", "{", "}"}:
                head -= 1
            prefix = words[head + 1:start]
            if len(prefix) >= 3 and prefix[0] == "let" and prefix[-1] == "=" and "(" not in prefix:
                name = prefix[2] if prefix[1] == "mut" else prefix[1]
                parent = parents.get(start)
                while parent is not None and words[parent] != "{":
                    parent = parents.get(parent)
                bindings.setdefault(name, []).append((index, level, pairs.get(parent, len(words))))
            if end < len(words) and words[end] in {"{", "else"}:
                # if/while let Ok and let Ok ... else skip every error kind.
                if "let" in prefix and "Ok" in prefix and "=" in prefix:
                    report(index, "Ok pattern")
                if "match" in prefix and words[end] == "{" and end in pairs:
                    explicit = False
                    arm = end + 1
                    while arm < pairs[end]:
                        arrow = arm
                        while arrow < pairs[end] and words[arrow] != "=>":
                            arrow = pairs[arrow] + 1 if arrow in pairs and words[arrow] in {"(", "[", "{"} else arrow + 1
                        if arrow == pairs[end]:
                            break
                        body_end = arrow + 1
                        if words[body_end] == "{":
                            body_end = pairs.get(body_end, body_end) + 1
                        else:
                            while body_end < pairs[end] and words[body_end] != ",":
                                body_end = pairs[body_end] + 1 if body_end in pairs and words[body_end] in {"(", "[", "{"} else body_end + 1
                        pattern = words[arm:arrow]
                        body = words[arrow + 1:body_end]
                        if level > 1 and len(pattern) == 4 and pattern[:2] == ["Ok", "("] and pattern[-1] == ")":
                            bindings.setdefault(pattern[2], []).append((arrow, level - 1, body_end))
                        if "ResourceLimit" in pattern and "if" not in pattern:
                            # An explicit refusal arm must return its limit;
                            # naming the variant alone does not propagate it.
                            limit_bindings = {word for word in pattern
                                              if re.fullmatch(r"[A-Za-z_]\w*", word)
                                              and word not in {"Err", "EvaluationFailure", "ResourceLimit", "_"}}
                            explicit = carries_refusal(body, limit_bindings)
                            if not explicit:
                                report(index, "non-propagating ResourceLimit arm")
                                break
                        elif not explicit and (pattern[:1] == ["_"] or any(pattern[offset:offset + 3] in
                                               (["Err", "(", "_"], ["Err", "(", ".."]) for offset in range(len(pattern) - 2))):
                            report(index, "wildcard error arm")
                            break
                        arm = body_end + (words[body_end:body_end + 1] == [","])
                elif "let" in prefix and "Err" in prefix and "ResourceLimit" in prefix and words[end] == "{" and end in pairs:
                    resource = prefix.index("ResourceLimit")
                    limit_bindings = set(prefix[resource + 2:]) - {"(", ")", "=", "&"}
                    body = words[end + 1:pairs[end]]
                    if "return" in body and carries_refusal(body, limit_bindings):
                        # The returning guard removes the resource variant
                        # from the result read after it, including borrowed guards.
                        parent = parents.get(start)
                        while parent is not None and words[parent] != "{":
                            parent = parents.get(parent)
                        bindings.setdefault(word, []).append((index, 0, pairs.get(parent, len(words))))
                elif "let" in prefix and "Err" in prefix and "ResourceLimit" not in prefix and ("_" in prefix or ".." in prefix):
                    report(index, "wildcard error pattern")
            parent = parents.get(start)
            while parent is not None:
                if words[parent] == "(" and parent > 1:
                    adapter = words[parent - 1]
                    close = pairs.get(parent, parent)
                    if adapter == "matches" or (adapter == "!" and parent > 2 and words[parent - 2] == "matches"):
                        pattern = words[end:close]
                        if "Ok" in pattern or ("Err" in pattern and "ResourceLimit" not in pattern and ("_" in pattern or ".." in pattern)):
                            report(index, "matches! pattern")
                    if adapter in {"filter_map", "find_map", "flat_map"}:
                        report(index, adapter + " iterator")
                    if adapter == "map" and words[close + 1:close + 4] == [".", "flatten", "("]:
                        report(index, "map(...).flatten() iterator")
                parent = parents.get(parent)
    return findings


SERDE_ATTRIBUTE = re.compile(r"#\s*\[\s*serde\s*\(")
TYPE_DECL = re.compile(
    r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?P<kind>struct|enum)\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)"
)


def type_declarations(lines: list[str], masked: list[str]):
    """Yield every `struct`/`enum` declaration with the attributes above it.

    Attributes are read from the source and delimited on the masked copy, so a
    bracket inside a string literal cannot end one early and a doc comment
    above a multi-line attribute stays attached to the declaration below it.
    """
    attrs: list[str] = []
    index = 0
    while index < len(lines):
        if masked[index].lstrip().startswith("#["):
            _, stop = collect_attribute(masked, index)
            attrs.append("".join(lines[index:stop]))
            index = stop
            continue
        if is_trivia_line(lines[index].strip()):
            index += 1
            continue
        match = TYPE_DECL.match(masked[index])
        if match is not None:
            yield match.group("kind"), match.group("name"), index, tuple(attrs)
        attrs = []
        index += 1


def line_offsets(masked):
    offsets = [0]
    for line in masked:
        offsets.append(offsets[-1] + len(line) + 1)
    return offsets


def scan_native_byte_fields(
    sources: dict[Path, str],
    candidates: set[Path] | None = None,
) -> list[Finding]:
    """Reject byte arrays and vectors in codec serde wire declarations.

    Inspect the wire type selected by serde conversions, not its internal
    parser storage. NativeBytes owns the only admitted byte-string spelling.
    Tuple variants and nested collections follow the same field rule.
    """
    findings = []
    byte_type = re.compile(r"\bVec\s*<\s*u8\s*>|\[\s*u8\s*(?:\]|;)")

    def without_native_bytes(text: str) -> str:
        chars = list(text)
        for wrapper in re.finditer(r"\bNativeBytes\s*<", text):
            cursor = wrapper.end()
            depth = 1
            while cursor < len(text) and depth:
                depth += (text[cursor] == "<") - (text[cursor] == ">")
                cursor += 1
            for at in range(wrapper.start(), cursor):
                if chars[at] != "\n":
                    chars[at] = " "
        return "".join(chars)

    def impl_targets(code: str, trait: str) -> set[str]:
        """Names `N` for which `impl ... <trait> for path::N` occurs, as one regex per name would match."""
        targets = set()
        for match in re.finditer(r"\b" + trait + r"\s+for\s+((?:[A-Za-z_]\w*::)*[A-Za-z_]\w*)", code):
            head = max(code.rfind(delimiter, 0, match.start()) for delimiter in "{};")
            if re.search(r"\bimpl\b", code[head + 1:match.start()]):
                targets.update(match[1].split("::"))
        return targets

    if candidates is None and len(sources) >= 128:
        codec_targets = _codec_crate_targets()
        if codec_targets:
            byte_hits = _rg_matching_files(
                codec_targets, r"\bVec\s*<\s*u8\s*>|\[\s*u8\s*(?:\]|;)|/\*", multiline=True
            )
            serde_hits = _rg_matching_files(
                codec_targets, r"Serialize|Deserialize|serde", multiline=False
            )
            if byte_hits is not None and serde_hits is not None:
                candidates = byte_hits & serde_hits
        else:
            candidates = set()
    items = (
        ((path, sources[path]) for path in candidates if path in sources)
        if candidates is not None else sources.items()
    )
    for path, source in items:
        crate_match = re.match(r"crates/([^/]+)/", relative_path(path))
        if crate_match is None or not _is_codec_crate(crate_match[1]) or not is_production_rs(path):
            continue
        if "u8" not in source or BYTE_TYPE_HINT.search(source) is None:
            continue
        if "Serialize" not in source and "Deserialize" not in source and "serde" not in source:
            continue
        code, _ = production_source(source)
        lines = source.splitlines()
        masked = code.splitlines()
        offsets = line_offsets(masked)
        serialize_impls = impl_targets(code, "Serialize")
        deserialize_impls = impl_targets(code, r"Deserialize(?:\s*<[^>]*>)?")
        for kind, name, index, attrs in type_declarations(lines, masked):
            derives = " ".join(attr for attr in attrs if re.search(r"\bderive\s*\(", attr))
            conversions = " ".join(attr for attr in attrs if SERDE_ATTRIBUTE.search(attr))
            targets = re.findall(r'\b(?:into|from|try_from)\s*=\s*"([^"\n]*)"', conversions)
            if any(byte_type.search(without_native_bytes(target)) for target in targets):
                findings.append(Finding(
                    "native_byte_array", relative_path(path), index + 1,
                    f"Codec serde conversion for `{name}` must use cadmpeg_ir::native::bytes::NativeBytes for a hexadecimal byte string.",
                ))
            serialize = (bool(re.search(r"\bSerialize\b", derives))
                         and not re.search(r"\binto\s*=", conversions)) or name in serialize_impls
            deserialize = (bool(re.search(r"\bDeserialize(?:Tagged)?\b", derives))
                           and not re.search(r"\b(?:from|try_from)\s*=", conversions)) or name in deserialize_impls
            if not (serialize or deserialize):
                continue
            offset = offsets[index]
            declaration = TYPE_DECL.match(masked[index])
            start = offset + declaration.end()
            # Generics can contain array types. The body starts after them.
            angle = 0
            opening = start
            while opening < len(code):
                char = code[opening]
                angle += (char == "<") - (char == ">")
                if angle == 0 and char in "{(;":
                    break
                opening += 1
            if opening == len(code) or code[opening] == ";":
                continue
            closing = matching_close(code, opening)
            if closing is None:
                continue
            body = code[opening + 1:closing]
            # A NativeBytes payload can retain any storage. Mask the complete
            # balanced generic argument so nested vectors cannot trigger.
            body = without_native_bytes(body)
            for match in byte_type.finditer(body):
                at = opening + 1 + match.start()
                findings.append(Finding(
                    "native_byte_array", relative_path(path), code.count("\n", 0, at) + 1,
                    f"Serialized codec field in `{name}` must use cadmpeg_ir::native::bytes::NativeBytes for a hexadecimal byte string.",
                ))
    return findings


JOBS_ENV = "CADMPEG_JOBS"


def worker_count() -> int:
    """Return the scan worker count: ``CADMPEG_JOBS`` when set, else the CPUs this process may run on.

    ``os.process_cpu_count`` honours the CPU affinity mask and ``PYTHON_CPU_COUNT``; the affinity
    fallback serves interpreters older than Python 3.13.
    """
    configured = os.environ.get(JOBS_ENV, "").strip()
    if configured:
        if not configured.isdigit() or int(configured) < 1:
            raise SystemExit(f"{JOBS_ENV} must be a positive integer, not {configured!r}")
        return int(configured)
    process_cpu_count = getattr(os, "process_cpu_count", None)
    if process_cpu_count is not None:
        return process_cpu_count() or 1
    sched_getaffinity = getattr(os, "sched_getaffinity", None)
    if sched_getaffinity is not None:
        return max(1, len(sched_getaffinity(0)))
    return os.cpu_count() or 1


def read_sources() -> dict[Path, str]:
    """Read each Rust source once for the shared analysis."""
    return {
        path.resolve(): path.read_text(encoding="utf-8")
        for path in sorted(ROOT.glob("crates/**/*.rs"))
    }


def _lpt_path_chunks(paths: list[Path], sources: dict[Path, str], count: int) -> list[tuple[Path, ...]]:
    if not paths:
        return []
    n = min(max(1, count), len(paths))
    ordered = sorted(((len(sources[path]), path) for path in paths), reverse=True)
    buckets: list[list[Path]] = [[] for _ in range(n)]
    loads = [0] * n
    for size, path in ordered:
        index = min(range(n), key=loads.__getitem__)
        buckets[index].append(path)
        loads[index] += size
    return [tuple(bucket) for bucket in buckets if bucket]


def _native_byte_candidates() -> set[Path] | None:
    codec_targets = _codec_crate_targets()
    if not codec_targets:
        return set()
    byte_hits = _rg_matching_files(
        codec_targets, r"\bVec\s*<\s*u8\s*>|\[\s*u8\s*(?:\]|;)|/\*", multiline=True
    )
    serde_hits = _rg_matching_files(
        codec_targets, r"Serialize|Deserialize|serde", multiline=False
    )
    if byte_hits is None or serde_hits is None:
        return None
    return byte_hits & serde_hits


_TASK_REEXPORT_RG = None
_TASK_NATIVE_BYTE_RG = None
_TASK_CAPS_RG = None
_TASK_EXTRA_RUNNERS: dict[str, object] = {}


@analysis_session
def check_source(
    sources: dict[Path, str] | None = None,
    workers: int | None = None,
    extra_tasks: dict[str, object] | None = None,
):
    if sources is None:
        sources = read_sources()
    production = [path for path in sources if is_production_rs(path)]
    if workers is None:
        workers = min(worker_count(), 8)
    use_pool = workers > 1 and len(production) >= 64 and "fork" in multiprocessing.get_all_start_methods()
    global _TASK_SOURCES, _TASK_REEXPORT_RG, _TASK_NATIVE_BYTE_RG, _TASK_CAPS_RG, _TASK_EXTRA_RUNNERS
    _TASK_SOURCES = sources
    _TASK_EXTRA_RUNNERS = extra_tasks or {}
    try:
        if use_pool:
            from concurrent.futures import ThreadPoolExecutor

            def _rg_reexport():
                return _rg_matching_files(
                    ("crates",), r"(?m)^[^\S\n]*pub(?:\s*\([^)]*\))?\s+use\s+[^;]*;", multiline=True
                )

            def _rg_caps():
                return _rg_matching_files(("crates",), r"MAX_|resource-cap:")

            # Run independent ripgrep prefilters concurrently before forking.
            with ThreadPoolExecutor(max_workers=3) as tpool:
                f_reexport = tpool.submit(_rg_reexport)
                f_native = tpool.submit(_native_byte_candidates)
                f_caps = tpool.submit(_rg_caps) if "caps_bucket" in _TASK_EXTRA_RUNNERS else None
                _TASK_REEXPORT_RG = f_reexport.result()
                _TASK_NATIVE_BYTE_RG = f_native.result()
                _TASK_CAPS_RG = f_caps.result() if f_caps is not None else None

            resolved_root = ROOT.resolve()
            paths_by_crate: dict[str, list[Path]] = {}
            for path in sources:
                try:
                    parts = path.relative_to(resolved_root).parts
                except ValueError:
                    continue
                if len(parts) >= 2 and parts[0] == "crates":
                    paths_by_crate.setdefault(parts[1], []).append(path)

            crates_lpt = sorted(
                (ROOT / "crates" / name for name in paths_by_crate),
                key=lambda d: -sum(len(sources[p]) for p in paths_by_crate[d.name]),
            )
            tasks = []
            for chunk in _lpt_path_chunks(production, sources, max(workers * 2, 8)):
                tasks.append(("patterns", chunk))
            for crate_dir in crates_lpt:
                c_paths = tuple(paths_by_crate[crate_dir.name])
                tasks.append(("placement_bucket", c_paths))
                tasks.append(("module_visibility_bucket", (crate_dir,)))
                tasks.append(("module_layers_bucket", (crate_dir,)))
                tasks.append(("record_literals_bucket", (crate_dir,)))
            if _TASK_NATIVE_BYTE_RG is not None:
                for chunk in _lpt_path_chunks(sorted(_TASK_NATIVE_BYTE_RG & set(sources)), sources, min(workers, 4)):
                    tasks.append(("native_byte_chunk", chunk))
            else:
                tasks.append(("native_byte_fields", ()))
            if "caps_bucket" in _TASK_EXTRA_RUNNERS:
                caps_paths = sorted(_TASK_CAPS_RG & set(sources)) if _TASK_CAPS_RG is not None else list(sources)
                for chunk in _lpt_path_chunks(caps_paths, sources, min(workers, 4)):
                    tasks.append(("extra:caps_bucket", chunk))
            for key in _TASK_EXTRA_RUNNERS:
                if key != "caps_bucket":
                    tasks.append((f"extra:{key}", ()))
            for name in SOURCE_SCANS:
                if name in {"placement", "module_visibility", "module_layers", "record_literals", "evaluation_refusals", "native_byte_fields"}:
                    continue
                tasks.append((name, ()))
            gc.freeze()
            try:
                with ProcessPoolExecutor(workers, mp_context=multiprocessing.get_context("fork")) as pool:
                    # Kick off eval Step 1 concurrently with the crate tasks, then fan out
                    # Pass 2 chunks onto the same warm pool as soon as Step 1 returns.
                    eval_split_fut = pool.submit(run_scan_task, ("eval_split", ()))
                    futs = [(name, pool.submit(run_scan_task, (name, payload))) for name, payload in tasks]
                    eval_state, pass2_paths = eval_split_fut.result()
                    eval_futs = []
                    if eval_state is not None and pass2_paths:
                        # Drop cached token trees before pickling back to workers.
                        light_state = ({}, *eval_state[1:])
                        for chunk in _lpt_path_chunks(pass2_paths, sources, workers):
                            eval_futs.append(pool.submit(run_scan_task, ("eval_chunk_state", (light_state, chunk))))
                    task_results = [(name, fut.result()) for name, fut in futs]
                    for fut in eval_futs:
                        task_results.append(("eval_chunk", fut.result()))
            finally:
                gc.unfreeze()
        else:
            tasks = [("patterns", tuple(production))]
            tasks += [(name, ()) for name in SOURCE_SCANS]
            for key in _TASK_EXTRA_RUNNERS:
                tasks.append((f"extra:{key}", ()))
            task_results = [(name, run_scan_task((name, payload))) for name, payload in tasks]
    finally:
        _TASK_SOURCES = {}
        _TASK_REEXPORT_RG = None
        _TASK_NATIVE_BYTE_RG = None
        _TASK_CAPS_RG = None
        _TASK_EXTRA_RUNNERS = {}
    findings: list[Finding] = []
    extras: dict[str, list] = {}
    for name, result in task_results:
        if name.startswith("extra:"):
            extras.setdefault(name[6:], []).extend(result)
        else:
            findings.extend(result)
    findings = sorted(findings, key=lambda item: (item.path, item.line, item.rule))
    if extra_tasks is not None:
        return findings, extras
    return findings


ARITHMETIC_BOUNDARIES_PATH = "docs/arithmetic-boundaries.toml"
UNCHECKED_INTEGER_METHOD_HINT = re.compile(
    r"\b(?:pow|next_power_of_two|next_multiple_of|div_euclid|rem_euclid|div_ceil)\b"
)
UNCHECKED_INTEGER_METHOD = re.compile(
    r"\.\s*(pow|next_power_of_two|next_multiple_of|div_euclid|rem_euclid|div_ceil)\s*(?:::\s*<[^;{}]*>)?\s*\("
)
INT_LITERAL = re.compile(
    r"^(?P<neg>-)?\s*(?P<num>"
    r"0[xX][0-9a-fA-F][0-9a-fA-F_]*"
    r"|0[bB][01][01_]*"
    r"|0[oO][0-7][0-7_]*"
    r"|[0-9][0-9_]*"
    r")(?:_?(?:u8|u16|u32|u64|u128|usize|i8|i16|i32|i64|i128|isize))?$"
)
FLOAT_LITERAL = re.compile(
    r"^-?\s*(?:[0-9][0-9_]*\.[0-9_]*(?:[eE][+-]?[0-9_]+)?|[0-9][0-9_]*[eE][+-]?[0-9_]+)"
    r"(?:_?(?:f32|f64))?$"
    r"|^-?\s*[0-9][0-9_]*_?(?:f32|f64)$"
)
FLOAT_CONST = re.compile(
    r"^(?:-?\s*)?(?:(?:::)?(?:std|core)::f(?:32|64)::consts::[A-Z0-9_]+|TAU|PI|FRAC_[A-Z0-9_]+)$"
)


def _toml_line(text: str, needle: str, *, start_line: int = 1) -> int:
    for number, line in enumerate(text.splitlines(), start=1):
        if number >= start_line and needle in line:
            return number
    return start_line


def _workspace_crate_dirs() -> dict[str, Path]:
    """Map workspace member crate names to directories (or `crates/*` when unmanifested)."""
    root_manifest = ROOT / "Cargo.toml"
    if root_manifest.is_file():
        try:
            data = tomllib.loads(root_manifest.read_text(encoding="utf-8", errors="replace"))
        except (OSError, tomllib.TOMLDecodeError):
            data = {}
        workspace = data.get("workspace")
        members = workspace.get("members") if isinstance(workspace, dict) else None
        if isinstance(members, list):
            exclude = workspace.get("exclude", [])
            excluded = {
                path.resolve()
                for pattern in (exclude if isinstance(exclude, list) else [])
                if isinstance(pattern, str)
                for path in ROOT.glob(pattern)
            }
            crates: dict[str, Path] = {}
            for pattern in members:
                if not isinstance(pattern, str):
                    continue
                for directory in sorted(ROOT.glob(pattern)):
                    if not directory.is_dir() or directory.resolve() in excluded:
                        continue
                    manifest = directory / "Cargo.toml"
                    if not manifest.is_file():
                        continue
                    try:
                        pkg = tomllib.loads(manifest.read_text(encoding="utf-8", errors="replace"))
                    except (OSError, tomllib.TOMLDecodeError):
                        pkg = {}
                    name = pkg.get("package", {}).get("name") if isinstance(pkg.get("package"), dict) else None
                    crates[name if isinstance(name, str) and name else directory.name] = directory
            return crates
    crates_dir = ROOT / "crates"
    if not crates_dir.is_dir():
        return {}
    crates = {}
    for directory in sorted(crates_dir.iterdir()):
        if not directory.is_dir():
            continue
        name = directory.name
        manifest = directory / "Cargo.toml"
        if manifest.is_file():
            try:
                pkg = tomllib.loads(manifest.read_text(encoding="utf-8", errors="replace"))
            except (OSError, tomllib.TOMLDecodeError):
                pkg = {}
            pkg_name = pkg.get("package", {}).get("name") if isinstance(pkg.get("package"), dict) else None
            if isinstance(pkg_name, str) and pkg_name:
                name = pkg_name
        crates[name] = directory
    return crates


def _split_top_level_tokens(words: list[str], pairs: dict[int, int], start: int, end: int) -> list[tuple[int, int]]:
    items: list[tuple[int, int]] = []
    item_start = start
    index = start
    while index < end:
        token = words[index]
        if token in "([{" and index in pairs:
            index = pairs[index] + 1
            continue
        if token == ",":
            if index > item_start:
                items.append((item_start, index))
            item_start = index + 1
        index += 1
    if end > item_start:
        items.append((item_start, end))
    return items


def _enables_arithmetic_side_effects(words: list[str], pairs: dict[int, int], start: int, end: int) -> bool:
    for item_start, item_end in _split_top_level_tokens(words, pairs, start, end):
        if item_end - item_start < 4 or words[item_start + 1] != "(" or (item_start + 1) not in pairs:
            continue
        arg_open = item_start + 1
        arg_close = pairs[arg_open]
        if arg_close != item_end - 1:
            continue
        directive = words[item_start]
        if directive in {"warn", "deny", "forbid"}:
            for lint_start, lint_end in _split_top_level_tokens(words, pairs, arg_open + 1, arg_close):
                if words[lint_start:lint_end] == ["clippy", "::", "arithmetic_side_effects"]:
                    return True
        elif directive == "cfg_attr":
            parts = _split_top_level_tokens(words, pairs, arg_open + 1, arg_close)
            if len(parts) >= 2 and words[parts[0][0]:parts[0][1]] == ["not", "(", "test", ")"]:
                if any(_enables_arithmetic_side_effects(words, pairs, sub_start, sub_end)
                       for sub_start, sub_end in parts[1:]):
                    return True
    return False


def has_arithmetic_side_effects_attr(code: str) -> bool:
    """True when a top-level inner attribute enables `clippy::arithmetic_side_effects` in production."""
    if "arithmetic_side_effects" not in code or "#" not in code:
        return False
    cursor = 0
    while match := ANY_ATTRIBUTE.search(code, cursor):
        start = match.start()
        if code[cursor:start].strip():
            # Inner attributes must precede all items in Rust.
            return False
        end = attribute_end(code, start)
        if end is None:
            return False
        cursor = end
        attr_body = code[start:end]
        inner = code[start + 1:start + 2] == "!" or (
            code[start + 1:start + 2].isspace() and attr_body.lstrip()[1:].lstrip().startswith("!")
        )
        if not inner or "arithmetic_side_effects" not in attr_body:
            continue
        tokens, pairs, _ = evaluation_tokens(attr_body)
        words = [token[0] for token in tokens]
        opening = 2
        if words[opening:opening + 1] != ["["] or opening not in pairs:
            continue
        if _enables_arithmetic_side_effects(words, pairs, opening + 1, pairs[opening]):
            return True
    return False


def _load_arithmetic_boundaries() -> tuple[list[tuple[str, Path]], list[Finding]]:
    """Validate `docs/arithmetic-boundaries.toml` and return `(crate, module_path)` pairs."""
    manifest = ROOT / ARITHMETIC_BOUNDARIES_PATH
    if not manifest.is_file():
        return [], []
    text = manifest.read_text(encoding="utf-8", errors="replace")
    findings: list[Finding] = []

    def report(line: int, message: str) -> None:
        findings.append(Finding("arithmetic_boundaries", ARITHMETIC_BOUNDARIES_PATH, line, message))

    try:
        data = tomllib.loads(text)
    except tomllib.TOMLDecodeError as exc:
        match = re.search(r"at line (\d+)", str(exc))
        report(int(match[1]) if match else 1, f"Invalid TOML in {ARITHMETIC_BOUNDARIES_PATH}: {exc}.")
        return [], findings

    require_all = data.get("require_all_crates")
    if not isinstance(require_all, bool):
        report(_toml_line(text, "require_all_crates"), "`require_all_crates` must be a boolean.")
        require_all = False

    crates = _workspace_crate_dirs()
    crate_keys = [key for key in data if key != "require_all_crates"]
    if crate_keys != sorted(crate_keys):
        for prev, curr in zip(crate_keys, crate_keys[1:]):
            if curr < prev:
                report(_toml_line(text, f"[{curr}]"),
                       f"Crate tables in {ARITHMETIC_BOUNDARIES_PATH} must be sorted; `{curr}` appears after `{prev}`.")
                break

    listed_modules: list[tuple[str, Path]] = []
    seen_crates: set[str] = set()
    for crate in crate_keys:
        table = data[crate]
        header_line = _toml_line(text, f"[{crate}]")
        if crate not in crates:
            report(header_line, f"`{crate}` is not a workspace member crate; remove its table.")
            continue
        seen_crates.add(crate)
        if not isinstance(table, dict):
            report(header_line, f"Entry `{crate}` must be a TOML table.")
            continue
        extra_keys = sorted(set(table) - {"modules", "exempt"})
        if extra_keys:
            report(header_line, f"Crate `{crate}` has unknown keys: {', '.join(extra_keys)}.")
        has_modules = "modules" in table
        has_exempt = "exempt" in table
        if has_modules == has_exempt:
            report(header_line, f"Crate `{crate}` must set exactly one of `modules` or `exempt`.")
            continue
        if has_exempt:
            reason = table["exempt"]
            if not isinstance(reason, str) or not reason.strip():
                report(header_line, f"Crate `{crate}` `exempt` must be a non-empty string reason.")
            continue
        modules = table["modules"]
        if not isinstance(modules, list) or not modules:
            report(header_line, f"Crate `{crate}` `modules` must be a non-empty list of crate-relative `.rs` paths.")
            continue
        crate_dir = crates[crate]
        crate_dir_resolved = crate_dir.resolve()
        prev_entry: str | None = None
        seen_entries: set[str] = set()
        for entry in modules:
            if not isinstance(entry, str) or not entry:
                report(header_line, f"Crate `{crate}` `modules` entries must be non-empty strings.")
                continue
            entry_line = _toml_line(text, f'"{entry}"', start_line=header_line)
            if entry in seen_entries:
                report(entry_line, f"Crate `{crate}` lists duplicate module `{entry}`.")
                continue
            seen_entries.add(entry)
            if prev_entry is not None and entry < prev_entry:
                report(entry_line, f"Crate `{crate}` `modules` must be sorted; `{entry}` appears after `{prev_entry}`.")
            prev_entry = entry
            parts = entry.split("/")
            if (not entry.startswith("src/") or not entry.endswith(".rs")
                    or "\\" in entry or "//" in entry or ".." in parts or "." in parts):
                report(entry_line, f"Crate `{crate}` module `{entry}` must be a normalized crate-relative `src/.../*.rs` path.")
                continue
            module_path = crate_dir / entry
            resolved = module_path.resolve()
            if not module_path.is_file() or not resolved.is_relative_to(crate_dir_resolved):
                report(entry_line, f"Stale entry: `{crate}/{entry}` does not exist.")
                continue
            if not is_production_rs(module_path):
                report(entry_line, f"Crate `{crate}` module `{entry}` is not a production Rust source file.")
                continue
            listed_modules.append((crate, resolved))

    if require_all:
        production_crates = set(crates) - {"cadmpeg-test-support"}
        for missing in sorted(production_crates - seen_crates):
            report(1, f"Workspace crate `{missing}` is missing from {ARITHMETIC_BOUNDARIES_PATH}; add `modules` or `exempt`.")

    return listed_modules, findings


def scan_arithmetic_boundaries(sources: dict[Path, str]) -> list[Finding]:
    """Validate `docs/arithmetic-boundaries.toml` and module lint attributes."""
    listed_modules, findings = _load_arithmetic_boundaries()
    for _, module_path in listed_modules:
        source = sources.get(module_path)
        if source is None:
            source = module_path.read_text(encoding="utf-8", errors="replace")
        code, _ = production_source(source)
        if not has_arithmetic_side_effects_attr(code):
            findings.append(Finding(
                "arithmetic_boundaries",
                relative_path(module_path),
                1,
                "Enforced arithmetic boundary module must enable `clippy::arithmetic_side_effects` in production "
                "with a top-level `#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]`, `#![warn(...)]`, or `#![deny(...)]` attribute.",
            ))
    return findings


def _strip_outer_parens(expr: str) -> str:
    expr = expr.strip()
    while expr.startswith("(") and expr.endswith(")"):
        close = matching_close(expr, 0)
        if close != len(expr) - 1:
            break
        expr = expr[1:-1].strip()
    return expr


def _parse_int_literal(expr: str) -> int | None:
    expr = _strip_outer_parens(expr)
    match = INT_LITERAL.fullmatch(expr)
    if match is None:
        return None
    raw = match.group("num").replace("_", "")
    if raw.startswith(("0x", "0X")):
        value = int(raw, 16)
    elif raw.startswith(("0b", "0B")):
        value = int(raw, 2)
    elif raw.startswith(("0o", "0O")):
        value = int(raw, 8)
    else:
        value = int(raw, 10)
    return -value if match.group("neg") else value


def _receiver_slice_before_dot(code: str, dot: int) -> str:
    end = dot
    while end > 0 and code[end - 1].isspace():
        end -= 1
    start = end
    if start > 0 and code[start - 1] == ")":
        depth = 1
        pos = start - 1
        while pos > 0 and depth > 0:
            pos -= 1
            if code[pos] == ")":
                depth += 1
            elif code[pos] == "(":
                depth -= 1
        start = pos
        while start > 0 and (code[start - 1].isalnum() or code[start - 1] in "_:."):
            start -= 1
    else:
        while start > 0 and (code[start - 1].isalnum() or code[start - 1] in "_:."):
            start -= 1
    return code[start:end].strip()


def _is_float_euclid(arg: str, code: str, call_start: int) -> bool:
    stripped = _strip_outer_parens(arg)
    if FLOAT_LITERAL.fullmatch(stripped) or FLOAT_CONST.fullmatch(stripped):
        return True
    receiver = _receiver_slice_before_dot(code, call_start)
    if FLOAT_LITERAL.fullmatch(receiver) or FLOAT_CONST.fullmatch(receiver):
        return True
    return re.search(r"\b(?:f32|f64)\b", receiver) is not None


def scan_unchecked_integer_methods(sources: dict[Path, str]) -> list[Finding]:
    """Reject panicking integer methods missed by `clippy::arithmetic_side_effects` in enforced modules."""
    listed_modules, _ = _load_arithmetic_boundaries()
    if not listed_modules:
        return []
    findings: list[Finding] = []
    for _, module_path in listed_modules:
        source = sources.get(module_path)
        if source is None:
            source = module_path.read_text(encoding="utf-8", errors="replace")
        if UNCHECKED_INTEGER_METHOD_HINT.search(source) is None:
            continue
        code, _ = production_source(source)
        if UNCHECKED_INTEGER_METHOD_HINT.search(code) is None:
            continue
        rel = relative_path(module_path)
        for match in UNCHECKED_INTEGER_METHOD.finditer(code):
            method = match.group(1)
            opening = match.end() - 1
            close = matching_close(code, opening)
            if close is None:
                continue
            raw_arg = code[opening + 1:close].strip()
            if raw_arg.endswith(",") and "," not in raw_arg[:-1]:
                raw_arg = raw_arg[:-1].strip()
            value = _parse_int_literal(raw_arg)
            allowed = False
            if method == "next_multiple_of":
                message = "Use `checked_next_multiple_of` instead of `.next_multiple_of(...)` in an enforced arithmetic boundary."
            elif method == "div_ceil":
                allowed = value is not None and value > 0
                message = "Validate the divisor is non-zero before `.div_ceil(...)` or use a non-zero integer literal."
            elif method in {"div_euclid", "rem_euclid"}:
                allowed = (value is not None and value not in {0, -1}) or (
                    value is None and _is_float_euclid(raw_arg, code, match.start())
                )
                checked = "checked_div_euclid" if method == "div_euclid" else "checked_rem_euclid"
                message = f"Use `{checked}` or a non-zero integer literal other than -1."
            elif method == "pow":
                message = "Use `checked_pow` instead of `.pow(...)` in an enforced arithmetic boundary."
            else:
                message = "Use `checked_next_power_of_two` instead of `.next_power_of_two()` in an enforced arithmetic boundary."
            if not allowed:
                findings.append(Finding(
                    "unchecked_integer_method",
                    rel,
                    code.count("\n", 0, match.start(1)) + 1,
                    message,
                ))
    return findings


SOURCE_SCANS = {
    "placement": lambda sources: scan_placement(sources),
    "evaluation_refusals": lambda sources: scan_evaluation_refusals(sources),
    "native_byte_fields": lambda sources: scan_native_byte_fields(sources),
    "module_visibility": lambda sources: scan_module_visibility(sources),
    "module_layers": lambda sources: scan_module_layers(sources),
    "record_literals": lambda sources: scan_record_literals(sources),
    "authoring_paths": lambda sources: scan_authoring_paths(sources),
    "measurement_dependency": lambda sources: scan_measurement_dependency(),
    "json_reads": lambda sources: scan_json_reads(sources),
    "json_writes": lambda sources: scan_json_writes(sources),
    "codec_dependency": lambda sources: scan_codec_dependency(),
    "arithmetic_boundaries": lambda sources: scan_arithmetic_boundaries(sources),
    "unchecked_integer_method": lambda sources: scan_unchecked_integer_methods(sources),
}
_TASK_SOURCES: dict[Path, str] = {}


def source_text(path: Path) -> str:
    """Read a source already loaded by the active scan, or read it directly."""
    source = _TASK_SOURCES.get(path.resolve())
    if source is not None:
        return source
    return path.read_text(encoding="utf-8", errors="replace")


def run_scan_task(task: tuple[str, object]):
    name, payload = task
    if name == "patterns":
        return [finding for path in payload for finding in scan_patterns(path, _TASK_SOURCES[path])]
    if name == "placement_bucket":
        return scan_placement(_TASK_SOURCES, payload)
    if name == "module_visibility_bucket":
        return scan_module_visibility(_TASK_SOURCES, payload, _TASK_REEXPORT_RG)
    if name == "module_layers_bucket":
        return scan_module_layers(_TASK_SOURCES, payload)
    if name == "record_literals_bucket":
        return scan_record_literals(_TASK_SOURCES, payload)
    if name == "native_byte_chunk":
        return scan_native_byte_fields(_TASK_SOURCES, set(payload))
    if name == "eval_split":
        state, pass2_paths = _split_evaluation_refusals(_TASK_SOURCES)
        if state is None:
            return None, []
        return ({}, *state[1:]), pass2_paths
    if name == "eval_chunk_state":
        state, chunk = payload
        return _eval_refusals_chunk(state, _TASK_SOURCES, chunk)
    if name.startswith("extra:"):
        runner = _TASK_EXTRA_RUNNERS[name[6:]]
        return runner(_TASK_SOURCES, payload)
    return SOURCE_SCANS[name](_TASK_SOURCES)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", action="store_true", help="emit structured findings")
    parser.add_argument("--authoring-paths-only", action="store_true",
                        help="check authoring paths without running Rust scans")
    parser.add_argument("--crate", action="append", default=[], metavar="NAME",
                        help="report findings only for this crate (repeatable)")
    args = parser.parse_args(argv)
    findings = scan_authoring_paths() if args.authoring_paths_only else check_source()
    if args.crate:
        for name in args.crate:
            if not re.fullmatch(r"[A-Za-z0-9_-]+", name) or not (ROOT / "crates" / name).is_dir():
                parser.error(f"unknown crate: {name}")
        roots = {f"crates/{name}/" for name in args.crate}
        findings = [item for item in findings if any(item.path.startswith(root) for root in roots)]
    if args.json:
        print(json.dumps({"status": "fail" if findings else "ok",
                          "findings": [asdict(item) for item in findings]}, indent=2))
    elif findings:
        for item in findings:
            print(f"{item.path}:{item.line}: {item.rule}: {item.message}")
    else:
        print("source-policy: ok")
    return int(bool(findings))


if __name__ == "__main__":
    raise SystemExit(main())
