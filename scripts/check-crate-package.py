#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Three-tier crate packaging gate for publishable workspace crates.

Subcommands:
  static (default)  Pure-Python check of Cargo.toml excludes and non-excluded
                    Rust sources. Needs no Rust toolchain and runs on dirty
                    worktrees.
  package           Run `cargo fetch --locked` and `cargo package --workspace
                    --no-verify --locked --offline` into a temporary directory,
                    enforce `.crate` size limits (warn 7.5 MiB, fail 9.0 MiB),
                    and inspect tarball members for leaked test paths.
  check             Run `package`, unpack all publishable `.crate` tarballs
                    into a synthetic offline workspace using `[patch.crates-io]`
                    and root `Cargo.lock`, run `cargo check --offline` without
                    `--locked`, and verify every non-path lockfile entry is a
                    subset of root `Cargo.lock`.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from typing import Iterator

MIB = 1024 * 1024
WARN_BYTES = int(7.5 * MIB)
FAIL_BYTES = int(9.0 * MIB)
NON_GOLDEN_EXCLUDE_IGNORED = frozenset({"tests/golden/**"})
REQUIRED_PACKAGE_FILES = ("Cargo.toml", "src/lib.rs", "src/main.rs")
SKIP_WALK_DIRS = frozenset({".git", "target", "__pycache__"})
MODIFIERS = frozenset({"pub", "unsafe", "async", "const", "extern", "default"})


@dataclass(frozen=True)
class Token:
    kind: str  # IDENT, STRING, CHAR, PUNCT
    value: str
    line: int


@dataclass(frozen=True)
class Finding:
    path: str
    line: int
    message: str

    def __str__(self) -> str:
        return f"{self.path}:{self.line}: {self.message}" if self.line else f"{self.path}: {self.message}"


@dataclass(frozen=True)
class CrateInfo:
    name: str
    version: str
    directory: Path
    manifest_path: Path
    manifest: dict
    publishable: bool
    excludes: tuple[str, ...]
    has_test_support_feature: bool


def _glob_to_regex(pattern: str) -> re.Pattern[str]:
    normalized = pattern.strip().replace("\\", "/")
    if normalized.startswith("./"):
        normalized = normalized[2:]
    if normalized.endswith("/"):
        normalized += "**"
    anchored = "/" in normalized
    if normalized.startswith("/"):
        normalized = normalized[1:]
        anchored = True
    out: list[str] = ["^" if anchored else r"^(?:.*/)?"]
    i = 0
    n = len(normalized)
    while i < n:
        ch = normalized[i]
        if ch == "*":
            if i + 1 < n and normalized[i + 1] == "*":
                if i + 2 < n and normalized[i + 2] == "/":
                    out.append("(?:.*/)?")
                    i += 3
                else:
                    out.append(".*")
                    i += 2
            else:
                out.append("[^/]*")
                i += 1
        elif ch == "?":
            out.append("[^/]")
            i += 1
        elif ch == "[":
            end = normalized.find("]", i + 1)
            if end == -1:
                out.append(re.escape(ch))
                i += 1
            else:
                body = normalized[i + 1:end]
                if body.startswith("!"):
                    body = "^" + body[1:]
                out.append(f"[{body}]")
                i = end + 1
        else:
            out.append(re.escape(ch))
            i += 1
    out.append("$")
    return re.compile("".join(out))


def matches_exclude(rel_path: str, patterns: tuple[str, ...]) -> bool:
    """Return True when `rel_path` (POSIX, crate-relative) matches `exclude` globs."""
    rel = rel_path.replace("\\", "/").lstrip("./")
    matched = False
    for raw in patterns:
        pattern = raw.strip()
        if not pattern:
            continue
        negated = pattern.startswith("!")
        if negated:
            pattern = pattern[1:]
            if not pattern:
                continue
        if _glob_to_regex(pattern).fullmatch(rel):
            matched = not negated
    return matched


def _decode_rust_string(raw: str) -> str:
    out: list[str] = []
    i = 0
    n = len(raw)
    escapes = {"n": "\n", "r": "\r", "t": "\t", "\\": "\\", '"': '"', "'": "'", "0": "\0"}
    while i < n:
        ch = raw[i]
        if ch == "\\" and i + 1 < n:
            nxt = raw[i + 1]
            if nxt in escapes:
                out.append(escapes[nxt])
                i += 2
                continue
            if nxt == "\n":
                i += 2
                while i < n and raw[i] in " \t\r\n":
                    i += 1
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def tokenize_rust(source: str) -> list[Token]:
    """Tokenize Rust source while skipping comments and preserving string values."""
    tokens: list[Token] = []
    i = 0
    n = len(source)
    line = 1
    while i < n:
        ch = source[i]
        if ch == "\n":
            line += 1
            i += 1
            continue
        if ch in " \t\r":
            i += 1
            continue
        if ch == "/" and i + 1 < n:
            nxt = source[i + 1]
            if nxt == "/":
                end = source.find("\n", i + 2)
                i = n if end == -1 else end
                continue
            if nxt == "*":
                depth = 1
                i += 2
                while i < n and depth:
                    if source[i] == "\n":
                        line += 1
                        i += 1
                    elif source[i] == "/" and i + 1 < n and source[i + 1] == "*":
                        depth += 1
                        i += 2
                    elif source[i] == "*" and i + 1 < n and source[i + 1] == "/":
                        depth -= 1
                        i += 2
                    else:
                        i += 1
                continue
        # Raw strings: r"...", r#"..."#, br"...", br#"..."#, cr"...", cr#"..."#
        prefix_len = 0
        if ch == "r":
            prefix_len = 1
        elif ch in ("b", "c") and i + 1 < n and source[i + 1] == "r":
            prefix_len = 2
        if prefix_len:
            j = i + prefix_len
            while j < n and source[j] == "#":
                j += 1
            if j < n and source[j] == '"':
                hashes = j - (i + prefix_len)
                start_line = line
                closing = '"' + ("#" * hashes)
                end = source.find(closing, j + 1)
                if end == -1:
                    raw = source[j + 1:]
                    line += raw.count("\n")
                    tokens.append(Token("STRING", raw, start_line))
                    break
                raw = source[j + 1:end]
                line += raw.count("\n")
                tokens.append(Token("STRING", raw, start_line))
                i = end + len(closing)
                continue
        # Normal strings: "...", b"...", c"..."
        if ch == '"' or (ch in ("b", "c") and i + 1 < n and source[i + 1] == '"'):
            start_line = line
            j = i + (1 if ch == '"' else 2)
            buf_start = j
            while j < n:
                sc = source[j]
                if sc == "\n":
                    line += 1
                    j += 1
                elif sc == "\\":
                    if j + 1 < n and source[j + 1] == "\n":
                        line += 1
                    j += 2
                elif sc == '"':
                    break
                else:
                    j += 1
            tokens.append(Token("STRING", _decode_rust_string(source[buf_start:j]), start_line))
            i = j + 1
            continue
        # Byte/char literals vs lifetimes.
        if ch == "'" or (ch == "b" and i + 1 < n and source[i + 1] == "'"):
            start_line = line
            j = i + (1 if ch == "'" else 2)
            if j < n and source[j] == "\\":
                k = j + 2
                while k < n and source[k] != "'" and source[k] != "\n":
                    k += 1
                if k < n and source[k] == "'":
                    tokens.append(Token("CHAR", source[i:k + 1], start_line))
                    i = k + 1
                    continue
            elif j + 1 < n and source[j + 1] == "'":
                tokens.append(Token("CHAR", source[i:j + 2], start_line))
                i = j + 2
                continue
            # Lifetime token; skip `'ident`.
            if ch == "'":
                k = j
                while k < n and (source[k].isalnum() or source[k] == "_"):
                    k += 1
                i = k
                continue
        if ch.isalpha() or ch == "_":
            j = i + 1
            while j < n and (source[j].isalnum() or source[j] == "_"):
                j += 1
            tokens.append(Token("IDENT", source[i:j], line))
            i = j
            continue
        if ch.isdigit():
            j = i + 1
            while j < n and (source[j].isalnum() or source[j] == "_"):
                j += 1
            i = j
            continue
        tokens.append(Token("PUNCT", ch, line))
        i += 1
    return tokens


def _matching_delim(tokens: list[Token], start: int, open_ch: str, close_ch: str) -> int:
    depth = 0
    for idx in range(start, len(tokens)):
        tok = tokens[idx]
        if tok.kind == "PUNCT":
            if tok.value == open_ch:
                depth += 1
            elif tok.value == close_ch:
                depth -= 1
                if depth == 0:
                    return idx
    return len(tokens) - 1


def _split_top_level_commas(tokens: list[Token]) -> list[list[Token]]:
    parts: list[list[Token]] = []
    current: list[Token] = []
    depth = 0
    for tok in tokens:
        if tok.kind == "PUNCT":
            if tok.value in "([{":
                depth += 1
            elif tok.value in ")]}":
                depth = max(0, depth - 1)
            elif tok.value == "," and depth == 0:
                if current:
                    parts.append(current)
                    current = []
                continue
        current.append(tok)
    if current:
        parts.append(current)
    return parts


def _eval_cfg(tokens: list[Token]) -> bool | None:
    """Evaluate a `cfg(...)` predicate with `test = False` in 3-valued logic.

    Returns False only when the predicate excludes non-test (packaged library)
    builds. Unknown predicates evaluate to None.
    """
    if not tokens:
        return None
    if tokens[0].kind == "IDENT":
        name = tokens[0].value
        if len(tokens) == 1:
            if name == "test":
                return False
            return None
        if len(tokens) >= 3 and tokens[1].kind == "PUNCT" and tokens[1].value == "(":
            end = _matching_delim(tokens, 1, "(", ")")
            if end == len(tokens) - 1:
                args = _split_top_level_commas(tokens[2:end])
                values = [_eval_cfg(arg) for arg in args]
                if name == "not" and len(values) == 1:
                    return None if values[0] is None else not values[0]
                if name == "all":
                    if any(v is False for v in values):
                        return False
                    if values and all(v is True for v in values):
                        return True
                    return None
                if name == "any":
                    if any(v is True for v in values):
                        return True
                    if values and all(v is False for v in values):
                        return False
                    return None
    return None


def _extract_attr_info(attr_tokens: list[Token]) -> tuple[bool, list[tuple[str, int]]]:
    """Return `(is_test_only, path_values)` from the tokens inside `#[...]`."""
    if not attr_tokens:
        return False, []
    if attr_tokens[0].kind == "IDENT" and attr_tokens[0].value == "cfg":
        if len(attr_tokens) >= 3 and attr_tokens[1].value == "(":
            end = _matching_delim(attr_tokens, 1, "(", ")")
            return (_eval_cfg(attr_tokens[2:end]) is False), []
    if attr_tokens[0].kind == "IDENT" and attr_tokens[0].value == "path":
        if (len(attr_tokens) >= 3 and attr_tokens[1].kind == "PUNCT"
                and attr_tokens[1].value == "=" and attr_tokens[2].kind == "STRING"):
            return False, [(attr_tokens[2].value, attr_tokens[2].line)]
    if attr_tokens[0].kind == "IDENT" and attr_tokens[0].value == "cfg_attr":
        if len(attr_tokens) >= 3 and attr_tokens[1].value == "(":
            end = _matching_delim(attr_tokens, 1, "(", ")")
            parts = _split_top_level_commas(attr_tokens[2:end])
            if len(parts) >= 2 and _eval_cfg(parts[0]) is not False:
                paths: list[tuple[str, int]] = []
                for part in parts[1:]:
                    _, sub_paths = _extract_attr_info(part)
                    paths.extend(sub_paths)
                return False, paths
    return False, []


def _parse_include_target(tokens: list[Token], idx: int, crate_dir: Path, file_dir: Path) -> tuple[Path | None, int]:
    """Parse `include_str!(...)` or `include_bytes!(...)` starting at the macro ident."""
    if idx + 2 >= len(tokens):
        return None, idx + 1
    if tokens[idx + 1].kind != "PUNCT" or tokens[idx + 1].value != "!":
        return None, idx + 1
    if tokens[idx + 2].kind != "PUNCT" or tokens[idx + 2].value != "(":
        return None, idx + 1
    end = _matching_delim(tokens, idx + 2, "(", ")")
    inner = tokens[idx + 3:end]
    while inner and inner[-1].kind == "PUNCT" and inner[-1].value == ",":
        inner = inner[:-1]
    if len(inner) == 1 and inner[0].kind == "STRING":
        return Path(os.path.normpath(file_dir / inner[0].value)), end + 1
    if (len(inner) >= 4 and inner[0].kind == "IDENT" and inner[0].value == "concat"
            and inner[1].kind == "PUNCT" and inner[1].value == "!"
            and inner[2].kind == "PUNCT" and inner[2].value == "("):
        concat_end = _matching_delim(inner, 2, "(", ")")
        parts = _split_top_level_commas(inner[3:concat_end])
        if parts and _is_manifest_dir_env(parts[0]):
            suffix_parts: list[str] = []
            for part in parts[1:]:
                if len(part) == 1 and part[0].kind == "STRING":
                    suffix_parts.append(part[0].value)
                else:
                    return None, end + 1
            joined = "".join(suffix_parts).lstrip("/")
            return Path(os.path.normpath(crate_dir / joined)), end + 1
    return None, end + 1


def _is_manifest_dir_env(part: list[Token]) -> bool:
    return (
        len(part) == 5
        and part[0].kind == "IDENT" and part[0].value == "env"
        and part[1].kind == "PUNCT" and part[1].value == "!"
        and part[2].kind == "PUNCT" and part[2].value == "("
        and part[3].kind == "STRING" and part[3].value == "CARGO_MANIFEST_DIR"
        and part[4].kind == "PUNCT" and part[4].value == ")"
    )


def _skip_item(tokens: list[Token], idx: int) -> int:
    """Advance past a skipped item (ending at `;` or matching `{...}`)."""
    depth_paren = 0
    depth_bracket = 0
    while idx < len(tokens):
        tok = tokens[idx]
        if tok.kind == "PUNCT":
            if tok.value == "(":
                depth_paren += 1
            elif tok.value == ")":
                depth_paren = max(0, depth_paren - 1)
            elif tok.value == "[":
                depth_bracket += 1
            elif tok.value == "]":
                depth_bracket = max(0, depth_bracket - 1)
            elif depth_paren == 0 and depth_bracket == 0:
                if tok.value == "{":
                    return _matching_delim(tokens, idx, "{", "}") + 1
                if tok.value == ";":
                    return idx + 1
        idx += 1
    return idx


def _rel_if_inside(target: Path, crate_dir: Path) -> str | None:
    try:
        return target.resolve().relative_to(crate_dir.resolve()).as_posix()
    except ValueError:
        return None


def _scan_rust_file(
    crate: CrateInfo,
    source_path: Path,
) -> tuple[list[Finding], list[Path]]:
    """Scan one non-excluded `.rs` file for non-test-gated references to excluded paths.

    Returns `(findings, child_modules)` where `child_modules` are non-excluded
    module files reached from non-test-gated `mod` declarations.
    """
    rel_source = source_path.relative_to(crate.directory).as_posix()
    text = source_path.read_text(encoding="utf-8", errors="replace")
    tokens = tokenize_rust(text)
    file_dir = source_path.parent
    is_dir_root = source_path.name in {"lib.rs", "main.rs", "mod.rs"}
    initial_mod_dir = file_dir if is_dir_root else file_dir / source_path.stem

    findings: list[Finding] = []
    child_modules: list[Path] = []
    # Each frame is [skip, mod_dir, path_base]
    stack: list[list] = [[False, initial_mod_dir, file_dir]]
    pending_test_only = False
    pending_paths: list[tuple[str, int]] = []
    in_item_prefix = False
    idx = 0
    n = len(tokens)
    while idx < n:
        tok = tokens[idx]
        if stack[-1][0]:
            if tok.kind == "PUNCT" and tok.value == "{":
                stack.append([True, stack[-1][1], stack[-1][2]])
            elif tok.kind == "PUNCT" and tok.value == "}":
                if len(stack) > 1:
                    stack.pop()
            idx += 1
            continue

        # Outer `#[...]` and inner `#![...]` attributes.
        if tok.kind == "PUNCT" and tok.value == "#":
            inner = idx + 1 < n and tokens[idx + 1].kind == "PUNCT" and tokens[idx + 1].value == "!"
            bracket_idx = idx + 2 if inner else idx + 1
            if bracket_idx < n and tokens[bracket_idx].kind == "PUNCT" and tokens[bracket_idx].value == "[":
                end = _matching_delim(tokens, bracket_idx, "[", "]")
                is_test_only, paths = _extract_attr_info(tokens[bracket_idx + 1:end])
                if inner:
                    if is_test_only:
                        stack[-1][0] = True
                else:
                    pending_test_only = pending_test_only or is_test_only
                    pending_paths.extend(paths)
                    in_item_prefix = True
                idx = end + 1
                continue

        if tok.kind == "PUNCT" and tok.value == "}":
            pending_test_only = False
            pending_paths = []
            in_item_prefix = False
            if len(stack) > 1:
                stack.pop()
            idx += 1
            continue

        if pending_test_only:
            idx = _skip_item(tokens, idx)
            pending_test_only = False
            pending_paths = []
            in_item_prefix = False
            continue

        # Skip visibility/item modifiers so attributes attach to `mod`.
        if tok.kind == "IDENT" and tok.value in MODIFIERS:
            if tok.value == "pub" and idx + 1 < n and tokens[idx + 1].kind == "PUNCT" and tokens[idx + 1].value == "(":
                idx = _matching_delim(tokens, idx + 1, "(", ")") + 1
                continue
            if tok.value == "extern" and idx + 1 < n and tokens[idx + 1].kind == "STRING":
                idx += 2
                continue
            idx += 1
            continue

        if tok.kind == "IDENT" and tok.value == "mod" and idx + 1 < n and tokens[idx + 1].kind == "IDENT":
            mod_name = tokens[idx + 1].value
            mod_line = tokens[idx].line
            after = idx + 2
            cur_mod_dir: Path = stack[-1][1]
            cur_path_base: Path = stack[-1][2]
            if after < n and tokens[after].kind == "PUNCT" and tokens[after].value == ";":
                if pending_paths:
                    for raw_path, path_line in pending_paths:
                        candidate = Path(os.path.normpath(cur_path_base / raw_path))
                        rel_target = _rel_if_inside(candidate, crate.directory)
                        if rel_target is not None and matches_exclude(rel_target, crate.excludes):
                            findings.append(Finding(
                                f"{crate.name}/{rel_source}",
                                path_line,
                                f"non-test-gated #[path = \"{raw_path}\"] mod {mod_name} references excluded path {rel_target}",
                            ))
                        elif candidate.is_file():
                            child_modules.append(candidate)
                else:
                    candidates = [
                        cur_mod_dir / f"{mod_name}.rs",
                        cur_mod_dir / mod_name / "mod.rs",
                    ]
                    excluded_hits: list[str] = []
                    included_hits: list[Path] = []
                    for candidate in candidates:
                        rel_target = _rel_if_inside(candidate, crate.directory)
                        if rel_target is None or not candidate.is_file():
                            continue
                        if matches_exclude(rel_target, crate.excludes):
                            excluded_hits.append(rel_target)
                        else:
                            included_hits.append(candidate)
                    if excluded_hits and not included_hits:
                        findings.append(Finding(
                            f"{crate.name}/{rel_source}",
                            mod_line,
                            f"non-test-gated mod {mod_name} references excluded path {excluded_hits[0]}",
                        ))
                    else:
                        child_modules.extend(included_hits)
                pending_paths = []
                in_item_prefix = False
                idx = after + 1
                continue
            if after < n and tokens[after].kind == "PUNCT" and tokens[after].value == "{":
                if pending_paths:
                    child_dir = Path(os.path.normpath(cur_path_base / pending_paths[-1][0]))
                else:
                    child_dir = cur_mod_dir / mod_name
                stack.append([False, child_dir, child_dir])
                pending_paths = []
                in_item_prefix = False
                idx = after + 1
                continue

        if tok.kind == "IDENT" and tok.value in {"include_str", "include_bytes"}:
            target, next_idx = _parse_include_target(tokens, idx, crate.directory, file_dir)
            if target is not None:
                rel_target = _rel_if_inside(target, crate.directory)
                if rel_target is not None and matches_exclude(rel_target, crate.excludes):
                    findings.append(Finding(
                        f"{crate.name}/{rel_source}",
                        tok.line,
                        f"non-test-gated {tok.value}! references excluded path {rel_target}",
                    ))
            pending_paths = []
            in_item_prefix = False
            idx = next_idx
            continue

        if tok.kind == "PUNCT" and tok.value == "{":
            stack.append([False, stack[-1][1], stack[-1][2]])
        if in_item_prefix or pending_paths:
            pending_paths = []
            in_item_prefix = False
        idx += 1

    return findings, child_modules


def scan_rust_file(crate: CrateInfo, source_path: Path) -> list[Finding]:
    """Scan one non-excluded `.rs` file for non-test-gated references to excluded paths."""
    findings, _ = _scan_rust_file(crate, source_path)
    return findings


def _crate_entry_points(crate: CrateInfo) -> list[Path]:
    """Return non-test library, binary, and build-script entrypoints for `crate`."""
    roots: list[Path] = []
    lib_table = crate.manifest.get("lib")
    if isinstance(lib_table, dict) and isinstance(lib_table.get("path"), str):
        roots.append(crate.directory / lib_table["path"])
    elif (crate.directory / "src/lib.rs").is_file():
        roots.append(crate.directory / "src/lib.rs")

    pkg = crate.manifest.get("package", {})
    build_setting = pkg.get("build")
    if isinstance(build_setting, str):
        roots.append(crate.directory / build_setting)
    elif build_setting is not False and (crate.directory / "build.rs").is_file():
        roots.append(crate.directory / "build.rs")

    explicit_bins = crate.manifest.get("bin", [])
    for bin_table in explicit_bins:
        if not isinstance(bin_table, dict):
            continue
        if isinstance(bin_table.get("path"), str):
            roots.append(crate.directory / bin_table["path"])
        elif isinstance(bin_table.get("name"), str):
            name = bin_table["name"]
            for rel in (f"src/bin/{name}.rs", f"src/bin/{name}/main.rs", "src/main.rs"):
                candidate = crate.directory / rel
                if candidate.is_file():
                    roots.append(candidate)
                    break

    if pkg.get("autobins", True):
        if (crate.directory / "src/main.rs").is_file():
            roots.append(crate.directory / "src/main.rs")
        bin_dir = crate.directory / "src/bin"
        if bin_dir.is_dir():
            for child in sorted(bin_dir.iterdir()):
                if child.is_file() and child.suffix == ".rs":
                    roots.append(child)
                elif child.is_dir() and (child / "main.rs").is_file():
                    roots.append(child / "main.rs")

    unique: list[Path] = []
    seen: set[Path] = set()
    for path in roots:
        resolved = path.resolve()
        if resolved not in seen:
            seen.add(resolved)
            unique.append(path)
    return unique


def _iter_crate_files(crate_dir: Path) -> Iterator[Path]:
    for dirpath, dirnames, filenames in os.walk(crate_dir):
        dirnames[:] = sorted(d for d in dirnames if d not in SKIP_WALK_DIRS)
        base = Path(dirpath)
        for filename in sorted(filenames):
            yield base / filename


def load_workspace_crates(repo_root: Path) -> list[CrateInfo]:
    """Load workspace members directly from Cargo.toml without invoking cargo."""
    root_manifest = tomllib.loads((repo_root / "Cargo.toml").read_text(encoding="utf-8"))
    ws = root_manifest["workspace"]
    excluded_dirs = {
        path.resolve()
        for pattern in ws.get("exclude", [])
        for path in repo_root.glob(pattern)
    }
    ws_version = ws.get("package", {}).get("version", "0.0.0")
    crates: list[CrateInfo] = []
    seen: set[Path] = set()
    for pattern in ws["members"]:
        for directory in sorted(repo_root.glob(pattern)):
            resolved = directory.resolve()
            if resolved in excluded_dirs or resolved in seen:
                continue
            manifest_path = directory / "Cargo.toml"
            if not manifest_path.is_file():
                continue
            seen.add(resolved)
            manifest = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
            pkg = manifest.get("package", {})
            publish = pkg.get("publish", True)
            publishable = not (publish is False or publish == [])
            raw_version = pkg.get("version", ws_version)
            version = ws_version if isinstance(raw_version, dict) else str(raw_version)
            raw_excludes = pkg.get("exclude", [])
            excludes = tuple(raw_excludes) if isinstance(raw_excludes, list) else ()
            crates.append(CrateInfo(
                name=pkg["name"],
                version=version,
                directory=directory,
                manifest_path=manifest_path,
                manifest=manifest,
                publishable=publishable,
                excludes=excludes,
                has_test_support_feature="test-support" in manifest.get("features", {}),
            ))
    return sorted(crates, key=lambda item: item.name)


def check_static(repo_root: Path) -> list[Finding]:
    """Run Tier 1 static packaging checks across publishable workspace crates."""
    findings: list[Finding] = []
    for crate in load_workspace_crates(repo_root):
        if not crate.publishable:
            continue
        raw_excludes = crate.manifest.get("package", {}).get("exclude")
        if raw_excludes is not None:
            if not isinstance(raw_excludes, list) or not all(
                isinstance(item, str) and item.strip() for item in raw_excludes
            ):
                findings.append(Finding(
                    f"{crate.name}/Cargo.toml",
                    0,
                    "package.exclude must be a list of non-empty strings",
                ))
                continue
        if not crate.excludes:
            continue

        entry_points = _crate_entry_points(crate)
        required_paths = ["Cargo.toml"]
        for entry in entry_points:
            rel_entry = _rel_if_inside(entry, crate.directory)
            if rel_entry is not None:
                required_paths.append(rel_entry)
        for req in required_paths:
            if matches_exclude(req, crate.excludes):
                findings.append(Finding(
                    f"{crate.name}/Cargo.toml",
                    0,
                    f"package.exclude must not match required package file {req}",
                ))

        if crate.has_test_support_feature:
            for probe in ("src/test_support.rs", "src/test_support/mod.rs"):
                if matches_exclude(probe, crate.excludes):
                    findings.append(Finding(
                        f"{crate.name}/Cargo.toml",
                        0,
                        f"crate exposes `test-support` feature and must not exclude {probe}",
                    ))
            for file_path in _iter_crate_files(crate.directory):
                rel = file_path.relative_to(crate.directory).as_posix()
                parts = PurePosixPath(rel).parts
                if ("test_support" in parts or PurePosixPath(rel).name == "test_support.rs") and matches_exclude(rel, crate.excludes):
                    findings.append(Finding(
                        f"{crate.name}/Cargo.toml",
                        0,
                        f"crate exposes `test-support` feature and excludes {rel}",
                    ))

        # Walk reachable non-test modules from library, binary, and build
        # roots so `#[cfg(test)] mod integration_tests;` files are not treated
        # as packaged library sources.
        pending: list[Path] = list(entry_points)
        visited: set[Path] = set()
        while pending:
            file_path = pending.pop()
            if not file_path.is_file():
                continue
            resolved = file_path.resolve()
            if resolved in visited:
                continue
            visited.add(resolved)
            rel_path = _rel_if_inside(file_path, crate.directory)
            if rel_path is None or matches_exclude(rel_path, crate.excludes):
                continue
            file_findings, children = _scan_rust_file(crate, file_path)
            findings.extend(file_findings)
            pending.extend(children)
    return findings


def _is_ci() -> bool:
    return (
        os.environ.get("CI", "").lower() == "true"
        or os.environ.get("GITHUB_ACTIONS", "").lower() == "true"
    )


def _format_mib(num_bytes: int) -> str:
    return f"{num_bytes / MIB:.2f} MiB ({num_bytes:,} bytes)"


def _emit_warning(message: str) -> None:
    if os.environ.get("GITHUB_ACTIONS", "").lower() == "true":
        print(f"::warning::{message}", file=sys.stderr)
    else:
        print(f"WARNING: {message}", file=sys.stderr)


def _emit_error(message: str) -> None:
    if os.environ.get("GITHUB_ACTIONS", "").lower() == "true":
        print(f"::error::{message}", file=sys.stderr)
    else:
        print(f"ERROR: {message}", file=sys.stderr)


def _publishable_crates_from_metadata(repo_root: Path) -> list[dict]:
    result = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        cwd=repo_root,
        capture_output=True,
        text=True,
        check=True,
    )
    metadata = json.loads(result.stdout)
    members = set(metadata["workspace_members"])
    return sorted(
        (
            pkg for pkg in metadata["packages"]
            if pkg["id"] in members and pkg.get("publish") != []
        ),
        key=lambda pkg: pkg["name"],
    )


def _parse_package_selection(raw: str | None) -> set[str] | None:
    if raw is None or not raw.strip():
        return None
    text = raw.strip()
    if text.startswith("["):
        values = json.loads(text)
        if not isinstance(values, list) or not all(isinstance(v, str) for v in values):
            raise ValueError("--packages JSON must be an array of crate names")
        return set(values)
    return {item.strip() for item in text.split(",") if item.strip()}


def _has_non_golden_excludes(crate: CrateInfo) -> bool:
    return any(pattern.strip() not in NON_GOLDEN_EXCLUDE_IGNORED for pattern in crate.excludes)


def _inspect_tarball(
    crate_path: Path,
    crate_name: str,
    crate_version: str,
    excludes: tuple[str, ...],
) -> list[str]:
    prefix = f"{crate_name}-{crate_version}/"
    leaked: list[str] = []
    with tarfile.open(crate_path, "r:gz") as archive:
        for member in archive.getmembers():
            if not member.isfile():
                continue
            name = member.name
            if name.startswith("./"):
                name = name[2:]
            rel = name[len(prefix):] if name.startswith(prefix) else name
            if excludes and matches_exclude(rel, excludes):
                leaked.append(rel)
    return sorted(leaked)


def _run_package_tier(
    repo_root: Path,
    package_target_dir: Path,
    *,
    allow_dirty: bool,
    skip_fetch: bool,
    selected_names: set[str] | None,
) -> tuple[dict[str, Path], list[dict], int]:
    if allow_dirty and _is_ci():
        _emit_error("--allow-dirty is forbidden in CI and publish workflows")
        return {}, [], 1

    env = {
        **os.environ,
        "CARGO_INCREMENTAL": "0",
        "CARGO_PROFILE_DEV_DEBUG": "0",
    }
    if not skip_fetch:
        fetch = subprocess.run(["cargo", "fetch", "--locked"], cwd=repo_root, env=env)
        if fetch.returncode != 0:
            _emit_error(f"cargo fetch --locked failed with exit code {fetch.returncode}")
            return {}, [], fetch.returncode

    cmd = [
        "cargo", "package", "--workspace", "--no-verify", "--locked", "--offline",
        "--target-dir", str(package_target_dir),
    ]
    if allow_dirty:
        cmd.append("--allow-dirty")
    proc = subprocess.run(cmd, cwd=repo_root, env=env)
    if proc.returncode != 0:
        _emit_error(f"{' '.join(cmd)} failed with exit code {proc.returncode}")
        return {}, [], proc.returncode

    meta_crates = _publishable_crates_from_metadata(repo_root)
    static_by_name = {c.name: c for c in load_workspace_crates(repo_root)}
    pkg_dir = package_target_dir / "package"
    tarballs: dict[str, Path] = {}
    failed = False
    sizes: list[tuple[int, str]] = []

    for pkg in meta_crates:
        name = pkg["name"]
        version = pkg["version"]
        tarball = pkg_dir / f"{name}-{version}.crate"
        if not tarball.is_file():
            _emit_error(f"missing packaged archive {tarball.name}")
            failed = True
            continue
        tarballs[name] = tarball
        size = tarball.stat().st_size
        sizes.append((size, name))
        if size >= FAIL_BYTES:
            _emit_error(f"{name}-{version}.crate is {_format_mib(size)} (limit {_format_mib(FAIL_BYTES)})")
            failed = True
        elif size >= WARN_BYTES:
            _emit_warning(f"{name}-{version}.crate is {_format_mib(size)} (warning threshold {_format_mib(WARN_BYTES)})")

        if selected_names is None or name in selected_names:
            excludes = static_by_name[name].excludes if name in static_by_name else ()
            leaked = _inspect_tarball(tarball, name, version, excludes)
            if leaked:
                preview = ", ".join(leaked[:10])
                extra = f" (+{len(leaked) - 10} more)" if len(leaked) > 10 else ""
                _emit_error(f"{name}-{version}.crate leaked excluded test path(s): {preview}{extra}")
                failed = True

    for size, name in sorted(sizes, reverse=True)[:5]:
        print(f"crate-package: {name}: {_format_mib(size)}")
    if failed:
        return tarballs, meta_crates, 1
    print(f"crate-package: ok ({len(tarballs)} publishable archives checked)")
    return tarballs, meta_crates, 0


def _safe_extract_crate(tarball: Path, dest_dir: Path) -> None:
    resolved_dest = dest_dir.resolve()
    with tarfile.open(tarball, "r:gz") as archive:
        for member in archive.getmembers():
            if member.issym() or member.islnk() or member.isdev() or member.isfifo():
                raise ValueError(f"{tarball.name}: refusing special tar entry {member.name}")
            rel = PurePosixPath(member.name)
            if rel.is_absolute() or ".." in rel.parts:
                raise ValueError(f"{tarball.name}: refusing unsafe path {member.name}")
            target = (resolved_dest / Path(*rel.parts)).resolve()
            if not target.is_relative_to(resolved_dest):
                raise ValueError(f"{tarball.name}: path escapes unpack dir: {member.name}")
        if sys.version_info >= (3, 12):
            archive.extractall(resolved_dest, filter="data")
        else:
            archive.extractall(resolved_dest)


def _toml_value(value: object) -> str:
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int):
        return str(value)
    if isinstance(value, float):
        return repr(value)
    if isinstance(value, str):
        return json.dumps(value)
    if isinstance(value, list):
        return "[" + ", ".join(_toml_value(item) for item in value) + "]"
    raise TypeError(f"unsupported TOML value type: {type(value).__name__}")


def _write_toml_table(lines: list[str], header: str, data: dict) -> None:
    scalars = {k: v for k, v in data.items() if not isinstance(v, dict)}
    tables = {k: v for k, v in data.items() if isinstance(v, dict)}
    if scalars:
        lines.append(f"[{header}]")
        for key, value in scalars.items():
            key_fmt = key if re.fullmatch(r"[A-Za-z0-9_-]+", key) else json.dumps(key)
            lines.append(f"{key_fmt} = {_toml_value(value)}")
        lines.append("")
    for key, subtable in tables.items():
        key_fmt = key if re.fullmatch(r"[A-Za-z0-9_-]+", key) else json.dumps(key)
        _write_toml_table(lines, f"{header}.{key_fmt}", subtable)


def _write_synthetic_workspace(
    root_manifest: dict,
    unpack_dir: Path,
    meta_crates: list[dict],
    member_names: list[str],
) -> Path:
    lines: list[str] = [
        "[workspace]",
        'resolver = "2"',
        "members = [" + ", ".join(
            json.dumps(f"{pkg['name']}-{pkg['version']}")
            for pkg in meta_crates
            if pkg["name"] in member_names
        ) + "]",
        "",
    ]
    dev_profile = root_manifest.get("profile", {}).get("dev")
    if isinstance(dev_profile, dict):
        _write_toml_table(lines, "profile.dev", dev_profile)
    lines.append("[patch.crates-io]")
    member_set = set(member_names)
    for pkg in meta_crates:
        if pkg["name"] in member_set:
            continue
        crate_dir = unpack_dir / f"{pkg['name']}-{pkg['version']}"
        lines.append(f"{pkg['name']} = {{ path = {json.dumps(crate_dir.as_posix())} }}")
    lines.append("")
    manifest_path = unpack_dir / "Cargo.toml"
    manifest_path.write_text("\n".join(lines), encoding="utf-8")
    return manifest_path


def detect_runner_ram_gib() -> int:
    """Detect runner RAM in GiB from env, `/proc/meminfo`, or macOS `sysctl`."""
    raw = os.environ.get("CI_RUNNER_RAM_GIB", "").strip()
    if raw.isdigit() and int(raw) > 0:
        return int(raw)
    meminfo = Path("/proc/meminfo")
    if meminfo.is_file():
        try:
            for line in meminfo.read_text(encoding="utf-8").splitlines():
                if line.startswith("MemTotal:"):
                    return max(1, int(line.split()[1]) // (1 << 20))
        except (OSError, ValueError, IndexError):
            pass
    if sys.platform == "darwin":
        try:
            out = subprocess.run(
                ["sysctl", "-n", "hw.memsize"],
                capture_output=True,
                text=True,
                check=True,
                timeout=5,
            ).stdout.strip()
            return max(1, int(out) // (1 << 30))
        except (OSError, ValueError, subprocess.SubprocessError):
            pass
    return 15


def non_path_lock_entries(lock_text: str) -> set[tuple[str, str, str]]:
    """Return `(name, version, source)` tuples for non-path packages in `Cargo.lock`."""
    packages = tomllib.loads(lock_text).get("package", [])
    return {
        (pkg["name"], pkg["version"], pkg["source"])
        for pkg in packages
        if "source" in pkg
    }


def assert_lockfile_subset(root_lock_text: str, temp_lock_text: str) -> list[tuple[str, str, str]]:
    """Return non-path entries present in `temp_lock_text` but missing from `root_lock_text`."""
    return sorted(non_path_lock_entries(temp_lock_text) - non_path_lock_entries(root_lock_text))


def _check_targets_for_crates(meta_crates: list[dict], check_names: list[str]) -> tuple[bool, bool]:
    by_name = {pkg["name"]: pkg for pkg in meta_crates}
    has_lib = False
    has_bin_only = False
    for name in check_names:
        kinds = {kind for target in by_name[name].get("targets", []) for kind in target.get("kind", [])}
        if "lib" in kinds:
            has_lib = True
        else:
            has_bin_only = True
    return has_lib, has_bin_only


def _run_unpacked_check(
    repo_root: Path,
    tarballs: dict[str, Path],
    meta_crates: list[dict],
    check_names: list[str],
    workdir: Path,
    *,
    target_dir: Path | None,
) -> int:
    if not check_names:
        print("crate-package: no crates selected for offline unpacked check")
        return 0

    unpack_dir = workdir / "unpacked"
    unpack_dir.mkdir(parents=True, exist_ok=True)
    for pkg in meta_crates:
        _safe_extract_crate(tarballs[pkg["name"]], unpack_dir)

    root_manifest = tomllib.loads((repo_root / "Cargo.toml").read_text(encoding="utf-8"))
    _write_synthetic_workspace(root_manifest, unpack_dir, meta_crates, check_names)
    root_lock_text = (repo_root / "Cargo.lock").read_text(encoding="utf-8")
    temp_lock_path = unpack_dir / "Cargo.lock"
    temp_lock_path.write_text(root_lock_text, encoding="utf-8")

    lock_dir = workdir / "rustc-lock"
    lock_dir.mkdir(parents=True, exist_ok=True)
    ram_gib = detect_runner_ram_gib()
    env = {
        **os.environ,
        "CARGO_INCREMENTAL": "0",
        "CARGO_PROFILE_DEV_DEBUG": "0",
        "CARGO_TARGET_DIR": str(target_dir if target_dir is not None else workdir / "check-target"),
        "RUSTC_WRAPPER": str(repo_root / "scripts" / "ci_rustc_lock.py"),
        "CI_RUSTC_LOCK_FILE": str(lock_dir / "budget"),
        "CI_RUSTC_MEMORY_GIB": str(max(1.0, ram_gib - 3.25)),
        "CI_RUNNER_RAM_GIB": str(ram_gib),
    }
    runner_temp = os.environ.get("RUNNER_TEMP", "").strip()
    if runner_temp and not os.environ.get("CI_RUSTC_LOG", "").strip():
        env["CI_RUSTC_LOG"] = str(Path(runner_temp) / "cadmpeg-telemetry" / "crate-package.tsv")

    has_lib, has_bin_only = _check_targets_for_crates(meta_crates, check_names)
    pkg_flags: list[str] = []
    for name in check_names:
        pkg_flags.extend(["-p", name])

    # Do NOT pass `--locked`: Cargo strips path-only `publish = false`
    # dev-dependencies when packaging, so `--locked` exits 101 here.
    commands: list[list[str]] = []
    if has_lib and not has_bin_only:
        commands.append(["cargo", "check", "--offline", *pkg_flags, "--lib"])
    elif has_bin_only and not has_lib:
        commands.append(["cargo", "check", "--offline", *pkg_flags, "--bins"])
    else:
        for name in check_names:
            kinds = {
                kind
                for pkg in meta_crates if pkg["name"] == name
                for target in pkg.get("targets", [])
                for kind in target.get("kind", [])
            }
            flag = "--lib" if "lib" in kinds else "--bins"
            commands.append(["cargo", "check", "--offline", "-p", name, flag])

    for cmd in commands:
        print(f"crate-package: running {' '.join(cmd)}")
        proc = subprocess.run(cmd, cwd=unpack_dir, env=env)
        if proc.returncode != 0:
            _emit_error(f"offline unpacked check failed: {' '.join(cmd)} (exit {proc.returncode})")
            return proc.returncode

    extra = assert_lockfile_subset(root_lock_text, temp_lock_path.read_text(encoding="utf-8"))
    if extra:
        formatted = ", ".join(f"{name} {version} ({source})" for name, version, source in extra[:10])
        _emit_error(f"unpacked Cargo.lock introduced entries absent from root Cargo.lock: {formatted}")
        return 1

    print(f"crate-package: offline unpacked check ok ({', '.join(check_names)})")
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command")

    static_parser = subparsers.add_parser("static", help="Pure-Python Tier 1 static packaging check")
    static_parser.add_argument("--repo", type=Path, default=Path(__file__).resolve().parent.parent)

    pkg_parser = subparsers.add_parser("package", help="Tier 2 workspace .crate size and member check")
    pkg_parser.add_argument("--repo", type=Path, default=Path(__file__).resolve().parent.parent)
    pkg_parser.add_argument("--packages", help="JSON array or comma-separated crate names for member checks")
    pkg_parser.add_argument("--allow-dirty", action="store_true", help="Local only; rejected in CI")
    pkg_parser.add_argument("--skip-fetch", action="store_true", help="Skip `cargo fetch --locked`")
    pkg_parser.add_argument("--skip-static", action="store_true", help="Skip Tier 1 static check")

    check_parser = subparsers.add_parser("check", help="Tier 2 + Tier 3 offline unpacked cargo check")
    check_parser.add_argument("--repo", type=Path, default=Path(__file__).resolve().parent.parent)
    check_parser.add_argument("--packages", help="JSON array or comma-separated crate names")
    check_parser.add_argument("--crates", help="Alias for --packages")
    check_parser.add_argument(
        "--scope-non-golden-excludes",
        action="store_true",
        help="Check only publishable crates with excludes beyond `tests/golden/**`",
    )
    check_parser.add_argument("--target-dir", type=Path, help="Optional target dir for unpacked check")
    check_parser.add_argument("--allow-dirty", action="store_true", help="Local only; rejected in CI")
    check_parser.add_argument("--skip-fetch", action="store_true", help="Skip `cargo fetch --locked`")
    check_parser.add_argument("--skip-static", action="store_true", help="Skip Tier 1 static check")
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    command = args.command or "static"
    repo_root = (getattr(args, "repo", None) or Path(__file__).resolve().parent.parent).resolve()

    if command == "static":
        findings = check_static(repo_root)
        if findings:
            for finding in findings:
                print(finding, file=sys.stderr)
            return 1
        print("crate-package static: ok")
        return 0

    if not args.skip_static:
        findings = check_static(repo_root)
        if findings:
            for finding in findings:
                print(finding, file=sys.stderr)
            return 1

    try:
        selected_names = _parse_package_selection(getattr(args, "crates", None) or args.packages)
    except ValueError as error:
        _emit_error(str(error))
        return 2

    workdir = Path(tempfile.mkdtemp(prefix="cadmpeg-pkg-"))
    try:
        tarballs, meta_crates, status = _run_package_tier(
            repo_root,
            workdir / "pkg-target",
            allow_dirty=args.allow_dirty,
            skip_fetch=args.skip_fetch,
            selected_names=selected_names if command == "package" else None,
        )
        if status != 0 or command == "package":
            return status

        publishable_names = [pkg["name"] for pkg in meta_crates]
        if selected_names is not None:
            check_names = sorted(selected_names & set(publishable_names))
        elif args.scope_non_golden_excludes:
            static_crates = {c.name: c for c in load_workspace_crates(repo_root)}
            check_names = sorted(
                name for name in publishable_names
                if name in static_crates and _has_non_golden_excludes(static_crates[name])
            )
        else:
            check_names = publishable_names

        return _run_unpacked_check(
            repo_root,
            tarballs,
            meta_crates,
            check_names,
            workdir,
            target_dir=args.target_dir,
        )
    finally:
        shutil.rmtree(workdir, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
