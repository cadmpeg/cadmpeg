# SPDX-License-Identifier: Apache-2.0
"""Check added Rust lines for test-quality regressions.

Scans only added lines of changed ``.rs`` files under ``crates/`` so existing
debt does not block unrelated pull requests.

FAILs on test-only production clone/wire hooks (``*_CLONE_COUNT``,
``*_INTO_WIRE_COUNT``, ``*_INTO_VEC_COUNT``, ``CloneProbe``,
``#[cfg_attr(not(test), derive(...Clone...))]``, ``#[cfg(test)] impl Clone``)
and non-finite literals inside ``json!(...)``.

WARNs on test-code English prose assertions on ``.message``,
``assert_no_finding_containing``, bare ``assert!(...is_err())`` (excluding
``json::from_value`` / ``serde_json::from_*``), wall-clock timers in tests, and
per-struct boilerplate mirror helpers.
"""

from __future__ import annotations

import re

from preflight import is_test_path

NAME = "test-quality"
ORDER = 86

CRATE_RS = re.compile(r"^crates/.+\.rs$")
RAW_STRING = re.compile(r'b?r(#*)"')
CHAR = re.compile(r"'(?:\\.[^']*|[^\\'])'")
TEST_ATTRIBUTE = re.compile(
    r"#\[\s*(?:cfg\s*\(\s*test\s*\)|(?:tokio::)?test(?:\s*\([^)]*\))?)\s*\]"
)
CFG_TEST_ATTRIBUTE = re.compile(r"#\[\s*cfg\s*\(\s*test\s*\)\s*\]")
ATTRIBUTE = re.compile(r"\s*#\[[^\]]*\]")
TEST_ITEM = re.compile(
    r"\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:(?:async|const|unsafe)\s+)*(?:mod|fn)\b"
)
IMPL_CLONE = re.compile(r"\s*impl\b[^;{]*\bClone\b\s+for\b")
JSON_MACRO = re.compile(r"\bjson!\s*\(")
NONFINITE = re.compile(r"\b(?:f32|f64)::(?:NAN|INFINITY|NEG_INFINITY)\b")

FAIL_PATTERNS = (
    (
        "test-only clone/wire hook",
        re.compile(
            r"\b[A-Z0-9_]*CLONE_COUNT\b"
            r"|\b[A-Z0-9_]*INTO_(?:WIRE|VEC)_COUNT\b"
            r"|\b[A-Za-z0-9_]*CloneProbe\b"
        ),
    ),
    (
        "test-gated Clone derive",
        re.compile(
            r"#\[\s*cfg_attr\s*\(\s*not\s*\(\s*test\s*\)\s*,\s*derive\([^)]*\bClone\b"
        ),
    ),
)

PROSE_ASSERT = re.compile(
    r"\.message\s*=="
    r"|\bassert_no_finding_containing\b"
    r'|\.message\.contains\(\s*"[^"]*\b[a-z]{2,}\s+[a-z]{2,}\s+[a-z]{2,}'
)
BARE_IS_ERR = re.compile(r"\bassert!\s*\([^;]*\.is_err\(\)\s*\)")
JSON_DESER = re.compile(r"\b(?:json::from_value|serde_json::from_\w+)\b")
WALL_CLOCK = re.compile(r"\bInstant::now\b|\.elapsed\(\)")
BOILERPLATE = re.compile(
    r"\b(?:assert_borrowed_native_retained_limit"
    r"|assert_nested_native_retained_limit"
    r"|borrowed_wire_matches_owned)\b"
    r"|\bmax_recursion_depth\s*=\s*0\b"
)


def blank(text: str, strings: bool) -> str:
    """Blank comments (and optionally string/char literals), preserving offsets."""
    out = list(text)
    index, length = 0, len(text)

    def clear(start: int, end: int) -> None:
        for at in range(start, min(end, length)):
            if out[at] != "\n":
                out[at] = " "

    while index < length:
        if text.startswith("//", index):
            end = text.find("\n", index)
            end = length if end < 0 else end
            clear(index, end)
            index = end
        elif text.startswith("/*", index):
            depth, at = 1, index + 2
            while at < length and depth:
                if text.startswith("/*", at):
                    depth, at = depth + 1, at + 2
                elif text.startswith("*/", at):
                    depth, at = depth - 1, at + 2
                else:
                    at += 1
            clear(index, at)
            index = at
        elif (raw := RAW_STRING.match(text, index)) and (
            index == 0 or not (text[index - 1].isalnum() or text[index - 1] == "_")
        ):
            close = '"' + raw.group(1)
            end = text.find(close, raw.end())
            end = length if end < 0 else end + len(close)
            if strings:
                clear(index + 1, end - 1)
            index = end
        elif text[index] == '"':
            at = index + 1
            while at < length and text[at] != '"':
                at += 2 if text[at] == "\\" else 1
            if strings:
                clear(index + 1, at)
            index = at + 1
        elif text[index] == "'" and (char := CHAR.match(text, index)):
            if strings:
                clear(index + 1, char.end() - 1)
            index = char.end()
        else:
            index += 1
    return "".join(out)


def test_spans(code_no_strings: str) -> list[tuple[int, int]]:
    """Byte ranges of `#[cfg(test)]` modules and `#[test]` / `#[tokio::test]` items."""
    spans: list[tuple[int, int]] = []
    for attribute in TEST_ATTRIBUTE.finditer(code_no_strings):
        at = attribute.end()
        while (other := ATTRIBUTE.match(code_no_strings, at)):
            at = other.end()
        if not TEST_ITEM.match(code_no_strings, at):
            continue
        brace = code_no_strings.find("{", at)
        semicolon = code_no_strings.find(";", at)
        if brace < 0 or 0 <= semicolon < brace:
            continue
        depth, end = 0, brace
        while end < len(code_no_strings):
            if code_no_strings[end] == "{":
                depth += 1
            elif code_no_strings[end] == "}":
                depth -= 1
                if depth == 0:
                    break
            end += 1
        spans.append((attribute.start(), end + 1))
    return spans


def line_numbers_for_span(text: str, start: int, end: int) -> range:
    first = text.count("\n", 0, start) + 1
    last = text.count("\n", 0, end) + 1
    return range(first, last + 1)


def cfg_test_impl_clone_lines(code_no_strings: str, added: set[int]) -> list[int]:
    """Lines where a `#[cfg(test)]` attribute directly gates `impl Clone for ...`."""
    hits: list[int] = []
    for attribute in CFG_TEST_ATTRIBUTE.finditer(code_no_strings):
        at = attribute.end()
        while (other := ATTRIBUTE.match(code_no_strings, at)):
            at = other.end()
        match = IMPL_CLONE.match(code_no_strings, at)
        if not match:
            continue
        span_lines = line_numbers_for_span(code_no_strings, attribute.start(), match.end())
        touched = sorted(line for line in span_lines if line in added)
        if touched:
            hits.append(touched[0])
    return hits


def nonfinite_json_lines(code_no_strings: str, added: set[int]) -> list[int]:
    """Added lines containing `f32`/`f64` non-finite constants inside `json!(...)`."""
    hits: list[int] = []
    for call in JSON_MACRO.finditer(code_no_strings):
        depth, at = 1, call.end()
        while at < len(code_no_strings) and depth:
            ch = code_no_strings[at]
            if ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
            at += 1
        body = code_no_strings[call.end():at]
        for match in NONFINITE.finditer(body):
            line = code_no_strings.count("\n", 0, call.end() + match.start()) + 1
            if line in added:
                hits.append(line)
    return hits


def scan_file(path: str, text: str, added_lines: list[tuple[int, str]]):
    fails: list[str] = []
    warns: list[str] = []
    added_nums = {number for number, _ in added_lines}

    code_no_strings = blank(text, strings=True)
    code_with_strings = blank(text, strings=False)
    lines_no_strings = code_no_strings.splitlines()
    lines_with_strings = code_with_strings.splitlines()

    for line_no in cfg_test_impl_clone_lines(code_no_strings, added_nums):
        fails.append(f"{path}:{line_no}: #[cfg(test)] impl Clone on production type")

    for line_no in nonfinite_json_lines(code_no_strings, added_nums):
        fails.append(f"{path}:{line_no}: non-finite float constant inside json!(...)")

    for line_no, _ in added_lines:
        if line_no < 1 or line_no > len(lines_no_strings):
            continue
        code_line = lines_no_strings[line_no - 1]
        for label, pattern in FAIL_PATTERNS:
            if pattern.search(code_line):
                fails.append(f"{path}:{line_no}: {label}: {code_line.strip()}")

    in_test_file = is_test_path(path)
    spans = [] if in_test_file else test_spans(code_no_strings)
    test_line_nums: set[int] = set()
    for start, end in spans:
        test_line_nums.update(line_numbers_for_span(code_no_strings, start, end))

    for line_no, _ in added_lines:
        if line_no < 1 or line_no > len(lines_no_strings):
            continue
        if not in_test_file and line_no not in test_line_nums:
            continue
        code_line = lines_no_strings[line_no - 1]
        str_line = lines_with_strings[line_no - 1]
        if PROSE_ASSERT.search(str_line):
            warns.append(f"{path}:{line_no}: message prose assertion: {str_line.strip()}")
        if BARE_IS_ERR.search(str_line) and not JSON_DESER.search(str_line):
            warns.append(f"{path}:{line_no}: bare .is_err() assertion: {str_line.strip()}")
        if WALL_CLOCK.search(code_line):
            warns.append(f"{path}:{line_no}: wall-clock timer in test: {code_line.strip()}")
        if BOILERPLATE.search(code_line):
            warns.append(f"{path}:{line_no}: boilerplate mirror helper: {code_line.strip()}")

    return fails, warns


def run(context):
    fails: list[str] = []
    warns: list[str] = []
    for path in context.changed_paths():
        if not CRATE_RS.match(path):
            continue
        text = context.read(path)
        if text is None:
            continue
        added = context.added_lines(path)
        if not added:
            continue
        file_fails, file_warns = scan_file(path, text, added)
        fails.extend(file_fails)
        warns.extend(file_warns)

    results = []
    if fails:
        results.append(
            context.failed(
                f"{len(fails)} forbidden test-quality pattern(s) in added lines",
                *fails[:40],
                "fix: remove test-only Clone/wire hooks (test shared bounds once at their owner) and non-finite json!() literals",
            )
        )
    if warns:
        results.append(
            context.warned(
                f"{len(warns)} test-quality warning(s) in added lines",
                *warns[:40],
                "fix: assert structured *LossCode / Finding.rule / error variants instead of message prose, bare .is_err(), timers, or mirror boilerplate",
            )
        )
    if not results:
        return context.passed("no test-quality issues in added lines")
    return results
